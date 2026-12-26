use crate::frontend::*;
use crate::frontend::parser::moved_value_hint;
use crate::frontend::route_marks::*;

impl<'a> Parser<'a> {
    pub(in crate::frontend) fn lower_value_arguments(
        &mut self,
        callee_name: &str,
        arguments: &[ae_syntax::expression::Expression],
        params: &[Type],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Vec<Argument>, ae_span::Diagnostic> {
        self.lower_value_arguments_with(callee_name, arguments, params, slots, Vec::new())
    }

    pub(super) fn lower_value_arguments_with(
        &mut self,
        callee_name: &str,
        arguments: &[ae_syntax::expression::Expression],
        params: &[Type],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
        mut prelowered: Vec<Option<(Expr, Type)>>,
    ) -> Result<Vec<Argument>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let mut args = Vec::with_capacity(arguments.len());
        for (index, argument) in arguments.iter().enumerate() {
            self.seek_scalar_offset(argument.range.start);
            if index >= 64 {
                return Err(self.fail("function argument limit exceeded (64)"));
            }
            let &expected = params.get(index)
                .ok_or_else(|| self.fail(&format!("too many arguments to '{callee_name}'")))?;
            // B2: an empty vector literal takes its element type from the
            // parameter it is passed to (`take(Vec[])` where the parameter is
            // `Vec[string]`). Non-empty literals keep their inferred type.
            if let ExpressionKind::Vector(elements) = &argument.kind
                && elements.is_empty()
                && let Type::Vector(_) = expected
            {
                self.seek_scalar_offset(argument.range.start);
                let (line, column) = self.position();
                args.push(Argument::Value(Expr::VecLit(Vec::new(), expected, line, column)));
                continue;
            }
            // A function-typed parameter takes a closure literal (or
            // a named function) as `Argument::FnPtr`; the typed reader
            // owns the shape check and the generated function.
            if let Type::Fn(callable) = expected {
                if let Some((value, actual)) = prelowered.get_mut(index).and_then(Option::take) {
                    let (value, actual) = self.coerce_to_fn(
                        value,
                        actual,
                        expected,
                        &format!("argument {} to '{callee_name}'", index + 1),
                    )?;
                    self.check_value_argument_type(callee_name, index, expected, actual, Some(&argument.range))?;
                    args.push(Argument::Value(value));
                    continue;
                }
                self.seek_scalar_offset(argument.range.start);
                let converted = self.function_value_argument(callee_name, index + 1, callable, Some(argument), slots)?;
                args.push(converted);
                continue;
            }
            // The shared tree records `&x` as a borrow argument.
            // Only a borrow parameter consumes it; anywhere else the
            // typed route's expression parser rejects it (a pointer
            // cast is the only legal use of `&expr`).
            if matches!(argument.kind, ExpressionKind::BorrowArgument { .. })
                && !matches!(expected, Type::VectorRef(_) | Type::ArrayOf(..) | Type::StructRef(_) | Type::StructMut(_) | Type::Slice(_) | Type::SliceMut(_) | Type::MapRef(_))
            {
                self.seek_scalar_offset(argument.range.start);
                return Err(self.fail("a borrow expression must be cast to a pointer"));
            }
            // A `&mut [T]` argument (ADR-0236 rung 4) borrows a whole vector
            // binding exclusively: the owner must be mutable, no other borrow
            // may be live in the statement, and the callee writes through the
            // fat pointer.
            if let Type::SliceMut(wanted) = expected {
                let wanted_elem = self.tables.ctx.slice_elem(wanted);
                let ExpressionKind::BorrowArgument { name: borrowed, mutable, name_range, fields, index } = &argument.kind else {
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self.fail("a mutable slice argument is written '&mut name'"));
                };
                if !*mutable {
                    self.seek_scalar_offset(name_range.start);
                    return Err(self.fail("this parameter borrows mutably; write the argument as '&mut name'"));
                }
                if !fields.is_empty() {
                    self.seek_scalar_offset(argument.range.start);
                    return Err(self.fail("a mutable slice argument borrows a whole vector; field slices are not supported yet"));
                }
                // `&mut name[start..end]` windows the exclusive borrow; a single
                // element is not a slice.
                let range_bounds = index.as_ref().and_then(|index| ae_syntax::expression::split_range_argument(&self.cursor.tokens, index));
                if index.is_some() && range_bounds.is_none() {
                    self.seek_scalar_offset(argument.range.start);
                    return Err(self.fail("a single element is not a mutable slice; write '&mut name[start..end]'"));
                }
                let &(slot, binding_mutable, actual) = self.bindings.names.get(borrowed).ok_or_else(|| {
                    self.fail(&format!("unknown variable '{borrowed}'")).with_code("E0101")
                })?;
                // Forwarding a mutable slice deeper would need a cross-frame
                // owner model; reject it before the mutability check so the
                // diagnostic names the real limitation.
                if matches!(actual, Type::SliceMut(_) | Type::Slice(_)) {
                    self.seek_scalar_offset(argument.range.start);
                    return Err(self.fail("forwarding a mutable slice is not supported yet"));
                }
                if !binding_mutable {
                    return Err(self.immutable_binding_error(self.fail(&format!("cannot borrow '{borrowed}' mutably: it was declared without 'var'")).with_code("E0103"), slot));
                }
                if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                    return Err(moved_value_hint(self.binding_label(
                        self.fail(&format!("cannot borrow '{borrowed}' because it was moved")).with_code("E0102"), slot)));
                }
                let matches_element = match actual {
                    Type::Vector(id) => self.tables.ctx.vector_elem(id) == wanted_elem,
                    _ => false,
                };
                if !matches_element {
                    return Err(self.fail(&format!("argument must be {}, found {}", self.type_spelling(expected), self.type_spelling(actual))));
                }
                if self.parser_owns_borrows() && self.is_borrowed(slot) {
                    if !self.only_view_borrows_active(slot) {
                        return Err(self.fail(&format!("cannot borrow '{borrowed}' mutably while it is borrowed in this statement")).with_code("E0106"));
                    }
                    self.legacy_borrow.deferred_write_conflicts.push((slot, name_range.start, borrowed.clone(), "mutate", None));
                }
                self.legacy_borrow.mut_borrows.push((slot, self.bindings.scopes.len()));
                if let Some((start_range, end_range)) = range_bounds {
                    if start_range.is_empty() || end_range.is_empty() {
                        self.seek_scalar_offset(argument.range.start);
                        return Err(self.fail("a slice range needs both bounds; write 'start..end'"));
                    }
                    let start = self.lower_slice_bound(start_range, slots)?;
                    let end = self.lower_slice_bound(end_range, slots)?;
                    self.seek_scalar_offset(argument.range.start);
                    let (line, column) = self.position();
                    args.push(Argument::Value(Expr::SliceRange(slot, actual, wanted_elem, Box::new(start), Box::new(end), line, column, true)));
                    continue;
                }
                self.seek_scalar_offset(argument.range.start);
                let (line, column) = self.position();
                args.push(Argument::Value(Expr::SliceOf(slot, actual, wanted_elem, line, column, true)));
                continue;
            }
            // A `&[T]` argument builds the fat pointer from a whole vector or
            // array binding, forwards a slice parameter, or names a sub-range
            // of any of the three (`&v[a..b]`, ADR-0236 rungs 1-3).
            if let Type::Slice(wanted) = expected {
                let wanted_elem = self.tables.ctx.slice_elem(wanted);
                if let ExpressionKind::Atom(Kind::Ident(name)) = &argument.kind
                    && let Some(&(slot, _, actual @ Type::Slice(_))) = self.bindings.names.get(name)
                {
                    if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                        return Err(moved_value_hint(self.binding_label(
                            self.fail(&format!("cannot use '{name}' because it was moved")).with_code("E0102"), slot)));
                    }
                    if let Type::Slice(found) = actual && self.tables.ctx.slice_elem(found) != wanted_elem {
                        return Err(self.fail(&format!("argument must be {}, found {}", self.type_spelling(expected), self.type_spelling(actual))));
                    }
                    self.seek_scalar_offset(argument.range.start);
                    let (line, column) = self.position();
                    args.push(Argument::Value(Expr::SliceOf(slot, actual, wanted_elem, line, column, false)));
                    continue;
                }
                let ExpressionKind::BorrowArgument { name: borrowed, mutable, name_range: _, fields, index } = &argument.kind else {
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self.fail("a slice argument borrows a whole vector or array: write '&name'"));
                };
                if !fields.is_empty() {
                    self.seek_scalar_offset(argument.range.start);
                    return Err(self.fail("a slice argument borrows a whole vector or array; field slices are not supported yet"));
                }
                if *mutable {
                    self.seek_scalar_offset(argument.range.start);
                    return Err(self.fail("this parameter borrows read-only; write the argument as '&name'"));
                }
                // `&name[start..end]` is a sub-slice; a single `&name[index]`
                // borrows one element and is not a slice source.
                let range_bounds = index.as_ref().and_then(|index| ae_syntax::expression::split_range_argument(&self.cursor.tokens, index));
                if index.is_some() && range_bounds.is_none() {
                    self.seek_scalar_offset(argument.range.start);
                    return Err(self.fail("a slice argument borrows a whole vector or array; element slices are not supported yet"));
                }
                let &(slot, _, actual) = self.bindings.names.get(borrowed).ok_or_else(|| {
                    self.fail(&format!("unknown variable '{borrowed}'")).with_code("E0101")
                })?;
                if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                    return Err(moved_value_hint(self.binding_label(
                        self.fail(&format!("cannot borrow '{borrowed}' because it was moved")).with_code("E0102"), slot)));
                }
                let matches_element = match actual {
                    Type::Vector(id) | Type::VectorRef(id) => self.tables.ctx.vector_elem(id) == wanted_elem,
                    Type::ArrayOf(id, _) => self.tables.ctx.array_elem(id) == wanted_elem,
                    Type::Slice(id) => self.tables.ctx.slice_elem(id) == wanted_elem,
                    _ => false,
                };
                if !matches_element {
                    return Err(self.fail(&format!("argument must be {}, found {}", self.type_spelling(expected), self.type_spelling(actual))));
                }
                if let Some((start_range, end_range)) = range_bounds {
                    if start_range.is_empty() || end_range.is_empty() {
                        self.seek_scalar_offset(argument.range.start);
                        return Err(self.fail("a slice range needs both bounds; write 'start..end'"));
                    }
                    let start = self.lower_slice_bound(start_range, slots)?;
                    let end = self.lower_slice_bound(end_range, slots)?;
                    if matches!(actual, Type::Vector(_) | Type::VectorRef(_)) && !self.is_borrowed(slot) {
                        self.legacy_borrow.call_borrows.push((slot, self.bindings.scopes.len()));
                    }
                    self.seek_scalar_offset(argument.range.start);
                    let (line, column) = self.position();
                    args.push(Argument::Value(Expr::SliceRange(slot, actual, wanted_elem, Box::new(start), Box::new(end), line, column, false)));
                    continue;
                }
                if matches!(actual, Type::Vector(_) | Type::VectorRef(_)) && !self.is_borrowed(slot) {
                    self.legacy_borrow.call_borrows.push((slot, self.bindings.scopes.len()));
                }
                self.seek_scalar_offset(argument.range.start);
                let (line, column) = self.position();
                args.push(Argument::Value(Expr::SliceOf(slot, actual, wanted_elem, line, column, false)));
                continue;
            }
            // A container or struct borrow takes the binding's
            // address (`Argument::Borrow`); the same classify rules,
            // messages and statement-scoped borrow registers the typed
            // route uses.
            if matches!(expected, Type::VectorRef(_) | Type::ArrayOf(..) | Type::StructRef(_) | Type::StructMut(_) | Type::MapRef(_)) {
                self.lower_borrowed_argument(argument, expected, &mut args, slots)?;
                continue;
            }
            let (value, actual) = match prelowered.get_mut(index).and_then(Option::take) {
                Some(pair) => pair,
                None => {
                    // A bare prelude variant takes its type arguments from the
                    // parameter's declared enum type: `take(Option::None)`.
                    let annotated = if matches!(expected, Type::Enum(..)) {
                        self.lower_annotation_enum_construction(argument, expected, slots)?
                    } else {
                        None
                    };
                    match annotated {
                        Some(pair) => pair,
                        None => self.lower_scalar_body_expression(argument, slots)?,
                    }
                }
            };
            // A `&string` parameter is a read-only view: the argument
            // lowers as `Argument::View` and nothing moves (the typed
            // route's `typed_call_argument` for a `StrView`).
            if matches!(expected, Type::StrView) {
                if !matches!(actual, Type::String | Type::StrView) {
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self.fail(&format!("argument must be a string or string view, found {}", actual.name(self.tables.ctx))));
                }
                args.push(Argument::View(value));
                continue;
            }
            let checked_self = if let (Some(atom), Expr::Variable(slot, ..)) = (receiver_value(argument), &value) {
                self.seek_scalar_offset(atom.range.end);
                self.check_variable_move(*slot)?;
                true
            } else {
                false
            };
            self.check_value_argument_type(callee_name, index, expected, actual, Some(&argument.range))?;
            // An owned aggregate passed by value moves: later uses
            // are rejected (E0102), and the drops pass trims the
            // Frees lists for this slot.
            if self.is_owned(actual)
                && let Expr::Variable(slot, ..) = &value {
                    if !checked_self {
                        self.check_variable_move(*slot)?;
                    }
                    self.legacy_borrow.moved.insert(*slot);
                }
            args.push(Argument::Value(value));
        }
        if args.len() != params.len() {
            return Err(self.fail(&format!("function '{callee_name}' expects {} arguments, got {}", params.len(), args.len())));
        }
        Ok(args)
    }

    /// `tokenize(text, sep)` from the shared nodes. Only the shapes the
    /// typed route accepts without further diagnostics (a string variable or
    /// a string field of a struct variable, a string/view separator) lower
    /// here; everything else returns None and keeps the typed parser's pinned
    /// messages.
    pub(super) fn lower_borrowed_argument(
        &mut self,
        argument: &ae_syntax::expression::Expression,
        expected: Type,
        args: &mut Vec<Argument>,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
            // A binding already spelled as a borrow (`&vec`/`&Struct`, a
            // `for` element view) forwards its pointer unchanged: the
            // argument is the binding itself, not `&binding`.
            if let ExpressionKind::Atom(Kind::Ident(borrowed)) = &argument.kind
                && let Some(&(slot, _, actual)) = self.bindings.names.get(borrowed)
                && matches!(super::declarations::CallBorrow::classify(expected, actual), Some(super::declarations::CallBorrow::Forward))
            {
                if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                    return Err(moved_value_hint(self.binding_label(
                        self.fail(&format!("cannot borrow '{borrowed}' because it was moved")).with_code("E0102"), slot)));
                }
                args.push(Argument::Borrow(slot, false));
                return Ok(());
            }
            let ExpressionKind::BorrowArgument { name: borrowed, mutable: argument_mutability, name_range, fields, index: element_index } = &argument.kind else {
                // An arbitrary expression already of the borrow type
                // (a heap-slot deref view, ADR-0245): forward the
                // pointer value directly — the callee's map calls
                // consume the same shape a `&name` argument gives.
                if !matches!(argument.kind, ExpressionKind::Index { .. } | ExpressionKind::Field { .. }) {
                    self.seek_scalar_offset(argument.range.start);
                    let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
                    if actual == expected {
                        self.seek_scalar_offset(argument.range.end);
                        args.push(Argument::Value(value));
                        return Ok(());
                    }
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self.fail(&format!("argument must be {}, found {}", self.type_spelling(expected), self.type_spelling(actual))));
                }
                self.seek_scalar_offset(argument.range.end);
                // A borrow argument names a binding or a place inside one
                // (`&name`, `&name[index]`, `&name.field`); a bare element
                // or field expression is not an addressable argument.
                if matches!(argument.kind, ExpressionKind::Index { .. } | ExpressionKind::Field { .. }) {
                    return Err(self.fail("this parameter borrows a binding; pass '&name', '&name[index]' or '&name.field'"));
                }
                return Err(self.fail("expected Amp, found the argument"));
            };
            // A place borrow: `&name[index]`, `&name.field`, and
            // `&name.field[index]`. The place is addressed in place (a
            // struct/vector element read is a view), so the callee sees
            // the owner's storage; the borrow lives only for the call.
            if element_index.is_some() || !fields.is_empty() {
                let wants_mut = matches!(expected, Type::StructMut(_));
                if *argument_mutability && !wants_mut {
                    self.seek_scalar_offset(name_range.start);
                    return Err(self.fail("this parameter borrows a field or element immutably; write '&name.field' or '&name[index]'"));
                }
                if wants_mut && !*argument_mutability {
                    self.seek_scalar_offset(name_range.start);
                    return Err(self.fail("this parameter borrows mutably; write '&mut name.field' or '&mut name[index]'"));
                }
                let &(slot, binding_mutable, actual) = self.bindings.names.get(borrowed).ok_or_else(|| {
                    self.fail(&format!("unknown variable '{borrowed}'")).with_code("E0101")
                })?;
                if wants_mut && !binding_mutable && !matches!(actual, Type::SliceMut(_)) {
                    return Err(self.immutable_binding_error(self.fail(&format!("cannot borrow '{borrowed}' mutably: it was declared without 'var'")).with_code("E0103"), slot));
                }
                if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                    return Err(moved_value_hint(self.binding_label(
                        self.fail(&format!("cannot borrow '{borrowed}' because it was moved")).with_code("E0102"), slot)));
                }
                if self.parser_owns_borrows() && wants_mut && self.is_borrowed(slot) && !self.only_view_borrows_active(slot) {
                    return Err(self.fail(&format!("cannot borrow '{borrowed}' mutably while it is borrowed in this statement")).with_code("E0106"));
                }
                self.seek_scalar_offset(argument.range.start);
                let (line, column) = self.position();
                let mut ty = actual;
                let mut place = Expr::Variable(slot, actual, line, column);
                for (field, field_range) in fields {
                    let sid = match ty {
                        Type::Struct(sid) | Type::StructMut(sid) | Type::StructRef(sid) => sid,
                        other => {
                            return Err(self.error_at(field_range.start, &format!(
                                "only a struct has fields, found {}", other.name(self.tables.ctx),
                            )));
                        }
                    };
                    let fty = field_ty_in(sid, field, self.tables.structs).ok_or_else(|| {
                        self.error_at(field_range.start, &format!("struct '{}' has no field '{field}'", self.tables.structs[sid].name))
                    })?;
                    place = Expr::Field(Box::new(place), field.clone(), fty);
                    ty = fty;
                }
                if let Some(index_range) = element_index {
                    // The root may itself be a `&vec` parameter or a
                    // `&[T]` slice: indexing reads the storage the lender
                    // owns (ADR-0236 rung 2 borrows one slice element).
                    let (element, place_kind, array_len) = match ty {
                        Type::Vector(id) | Type::VectorRef(id) => (self.tables.ctx.vector_elem(id), 0, 0),
                        Type::Slice(id) | Type::SliceMut(id) => (self.tables.ctx.slice_elem(id), 1, 0),
                        Type::ArrayOf(id, len) => (self.tables.ctx.array_elem(id), 2, len),
                        other => {
                            return Err(self.error_at(name_range.start, &format!(
                                "'&{borrowed}...' needs a vector, slice or array place to index, found {}", other.name(self.tables.ctx),
                            )));
                        }
                    };
                    let start = self.cursor.tokens.partition_point(|token| token.offset < index_range.start);
                    let Ok((index_expression, _)) = ae_syntax::expression::parse_expression_tokens(&self.cursor.file, self.cursor.source, &self.cursor.tokens, start, false) else {
                        return Err(self.error_at(index_range.start, "invalid index expression"));
                    };
                    self.seek_scalar_offset(index_range.start);
                    let (index_value, index_ty) = self.lower_scalar_body_expression(&index_expression, slots)?;
                    if index_ty != Type::Int(IntTy::I64) {
                        return Err(self.fail("vector index must be an integer"));
                    }
                    place = match place_kind {
                        1 => Expr::SliceIndex(slot, Box::new(index_value), line, column, element),
                        2 => Expr::Index(slot, array_len, Box::new(index_value), line, column, element),
                        _ => Expr::VecIndexOf(Box::new(place), Box::new(index_value), line, column, element),
                    };
                    ty = element;
                }
                let borrows_place = match expected {
                    Type::StructRef(sid) => matches!(ty, Type::Struct(found) if found == sid),
                    Type::StructMut(sid) => matches!(ty, Type::Struct(found) if found == sid),
                    Type::VectorRef(wanted) => matches!(ty, Type::Vector(found) if found == wanted),
                    // A borrowed map takes the owner's header pointer
                    // directly (ADR-0245): the argument's MapOf place
                    // IS the pointer the map calls consume.
                    Type::MapRef(wanted) => matches!(ty, Type::MapOf(found) if found == wanted),
                    _ => false,
                };
                if !borrows_place {
                    let shape = if ty == Type::String { Type::StrView } else { ty };
                    return Err(self.fail(&format!(
                        "argument must be {}, found {}",
                        expected.name(self.tables.ctx),
                        shape.name(self.tables.ctx),
                    )));
                }
                if wants_mut {
                    self.legacy_borrow.mut_borrows.push((slot, self.bindings.scopes.len()));
                } else if !self.is_borrowed(slot) {
                    self.legacy_borrow.call_borrows.push((slot, self.bindings.scopes.len()));
                }
                args.push(Argument::Value(Expr::BorrowAs(Box::new(place), wants_mut, line, column)));
                return Ok(());
            }
            if matches!(expected, Type::StructMut(_)) && !*argument_mutability {
                self.seek_scalar_offset(name_range.start);
                return Err(self.fail("this parameter borrows mutably; write the argument as '&mut name'"));
            }
            if *argument_mutability && !matches!(expected, Type::StructMut(_) | Type::MapRef(_)) {
                self.seek_scalar_offset(name_range.start);
                return Err(self.fail("this parameter borrows read-only; write the argument as '&name'"));
            }
            self.seek_scalar_offset(argument.range.end);
            let &(slot, binding_mutable, actual) = self.bindings.names.get(borrowed).ok_or_else(|| {
                self.fail(&format!("unknown variable '{borrowed}'")).with_code("E0101")
            })?;
            let Some(borrow) = super::declarations::CallBorrow::classify(expected, actual) else {
                let shape = match expected {
                    Type::VectorRef(id) => Type::Vector(id),
                    _ => expected,
                };
                return Err(self.fail(&format!("argument must be {}, found {}", shape.name(self.tables.ctx), actual.name(self.tables.ctx))));
            };
            if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                return Err(moved_value_hint(self.binding_label(
                    self.fail(&format!("cannot borrow '{borrowed}' because it was moved")).with_code("E0102"), slot)));
            }
            match (expected, borrow) {
                (Type::StructRef(_), super::declarations::CallBorrow::Struct { address }) => {
                    if self.legacy_borrow.mut_borrows.iter().any(|&(bid, _)| bid == slot) {
                        return Err(self.fail(&format!("cannot borrow '{borrowed}' while it is mutably borrowed in this statement")));
                    }
                    // The borrow lives only as long as this call.
                    if !self.is_borrowed(slot) {
                        self.legacy_borrow.call_borrows.push((slot, self.bindings.scopes.len()));
                    }
                    args.push(Argument::Borrow(slot, address));
                }
                (Type::StructRef(_), super::declarations::CallBorrow::Forward) => {
                    args.push(Argument::Borrow(slot, false));
                }
                (Type::StructMut(_), super::declarations::CallBorrow::Struct { address }) => {
                    if !binding_mutable {
                        return Err(self.immutable_binding_error(self.fail(&format!("cannot borrow '{borrowed}' mutably: it was declared without 'var'")).with_code("E0103"), slot));
                    }
                    if self.parser_owns_borrows() && self.is_borrowed(slot) {
                        // The callee may write any field, so the
                        // call releases the viewed bytes at the
                        // call point; with only view borrows
                        // active the conflict defers to the
                        // graph's ordered adjudication.
                        if !self.only_view_borrows_active(slot) {
                            return Err(self.fail(&format!("cannot borrow '{borrowed}' mutably while it is borrowed in this statement")).with_code("E0106"));
                        }
                        // The conflict points at the borrowed name, the token the
                        // typed parser's cursor ends on (col of `d`
                        // in `&mut d`, not the `&`).
                        self.legacy_borrow.deferred_write_conflicts.push((slot, name_range.start, borrowed.clone(), "mutate", None));
                    }
                    self.legacy_borrow.mut_borrows.push((slot, self.bindings.scopes.len()));
                    args.push(Argument::Borrow(slot, address));
                }
                (Type::VectorRef(_) | Type::ArrayOf(..) | Type::MapRef(_), borrow) => {
                    // An owned vector takes the address; a
                    // parameter already spelled `&vec` forwards
                    // its pointer unchanged. A borrowed map is the
                    // same shape (ADR-0245): the header pointer
                    // travels, and the map surface's mutability
                    // convention has no `&mut` spelling.
                    args.push(Argument::Borrow(slot, borrow.address()));
                }
                _ => {
                    let shape = match expected {
                        Type::VectorRef(id) => Type::Vector(id),
                        _ => expected,
                    };
                    return Err(self.fail(&format!("argument must be {}, found {}", shape.name(self.tables.ctx), actual.name(self.tables.ctx))));
                }
            }
        Ok(())
    }

}
