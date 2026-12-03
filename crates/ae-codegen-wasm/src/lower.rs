//! Pure-MIR (`ae_mir::Body`) to WebAssembly 1.0 lowering.

use std::collections::BTreeMap;

use ae_mir::{
    BasicBlockId, BinOp, Body, CastKind, ConstValue, LocalId, Operand, Place, Rvalue, StatementKind,
    TerminatorKind, UnOp, validate,
};
use ae_ty::{DefId, FloatTy, TyKind};

use crate::WasmEmitError;
use crate::arith::{
    emit_checked_int_binop, emit_checked_int_neg, emit_int_const, emit_int_normalize, int_bits,
    int_to_valtype,
};
use crate::encode::{BlockType, FuncType, ValType, WasmExport, WasmFunc, WasmInstr, WasmModule};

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

    for (idx, body) in bodies.iter().enumerate() {
        let func = lower_body(body, type_map[&idx], &fn_map, bodies)?;
        let export_name = body.exposure.clone().unwrap_or_else(|| body.name.clone());
        exports.push(WasmExport {
            name: export_name,
            func_index: idx as u32,
        });
        funcs.push(func);
    }

    Ok(WasmModule {
        types,
        funcs,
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

fn is_signed_ty(ty: TyKind) -> bool {
    match ty {
        TyKind::Int(int_ty) => int_ty.signed(),
        _ => false,
    }
}

struct LowerCtx<'a> {
    body: &'a Body,
    fn_map: &'a BTreeMap<DefId, u32>,
    all_bodies: &'a [Body],
    local_map: Vec<Option<u32>>,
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

    fn local_ty(&self, local: LocalId) -> Result<TyKind, WasmEmitError> {
        self.body
            .local_decl(local)
            .map(|d| d.ty)
            .ok_or_else(|| self.err_feature(format!("invalid local _{}", local.0)))
    }

    fn operand_ty(&self, op: &Operand) -> Result<TyKind, WasmEmitError> {
        match op {
            Operand::Copy(p) | Operand::Move(p) => {
                let local = self.check_bare_place(p)?;
                self.local_ty(local)
            }
            Operand::Constant(c) => Ok(c.ty),
        }
    }

    fn lower_operand(&mut self, op: &Operand) -> Result<(), WasmEmitError> {
        match op {
            Operand::Copy(place) | Operand::Move(place) => {
                let local = self.check_bare_place(place)?;
                if let Some(wasm_idx) = self.local_map[local.index()] {
                    self.emit(WasmInstr::LocalGet(wasm_idx));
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

        let signed = is_signed_ty(lhs_ty);
        self.lower_operand(lhs)?;
        self.lower_operand(rhs)?;

        let instr = match (val_ty, op) {
            (ValType::I32, BinOp::BitXor) => WasmInstr::I32Xor,
            (ValType::I32, BinOp::BitAnd) => WasmInstr::I32And,
            (ValType::I32, BinOp::BitOr) => WasmInstr::I32Or,
            (ValType::I32, BinOp::Shl) => WasmInstr::I32Shl,
            (ValType::I32, BinOp::Shr) if signed => WasmInstr::I32ShrS,
            (ValType::I32, BinOp::Shr) => WasmInstr::I32ShrU,
            (ValType::I32, BinOp::Eq) => WasmInstr::I32Eq,
            (ValType::I32, BinOp::Ne) => WasmInstr::I32Ne,
            (ValType::I32, BinOp::Lt) if signed => WasmInstr::I32LtS,
            (ValType::I32, BinOp::Lt) => WasmInstr::I32LtU,
            (ValType::I32, BinOp::Le) if signed => WasmInstr::I32LeS,
            (ValType::I32, BinOp::Le) => WasmInstr::I32LeU,
            (ValType::I32, BinOp::Gt) if signed => WasmInstr::I32GtS,
            (ValType::I32, BinOp::Gt) => WasmInstr::I32GtU,
            (ValType::I32, BinOp::Ge) if signed => WasmInstr::I32GeS,
            (ValType::I32, BinOp::Ge) => WasmInstr::I32GeU,

            (ValType::I64, BinOp::BitXor) => WasmInstr::I64Xor,
            (ValType::I64, BinOp::BitAnd) => WasmInstr::I64And,
            (ValType::I64, BinOp::BitOr) => WasmInstr::I64Or,
            (ValType::I64, BinOp::Shl) => WasmInstr::I64Shl,
            (ValType::I64, BinOp::Shr) if signed => WasmInstr::I64ShrS,
            (ValType::I64, BinOp::Shr) => WasmInstr::I64ShrU,
            (ValType::I64, BinOp::Eq) => WasmInstr::I64Eq,
            (ValType::I64, BinOp::Ne) => WasmInstr::I64Ne,
            (ValType::I64, BinOp::Lt) if signed => WasmInstr::I64LtS,
            (ValType::I64, BinOp::Lt) => WasmInstr::I64LtU,
            (ValType::I64, BinOp::Le) if signed => WasmInstr::I64LeS,
            (ValType::I64, BinOp::Le) => WasmInstr::I64LeU,
            (ValType::I64, BinOp::Gt) if signed => WasmInstr::I64GtS,
            (ValType::I64, BinOp::Gt) => WasmInstr::I64GtU,
            (ValType::I64, BinOp::Ge) if signed => WasmInstr::I64GeS,
            (ValType::I64, BinOp::Ge) => WasmInstr::I64GeU,

            (ValType::F32, BinOp::Add) => WasmInstr::F32Add,
            (ValType::F32, BinOp::Sub) => WasmInstr::F32Sub,
            (ValType::F32, BinOp::Mul) => WasmInstr::F32Mul,
            (ValType::F32, BinOp::Div) => WasmInstr::F32Div,
            (ValType::F32, BinOp::Eq) => WasmInstr::F32Eq,
            (ValType::F32, BinOp::Ne) => WasmInstr::F32Ne,
            (ValType::F32, BinOp::Lt) => WasmInstr::F32Lt,
            (ValType::F32, BinOp::Le) => WasmInstr::F32Le,
            (ValType::F32, BinOp::Gt) => WasmInstr::F32Gt,
            (ValType::F32, BinOp::Ge) => WasmInstr::F32Ge,

            (ValType::F64, BinOp::Add) => WasmInstr::F64Add,
            (ValType::F64, BinOp::Sub) => WasmInstr::F64Sub,
            (ValType::F64, BinOp::Mul) => WasmInstr::F64Mul,
            (ValType::F64, BinOp::Div) => WasmInstr::F64Div,
            (ValType::F64, BinOp::Eq) => WasmInstr::F64Eq,
            (ValType::F64, BinOp::Ne) => WasmInstr::F64Ne,
            (ValType::F64, BinOp::Lt) => WasmInstr::F64Lt,
            (ValType::F64, BinOp::Le) => WasmInstr::F64Le,
            (ValType::F64, BinOp::Gt) => WasmInstr::F64Gt,
            (ValType::F64, BinOp::Ge) => WasmInstr::F64Ge,

            _ => return Err(self.err_feature(format!("unsupported binary op {op:?} on {val_ty:?}"))),
        };
        self.emit(instr);
        if op == BinOp::Shl
            && let TyKind::Int(int_ty) = lhs_ty
        {
            emit_int_normalize(int_ty, &mut self.instrs);
        }
        Ok(())
    }

    fn lower_unop(&mut self, op: UnOp, operand: &Operand) -> Result<(), WasmEmitError> {
        let op_ty = self.operand_ty(operand)?;
        let val_ty = ty_to_valtype(&self.body.name, op_ty)?
            .ok_or_else(|| self.err_feature("unary op on unit type"))?;
        match (op, op_ty, val_ty) {
            (UnOp::Neg, TyKind::Int(int_ty), _) => {
                let val_tmp = self.scratch_local(val_ty, 0);
                self.lower_operand(operand)?;
                self.emit(WasmInstr::LocalSet(val_tmp));
                emit_checked_int_neg(int_ty, val_tmp, &mut self.instrs);
            }
            (UnOp::Neg, _, ValType::F32) => {
                self.lower_operand(operand)?;
                self.emit(WasmInstr::F32Neg);
            }
            (UnOp::Neg, _, ValType::F64) => {
                self.lower_operand(operand)?;
                self.emit(WasmInstr::F64Neg);
            }
            (UnOp::Not, TyKind::Bool, ValType::I32) => {
                self.lower_operand(operand)?;
                self.emit(WasmInstr::I32Eqz);
            }
            (UnOp::Not, _, ValType::I32) => {
                self.lower_operand(operand)?;
                self.emit(WasmInstr::I32Const(-1));
                self.emit(WasmInstr::I32Xor);
                if let TyKind::Int(int_ty) = op_ty
                    && !int_ty.signed()
                    && int_bits(int_ty) < 32
                {
                    emit_int_normalize(int_ty, &mut self.instrs);
                }
            }
            (UnOp::Not, _, ValType::I64) => {
                self.lower_operand(operand)?;
                self.emit(WasmInstr::I64Const(-1));
                self.emit(WasmInstr::I64Xor);
            }
            _ => return Err(self.err_feature(format!("unsupported unary op {op:?} on {op_ty:?}"))),
        }
        Ok(())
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
        match (kind, src_val, dst_val) {
            (CastKind::IntToInt, ValType::I32, ValType::I64) => {
                self.emit(if is_signed_ty(src_ty) {
                    WasmInstr::I64ExtendI32S
                } else {
                    WasmInstr::I64ExtendI32U
                });
            }
            (CastKind::IntToInt, ValType::I64, ValType::I32) => {
                self.emit(WasmInstr::I32WrapI64);
                if let TyKind::Int(dst_int) = target_ty {
                    emit_int_normalize(dst_int, &mut self.instrs);
                }
            }
            (CastKind::IntToInt, a, b) if a == b => {
                if src_ty != target_ty
                    && let TyKind::Int(dst_int) = target_ty
                {
                    emit_int_normalize(dst_int, &mut self.instrs);
                }
            }
            (CastKind::IntToFloat, ValType::I32, ValType::F32) => self.emit(if is_signed_ty(src_ty) { WasmInstr::F32ConvertI32S } else { WasmInstr::F32ConvertI32U }),
            (CastKind::IntToFloat, ValType::I32, ValType::F64) => self.emit(if is_signed_ty(src_ty) { WasmInstr::F64ConvertI32S } else { WasmInstr::F64ConvertI32U }),
            (CastKind::IntToFloat, ValType::I64, ValType::F32) => self.emit(if is_signed_ty(src_ty) { WasmInstr::F32ConvertI64S } else { WasmInstr::F32ConvertI64U }),
            (CastKind::IntToFloat, ValType::I64, ValType::F64) => self.emit(if is_signed_ty(src_ty) { WasmInstr::F64ConvertI64S } else { WasmInstr::F64ConvertI64U }),
            (CastKind::FloatToInt, ValType::F32, ValType::I32) => {
                self.emit(if is_signed_ty(target_ty) { WasmInstr::I32TruncF32S } else { WasmInstr::I32TruncF32U });
                if let TyKind::Int(dst_int) = target_ty {
                    emit_int_normalize(dst_int, &mut self.instrs);
                }
            }
            (CastKind::FloatToInt, ValType::F64, ValType::I32) => {
                self.emit(if is_signed_ty(target_ty) { WasmInstr::I32TruncF64S } else { WasmInstr::I32TruncF64U });
                if let TyKind::Int(dst_int) = target_ty {
                    emit_int_normalize(dst_int, &mut self.instrs);
                }
            }
            (CastKind::FloatToInt, ValType::F32, ValType::I64) => self.emit(if is_signed_ty(target_ty) { WasmInstr::I64TruncF32S } else { WasmInstr::I64TruncF32U }),
            (CastKind::FloatToInt, ValType::F64, ValType::I64) => self.emit(if is_signed_ty(target_ty) { WasmInstr::I64TruncF64S } else { WasmInstr::I64TruncF64U }),
            (CastKind::FloatToFloat, ValType::F64, ValType::F32) => self.emit(WasmInstr::F32DemoteF64),
            (CastKind::FloatToFloat, ValType::F32, ValType::F64) => self.emit(WasmInstr::F64PromoteF32),
            (CastKind::FloatToFloat, a, b) if a == b => {}
            (CastKind::Misc, ValType::I32, ValType::I32) if target_ty == TyKind::Bool => {
                self.emit(WasmInstr::I32Const(0));
                self.emit(WasmInstr::I32Ne);
            }
            (CastKind::Misc, ValType::I32, ValType::I32) => {
                if let TyKind::Int(dst_int) = target_ty {
                    emit_int_normalize(dst_int, &mut self.instrs);
                }
            }
            (CastKind::Misc, ValType::I32, ValType::I64) => self.emit(WasmInstr::I64ExtendI32U),
            _ => return Err(self.err_feature(format!("unsupported cast {kind:?} from {src_ty:?} to {target_ty:?}"))),
        }
        Ok(())
    }

    fn lower_statement(&mut self, stmt: &StatementKind) -> Result<(), WasmEmitError> {
        match stmt {
            StatementKind::Assign(place, rvalue) => {
                let local = self.check_bare_place(place)?;
                self.lower_rvalue(rvalue)?;
                if let Some(wasm_idx) = self.local_map[local.index()] {
                    self.emit(WasmInstr::LocalSet(wasm_idx));
                }
                Ok(())
            }
            StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => Ok(()),
            StatementKind::Drop(_) => Err(self.err_feature("statement Drop is not supported")),
            StatementKind::SetDiscriminant { .. } => {
                Err(self.err_feature("SetDiscriminant is not supported"))
            }
        }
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
) -> Result<WasmFunc, WasmEmitError> {
    let mut local_map = vec![None; body.locals.len()];
    let mut params = Vec::new();
    let mut non_param_locals = Vec::new();
    let mut next_wasm_local = 0u32;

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

    for (slot, decl) in local_map[(body.arg_count + 1)..]
        .iter_mut()
        .zip(&body.locals[(body.arg_count + 1)..])
    {
        if let Some(val_ty) = ty_to_valtype(&body.name, decl.ty)? {
            *slot = Some(next_wasm_local);
            non_param_locals.push(val_ty);
            next_wasm_local += 1;
        }
    }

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
        local_map,
        pc_local,
        non_param_locals,
        next_wasm_local,
        scratch_i32: [None; 3],
        scratch_i64: [None; 3],
        instrs: Vec::new(),
    };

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
