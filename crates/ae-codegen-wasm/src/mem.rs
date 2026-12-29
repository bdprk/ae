//! Linear memory, stack-frame, and aggregate layout helpers for WASM 1.0.

use std::collections::BTreeMap;

use ae_layout::{EnumLayout, Layout, StructLayout, align_to, array_layout, enum_layout, layout_of, struct_layout};
use ae_mir::{AggregateKind, Body, Place, ProjectionElem, Rvalue, StatementKind};
use ae_ty::{FloatTy, IntTy, TyKind, TypeInterner};

use crate::encode::{BlockType, WasmInstr};
use crate::{WASM_TARGET, WasmEmitError};

pub(crate) const STACK_POINTER_GLOBAL: u32 = 0;
pub(crate) const INITIAL_STACK_POINTER: i32 = 65_536;

/// Module-wide aggregate metadata collected from all MIR bodies.
pub(crate) struct ModuleLayoutInfo {
    pub array_elems: BTreeMap<usize, TyKind>,
    pub struct_layouts: BTreeMap<usize, Vec<TyKind>>,
    pub enum_layouts: BTreeMap<usize, Vec<Vec<TyKind>>>,
    pub uses_linear_memory: bool,
}

impl ModuleLayoutInfo {
    pub fn from_bodies(bodies: &[Body]) -> Self {
        let mut array_elems = BTreeMap::new();
        let mut struct_layouts = BTreeMap::new();
        let mut enum_layouts = BTreeMap::new();
        let mut uses_linear_memory = false;

        for body in bodies {
            for (&id, fields) in &body.meta.struct_layouts {
                struct_layouts.entry(id).or_insert_with(|| fields.clone());
            }
            for (&id, variants) in &body.meta.enum_layouts {
                enum_layouts.entry(id).or_insert_with(|| variants.clone());
            }
            for decl in &body.locals {
                if is_aggregate_ty(decl.ty) || matches!(decl.ty, TyKind::StructRef(_) | TyKind::StructMut(_)) {
                    uses_linear_memory = true;
                }
            }
            for bb in &body.basic_blocks {
                for stmt in &bb.statements {
                    if let StatementKind::Assign(_, rvalue) = &stmt.kind
                        && let Rvalue::Aggregate(kind, _) = rvalue
                    {
                        match *kind {
                            AggregateKind::Array(elem_ty, elem_id) => {
                                array_elems.entry(elem_id).or_insert(elem_ty);
                                uses_linear_memory = true;
                            }
                            AggregateKind::Struct(_) | AggregateKind::Enum(..) => {
                                uses_linear_memory = true;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        Self {
            array_elems,
            struct_layouts,
            enum_layouts,
            uses_linear_memory,
        }
    }

    pub fn array_elem_ty(&self, body_name: &str, elem_id: usize) -> Result<TyKind, WasmEmitError> {
        self.array_elems
            .get(&elem_id)
            .copied()
            .ok_or_else(|| WasmEmitError::UnsupportedType {
                body_name: body_name.to_owned(),
                detail: format!("missing element type for Array#{elem_id}"),
            })
    }

    pub fn struct_fields(&self, body_name: &str, struct_id: usize) -> Result<&[TyKind], WasmEmitError> {
        self.struct_layouts
            .get(&struct_id)
            .map(Vec::as_slice)
            .ok_or_else(|| WasmEmitError::UnsupportedType {
                body_name: body_name.to_owned(),
                detail: format!("missing struct_layouts entry for Struct({struct_id})"),
            })
    }

    pub fn struct_layout_of(
        &self,
        body_name: &str,
        struct_id: usize,
    ) -> Result<(StructLayout, Vec<TyKind>), WasmEmitError> {
        let fields = self.struct_fields(body_name, struct_id)?.to_vec();
        let mut field_layouts = Vec::with_capacity(fields.len());
        for &field_ty in &fields {
            field_layouts.push(self.ty_layout(body_name, field_ty)?);
        }
        let layout = struct_layout(&field_layouts, true).map_err(|e| WasmEmitError::UnsupportedType {
            body_name: body_name.to_owned(),
            detail: format!("Struct({struct_id}) layout error: {e}"),
        })?;
        Ok((layout, fields))
    }

    pub fn enum_variants(
        &self,
        body_name: &str,
        enum_id: usize,
    ) -> Result<&[Vec<TyKind>], WasmEmitError> {
        self.enum_layouts
            .get(&enum_id)
            .map(Vec::as_slice)
            .ok_or_else(|| WasmEmitError::UnsupportedType {
                body_name: body_name.to_owned(),
                detail: format!("missing enum_layouts entry for Enum({enum_id})"),
            })
    }

    pub fn enum_layout_of(
        &self,
        body_name: &str,
        enum_id: usize,
    ) -> Result<(EnumLayout, Vec<Vec<TyKind>>), WasmEmitError> {
        let variants = self.enum_variants(body_name, enum_id)?.to_vec();
        let mut variant_field_layouts = Vec::with_capacity(variants.len());
        for fields in &variants {
            let mut field_layouts = Vec::with_capacity(fields.len());
            for &field_ty in fields {
                field_layouts.push(self.ty_layout(body_name, field_ty)?);
            }
            variant_field_layouts.push(field_layouts);
        }
        let slices: Vec<&[Layout]> = variant_field_layouts.iter().map(Vec::as_slice).collect();
        let layout = enum_layout(&slices, WASM_TARGET).map_err(|e| WasmEmitError::UnsupportedType {
            body_name: body_name.to_owned(),
            detail: format!("Enum({enum_id}) layout error: {e}"),
        })?;
        Ok((layout, variants))
    }

    pub fn ty_layout(&self, body_name: &str, ty: TyKind) -> Result<Layout, WasmEmitError> {
        match ty {
            TyKind::ArrayOf(elem_id, len) => {
                let elem_ty = self.array_elem_ty(body_name, elem_id)?;
                let elem_layout = self.ty_layout(body_name, elem_ty)?;
                array_layout(elem_layout, len as u64).map_err(|e| WasmEmitError::UnsupportedType {
                    body_name: body_name.to_owned(),
                    detail: format!("Array#{elem_id} layout error: {e}"),
                })
            }
            TyKind::Struct(struct_id) => Ok(self.struct_layout_of(body_name, struct_id)?.0.layout),
            TyKind::Enum(_, enum_id) => Ok(self.enum_layout_of(body_name, enum_id)?.0.layout),
            other => layout_of(&other, &TypeInterner::new(), WASM_TARGET).map_err(|e| {
                WasmEmitError::UnsupportedType {
                    body_name: body_name.to_owned(),
                    detail: format!("{other:?} layout error: {e}"),
                }
            }),
        }
    }
}

pub(crate) const fn is_aggregate_ty(ty: TyKind) -> bool {
    matches!(ty, TyKind::ArrayOf(..) | TyKind::Struct(..) | TyKind::Enum(..))
}

pub(crate) fn align_u32(value: u32, align: u32) -> Result<u32, WasmEmitError> {
    let aligned = align_to(u64::from(value), u64::from(align)).map_err(|e| {
        WasmEmitError::UnsupportedFeature {
            body_name: String::new(),
            detail: format!("stack frame alignment error: {e}"),
        }
    })?;
    u32::try_from(aligned).map_err(|_| WasmEmitError::UnsupportedFeature {
        body_name: String::new(),
        detail: "stack frame size overflowed u32".to_owned(),
    })
}

pub(crate) fn emit_stack_prologue(fp_local: u32, frame_size: u32, instrs: &mut Vec<WasmInstr>) {
    instrs.push(WasmInstr::GlobalGet(STACK_POINTER_GLOBAL));
    instrs.push(WasmInstr::I32Const(frame_size as i32));
    instrs.push(WasmInstr::I32Sub);
    instrs.push(WasmInstr::LocalTee(fp_local));
    instrs.push(WasmInstr::GlobalSet(STACK_POINTER_GLOBAL));
}

pub(crate) fn emit_stack_epilogue(fp_local: u32, frame_size: u32, instrs: &mut Vec<WasmInstr>) {
    instrs.push(WasmInstr::LocalGet(fp_local));
    instrs.push(WasmInstr::I32Const(frame_size as i32));
    instrs.push(WasmInstr::I32Add);
    instrs.push(WasmInstr::GlobalSet(STACK_POINTER_GLOBAL));
}

/// Emits an unsigned bounds check `idx >= len` that traps via `unreachable`.
pub(crate) fn emit_bounds_check(
    idx_wasm: u32,
    idx_ty: TyKind,
    len: usize,
    instrs: &mut Vec<WasmInstr>,
) {
    instrs.push(WasmInstr::LocalGet(idx_wasm));
    if matches!(idx_ty, TyKind::Int(IntTy::I64 | IntTy::U64)) {
        instrs.push(WasmInstr::I64Const(len as i64));
        instrs.push(WasmInstr::I64GeU);
    } else {
        instrs.push(WasmInstr::I32Const(len as i32));
        instrs.push(WasmInstr::I32GeU);
    }
    instrs.push(WasmInstr::If(BlockType::Empty));
    instrs.push(WasmInstr::Unreachable);
    instrs.push(WasmInstr::End);
}

pub(crate) fn load_instr_for_scalar(
    body_name: &str,
    ty: TyKind,
    offset: u32,
) -> Result<WasmInstr, WasmEmitError> {
    Ok(match ty {
        TyKind::Bool | TyKind::Int(IntTy::U8) => WasmInstr::I32Load8U { align: 0, offset },
        TyKind::Int(IntTy::I8) => WasmInstr::I32Load8S { align: 0, offset },
        TyKind::Int(IntTy::U16) => WasmInstr::I32Load16U { align: 1, offset },
        TyKind::Int(IntTy::I16) => WasmInstr::I32Load16S { align: 1, offset },
        TyKind::Char | TyKind::Int(IntTy::I32 | IntTy::U32 | IntTy::Isize | IntTy::Usize) => {
            WasmInstr::I32Load { align: 2, offset }
        }
        TyKind::Int(IntTy::I64 | IntTy::U64) => WasmInstr::I64Load { align: 3, offset },
        TyKind::Float(FloatTy::F32) => WasmInstr::F32Load { align: 2, offset },
        TyKind::Float(FloatTy::F64) => WasmInstr::F64Load { align: 3, offset },
        other => {
            return Err(WasmEmitError::UnsupportedType {
                body_name: body_name.to_owned(),
                detail: format!("cannot load scalar type {other:?} from linear memory"),
            });
        }
    })
}

pub(crate) fn store_instr_for_scalar(
    body_name: &str,
    ty: TyKind,
    offset: u32,
) -> Result<WasmInstr, WasmEmitError> {
    Ok(match ty {
        TyKind::Bool | TyKind::Int(IntTy::I8 | IntTy::U8) => WasmInstr::I32Store8 { align: 0, offset },
        TyKind::Int(IntTy::I16 | IntTy::U16) => WasmInstr::I32Store16 { align: 1, offset },
        TyKind::Char | TyKind::Int(IntTy::I32 | IntTy::U32 | IntTy::Isize | IntTy::Usize) => {
            WasmInstr::I32Store { align: 2, offset }
        }
        TyKind::Int(IntTy::I64 | IntTy::U64) => WasmInstr::I64Store { align: 3, offset },
        TyKind::Float(FloatTy::F32) => WasmInstr::F32Store { align: 2, offset },
        TyKind::Float(FloatTy::F64) => WasmInstr::F64Store { align: 3, offset },
        other => {
            return Err(WasmEmitError::UnsupportedType {
                body_name: body_name.to_owned(),
                detail: format!("cannot store scalar type {other:?} to linear memory"),
            });
        }
    })
}

/// Copies `size` bytes from `src_addr_tmp` to `dst_addr_tmp` (both `i32` locals).
pub(crate) fn emit_memcpy(
    dst_addr_tmp: u32,
    src_addr_tmp: u32,
    size: u32,
    instrs: &mut Vec<WasmInstr>,
) {
    let mut off = 0u32;
    while off + 8 <= size {
        instrs.push(WasmInstr::LocalGet(dst_addr_tmp));
        instrs.push(WasmInstr::LocalGet(src_addr_tmp));
        instrs.push(WasmInstr::I64Load { align: 0, offset: off });
        instrs.push(WasmInstr::I64Store { align: 0, offset: off });
        off += 8;
    }
    if off + 4 <= size {
        instrs.push(WasmInstr::LocalGet(dst_addr_tmp));
        instrs.push(WasmInstr::LocalGet(src_addr_tmp));
        instrs.push(WasmInstr::I32Load { align: 0, offset: off });
        instrs.push(WasmInstr::I32Store { align: 0, offset: off });
        off += 4;
    }
    while off < size {
        instrs.push(WasmInstr::LocalGet(dst_addr_tmp));
        instrs.push(WasmInstr::LocalGet(src_addr_tmp));
        instrs.push(WasmInstr::I32Load8U { align: 0, offset: off });
        instrs.push(WasmInstr::I32Store8 { align: 0, offset: off });
        off += 1;
    }
}

pub(crate) fn place_ty(
    body: &Body,
    layout_info: &ModuleLayoutInfo,
    place: &Place,
) -> Result<TyKind, WasmEmitError> {
    let mut cur = body
        .local_decl(place.local)
        .map(|d| d.ty)
        .ok_or_else(|| WasmEmitError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("invalid local _{}", place.local.0),
        })?;
    let mut active_variant: Option<usize> = None;
    for elem in &place.projection {
        cur = match (cur, *elem) {
            (TyKind::StructRef(id) | TyKind::StructMut(id), ProjectionElem::Deref) => TyKind::Struct(id),
            (TyKind::Enum(_, _), ProjectionElem::Downcast(variant_idx)) => {
                active_variant = Some(variant_idx);
                cur
            }
            (TyKind::Enum(_, eid), ProjectionElem::Field(idx)) => {
                let variant_idx = active_variant.take().ok_or_else(|| {
                    WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("field index {idx} on Enum({eid}) without Downcast"),
                    }
                })?;
                let variants = layout_info.enum_variants(&body.name, eid)?;
                let fields = variants.get(variant_idx).ok_or_else(|| {
                    WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("variant {variant_idx} out of bounds for Enum({eid})"),
                    }
                })?;
                *fields.get(idx).ok_or_else(|| WasmEmitError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!(
                        "field index {idx} out of bounds for Enum({eid}) variant {variant_idx}"
                    ),
                })?
            }
            (TyKind::Struct(sid), ProjectionElem::Field(idx)) => {
                active_variant = None;
                let fields = layout_info.struct_fields(&body.name, sid)?;
                *fields.get(idx).ok_or_else(|| WasmEmitError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("field index {idx} out of bounds for Struct({sid})"),
                })?
            }
            (TyKind::ArrayOf(elem_id, _), ProjectionElem::Index(_)) => {
                active_variant = None;
                layout_info.array_elem_ty(&body.name, elem_id)?
            }
            (_, other) => {
                return Err(WasmEmitError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("unsupported projection {other:?} on {cur:?}"),
                });
            }
        };
    }
    Ok(cur)
}

