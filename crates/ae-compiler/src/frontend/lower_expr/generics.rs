use crate::frontend::*;

impl<'a> Parser<'a> {
    pub(super) fn try_lower_inferred_generic_call(
        &mut self,
        name: &str,
        gid: usize,
        call_start: usize,
        call_end: usize,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;

        let def = self.tables.generics.fn_defs[gid].clone();
        let callable_inference = def.bounds.iter().flatten().any(|b| matches!(b, Bound::Callable(..)));
        let Some(bindings) = def.bindings.as_ref() else {
            return Ok(None);
        };
        // P2.5.2 infers from direct value parameters (`T`), borrow parameters
        // (`&T`, `&mut T`), slice parameters (`&[T]`, `&mut [T]`), and vector
        // parameters (`vec[T]`). Every type parameter needs at least one
        // inferable parameter position; return-only or nested composite
        // parameters stay on the explicit-type-argument path.
        let patterns: Vec<ParamPattern> = bindings
            .iter()
            .map(|binding| classify_generic_param_pattern(&def.source[binding.ty.clone()], &def.params, &self.tables.generics.struct_names, &self.tables.generics.names))
            .collect();
        let every_param_covered = (0..def.params.len()).all(|tp| {
            patterns.iter().any(|p| p.covers(tp))
        });
        if !callable_inference && !every_param_covered {
            return Ok(None);
        }
        if arguments.len() != bindings.len() {
            return Err(self.error_at(call_start, &format!(
                "function '{name}' expects {} arguments, got {}",
                bindings.len(),
                arguments.len()
            )));
        }

        let mut prelowered: Vec<Option<(Expr, Type)>> = vec![None; arguments.len()];
        let mut inferred: Vec<Option<Type>> = vec![None; def.params.len()];

        for (index, (argument, &pattern)) in arguments.iter().zip(&patterns).enumerate() {
            self.seek_scalar_offset(argument.range.start);
            if let ExpressionKind::BorrowArgument { name: arg_name, fields, index: elem_index, .. } = &argument.kind {
                // Borrow arguments are inspected read-only here and lowered
                // after instantiation by `lower_value_arguments_with`, so all
                // mutability, move, and borrow-conflict checks run once.
                let Some(&(_, _, base_ty)) = self.bindings.names.get(arg_name) else {
                    continue;
                };
                // A borrowed map names two type parameters at once. A field
                // path resolves through the base struct first, so
                // `map_len(&h.counts)` infers exactly like `map_len(&counts)`.
                if let ParamPattern::MapRef { key, value } = pattern {
                    if let Some(Type::MapOf(id) | Type::MapRef(id)) = self.borrow_place_type(base_ty, fields) {
                        let (key_ty, value_ty) = self.tables.ctx.map_types(id);
                        if inferred[key].is_none() { inferred[key] = Some(key_ty); }
                        if inferred[value].is_none() { inferred[value] = Some(value_ty); }
                    }
                    continue;
                }
                let candidate = match pattern {
                    ParamPattern::Slice(tp) | ParamPattern::SliceMut(tp) => {
                        let elem = self.borrow_place_type(base_ty, fields).and_then(|place_ty| match place_ty {
                            Type::Vector(id) | Type::VectorRef(id) => Some(self.tables.ctx.vector_elem(id)),
                            Type::ArrayOf(id, _) => Some(self.tables.ctx.array_elem(id)),
                            Type::Slice(id) | Type::SliceMut(id) => Some(self.tables.ctx.slice_elem(id)),
                            _ => None,
                        });
                        elem.map(|ty| (tp, ty))
                    }
                    ParamPattern::VecRef(tp) => {
                        let elem = self.borrow_place_type(base_ty, fields).and_then(|place_ty| match place_ty {
                            Type::Vector(id) | Type::VectorRef(id) => Some(self.tables.ctx.vector_elem(id)),
                            Type::ArrayOf(id, _) => Some(self.tables.ctx.array_elem(id)),
                            Type::Slice(id) | Type::SliceMut(id) => Some(self.tables.ctx.slice_elem(id)),
                            _ => None,
                        });
                        elem.map(|ty| (tp, ty))
                    }
                    ParamPattern::Borrow(tp) | ParamPattern::BorrowMut(tp) => {
                        self.resolve_borrow_place_type(base_ty, fields, elem_index.is_some()).map(|place_ty| {
                            let target = match place_ty {
                                Type::StructRef(sid) | Type::StructMut(sid) => Type::Struct(sid),
                                Type::VectorRef(id) => Type::Vector(id),
                                other => other,
                            };
                            (tp, target)
                        })
                    }
                    ParamPattern::Composite { tp, gid } => {
                        self.borrow_place_type(base_ty, fields)
                            .and_then(|place_ty| self.composite_origin_type(place_ty, gid))
                            .map(|inner| (tp, inner))
                    }
                    _ => None,
                };
                if let Some((tp, ty)) = candidate && inferred[tp].is_none() {
                    inferred[tp] = Some(ty);
                }
                continue;
            }

            // A bare generic enum variant has no type of its own; the
            // instantiated parameter type supplies it after inference, in
            // `lower_value_arguments_with` (`fixed(Option::None)`). Leaving it
            // prelowered here would report the missing annotation before the
            // parameter type is known.
            if is_bare_generic_variant(argument, &self.tables.generics.names) {
                continue;
            }

            let (mut expr, mut ty) = self.lower_scalar_body_expression(argument, slots)?;
            match pattern {
                ParamPattern::Value(tp) => {
                    let callable_req = def.bounds[tp].iter().find_map(|b| match b {
                        Bound::Callable(kind, sig) => Some((*kind, *sig)),
                        _ => None,
                    });
                    if let Some((req_kind, req_sig)) = callable_req {
                        let cid = match (&expr, ty) {
                            (Expr::ClosureLit(cid), _) => Some(*cid),
                            (_, Type::Closure(cid)) => Some(cid),
                            _ => None,
                        };
                        if let Some(cid) = cid {
                            if req_kind == CallableKind::FnOnce {
                                self.tables.generics.closures[cid].kind = CallableKind::FnOnce;
                                self.tables.generics.closures[cid].env = None;
                            }
                            let (struct_lit, env_info) = self.materialize_closure_struct_lit(
                                cid,
                                None,
                                argument.range.start,
                            )?;
                            if env_info.sig != req_sig || !env_info.kind.satisfies(req_kind) {
                                return Err(self.error_at(
                                    argument.range.start,
                                    &format!("closure does not satisfy '{}({})' constraint", req_kind.name(), name),
                                ).with_code("E0501"));
                            }
                            if req_kind == CallableKind::FnOnce {
                                self.tables.structs[env_info.env_sid].is_copy = false;
                            }
                            expr = struct_lit;
                            ty = Type::Struct(env_info.env_sid);
                        }
                    }
                    if inferred[tp].is_none() {
                        inferred[tp] = Some(ty);
                    }
                }
                ParamPattern::Borrow(tp) => {
                    let target = match ty {
                        Type::String | Type::StrView => Type::String,
                        Type::StructRef(sid) | Type::StructMut(sid) | Type::Struct(sid) => Type::Struct(sid),
                        Type::VectorRef(id) | Type::Vector(id) => Type::Vector(id),
                        other => other,
                    };
                    if inferred[tp].is_none() {
                        inferred[tp] = Some(target);
                    }
                }
                ParamPattern::BorrowMut(tp) => {
                    let target = match ty {
                        Type::StructMut(sid) | Type::Struct(sid) => Type::Struct(sid),
                        other => other,
                    };
                    if inferred[tp].is_none() {
                        inferred[tp] = Some(target);
                    }
                }
                ParamPattern::Slice(tp) => {
                    if let Type::Slice(id) = ty && inferred[tp].is_none() {
                        inferred[tp] = Some(self.tables.ctx.slice_elem(id));
                    }
                }
                ParamPattern::Vec(tp) => {
                    if let Type::Vector(id) = ty && inferred[tp].is_none() {
                        inferred[tp] = Some(self.tables.ctx.vector_elem(id));
                    }
                }
                ParamPattern::Composite { tp, gid } => {
                    if let Some(inner) = self.composite_origin_type(ty, gid) && inferred[tp].is_none() {
                        inferred[tp] = Some(inner);
                    }
                }
                ParamPattern::SliceMut(_) | ParamPattern::VecRef(_) | ParamPattern::MapRef { .. } | ParamPattern::Fixed => {}
            }
            prelowered[index] = Some((expr, ty));
        }

        if inferred.iter().any(Option::is_none) {
            return Ok(None);
        }
        let type_args: Vec<Type> = inferred.into_iter().map(Option::unwrap).collect();
        let (inst_id, inst_params, inst_ret) = self.instantiate_fn(gid, type_args, call_start)?;
        let final_args = self.lower_value_arguments_with(name, arguments, &inst_params, slots, prelowered)?;
        Ok(Some((self.call_at(call_end, inst_id, final_args, inst_ret), inst_ret)))
    }

