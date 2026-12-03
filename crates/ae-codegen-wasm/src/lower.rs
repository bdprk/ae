//! Pure-MIR (`ae_mir::Body`) to WebAssembly 1.0 lowering.

use std::collections::BTreeMap;

use ae_mir::{
    AggregateKind, BasicBlockId, BinOp, Body, CastKind, ConstValue, LocalId, Operand, Place,
    Rvalue, StatementKind, TerminatorKind, UnOp, validate,
};
use ae_ty::{DefId, FloatTy, TyKind};

use crate::WasmEmitError;
use crate::arith::{
    emit_cast_op, emit_checked_int_binop, emit_int_const, emit_simple_binop, emit_unop_op,
    int_to_valtype,
};
use crate::encode::{
    BlockType, FuncType, ValType, WasmExport, WasmFunc, WasmGlobal, WasmInstr, WasmMemory,
    WasmModule,
};
use crate::mem::{
    INITIAL_STACK_POINTER, ModuleLayoutInfo, align_u32, emit_memcpy, emit_stack_epilogue,
    emit_stack_prologue, is_aggregate_ty, load_instr_for_scalar, place_ty, store_instr_for_scalar,
};

/// Lowers a slice of MIR bodies into a [`WasmModule`].
pub fn lower_module(bodies: &[Body]) -> Result<WasmModule, WasmEmitError> {
    if bodies.is_empty() {
        return Err(WasmEmitError::EmptyModule);
    }

    let mut fn_map = BTreeMap::new();
    for (idx, body) in bodies.iter().enumerate() {
        if let Err(errors) = validate(body) {
            return Err(WasmEmitError::InvalidMir {
                body_name: body.name.clone(),
                errors,
            });
        }
        if let Some(def_id) = body.def {
            fn_map.insert(def_id, idx as u32);
        }
    }

    let mut types: Vec<FuncType> = Vec::new();
    let mut type_map: BTreeMap<usize, u32> = BTreeMap::new();
    let mut funcs = Vec::with_capacity(bodies.len());
    let mut exports = Vec::with_capacity(bodies.len());

    for (idx, body) in bodies.iter().enumerate() {
        let sig = body_signature(body)?;
        let type_index = intern_func_type(&mut types, sig);
        type_map.insert(idx, type_index);
    }

    let layout_info = ModuleLayoutInfo::from_bodies(bodies);

    for (idx, body) in bodies.iter().enumerate() {
        let func = lower_body(body, type_map[&idx], &fn_map, bodies, &layout_info)?;
        let export_name = body.exposure.clone().unwrap_or_else(|| body.name.clone());
        exports.push(WasmExport {
            name: export_name,
            func_index: idx as u32,
        });
        funcs.push(func);
    }

    let (memory, globals) = if layout_info.uses_linear_memory {
        (
            Some(WasmMemory {
                initial_pages: 1,
                max_pages: None,
                export_name: Some("memory".to_owned()),
            }),
            vec![WasmGlobal {
                name: Some("sp".to_owned()),
                val_type: ValType::I32,
                mutable: true,
                init: WasmInstr::I32Const(INITIAL_STACK_POINTER),
            }],
        )
    } else {
        (None, Vec::new())
    };

    Ok(WasmModule {
        types,
        funcs,
        memory,
        globals,
        exports,
    })
}

fn intern_func_type(types: &mut Vec<FuncType>, sig: FuncType) -> u32 {
    if let Some(pos) = types.iter().position(|t| t == &sig) {
        return pos as u32;
    }
    let idx = types.len() as u32;
    types.push(sig);
    idx
}

fn body_signature(body: &Body) -> Result<FuncType, WasmEmitError> {
    let mut params = Vec::new();
    for arg_idx in 1..=body.arg_count {
        let ty = body.locals[arg_idx].ty;
        if let Some(val_ty) = ty_to_valtype(&body.name, ty)? {
            params.push(val_ty);
        }
    }
    let ret_ty = body.locals[LocalId::RETURN_PLACE.index()].ty;
    let results = match ty_to_valtype(&body.name, ret_ty)? {
        Some(val_ty) => vec![val_ty],
        None => Vec::new(),
    };
    Ok(FuncType { params, results })
}

