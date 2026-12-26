use crate::frontend::*;
use crate::frontend::parser::{moved_value_hint, SharedExpressionEffects};
use crate::frontend::route_marks::*;
use super::literals::vector_element_read_type;

impl<'a> Parser<'a> {
    pub(super) fn lower_scalar_call(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Call { callee, arguments } = &expression.kind else {
            unreachable!("lower_scalar_call is only called for a call expression")
        };
        Ok({
        // A typed-only intrinsic (`ptr_write`, `ptr_drop_in_place`,
        // `bytes`): the typed expression parser owns the operational
        // checks and the shape. Bounded by the following operator.
        // The pointer-store intrinsics and `bytes` lower from the
        // shared nodes when their shapes are the supported ones; a
        // shape that needs a typed diagnostic keeps the delegation.
        if let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind
            && matches!(name.as_str(), "ptr_write" | "ptr_drop_in_place" | "bytes")
            && let Some(lowered) = self.lower_shared_intrinsic(name, expression, arguments, slots)? {
                return Ok(lowered);
            }
        // `tokenize(text, sep)` builds a cursor over a string
        // variable (or a struct's string field): the base's borrow and
        // the separator check are the typed rule, applied to the
        // shared nodes. Any other shape keeps the typed delegation.
        if let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind
            && name == "tokenize"
            && let Some(lowered) = self.lower_shared_tokenize(expression, arguments, slots)? {
                return Ok(lowered);
            }
        if let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind
            && typed_intrinsic(name) {
            self.seek_scalar_offset(expression.range.start);
            let parsed = self.unsupported_expression()?;
            self.seek_scalar_offset(expression.range.end);
            return Ok(parsed);
        }
        // An enum variant with payload (`Shape::Circle(3)`): lower
        // the payload from the shared nodes. A qualified name that is
        // not a variant (an associated call) returns None and keeps
        // the typed delegation below.
        if self.resolved_expressions().enum_constructors.contains(&expression.range.start)
            && let Some((value, ty)) = self.lower_shared_enum_construction(callee, arguments, slots)? {
                return Ok((value, ty));
            }
        // A bare generic-enum variant with a payload (`Result::Ok(1)`): the
        // spelling omits the type arguments, so the expected type must name
        // the enum. The payload-free form reports the same diagnostic from the
        // scalar dispatcher.
        if let ExpressionKind::Qualified { base, name } = &callee.kind
            && let ExpressionKind::Atom(Kind::Ident(base_name)) = &base.kind
            && self.tables.generics.names.contains_key(base_name)
        {
            return Err(self.generic_enum_inference_error(base_name, name, callee.range.start));
        }
        // An associated call on a plain type (`Point::new(1)`,
        // `Shape::circle(2)`, `Self::circle(..)`) or a generic
        // instance (`Wrapper[i64]::new(..)`): the impl template
        // answers the signature and the shared argument lowering
        // builds the call. A receiver-taking entry, a private entry or
        // an unknown method returns None so the typed postfix layer
        // still owns those diagnostics.
        if let Some((value, ty)) = self.lower_shared_associated_call(callee, arguments, expression)? {
            return Ok((value, ty));
        }
        // An associated call (`Point::new(1)`): the typed postfix layer
        // builds the instance and owns the pinned diagnostics. Bounded
        // by the following operator, like a chained method receiver.
        if let ExpressionKind::Qualified { name: method_name, .. } = &callee.kind {
            if method_name == "drop" {
                return Err(self.error_at(callee.range.start, "destructor 'drop' cannot be called directly").with_code("E0302"));
            }
            self.seek_scalar_offset(expression.range.start);
            let parsed = self.unsupported_expression()?;
            self.seek_scalar_offset(expression.range.end);
            return Ok(parsed);
        }
        if let Some((value, ty)) = self.lower_scalar_method_call(expression, slots)? {
            return Ok((value, ty));
        }
        if let ExpressionKind::BracketedCallTarget { .. } = &callee.kind {
            return self.lower_scalar_bracketed_call(expression, slots);
        }
        if let Some((value, ty)) = self.lower_scalar_atom_call(expression, slots)? {
            return Ok((value, ty));
        }
        let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind else {
            let (callee_expr, callee_ty) = self.lower_scalar_body_expression(callee, slots)?;
            if let Type::Fn(sig) = callee_ty {
                let (args, ret) = self.lower_fn_sig_call_args("<fn>", sig, expression, arguments, slots)?;
                self.seek_scalar_offset(expression.range.end);
                return Ok((Expr::FnExprCall(Box::new(callee_expr), args, ret, sig), ret));
            }
            return Err(self.error_at(callee.range.start, &format!("cannot call a value of type {}", callee_ty.name(self.tables.ctx))));
        };
        if self.tables.ctx.deprecated_fns.contains(name)
            && self.tables.ctx.warned_deprecated.insert(name.clone())
        {
            eprintln!("ae: warning: '{name}' is deprecated");
        }
        if self.tables.ctx.unstable_fns.contains(name)
            && self.tables.ctx.warned_unstable.insert(name.clone())
        {
            eprintln!("ae: warning: '{name}' is unstable and outside the 1.0 compatibility promise");
        }
        let signature = match self.tables.functions.get(name).cloned() {
            Some(signature) => signature,
            // A bare call infers direct value parameters (and the
            // existing Callable-bound shapes). Without enough
            // evidence, keep the explicit-type-argument remedy.
            None if self.tables.generics.fn_names.contains_key(name) => {
                let gid = self.tables.generics.fn_names[name];
                if let Some((call_expr, call_ret)) = self.try_lower_inferred_generic_call(name, gid, expression.range.start, expression.range.end, arguments, slots)? {
                    self.seek_scalar_offset(expression.range.end);
                    return Ok((call_expr, call_ret));
                }
                return Err(self.error_at(callee.range.start, &format!("'{name}' is a generic function; write its type arguments, e.g. {name}[i64](...)")).with_code("E0502"));
            }
            // Not a plain function: a trait method of one of this
            // instance's constrained parameters. The substitution picks
            // the concrete impl, so the call stays monomorphized.
            None => self.resolve_trait_call(name, callee.range.start)?,
        };
        if signature.file != self.cursor.file && !signature.public {
            // The typed route's import visibility rule.
            return Err(self.error_at(callee.range.start, &format!("function '{name}' is private to {} (mark it 'pub' to export it)", signature.file)));
        }
        if (signature.extern_c || self.tables.ctx.is_unsafe_fn(signature.id)) && self.guards.unsafe_depth == 0 {
            return Err(self.error_at(callee.range.start, &format!("call to unsafe function '{name}' requires 'unsafe'")).with_code("E0701"));
        }
                        let args = self.lower_value_arguments(name, arguments, &signature.params, slots)?;
        self.seek_scalar_offset(expression.range.end);
        (self.call_at(expression.range.end, signature.id, args, signature.ret), signature.ret)
        })
    }

