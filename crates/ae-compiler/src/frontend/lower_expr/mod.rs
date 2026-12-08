//! Lowering module: expr (P1.4 parser split).
mod args;
mod calls;
mod generics;
mod literals;
mod methods;
mod scalar;

use super::*;
use super::route_marks::field_ty_in;

pub(super) use literals::{FieldChain, resolve_field_chain};

pub(super) fn constant_int_literal(expr: &Expr) -> Option<i128> {
    match expr {
        Expr::Number(value) => Some(*value as i128),
        Expr::Neg(inner, ..) => match &**inner {
            Expr::Number(value) => Some(-(*value as i128)),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Parser<'a> {
    /// A user-facing spelling for a type: struct ids resolve to their
    /// declared names instead of the internal `struct #N` rendering.
    pub(in crate::frontend) fn type_spelling(&self, ty: Type) -> String {
        match ty {
            Type::Struct(id) => self.tables.structs[id].name.to_owned(),
            Type::StructRef(id) => format!("&{}", self.tables.structs[id].name),
            Type::StructMut(id) => format!("&mut {}", self.tables.structs[id].name),
            other => other.name(self.tables.ctx),
        }
    }
    pub(super) fn lower_slice_bound(
        &mut self,
        range: std::ops::Range<usize>,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Expr, ae_span::Diagnostic> {
        let start = self.cursor.tokens.partition_point(|token| token.offset < range.start);
        let Ok((expression, _)) = ae_syntax::expression::parse_expression_tokens(&self.cursor.file, self.cursor.source, &self.cursor.tokens, start, false) else {
            return Err(self.error_at(range.start, "invalid slice range bound"));
        };
        self.seek_scalar_offset(range.start);
        let (value, ty) = self.lower_scalar_body_expression(&expression, slots)?;
        if ty != Type::Int(IntTy::I64) {
            return Err(self.fail("slice range bounds must be integers"));
        }
        Ok(value)
    }

    /// Resolve the type of a borrow argument's place: a bare binding keeps its
    /// declared type, and a field path walks the base struct's fields. This is
    /// read-only — the borrow argument itself is lowered after instantiation,
    /// so mutability and alias checks still run exactly once.
    pub(super) fn borrow_place_type(
        &self,
        base_ty: Type,
        fields: &[(String, std::ops::Range<usize>)],
    ) -> Option<Type> {
        if fields.is_empty() {
            Some(base_ty)
        } else {
            self.resolve_borrow_place_type(base_ty, fields, false)
        }
    }

    /// The value/borrow/view argument rules for a direct or generic call:
    /// function-typed parameters take a function value, borrow parameters take
    /// a borrow argument with the statement's alias checks, `&string` takes a
    /// view, and an owned value moves. The typed reader used to own this for
    /// generic calls; both call forms share it now.
    pub(super) fn resolve_borrow_place_type(
        &self,
        base_ty: Type,
        fields: &[(String, std::ops::Range<usize>)],
        has_index: bool,
    ) -> Option<Type> {
        let mut ty = base_ty;
        for (field, _) in fields {
            let sid = match ty {
                Type::Struct(sid) | Type::StructMut(sid) | Type::StructRef(sid) => sid,
                _ => return None,
            };
            ty = field_ty_in(sid, field, self.tables.structs)?;
        }
        if has_index {
            ty = match ty {
                Type::Vector(id) | Type::VectorRef(id) => self.tables.ctx.vector_elem(id),
                Type::Slice(id) | Type::SliceMut(id) => self.tables.ctx.slice_elem(id),
                Type::ArrayOf(id, _) => self.tables.ctx.array_elem(id),
                _ => return None,
            };
        }
        Some(ty)
    }

}
