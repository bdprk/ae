use crate::frontend::*;
use super::constant_int_literal;
use super::literals::vector_element_read_type;

impl<'a> Parser<'a> {
    pub(in crate::frontend) fn lower_scalar_body_expression(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_hir::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        if matches!(expression.kind, ExpressionKind::Call { .. }) {
            return self.lower_scalar_call(expression, slots);
        }
        self.lower_operator_tree(expression, slots)
    }

    fn lower_operator_tree(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_hir::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        // Keep operator chains off the native stack. In particular the left
        // operand's move must be visible before visiting the right operand.
        use ae_syntax::expression::Expression;
        enum Step<'e> {
            Visit(&'e Expression),
            Prefix(&'e Expression, &'e Kind, (usize, usize)),
            Left(&'e Expression, &'e Expression, &'e Kind, &'e Expression),
            Right(&'e Expression, &'e Kind, (usize, usize)),
        }
        let mut work = vec![Step::Visit(expression)];
        let mut values: Vec<(Expr, Type)> = Vec::new();
        while let Some(step) = work.pop() {
            match step {
                Step::Visit(e) => match &e.kind {
                    ExpressionKind::Group(inner) => work.push(Step::Visit(inner)),
                    ExpressionKind::Prefix { operator, operand } => {
                        self.seek_scalar_offset(e.range.start);
                        work.push(Step::Prefix(e, operator, self.position()));
                        work.push(Step::Visit(operand));
                    }
                    ExpressionKind::Binary { left, operator, right } => {
                        work.push(Step::Left(e, left, operator, right));
                        work.push(Step::Visit(left));
                    }
                    ExpressionKind::Call { .. } => values.push(self.lower_scalar_call(e, slots)?),
                    _ => values.push(self.lower_scalar_primary(e, slots)?),
                },
                Step::Prefix(e, operator, position) => {
                    let operand = values.pop().expect("prefix operand");
                    self.seek_scalar_offset(e.range.end);
                    let fact = self.resolved_expressions().scalar_expression_types.get(&e.range).copied();
                    values.push(self.lower_prefix(operator.clone(), operand, position, fact)?);
                }
                Step::Left(expression, left, operator, right) => {
                    let lhs = values.last().expect("left operand");
                    // A string `+` consumes its left operand before the right
                    // side is even read: the typed route's postfix layer marks it
                    // when the operator follows, so `s + s` fails on the second
                    // read with E0102 (the source's move is already in effect).
                    if *operator == Kind::Plus && matches!(lhs.1, Type::String | Type::StrView)
                        && let Expr::Variable(id, Type::String, ..) = &lhs.0 {
                            self.legacy_borrow.moved.insert(*id);
                        }
                    self.seek_scalar_offset(left.range.end);
                    let position = self.position();
                    work.push(Step::Right(expression, operator, position));
                    work.push(Step::Visit(right));
                }
                Step::Right(expression, operator, position) => {
                    let rhs = values.pop().expect("right operand");
                    let lhs = values.pop().expect("left operand");
                    self.seek_scalar_offset(expression.range.end);
                    // The right operand is consumed by the same `+`; the left
                    // one's move is already recorded above.
                    let concat = *operator == Kind::Plus
                        && matches!(lhs.1, Type::String | Type::StrView)
                        && matches!(rhs.1, Type::String | Type::StrView);
                    if concat
                        && let Expr::Variable(id, Type::String, ..) = &rhs.0 {
                            self.legacy_borrow.moved.insert(*id);
                        }
                    let fact = self.resolved_expressions().scalar_expression_types.get(&expression.range).copied();
                    values.push(self.lower_infix(lhs, operator.clone(), rhs, position, fact)?);
                }
            }
        }
        debug_assert_eq!(values.len(), 1);
        Ok(values.pop().expect("expression result"))
    }

