//! Aggregate, enum construction, and discriminant lowering for WASM 1.0.

use ae_mir::{AggregateKind, Operand, Place};
use ae_ty::TyKind;

use crate::WasmEmitError;
use crate::arith::int_to_valtype;
use crate::encode::{ValType, WasmInstr};
use crate::lower::LowerCtx;
use crate::mem::{emit_memcpy, is_aggregate_ty, place_ty, store_instr_for_scalar};

impl<'a> LowerCtx<'a> {
    /// Copies an aggregate value from `src_place` to `dst_place` via `emit_memcpy`.
    pub(crate) fn lower_aggregate_copy(
        &mut self,
        dst_place: &Place,
        src_place: &Place,
        ty: TyKind,
    ) -> Result<(), WasmEmitError> {
        let size = self.layout_info.ty_layout(&self.body.name, ty)?.size as u32;
        let dst_tmp = self.scratch_local(ValType::I32, 0);
        let src_tmp = self.scratch_local(ValType::I32, 1);
        let (dst_off, _) = self.emit_place_addr(dst_place)?;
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
        Ok(())
    }

    /// Lowers `Rvalue::Aggregate` (array, tuple, struct, or enum) into linear memory.
    pub(crate) fn lower_aggregate_assign(
        &mut self,
        place: &Place,
        kind: AggregateKind,
        ops: &[Operand],
    ) -> Result<(), WasmEmitError> {
        if kind == AggregateKind::Tuple && place_ty(self.body, self.layout_info, place)? == TyKind::Unit {
            if ops.is_empty() {
                return Ok(());
            }
            return Err(self.err_feature("non-empty Tuple aggregate assigned to Unit place"));
        }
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
            AggregateKind::Tuple | AggregateKind::Struct(_) => {
                let sid = match kind {
                    AggregateKind::Struct(sid) => sid,
                    AggregateKind::Tuple => match place_ty(self.body, self.layout_info, place)? {
                        TyKind::Struct(sid) => sid,
                        other => {
                            return Err(self.err_feature(format!(
                                "Tuple aggregate requires Struct or Unit place, found {other:?}"
                            )));
                        }
                    },
                    _ => unreachable!(),
                };
                let (sl, fields) = self.layout_info.struct_layout_of(&self.body.name, sid)?;
                sl.field_offsets
                    .into_iter()
                    .map(|o| o as u32)
                    .zip(fields)
                    .collect()
            }
            AggregateKind::Enum(eid, variant_idx) => {
                let (el, variants) = self.layout_info.enum_layout_of(&self.body.name, eid)?;
                let v_layout = el.variant_layouts.get(variant_idx).ok_or_else(|| {
                    self.err_feature(format!("variant {variant_idx} out of bounds for Enum({eid})"))
                })?;
                let v_fields = variants[variant_idx].clone();
                self.emit(WasmInstr::LocalGet(base_tmp));
                self.emit(WasmInstr::I32Const(variant_idx as i32));
                self.emit(WasmInstr::I32Store {
                    align: 2,
                    offset: base_off + el.tag_offset as u32,
                });
                let payload_off = el.payload_offset as u32;
                v_layout
                    .field_offsets
                    .iter()
                    .map(|&o| payload_off + o as u32)
                    .zip(v_fields)
                    .collect()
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

    /// Loads the enum tag at `place` and widens it to `dst_ty` if needed.
    pub(crate) fn lower_discriminant(
        &mut self,
        place: &Place,
        dst_ty: TyKind,
    ) -> Result<(), WasmEmitError> {
        let src_ty = place_ty(self.body, self.layout_info, place)?;
        let eid = match src_ty {
            TyKind::Enum(_, eid) => eid,
            other => {
                return Err(self.err_feature(format!(
                    "Discriminant requires an enum place, found {other:?}"
                )));
            }
        };
        let (el, _) = self.layout_info.enum_layout_of(&self.body.name, eid)?;
        let (base_off, _) = self.emit_place_addr(place)?;
        self.emit(WasmInstr::I32Load {
            align: 2,
            offset: base_off + el.tag_offset as u32,
        });
        if let TyKind::Int(int_ty) = dst_ty {
            if int_to_valtype(int_ty) == ValType::I64 {
                self.emit(WasmInstr::I64ExtendI32U);
            }
            Ok(())
        } else {
            Err(self.err_feature(format!(
                "Discriminant destination must be an integer type, found {dst_ty:?}"
            )))
        }
    }

    /// Stores `variant_index` into the enum tag at `place`.
    pub(crate) fn lower_set_discriminant(
        &mut self,
        place: &Place,
        variant_index: usize,
    ) -> Result<(), WasmEmitError> {
        let ty = place_ty(self.body, self.layout_info, place)?;
        let eid = match ty {
            TyKind::Enum(_, eid) => eid,
            other => {
                return Err(self.err_feature(format!(
                    "SetDiscriminant requires an enum place, found {other:?}"
                )));
            }
        };
        let (el, _) = self.layout_info.enum_layout_of(&self.body.name, eid)?;
        if variant_index >= el.variant_layouts.len() {
            return Err(self.err_feature(format!(
                "variant {variant_index} out of bounds for Enum({eid})"
            )));
        }
        let (base_off, _) = self.emit_place_addr(place)?;
        self.emit(WasmInstr::I32Const(variant_index as i32));
        self.emit(WasmInstr::I32Store {
            align: 2,
            offset: base_off + el.tag_offset as u32,
        });
        Ok(())
    }
}