    /// A local annotation names the type parameter of a bare generic call
    /// whose arguments cannot determine it: `let x: i64 = make();` becomes
    /// `make[i64]()`. Only a single-parameter generic whose declared return
    /// type is exactly that parameter is eligible, and only when no argument
    /// position would have inferred it anyway (those calls take the normal
    /// inference path). Any other shape returns `None` and leaves the call to
    /// the ordinary "write its type arguments" diagnostic.
    pub(in crate::frontend) fn lower_annotation_generic_call(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        annotation: Type,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Call { callee, arguments, .. } = &expression.kind else { return Ok(None) };
        let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind else { return Ok(None) };
        if self.tables.functions.get(name.as_str()).is_some() { return Ok(None) }
        let Some(&gid) = self.tables.generics.fn_names.get(name.as_str()) else { return Ok(None) };
        let def = self.tables.generics.fn_defs[gid].clone();
        let Some(bindings) = def.bindings.as_ref() else { return Ok(None) };
        if def.params.len() != 1 { return Ok(None) }
        let Some(returns) = def.returns.clone() else { return Ok(None) };
        let Some(type_arg) = self.annotation_type_arg(&def.source[returns], &def.params[0], annotation) else {
            return Ok(None);
        };
        let patterns: Vec<ParamPattern> = bindings.iter()
            .map(|binding| classify_generic_param_pattern(&def.source[binding.ty.clone()], &def.params, &self.tables.generics.struct_names, &self.tables.generics.names))
            .collect();
        if patterns.iter().any(|pattern| pattern.covers(0)) { return Ok(None) }
        self.seek_scalar_offset(expression.range.start);
        let Ok((inst_id, inst_params, inst_ret)) = self.instantiate_fn(gid, vec![type_arg], expression.range.start) else {
            return Ok(None);
        };
        if inst_ret != annotation { return Ok(None) }
        let args = self.lower_value_arguments_with(name, arguments, &inst_params, slots, vec![None; arguments.len()])?;
        Ok(Some((self.call_at(expression.range.end, inst_id, args, inst_ret), inst_ret)))
    }