fn ty_to_valtype(body_name: &str, ty: TyKind) -> Result<Option<ValType>, WasmEmitError> {
    match ty {
        TyKind::Unit => Ok(None),
        TyKind::Bool | TyKind::Char => Ok(Some(ValType::I32)),
        TyKind::Int(int_ty) => Ok(Some(int_to_valtype(int_ty))),
        TyKind::Float(FloatTy::F32) => Ok(Some(ValType::F32)),
        TyKind::Float(FloatTy::F64) => Ok(Some(ValType::F64)),
        other => Err(WasmEmitError::UnsupportedType {
            body_name: body_name.to_owned(),
            detail: format!("{other:?}"),
        }),
    }
}

struct LowerCtx<'a> {
    body: &'a Body,
    fn_map: &'a BTreeMap<DefId, u32>,
    all_bodies: &'a [Body],
    layout_info: &'a ModuleLayoutInfo,
    local_map: Vec<Option<u32>>,
    frame_offsets: Vec<Option<u32>>,
    fp_local: Option<u32>,
    frame_size: u32,
    pc_local: Option<u32>,
    non_param_locals: Vec<ValType>,
    next_wasm_local: u32,
    scratch_i32: [Option<u32>; 3],
    scratch_i64: [Option<u32>; 3],
    instrs: Vec<WasmInstr>,
}

impl<'a> LowerCtx<'a> {
    fn emit(&mut self, instr: WasmInstr) {
        self.instrs.push(instr);
    }

    fn scratch_local(&mut self, val_ty: ValType, slot: usize) -> u32 {
        let cache = match val_ty {
            ValType::I32 => &mut self.scratch_i32[slot],
            ValType::I64 => &mut self.scratch_i64[slot],
            _ => unreachable!("scratch_local only supports I32 and I64"),
        };
        if let Some(idx) = *cache {
            return idx;
        }
        let idx = self.next_wasm_local;
        self.next_wasm_local += 1;
        self.non_param_locals.push(val_ty);
        *cache = Some(idx);
        idx
    }

    fn err_feature(&self, detail: impl Into<String>) -> WasmEmitError {
        WasmEmitError::UnsupportedFeature {
            body_name: self.body.name.clone(),
            detail: detail.into(),
        }
    }

    fn check_bare_place(&self, place: &Place) -> Result<LocalId, WasmEmitError> {
        if !place.projection.is_empty() {
            return Err(self.err_feature("place projections are not supported"));
        }
        Ok(place.local)
    }

    fn operand_ty(&self, op: &Operand) -> Result<TyKind, WasmEmitError> {
        match op {
            Operand::Copy(p) | Operand::Move(p) => place_ty(self.body, self.layout_info, p),
            Operand::Constant(c) => Ok(c.ty),
        }
    }

    fn emit_place_addr(&mut self, place: &Place) -> Result<(u32, TyKind), WasmEmitError> {
        crate::mem::emit_place_addr(
            self.body,
            self.layout_info,
            &self.local_map,
            &self.frame_offsets,
            self.fp_local,
            place,
            &mut self.instrs,
        )
    }

