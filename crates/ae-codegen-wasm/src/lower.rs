//! Pure-MIR (`ae_mir::Body`) to WebAssembly 1.0 lowering.

use std::collections::BTreeMap;

use ae_mir::{
    BasicBlockId, BinOp, Body, CastKind, ConstValue, LocalId, Operand, Place, Rvalue,
    StatementKind, TerminatorKind, UnOp, validate,
};
use ae_ty::{DefId, FloatTy, TyKind};

use crate::{WasmEmitError, WasmEmitOptions};
use crate::arith::{
    emit_cast_op, emit_checked_int_binop, emit_int_const, emit_simple_binop, emit_unop_op,
    int_to_valtype,
};
use crate::encode::{
    BlockType, FuncType, ValType, WasmExport, WasmFunc, WasmGlobal, WasmInstr, WasmMemory,
    WasmModule,
};
use crate::mem::{
    INITIAL_STACK_POINTER, ModuleLayoutInfo, align_u32, emit_stack_epilogue, emit_stack_prologue,
    is_aggregate_ty, load_instr_for_scalar, place_ty, store_instr_for_scalar,
};

/// Lowers a slice of MIR bodies into a [`WasmModule`] using default options.
pub fn lower_module(bodies: &[Body]) -> Result<WasmModule, WasmEmitError> {
    lower_module_with_options(bodies, WasmEmitOptions::default())
}

