//! `let`/`var` binding lowering for scalar-route statements.

use std::collections::HashMap;
use std::ops::Range;

use crate::frontend::context::TypeDisplay;
use crate::frontend::{
    Expr, FieldMove, IntMethodKind, IntTy, Kind, Parser, RESERVED, Statement, Type,
};

impl<'a> Parser<'a> {
    pub(super) fn lower_binding_statement(
        &mut self,
        name: &String,
        name_range: &Range<usize>,
        mutable: bool,
        annotation_range: &Option<Range<usize>>,
        initializer: &ae_syntax::expression::Expression,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        self.seek_scalar_offset(name_range.end);
        if RESERVED.contains(&name.as_str()) {
            return Err(self.fail(&format!(
                "'{name}' is a built-in name and cannot be a variable"
            )));
        }
        if self.tables.struct_names.contains_key(name) {
            return Err(self.fail(&format!(
                "'{name}' names a struct and cannot be a variable"
            )));
        }
        if self.tables.enum_names.contains_key(name) {
            return Err(self.fail(&format!(
                "'{name}' names an enum and cannot be a variable"
            )));
        }
        if self.bindings.names.contains_key(name) {
            return Err(self.duplicate_binding_error(name));
        }
        // `let v: Type = …` / `var v: Type = …`: the annotation is a
        // declared shape. The initializer must agree with it; an empty
        // `vec[]` takes its element type from it.
        let annotation = match annotation_range {
            Some(range) => {
                self.seek_scalar_offset(range.start);
                if *self.current() == Kind::Amp {
                    return Err(self.fail(
                        "a local binding cannot hold a borrow; borrows exist as parameters and match bindings",
                    ).with_code("E0209"));
                }
                Some(self.named_type()?)
            }
            None => None,
        };
        let slot = self.bindings.next_var;
        self.bindings.next_var += 1;
        let def = self.resolved_definition(
            self.resolved_expressions()
                .scalar_definitions
                .get(&name_range.start),
            name_range.start,
            name,
        )?;
        let (statement, ty) =
            if let ae_syntax::expression::ExpressionKind::Propagate(operand) = &initializer.kind {
                // `let x = foo()?;` binds the Ok payload and hands the
                // failure on, mirroring the typed route's binding
                // propagation.
                let ae_syntax::expression::ExpressionKind::Call { callee, .. } = &operand.kind
                else {
                    return Err(self.fail(
                        "a propagation binding must call a function or construct a result variant",
                    ));
                };
                match &callee.kind {
                    ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(_))
                    | ae_syntax::expression::ExpressionKind::Qualified { .. } => {}
                    ae_syntax::expression::ExpressionKind::Field { name, .. }
                        if IntMethodKind::from_name(name).is_some_and(IntMethodKind::is_checked) => {}
                    _ => {
                        return Err(self.fail(
                            "a propagation binding must call a function or construct a result variant",
                        ));
                    }
                }
                self.seek_scalar_offset(operand.range.start);
                let (value, call_ty) = match self.lower_shared_value(Some(Kind::Question), true) {
                    Some(pair) => pair,
                    None if self.shared_propagation_operand(operand) => {
                        self.seek_scalar_offset(operand.range.start);
                        let lowered = self.lower_scalar_body_expression(operand, slots)?;
                        self.seek_scalar_offset(operand.range.end);
                        lowered
                    }
                    None => self.unsupported_expression()?,
                };
                if *self.current() != Kind::Question {
                    return Err(self.fail(
                        "a statement that only calls a function must end with '?' to propagate its result",
                    ));
                }
                let (statement, bound_ty) = self.propagate_statement(value, call_ty, Some(slot))?;
                self.cursor.pos += 1;
                self.take(Kind::Semi)?;
                let Some(bound_ty) = bound_ty else {
                    return Err(self.fail(
                        "'?' propagates a result enum, but this call does not return one",
                    ));
                };
                (statement, bound_ty)
            } else if let ae_syntax::expression::ExpressionKind::Array(elements) =
                &initializer.kind
            {
                if elements.is_empty() {
                    self.seek_scalar_offset(initializer.range.start);
                    self.cursor.pos += 1;
                    return Err(self.fail("array must contain at least one element"));
                }
                let mut values = Vec::with_capacity(elements.len());
                let mut elem_ty = None;
                for (index, element) in elements.iter().enumerate() {
                    if index == 4096 {
                        self.seek_scalar_offset(element.range.start);
                        return Err(self.fail("array element limit exceeded (4096)"));
                    }
                    let (value, ty) = self.lower_scalar_body_expression(element, slots)?;
                    match elem_ty {
                        None => {
                            if !self.is_array_element_type(ty) {
                                self.seek_scalar_offset(element.range.end);
                                return Err(self.fail("array elements must be a Copy non-borrow type"));
                            }
                            elem_ty = Some(ty);
                        }
                        Some(expected) if ty != expected => {
                            self.seek_scalar_offset(element.range.end);
                            return Err(self.fail(&format!(
                                "array elements must have the same type: expected {}, found {}",
                                expected.name(self.tables.ctx),
                                ty.name(self.tables.ctx)
                            )));
                        }
                        _ => {}
                    }
                    values.push(value);
                }
                let elem_ty = elem_ty.expect("non-empty array literal");
                let ty = Type::ArrayOf(self.tables.ctx.intern_array_elem(elem_ty), elements.len());
                (Statement::Array(slot, values, elem_ty), ty)
            } else if let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(_)) =
                &initializer.kind
                && let Some(&(source_slot, Type::ArrayOf(elem_id, len))) = self
                    .resolved_expressions()
                    .scalar_reads
                    .get(&initializer.range.start)
                    .and_then(|def| slots.get(def))
            {
                // `let copy = array;` copies a fixed array: the elements
                // are Copy values, so the new array's initializer reads
                // each one from the source binding.
                self.seek_scalar_offset(initializer.range.start);
                let (line, column) = self.position();
                let elem_ty = self.tables.ctx.array_elem(elem_id);
                let values = (0..len)
                    .map(|index| {
                        Expr::Index(
                            source_slot,
                            len,
                            Box::new(Expr::Number(index as i64)),
                            line,
                            column,
                            elem_ty,
                        )
                    })
                    .collect();
                self.seek_scalar_offset(initializer.range.end);
                (Statement::Array(slot, values, elem_ty), Type::ArrayOf(elem_id, len))
            } else if let ae_syntax::expression::ExpressionKind::Vector(elements) =
                &initializer.kind
            {
                self.seek_scalar_offset(initializer.range.start);
                let (line, column) = self.position();
                let mut values = Vec::with_capacity(elements.len());
                let mut element_type = None;
                for (index, element) in elements.iter().enumerate() {
                    if index >= 65536 {
                        self.seek_scalar_offset(element.range.start);
                        return Err(self.fail("vector element limit exceeded (65536)"));
                    }
                    let (value, ty) = self.lower_scalar_body_expression(element, slots)?;
                    self.seek_scalar_offset(element.range.end);
                    // An owned element (string, nested vector, owned
                    // struct) moves into the literal; a view element is
                    // copied instead (the codegen decides by shape).
                    if self.is_owned(ty)
                        && let Expr::Variable(source, ..) = &value
                    {
                        self.check_variable_move(*source)?;
                        self.legacy_borrow.moved.insert(*source);
                    }
                    element_type = Some(self.check_numeric_vector_element(element_type, ty)?);
                    values.push(value);
                }
                let elem = match (element_type, annotation) {
                    // `let v: vec[f64] = vec[];` names the empty
                    // literal's element type.
                    (None, Some(Type::Vector(id))) => self.tables.ctx.vector_elem(id),
                    (element, _) => element.unwrap_or(Type::Int(IntTy::I64)),
                };
                let ty = Type::Vector(self.tables.ctx.intern_vector_elem(elem));
                (Statement::Declare(slot, Expr::VecLit(values, ty, line, column)), ty)
            } else {
                // `let x: i64 = make();` — the annotation supplies the
                // type parameter of a return-only generic call. Keep the
                // cursor for the ordinary path when the shape does not
                // qualify: instantiating a generic parses its body and
                // moves `pos` to the declaration site.
                let saved_pos = self.cursor.pos;
                let annotated = match annotation {
                    Some(ann) => {
                        let call = self.lower_annotation_generic_call(initializer, ann, slots)?;
                        if call.is_some() {
                            call
                        } else if let Some(pair) = self.lower_expected_map_new(initializer, ann)? {
                            // `let m: Map[string, string] = map_new();`
                            Some(pair)
                        } else {
                            // A bare prelude variant with a known enum type:
                            // `let n: Option[i64] = Option::None;`.
                            self.lower_annotation_enum_construction(initializer, ann, slots)?
                        }
                    }
                    None => None,
                };
                if annotated.is_none() {
                    self.cursor.pos = saved_pos;
                }
                let (value, ty) = if let Some(pair) = annotated {
                    self.seek_scalar_offset(initializer.range.end);
                    pair
                } else if let ae_syntax::expression::ExpressionKind::Closure { .. } =
                    &initializer.kind
                {
                    // A closure literal: the typed closure machinery owns
                    // capture inference, the generated function, and the
                    // body route (it lowers the body through this same
                    // resolved pass).
                    self.seek_scalar_offset(initializer.range.start);
                    let (expr, cty) = self.closure_literal()?;
                    self.seek_scalar_offset(initializer.range.end);
                    if mutable
                        && let Expr::ClosureLit(cid) = expr
                        && !self.tables.generics.closures[cid].mut_captures.is_empty()
                    {
                        let (struct_lit, env_info) = self.materialize_closure_struct_lit(
                            cid,
                            None,
                            initializer.range.start,
                        )?;
                        self.seek_scalar_offset(initializer.range.end);
                        (struct_lit, Type::Struct(env_info.env_sid))
                    } else {
                        (expr, cty)
                    }
                } else {
                    let previous_probe = self.legacy_borrow.field_move_probe;
                    self.legacy_borrow.field_move_probe = true;
                    let lowered = self.lower_scalar_body_expression(initializer, slots);
                    self.legacy_borrow.field_move_probe = previous_probe;
                    let lowered = lowered?;
                    self.seek_scalar_offset(initializer.range.end);
                    lowered
                };
                // ADR-0250: `let dest = source.path` moves one owned
                // field out of a local struct with no Drop impl. Only that
                // leaf is forfeited; the source's remaining fields
                // release at scope exit and the whole source binding may
                // not move.
                let forfeit_source = if self.is_owned(ty)
                    && matches!(
                        &initializer.kind,
                        ae_syntax::expression::ExpressionKind::Field { .. }
                    ) {
                    match Self::field_move_place(&value) {
                        Some((source, source_ty, path)) => {
                            self.validate_field_move(
                                source,
                                source_ty,
                                &path,
                                initializer.range.start,
                            )?;
                            self.legacy_borrow.partial_moves.record_path(source, &path);
                            Some(FieldMove { source, path })
                        }
                        None => {
                            self.seek_scalar_offset(initializer.range.end);
                            return Err(self.fail(
                                "cannot move a field out of a struct; use it where a borrow works",
                            ).with_code("E0106"));
                        }
                    }
                } else {
                    None
                };
                // ADR-0250 vector rung: `let dest = v[i]` moves one
                // owned element out of a local vector. The element read
                // lowered as a view above; the binding's type is the
                // owned element type and only that slot is forfeited.
                let element_move = if forfeit_source.is_none() {
                    self.element_move_from_value(&value)?
                } else {
                    None
                };
                let ty = element_move
                    .as_ref()
                    .map(|moved| moved.elem_ty)
                    .unwrap_or(ty);
                // Binding an owned value moves it: the new slot owns what
                // the old one did, and later reads of the source fail with
                // E0102 (the typed route's rule).
                if self.is_owned(ty)
                    && let Expr::Variable(source, ..) = &value
                {
                    self.check_variable_move(*source)?;
                    self.legacy_borrow.moved.insert(*source);
                }
                // Views borrow their base: `let w = v[0];` registers the vector so a
                // later `pop(v)`/`push(v, ..)` is rejected while `w` can
                // still be read (the typed block path's rule). An element
                // move registers no container borrow: the moved slot is
                // forfeited, not aliased, and further disjoint element
                // moves stay possible.
                match &element_move {
                    Some(moved) => self.record_borrow_bases(&moved.index),
                    None => self.record_borrow_bases(&value),
                }
                self.check_view_binding(mutable, ty)?;
                // A view read through a raw pointer borrows a heap slot:
                // using it directly (print, compare, a borrow argument)
                // is the supported surface; binding it as a variable
                // needs the release recorder to model heap views
                // (ADR-0245 stage 3).
                self.take(Kind::Semi)?;
                // A heap view binds like any other view (ADR-0245 stage
                // 4): the deref of a container pointer reads a view the
                // scope's ownership filter records no release for —
                // strings as `StrView`, vectors as `VectorRef`, maps as
                // `MapRef`. The borrow-place rejections (a `&v` view
                // stored in a variable) keep their diagnostic for every
                // other shape.
                if !matches!(&value, Expr::DerefPtr(..)) {
                    self.check_borrowed_binding(ty)?;
                }
                let statement = match (forfeit_source, element_move) {
                    (Some(field_move), _) => Statement::DeclareFromField {
                        dest: slot,
                        value,
                        field_move,
                    },
                    (None, Some(element_move)) => Statement::DeclareFromElement {
                        dest: slot,
                        value,
                        element_move,
                    },
                    (None, None) => Statement::Declare(slot, value),
                };
                (statement, ty)
            };
        let ty = match (annotation, annotation_range) {
            (Some(expected), Some(range)) if expected != ty => {
                self.seek_scalar_offset(range.start);
                return Err(self.fail(&format!(
                    "the annotation says {}, but the initializer is {}",
                    self.type_spelling(expected),
                    self.type_spelling(ty),
                )).with_code("E0209"));
            }
            (Some(expected), _) => expected,
            (None, _) => ty,
        };
        slots.insert(def, (slot, ty));
        self.bindings.names.insert(name.clone(), (slot, mutable, ty));
        self.bindings.binding_ranges.insert(slot, name_range.clone());
        if self.is_owned(ty) {
            self.bindings.scopes
                .last_mut()
                .expect("block scope")
                .push((slot, ty));
        }
        Ok(statement)
    }

    /// A bare prelude variant with a known enum type: `let n: Option[i64] =
    /// Option::None;` or `let r: Result[i64, string] = Result::Ok(7);`. The
    /// annotation supplies the type arguments the bare spelling omits; the
    /// payload checks are the explicit constructor's, so the accepted-program
    /// meaning is identical to `Option[i64]::None` / `Result[i64,
    /// string]::Ok(7)`.
    pub(in crate::frontend) fn lower_annotation_enum_construction(
        &mut self,
        initializer: &ae_syntax::expression::Expression,
        annotation: Type,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let Type::Enum(_, eid) = annotation else { return Ok(None); };
        let (callee, arguments): (
            &ae_syntax::expression::Expression,
            &[ae_syntax::expression::Expression],
        ) = match &initializer.kind {
            ExpressionKind::Qualified { .. } => (initializer, &[]),
            ExpressionKind::Call { callee, arguments }
                if matches!(callee.kind, ExpressionKind::Qualified { .. }) =>
            {
                (callee, arguments.as_slice())
            }
            _ => return Ok(None),
        };
        let ExpressionKind::Qualified { base, name: vname } = &callee.kind else {
            return Ok(None);
        };
        let ExpressionKind::Atom(Kind::Ident(base_name)) = &base.kind else {
            return Ok(None);
        };
        let def = self.tables.enums[eid].clone();
        if def.pattern != *base_name
            && !def.aliases.contains(&base_name.as_str())
        {
            return Ok(None);
        }
        let Some((vidx, fields)) = def.variant_payload(vname) else {
            return Ok(None);
        };
        self.require_public("enum", def.name, &def.file, def.public)?;
        if arguments.len() > fields.len() {
            self.seek_scalar_offset(arguments[fields.len()].range.start);
            return Err(self.fail(&format!(
                "variant '{}::{}' takes {} payload value(s)",
                def.name,
                vname,
                fields.len()
            )));
        }
        let mut values = Vec::with_capacity(fields.len());
        for (index, field) in fields.iter().enumerate() {
            let Some(argument) = arguments.get(index) else {
                // A unit payload may be omitted, exactly as in the explicit
                // constructor.
                if fields.len() == 1 && *field == Type::Unit {
                    values.push(Expr::Unit);
                    continue;
                }
                self.seek_scalar_offset(initializer.range.end);
                return Err(self.fail(&format!(
                    "variant '{}::{}' needs {} payload value(s)",
                    def.name,
                    vname,
                    fields.len()
                )));
            };
            // An empty vector payload takes its element type from the
            // variant's declared payload type (the same B2 rule).
            let (raw, raw_ty) = if let ExpressionKind::Vector(elements) = &argument.kind
                && elements.is_empty()
                && let Type::Vector(_) = *field
            {
                self.seek_scalar_offset(argument.range.start);
                let (line, column) = self.position();
                (Expr::VecLit(Vec::new(), *field, line, column), *field)
            } else if let Some(pair) = self.lower_expected_map_new(argument, *field)? {
                pair
            } else {
                // A nested bare variant takes its type from the payload
                // declaration: `Option::Some(Option::None)`.
                match self.lower_annotation_enum_construction(argument, *field, slots)? {
                    Some(pair) => pair,
                    None => self.lower_scalar_body_expression(argument, slots)?,
                }
            };
            let (value, actual) = self.coerce_to_fn(
                raw,
                raw_ty,
                *field,
                &format!("payload {} of '{}::{}'", index + 1, def.name, vname),
            )?;
            if !self.matches_value_type(*field, actual, Some(&argument.range)) {
                self.seek_scalar_offset(argument.range.end);
                return Err(self.fail(&format!(
                    "payload {} of '{}::{}' must be {}",
                    index + 1,
                    def.name,
                    vname,
                    field.name(self.tables.ctx)
                )).with_code("E0212"));
            }
            if self.is_owned(actual)
                && matches!(&argument.kind, ExpressionKind::Field { .. })
            {
                self.seek_scalar_offset(argument.range.end);
                return Err(self
                    .fail("cannot move a field out of a struct; use it where a borrow works")
                    .with_code("E0106"));
            }
            if self.is_owned(actual)
                && let Expr::Variable(slot, ..) = &value
            {
                self.check_variable_move(*slot)?;
                self.legacy_borrow.moved.insert(*slot);
            }
            values.push(value);
        }
        self.seek_scalar_offset(initializer.range.end);
        Ok(Some((
            Expr::EnumLit(def.name, eid, vidx, values),
            Type::Enum(def.name, eid),
        )))
    }
}
