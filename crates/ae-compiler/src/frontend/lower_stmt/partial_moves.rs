//! Partial-move validation for struct fields and vector elements (ADR-0250).

use crate::frontend::{ElementMove, Expr, FieldMovePlace, Parser, Type};

impl<'a> Parser<'a> {
    pub(in crate::frontend) fn field_ty_checked(
        &self,
        sid: usize,
        name: &str,
    ) -> Result<Type, ae_span::Diagnostic> {
        let defn = &self.tables.structs[sid];
        defn.fields
            .iter()
            .position(|(n, _)| n == name)
            .map(|fidx| defn.fields[fidx].1)
            .ok_or_else(|| self.fail(&format!("struct '{}' has no field '{}'", defn.name, name)))
    }

    /// The root binding and field path a lowered expression names when it is
    /// a pure field chain (`p.name`, `a.b.c`). Anything else has no move
    /// place and is handled by the ordinary read rules.
    pub(in crate::frontend) fn field_move_place(expr: &Expr) -> Option<FieldMovePlace> {
        let mut path = Vec::new();
        let mut node = expr;
        loop {
            match node {
                Expr::Field(base, name, fty) => {
                    path.push((name.clone(), *fty));
                    node = base;
                }
                Expr::Variable(source, source_ty, ..) => {
                    path.reverse();
                    return Some((*source, *source_ty, path));
                }
                _ => return None,
            }
        }
    }

    /// ADR-0250: a field move is legal only for an owned leaf of a local
    /// struct tree with no Drop impl at any level. Every intermediate step
    /// must be an inline struct owned by the root; a borrow receiver cannot
    /// transfer ownership, and a Drop impl would observe a field its type
    /// still believes it owns.
    pub(in crate::frontend) fn validate_field_move(
        &mut self,
        source_ty: Type,
        path: &[(String, Type)],
        offset: usize,
    ) -> Result<(), ae_span::Diagnostic> {
        let root_sid = match source_ty {
            Type::Struct(sid) => sid,
            Type::StructRef(_) | Type::StructMut(_) => {
                return Err(self.error_at(
                    offset,
                    "cannot move a field out of a struct: a borrow cannot transfer ownership",
                ).with_code("E0106"));
            }
            _ => {
                return Err(self.error_at(
                    offset,
                    "cannot move a field out of a struct; use it where a borrow works",
                ).with_code("E0106"));
            }
        };
        if self.tables.structs[root_sid].drop_fn.is_some() {
            return Err(self.error_at(offset, "cannot move a field out of a struct with a Drop impl").with_code("E0106"));
        }
        for (index, (_, fty)) in path.iter().enumerate() {
            if index + 1 == path.len() {
                if !self.is_owned(*fty) {
                    return Err(self.error_at(
                        offset,
                        "cannot move a field out of a struct; use it where a borrow works",
                    ).with_code("E0106"));
                }
                break;
            }
            match fty {
                Type::Struct(sid) if self.tables.structs[*sid].drop_fn.is_none() => {}
                Type::Struct(_) => {
                    return Err(
                        self.error_at(offset, "cannot move a field out of a struct with a Drop impl").with_code("E0106")
                    );
                }
                Type::StructRef(_) | Type::StructMut(_) => {
                    return Err(self.error_at(
                        offset,
                        "cannot move a field out of a struct: a borrow cannot transfer ownership",
                    ).with_code("E0106"));
                }
                _ => {
                    return Err(self.error_at(
                        offset,
                        "cannot move a field out of a struct; use it where a borrow works",
                    ).with_code("E0106"));
                }
            }
        }
        Ok(())
    }

    /// ADR-0250 assignment rung: the destination and source places must not
    /// overlap. Releasing an overlapping destination would free the source
    /// leaf before the destination write installs its snapshot.
    pub(in crate::frontend) fn validate_field_move_destination(
        &self,
        dest: usize,
        dest_path: &[(String, Type)],
        source: usize,
        source_path: &[(String, Type)],
        offset: usize,
    ) -> Result<(), ae_span::Diagnostic> {
        if dest == source && field_paths_overlap(dest_path, source_path) {
            return Err(self
                .error_at(
                    offset,
                    "cannot move a field into itself: the destination and source places overlap",
                )
                .with_code("E0106"));
        }
        Ok(())
    }

    /// ADR-0250 vector rung: recognise `let dest = source[index]` where the
    /// element is owned and the source is a local vector value (not
    /// a borrowed vector or a field of a borrowed receiver). MIR checks
    /// later accesses against the resulting move. Copy elements and
    /// borrowed vectors return `None`, keeping the existing read/copy shape.
    pub(in crate::frontend) fn element_move_from_value(
        &mut self,
        value: &Expr,
    ) -> Option<ElementMove> {
        let (source, index, elem_ty, line, column, source_ty) = match value {
            Expr::StrVecIndex(source, index, line, column, false) => (
                *source,
                index.as_ref(),
                Type::String,
                *line,
                *column,
                Type::Vector(self.tables.ctx.intern_vector_elem(Type::String)),
            ),
            Expr::VecIndex(source, index, line, column, false, elem_ty)
                if self.is_owned(*elem_ty) =>
            {
                (
                    *source,
                    index.as_ref(),
                    *elem_ty,
                    *line,
                    *column,
                    Type::Vector(self.tables.ctx.intern_vector_elem(*elem_ty)),
                )
            }
            _ => return None,
        };
        Some(ElementMove {
            source,
            source_ty,
            index: Box::new(index.clone()),
            elem_ty,
            line,
            column,
        })
    }
}

// Either path is a prefix of the other, including the empty root path.
// Compare field names directly without allocating dotted strings.
fn field_paths_overlap(left: &[(String, Type)], right: &[(String, Type)]) -> bool {
    left.iter().zip(right).all(|((a, _), (b, _))| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::IntTy;

    #[test]
    fn field_overlap_is_symmetric_and_respects_component_boundaries() {
        let field = |name: &str| (name.to_owned(), Type::Int(IntTy::I64));
        let nested = [field("inner"), field("value")];
        for prefix in [&nested[..0], &nested[..1], &nested[..]] {
            assert!(field_paths_overlap(prefix, &nested));
            assert!(field_paths_overlap(&nested, prefix));
        }
        assert!(!field_paths_overlap(&nested, &[field("inner"), field("values")]));
        assert!(!field_paths_overlap(&nested, &[field("other"), field("value")]));
    }
}
