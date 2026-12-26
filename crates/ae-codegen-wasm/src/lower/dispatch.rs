use super::*;

pub(super) fn lower_body(
    body: &Body,
    type_index: u32,
    fn_map: &BTreeMap<DefId, u32>,
    all_bodies: &[Body],
    layout_info: &ModuleLayoutInfo,
) -> Result<WasmFunc, WasmEmitError> {
    let mut local_map = vec![None; body.locals.len()];
    let mut frame_offsets = vec![None; body.locals.len()];
    let mut params = Vec::new();
    let mut non_param_locals = Vec::new();
    let mut next_wasm_local = 0u32;
    let mut frame_size = 0u32;
    let mut max_align = 1u32;

    for (slot, decl) in local_map[1..=body.arg_count]
        .iter_mut()
        .zip(&body.locals[1..=body.arg_count])
    {
        if let Some(val_ty) = ty_to_valtype(&body.name, decl.ty)? {
            *slot = Some(next_wasm_local);
            params.push(val_ty);
            next_wasm_local += 1;
        }
    }

    let ret_ty = body.locals[LocalId::RETURN_PLACE.index()].ty;
    let results = match ty_to_valtype(&body.name, ret_ty)? {
        Some(val_ty) => {
            local_map[LocalId::RETURN_PLACE.index()] = Some(next_wasm_local);
            non_param_locals.push(val_ty);
            next_wasm_local += 1;
            vec![val_ty]
        }
        None => Vec::new(),
    };

    for idx in (body.arg_count + 1)..body.locals.len() {
        let decl_ty = body.locals[idx].ty;
        if is_aggregate_ty(decl_ty) {
            let layout = layout_info.ty_layout(&body.name, decl_ty)?;
            let align = (layout.align as u32).max(1);
            let offset = align_u32(frame_size, align)?;
            frame_offsets[idx] = Some(offset);
            frame_size = offset.checked_add(layout.size as u32).ok_or_else(|| {
                WasmEmitError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "stack frame size overflowed u32".to_owned(),
                }
            })?;
            max_align = max_align.max(align);
        } else if let Some(val_ty) = ty_to_valtype(&body.name, decl_ty)? {
            local_map[idx] = Some(next_wasm_local);
            non_param_locals.push(val_ty);
            next_wasm_local += 1;
        }
    }

    let frame_size = if frame_size > 0 {
        align_u32(frame_size, max_align.max(4))?
    } else {
        0
    };
    let fp_local = if frame_size > 0 {
        let idx = next_wasm_local;
        non_param_locals.push(ValType::I32);
        next_wasm_local += 1;
        Some(idx)
    } else {
        None
    };

    let use_dispatch = needs_dispatch_loop(body);
    let pc_local = if use_dispatch {
        let idx = next_wasm_local;
        non_param_locals.push(ValType::I32);
        next_wasm_local += 1;
        Some(idx)
    } else {
        None
    };

    let mut ctx = LowerCtx {
        body,
        fn_map,
        all_bodies,
        layout_info,
        local_map,
        frame_offsets,
        fp_local,
        frame_size,
        pc_local,
        non_param_locals,
        next_wasm_local,
        scratch_i32: [None; 3],
        scratch_i64: [None; 3],
        instrs: Vec::new(),
    };

    if frame_size > 0
        && let Some(fp) = fp_local
    {
        emit_stack_prologue(fp, frame_size, &mut ctx.instrs);
    }

    if !use_dispatch {
        let bb = &body.basic_blocks[0];
        for stmt in &bb.statements {
            ctx.lower_statement(&stmt.kind)?;
        }
        if let Some(term) = &bb.terminator {
            ctx.lower_terminator(&term.kind, None)?;
        }
    } else {
        let n = body.basic_blocks.len();
        let pc = pc_local.unwrap();
        ctx.emit(WasmInstr::I32Const(0));
        ctx.emit(WasmInstr::LocalSet(pc));
        ctx.emit(WasmInstr::Loop(BlockType::Empty));
        ctx.emit(WasmInstr::Block(BlockType::Empty));
        for _ in 0..n {
            ctx.emit(WasmInstr::Block(BlockType::Empty));
        }
        ctx.emit(WasmInstr::LocalGet(pc));
        let targets: Vec<u32> = (0..n as u32).collect();
        ctx.emit(WasmInstr::BrTable(targets, n as u32));

        for (bb_idx, bb) in body.basic_blocks.iter().enumerate() {
            ctx.emit(WasmInstr::End);
            let dispatch_depth = (n - bb_idx) as u32;
            for stmt in &bb.statements {
                ctx.lower_statement(&stmt.kind)?;
            }
            if let Some(term) = &bb.terminator {
                ctx.lower_terminator(&term.kind, Some(dispatch_depth))?;
            } else {
                ctx.emit(WasmInstr::Unreachable);
            }
        }
        ctx.emit(WasmInstr::End); // end $exit
        ctx.emit(WasmInstr::Unreachable);
        ctx.emit(WasmInstr::End); // end $dispatch
        ctx.emit(WasmInstr::Unreachable);
    }

    Ok(WasmFunc {
        name: body.name.clone(),
        type_index,
        params,
        results,
        locals: ctx.non_param_locals,
        body: ctx.instrs,
    })
}

pub(super) fn needs_dispatch_loop(body: &Body) -> bool {
    if body.basic_blocks.len() != 1 {
        return true;
    }
    !matches!(
        body.basic_blocks[0].terminator.as_ref().map(|t| &t.kind),
        Some(TerminatorKind::Return | TerminatorKind::Unreachable)
    )
}