    fn lower_scalar_primary(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_hir::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        Ok(match &expression.kind {
            ExpressionKind::Atom(Kind::Number(value)) => (Expr::Number(*value), Type::Int(IntTy::I64)),
            ExpressionKind::Atom(Kind::Float(value)) => (Expr::FloatLit(*value), Type::Float(FloatTy::F64)),
            ExpressionKind::Atom(Kind::Char(value)) => (Expr::CharLit(*value), Type::Char),
            ExpressionKind::Atom(Kind::True) => (Expr::BoolLit(true), Type::Bool),
            ExpressionKind::Atom(Kind::False) => (Expr::BoolLit(false), Type::Bool),
            ExpressionKind::Unit => (Expr::Unit, Type::Unit),
            ExpressionKind::Atom(Kind::Text(value)) => {
                self.seek_scalar_offset(expression.range.start);
                let (line, column) = self.position();
                (Expr::StrLit(value.clone(), line, column), Type::String)
            }
            ExpressionKind::Atom(Kind::Ident(name)) => {
                // A name the resolver did not record is a diagnostic, never a
                // panic: a permissive scan can hand us a malformed tree. The
                // classification mirrors the typed ident arm: a struct name
                // gets its construction remedy (the cursor sits after the
                // name, where the typed arm's `fail` lands), everything else is
                // an unknown variable at the name itself.
                let def = self.resolved_expressions().scalar_reads.get(&expression.range.start).copied();
                if let Some(def) = def
                    && let Some(&(slot, ty)) = slots.get(&def)
                {
                    self.seek_scalar_offset(expression.range.start);
                    let (line, column) = self.position();
                    (Expr::Variable(slot, ty, line, column), ty)
                } else {
                    if !self.bindings.names.contains_key(name) {
                        if self.tables.generics.fn_names.contains_key(name) {
                            return Err(self.error_at(expression.range.start, &format!("generic function '{name}' cannot be used as a function value")));
                        }
                        if let Some(function) = self.tables.functions.get(name).cloned() {
                            if !function.public && function.file != self.cursor.file {
                                return Err(self.error_at(expression.range.start, &format!("function '{name}' is private to {}", function.file)));
                            }
                            if function.extern_c || self.tables.ctx.is_unsafe_fn(function.id) {
                                return Err(self.error_at(expression.range.start, &format!("function '{name}' cannot be passed as a safe function value")).with_code("E0501"));
                            }
                            if matches!(function.ret, Type::StructRef(_) | Type::StructMut(_)) {
                                return Err(self.error_at(expression.range.start, "a function value cannot return a borrow"));
                            }
                            let sig = self.tables.ctx.intern_fn_sig(function.params, function.ret);
                            return Ok((Expr::FnRef(function.id, sig), Type::Fn(sig)));
                        }
                    }
                    if def.is_none() {
                        if self.tables.generics.names.contains_key(name) {
                            return Err(self.error_at(expression.range.start, &format!("'{name}' is a generic enum; write '{name}[string]::Variant'")));
                        }
                        if self.tables.struct_names.contains_key(name) {
                            self.seek_scalar_offset(expression.range.end);
                            return Err(self.fail(&format!("'{name}' is a struct name; construct it with '{name} {{ ... }}'")));
                        }
                    }
                    return Err(self.error_at(expression.range.start, &format!("unknown variable '{name}'")).with_code("E0101"));
                }
            }
            ExpressionKind::Closure { .. } => {
                self.seek_scalar_offset(expression.range.start);
                let lowered = self.closure_literal()?;
                self.seek_scalar_offset(expression.range.end);
                lowered
            }
            ExpressionKind::AddressCast { binding, binding_range, mutable, .. } => {
                self.seek_scalar_offset(expression.range.start);
                let position = self.position();
                let (slot, ty) = self.resolved_slot(
                    self.resolved_expressions().scalar_reads.get(&binding_range.start),
                    slots, binding_range.start, binding)?;
                self.seek_scalar_offset(binding_range.start);
                let (line, column) = self.position();
                let operand = Expr::Variable(slot, ty, line, column);
                self.seek_scalar_offset(binding_range.end);
                self.check_address_binding(slot, *mutable)?;
                self.take(Kind::As)?;
                let (_, pointee) = self.pointer_cast_pointee(Some(*mutable))?;
                self.lower_address_cast(operand, ty, pointee, *mutable, position)?
            }
            // `raw as *mut f64` (ADR-0209 step A): the address stays, the
            // pointee changes. The base must already be a pointer — value
            // conversions are `to_f64`/`to_i64`'s territory — and the pointee
            // spelling comes from the shared node's range.
            ExpressionKind::PointerCast { base, mutable, pointee } => {
                self.seek_scalar_offset(expression.range.start);
                let (operand, base_type) = self.lower_scalar_body_expression(base, slots)?;
                if !matches!(base_type, Type::Ptr(_) | Type::PtrMut(_) | Type::Int(IntTy::Usize)) {
                    self.seek_scalar_offset(expression.range.start);
                    return Err(self.fail(&format!("'as' retags a raw pointer, and {} is not a pointer", base_type.name(self.tables.ctx))));
                }
                if base_type == Type::Int(IntTy::Usize) && self.guards.unsafe_depth == 0 {
                    return Err(self.error_at(expression.range.start, "integer-to-pointer cast requires 'unsafe'").with_code("E0701"));
                }
                let name = self.cursor.source.get(pointee.clone())
                    .ok_or_else(|| self.error_at(pointee.start, "cannot read the pointer's pointee type"))?;
                let pointee_type = self.sig.subst.get(name).copied()
                    .or_else(|| super::types::scalar_type(name))
                    // `string` is a promised layout (ADR-0245): a heap slot may
                    // hold one, with the slot-level ownership contract of
                    // spec/unsafe.md 2.4 on the author of the unsafe block.
                    .or_else(|| (name == "string").then_some(Type::String))
                    // The container families too: a heap slot may hold a
                    // vector or a map. The pointee interning needs the
                    // element/key-value types — scalar, string, and
                    // `#[repr(C)]` struct spellings (whose layout the
                    // retag's own rule knows); the map families carry
                    // string keys with i64/f64 values.
                    .or_else(|| {
                        let (ContainerFamily::Vector, inner) = container_spelling(name)? else {
                            return None;
                        };
                        let elem = super::types::scalar_type(inner)
                            .or_else(|| (inner == "string").then_some(Type::String))
                            .or_else(|| self.tables.struct_names.get(inner).and_then(|&sid| {
                                self.tables.structs[sid].repr_c.then_some(Type::Struct(sid))
                            }))?;
                        Some(Type::Vector(self.tables.ctx.intern_vector_elem(elem)))
                    })
                    .or_else(|| {
                        let (ContainerFamily::Map, inner) = container_spelling(name)? else {
                            return None;
                        };
                        let (key_s, value_s) = inner.split_once(',')?;
                        let key = super::types::scalar_type(key_s.trim())
                            .or_else(|| (key_s.trim() == "string").then_some(Type::String))?;
                        let value = super::types::scalar_type(value_s.trim())?;
                        Some(Type::MapOf(self.tables.ctx.intern_map_types(key, value)))
                    })
                    // spec/unsafe.md 2.1 promises a retag to any T with a
                    // known layout: a `#[repr(C)]` struct qualifies (its
                    // fields are scalars or other repr(C) structs, so a read
                    // cannot duplicate an owned value). A tracked layout
                    // stays out — its bytes cannot gain a second owner.
                    .or_else(|| self.tables.struct_names.get(name).and_then(|&sid| {
                        self.tables.structs[sid].repr_c.then_some(Type::Struct(sid))
                    }))
                    .ok_or_else(|| self.error_at(pointee.start, "a pointer cast retags to a scalar pointee here"))?;
                let end = self.cursor.tokens.partition_point(|token| token.offset < expression.range.end);
                let token = self.cursor.tokens.get(end).ok_or_else(|| self.fail("expected the end of the pointer cast"))?;
                let id = self.tables.ctx.intern_pointee(pointee_type);
                let ty = if *mutable { Type::PtrMut(id) } else { Type::Ptr(id) };
                (Expr::PtrCast(Box::new(operand), *mutable, id, token.line, token.column), ty)
            }
            ExpressionKind::ScalarCast { base, target } => {
                self.seek_scalar_offset(expression.range.start);
                let (operand, from) = self.lower_scalar_body_expression(base, slots)?;
                let name = self.cursor.source.get(target.clone())
                    .ok_or_else(|| self.error_at(target.start, "cannot read the cast's target type"))?;
                if let Some(trait_name) = name.strip_prefix("dyn ") {
                    let Some(&tid) = self.tables.generics.trait_names.get(trait_name) else {
                        return Err(self.error_at(target.start, &format!("unknown trait '{trait_name}'")).with_code("E0301"));
                    };
                    let vtid = self.register_dyn_vtable_for(tid, from, target.start)?;
                    if self.is_owned(from)
                        && let Expr::Variable(slot, ..) = &operand
                    {
                        self.legacy_borrow.moved.insert(*slot);
                    }
                    let end = self.cursor.tokens.partition_point(|token| token.offset < expression.range.end);
                    let token = self.cursor.tokens.get(end).ok_or_else(|| self.fail("expected the end of the trait-object cast"))?;
                    return Ok((Expr::DynCast(Box::new(operand), vtid, token.line, token.column), Type::DynTrait(tid)));
                }
                let to = self.sig.subst.get(name).copied().or_else(|| super::types::scalar_type(name))
                    .ok_or_else(|| self.error_at(target.start, &format!("'{name}' is not a scalar type")))?;
                if matches!(from, Type::Ptr(_) | Type::PtrMut(_)) && to == Type::Int(IntTy::Usize) {
                    if self.guards.unsafe_depth == 0 {
                        return Err(self.error_at(expression.range.start, "pointer-to-integer cast requires 'unsafe'").with_code("E0701"));
                    }
                    let end = self.cursor.tokens.partition_point(|token| token.offset < expression.range.end);
                    let token = self.cursor.tokens.get(end).ok_or_else(|| self.fail("expected the end of the cast"))?;
                    return Ok((Expr::ScalarCast(Box::new(operand), from, to, token.line, token.column), to));
                }
                let valid = match (from.scalar(), to.scalar()) {
                    (Some(from_scalar), Some(to_scalar)) => ae_ty::valid_scalar_cast(from_scalar, to_scalar),
                    _ => false,
                };
                if !valid {
                    self.seek_scalar_offset(target.start);
                    return Err(self.fail(&format!("conversion from {} to {name} is not allowed", from.name(self.tables.ctx))).with_code("E0208"));
                }
                if let Type::Int(target_int) = to
                    && let Some(value) = constant_int_literal(&operand)
                    && !target_int.contains(value)
                {
                    let (min, max) = target_int.range();
                    self.seek_scalar_offset(target.start);
                    return Err(self.fail(&format!(
                        "integer literal {value} is out of range for '{}' ({min}..={max})",
                        target_int.name(),
                    )).with_code("E0208"));
                }
                if from == to {
                    return Ok((operand, to));
                }
                let end = self.cursor.tokens.partition_point(|token| token.offset < expression.range.end);
                let token = self.cursor.tokens.get(end).ok_or_else(|| self.fail("expected the end of the cast"))?;
                (Expr::ScalarCast(Box::new(operand), from, to, token.line, token.column), to)
            }
            ExpressionKind::Struct { .. } => self.lower_scalar_struct(expression, slots)?,
            ExpressionKind::Field { .. } => self.lower_scalar_field(expression, slots)?,
            ExpressionKind::Qualified { .. } => {
                // A payload-free variant path (`Shape::Empty`) lowers from the
                // shared node. A generic prelude variant without its type
                // arguments (`Option::None`) cannot be instantiated here: the
                // annotation names the enum. An associated function used as a
                // value is a call-form error, not an enum inference one.
                if let Some((value, ty)) = self.lower_shared_enum_construction(expression, &[], slots)? {
                    return Ok((value, ty));
                }
                let (base_name, variant) = match &expression.kind {
                    ExpressionKind::Qualified { base, name } => {
                        let base_name = match &base.kind {
                            ExpressionKind::Atom(Kind::Ident(name)) => Some(name.clone()),
                            ExpressionKind::Specialization { base: inner, .. }
                            | ExpressionKind::BracketedCallTarget { base: inner, .. } => {
                                match &inner.kind {
                                    ExpressionKind::Atom(Kind::Ident(name)) => Some(name.clone()),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        (base_name, Some(name.clone()))
                    }
                    _ => (None, None),
                };
                self.seek_scalar_offset(expression.range.start);
                if let (Some(base_name), Some(variant)) = (&base_name, &variant)
                    && self.tables.generics.names.contains_key(base_name)
                {
                    return Err(self.generic_enum_inference_error(
                        base_name,
                        variant,
                        expression.range.start,
                    ));
                }
                let shown = match (&base_name, &variant) {
                    (Some(base), Some(variant)) => format!("'{base}::{variant}'"),
                    _ => "this qualified path".to_owned(),
                };
                return Err(self
                    .fail(&format!(
                        "{shown} is not a value here; call it ('{shown}(...)') or construct the enum with its type arguments"
                    ))
                    .with_code("E0207"));
            }
            ExpressionKind::Specialization { .. } => self.lower_scalar_specialization(expression, slots)?,
            ExpressionKind::Index { .. } => self.lower_scalar_index(expression, slots)?,
            ExpressionKind::Vector(elements) => {
                // A vector literal used as a value (`a = vec[9];`): the same
                // construction the Declare arm builds.
                self.seek_scalar_offset(expression.range.start);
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
                    if self.is_owned(ty)
                        && let Expr::Variable(source, ..) = &value {
                            self.legacy_borrow.moved.insert(*source);
                        }
                    element_type = Some(self.check_numeric_vector_element(element_type, ty)?);
                    values.push(value);
                }
                let elem = element_type.unwrap_or(Type::Int(IntTy::I64));
                let ty = Type::Vector(self.tables.ctx.intern_vector_elem(elem));
                (Expr::VecLit(values, ty, line, column), ty)
            }
            _ => return Err(self.error_at(expression.range.start, "this expression is not supported by the body route")),
        })
    }


    /// A method call on a temporary whose receiver is a by-value `self`
    /// (`Counter::starting(1, 2).value()`): the receiver's type comes from the
    /// associated call's declared return, the method resolves from the
    /// inherent impl table, and the receiver is passed as `Argument::Value`
    /// exactly like the typed postfix layer moves a temporary into a by-value
    /// method. `None` means the shape is not one of these (a borrowed
    /// receiver, an unknown method, another root): the caller keeps the typed
    /// delegation, and no lowering side effect has happened.
    pub(super) fn lower_scalar_index(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_hir::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Index { base, index } = &expression.kind else {
            unreachable!("lower_scalar_index is only called for its own expression variant")
        };
        Ok({
        // A receiver that is not a bare binding (`r.cells[0]`): the
        // field expression is lowered as an lvalue and the element
        // read goes through it.
        if !matches!(base.kind, ExpressionKind::Atom(Kind::Ident(_))) {
            let (base_expr, base_ty) = self.lower_scalar_body_expression(base, slots)?;
            self.seek_scalar_offset(base.range.end);
            let (line, column) = self.position();
            let id = match base_ty {
                Type::Vector(id) | Type::VectorRef(id) => id,
                other => return Err(self.error_at(base.range.start, &format!("cannot index a value of type {}", other.name(self.tables.ctx)))),
            };
            let element = self.tables.ctx.vector_elem(id);
            let (value, index_ty) = self.lower_scalar_body_expression(index, slots)?;
            if index_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(index.range.end);
                return Err(self.fail("vector index must be an integer"));
            }
            let read_ty = vector_element_read_type(element, self.tables.structs);
            return Ok((Expr::VecIndexOf(Box::new(base_expr), Box::new(value), line, column, element), read_ty));
        }
        let index_name = match &base.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => name.as_str(),
            _ => "value",
        };
        let (slot, ty) = self.resolved_slot(
            self.resolved_expressions().scalar_reads.get(&base.range.start),
            slots, base.range.start, index_name)?;
        self.seek_scalar_offset(base.range.end);
        let (line, column) = self.position();
        // A moved vector is dead: reading one of its elements must fail here
        // (the parser's single pass owns this verdict; the CFG walk only
        // checks that the two agree).
        match ty {
            Type::ArrayOf(elem_id, len) => {
                let elem_ty = self.tables.ctx.array_elem(elem_id);
                let value = self.lower_scalar_array_index(index, slots)?;
                (Expr::Index(slot, len, Box::new(value), line, column, elem_ty), elem_ty)
            }
            Type::Slice(id) | Type::SliceMut(id) => {
                let element = self.tables.ctx.slice_elem(id);
                let (value, index_ty) = self.lower_scalar_body_expression(index, slots)?;
                if index_ty != Type::Int(IntTy::I64) {
                    self.seek_scalar_offset(index.range.end);
                    return Err(self.fail("vector index must be an integer"));
                }
                let read_ty = vector_element_read_type(element, self.tables.structs);
                (Expr::SliceIndex(slot, Box::new(value), line, column, element), read_ty)
            }
            Type::Vector(id) | Type::VectorRef(id) => {
                let element = self.tables.ctx.vector_elem(id);
                let borrowed = matches!(ty, Type::VectorRef(_));
                let (value, index_ty) = self.lower_scalar_body_expression(index, slots)?;
                if index_ty != Type::Int(IntTy::I64) {
                    self.seek_scalar_offset(index.range.end);
                    return Err(self.fail("vector index must be an integer"));
                }
                let read_ty = vector_element_read_type(element, self.tables.structs);
                if element == Type::String {
                    // A borrowed string vector's element is a view; an
                    // owned one hands the element's view too.
                    (Expr::StrVecIndex(slot, Box::new(value), line, column, borrowed), read_ty)
                } else {
                    (Expr::VecIndex(slot, Box::new(value), line, column, borrowed, element), read_ty)
                }
            }
            other => return Err(self.error_at(base.range.start, &format!("cannot index a value of type {}", other.name(self.tables.ctx)))),
        }
        })
    }

