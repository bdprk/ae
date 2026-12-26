//! Operand, rvalue, and place type inference for C11 emission.

use ae_mir::{AggregateKind, Body, Operand, Place, ProjectionElem, Rvalue};
use ae_ty::{IntTy, TyKind};

use super::ModuleTypes;

impl ModuleTypes {
    pub fn infer_operand_ty(&self, body: &Body, op: &Operand) -> Option<TyKind> {
        match op {
            Operand::Copy(place) | Operand::Move(place) => self.infer_place_ty(body, place),
            Operand::Constant(c) => Some(c.ty),
        }
    }

    pub fn infer_rvalue_ty(&self, body: &Body, rvalue: &Rvalue) -> Option<TyKind> {
        match rvalue {
            Rvalue::Use(op) | Rvalue::UnaryOp(_, op) => self.infer_operand_ty(body, op),
            Rvalue::BinaryOp(op, lhs, _) => {
                if op.is_comparison() {
                    Some(TyKind::Bool)
                } else {
                    self.infer_operand_ty(body, lhs)
                }
            }
            Rvalue::Cast(_, _, target_ty) => Some(*target_ty),
            Rvalue::Aggregate(kind, ops) => match kind {
                AggregateKind::Struct(id) => Some(TyKind::Struct(*id)),
                AggregateKind::Closure(id) => Some(TyKind::Closure(*id)),
                AggregateKind::Enum(id, _) => Some(TyKind::Enum("Enum", *id)),
                AggregateKind::Array(_elem_ty, elem_id) => {
                    Some(TyKind::ArrayOf(*elem_id, ops.len()))
                }
                AggregateKind::Tuple => None,
            },
            Rvalue::Len(_) => Some(TyKind::Int(IntTy::Usize)),
            Rvalue::Discriminant(_) => Some(TyKind::Int(IntTy::I64)),
            Rvalue::Ref { .. } | Rvalue::AddressOf(_) => Some(TyKind::Ptr(0)),
        }
    }

    pub fn infer_place_ty(&self, body: &Body, place: &Place) -> Option<TyKind> {
        let mut cur_ty = body.local_decl(place.local)?.ty;
        let mut active_variant: Option<usize> = None;

        for elem in &place.projection {
            match elem {
                ProjectionElem::Downcast(v) => {
                    active_variant = Some(*v);
                }
                ProjectionElem::Field(fidx) => match cur_ty {
                    TyKind::Struct(id) => {
                        cur_ty = self.structs.get(&id)?.get(*fidx).and_then(|t| *t)?;
                    }
                    TyKind::Closure(id) => {
                        cur_ty = self.closures.get(&id)?.get(*fidx).and_then(|t| *t)?;
                    }
                    TyKind::Enum(_, id) => {
                        let v = active_variant.unwrap_or(0);
                        cur_ty = self
                            .enums
                            .get(&id)?
                            .get(&v)?
                            .get(*fidx)
                            .and_then(|t| *t)?;
                    }
                    _ => return None,
                },
                ProjectionElem::Index(_) => match cur_ty {
                    TyKind::ArrayOf(elem_id, len) => {
                        cur_ty = self.arrays.get(&(elem_id, len)).and_then(|t| *t)?;
                    }
                    TyKind::SliceMut(elem_id) => {
                        cur_ty = self.slice_elem(elem_id)?;
                    }
                    TyKind::Vector(elem_id) | TyKind::VectorRef(elem_id) => {
                        cur_ty = self.vector_elem(elem_id)?;
                    }
                    _ => return None,
                },
                ProjectionElem::Deref => {
                    // A reference deref names the borrowed type; a raw
                    // pointer's pointee reads as the view for owned
                    // containers (ADR-0245): a string reads a `StrView`, a
                    // vector a `VectorRef` — the header must never gain a
                    // second owner through a value copy.
                    cur_ty = match cur_ty {
                        TyKind::StructRef(sid) | TyKind::StructMut(sid) => TyKind::Struct(sid),
                        TyKind::VectorRef(id) => TyKind::Vector(id),
                        TyKind::Ptr(id) | TyKind::PtrMut(id) => match self.pointees.get(&id)? {
                            TyKind::String => TyKind::StrView,
                            TyKind::Vector(id) => TyKind::VectorRef(*id),
                            TyKind::MapOf(id) => TyKind::MapRef(*id),
                            other => *other,
                        },
                        _ => return None,
                    };
                }
            }
        }
        Some(cur_ty)
    }
}