    fn lower_operand(&mut self, op: &Operand) -> Result<(), WasmEmitError> {
        match op {
            Operand::Copy(place) | Operand::Move(place) => {
                if place.projection.is_empty() && self.frame_offsets[place.local.index()].is_none() {
                    if let Some(wasm_idx) = self.local_map[place.local.index()] {
                        self.emit(WasmInstr::LocalGet(wasm_idx));
                    }
                    return Ok(());
                }
                let (offset, leaf_ty) = self.emit_place_addr(place)?;
                if leaf_ty == TyKind::Unit {
                    self.emit(WasmInstr::Drop);
                } else {
                    let load = load_instr_for_scalar(&self.body.name, leaf_ty, offset)?;
                    self.emit(load);
                }
                Ok(())
            }
            Operand::Constant(c) => match &c.value {
                ConstValue::Unit => Ok(()),
                ConstValue::Bool(b) => {
                    self.emit(WasmInstr::I32Const(i32::from(*b)));
                    Ok(())
                }
                ConstValue::Char(ch) => {
                    self.emit(WasmInstr::I32Const(*ch as i32));
                    Ok(())
                }
                ConstValue::Int(val) => {
                    match c.ty {
                        TyKind::Int(int_ty) => emit_int_const(int_ty, *val, &mut self.instrs),
                        _ => return Err(self.err_feature("integer constant with non-integer type")),
                    }
                    Ok(())
                }
                ConstValue::Float(cf) => {
                    match ty_to_valtype(&self.body.name, c.ty)? {
                        Some(ValType::F32) => self.emit(WasmInstr::F32Const(cf.to_f64() as f32)),
                        Some(ValType::F64) => self.emit(WasmInstr::F64Const(cf.to_f64())),
                        _ => return Err(self.err_feature("float constant with non-float type")),
                    }
                    Ok(())
                }
                ConstValue::String(_) => Err(self.err_feature("string constants are not supported")),
                ConstValue::FnDef(_) => Err(self.err_feature("function item values are not supported")),
            },
        }
    }

    fn lower_rvalue(&mut self, rvalue: &Rvalue) -> Result<(), WasmEmitError> {
        match rvalue {
            Rvalue::Use(op) => self.lower_operand(op),
            Rvalue::BinaryOp(op, lhs, rhs) => self.lower_binop(*op, lhs, rhs),
            Rvalue::UnaryOp(op, operand) => self.lower_unop(*op, operand),
            Rvalue::Cast(kind, operand, target_ty) => self.lower_cast(*kind, operand, *target_ty),
            Rvalue::Len(place) => {
                if let TyKind::ArrayOf(_, len) = place_ty(self.body, self.layout_info, place)? {
                    self.emit(WasmInstr::I32Const(len as i32));
                    Ok(())
                } else {
                    Err(self.err_feature("Len is only supported on fixed arrays"))
                }
            }
            _ => Err(self.err_feature(format!("unsupported rvalue: {rvalue:?}"))),
        }
    }

    fn lower_binop(&mut self, op: BinOp, lhs: &Operand, rhs: &Operand) -> Result<(), WasmEmitError> {
        let lhs_ty = self.operand_ty(lhs)?;
        let val_ty = ty_to_valtype(&self.body.name, lhs_ty)?
            .ok_or_else(|| self.err_feature("binary op on unit type"))?;

        if let TyKind::Int(int_ty) = lhs_ty
            && matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem)
        {
            let lhs_tmp = self.scratch_local(val_ty, 0);
            let rhs_tmp = self.scratch_local(val_ty, 1);
            let res_tmp = self.scratch_local(val_ty, 2);
            self.lower_operand(lhs)?;
            self.emit(WasmInstr::LocalSet(lhs_tmp));
            self.lower_operand(rhs)?;
            self.emit(WasmInstr::LocalSet(rhs_tmp));
            emit_checked_int_binop(int_ty, op, lhs_tmp, rhs_tmp, res_tmp, &mut self.instrs);
            return Ok(());
        }