    /// Recover the single type argument from a local annotation. `T` maps to
    /// the annotation itself; `vec[T]` / `Option[T]` / `Name[T]` map to the
    /// element, the Ok/Some payload, or the instantiation origin of that
    /// annotation. Anything else (two parameter lists, a fixed return type)
    /// leaves the call on the explicit-type-argument path.
    pub(super) fn annotation_type_arg(&self, spelling: &str, param: &str, annotation: Type) -> Option<Type> {
        let spelling = spelling.trim();
        if spelling == param { return Some(annotation) }
        if !spelling.ends_with(']') { return None }
        let open = spelling.find('[')?;
        if spelling[open + 1..spelling.len() - 1].trim() != param { return None }
        let name = spelling[..open].trim().trim_start_matches('&');
        match name {
            "vec" | "Vec" => match annotation {
                Type::Vector(id) | Type::VectorRef(id) => Some(self.tables.ctx.vector_elem(id)),
                _ => None,
            },
            "Option" => match annotation {
                Type::Enum(_, eid) => self.tables.enums.get(eid)?.variants.first()?.1.first().copied(),
                _ => None,
            },
            _ => match annotation {
                Type::Enum(_, eid) => {
                    let (_, args) = self.tables.generics.enum_origin.get(&eid)?;
                    (args.len() == 1).then_some(args[0])
                }
                Type::Struct(sid) => {
                    let (_, args) = self.tables.generics.struct_origin.get(&sid)?;
                    (args.len() == 1).then_some(args[0])
                }
                _ => None,
            },
        }
    }