/// Computes the linear-memory address of `place`, leaving the base `i32` address
/// on the WASM stack and returning `(const_offset, leaf_ty)`.
pub(crate) fn emit_place_addr(
    body: &Body,
    layout_info: &ModuleLayoutInfo,
    local_map: &[Option<u32>],
    frame_offsets: &[Option<u32>],
    fp_local: Option<u32>,
    place: &Place,
    instrs: &mut Vec<WasmInstr>,
) -> Result<(u32, TyKind), WasmEmitError> {
    let mut cur_ty = body.locals[place.local.index()].ty;
    let mut projection = place.projection.iter();
    let mut active_variant: Option<usize> = None;
    // A reference local already contains the caller's linear-memory address.
    // Owned aggregates instead start at an offset in this function's frame.
    let mut const_offset = if let TyKind::StructRef(id) | TyKind::StructMut(id) = cur_ty {
        if !matches!(projection.next(), Some(ProjectionElem::Deref)) {
            return Err(WasmEmitError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "struct reference requires dereference".to_owned(),
            });
        }
        let address = local_map[place.local.index()].ok_or_else(|| WasmEmitError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "missing struct reference local".to_owned(),
        })?;
        instrs.push(WasmInstr::LocalGet(address));
        cur_ty = TyKind::Struct(id);
        0
    } else {
        let fp = fp_local.ok_or_else(|| WasmEmitError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "missing frame pointer local".to_owned(),
        })?;
        instrs.push(WasmInstr::LocalGet(fp));
        frame_offsets[place.local.index()].ok_or_else(|| WasmEmitError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("local _{} has no stack-frame slot", place.local.0),
        })?
    };

    for elem in projection {
        match (cur_ty, *elem) {
            (TyKind::Enum(_, _), ProjectionElem::Downcast(variant_idx)) => {
                active_variant = Some(variant_idx);
            }
            (TyKind::Enum(_, eid), ProjectionElem::Field(idx)) => {
                let variant_idx = active_variant.take().ok_or_else(|| {
                    WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("field index {idx} on Enum({eid}) without Downcast"),
                    }
                })?;
                let (el, variants) = layout_info.enum_layout_of(&body.name, eid)?;
                let v_layout = el.variant_layouts.get(variant_idx).ok_or_else(|| {
                    WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("variant {variant_idx} out of bounds for Enum({eid})"),
                    }
                })?;
                let rel_off = *v_layout.field_offsets.get(idx).ok_or_else(|| {
                    WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!(
                            "field index {idx} out of bounds for Enum({eid}) variant {variant_idx}"
                        ),
                    }
                })?;
                let field_off = el
                    .payload_offset
                    .checked_add(rel_off)
                    .ok_or_else(|| WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: "enum field offset overflowed u64".to_owned(),
                    })?;
                const_offset = const_offset
                    .checked_add(field_off as u32)
                    .ok_or_else(|| WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: "field offset overflowed u32".to_owned(),
                    })?;
                cur_ty = variants[variant_idx][idx];
            }
            (TyKind::Struct(sid), ProjectionElem::Field(idx)) => {
                active_variant = None;
                let (sl, fields) = layout_info.struct_layout_of(&body.name, sid)?;
                let field_off = *sl.field_offsets.get(idx).ok_or_else(|| {
                    WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("field index {idx} out of bounds for Struct({sid})"),
                    }
                })?;
                const_offset = const_offset
                    .checked_add(field_off as u32)
                    .ok_or_else(|| WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: "field offset overflowed u32".to_owned(),
                    })?;
                cur_ty = fields[idx];
            }
            (TyKind::ArrayOf(elem_id, len), ProjectionElem::Index(idx_local)) => {
                active_variant = None;
                let elem_ty = layout_info.array_elem_ty(&body.name, elem_id)?;
                let elem_layout = layout_info.ty_layout(&body.name, elem_ty)?;
                let stride = elem_layout.stride().map_err(|e| WasmEmitError::UnsupportedType {
                    body_name: body.name.clone(),
                    detail: format!("array stride error: {e}"),
                })? as u32;
                let idx_ty = body
                    .local_decl(idx_local)
                    .map(|d| d.ty)
                    .ok_or_else(|| WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("invalid index local _{}", idx_local.0),
                    })?;
                let idx_wasm = local_map
                    .get(idx_local.index())
                    .and_then(|&x| x)
                    .ok_or_else(|| WasmEmitError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("index local _{} has no WASM local", idx_local.0),
                    })?;

                emit_bounds_check(idx_wasm, idx_ty, len, instrs);

                if const_offset != 0 {
                    instrs.push(WasmInstr::I32Const(const_offset as i32));
                    instrs.push(WasmInstr::I32Add);
                    const_offset = 0;
                }
                if stride > 0 {
                    instrs.push(WasmInstr::LocalGet(idx_wasm));
                    if matches!(idx_ty, TyKind::Int(IntTy::I64 | IntTy::U64)) {
                        instrs.push(WasmInstr::I32WrapI64);
                    }
                    if stride != 1 {
                        instrs.push(WasmInstr::I32Const(stride as i32));
                        instrs.push(WasmInstr::I32Mul);
                    }
                    instrs.push(WasmInstr::I32Add);
                }
                cur_ty = elem_ty;
            }
            (_, other) => {
                return Err(WasmEmitError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("unsupported projection {other:?} on {cur_ty:?}"),
                });
            }
        }
    }

    Ok((const_offset, cur_ty))
}