        self.lower_operand(lhs)?;
        self.lower_operand(rhs)?;
        emit_simple_binop(&self.body.name, op, lhs_ty, val_ty, &mut self.instrs)
    }

    fn lower_unop(&mut self, op: UnOp, operand: &Operand) -> Result<(), WasmEmitError> {
        let op_ty = self.operand_ty(operand)?;
        let val_ty = ty_to_valtype(&self.body.name, op_ty)?
            .ok_or_else(|| self.err_feature("unary op on unit type"))?;
        let val_tmp = if matches!((op, op_ty), (UnOp::Neg, TyKind::Int(_))) {
            Some(self.scratch_local(val_ty, 0))
        } else {
            None
        };
        self.lower_operand(operand)?;
        emit_unop_op(&self.body.name, op, op_ty, val_ty, val_tmp, &mut self.instrs)
    }

    fn lower_cast(
        &mut self,
        kind: CastKind,
        operand: &Operand,
        target_ty: TyKind,
    ) -> Result<(), WasmEmitError> {
        let src_ty = self.operand_ty(operand)?;
        let src_val = ty_to_valtype(&self.body.name, src_ty)?
            .ok_or_else(|| self.err_feature("cast from unit type"))?;
        let dst_val = ty_to_valtype(&self.body.name, target_ty)?
            .ok_or_else(|| self.err_feature("cast to unit type"))?;

        self.lower_operand(operand)?;
        emit_cast_op(
            &self.body.name,
            kind,
            src_ty,
            target_ty,
            src_val,
            dst_val,
            &mut self.instrs,
        )
    }

    fn lower_statement(&mut self, stmt: &StatementKind) -> Result<(), WasmEmitError> {
        match stmt {
            StatementKind::Assign(place, rvalue) => self.lower_assign(place, rvalue),
            StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => Ok(()),
            StatementKind::Drop(_) => Err(self.err_feature("statement Drop is not supported")),
            StatementKind::SetDiscriminant { .. } => {
                Err(self.err_feature("SetDiscriminant is not supported"))
            }
        }
    }

    fn lower_assign(&mut self, place: &Place, rvalue: &Rvalue) -> Result<(), WasmEmitError> {
        if let Rvalue::Aggregate(kind, ops) = rvalue {
            return self.lower_aggregate_assign(place, *kind, ops);
        }
        let dst_ty = place_ty(self.body, self.layout_info, place)?;
        if is_aggregate_ty(dst_ty) {
            let src_place = match rvalue {
                Rvalue::Use(Operand::Copy(p) | Operand::Move(p)) => p,
                _ => return Err(self.err_feature(format!("unsupported aggregate assign: {rvalue:?}"))),
            };
            let size = self.layout_info.ty_layout(&self.body.name, dst_ty)?.size as u32;
            let dst_tmp = self.scratch_local(ValType::I32, 0);
            let src_tmp = self.scratch_local(ValType::I32, 1);
            let (dst_off, _) = self.emit_place_addr(place)?;
            if dst_off != 0 {
                self.emit(WasmInstr::I32Const(dst_off as i32));
                self.emit(WasmInstr::I32Add);
            }
            self.emit(WasmInstr::LocalSet(dst_tmp));
            let (src_off, _) = self.emit_place_addr(src_place)?;
            if src_off != 0 {
                self.emit(WasmInstr::I32Const(src_off as i32));
                self.emit(WasmInstr::I32Add);
            }
            self.emit(WasmInstr::LocalSet(src_tmp));
            emit_memcpy(dst_tmp, src_tmp, size, &mut self.instrs);
            return Ok(());
        }
        if !place.projection.is_empty() || self.frame_offsets[place.local.index()].is_some() {
            let (offset, leaf_ty) = self.emit_place_addr(place)?;
            self.lower_rvalue(rvalue)?;
            if leaf_ty == TyKind::Unit {
                self.emit(WasmInstr::Drop);
            } else {
                let store = store_instr_for_scalar(&self.body.name, leaf_ty, offset)?;
                self.emit(store);
            }
            return Ok(());
        }
        self.lower_rvalue(rvalue)?;
        if let Some(wasm_idx) = self.local_map[place.local.index()] {
            self.emit(WasmInstr::LocalSet(wasm_idx));
        }
        Ok(())
    }

    fn lower_aggregate_assign(
        &mut self,
        place: &Place,
        kind: AggregateKind,
        ops: &[Operand],
    ) -> Result<(), WasmEmitError> {
        let (base_off, _) = self.emit_place_addr(place)?;
        let base_tmp = self.scratch_local(ValType::I32, 2);
        self.emit(WasmInstr::LocalSet(base_tmp));
        let entries: Vec<(u32, TyKind)> = match kind {
            AggregateKind::Array(elem_ty, _) => {
                let elem_layout = self.layout_info.ty_layout(&self.body.name, elem_ty)?;
                let stride = elem_layout.stride().map_err(|e| WasmEmitError::UnsupportedType {
                    body_name: self.body.name.clone(),
                    detail: format!("array stride error: {e}"),
                })? as u32;
                (0..ops.len()).map(|i| (i as u32 * stride, elem_ty)).collect()
            }
            AggregateKind::Struct(sid) => {
                let (sl, fields) = self.layout_info.struct_layout_of(&self.body.name, sid)?;
                sl.field_offsets.into_iter().map(|o| o as u32).zip(fields).collect()
            }
            _ => return Err(self.err_feature(format!("unsupported aggregate kind: {kind:?}"))),
        };
        if ops.len() != entries.len() {
            return Err(self.err_feature("aggregate operand count mismatch"));
        }
        for (op, (rel_off, elem_ty)) in ops.iter().zip(entries) {
            let total_off = base_off + rel_off;
            if is_aggregate_ty(elem_ty) {
                let src_place = match op {
                    Operand::Copy(p) | Operand::Move(p) => p,
                    _ => return Err(self.err_feature("nested aggregate operand must be a place")),
                };
                let size = self.layout_info.ty_layout(&self.body.name, elem_ty)?.size as u32;
                let dst_tmp = self.scratch_local(ValType::I32, 0);
                let src_tmp = self.scratch_local(ValType::I32, 1);
                self.emit(WasmInstr::LocalGet(base_tmp));
                if total_off != 0 {
                    self.emit(WasmInstr::I32Const(total_off as i32));
                    self.emit(WasmInstr::I32Add);
                }
                self.emit(WasmInstr::LocalSet(dst_tmp));
                let (src_off, _) = self.emit_place_addr(src_place)?;
                if src_off != 0 {
                    self.emit(WasmInstr::I32Const(src_off as i32));
                    self.emit(WasmInstr::I32Add);
                }
                self.emit(WasmInstr::LocalSet(src_tmp));
                emit_memcpy(dst_tmp, src_tmp, size, &mut self.instrs);
            } else if elem_ty == TyKind::Unit {
                self.lower_operand(op)?;
            } else {
                self.emit(WasmInstr::LocalGet(base_tmp));
                self.lower_operand(op)?;
                let store = store_instr_for_scalar(&self.body.name, elem_ty, total_off)?;
                self.emit(store);
            }
        }
        Ok(())
    }

    fn emit_jump(&mut self, target: BasicBlockId, dispatch_depth: u32) -> Result<(), WasmEmitError> {
        let pc = self
            .pc_local
            .ok_or_else(|| self.err_feature("jump emitted without dispatch loop"))?;
        self.emit(WasmInstr::I32Const(target.0 as i32));
        self.emit(WasmInstr::LocalSet(pc));
        self.emit(WasmInstr::Br(dispatch_depth));
        Ok(())
    }

    fn lower_terminator(&mut self, term: &TerminatorKind, dispatch_depth: Option<u32>) -> Result<(), WasmEmitError> {
        match term {
            TerminatorKind::Return => {
                if self.frame_size > 0
                    && let Some(fp) = self.fp_local
                {
                    emit_stack_epilogue(fp, self.frame_size, &mut self.instrs);
                }
                if let Some(ret_idx) = self.local_map[LocalId::RETURN_PLACE.index()] {
                    self.emit(WasmInstr::LocalGet(ret_idx));
                }
                self.emit(WasmInstr::Return);
                Ok(())
            }
            TerminatorKind::Unreachable => {
                self.emit(WasmInstr::Unreachable);
                Ok(())
            }
            TerminatorKind::Goto { target } => {
                let depth = dispatch_depth.ok_or_else(|| self.err_feature("goto outside dispatch"))?;
                self.emit_jump(*target, depth)
            }
            TerminatorKind::Assert { cond, expected, target, .. } => {
                self.lower_operand(cond)?;
                if *expected {
                    self.emit(WasmInstr::I32Eqz);
                }
                self.emit(WasmInstr::If(BlockType::Empty));
                self.emit(WasmInstr::Unreachable);
                self.emit(WasmInstr::End);
                if let Some(depth) = dispatch_depth {
                    self.emit_jump(*target, depth)?;
                }
                Ok(())
            }
            TerminatorKind::SwitchInt { discr, targets } => {
                let depth = dispatch_depth.ok_or_else(|| self.err_feature("switch outside dispatch"))?;
                let discr_ty = self.operand_ty(discr)?;
                let discr_val = ty_to_valtype(&self.body.name, discr_ty)?
                    .ok_or_else(|| self.err_feature("SwitchInt on unit type"))?;
                for &(val, target) in &targets.cases {
                    self.lower_operand(discr)?;
                    match discr_val {
                        ValType::I32 => {
                            self.emit(WasmInstr::I32Const(val as i32));
                            self.emit(WasmInstr::I32Eq);
                        }
                        ValType::I64 => {
                            self.emit(WasmInstr::I64Const(val as i64));
                            self.emit(WasmInstr::I64Eq);
                        }
                        _ => return Err(self.err_feature("SwitchInt on non-integer type")),
                    }
                    self.emit(WasmInstr::If(BlockType::Empty));
                    self.emit_jump(target, depth + 1)?;
                    self.emit(WasmInstr::End);
                }
                self.emit_jump(targets.otherwise, depth)
            }
            TerminatorKind::Call { func, args, destination, target } => {
                let callee_def = match func {
                    Operand::Constant(c) => match c.value {
                        ConstValue::FnDef(def_id) => def_id,
                        _ => return Err(self.err_feature("indirect or non-function call is not supported")),
                    },
                    _ => return Err(self.err_feature("indirect function call is not supported")),
                };
                let &callee_idx = self.fn_map.get(&callee_def).ok_or_else(|| WasmEmitError::UnresolvedCall {
                    body_name: self.body.name.clone(),
                    def_id: callee_def,
                })?;
                for arg in args {
                    self.lower_operand(arg)?;
                }
                self.emit(WasmInstr::Call(callee_idx));

                let callee_ret = self.all_bodies[callee_idx as usize].locals[LocalId::RETURN_PLACE.index()].ty;
                let callee_has_val = ty_to_valtype(&self.body.name, callee_ret)?.is_some();
                let dest_local = self.check_bare_place(destination)?;
                if callee_has_val {
                    if let Some(dest_idx) = self.local_map[dest_local.index()] {
                        self.emit(WasmInstr::LocalSet(dest_idx));
                    } else {
                        self.emit(WasmInstr::Drop);
                    }
                }

                match target {
                    Some(next_bb) => {
                        let depth = dispatch_depth.ok_or_else(|| self.err_feature("call target outside dispatch"))?;
                        self.emit_jump(*next_bb, depth)
                    }
                    None => {
                        self.emit(WasmInstr::Unreachable);
                        Ok(())
                    }
                }
            }
            TerminatorKind::Drop { target, .. } => {
                let depth = dispatch_depth.ok_or_else(|| self.err_feature("drop outside dispatch"))?;
                self.emit_jump(*target, depth)
            }
        }
    }
}

fn lower_body(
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

fn needs_dispatch_loop(body: &Body) -> bool {
    if body.basic_blocks.len() != 1 {
        return true;
    }
    !matches!(
        body.basic_blocks[0].terminator.as_ref().map(|t| &t.kind),
        Some(TerminatorKind::Return | TerminatorKind::Unreachable)
    )
}