    /// The type argument that produced a composite argument's concrete
    /// layout: `Box[Point]` unifies `T` through the origin tables recorded
    /// at `instantiate_struct`/`instantiate_enum` (ADR-0187's method
    /// dispatch needs the same pair). A non-composite argument, a different
    /// declaration, or a multi-parameter list leaves `T` uninferred here and
    /// the caller falls back to the explicit type-argument diagnostic.
    pub(super) fn composite_origin_type(&self, ty: Type, gid: usize) -> Option<Type> {
        let sid = match ty {
            Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) => sid,
            Type::Enum(_, eid) => {
                let (origin_gid, args) = self.tables.generics.enum_origin.get(&eid)?.clone();
                if origin_gid != gid || args.len() != 1 {
                    return None;
                }
                return Some(args[0]);
            }
            _ => return None,
        };
        let (origin_gid, args) = self.tables.generics.struct_origin.get(&sid)?.clone();
        if origin_gid != gid || args.len() != 1 {
            return None;
        }
        Some(args[0])
    }
}

#[derive(Clone, Copy)]
enum ParamPattern {
    Value(usize),
    Borrow(usize),
    BorrowMut(usize),
    Slice(usize),
    SliceMut(usize),
    Vec(usize),
    /// `&vec[T]` / `&mut vec[T]`: `T` is the borrowed vector's element.
    VecRef(usize),
    /// `&map[K, V]`: the borrowed map carries both type parameters.
    MapRef { key: usize, value: usize },
    /// `Name[T]` / `&Name[T]` with `Name` a generic declaration: `T` is
    /// inferred through the instantiation origin of the argument's concrete
    /// type (`box_get(&b)` sees `Box[Point]` and unifies `T = Point`).
    Composite { tp: usize, gid: usize },
    Fixed,
}

impl ParamPattern {
    /// Whether this parameter position names type parameter `tp`. A borrowed
    /// map names two.
    fn covers(self, tp: usize) -> bool {
        match self {
            Self::Value(p)
            | Self::Borrow(p)
            | Self::BorrowMut(p)
            | Self::Slice(p)
            | Self::SliceMut(p)
            | Self::Vec(p)
            | Self::VecRef(p)
            | Self::Composite { tp: p, .. } => p == tp,
            Self::MapRef { key, value } => key == tp || value == tp,
            Self::Fixed => false,
        }
    }
}

/// Whether the expression is a bare generic-enum variant (`Option::None`,
/// `Result::Ok(..)`) whose type arguments come from its expected type. An
/// explicit instantiation (`Option[i64]::None`) is not one: its base is not a
/// bare identifier and it lowers normally.
fn is_bare_generic_variant(
    expression: &ae_syntax::expression::Expression,
    generic_names: &HashMap<String, usize>,
) -> bool {
    use ae_syntax::expression::ExpressionKind;
    let callee = match &expression.kind {
        ExpressionKind::Qualified { .. } => expression,
        ExpressionKind::Call { callee, .. } => callee,
        _ => return false,
    };
    let ExpressionKind::Qualified { base, .. } = &callee.kind else { return false };
    let ExpressionKind::Atom(Kind::Ident(base_name)) = &base.kind else { return false };
    generic_names.contains_key(base_name)
}

