//! Lowering module: call (P1.4 parser split).
use super::*;
use super::parser::moved_value_hint;
use super::route_marks::*;

impl<'a> Parser<'a> {
    /// The spawn statement forms (`task_spawn(exec, || ..)`,
    /// `scope_spawn(sc, || ..)`, `pool_spawn(pool, || ..)`): the handle first,
    /// then the callable whose captures move into the task. Shared by the
    /// typed statement parser and the resolved route; the cursor sits on the
    /// name.
    pub(super) fn spawn_statement(
        &mut self,
        name: &str,
        call: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Call { arguments, .. } = &call.kind else {
            unreachable!("the spawn statement form is a call")
        };
        self.seek_scalar_offset(call.range.start);
        let (line, col) = self.position();
        let at = self.cursor.tokens[self.cursor.pos].offset;
        self.cursor.pos += 2; // the name and '('
        let Some(first) = arguments.first() else {
            self.seek_scalar_offset(call.range.end);
            self.cursor.pos = self.cursor.pos.saturating_sub(1);
            return Err(self.fail("expected expression").with_code("E0011"));
        };
        self.seek_scalar_offset(first.range.start);
        let (ex, ex_ty) = self.lower_scalar_body_expression(first, slots)?;
        self.seek_scalar_offset(first.range.end);
        let expected_ty = match name {
            "task_spawn" => Type::Exec,
            "scope_spawn" => Type::TaskScope,
            _ => Type::Pool,
        };
        if ex_ty != expected_ty {
            let art = if name == "task_spawn" { "an" } else { "a" };
            return Err(self.fail(&format!("{name} expects {art} {} handle as its first argument", expected_ty.name(self.tables.ctx))).with_code("E0601"));
        }
        self.take(Kind::Comma)?;
        let (callable, callable_ty) = self.spawn_callable_with(arguments.get(1), slots)?;
        self.take(Kind::RParen)?;
        self.take(Kind::Semi)?;
        let mut capture_slots = Vec::new();
        let cid = match (&callable, callable_ty) {
            (Expr::ClosureLit(cid), Type::Closure(_)) | (Expr::Variable(_, Type::Closure(cid), ..), _) => {
                let def = self.tables.generics.closures[*cid].clone();
                if !def.params.is_empty() {
                    return Err(self.fail("the spawned task closure must take no parameters"));
                }
                if def.ret != Type::Int(IntTy::I64) {
                    return Err(self.fail("the spawned task closure must return i64"));
                }
                if !def.borrow_captures.is_empty() {
                    return Err(self.fail("task_spawn moves its captures into the task; borrow captures are not allowed").with_code("E0501"));
                }
                for (outer_id, ty) in &def.value_captures {
                    if !matches!(ty, Type::Int(IntTy::I64) | Type::Bool | Type::Float(FloatTy::F64) | Type::String | Type::Vector(_) | Type::MapOf(_) | Type::Struct(_) | Type::Enum(..) | Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool) {
                        return Err(self.fail("task_spawn moves its captures into the task; this capture's storage cannot cross").with_code("E0501"));
                    }
                    if self.legacy_borrow.moved.contains(outer_id) {
                        return Err(moved_value_hint(self.error_at(at, "cannot spawn a task that captures a moved variable").with_code("E0102")));
                    }
                    if self.is_borrowed(*outer_id) {
                        return Err(self.fail("cannot spawn a task while one of the closure's captured variables is borrowed"));
                    }
                    if self.is_owned(*ty) { self.legacy_borrow.moved.insert(*outer_id); }
                    capture_slots.push(Expr::Variable(*outer_id, *ty, 0, 0));
                }
                self.tables.ctx.record_spawned(crate::frontend::closures::SpawnedThread::Closure {
                    fn_id: self.tables.ctx.closure_fn_id(*cid),
                    captures: def.value_captures.iter().map(|(_, ty)| *ty).collect(),
                    borrows: Vec::new(),
                    ret: def.ret,
                });
                *cid
            }
            _ => return Err(self.fail("task_spawn expects a zero-parameter closure returning i64")),
        };
        Ok(match name {
            "task_spawn" => Statement::TaskSpawn(Box::new(ex), capture_slots, Box::new(callable), cid, line, col),
            "scope_spawn" => Statement::ScopeSpawn(Box::new(ex), capture_slots, Box::new(callable), cid, line, col),
            _ => Statement::PoolSpawn(Box::new(ex), capture_slots, Box::new(callable), cid, line, col),
        })
    }