/// Lowers a slice of MIR bodies into a [`WasmModule`] with explicit emission options.
pub fn lower_module_with_options(
    bodies: &[Body],
    options: WasmEmitOptions,
) -> Result<WasmModule, WasmEmitError> {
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

    if options.wasi_start {
        crate::wasi::maybe_append_wasi_start(&mut types, &mut funcs, &mut exports);
    }

    let (memory, globals) = if layout_info.uses_linear_memory {
        (
            Some(WasmMemory {
                initial_pages: 1,
                max_pages: None,
                export_name: options.export_memory.then(|| "memory".to_owned()),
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
        data: Vec::new(),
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
        if is_aggregate_ty(ty) {
            params.push(ValType::I32);
        } else if let Some(val_ty) = ty_to_valtype(&body.name, ty)? {
            params.push(val_ty);
        }
    }
    let ret_ty = body.locals[LocalId::RETURN_PLACE.index()].ty;
    // Aggregate return storage belongs to the caller, passed last.
    if is_aggregate_ty(ret_ty) {
        params.push(ValType::I32);
        return Ok(FuncType { params, results: Vec::new() });
    }
    let results = match ty_to_valtype(&body.name, ret_ty)? {
        Some(val_ty) => vec![val_ty],
        None => Vec::new(),
    };
    Ok(FuncType { params, results })
}

fn ty_to_valtype(body_name: &str, ty: TyKind) -> Result<Option<ValType>, WasmEmitError> {
    match ty {
        TyKind::Unit => Ok(None),
        TyKind::Bool | TyKind::Char | TyKind::StructRef(_) | TyKind::StructMut(_) => Ok(Some(ValType::I32)),
        TyKind::Int(int_ty) => Ok(Some(int_to_valtype(int_ty))),
        TyKind::Float(FloatTy::F32) => Ok(Some(ValType::F32)),
        TyKind::Float(FloatTy::F64) => Ok(Some(ValType::F64)),
        other => Err(WasmEmitError::UnsupportedType {
            body_name: body_name.to_owned(),
            detail: format!("{other:?}"),
        }),
    }
}

pub(crate) struct LowerCtx<'a> {
    pub(crate) body: &'a Body,
    fn_map: &'a BTreeMap<DefId, u32>,
    all_bodies: &'a [Body],
    pub(crate) layout_info: &'a ModuleLayoutInfo,
    local_map: Vec<Option<u32>>,
    frame_offsets: Vec<Option<u32>>,
    fp_local: Option<u32>,
    frame_size: u32,
    pc_local: Option<u32>,
    non_param_locals: Vec<ValType>,
    next_wasm_local: u32,
    scratch_i32: [Option<u32>; 3],
    scratch_i64: [Option<u32>; 3],
    pub(crate) instrs: Vec<WasmInstr>,
}

impl<'a> LowerCtx<'a> {
    pub(crate) fn emit(&mut self, instr: WasmInstr) {
        self.instrs.push(instr);
    }

    pub(crate) fn scratch_local(&mut self, val_ty: ValType, slot: usize) -> u32 {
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

    pub(crate) fn err_feature(&self, detail: impl Into<String>) -> WasmEmitError {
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

    pub(crate) fn emit_place_addr(&mut self, place: &Place) -> Result<(u32, TyKind), WasmEmitError> {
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

    pub(crate) fn lower_operand(&mut self, op: &Operand) -> Result<(), WasmEmitError> {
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
            Rvalue::Ref { place, .. } => {
                let target = place_ty(self.body, self.layout_info, place)?;
                if !matches!(target, TyKind::Struct(_)) {
                    return Err(self.err_feature("expected a struct borrow"));
                }
                self.aggregate_address(place, target)
            }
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
            StatementKind::Drop(place) => {
                let ty = place_ty(self.body, self.layout_info, place)?;
                let _ = self.layout_info.ty_layout(&self.body.name, ty)?;
                Ok(())
            }
            StatementKind::SetDiscriminant { place, variant_index } => {
                self.lower_set_discriminant(place, *variant_index)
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
            return self.lower_aggregate_copy(place, src_place, dst_ty);
        }
        if !place.projection.is_empty() || self.frame_offsets[place.local.index()].is_some() {
            let (offset, leaf_ty) = self.emit_place_addr(place)?;
            if let Rvalue::Discriminant(src_place) = rvalue {
                self.lower_discriminant(src_place, dst_ty)?;
            } else {
                self.lower_rvalue(rvalue)?;
            }
            if leaf_ty == TyKind::Unit {
                self.emit(WasmInstr::Drop);
            } else {
                let store = store_instr_for_scalar(&self.body.name, leaf_ty, offset)?;
                self.emit(store);
            }
            return Ok(());
        }
        if let Rvalue::Discriminant(src_place) = rvalue {
            self.lower_discriminant(src_place, dst_ty)?;
        } else {
            self.lower_rvalue(rvalue)?;
        }
        if let Some(wasm_idx) = self.local_map[place.local.index()] {
            self.emit(WasmInstr::LocalSet(wasm_idx));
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

    fn aggregate_address(&mut self, place: &Place, expected: TyKind) -> Result<(), WasmEmitError> {
        let (offset, actual) = self.emit_place_addr(place)?;
        if actual != expected {
            return Err(self.err_feature("aggregate call type mismatch"));
        }
        if offset != 0 {
            self.emit(WasmInstr::I32Const(offset as i32));
            self.emit(WasmInstr::I32Add);
        }
        Ok(())
    }

    fn lower_terminator(&mut self, term: &TerminatorKind, dispatch_depth: Option<u32>) -> Result<(), WasmEmitError> {
        match term {
            TerminatorKind::Return => {
                if is_aggregate_ty(self.body.locals[0].ty) {
                    self.copy_parameter(0)?;
                }
                if self.frame_size > 0
                    && let Some(fp) = self.fp_local
                {
                    emit_stack_epilogue(fp, self.frame_size, &mut self.instrs);
                }
                if let Some(ret_idx) = self.local_map[0] && !is_aggregate_ty(self.body.locals[0].ty) {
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
                let &callee_idx = self.fn_map.get(&callee_def).ok_or_else(|| {
                    if let Some(name) = self
                        .body
                        .meta
                        .intrinsics
                        .get(&callee_def)
                        .or_else(|| self.body.meta.externs.get(&callee_def))
                    {
                        return WasmEmitError::UnsupportedFeature {
                            body_name: self.body.name.clone(),
                            detail: format!(
                                "intrinsic `{name}` is not available in the WebAssembly backend"
                            ),
                        };
                    }
                    WasmEmitError::UnresolvedCall {
                        body_name: self.body.name.clone(),
                        def_id: callee_def,
                    }
                })?;
                let callee = &self.all_bodies[callee_idx as usize];
                if args.len() != callee.arg_count {
                    return Err(self.err_feature("call argument count mismatch"));
                }
                for (arg, param) in args.iter().zip(&callee.locals[1..]) {
                    if is_aggregate_ty(param.ty) {
                        let (Operand::Copy(place) | Operand::Move(place)) = arg else {
                            return Err(self.err_feature("expected aggregate argument place"));
                        };
                        self.aggregate_address(place, param.ty)?;
                    } else {
                        self.lower_operand(arg)?;
                    }
                }
                let ret = callee.locals[0].ty;
                if is_aggregate_ty(ret) {
                    self.aggregate_address(destination, ret)?;
                }
                self.emit(WasmInstr::Call(callee_idx));
                if !is_aggregate_ty(ret) && ty_to_valtype(&self.body.name, ret)?.is_some() {
                    let dest_local = self.check_bare_place(destination)?;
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

mod dispatch;
use dispatch::*;
