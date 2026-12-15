//! Lowering module: body (P1.4 parser split).
use super::*;
use super::route_body_stmt::*;
use super::route_marks::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_resolved_scalar_body(&mut self) -> Option<Result<Vec<Statement>, ae_span::Diagnostic>> {
        self.lower_resolved_body_with_captures(&[])
    }

    pub(super) fn lower_resolved_body_with_captures(
        &mut self,
        capture_starts: &[(usize, usize)],
    ) -> Option<Result<Vec<Statement>, ae_span::Diagnostic>> {
        // Array parameters are borrowed views (`&[i64; N]` is the only array
        // parameter form, and `Type::Array` bakes the borrow in): their
        // element reads and stores flow through the same arms as local
        // arrays. File-local struct parameters join as borrowed field
        // receivers: `&P` reads its scalar fields, and `&mut P` also writes
        // them (a FieldStore, nothing moves through the borrow). By-value
        // struct parameters carry ownership effects (moves, drop at scope
        // exit) and stay typed.
        // Borrows of aggregates themselves (`&a`, `&p`) stay typed too — a
        // borrow occurrence never lands in `scalar_reads` — and so do calls
        // to aggregate-taking functions, which `supports_call` excludes.
        // Generic functions arrive here after the instance machinery has
        // substituted their signature. Keep non-scalar substitutions on
        // the typed route until their ownership and layout are covered.
        // A substitution may be any value type the body route handles:
// scalars and `string` both lower through the same arms (owned
// fields, concatenation, comparisons).
        // Every clause is named so `AE_ROUTE_REASONS=1` can say which one kept the
        // body off the route: the guard is the one rejection path with no
        // statement to point at.
        let subst_supported = self.sig.subst.values().copied().all(|ty| {
            scalar_type(ty) || matches!(ty, Type::String | Type::Enum(..) | Type::Vector(_) | Type::Fn(_) | Type::DynTrait(_))
                || owned_plain_struct(ty, self.tables.structs)
                || owned_field_struct(ty, self.tables.structs)
                // A drop-carrying struct with plain fields as a substitution:
                // the instantiated body owns and releases it.
                || plain_drop_struct(ty, self.tables.structs)
                || matches!(ty, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid))
        });
        let receiver_supported = !self.sig.receiver.is_some_and(|ty| !matches!(ty, Type::Struct(_) | Type::StructRef(_) | Type::StructMut(_) | Type::Enum(..)));
        // A receiver-less impl body (an associated function, or a trait impl's
        // concrete method) routes like any function: a body that spells `Self`
        // in a way the marking pass cannot classify falls back at the scan.
        let impl_body_supported = true;
        // A raw pointer is a copy-semantics value: returning one moves no
        // ownership and releases nothing, so any pointee routes (`*mut Node`
        // out of a builder, for instance).
        let return_supported = scalar_type(self.sig.return_type) || matches!(self.sig.return_type, Type::Enum(..) | Type::String | Type::Fn(_) | Type::Ptr(_) | Type::PtrMut(_) | Type::DynTrait(_))
            || matches!(self.sig.return_type, Type::Vector(_) | Type::MapOf(_))
            || matches!(self.sig.return_type, Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool)
            || (matches!(self.sig.return_type, Type::Struct(_))
                && (self.sig.receiver == Some(self.sig.return_type)
                    || owned_plain_struct(self.sig.return_type, self.tables.structs)
                    || owned_field_struct(self.sig.return_type, self.tables.structs)
                    || plain_drop_struct(self.sig.return_type, self.tables.structs)
                    || matches!(self.sig.return_type, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid))));
        let slots_supported = self.bindings.names.iter().all(|(name, &(_, _, ty))| {
            // A value capture moves into the closure's slot; the body's
            // own Frees releases it after the call (the FnOnce shape),
            // and a string vector's Frees releases its elements in the
            // same order the typed path emits.
            // A `&mut` struct parameter is a borrowed receiver: its field
            // writes are FieldStore on a StructMut slot (the Checked arm
            // already lowers them), and nothing moves or drops through
            // the borrow.
            // A `string` *parameter* is owned by this body; `live_owned`
            // carries it in every `return`, so the callee releases what it
            // did not move out. A closure's string capture is the same owned
            // value (a value capture, the FnOnce shape): the exit Frees
            // releases it unless the body moved it out, and the move checks
            // reject a second read after a move.
            let ok = scalar_type(ty) || matches!(ty, Type::ArrayOf(..) | Type::Slice(_) | Type::SliceMut(_) | Type::StructRef(_) | Type::StructMut(_) | Type::VectorRef(_) | Type::Vector(_) | Type::MapOf(_) | Type::MapRef(_) | Type::Enum(..) | Type::Fn(_) | Type::Closure(_) | Type::DynTrait(_))
                || matches!(ty, Type::String)
                // A captured token cursor: the closure borrows the outer
                // cursor (the capture form is the cursor itself), and the
                // loop's borrow rules apply inside.
                || matches!(ty, Type::Tokens)
                // A raw pointer slot is copy-semantics whatever the pointee:
                // binding, comparing, passing and deref-reading it releases
                // nothing (the pointee's own ownership stays with the block
                // the pointer came from).
                || matches!(ty, Type::Ptr(_) | Type::PtrMut(_))
                || ty == Type::StrView
                // A handle is a copy-semantics value: passing one never
                // moves or releases anything, so a body whose locals are
                // `atomic`/`shared`/`mutex`/`chan`/`exec`/`pool` values
                // reads and passes them like scalars.
                || matches!(ty, Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool | Type::Guard)
                // A thread handle (`spawn`) and a task scope (`scope_new`) are
                // owned values the body may bind, pass, and join.
                || matches!(ty, Type::Thread(_) | Type::TaskScope)
                // A by-value plain struct parameter is owned here, but it
                // carries nothing a release routine walks, so the callee
                // needs no exit drop: reads (and moving it back out) are
                // the whole surface.
                || owned_plain_struct(ty, self.tables.structs)
                // A capture of a struct with owned fields is bound by value
                // in the closure's generated function; the caller's move
                // rules already made that capture a value.
                || owned_field_struct(ty, self.tables.structs)
                // A drop-carrying struct with plain fields: the exit Frees
                // runs its generated release, which calls the user's drop.
                || plain_drop_struct(ty, self.tables.structs)
                || matches!(ty, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid))
                || (name == "self" && self.sig.receiver == Some(ty) && matches!(ty, Type::Struct(_) | Type::StructMut(_) | Type::Enum(..)));
            if !ok && std::env::var_os("AE_ROUTE_REASONS").is_some() {
                eprintln!("route reason blocked function: guard slot '{name}' of type {}", ty.name(self.tables.ctx));
            }
            ok
        });
        if !(subst_supported && receiver_supported && impl_body_supported && return_supported && slots_supported) {
            if std::env::var_os("AE_ROUTE_REASONS").is_some() {
                let mut failed = Vec::new();
                if !subst_supported { failed.push("substitution"); }
                if !receiver_supported { failed.push("receiver"); }
                if !impl_body_supported { failed.push("impl body"); }
                if !return_supported { failed.push("return type"); }
                if !slots_supported { failed.push("slot"); }
                eprintln!("route reason blocked function at {}: guard ({})",
                    self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0), failed.join(", "));
            }
            return None;
        }
        let resolved_cell = Rc::clone(&self.bindings.resolved_expressions);
        let resolved = resolved_cell.get_or_init(|| self.build_resolved_expressions());
        let Some(body) = resolved.scalar_bodies.get(&self.cursor.tokens[self.cursor.pos].offset).cloned() else {
            if std::env::var_os("AE_ROUTE_REASONS").is_some() {
                eprintln!("route blocked function at {}: not collected", self.cursor.tokens.get(self.cursor.pos).map(|t| t.offset).unwrap_or(0));
            }
            return None
        };
        let mut method_calls: HashMap<usize, bool> = HashMap::new();
        let mut local_structs: HashMap<String, Type> = HashMap::new();
        for statement in body.iter() {
            ae_syntax::statement::visit_statements(statement, &mut |statement| {
                if let ae_syntax::statement::StatementKind::Binding { name, initializer, .. } = &statement.kind {
                    if let ae_syntax::expression::ExpressionKind::Struct { target, .. } = &initializer.kind {
                        if let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(struct_name)) = &target.kind
                            && let Some(&sid) = self.tables.struct_names.get(struct_name) {
                                local_structs.insert(name.clone(), Type::Struct(sid));
                            }
                        // A generic struct literal names its instance's type.
                        if let ae_syntax::expression::ExpressionKind::Specialization { base: inner, arguments } = &target.kind
                            && let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(struct_name)) = &inner.kind
                                && let Some(&gid) = self.tables.generics.struct_names.get(struct_name) {
                                    let args = self.shared_specialization_types(arguments).or_else(|| {
                                        let saved = self.cursor.pos;
                                        let mut parsed = Vec::with_capacity(arguments.len());
                                        for arg in arguments {
                                            self.seek_scalar_offset(arg.start);
                                            let Ok(ty) = self.named_type() else {
                                                self.cursor.pos = saved;
                                                return None;
                                            };
                                            parsed.push(ty);
                                        }
                                        self.cursor.pos = saved;
                                        Some(parsed)
                                    });
                                    if let Some(args) = args
                                        && let Ok(sid) = self.instantiate_struct(gid, args, target.range.start) {
                                            local_structs.insert(name.clone(), Type::Struct(sid));
                                        }
                                }
                    }
                    if let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(other)) = &initializer.kind
                        && let Some(&ty) = local_structs.get(other).or_else(|| self.bindings.names.get(other).map(|(_, _, ty)| ty))
                    {
                        local_structs.insert(name.clone(), ty);
                    }
                    // An aggregate literal binding (`var v = vec[Point { .. }]`
                    // or `var a = [Point { .. }; N]`-style literal): its
                    // element type answers a field chain rooted at an index
                    // (`v[0].x`) before the lowering declares the slot. The
                    // inference is deliberately narrow — literals, file-local
                    // struct literals and earlier locals — and the lowering
                    // re-checks every element anyway.
                    if let Some(ty) = self.prepared_aggregate_literal_type(initializer, &local_structs) {
                        local_structs.insert(name.clone(), ty);
                    }
                    // A binding from a struct constructor call (`Point::new(..)`,
                    // `Pair[string, i64]::new(..)`): a layout instantiation only
                    // (no body parse), so it is safe in this precompute.
                    if let ae_syntax::expression::ExpressionKind::Call { callee, .. } = &initializer.kind
                        && let ae_syntax::expression::ExpressionKind::Qualified { base, .. } = &callee.kind {
                            match &base.kind {
                                ae_syntax::expression::ExpressionKind::Specialization { base: inner, arguments } => {
                                    if let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(struct_name)) = &inner.kind
                                        && let Some(args) = self.shared_specialization_types(arguments) {
                                            if let Some(&gid) = self.tables.generics.struct_names.get(struct_name) {
                                                if let Ok(sid) = self.instantiate_struct(gid, args, base.range.start) {
                                                    local_structs.insert(name.clone(), Type::Struct(sid));
                                                }
                                            } else if let Some(&gid) = self.tables.generics.names.get(struct_name)
                                                && let Ok(eid) = self.instantiate_enum(gid, args, base.range.start) {
                                                    let display = self.tables.enums[eid].name;
                                                    local_structs.insert(name.clone(), Type::Enum(display, eid));
                                                }
                                        }
                                }
                                ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(struct_name)) => {
                                    if struct_name == "Self" {
                                        if let Some(impl_ty) = self.sig.impl_self {
                                            local_structs.insert(name.clone(), impl_ty);
                                        }
                                    } else if let Some(&sid) = self.tables.struct_names.get(struct_name) {
                                        local_structs.insert(name.clone(), Type::Struct(sid));
                                    } else if let Some(&eid) = self.tables.enum_names.get(struct_name) {
                                        local_structs.insert(name.clone(), Type::Enum(self.tables.enums[eid].name, eid));
                                    }
                                }
                                _ => {}
                            }
                        }
                    // A bare variant path (`let c = Opt[i64]::None;`) names
                    // the instance's enum type without opening a call.
                    if let ae_syntax::expression::ExpressionKind::Qualified { base, .. } = &initializer.kind {
                        let mut node = base.as_ref();
                        let mut arguments = None;
                        loop {
                            match &node.kind {
                                ae_syntax::expression::ExpressionKind::Specialization { base: inner, arguments: args }
                                | ae_syntax::expression::ExpressionKind::BracketedCallTarget { base: inner, arguments: args } => {
                                    arguments = self.shared_specialization_types(args);
                                    node = inner.as_ref();
                                }
                                ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(type_name)) => {
                                    if type_name == "Self" {
                                        if let Some(impl_ty) = self.sig.impl_self {
                                            local_structs.insert(name.clone(), impl_ty);
                                        }
                                    } else if let Some(&sid) = self.tables.struct_names.get(type_name) {
                                        local_structs.insert(name.clone(), Type::Struct(sid));
                                    } else if let Some(&gid) = self.tables.generics.names.get(type_name) {
                                        if let Some(args) = arguments
                                            && let Ok(eid) = self.instantiate_enum(gid, args, node.range.start) {
                                                let display = self.tables.enums[eid].name;
                                                local_structs.insert(name.clone(), Type::Enum(display, eid));
                                            }
                                    } else if let Some(&eid) = self.tables.enum_names.get(type_name) {
                                        local_structs.insert(name.clone(), Type::Enum(self.tables.enums[eid].name, eid));
                                    }
                                    break;
                                }
                                _ => break,
                            }
                        }
                    }
                    // A binding from a call or method call whose signature returns a
                    // value the gate types statelessly: a struct/enum
                    // (`let fixed = u2.with_min_radius(1);`), a pointer
                    // (`let raw = ae_std_alloc(..)`), a scalar, or a
                    // generic vector (`let items = make();` — the element
                    // type then answers `items[0].field` before the slot
                    // exists).
                    if let Some(ret @ (Type::Enum(..) | Type::Struct(_) | Type::Ptr(_) | Type::PtrMut(_)
                        | Type::Vector(_) | Type::DynTrait(_)
                        | Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char | Type::Unit)) = self.chain_call_type(initializer, &local_structs)
                    {
                        local_structs.insert(name.clone(), ret);
                    } else if let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(src)) = &initializer.kind
                        && let Some(&ty) = local_structs.get(src)
                    {
                        local_structs.insert(name.clone(), ty);
                    }
                }
                // A match payload binding of struct type (ADR-0234): the arm
                // reads fields through the binding before the lowering
                // declares it, so the prepass types it from the variant's
                // payload shape.
                if let ae_syntax::statement::StatementKind::Match { arms, .. } = &statement.kind {
                    for arm in arms {
                        self.collect_pattern_local_structs(&arm.pattern, &mut local_structs);
                    }
                }
                for root in statement.expressions() {
                    visit_expression_tree(root, &mut |expression| {
                        let ae_syntax::expression::ExpressionKind::Call { callee, arguments } = &expression.kind else { return };
                        let ae_syntax::expression::ExpressionKind::Field { base, name } = &callee.kind else { return };
                        let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(receiver)) = &base.kind else { return };
                        // A pointer receiver: the resolver's spelling mark names
                        // the binding before the lowering declares it, so the
                        // verdict does not depend on the slot table.
                        if resolved.scalar_pointer_receivers.contains(&base.range.start) {
                            let ok = match name.as_str() {
                                "deref" => arguments.is_empty(),
                                "offset" | "byte_offset" => arguments.len() == 1,
                                // Any other name reaches the lowering's own
                                // `pointers have no method '...'`, the typed
                                // route's diagnostic.
                                _ => true,
                            };
                            method_calls.insert(callee.range.start, ok);
                            return;
                        }
                        let ty = self.bindings.names.get(receiver).map(|&(_, _, ty)| ty)
                            .or_else(|| local_structs.get(receiver).copied());
                        let Some(ty) = ty else { return };
                        let ok = if matches!(ty, Type::Ptr(_) | Type::PtrMut(_)) {
                            match name.as_str() {
                                "deref" => arguments.is_empty(),
                                "offset" | "byte_offset" => arguments.len() == 1,
                                // The lowering answers any other name with the
                                // pointer's own diagnostic.
                                _ => true,
                            }
                        } else if let Some((signature, _, _)) = self.resolve_inherent_method(name, ty) {
                            // Arity is part of the gate: a mismatched call
                            // falls back instead of reaching the lowering.
                            arguments.len() + 1 == signature.params.len()
                        } else {
                            // A method the table knows but the route's receiver
                            // rules refuse (an associated function called
                            // through a value): the lowering's own diagnostic
                            // answers, so the gate admits it.
                            self.inherent_entry_exists(name, ty)
                        };
                        method_calls.insert(callee.range.start, ok);
                    });
                }
            });
        }
        let supports_call = |name: &str, offset: usize| {
            // The pure value builtins lower natively (lower_resolved_builtin);
            // every other reserved name keeps the typed body.
            if resolved_builtin(name) { return true; }
            // A generic function: the spelled form (`identity[i64](41)`)
            // instantiates through the bracketed arm, and a bare call reaches
            // the lowering's own "write its type arguments" diagnostic.
            if self.tables.generics.fn_names.contains_key(name) {
                return true;
            }
            // A trait method of one of this function's constrained type
            // parameters: the instance's substitution picks the impl, so the
            // call lowers as a plain (monomorphized) call.
            if self.sig.trait_bounds.values().flatten().any(|&tid| {
                self.tables.generics.traits.get(tid).is_some_and(|defn| defn.methods.iter().any(|method| method.name == name))
            }) {
                return true;
            }
            !RESERVED.contains(&name) && self.tables.functions.get(name).is_some_and(|signature| {
                // File-local resolution leaves imports open. The compiler's
                // registry already contains the signatures of loaded modules.
                let visible = if signature.file == self.cursor.file {
                    resolved.direct_calls.contains(&offset)
                } else {
                    // A private import is admitted too: the lowering reports
                    // the typed route's "private to <file>" diagnostic.
                    signature.file != PRELUDE && resolved.unresolved_calls.contains(&offset)
                };
                visible
                    // Calling C, or an `unsafe fn`, is the unchecked
                    // operation: the scan admits the shape and the lowering
                    // enforces the `unsafe` block (so the pinned E0701 travels
                    // the same path).
                    && (scalar_type(signature.ret) || owned_plain_struct(signature.ret, self.tables.structs)
                        || matches!(signature.ret, Type::String | Type::Enum(..) | Type::Vector(_) | Type::MapOf(_) | Type::Fn(_) | Type::DynTrait(_))
                        || matches!(signature.ret, Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool)
                        // A raw pointer of any pointee (`extern "C" fn
                        // ae_std_alloc(..) -> *mut i64`, or a builder
                        // returning `*mut Node`): the binding holds a
                        // copy-semantics handle the pointer ops consume, the
                        // same shape the slot guard admits.
                        || matches!(signature.ret, Type::Ptr(_) | Type::PtrMut(_))
                        || owned_field_struct(signature.ret, self.tables.structs)
                        || plain_drop_struct(signature.ret, self.tables.structs)
                        || matches!(signature.ret, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid)))
                    && signature.params.iter().copied().all(|ty| {
                        // Owned-aggregate parameters join the route: the call
                        // moves the argument, tracked in `moved`, and the
                        // drops pass trims the Frees lists. A `&string`
                        // parameter (the resolver's `StrView`) is a read-only
                        // view: the argument lowers as `Argument::View`. The
                        // other borrows take the argument's address
                        // (`Argument::Borrow`) with the typed route's own
                        // classify rules.
                        scalar_type(ty) || matches!(ty, Type::Struct(_) | Type::String | Type::StrView | Type::ArrayOf(..) | Type::Slice(_) | Type::SliceMut(_)
                            | Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_)
                            // A map borrow parameter (ADR-0245): the callee
                            // reads and mutates through the pointer the map
                            // calls consume directly.
                            | Type::MapRef(_)
                            // A by-value vector or map parameter owns the
                            // argument: the call moves it (tracked in
                            // `moved`).
                            | Type::Vector(_) | Type::MapOf(_)
                            // An enum parameter owns a value argument the
                            // same way (a result enum, an Option payload).
                            | Type::Enum(..)
                            // A function-typed parameter takes a closure
                            // literal or a function name (`Argument::FnPtr`).
                            | Type::Fn(_)
                            | Type::DynTrait(_)
                            // A raw-pointer parameter (`extern "C" fn
                            // ae_std_free(block: *mut i64)`): a pointer is a
                            // copy-semantics handle, so the argument passes by
                            // value with the typed route's exact type check.
                            | Type::Ptr(_) | Type::PtrMut(_)
                            // A guard is an owned handle a callee may take by
                            // value (`consume(g)`), the same move rule as the
                            // other handles.
                            | Type::Guard
                            | Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool)
                    })
            })
        };
        // Slots first: the field gate below answers by slot type, not by the
        // impl receiver.
        let mut slots = HashMap::new();
        for &(slot, _, ty) in self.bindings.names.values() {
            let start = self.bindings.binding_ranges.get(&slot).map(|range| range.start)
                .or_else(|| capture_starts.iter().find_map(|&(capture, start)| (capture == slot).then_some(start)));
            // These two lookups used to `?` out silently: a body whose slots
            // cannot be mapped fell back with no explanation at all. Name the
            // cause when the reason report is on.
            let Some(start) = start else {
                if std::env::var_os("AE_ROUTE_REASONS").is_some() {
                    eprintln!("route reason blocked function at {}: slot {slot} ({}) has no binding range",
                        self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0), ty.name(self.tables.ctx));
                }
                return None;
            };
            let Some(&def) = resolved.scalar_definitions.get(&start) else {
                if std::env::var_os("AE_ROUTE_REASONS").is_some() {
                    eprintln!("route reason blocked function at {}: slot {slot} ({}) start {start} is not an indexed binding",
                        self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0), ty.name(self.tables.ctx));
                }
                return None;
            };
            slots.insert(def, (slot, ty));
        }
        // Method-call verdicts, precomputed with `&self` so the gate closure below
