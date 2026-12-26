use crate::frontend::*;
use crate::frontend::parser::moved_value_hint;
use super::walk::{borrow_capture_form, collect_capture_uses};

impl Parser<'_> {
    pub(in crate::frontend) fn closure_literal(&mut self) -> Result<(Expr, Type), ae_span::Diagnostic> {
        let lit_offset = self.cursor.tokens[self.cursor.pos].offset;
        // Pass 1 binds every name of the enclosing scope so the body parses
        // once; the walk afterwards says which of them the body actually
        // used, and the moved set says which of those it consumed.
        let mut outer: Vec<(String, usize, bool, Type)> = self.bindings.names.iter()
            .map(|(name, &(id, mutable, ty))| (name.clone(), id, mutable, ty))
            .collect();
        // Keep generated capture slots in binding order across compiler runs.
        outer.sort_unstable_by_key(|(_, id, _, _)| *id);
        // Both forms start their body range ON the opening token: the pipe
        // form's parameter section consumes the pipe, the Or form's skips
        // Or and the arrow beside it.
        let body_start = self.cursor.pos;
        // Two probes decide the capture modes. The first binds every
        // borrowable capture in its read-only form, so a body that only reads
        // gets borrow captures and the closure stays callable any number of
        // times; if that body fails — because some capture is used where an
        // owned value is required, like a returned string — the second probe
        // binds everything owned and every capture becomes a value capture
        // that its call moves (FnOnce, which is sound for the same reason a
        // plain call is).
        let borrow_probe: Vec<(String, Type)> = outer.iter()
            .map(|(name, _, _, ty)| (name.clone(), borrow_capture_form(ty).unwrap_or(*ty)))
            .collect();
        let id1 = self.tables.generics.next_fn_id;
        self.tables.generics.next_fn_id += 1;
        let probe = self.parse_closure_body(id1, body_start, &borrow_probe);
        let (probe, value_mode) = match probe {
            Ok((function, _moved, _)) => (function, false),
            Err(_) => {
                let id1b = self.tables.generics.next_fn_id;
                self.tables.generics.next_fn_id += 1;
                let owned_probe: Vec<(String, Type)> = outer.iter()
                    .map(|(name, _, _, ty)| (name.clone(), *ty))
                    .collect();
                let (function, _moved, _) = self.parse_closure_body(id1b, body_start, &owned_probe)?;
                (function, true)
            }
        };
        let (used, mutated) = collect_capture_uses(&probe);
        // The probe bound its captures in order as its leading parameters, so
        // a used parameter slot names exactly one candidate capture.
        let capture_names: Vec<&String> = probe.params.iter().take(borrow_probe.len())
            .zip(borrow_probe.iter())
            .filter(|((var_id, _), _)| used.contains(var_id))
            .map(|(_, (name, _))| name)
            .collect();
        let mutated_names: Vec<&String> = probe.params.iter().take(borrow_probe.len())
            .zip(borrow_probe.iter())
            .filter(|((var_id, _), _)| mutated.contains(var_id))
            .map(|(_, (name, _))| name)
            .collect();
        let mut value_captures: Vec<(usize, Type)> = Vec::new();
        let mut borrow_captures: Vec<(usize, Type)> = Vec::new();
        let mut mut_captures: Vec<(usize, Type)> = Vec::new();
        let mut bindings: Vec<(String, Type)> = Vec::new();
        for (name, outer_id, mutable, ty) in &outer {
            if !capture_names.contains(&name) { continue; }
            if mutated_names.contains(&name) {
                if !*mutable || !is_copy_type(*ty, self.tables.structs, self.tables.enums) {
                    return Err(self.error_at(lit_offset, &format!(
                        "a closure cannot mutate captured variable '{name}' in this version: captures are by value or read-only, so write the loop or the update in the enclosing scope")).with_code("E0501"));
                }
                if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(outer_id) {
                    return Err(moved_value_hint(self.binding_label(self.error_at(lit_offset, &format!("cannot capture '{name}' because it was moved")).with_code("E0102"), *outer_id)));
                }
                mut_captures.push((*outer_id, *ty));
                continue;
            }
            if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(outer_id) {
                return Err(moved_value_hint(self.binding_label(self.error_at(lit_offset, &format!("cannot capture '{name}' because it was moved")).with_code("E0102"), *outer_id)));
            }
            match (value_mode, borrow_capture_form(ty)) {
                (false, Some(hidden_ty)) => borrow_captures.push((*outer_id, hidden_ty)),
                _ => value_captures.push((*outer_id, *ty)),
            }
        }
        // The generated function's parameter list is the capture list in
        // call order — values first, then borrows — and the call site builds
        // its arguments in exactly that order.
        let names_by_id: std::collections::HashMap<usize, String> = outer.iter()
            .map(|(name, id, _, _)| (*id, name.clone()))
            .collect();
        for (outer_id, ty) in &value_captures {
            bindings.push((names_by_id[outer_id].clone(), *ty));
        }
        for (outer_id, ty) in &borrow_captures {
            bindings.push((names_by_id[outer_id].clone(), *ty));
        }
        for (outer_id, ty) in &mut_captures {
            bindings.push((names_by_id[outer_id].clone(), *ty));
        }
        // Pass 2 parses the same tokens with the classified capture types, so
        // the emitted body reads borrows as borrows and values as owned slots.
        let id2 = self.tables.generics.next_fn_id;
        self.tables.generics.next_fn_id += 1;
        let (function, _, end_pos) = self.parse_closure_body(id2, body_start, &bindings)?;
        // The enclosing parser continues after the literal's closing brace.
        self.cursor.pos = end_pos;
        // Only the visible parameters are call-checkable; the leading capture
        // slots are the call site's business, not the caller's argument list.
        let capture_count = value_captures.len() + mut_captures.len() + borrow_captures.len();
        let visible: Vec<Type> = function.params[capture_count..].iter().map(|&(_, ty)| ty).collect();
        let ret = function.returns;
        self.tables.pending.push(function);
        // The enclosing scope lends every borrow capture for as long as the
        // closure name is live: the outer variable may not move or be written
        // behind the closure's back (the same rule a string view gets).
        for (outer_id, _) in &borrow_captures {
            if !self.is_borrowed(*outer_id) {
                self.legacy_borrow.borrows.push((*outer_id, self.bindings.scopes.len(), BorrowKind::Container));
            }
        }
        let kind = if !mut_captures.is_empty() {
            CallableKind::FnMut
        } else if value_captures.iter().any(|(_, ty)| !is_copy_type(*ty, self.tables.structs, self.tables.enums)) {
            CallableKind::FnOnce
        } else {
            CallableKind::Fn
        };
        let cid = self.tables.generics.closures.len();
        let (line, column) = ae_span::SourceFile {
            name: None,
            text: self.cursor.source,
        }
        .span(lit_offset..lit_offset.saturating_add(1).min(self.cursor.source.len()))
        .map(|span| (span.line, span.column))
        .unwrap_or((1, 1));
        self.tables.ctx.push_closure(id2, borrow_captures.clone(), line, column);
        self.tables.generics.closures.push(ClosureDef {
            fn_id: id2,
            params: visible,
            ret,
            value_captures,
            borrow_captures,
            mut_captures,
            kind,
            env: None,
            file: self.cursor.file.clone(),
        });
        Ok((Expr::ClosureLit(cid), Type::Closure(cid)))
    }

    // Each pass binds its candidates as hidden parameters in capture order.
    // Use the outer declaration offsets to recover their resolved identities.
    fn parse_closure_body(&mut self, id: usize, body_start: usize, captures: &[(String, Type)]) -> Result<(Function, std::collections::HashSet<usize>, usize), ae_span::Diagnostic> {
        let capture_starts: Vec<_> = captures.iter().map(|(name, _)| {
            self.bindings.names.get(name).and_then(|&(slot, _, _)| {
                self.bindings.binding_ranges.get(&slot).map(|range| range.start)
                    // A nested closure capturing a capture: the middle
                    // closure's hidden parameter has no name range, so its
                    // origin is the binding it was captured from.
                    .or_else(|| self.bindings.capture_origins.get(&slot).copied())
            })
        }).collect();
        let mut sub = Parser {
            cursor: TokenCursor {
                file: self.cursor.file.clone(),
                source: self.cursor.source,
                tokens: Rc::clone(&self.cursor.tokens),
                shared_source: Rc::clone(&self.cursor.shared_source),
                pos: body_start,
            },
            bindings: BindingScope {
                resolved_expressions: Rc::clone(&self.bindings.resolved_expressions),
                next_var: 1,
                // Shadowing stays allowed in both passes: a body-local may reuse
                // an outer name, and the AST walk (not the name map) decides what
                // was captured.
                shadow_ok: true,
                ..BindingScope::default()
            },
            guards: ControlFlowGuards::default(),
            tables: LoweringTables {
                functions: &mut *self.tables.functions,
                structs: &mut *self.tables.structs,
                struct_names: &mut *self.tables.struct_names,
                enums: &mut *self.tables.enums,
                enum_names: &mut *self.tables.enum_names,
                generics: &mut *self.tables.generics,
                ctx: &mut *self.tables.ctx,
                id_order: Vec::new(),
                pending: Vec::new(),
            },
            sig: FnSignatureContext::default(),
            legacy_borrow: LegacyBorrowState::default(),
        };
        let parsed = sub.closure_body(id, captures, &capture_starts);
        let end_pos = sub.cursor.pos;
        let sub_moved = std::mem::take(&mut sub.legacy_borrow.moved);
        let mut nested = std::mem::take(&mut sub.tables.pending);
        drop(sub);
        let function = parsed?;
        let moved = sub_moved;
        self.tables.pending.append(&mut nested);
        Ok((function, moved, end_pos))
    }

    // `(a: i64, b: i64) -> R { body }` for one closure, starting after the
    // opening pipe. Parameter types are required — the language has no
    // inference for parameter annotations, and the return type is what makes
    // the call site checkable.
    // Called on a fresh sub-parser whose names already hold the pre-bound
    // captures (and, in the probe pass, the whole enclosing scope); nothing
    // here may clear that state. The captures are the hidden leading
    // parameters in exactly the order the call site will pass them, so they
    // are added to the signature before the visible ones are parsed.
    fn closure_body(&mut self, id: usize, captures: &[(String, Type)], capture_starts: &[Option<usize>]) -> Result<Function, ae_span::Diagnostic> {
        let mut params: Vec<(usize, Type)> = Vec::new();
        let mut resolved_captures = Vec::new();
        for ((name, ty), start) in captures.iter().zip(capture_starts.iter().copied()) {
            let var_id = self.bindings.next_var; self.bindings.next_var += 1;
            // Capture slots parse as mutable so the probe reaches every
            // mutation site and the walker can reject it by name; the
            // classification runs before the emit pass, so the emitted body
            // can never actually write one.
            self.remember_slot_name(var_id, name);
            self.bindings.names.insert(name.clone(), (var_id, true, *ty));
            params.push((var_id, *ty));
            if let Some(start) = start {
                // Remember where this hidden parameter was captured from, so
                // a closure nested inside this body can resolve the same
                // binding (its own capture_starts lookup walks this map).
                self.bindings.capture_origins.insert(var_id, start);
                resolved_captures.push((var_id, start));
            }
        }
        let shared = self.shared_closure_header();
        let header = shared.as_deref().and_then(|expression| match &expression.kind {
            ae_syntax::expression::ExpressionKind::Closure { params, return_type, .. } => {
                Some((params.as_slice(), return_type.start))
            }
            _ => None,
        });
        if *self.current() == Kind::Or {
            // `||`: the empty parameter list. The arrow sits beside it.
            self.cursor.pos += 2;
        } else if *self.current() == Kind::Pipe {
            self.cursor.pos += 1;
            loop {
                // `params` already holds the hidden capture slots; the cap
                // applies to visible parameters only, so a closure in a long
                // function is not rejected for its surroundings.
                let visible = params.len() - captures.len();
                if visible >= 16 { return Err(self.fail("closure parameter limit exceeded (16)")); }
                let shared_param = header.and_then(|(visible, _)| visible.get(params.len() - captures.len()))
                    .filter(|param| self.cursor.tokens[self.cursor.pos].offset == param.name_range.start);
                let (param, binding_range) = if let Some(param) = shared_param {
                    self.cursor.pos += 1;
                    (param.name.clone(), param.name_range.clone())
                } else {
                    let binding_range = self.cursor.tokens[self.cursor.pos].offset..self.cursor.tokens[self.cursor.pos].end;
                    (self.identifier()?, binding_range)
                };
                if self.bindings.names.contains_key(&param) {
                    if self.bindings.shadow_ok {
                        self.bindings.names.remove(&param);
                    } else {
                        return Err(self.duplicate_binding_error(&param));
                    }
                }
                if RESERVED.contains(&param.as_str()) { return Err(self.fail(&format!("'{param}' is a built-in name and cannot be a closure parameter"))); }
                if shared_param.is_some_and(|param| self.cursor.tokens[self.cursor.pos + 1].offset == param.ty.start) {
                    self.cursor.pos += 1;
                } else {
                    self.take(Kind::Colon)?;
                }
                let ty = self.callable_parameter_type()?;
                let var_id = self.bindings.next_var; self.bindings.next_var += 1;
                self.remember_slot_name(var_id, &param);
                self.bindings.names.insert(param, (var_id, matches!(ty, Type::StructMut(_)), ty));
                self.bindings.binding_ranges.insert(var_id, binding_range);
                params.push((var_id, ty));
                if *self.current() != Kind::Comma { break; }
                self.cursor.pos += 1;
            }
            if header.is_some_and(|(_, return_start)| {
                *self.current() == Kind::Pipe
                    && self.cursor.tokens.get(self.cursor.pos + 2).is_some_and(|token| token.offset == return_start)
            }) {
                self.cursor.pos += 2;
            } else {
                self.take(Kind::Pipe)?;
                self.take(Kind::Arrow)?;
            }
        }
        let ret = self.return_annotation()?;
        // A closure may not return a borrow: the hidden capture parameters
        // live in the enclosing frame, and the borrow would outlive them the
        // moment the call returns.
        if matches!(ret, Type::StructRef(_) | Type::StructMut(_)) {
            return Err(self.fail("a closure cannot return a borrow; return an owned value instead"));
        }
        self.sig.return_type = ret;
        self.sig.in_main = false;
        self.bindings.scopes.push(params.iter().map(|&(var_id, ty)| (var_id, ty)).collect());
        let body = match self.lower_resolved_body_with_captures(&resolved_captures) {
            Some(body) => body,
            None => {
                // The resolved route is the body parser (P1.4): a closure body
                // it does not take is a diagnostic, never a typed fallback —
                // the capture classification can only answer for a body that
                // lowers.
                if std::env::var_os("AE_ROUTE_REPORT").is_some() {
                    let offset = self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0);
                    eprintln!("route legacy closure id={id} at {offset}");
                }
                let offset = self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0);
                return Err(self.error_at(offset, "this closure's body is not on the resolved route yet; the legacy body parser has been removed"));
            }
        };
        let scope = self.bindings.scopes.pop().unwrap();
        let mut body = body?;
        let owned: Vec<(usize, Type)> = scope.iter().rev().filter(|(_, ty)| self.is_owned(*ty)).copied().collect();
        if !owned.is_empty() { body.push(Statement::Frees(owned)); }
        if !returns(&body) { return Err(self.fail("a closure body must return a value on every path")); }
        // The closure's deferred conflicts belong to the closure's own graph;
        // the enclosing function keeps the ones it deferred before.
        let saved = std::mem::take(&mut self.legacy_borrow.deferred_write_conflicts);
        let function = Function { id, params, body, is_main: false, returns: ret, slot_names: self.bindings.slot_names.clone(), binding_ranges: self.bindings.binding_ranges.clone(), source_file: self.cursor.file.clone() };
        let adjudication = self.adjudicate_deferred_conflicts(&function);
        self.legacy_borrow.deferred_write_conflicts.extend(saved);
        adjudication?;
        Ok(function)
    }


    /// A closure call whose visible arguments come from the shared call node:
    /// the captured slots are prepended exactly as the typed path does, then
    /// the same value/borrow/move rules a direct call uses lower the visible
    /// list. A shape the rules cannot cover is a diagnostic.
    pub(in crate::frontend) fn closure_call_with(
        &mut self,
        name: &str,
        call_offset: usize,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        let Some(&(_, _, Type::Closure(cid))) = self.bindings.names.get(name) else {
            return Err(self.fail(&format!("internal: '{name}' is not a closure")));
        };
        let def = self.tables.generics.closures[cid].clone();
        let mut args: Vec<Argument> = Vec::new();
        for (outer_id, ty) in &def.value_captures {
            if self.legacy_borrow.moved.contains(outer_id) {
                return Err(moved_value_hint(self.binding_label(self.error_at(call_offset, &format!("cannot call '{name}' again because a value capture was already moved by the first call")).with_code("E0102"), *outer_id)));
            }
            if self.parser_owns_borrows() && self.is_borrowed(*outer_id) {
                return Err(self.fail(&format!("cannot call '{name}' while one of its captured variables is borrowed")));
            }
            if self.is_owned(*ty) {
                self.legacy_borrow.moved.insert(*outer_id);
            }
            args.push(Argument::Value(Expr::Variable(*outer_id, *ty, 0, 0)));
        }
        for (outer_id, hidden) in &def.borrow_captures {
            match hidden {
                Type::StrView => args.push(Argument::View(Expr::Variable(*outer_id, Type::String, 0, 0))),
                _ => args.push(Argument::Borrow(*outer_id, true)),
            }
        }
        // Mutable Copy captures travel like value captures: the callee writes
        // its own parameter slot, the enclosing variable is only read here.
        for (outer_id, ty) in &def.mut_captures {
            if self.parser_owns_borrows() && self.is_borrowed(*outer_id) {
                return Err(self.fail(&format!("cannot call '{name}' while one of its captured variables is borrowed")));
            }
            args.push(Argument::Value(Expr::Variable(*outer_id, *ty, 0, 0)));
        }
        let visible = self.lower_value_arguments(&format!("closure {name}"), arguments, &def.params, slots)?;
        args.extend(visible);
        Ok((Expr::Call(def.fn_id, args, def.ret, 0, 0), def.ret))
    }
}