    pub(super) fn lower_scalar_specialization(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        _slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Specialization { base, arguments } = &expression.kind else {
            unreachable!("lower_scalar_specialization is only called for its own expression variant")
        };
        Ok({
        // A bracket the syntax tree kept as a specialization on a
        // value name (`arr[j]`): the bracket contents are a spelling
        // range, so the resolved scan has no read facts for the index.
        // A name binding indexed by a bare name or number is lowered
        // here by consulting the binding table; every other shape
        // keeps the typed disambiguation.
        let mut lowered = None;
        if arguments.len() == 1
            && let ExpressionKind::Atom(Kind::Ident(name)) = &base.kind
            && !self.tables.struct_names.contains_key(name)
            && !self.tables.enum_names.contains_key(name)
            && !self.tables.generics.struct_names.contains_key(name)
            && !self.tables.generics.names.contains_key(name)
            && let Some(&(slot, _, ty)) = self.bindings.names.get(name)
            && matches!(ty, Type::ArrayOf(..) | Type::Vector(_) | Type::VectorRef(_))
        {
            if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                self.seek_scalar_offset(base.range.start);
                return Err(moved_value_hint(self.binding_label(
                    self.fail(&format!("cannot use '{name}' because it was moved")).with_code("E0102"), slot,
                )));
            }
            let start = self.cursor.tokens.partition_point(|token| token.offset < arguments[0].start);
            if let Ok((index, _)) = ae_syntax::expression::parse_expression_tokens(&self.cursor.file, self.cursor.source, &self.cursor.tokens, start, false) {
                self.seek_scalar_offset(index.range.start);
                let index_position = self.position();
                let index_value = match &index.kind {
                    ExpressionKind::Atom(Kind::Ident(bound)) => self.bindings.names.get(bound).map(|&(id, _, ity)| (Expr::Variable(id, ity, index_position.0, index_position.1), ity)),
                    ExpressionKind::Atom(Kind::Number(value)) => Some((Expr::Number(*value), Type::Int(IntTy::I64))),
                    _ => None,
                };
                if let Some((index_value, Type::Int(IntTy::I64))) = index_value {
                    self.seek_scalar_offset(base.range.end);
                    // ADR-0250 vector rung: a moved element slot is a
                    // use after move; a dynamic read cannot be proven
                    // disjoint after any element move.
                    self.check_partial_element_read(slot, &index_value)?;
                    let (line, column) = self.position();
                    lowered = Some(match ty {
                        Type::ArrayOf(elem_id, len) => {
                            let elem_ty = self.tables.ctx.array_elem(elem_id);
                            (Expr::Index(slot, len, Box::new(index_value), line, column, elem_ty), elem_ty)
                        }
                        Type::Slice(id) | Type::SliceMut(id) => {
                            let element = self.tables.ctx.slice_elem(id);
                            (Expr::SliceIndex(slot, Box::new(index_value), line, column, element), vector_element_read_type(element, self.tables.structs))
                        }
                        Type::Vector(id) | Type::VectorRef(id) => {
                            let element = self.tables.ctx.vector_elem(id);
                            let borrowed = matches!(ty, Type::VectorRef(_));
                            if element == Type::String {
                                (Expr::StrVecIndex(slot, Box::new(index_value), line, column, borrowed), Type::StrView)
                            } else if let Type::Vector(inner) = element {
                                // An owned element is a view: the
                                // outer vector keeps the storage.
                                (Expr::VecIndex(slot, Box::new(index_value), line, column, borrowed, element), Type::VectorRef(inner))
                            } else if let Type::Struct(sid) = element
                                && !self.tables.structs[sid].is_copy {
                                // An owned struct element reads as a
                                // borrow; a Copy struct stays a value.
                                (Expr::VecIndex(slot, Box::new(index_value), line, column, borrowed, element), Type::StructRef(sid))
                            } else {
                                (Expr::VecIndex(slot, Box::new(index_value), line, column, borrowed, element), element)
                            }
                        }
                        _ => unreachable!(),
                    });
                }
            }
        }
        match lowered {
            Some((value, ty)) => (value, ty),
            None => {
                self.seek_scalar_offset(expression.range.start);
                self.unsupported_expression()?
            }
        }
        })
    }

    pub(super) fn lower_scalar_bracketed_call(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Call { callee, arguments } = &expression.kind else {
            unreachable!("lower_scalar_bracketed_call is only called for a call expression")
        };
        let ExpressionKind::BracketedCallTarget { base, arguments: type_arguments } = &callee.kind else {
            unreachable!("lower_scalar_bracketed_call is only called for a bracketed target")
        };
        // `ptr::null[T]()` (spec/unsafe.md 2.1): a qualified path
        // with one type argument naming the pointee. The value is
        // a null `*mut T`; `is_null` is the only read.
        if let ExpressionKind::Qualified { base: prefix, name } = &base.kind
            && matches!(prefix.kind, ExpressionKind::Atom(Kind::Ident(ref word)) if word == "ptr")
            && name == "null"
            && type_arguments.len() == 1
        {
            let spelling = self.cursor.source.get(type_arguments[0].clone())
                .ok_or_else(|| self.error_at(type_arguments[0].start, "cannot read the null pointer's pointee type"))?
                .trim().to_owned();
            let pointee_ty = self.sig.subst.get(spelling.as_str()).copied()
                .or_else(|| super::types::scalar_type(&spelling))
                .or_else(|| (spelling == "string").then_some(Type::String))
                .or_else(|| self.tables.struct_names.get(&spelling).map(|&sid| Type::Struct(sid)))
                .or_else(|| self.tables.enum_names.get(&spelling).map(|&eid| Type::Enum(self.tables.enums[eid].name, eid)))
                .ok_or_else(|| self.error_at(type_arguments[0].start, &format!("'ptr::null' needs a pointee type; '{spelling}' is not one")))?;
            let id = self.tables.ctx.intern_pointee(pointee_ty);
            self.seek_scalar_offset(expression.range.end);
            let (line, column) = self.position();
            return Ok((Expr::PtrNull(id, line, column), Type::PtrMut(id)));
        }
        let ExpressionKind::Atom(Kind::Ident(name)) = &base.kind else {
            return Err(self.fail("this call form is not supported by the body route"));
        };
        // The C layout queries are spelled like a generic call but read a
        // repr(C) layout: cursor on the `[` for the shared reader.
        if matches!(name.as_str(), "c_size_of" | "c_align_of" | "c_offset_of") {
            self.seek_scalar_offset(base.range.start);
            self.cursor.pos += 1;
            let (value, ty) = self.c_layout_expr(name, arguments.first())?;
            self.seek_scalar_offset(expression.range.end);
            return Ok((value, ty));
        }
        let Some(&gid) = self.tables.generics.fn_names.get(name) else {
            return Err(self.error_at(base.range.start, &format!("'{name}' is not a generic function")));
        };
        // An explicit generic call: the type arguments choose the
        // instance. Instantiate first (the same instance map the
        // typed route fills), then lower the argument list against
        // the substituted signature.
        self.seek_scalar_offset(base.range.start);
        // `seek_scalar_offset` lands on the name; the type
        // argument reader starts at the `[` that follows.
        self.cursor.pos += 1;
        let type_args = self.generic_call_type_arguments(base.range.start)?;
        let (id, params, ret) = self.instantiate_fn(gid, type_args, base.range.start)?;
        // The argument list follows the type arguments; lower it
        // against the substituted signature with the same value,
        // borrow and move rules a direct call uses.
        let args = self.lower_value_arguments(name, arguments, &params, slots)?;
        self.seek_scalar_offset(expression.range.end);
        Ok((self.call_at(expression.range.end, id, args, ret), ret))
    }

    pub(super) fn lower_scalar_atom_call(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Call { callee, arguments } = &expression.kind else {
            unreachable!("lower_scalar_atom_call is only called for a call expression")
        };
        let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind else {
            return Ok(None);
        };
        if resolved_builtin(name) {
            return self.lower_resolved_builtin(name, expression, callee, arguments, slots).map(Some);
        }
        // A call on a closure value: the typed machinery reads the
        // captured slots at the call site (the leading arguments)
        // and parses the visible argument list.
        if matches!(self.bindings.names.get(name), Some(&(_, _, Type::Closure(_)))) {
            self.seek_scalar_offset(callee.range.end);
            let (value, ty) = self.closure_call_with(name, callee.range.start, arguments, slots)?;
            self.seek_scalar_offset(expression.range.end);
            return Ok(Some((value, ty)));
        }
        if let Some(&(slot, mutable, ty)) = self.bindings.names.get(name)
            && let Type::Struct(env_sid) | Type::StructRef(env_sid) | Type::StructMut(env_sid) = ty
            && let Some(env) = self.tables.generics.closure_envs.get(&env_sid).cloned()
        {
            self.seek_scalar_offset(callee.range.start);
            if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                return Err(moved_value_hint(self.binding_label(
                    self.fail(&format!("cannot use '{name}' because it was moved")).with_code("E0102"),
                    slot,
                )));
            }
            let (line, column) = self.position();
            let (mut args, ret) = self.lower_fn_sig_call_args(name, env.sig, expression, arguments, slots)?;
            let consume_once = env.kind == CallableKind::FnOnce || self.sig.fn_once_slots.contains(&slot);
            if consume_once {
                self.legacy_borrow.moved.insert(slot);
            }
            let env_arg = match env.kind {
                CallableKind::Fn => Argument::Borrow(slot, matches!(ty, Type::Struct(_))),
                CallableKind::FnMut => {
                    if !mutable && matches!(ty, Type::Struct(_)) {
                        return Err(self.error_at(callee.range.start, &format!("cannot call FnMut closure '{name}' because it is not declared 'var'")));
                    }
                    Argument::Borrow(slot, matches!(ty, Type::Struct(_)))
                }
                CallableKind::FnOnce => {
                    self.check_variable_move(slot)?;
                    Argument::Value(Expr::Variable(slot, ty, line, column))
                }
            };
            args.insert(0, env_arg);
            self.seek_scalar_offset(expression.range.end);
            return Ok(Some((self.call_at(expression.range.end, env.wrapper_fn_id, args, ret), ret)));
        }
        // A call through a function-typed value: the binding's
        // slot names the pointer the caller passed (ADR-0189).
        if let Some(&(slot, _, Type::Fn(sig))) = self.bindings.names.get(name) {
            if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
                return Err(moved_value_hint(self.binding_label(
                    self.fail(&format!("cannot use '{name}' because it was moved")).with_code("E0102"),
                    slot,
                )));
            }
            if self.sig.fn_once_slots.contains(&slot) {
                self.legacy_borrow.moved.insert(slot);
            }
            let (params, ret) = self.tables.ctx.fn_sig(sig);
            // Borrow arguments forwarded through a function value:
            // the shared argument lowering already applies the
            // classify rules and the statement-scoped borrow
            // registers, so a full-arity call lowers here. A shape
            // it does not cover keeps the typed delegation below.
            if arguments.len() == params.len()
                && arguments.iter().any(|argument| matches!(argument.kind, ExpressionKind::BorrowArgument { .. }))
            {
                let mut nodes_left = 128;
                let mut effects = SharedExpressionEffects::default();
                if let Some(args) = self.lower_shared_call_arguments(arguments, &params, 64, &mut nodes_left, &mut effects) {
                    self.commit_shared_effects(effects);
                    self.seek_scalar_offset(expression.range.end);
                    return Ok(Some((Expr::FnCall(slot, args, ret, sig), ret)));
                }
                // The helper refused a shape it cannot answer; a
                // same-slot borrow in one statement is the typed
                // route's rejection, so report it here.
                let mut borrows: Vec<(usize, String, usize, bool)> = Vec::new();
                for argument in arguments {
                    if let ExpressionKind::BorrowArgument { name, name_range, mutable, .. } = &argument.kind
                        && let Some(&(argument_slot, ..)) = self.bindings.names.get(name) {
                            if let Some((_, earlier_name, earlier_at, earlier_mutable)) = borrows.iter().find(|(slot, ..)| *slot == argument_slot) {
                                let (subject, at) = if *earlier_name == *name {
                                    (name.clone(), name_range.start)
                                } else {
                                    (earlier_name.clone(), *earlier_at)
                                };
                                let message = if *mutable || *earlier_mutable {
                                    format!("cannot borrow '{subject}' mutably while it is borrowed in this statement")
                                } else {
                                    format!("cannot borrow '{subject}' while it is mutably borrowed in this statement")
                                };
                                return Err(self.error_at(at, &message));
                            }
                            borrows.push((argument_slot, name.clone(), name_range.start, *mutable));
                        }
                }
            }
            // A borrow argument the shared lowering refused can
            // still be a typed diagnostic (an alias of the same
            // slot in one statement); delegate the whole call,
            // bounded by the following operator.
            if arguments.iter().any(|argument| matches!(argument.kind, ExpressionKind::BorrowArgument { .. })) {
                self.seek_scalar_offset(expression.range.start);
                let parsed = self.unsupported_expression()?;
                self.seek_scalar_offset(expression.range.end);
                return Ok(Some(parsed));
            }
            let (args, ret) = self.lower_fn_sig_call_args(name, sig, expression, arguments, slots)?;
            self.seek_scalar_offset(expression.range.end);
            return Ok(Some((Expr::FnCall(slot, args, ret, sig), ret)));
        }
        Ok(None)
    }

    pub(in crate::frontend) fn lower_shared_associated_call(
        &mut self,
        callee: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        expression: &ae_syntax::expression::Expression,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Qualified { base, name: method } = &callee.kind else { return Ok(None) };
        let type_name = match &base.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => {
                if name == "Self" {
                    match self.sig.impl_self {
                        Some(Type::Struct(sid)) => self.tables.structs[sid].name.clone(),
                        Some(Type::Enum(name, _)) => name.to_owned(),
                        _ => return Ok(None),
                    }
                } else {
                    name.clone()
                }
            }
            // A generic instance (`Wrapper[i64]::new(..)`): the cached or
            // freshly instantiated layout names the impl template, and the
            // instance method supplies the signature.
            _ => return Ok(self.lower_shared_generic_associated_call(base, method, arguments, expression)),
        };
        let public = if let Some(&sid) = self.tables.struct_names.get(&type_name) {
            let def = &self.tables.structs[sid];
            def.public || def.file == self.cursor.file || def.file == PRELUDE
        } else if let Some(&eid) = self.tables.enum_names.get(&type_name) {
            let def = &self.tables.enums[eid];
            def.public || def.file == self.cursor.file || def.file == PRELUDE
        } else {
            return Ok(None);
        };
        if !public {
            return Ok(None);
        }
        let key = format!("{type_name}#{method}");
        match self.tables.generics.inherent.get(&key).cloned() {
            Some(def) if def.receiver.is_some() => Err(self.error_at(callee.range.start, &format!(
                "'{type_name}::{method}' takes a receiver; call it as 'value.{method}(...)' instead")).with_code("E0301")),
            Some(def) if !def.signature.public => Ok(None),
            Some(def) => {
                let params = def.signature.params.clone();
                let mut nodes_left = 128;
                let mut effects = SharedExpressionEffects::default();
                let Some(args) = self.lower_shared_call_arguments(arguments, &params, 64, &mut nodes_left, &mut effects) else {
                    return Ok(None);
                };
                self.commit_shared_effects(effects);
                self.seek_scalar_offset(expression.range.end);
                Ok(Some((self.call_at(expression.range.end, def.signature.id, args, def.signature.ret), def.signature.ret)))
            }
            None => {
                // The typed route's missing-associated-function diagnostic
                // lists the type's impl entries, receiver-bearing ones too.
                let prefix = format!("{type_name}#");
                let mut names: Vec<String> = self.tables.generics.inherent.keys()
                    .filter_map(|entry| entry.strip_prefix(&prefix).map(str::to_owned))
                    .collect();
                names.sort();
                if names.is_empty() {
                    return Err(self.error_at(callee.range.end, &format!(
                        "type '{type_name}' has no methods; declare one in 'impl {type_name} {{ ... }}'")).with_code("E0301"));
                }
                Err(self.error_at(callee.range.end, &format!(
                    "type '{type_name}' has no associated function '{method}'; it has {}",
                    names.join(", "))).with_code("E0301"))
            }
        }
    }

    /// `Type[Args]::method(...)` on a generic struct or enum: instantiate the
    /// layout (cached first), find the associated function in the generic
    /// impl template, instantiate the method, and lower the arguments from
    /// the shared nodes. `None` keeps the typed diagnostics for a receiver
    /// entry, an unknown method or an argument shape the shared lowering does
    /// not cover.
    pub(in crate::frontend) fn lower_shared_generic_associated_call(
        &mut self,
        base: &ae_syntax::expression::Expression,
        method: &str,
        arguments: &[ae_syntax::expression::Expression],
        expression: &ae_syntax::expression::Expression,
    ) -> Option<(Expr, Type)> {
        use ae_syntax::expression::ExpressionKind;
        let (gname, type_ranges) = match &base.kind {
            ExpressionKind::Specialization { base, arguments }
            | ExpressionKind::BracketedCallTarget { base, arguments } => match &base.kind {
                ExpressionKind::Atom(Kind::Ident(name)) => (name.clone(), arguments.clone()),
                _ => return None,
            },
            _ => return None,
        };
        let shapes = self.loose_shape_arguments(&type_ranges)?;
        let type_args: Vec<Type> = shapes.iter().map(|shape| self.shape_type(shape, base.range.start)).collect::<Option<_>>()?;
        let instance = if let Some(&gid) = self.tables.generics.struct_names.get(&gname) {
            let sid = match self.cached_struct_specialization(&gname, &type_ranges) {
                Some(sid) => sid,
                None => self.instantiate_struct(gid, type_args.clone(), base.range.start).ok()?,
            };
            let (origin_gid, origin_args) = self.tables.generics.struct_origin.get(&sid).cloned()?;
            let gimpl = self.tables.generics.generic_impls.get(&gname)?.clone();
            let method_def = gimpl.methods.iter().find(|entry| entry.name == method)?.clone();
            if method_def.receiver.is_some() {
                return None;
            }
            self.instantiate_impl_method(&gname, method, sid, origin_gid, &origin_args, base.range.start).ok()?
        } else if let Some(&gid) = self.tables.generics.names.get(&gname) {
            let eid = match self.cached_enum_specialization(&gname, &type_ranges) {
                Some(eid) => eid,
                None => self.instantiate_enum(gid, type_args.clone(), base.range.start).ok()?,
            };
            let (origin_gid, origin_args) = self.tables.generics.enum_origin.get(&eid).cloned()?;
            let gimpl = self.tables.generics.generic_impls.get(&gname)?.clone();
            let method_def = gimpl.methods.iter().find(|entry| entry.name == method)?.clone();
            if method_def.receiver.is_some() {
                return None;
            }
            self.instantiate_impl_method(&gname, method, eid, origin_gid, &origin_args, base.range.start).ok()?
        } else {
            return None;
        };
        let (id, params, ret) = instance;
        let mut nodes_left = 128;
        let mut effects = SharedExpressionEffects::default();
        let args = self.lower_shared_call_arguments(arguments, &params, 64, &mut nodes_left, &mut effects)?;
        self.commit_shared_effects(effects);
        self.seek_scalar_offset(expression.range.end);
        Some((self.call_at(expression.range.end, id, args, ret), ret))
    }

    /// A variant path the shared tree spells `Enum::Variant` or
    /// `Enum::Variant(payload, ...)`: lower the payload from the shared nodes
    /// instead of handing the tokens back to the typed parser. `None` means
    /// the path names no variant (an associated call or function value), and
    /// the caller keeps the typed delegation for it.
    pub(in crate::frontend) fn coerce_to_fn(
        &self,
        expr: Expr,
        actual: Type,
        expected: Type,
        context: &str,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        if actual == expected {
            return Ok((expr, actual));
        }
        let Type::Fn(sig) = expected else {
            return Ok((expr, actual));
        };
        let cid = match (&expr, actual) {
            (Expr::ClosureLit(cid), _) => *cid,
            (_, Type::Closure(cid)) => cid,
            _ => return Ok((expr, actual)),
        };
        let def = &self.tables.generics.closures[cid];
        if !def.value_captures.is_empty() || !def.borrow_captures.is_empty() {
            return Err(self.fail("a closure with captures cannot be passed as a function value; make it parameter-only or bind its inputs as arguments").with_code("E0501"));
        }
        let (params, returns) = self.tables.ctx.fn_sig(sig);
        if def.params != params || def.ret != returns {
            let got = format!(
                "fn({}) -> {}",
                def.params.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(", "),
                def.ret.name(self.tables.ctx),
            );
            return Err(self.fail(&format!("{context}: expected {}, found {got}", expected.name(self.tables.ctx))));
        }
        Ok((Expr::FnRef(def.fn_id, sig), expected))
    }

    pub(super) fn lower_fn_sig_call_args(
        &mut self,
        callee_name: &str,
        sig: usize,
        _expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Vec<Argument>, Type), ae_span::Diagnostic> {
        let (params, ret) = self.tables.ctx.fn_sig(sig);
        let mut args = Vec::with_capacity(arguments.len());
        for (index, argument) in arguments.iter().enumerate() {
            self.seek_scalar_offset(argument.range.start);
            let Some(expected) = params.get(index).copied() else {
                return Err(self.fail(&format!("too many arguments to '{callee_name}'")));
            };
            let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
            let (value, actual) = self.coerce_to_fn(
                value,
                actual,
                expected,
                &format!("argument {} to '{callee_name}'", index + 1),
            )?;
            if matches!(expected, Type::StrView) {
                if !matches!(actual, Type::String | Type::StrView) {
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self.fail(&format!(
                        "argument must be a string or string view, found {}",
                        actual.name(self.tables.ctx)
                    )));
                }
                args.push(Argument::View(value));
                continue;
            }
            self.check_value_argument_type(callee_name, index, expected, actual, Some(&argument.range))?;
            if self.is_owned(actual)
                && let Expr::Variable(source, ..) = &value
            {
                self.legacy_borrow.moved.insert(*source);
            }
            args.push(Argument::Value(value));
        }
        if args.len() != params.len() {
            return Err(self.fail(&format!(
                "function '{callee_name}' expects {} arguments, got {}",
                params.len(),
                args.len()
            )));
        }
        Ok((args, ret))
    }

}