// captures only this map. A receiver is a parameter/`self` (known through
// `names` already) or a local bound to a struct construction; anything
// else — generic-instance receivers included — is rejected here and the
// body falls back whole.
        // Any routed struct slot can root a field chain: the root ident's
        // occurrence names the def, the def names the slot, and the slot's
        // type drives the field walk (a `&mut` struct parameter roots its
        // writes the same way `self` does). Reads and stores lower through
        // the same slot lookups the impl path uses.
        let supports_field = |expression: &ae_syntax::expression::Expression, role| {
            // A match subject: `match self` is valid when this body's
            // receiver is an enum (by-value dispatch or a generic instance).
            if role == ae_resolve::Role::Borrow {
                return matches!(&expression.kind, ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name)) if name == "self")
                    && (matches!(self.sig.receiver, Some(Type::Enum(..))) || matches!(self.sig.impl_self, Some(Type::Enum(..))));
            }
            // A method-call callee: the precomputed verdict admits the
            // inherent cases; a struct/enum receiver is admitted permissively
            // and the lowering resolves the generic instance lazily (it owns
            // `&mut self` and emits the typed diagnostics when the method is
            // missing), so the gate never depends on instantiation order.
            if role == ae_resolve::Role::Call {
                if method_calls.get(&expression.range.start).copied().unwrap_or(false) {
                    return true;
                }
                let ae_syntax::expression::ExpressionKind::Field { base, name } = &expression.kind else { return false };
                let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(receiver)) = &base.kind else {
                    // A temporary or chained receiver: the lowering delegates
                    // the whole call to the typed postfix layer. A Field base
                    // is a chained deref hop (`raw.deref().next.deref()`):
                    // the deref arm re-checks the receiver is a pointer and
                    // its diagnostics stay authoritative.
                    return matches!(base.kind, ae_syntax::expression::ExpressionKind::Call { .. }
                        | ae_syntax::expression::ExpressionKind::Index { .. }
                        | ae_syntax::expression::ExpressionKind::Group(_)
                        | ae_syntax::expression::ExpressionKind::Field { .. });
                };
                // A body local that the precompute typed (a struct literal or
                // constructor call) answers here even though the lowering has
                // not declared it yet.
                let ty = self.bindings.names.get(receiver).map(|&(_, _, ty)| ty)
                    .or_else(|| local_structs.get(receiver).copied());
                if ty.is_none()
                    && (resolved.scalar_reads.get(&base.range.start)
                            .or_else(|| resolved.call_definitions.get(&base.range.start))
                            .is_some_and(|id| resolved.generic_call_bindings.contains(id)
                                || resolved.owned_struct_bindings.contains(id)))
                {
                    // A local from an explicit generic call or inferred generic
                    // struct: the lowering has its concrete type once instantiated.
                    return true;
                }
                let Some(ty) = ty else { return false };
                if matches!(ty, Type::Ptr(_) | Type::PtrMut(_)) {
                    return matches!(name.as_str(), "deref" | "is_null" | "offset" | "byte_offset");
                }
                return matches!(
                    ty,
                    Type::Struct(_)
                        | Type::StructMut(_)
                        | Type::StructRef(_)
                        | Type::Enum(..)
                        | Type::DynTrait(_)
                );
            }
            let Some(root) = field_chain_root(expression) else { return false };
            // A field store through an index (`v[i].x = ..`) has no lowering:
            // the vector owns its element bytes, and a per-element struct
            // rebuild is not in the typed surface. Refuse it here so the
            // diagnostic stays the route denial instead of a lowering error.
            if role == ae_resolve::Role::Write && field_chain_has_index(expression) {
                return false;
            }
            let def = match role {
                ae_resolve::Role::Read => resolved.scalar_reads.get(&root.range.start)
                    .or_else(|| resolved.call_definitions.get(&root.range.start)),
                ae_resolve::Role::Write => resolved.scalar_writes.get(&root.range.start),
                _ => return false,
            };
            let Some(def) = def else { return false };
            let Some(&(_, ty)) = slots.get(def) else {
                // A body local declared after the entry scope (`var plot = ..;
                // plot.w = 40;`): the lowering owns its slot and validates the
                // write there. A local from an explicit generic call is the
                // same shape for reads — its type exists only at lowering.
                return match role {
                    ae_resolve::Role::Write => resolved.struct_field_writes.contains(&expression.range.start)
                        || resolved.owned_field_writes.contains(&expression.range.start)
                        // A body local declared after the entry scope (a
                        // generic-instance binding, `var p = Pair[..] { .. }`):
                        // the lowering's FieldStore arm validates the receiver
                        // type, the field, and the binding's mutability.
                        || resolved.scalar_writes.contains_key(&root.range.start),
                    ae_resolve::Role::Read => resolved.struct_field_reads.contains(&expression.range.start)
                        || resolved.generic_call_bindings.contains(def)
                        || matches!(&root.kind, ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name))
                            if local_structs.get(name).is_some_and(|&ty| !field_chain_is_bare(expression)
                                && receiver_field_type(expression, ty, self.tables.structs, self.tables.ctx)
                                    .is_some_and(|field| scalar_type(field)
                                        // A string field reads as a borrowed
                                        // view (print, a borrow argument, a
                                        // comparison); binding it as a value
                                        // is the binding arm's own move check.
                                        || matches!(field, Type::Ptr(_) | Type::PtrMut(_) | Type::Fn(_) | Type::String
                                            // A copy-semantics handle reads as a value
                                            // through the same rule the slot guard
                                            // applies to handle locals.
                                            | Type::Atomic | Type::Shared(_) | Type::Mutex
                                            | Type::Chan | Type::Exec | Type::Pool | Type::Guard)
                                        // A struct field is a chain step
                                        // (`v[0].inner.radius`): the outer
                                        // link decides whether the final value
                                        // is a read; the consumers (print,
                                        // binding) keep their own rules.
                                        || matches!(field, Type::Struct(_))))),
                    _ => false,
                };
            };
            if role == ae_resolve::Role::Write && !matches!(ty, Type::StructMut(_) | Type::Struct(_) | Type::StructRef(_)) {
                return false;
            }
            if field_chain_is_bare(expression) {
                // The whole value: only an owned struct moves as one.
                matches!(ty, Type::Struct(_))
            } else {
                // A string field joins the write surface (the FieldStore
                // codegen releases the old value and consumes the new one);
                // reads stay scalar-only here and reach the scan through the
                // view and read marks.
                receiver_field_type(expression, ty, self.tables.structs, self.tables.ctx)
                    .is_some_and(|field| scalar_type(field)
                        // A raw pointer field reads as its address (a copyable
                        // value with no release surface).
                        || (role == ae_resolve::Role::Read && matches!(field, Type::Ptr(_) | Type::PtrMut(_)))
                        // A string field reads as a borrowed view (print, a
                        // borrow argument, a comparison); binding it as a value
                        // is the binding arm's own move rejection.
                        || (role == ae_resolve::Role::Read && matches!(field, Type::String))
                        // A copy-semantics handle field reads as a value
                        // (`cell_add(r.refs, 1)` through a borrowed receiver):
                        // passing one never moves or releases anything, the
                        // same rule the slot guard applies to handle locals.
                        || (role == ae_resolve::Role::Read && matches!(field, Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool | Type::Guard))
                        // A struct field is a chain step too (`v[0].inner.radius`).
                        || (role == ae_resolve::Role::Read && matches!(field, Type::Struct(_)))
                        || (role == ae_resolve::Role::Write
                            && matches!(field, Type::String | Type::Vector(_) | Type::MapOf(_))))
            }
        };
        // Parameters owned by this body, minus capture slots (the closure
        // lowering already accounts for those): `live_owned` releases them at
        // every return unless the body moved one out.
        self.bindings.owned_params = self.bindings.names.values()
            .filter(|&&(slot, _, ty)| self.is_owned(ty) && !capture_starts.iter().any(|&(capture, _)| capture == slot))
            .map(|&(slot, _, ty)| (slot, ty))
            .collect();
        if let Some(statement) = body.iter().position(|statement| {
                !scalar_body_statement(statement, resolved, &supports_call, &supports_field)
            }).and_then(|index| body.get(index)) {
            // The body was collected, so the scan admitted it; this statement
            // fails the lowering's own gates (callee signatures, slot types).
            self.report_route_reason("blocked", statement, &|s| !scalar_body_statement(s, resolved, &supports_call, &supports_field));
            self.bindings.owned_params.clear();
            return None;
        }
        let lowered = self.lower_scalar_statements(&body, &mut slots);
        self.bindings.owned_params.clear();
        Some(lowered)
    }

    /// The concrete element type of a literal aggregate binding, as far as
    /// the body-route prepass can name it statelessly: scalar and struct
    /// literals plus earlier locals. This answers field chains rooted at an
    /// index before the lowering declares the binding; the lowering's own
    /// element check stays authoritative.
    fn prepared_literal_element_type(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        local_structs: &HashMap<String, Type>,
    ) -> Option<Type> {
        use ae_syntax::expression::ExpressionKind;
        match &expression.kind {
            ExpressionKind::Group(inner) => self.prepared_literal_element_type(inner, local_structs),
            ExpressionKind::Atom(Kind::Number(_)) => Some(Type::Int(IntTy::I64)),
            ExpressionKind::Atom(Kind::Float(_)) => Some(Type::Float(FloatTy::F64)),
            ExpressionKind::Atom(Kind::True | Kind::False) => Some(Type::Bool),
            ExpressionKind::Atom(Kind::Char(_)) => Some(Type::Char),
            ExpressionKind::Struct { target, .. } => match &target.kind {
                ExpressionKind::Atom(Kind::Ident(struct_name)) if struct_name != "Self" =>
                    self.tables.struct_names.get(struct_name).map(|&sid| Type::Struct(sid)),
                ExpressionKind::Atom(Kind::Ident(_)) =>
                    self.sig.impl_self.filter(|ty| matches!(ty, Type::Struct(_))),
                _ => None,
            },
            ExpressionKind::Atom(Kind::Ident(name)) if name != "self" =>
                local_structs.get(name).copied().or_else(|| self.bindings.names.get(name).map(|&(_, _, ty)| ty)),
            _ => None,
        }
    }

    /// A vector or fixed-array literal's type when every element's type is
    /// statically nameable and they all agree. An empty literal defers (its
    /// element type comes from a later `push`, which the prepass cannot see),
    /// so it answers `None` and the route keeps its current refusal.
    fn prepared_aggregate_literal_type(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        local_structs: &HashMap<String, Type>,
    ) -> Option<Type> {
        use ae_syntax::expression::ExpressionKind;
        let (elements, is_vector) = match &expression.kind {
            ExpressionKind::Vector(elements) => (elements, true),
            ExpressionKind::Array(elements) => (elements, false),
            _ => return None,
        };
        let first = elements.first()?;
        let element = self.prepared_literal_element_type(first, local_structs)?;
        if elements.iter().skip(1).any(|other| self.prepared_literal_element_type(other, local_structs) != Some(element)) {
            return None;
        }
        Some(if is_vector {
            Type::Vector(self.tables.ctx.intern_vector_elem(element))
        } else {
            Type::ArrayOf(self.tables.ctx.intern_array_elem(element), elements.len())
        })
    }

    pub(super) fn lower_scalar_statements(
        &mut self,
        body: &[ae_syntax::statement::Statement],
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Vec<Statement>, ae_span::Diagnostic> {
        use ae_syntax::statement::StatementKind;
        self.take(Kind::LBrace)?;
        if self.guards.block_depth >= 64 { return Err(self.fail("block nesting limit exceeded (64)")); }
        self.guards.block_depth += 1;
        self.bindings.scopes.push(Vec::new());
        let mut statements = Vec::with_capacity(body.len());
        let lowered: Result<(), ae_span::Diagnostic> = (|| {
            for statement in body {
                // A call argument's borrow covered only the statement that
                // made the call; the next statement may borrow or write the
                // binding again (the typed route's block loop does the same).
                self.legacy_borrow.call_borrows.clear();
                self.legacy_borrow.mut_borrows.clear();
                if matches!(statement.kind, StatementKind::ForRange { .. }) {
                    self.lower_scalar_range(statement, slots, &mut statements)?;
                } else if matches!(statement.kind, StatementKind::ForIn { .. }) {
                    self.lower_scalar_for_in(statement, slots, &mut statements)?;
                } else if let Some(expanded) = self.lower_match_temporary(statement, slots)? {
                    // A value match subject becomes a hidden local plus the
                    // match over it.
                    statements.extend(expanded);
                } else if let Some(expanded) = self.lower_array_assignment(statement, slots)? {
                    // A fixed-array copy or compound element store expands to
                    // element-wise statements (hidden index/element locals).
                    statements.extend(expanded);
                } else {
                    let statement = self.lower_scalar_statement(statement, slots)?;
                    if matches!(statement, Statement::Break | Statement::Continue(_)) {
                        // Owned values declared inside the loop body die at
                        // the jump; releases are idempotent.
                        let owned = self.loop_local_owned();
                        if !owned.is_empty() { statements.push(Statement::Frees(owned)); }
                    }
                    statements.push(statement);
                }
            }
            Ok(())
        })();
        let scope = self.bindings.scopes.pop().unwrap();
        self.guards.block_depth -= 1;
        lowered?;
        self.take(Kind::RBrace)?;
        for statement in body {
            if let StatementKind::Binding { name, name_range, .. } = &statement.kind {
                self.bindings.names.remove(name);
                if let Some(&def) = self.resolved_expressions().scalar_definitions.get(&name_range.start) { slots.remove(&def); }
            }
        }
        let depth = self.bindings.scopes.len();
        self.legacy_borrow.borrows.retain(|&(_, borrow_depth, _)| borrow_depth <= depth);
        // Owned values declared in this block are released at its end,
        // mirroring the typed route's block exit.
        let owned: Vec<(usize, Type)> = scope.iter().rev().filter(|(_, ty)| self.is_owned(*ty)).copied().collect();
        if !owned.is_empty() { statements.push(Statement::Frees(owned)); }
        Ok(statements)
    }

    pub(super) fn seek_scalar_offset(&mut self, offset: usize) {
        self.cursor.pos = self.cursor.tokens.partition_point(|token| token.offset < offset);
    }

    fn collect_pattern_local_structs(
        &self,
        pattern: &ae_syntax::pattern::Pattern,
        local_structs: &mut HashMap<String, Type>,
    ) {
        let ae_syntax::pattern::PatternKind::Variant { enum_name, variant, payload: Some(subpatterns), .. } = &pattern.kind else {
            return;
        };
        let Some(&eid) = self.tables.enum_names.get(enum_name.as_str()) else { return };
        let Some((_, types)) = self.tables.enums[eid].variants.iter().find(|(name, _)| name == variant) else { return };
        for (subpat, ty) in subpatterns.iter().zip(types.iter()) {
            match &subpat.kind {
                ae_syntax::pattern::PatternKind::Binding(name)
                    if matches!(ty, Type::Struct(_) | Type::Enum(..)) =>
                {
                    local_structs.insert(name.clone(), *ty);
                }
                ae_syntax::pattern::PatternKind::Variant { .. } => {
                    self.collect_pattern_local_structs(subpat, local_structs);
                }
                _ => {}
            }
        }
    }

}