    /// The type a method-call chain computes (`start.shifted(1, 2).shifted(0, -6)`).
    /// The precompute walks the chain left to right: the root is a parameter,
    /// `self`, or a binding the scan already typed, and each link asks the
    /// inherent method's declared return type. The pointer surface is answered
    /// the same way (`let v = raw as *mut f64`, `let p = buf.offset(1)`), and a
    /// direct call answers by the callee's declared return (`extern "C" fn
    /// ae_std_alloc(..) -> *mut i64`). Only shapes the resolved route admits
    /// answer (arity included); anything else — a generic instance or a
    /// receiver the scan cannot name — stays typed.
    pub(super) fn chain_call_type(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        local_structs: &HashMap<String, Type>,
    ) -> Option<Type> {
        use ae_syntax::expression::ExpressionKind;
        match &expression.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => self
                .bindings
                .names
                .get(name)
                .map(|&(_, _, ty)| ty)
                .or_else(|| local_structs.get(name).copied()),
            // A literal initializer types its binding (the precompute records
            // it, so an address cast can check its pointee against it).
            ExpressionKind::Atom(Kind::Number(_)) => Some(Type::Int(IntTy::I64)),
            ExpressionKind::Atom(Kind::Float(_)) => Some(Type::Float(FloatTy::F64)),
            ExpressionKind::Atom(Kind::True) | ExpressionKind::Atom(Kind::False) => Some(Type::Bool),
            ExpressionKind::Group(inner) => self.chain_call_type(inner, local_structs),
            ExpressionKind::Index { base, .. } => match self.chain_call_type(base, local_structs)? {
                Type::Vector(id) | Type::VectorRef(id) => Some(self.tables.ctx.vector_elem(id)),
                _ => None,
            },
            ExpressionKind::Field { base, name } => {
                // A field read types its chain: the base's struct supplies the
                // field's declared type (`self.ptr` is *mut i64, `buf.len` i64).
                let ty = self.chain_call_type(base, local_structs)?;
                let sid = match ty {
                    Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) => sid,
                    _ => return None,
                };
                field_ty_in(sid, name, self.tables.structs)
            }
            ExpressionKind::PointerCast { base, mutable, pointee } => {
                // The address stays; the pointee spelling names the new view.
                if !matches!(self.chain_call_type(base, local_structs)?, Type::Ptr(_) | Type::PtrMut(_)) {
                    return None;
                }
                let name = self.cursor.source.get(pointee.clone())?;
                let pointee = self.sig.subst.get(name).copied().or_else(|| super::types::scalar_type(name))?;
                let id = self.tables.ctx.intern_pointee(pointee);
                Some(if *mutable { Type::PtrMut(id) } else { Type::Ptr(id) })
            }
            ExpressionKind::AddressCast { binding, mutable, pointee, .. } => {
                // `&value as *const i64`: the operand's scalar type is the
                // pointee spelling, and the binding becomes a pointer local.
                let ty = self.bindings.names.get(binding).map(|&(_, _, ty)| ty)
                    .or_else(|| local_structs.get(binding).copied())?;
                let name = self.cursor.source.get(pointee.clone())?;
                let pointee = super::types::scalar_type(name)?;
                if pointee != ty {
                    return None;
                }
                let id = self.tables.ctx.intern_pointee(pointee);
                Some(if *mutable { Type::PtrMut(id) } else { Type::Ptr(id) })
            }
            ExpressionKind::ScalarCast { target, .. } => {
                let spelling = self.cursor.source.get(target.clone())?;
                let trait_name = spelling.strip_prefix("dyn ")?;
                self.tables.generics.trait_names.get(trait_name).copied().map(Type::DynTrait)
            }
            ExpressionKind::Call { callee, arguments } => match &callee.kind {
                ExpressionKind::Field { base, name } => {
                    let ty = self.chain_call_type(base, local_structs)?;
                    if let Type::Ptr(id) | Type::PtrMut(id) = ty {
                        // A pointer method: `offset`/`byte_offset` keep the
                        // pointer type, `deref` answers with the pointee.
                        return match (name.as_str(), arguments.len()) {
                            ("offset" | "byte_offset", 1) => Some(ty),
                            ("deref", 0) => Some(self.tables.ctx.ptr_pointee(id)),
                            _ => None,
                        };
                    }
                    if let Type::DynTrait(tid) = ty {
                        let method = self.tables.generics.traits.get(tid)?.methods.iter().find(|method| method.name == *name)?;
                        if arguments.len() + 1 != method.params.len() {
                            return None;
                        }
                        return match method.returns {
                            Payload::Concrete(ret) => Some(ret),
                            _ => None,
                        };
                    }
                    let (signature, _, _) = self.resolve_inherent_method(name, ty)?;
                    (arguments.len() + 1 == signature.params.len()).then_some(signature.ret)
                }
                ExpressionKind::Atom(Kind::Ident(name)) if !RESERVED.contains(&name.as_str()) => {
                    if let Some(&gid) = self.tables.generics.fn_names.get(name.as_str()) {
                        return self.inferred_generic_return_type(gid, arguments, local_structs);
                    }
                    let signature = self.tables.functions.get(name)?;
                    (arguments.len() == signature.params.len()).then_some(signature.ret)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The precompute's type for a bare generic call whose declared return
    /// is one type parameter (`T`) or `vec[T]` (`let q = id(p);`, P2.5.2).
    /// The type comes from the first argument whose declared parameter pattern
    /// binds `T`, typed statelessly like any other chain root; no instance is
    /// built here, the lowering instantiates and re-checks.
    fn inferred_generic_return_type(
        &mut self,
        gid: usize,
        arguments: &[ae_syntax::expression::Expression],
        local_structs: &HashMap<String, Type>,
    ) -> Option<Type> {
        use ae_syntax::expression::ExpressionKind;
        let def = &self.tables.generics.fn_defs[gid];
        let returns_raw = def.source.get(def.returns.clone()?)?.trim().to_string();
        let (target_param, ret_is_vec) = if def.params.contains(&returns_raw) {
            (returns_raw, false)
        } else if let Some((ContainerFamily::Vector, inner)) = container_spelling(&returns_raw)
            && def.params.iter().any(|p| *p == inner)
        {
            (inner.to_string(), true)
        } else {
            return None;
        };
        let bindings = def.bindings.clone()?;
        if bindings.len() != arguments.len() {
            return None;
        }
        let source = Rc::clone(&def.source);
        for (binding, argument) in bindings.iter().zip(arguments) {
            let raw = source[binding.ty.clone()].trim();
            fn elem_of_slice(s: &str) -> Option<&str> {
                s.strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .map(str::trim)
            }
            let inferred_ty = if raw == target_param {
                let ty = match &argument.kind {
                    ExpressionKind::Struct { target, .. } => match &target.kind {
                        ExpressionKind::Atom(Kind::Ident(struct_name)) => {
                            self.tables.struct_names.get(struct_name).map(|&sid| Type::Struct(sid))
                        }
                        _ => None,
                    },
                    _ => self.chain_call_type(argument, local_structs),
                };
                let Some(ty) = ty else { continue };
                ty
            } else if let Some(inner) = raw
                .strip_prefix("&mut ")
                .or_else(|| raw.strip_prefix('&'))
                .map(str::trim)
            {
                if let Some(elem) = elem_of_slice(inner) {
                    if elem != target_param {
                        continue;
                    }
                    let base_ty = match &argument.kind {
                        ExpressionKind::BorrowArgument { name, fields, .. } if fields.is_empty() => {
                            self.bindings.names.get(name).map(|&(_, _, ty)| ty).or_else(|| local_structs.get(name).copied())
                        }
                        _ if !raw.starts_with("&mut ") => self.chain_call_type(argument, local_structs),
                        _ => None,
                    };
                    let Some(base_ty) = base_ty else { continue };
                    match base_ty {
                        Type::Vector(id) | Type::VectorRef(id) => self.tables.ctx.vector_elem(id),
                        Type::ArrayOf(id, _) => self.tables.ctx.array_elem(id),
                        Type::Slice(id) | Type::SliceMut(id) => self.tables.ctx.slice_elem(id),
                        _ => continue,
                    }
                } else {
                    if inner != target_param {
                        continue;
                    }
                    let ty = match &argument.kind {
                        ExpressionKind::BorrowArgument { name, fields, index, .. }
                            if fields.is_empty() && index.is_none() =>
                        {
                            self.bindings.names.get(name).map(|&(_, _, ty)| ty).or_else(|| local_structs.get(name).copied())
                        }
                        _ if !raw.starts_with("&mut ") => self.chain_call_type(argument, local_structs),
                        _ => None,
                    };
                    let Some(ty) = ty else { continue };
                    match ty {
                        Type::StructRef(sid) | Type::StructMut(sid) => Type::Struct(sid),
                        Type::VectorRef(id) => Type::Vector(id),
                        Type::StrView => Type::String,
                        other => other,
                    }
                }
            } else if let Some((ContainerFamily::Vector, inner)) = container_spelling(raw)
                && inner == target_param
            {
                let Some(Type::Vector(id)) = self.chain_call_type(argument, local_structs) else {
                    continue;
                };
                self.tables.ctx.vector_elem(id)
            } else {
                continue;
            };
            let result_ty = if ret_is_vec {
                Type::Vector(self.tables.ctx.intern_vector_elem(inferred_ty))
            } else {
                inferred_ty
            };
            return match result_ty {
                Type::Struct(_)
                | Type::Enum(..)
                | Type::Int(_)
                | Type::Float(_)
                | Type::Bool
                | Type::Char
                | Type::String
                | Type::Vector(_) => Some(result_ty),
                _ => None,
            };
        }
        None
    }

    /// A method call on a bare struct variable (`self.m(...)` included).
    /// `signature.params[0]` is the receiver; the argument list follows it.
    /// The receiver bookkeeping mirrors the typed postfix path, so the
    /// borrow graph and the pinned diagnostics stay identical.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_method_call(
        &mut self,
        method_name: &str,
        slot: usize,
        base_ty: Type,
        signature: Signature,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        let wants_mut = matches!(signature.params.first(), Some(Type::StructMut(_)));
        let wants_ref = matches!(signature.params.first(), Some(Type::StructRef(_)));
        self.seek_scalar_offset(expression.range.end);
        if (wants_mut || wants_ref) && self.legacy_borrow.moved.contains(&slot) {
            return Err(moved_value_hint(self.binding_label(self.fail(&format!("cannot borrow the receiver of '{method_name}' because it was moved")).with_code("E0102"), slot)));
        }
        if wants_mut {
            // A read-only receiver cannot grant a mutable borrow; the pinned
            // diagnostic reads exactly like the typed route's.
            if matches!(base_ty, Type::StructRef(_)) {
                return Err(self.fail(&format!("'{method_name}' borrows its receiver mutably, which a read-only borrow cannot grant; call it on the owned variable")).with_code("E0105"));
            }
            let mutable = self.bindings.names.iter().find(|(_, (id, _, _))| *id == slot).map(|(_, (_, mutable, _))| *mutable).unwrap_or(false);
            if !mutable {
                return Err(self.fail(&format!("'{method_name}' borrows its receiver mutably, but the variable was declared without 'var'")));
            }
            if self.is_borrowed(slot) {
                if !self.only_view_borrows_active(slot) {
                    return Err(self.fail(&format!("cannot borrow the receiver of '{method_name}' mutably while it is borrowed in this statement")).with_code("E0106"));
                }
                let receiver_name = self.bindings.names.iter().find(|(_, (id, _, _))| *id == slot).map(|(name, _)| name.clone()).unwrap_or_else(|| format!("v{slot}"));
                // The typed route records the conflict at the last token
                // before the statement's end (the call's closing paren).
                let conflict_at = self.cursor.tokens.partition_point(|token| token.offset < expression.range.end).saturating_sub(1);
                let conflict_at = self.cursor.tokens.get(conflict_at).map(|token| token.offset).unwrap_or(expression.range.start);
                self.legacy_borrow.deferred_write_conflicts.push((slot, conflict_at, receiver_name, "mutate", None));
            }
            self.legacy_borrow.mut_borrows.push((slot, self.bindings.scopes.len()));
        } else if wants_ref {
            if self.legacy_borrow.mut_borrows.iter().any(|&(bid, _)| bid == slot) {
                return Err(self.fail(&format!("cannot borrow the receiver of '{method_name}' while it is mutably borrowed in this statement")).with_code("E0106"));
            }
            if !self.is_borrowed(slot) {
                self.legacy_borrow.call_borrows.push((slot, self.bindings.scopes.len()));
            }
        } else {
            // A by-value receiver moves: the typed postfix path's rules.
            if self.is_borrowed(slot) && !self.all_borrows_are_views(slot) {
                return Err(self.fail(&format!("cannot move the receiver of '{method_name}' while it is borrowed")));
            }
            if self.is_borrowed(slot) {
                let receiver_name = self.bindings.names.iter().find(|(_, (id, _, _))| *id == slot).map(|(name, _)| name.clone()).unwrap_or_else(|| format!("v{slot}"));
                let conflict_at = self.cursor.tokens.partition_point(|token| token.offset < expression.range.end).saturating_sub(1);
                let conflict_at = self.cursor.tokens.get(conflict_at).map(|token| token.offset).unwrap_or(expression.range.start);
                self.legacy_borrow.deferred_write_conflicts.push((slot, conflict_at, receiver_name, "move", None));
            }
            if self.legacy_borrow.moved.contains(&slot) {
                return Err(moved_value_hint(self.binding_label(self.fail(&format!("cannot use a moved value as the receiver of '{method_name}'")).with_code("E0102"), slot)));
            }
            self.legacy_borrow.moved.insert(slot);
        }
        let mut args = if wants_mut || wants_ref {
            vec![Argument::Borrow(slot, matches!(base_ty, Type::Struct(_)))]
        } else {
            vec![Argument::Value(Expr::Variable(slot, base_ty, 0, 0))]
        };
        args.extend(self.lower_method_arguments(method_name, &signature, arguments, slots)?);
        self.seek_scalar_offset(expression.range.end);
        Ok((Expr::Call(signature.id, args, signature.ret), signature.ret))
    }

    /// The declared-argument tail shared by both receiver forms: everything
    /// after the receiver, with the view conversion and type checks the
    /// bare-variable path has always applied.
    fn lower_method_arguments(
        &mut self,
        method_name: &str,
        signature: &Signature,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Vec<Argument>, ae_span::Diagnostic> {
        let mut args = Vec::with_capacity(arguments.len());
        for (index, argument) in arguments.iter().enumerate() {
            self.seek_scalar_offset(argument.range.start);
            let Some(expected) = signature.params.get(index + 1).copied() else {
                return Err(self.fail(&format!("too many arguments to '{method_name}'")));
            };
            let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
            // A `&string` parameter reads a view of a string value: a
            // literal or an owned binding passes without moving (the same
            // conversion the free-function argument path gives).
            if expected == Type::StrView && actual == Type::String {
                args.push(Argument::View(value));
                continue;
            }
            self.check_value_argument_type(method_name, index, expected, actual, Some(&argument.range))?;
            if self.is_owned(actual)
                && let Expr::Variable(source, ..) = &value {
                    self.legacy_borrow.moved.insert(*source);
                }
            args.push(Argument::Value(value));
        }
        Ok(args)
    }

    /// A method call on a field place (`o.child.finish()`). The receiver is
    /// a field read, not a slot, so a borrowing method takes the address of
    /// the place exactly as a `&mut o.child` argument does for a free
    /// function; a by-value receiver stays a separate diagnostic. `root`
    /// names the owning binding (slot, declared mutable, type) when the
    /// chain starts at a local, so the borrow graph keeps its variable-level
    /// conflicts.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_place_method_call(
        &mut self,
        method_name: &str,
        receiver: Expr,
        receiver_ty: Type,
        root: Option<(usize, bool, Type)>,
        signature: Signature,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        let wants_mut = matches!(signature.params.first(), Some(Type::StructMut(_)));
        let wants_ref = matches!(signature.params.first(), Some(Type::StructRef(_)));
        if !wants_mut && !wants_ref {
            self.seek_scalar_offset(expression.range.start);
            return Err(self.fail(&format!(
                "'{method_name}' takes its receiver by value, and a field place has no owner to move from; bind the field into a local first"
            )));
        }
        if wants_mut && matches!(receiver_ty, Type::StructRef(_)) {
            self.seek_scalar_offset(expression.range.end);
            return Err(self.fail(&format!("'{method_name}' borrows its receiver mutably, which a read-only borrow cannot grant; call it on the owned variable")).with_code("E0105"));
        }
        if wants_mut
            && let Some((slot, mutable, root_ty)) = root
        {
            if matches!(root_ty, Type::StructRef(_)) {
                self.seek_scalar_offset(expression.range.end);
                return Err(self.fail(&format!("'{method_name}' borrows its receiver mutably, which a read-only borrow cannot grant; call it on the owned variable")).with_code("E0105"));
            }
            if matches!(root_ty, Type::Struct(_)) && !mutable {
                self.seek_scalar_offset(expression.range.start);
                return Err(self.fail(&format!("'{method_name}' borrows its receiver mutably, but the variable was declared without 'var'")));
            }
            if self.is_borrowed(slot) {
                if !self.only_view_borrows_active(slot) {
                    return Err(self.fail(&format!("cannot borrow the receiver of '{method_name}' mutably while it is borrowed in this statement")).with_code("E0106"));
                }
                let receiver_name = self.bindings.names.iter().find(|(_, (id, _, _))| *id == slot).map(|(name, _)| name.clone()).unwrap_or_else(|| format!("v{slot}"));
                let conflict_at = self.cursor.tokens.partition_point(|token| token.offset < expression.range.end).saturating_sub(1);
                let conflict_at = self.cursor.tokens.get(conflict_at).map(|token| token.offset).unwrap_or(expression.range.start);
                self.legacy_borrow.deferred_write_conflicts.push((slot, conflict_at, receiver_name, "mutate", None));
            }
            self.legacy_borrow.mut_borrows.push((slot, self.bindings.scopes.len()));
        } else if wants_ref
            && let Some((slot, _, _)) = root
        {
            if self.legacy_borrow.mut_borrows.iter().any(|&(bid, _)| bid == slot) {
                return Err(self.fail(&format!("cannot borrow the receiver of '{method_name}' while it is mutably borrowed in this statement")).with_code("E0106"));
            }
            if !self.is_borrowed(slot) {
                self.legacy_borrow.call_borrows.push((slot, self.bindings.scopes.len()));
            }
        }
        self.seek_scalar_offset(expression.range.end);
        let (line, column) = self.position();
        let place = Argument::Value(Expr::BorrowAs(Box::new(receiver), wants_mut, line, column));
        let mut args = vec![place];
        args.extend(self.lower_method_arguments(method_name, &signature, arguments, slots)?);
        Ok((Expr::Call(signature.id, args, signature.ret), signature.ret))
    }

    pub(super) fn lower_scalar_array_index(
        &mut self,
        index: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Expr, ae_span::Diagnostic> {
        let (value, ty) = self.lower_scalar_body_expression(index, slots)?;
        let scalar = self.checked_scalar(Some(&index.range)).or_else(|| ty.scalar());
        self.check_array_index(scalar, Some(index.range.end))?;
        Ok(value)
    }

    pub(super) fn lower_propagating_call(
        &mut self,
        operand: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        // A direct call or a variant construction the shared route already
        // lowers needs no typed token parse; anything else keeps the fallback.
        let shared = self.shared_propagation_operand(operand);
        let (value, ty) = match self.lower_shared_value(Some(Kind::Question), true) {
            Some(value) => value,
            None if shared => {
                self.seek_scalar_offset(operand.range.start);
                let lowered = self.lower_scalar_body_expression(operand, slots)?;
                self.seek_scalar_offset(operand.range.end);
                lowered
            }
            None => self.unsupported_expression()?,
        };
        if *self.current() != Kind::Question {
            return Err(self.fail("a statement that only calls a function must end with '?' to propagate its result"));
        }
        let (statement, _) = self.propagate_statement(value, ty, None)?;
        self.cursor.pos += 1;
        self.take(Kind::Semi)?;
        Ok(statement)
    }

    /// The spawn callable, with the shared callable node when the resolved
    /// route has it. A parenthesized or bare closure variable lowers from the
    /// tree; a closure literal keeps the typed closure machinery (capture
    /// inference); anything else keeps the typed token parse.
    pub(super) fn spawn_callable_with(
        &mut self,
        callable: Option<&ae_syntax::expression::Expression>,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        if let Some(argument) = callable {
            let inner = match &argument.kind {
                ExpressionKind::Group(inner) => inner.as_ref(),
                _ => argument,
            };
            // A closure or function value bound to a name, or any atom-shaped
            // callable (a literal, `true`, `0`): the shared expression lowering
            // answers it, and the caller's callable rules (closure capture,
            // function value, or the typed route's "needs a closure value")
            // take it from there.
            let atom = matches!(&inner.kind, ExpressionKind::Atom(_));
            let named_callable = match &inner.kind {
                ExpressionKind::Atom(Kind::Ident(name)) => matches!(self.bindings.names.get(name), Some(&(_, _, Type::Closure(_) | Type::Fn(_)))),
                _ => false,
            };
            if atom || named_callable {
                self.seek_scalar_offset(argument.range.start);
                let lowered = self.lower_scalar_body_expression(argument, slots)?;
                self.seek_scalar_offset(argument.range.end);
                return Ok(lowered);
            }
        }
        if let Some(header) = self.shared_closure_header() {
            let end = self.cursor.tokens.partition_point(|token| token.offset < header.range.end);
            if self.cursor.tokens.get(end).is_some_and(|token| token.kind == Kind::RParen)
                && self.guards.expression_depth < 128
            {
                if self.guards.expression_depth == 0 {
                    self.guards.expression_nodes = 0;
                }
                self.guards.expression_depth += 1;
                self.guards.expression_nodes += 1;
                let result = if self.guards.expression_nodes > 128 {
                    Err(self.fail("expression complexity limit exceeded (128)"))
                } else {
                    self.closure_literal()
                };
                self.guards.expression_depth -= 1;
                return result;
            }
        }
        self.seek_scalar_offset(self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0));
        Err(self.fail("a spawn callable must be a closure literal or a closure/function-value name").with_code("E0011"))
    }

}