fn classify_generic_param_pattern(
    raw: &str,
    params: &[String],
    struct_names: &HashMap<String, usize>,
    enum_names: &HashMap<String, usize>,
) -> ParamPattern {
    let raw = raw.trim();
    if let Some(tp) = params.iter().position(|p| p == raw) {
        return ParamPattern::Value(tp);
    }
    if let Some(inner) = raw.strip_prefix("&mut ").map(str::trim) {
        if let Some(elem) = inner.strip_prefix('[').and_then(|s| s.strip_suffix(']')).map(str::trim) {
            if let Some(tp) = params.iter().position(|p| p == elem) {
                return ParamPattern::SliceMut(tp);
            }
            return ParamPattern::Fixed;
        }
        if let Some(tp) = params.iter().position(|p| p == inner) {
            return ParamPattern::BorrowMut(tp);
        }
        // `&mut Map[K, V]` carries the same type information as the shared
        // borrow; only the later borrow check differs.
        if let Some(pattern) = map_ref_pattern(inner, params) {
            return pattern;
        }
        if let Some(pattern) = composite_param_pattern(inner, params, struct_names, enum_names) {
            return pattern;
        }
        return ParamPattern::Fixed;
    }
    if let Some(inner) = raw.strip_prefix('&').map(str::trim) {
        if let Some(elem) = inner.strip_prefix('[').and_then(|s| s.strip_suffix(']')).map(str::trim) {
            if let Some(tp) = params.iter().position(|p| p == elem) {
                return ParamPattern::Slice(tp);
            }
            return ParamPattern::Fixed;
        }
        if let Some(tp) = params.iter().position(|p| p == inner) {
            return ParamPattern::Borrow(tp);
        }
        if let Some(pattern) = vec_ref_pattern(inner, params) {
            return pattern;
        }
        if let Some(pattern) = map_ref_pattern(inner, params) {
            return pattern;
        }
        if let Some(pattern) = composite_param_pattern(inner, params, struct_names, enum_names) {
            return pattern;
        }
        return ParamPattern::Fixed;
    }
    if let Some((ContainerFamily::Vector, elem)) = container_spelling(raw)
        && let Some(tp) = params.iter().position(|p| p == elem)
    {
        return ParamPattern::Vec(tp);
    }
    composite_param_pattern(raw, params, struct_names, enum_names).unwrap_or(ParamPattern::Fixed)
}

/// `&vec[T]` / `&Vec[T]`: the element names one of the function's parameters.
fn vec_ref_pattern(inner: &str, params: &[String]) -> Option<ParamPattern> {
    match container_spelling(inner)? {
        (ContainerFamily::Vector, elem) => {
            params.iter().position(|p| p == elem).map(ParamPattern::VecRef)
        }
        _ => None,
    }
}

/// `&map[K, V]` / `&Map[K, V]`: both halves must name the function's own
/// parameters.
fn map_ref_pattern(inner: &str, params: &[String]) -> Option<ParamPattern> {
    match container_spelling(inner)? {
        (ContainerFamily::Map, pair) => {
            let (key_name, value_name) = pair.split_once(',')?;
            let key = params.iter().position(|p| p == key_name.trim())?;
            let value = params.iter().position(|p| p == value_name.trim())?;
            Some(ParamPattern::MapRef { key, value })
        }
        _ => None,
    }
}

/// The `Name[T]` composite spelling: `Name` must be a generic declaration and
/// the bracket must name exactly one of the function's own parameters. Two
/// argument lists (`Result[T, E]`) and concrete composites stay `Fixed`.
fn composite_param_pattern(
    raw: &str,
    params: &[String],
    struct_names: &HashMap<String, usize>,
    enum_names: &HashMap<String, usize>,
) -> Option<ParamPattern> {
    let (name, inner) = raw.split_once('[')?;
    let inner = inner.strip_suffix(']')?.trim();
    let tp = params.iter().position(|p| p == inner)?;
    let gid = *struct_names.get(name.trim()).or_else(|| enum_names.get(name.trim()))?;
    Some(ParamPattern::Composite { tp, gid })
}