    pub(super) fn lower_scalar_field(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_hir::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Field { .. } = &expression.kind else {
            unreachable!("lower_scalar_field is only called for its own expression variant")
        };
        Ok({
        // A field read names one place. Resolve the whole chain from
        // its root binding in one step so a nested path (`a.b.c`) is
        // checked against the partial-move state as a single place,
        // not as a read of every prefix (`a.b` above all).
        let mut names = Vec::new();
        let mut node = expression;
        while let ExpressionKind::Field { base, name } = &node.kind {
            names.push((name.clone(), node.range.clone()));
            node = base;
        }
        if let ExpressionKind::Atom(Kind::Ident(base_name)) = &node.kind {
            // A struct parameter's scalar field read: the slot carries
            // the struct type with its registry id, so each field type
            // comes straight from the compiler's own table. A
            // permissive scan can hand the lowering a chain the
            // resolver never marked (a mutant, or a name the body
            // never bound): that is a diagnostic, never a panic.
            let Some(&def) = self.resolved_expressions().scalar_reads.get(&node.range.start)
                .or_else(|| self.resolved_expressions().call_definitions.get(&node.range.start)) else {
                return Err(self.error_at(expression.range.start, &format!("unknown variable '{base_name}'")).with_code("E0101"));
            };
            let Some(&(slot, struct_ty)) = slots.get(&def) else {
                return Err(self.error_at(expression.range.start, &format!("unknown variable '{base_name}'")).with_code("E0101"));
            };
            self.seek_scalar_offset(node.range.start);
            let mut path = Vec::with_capacity(names.len());
            let mut current = struct_ty;
            for (name, range) in names.iter().rev() {
                let sid = match current {
                    Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) => sid,
                    Type::Enum(enum_name, _) => {
                        return Err(self.error_at(range.start, &format!("enum '{enum_name}' has no fields; bind its variant payloads with 'match'")));
                    }
                    other => {
                        return Err(self.error_at(range.start, &format!("type {} has no fields or methods", other.name(self.tables.ctx))));
                    }
                };
                let fty = self.field_ty_checked(sid, name)?;
                path.push((name.clone(), fty));
                current = fty;
            }
            let (line, column) = self.position();
            let mut expr = Expr::Variable(slot, struct_ty, line, column);
            for (name, fty) in &path {
                expr = Expr::Field(Box::new(expr), name.clone(), *fty);
            }
            (expr, current)
        } else {
            // A nested read (`o.inner.x`): the marked base lowers
            // recursively and its declared type supplies the owner.
            let (base_expr, base_ty) = self.lower_scalar_body_expression(node, slots)?;
            let mut current = base_ty;
            let mut expr = base_expr;
            for (name, range) in names.iter().rev() {
                let sid = match current {
                    Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) => sid,
                    // A permissive scan can hand the lowering a chain
                    // whose base is not a struct; the typed route's
                    // diagnostics stay authoritative.
                    Type::Enum(enum_name, _) => {
                        return Err(self.error_at(range.start, &format!("enum '{enum_name}' has no fields; bind its variant payloads with 'match'")));
                    }
                    other => {
                        return Err(self.error_at(range.start, &format!("type {} has no fields or methods", other.name(self.tables.ctx))));
                    }
                };
                let fty = self.field_ty_checked(sid, name)?;
                expr = Expr::Field(Box::new(expr), name.clone(), fty);
                current = fty;
            }
            (expr, current)
        }
        })
    }

}
