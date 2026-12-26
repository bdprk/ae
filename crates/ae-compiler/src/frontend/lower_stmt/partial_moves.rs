//! Partial-move validation for struct fields and vector elements (ADR-0250).

use crate::frontend::parser::moved_value_hint;
use crate::frontend::{ElementMove, Expr, FieldMovePlace, Parser, PartialMoves, Type};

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
        source: usize,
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
        if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&source) {
            return Err(moved_value_hint(self.binding_label(
                self.error_at(
                    offset,
                    &format!("cannot use '{}' because it was moved", self.binding_name(source)),
                )
                .with_code("E0102"),
                source,
            )));
        }
        if self.parser_owns_borrows() && self.legacy_borrow.partial_moves.path_conflicts(source, path) {
            let leaf = path.last().map(|(name, _)| name.as_str()).unwrap_or("field");
            return Err(self.error_at(offset, &format!("cannot use field '{leaf}' because it was moved")).with_code("E0102"));
        }
        if !self.legacy_borrow.partial_moves.is_partial(source) {
            self.check_variable_move(source)?;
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
        if dest == source && PartialMoves::paths_overlap(dest_path, source_path) {
            return Err(self
                .error_at(
                    offset,
                    "cannot move a field into itself: the destination and source places overlap",
                )
                .with_code("E0106"));
        }
        Ok(())
    }

    fn binding_name(&self, slot: usize) -> String {
        self.bindings.names
            .iter()
            .find(|(_, (bound, _, _))| *bound == slot)
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| format!("v{slot}"))
    }

    /// ADR-0250 vector rung: recognise `let dest = source[index]` where the
    /// element is owned and the source is a local vector value (not a
    /// `&vec` view and not a field of a borrowed receiver). Records the
    /// partial element move on the source so a whole-vector move, a moved
    /// slot's read, or a second dynamic move is rejected. Copy elements and
    /// borrowed vectors return `None`, keeping the existing read/copy shape.
    pub(in crate::frontend) fn element_move_from_value(
        &mut self,
        value: &Expr,
    ) -> Result<Option<ElementMove>, ae_span::Diagnostic> {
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
            _ => return Ok(None),
        };
        if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&source) {
            return Err(moved_value_hint(self.binding_label(
                self.fail(&format!(
                    "cannot move an element of v{source} because the vector was moved"
                ))
                .with_code("E0102"),
                source,
            )));
        }
        if self.parser_owns_borrows() && self.legacy_borrow.partial_moves.is_partial(source) {
            // A constant index can be proven disjoint from earlier constant
            // moves; a dynamic index cannot, and a dynamic earlier move
            // could have taken any slot.
            match index {
                Expr::Number(index) if self.legacy_borrow.partial_moves.element_moved(source, *index) => {
                    return Err(self.fail("cannot move a vector element because it was already moved"));
                }
                Expr::Number(_) if self.legacy_borrow.partial_moves.dynamic_element_moved(source) => {
                    return Err(self.fail(
                        "cannot move a vector element after a dynamic element move; the slot cannot be proven distinct",
                    ));
                }
                Expr::Number(_) => {}
                _ => {
                    return Err(self.fail(
                        "cannot move a vector element through a dynamic index after another element move; the slot cannot be proven distinct",
                    ));
                }
            }
        }
        if self.parser_owns_borrows() && self.is_borrowed(source) {
            return Err(self.fail("cannot move a vector element while the vector is borrowed"));
        }
        let constant_index = match index {
            Expr::Number(index) => Some(*index),
            _ => None,
        };
        self.legacy_borrow.partial_moves.record_element(source, constant_index);
        Ok(Some(ElementMove {
            source,
            source_ty,
            index: Box::new(index.clone()),
            elem_ty,
            line,
            column,
        }))
    }

    /// A read of `source[index]` after an element move: the moved constant
    /// slot is a use after move; a dynamic read cannot be proven disjoint
    /// from any moved slot. Other constant slots stay readable.
    pub(in crate::frontend) fn check_partial_element_read(
        &self,
        source: usize,
        index: &Expr,
    ) -> Result<(), ae_span::Diagnostic> {
        if !self.parser_owns_borrows() || !self.legacy_borrow.partial_moves.elements_moved(source) {
            return Ok(());
        }
        match index {
            Expr::Number(index) if self.legacy_borrow.partial_moves.element_moved(source, *index) => {
                Err(self.fail("cannot use a vector element because it was moved").with_code("E0102"))
            }
            Expr::Number(_) if self.legacy_borrow.partial_moves.dynamic_element_moved(source) => Err(self.fail(
                "cannot read a vector element after a dynamic element move; the slot cannot be proven distinct",
            ).with_code("E0102")),
            Expr::Number(_) => Ok(()),
            _ => Err(self.fail(
                "cannot read a vector element through a dynamic index after an element move; the slot cannot be proven distinct",
            )),
        }
    }
}
