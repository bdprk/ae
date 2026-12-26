//! Generic type parameters, specialization keys, and enum/struct instantiation.

use super::*;

pub(in crate::frontend) fn specialization_key(gid: usize, arguments: &[Type], ctx: &CompileContext) -> String {
    format!("{gid}:{}", arguments.iter().map(|ty| ty.name(ctx)).collect::<Vec<_>>().join(","))
}

/// P2.4: every preset result family is a `Result[payload, string]`
/// instantiation of the prelude generic. Seeding the specialization cache
/// makes a program's own `Result[...]` spelling resolve to the preset layout —
/// one type, one C id — while the family name stays usable as a pattern alias.
/// `WriteResult` shares the `IntResult` instantiation (identical payloads) and
/// has no id of its own.
pub(in crate::frontend) fn seed_preset_result_instantiations(generics: &mut Generics, enum_names: &HashMap<String, usize>, ctx: &CompileContext) {
    let Some(&gid) = generics.names.get("Result") else { return };
    for (alias, args) in prelude_result_families() {
        let Some(&eid) = enum_names.get(alias) else { continue };
        generics.done.insert(specialization_key(gid, &args, ctx), eid);
        generics.enum_origin.insert(eid, (gid, args.to_vec()));
    }
}

impl Parser<'_> {
    // `[T, U]` after a declaration name; empty for a plain definition. Single
    // uppercase letters keep a parameter from being mistaken for a real type.
    // `[T, U]` or `[T: Add + Ord, U: Copy]`. Constraints are parsed here for
    // every generic declaration, but only generic functions may use them.
    #[allow(clippy::type_complexity)]
    pub(in crate::frontend) fn type_params_with_bounds(&mut self) -> Result<Vec<(String, Vec<Bound>, Vec<usize>)>, ae_span::Diagnostic> {
        use ae_syntax::declaration::{type_bound_tokens, validate_type_parameter, MAX_TYPE_PARAMETERS};

        let mut params: Vec<(String, Vec<Bound>, Vec<usize>)> = Vec::new();
        if *self.current() != Kind::LBracket { return Ok(params); }
        self.cursor.pos += 1;
        loop {
            if params.len() >= MAX_TYPE_PARAMETERS { return Err(self.fail("type parameter limit exceeded (8)")); }
            let param = self.identifier()?;
            validate_type_parameter(&param, params.iter().map(|(name, _, _)| name.as_str()))
                .map_err(|message| self.fail(&message))?;
            let mut bounds = Vec::new();
            let mut traits = Vec::new();
            if *self.current() == Kind::Colon {
                self.cursor.pos += 1;
                let tokens = Rc::clone(&self.cursor.tokens);
                for (index, token) in type_bound_tokens(&tokens, self.cursor.pos) {
                    self.cursor.pos = index;
                    let at = token.offset;
                    let label = self.identifier()?;
                    let bound = match label.as_str() {
                        "Add" => Some(Bound::Add), "Eq" => Some(Bound::Eq),
                        "Ord" => Some(Bound::Ord), "Copy" => Some(Bound::Copy),
                        "Fn" | "FnMut" | "FnOnce" if *self.current() == Kind::LParen => {
                            let kind = match label.as_str() {
                                "Fn" => CallableKind::Fn,
                                "FnMut" => CallableKind::FnMut,
                                _ => CallableKind::FnOnce,
                            };
                            let sig = self.parse_callable_sig()?;
                            Some(Bound::Callable(kind, sig))
                        }
                        _ => None,
                    };
                    match bound {
                        Some(bound) => {
                            if bounds.contains(&bound) { return Err(self.fail(&format!("duplicate constraint '{label}'"))); }
                            bounds.push(bound);
                        }
                        None => {
                            // A user-declared trait. Traits are collected
                            // before anything else in the file and imports
                            // load first, so the name is either here or
                            // nowhere; a private one from another file is
                            // rejected like a private function would be.
                            let tid = *self.tables.generics.trait_names.get(&label).ok_or_else(|| {
                                self.error_at(at, "unknown constraint; allowed: Add, Eq, Ord, Copy, or a trait declared in this program")
                            })?;
                            let trait_file = self.tables.generics.traits[tid].file.clone();
                            if trait_file != self.cursor.file {
                                self.require_public("trait", &label, &trait_file, self.tables.generics.traits[tid].public).map_err(|e| self.error_at(at, &e.to_string()))?;
                            }
                            if traits.contains(&tid) { return Err(self.fail(&format!("duplicate constraint '{label}'"))); }
                            traits.push(tid);
                        }
                    }
                }
            }
            params.push((param, bounds, traits));
            if *self.current() != Kind::Comma { break; }
            self.cursor.pos += 1;
        }
        self.take(Kind::RBracket)?;
        Ok(params)
    }

    pub(in crate::frontend) fn type_params(&mut self) -> Result<Vec<String>, ae_span::Diagnostic> {
        let params = self.type_params_with_bounds()?;
        if params.iter().any(|(_, bounds, traits)| !bounds.is_empty() || !traits.is_empty()) {
            return Err(self.fail("constraints are only supported on generic functions"));
        }
        Ok(params.into_iter().map(|(name, _, _)| name).collect())
    }

    pub(in crate::frontend) fn variant_payload(&mut self, params: &[String]) -> Result<Payload, ae_span::Diagnostic> {
        if let Kind::Ident(name) = self.current()
            && let Some(index) = params.iter().position(|p| p == name) {
                self.cursor.pos += 1;
                return Ok(Payload::Param(index));
            }
        if let Kind::Ident(name) = self.current()
            && matches!(name.as_str(), "vec" | "Vec")
            && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                self.cursor.pos += 2;
                let element = self.payload_argument(params)?;
                self.take(Kind::RBracket)?;
                return Ok(match element {
                    Payload::Concrete(ty) => {
                        let id = self.tables.ctx.intern_vector_elem(ty);
                        Payload::Concrete(Type::Vector(id))
                    }
                    other => Payload::Vector(Box::new(other)),
                });
            }
        if let Kind::Ident(name) = self.current()
            && matches!(name.as_str(), "map" | "Map")
            && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                self.cursor.pos += 2;
                let key = self.payload_argument(params)?;
                self.take(Kind::Comma)?;
                let value = self.payload_argument(params)?;
                self.take(Kind::RBracket)?;
                return Ok(Payload::Map(Box::new(key), Box::new(value)));
            }
        // A raw pointer payload is not a supported layout yet: the union slot
        // and the pattern-binding path do not agree on the pointer type, and a
        // program that spells one would reach an internal failure. Reject it
        // with an actionable message; a recursive enum uses `Box[T]` today.
        if *self.current() == Kind::Star {
            return Err(self.fail("enum variant payloads do not support raw pointers yet; use Box[T] or an owned type").with_code("E0402"));
        }
        let fty = self.named_type()?;
        // Payloads may carry scalars, strings, vectors, function pointers,
        // raw pointers, previously declared enums, and (S4.2/B5) a direct
        // owned struct. Struct payloads stay flat: a payload names a complete
        // type, not a recursive layout; a self-containing cycle spells through
        // a pointer (the form above).
        if !matches!(fty, Type::Int(_) | Type::Bool | Type::Float(_) | Type::Char | Type::String | Type::Vector(_) | Type::Fn(_) | Type::Enum(..) | Type::Struct(_) | Type::Ptr(_) | Type::PtrMut(_)) {
            return Err(self.fail("enum variant payloads must be i64, bool, f64, string, vec, vec[string], enum, struct, *const T, *mut T, or a type parameter"));
        }
        Ok(Payload::Concrete(fty))
    }

    // One C layout per (declaration, argument) pair, generated on first use. The
    // budget bounds code growth for a program that instantiates endlessly.
    pub(in crate::frontend) fn instantiate_enum(&mut self, gid: usize, args: Vec<Type>, offset: usize) -> Result<usize, ae_span::Diagnostic> {
        let def = self.tables.generics.defs[gid].clone();
        if args.len() != def.params.len() {
            return Err(self.error_at(offset, &format!("'{}' takes {} type argument(s), found {}", def.name, def.params.len(), args.len())));
        }
        let key = specialization_key(gid, &args, self.tables.ctx);
        if let Some(&eid) = self.tables.generics.done.get(&key) { return Ok(eid); }
        let display = self.instantiation_display(&def.name, &args);
        if self.tables.generics.instantiation_trace.iter().any(|(kind, active, _)| *kind == "enum" && *active == key) {
            return Err(self.error_at(offset, &format!("'{}' is already being instantiated with these type arguments; the expansion would never finish (instantiated: {})",
                def.name, self.instantiation_trace(&display))));
        }
        let active_layouts = self.tables.generics.instantiation_trace.iter().filter(|(kind, _, _)| *kind == "enum").count();
        if self.tables.enums.len() + active_layouts >= MAX_ENUM_TYPES {
            return Err(self.error_at(offset, &format!("generic instantiation budget exceeded ({MAX_ENUM_TYPES} enum types) at '{}' (instantiated: {})",
                def.name, self.instantiation_trace(&display))));
        }
        self.tables.generics.instantiation_trace.push(("enum", key.clone(), display));
        let variants = (|| {
            let mut variants: Vec<(String, Vec<Type>)> = Vec::new();
            for (vname, fields) in def.variants.iter() {
                let mut types = Vec::new();
                for p in fields.iter() {
                    types.push(self.resolve_payload(p, &args, offset)?);
                }
                variants.push((vname.clone(), types));
            }
            Ok(variants)
        })();
        self.tables.generics.instantiation_trace.pop();
        let variants = variants?;
        if def.is_copy {
            for (vname, fields) in &variants {
                for &ty in fields {
                    if !is_copy_type(ty, self.tables.structs, self.tables.enums) {
                        return Err(self.error_at(offset, &format!(
                            "cannot derive Copy for enum '{}': variant '{}' payload of type {} is not Copy",
                            def.name, vname, ty.name(self.tables.ctx),
                        )).with_code("E0302"));
                    }
                }
            }
        }
        // The prelude Option/Result are Copy when every instantiated payload
        // is Copy: `Option[i64]` and `Result[i64, i64]` copy, while
        // `Option[string]` and `Result[i64, string]` keep ownership.
        let prelude_copy = matches!(def.name.as_str(), "Option" | "Result")
            && variants.iter().all(|(_, fields)| {
                fields.iter().all(|ty| is_copy_type(*ty, self.tables.structs, self.tables.enums))
            });
        let is_copy = def.is_copy || prelude_copy;
        let display = format!("{}[{}]", def.name, args.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(", "));
        let interned: &'static str = Box::leak(display.into_boxed_str());
        let eid = self.tables.enums.len();
        self.tables.enums.push(EnumDef { name: interned, variants, file: def.file, public: def.public, pattern: def.name, aliases: Vec::new(), is_copy });
        self.tables.generics.done.insert(key, eid);
        // Method calls on the instantiation resolve through its generic impl
        // block (same machinery as generic structs, ADR-0187/0196).
        self.tables.generics.enum_origin.insert(eid, (gid, args));
        Ok(eid)
    }

    /// Look up an existing specialization without allocating layouts or
    /// changing the token cursor during speculative lowering.
    pub(in crate::frontend) fn cached_enum_specialization(&self, name: &str, ranges: &[std::ops::Range<usize>]) -> Option<usize> {
        let &gid = self.tables.generics.names.get(name)?;
        let arguments = self.shared_specialization_types(ranges)?;
        self.tables.generics.done.get(&specialization_key(gid, &arguments, self.tables.ctx)).copied()
    }

    pub(in crate::frontend) fn cached_struct_specialization(&self, name: &str, ranges: &[std::ops::Range<usize>]) -> Option<usize> {
        let &gid = self.tables.generics.struct_names.get(name)?;
        let arguments = self.shared_specialization_types(ranges)?;
        self.tables.generics.struct_done.get(&specialization_key(gid, &arguments, self.tables.ctx)).copied()
    }

    pub(in crate::frontend) fn shared_specialization_types(&self, ranges: &[std::ops::Range<usize>]) -> Option<Vec<Type>> {
        ranges.iter().map(|range| {
            let start = self.cursor.tokens.partition_point(|token| token.offset < range.start);
            let end = self.cursor.tokens.partition_point(|token| token.offset < range.end);
            match self.cursor.tokens.get(start..end)? {
                [Token { kind: Kind::Ident(name), .. }] => {
                    let ty = self.sig.subst.get(name).copied().or_else(|| match name.as_str() {
                        "string" => Some(Type::String),
                        "vec" | "Vec" => Some(Type::Vector(PRELUDE_I64_VEC_ELEM_ID)),
                        _ => scalar_type(name),
                    })?;
                    matches!(ty, Type::Int(_) | Type::Bool | Type::Float(_) | Type::Char | Type::String | Type::Vector(_)).then_some(ty)
                }
                // `()` as a type argument: the unit payload of `Result[(), string]`.
                [Token { kind: Kind::LParen, .. }, Token { kind: Kind::RParen, .. }] => Some(Type::Unit),
                [Token { kind: Kind::Ident(name), .. }, Token { kind: Kind::LBracket, .. },
                 Token { kind: Kind::Ident(element), .. }, Token { kind: Kind::RBracket, .. }]
                    if (name == "vec" || name == "Vec") && !self.sig.subst.contains_key(name) => match element.as_str() {
                        "string" => Some(Type::Vector(PRELUDE_STR_VEC_ELEM_ID)),
                        "f64" => Some(Type::Vector(PRELUDE_F64_VEC_ELEM_ID)),
                        _ => None,
                    },
                _ => None,
            }
        }).collect()
    }

    /// A wider reader than `shared_specialization_types` for the *field walk*:
    /// a generic instance may spell a struct or a nested generic instance as a
    /// type argument (`Pair[string, Pair[string, string]]`), and the walk only
    /// needs the spelling to type one field. No layout is instantiated, so
    /// this stays stateless.
    pub(in crate::frontend) fn loose_shape_arguments(&self, ranges: &[std::ops::Range<usize>]) -> Option<Vec<ShapeArg>> {
        ranges.iter().map(|range| {
            let start = self.cursor.tokens.partition_point(|token| token.offset < range.start);
            let end = self.cursor.tokens.partition_point(|token| token.offset < range.end);
            self.shape_argument(start, end)
        }).collect()
    }

    fn shape_argument(&self, start: usize, end: usize) -> Option<ShapeArg> {
        if start >= end { return None }
        match &self.cursor.tokens.get(start)?.kind {
            Kind::Ident(name) if end == start + 1 => self.shape_value(name),
            Kind::Ident(name) => {
                if self.cursor.tokens.get(start + 1)?.kind != Kind::LBracket
                    || self.cursor.tokens.get(end - 1)?.kind != Kind::RBracket
                {
                    return None;
                }
                let inner = &self.cursor.tokens[start + 2..end - 1];
                let mut arguments = Vec::new();
                let mut piece_start = start + 2;
                let mut depth = 0usize;
                for (index, token) in inner.iter().enumerate() {
                    let index = start + 2 + index;
                    match token.kind {
                        Kind::LBracket => depth += 1,
                        Kind::RBracket => depth = depth.saturating_sub(1),
                        Kind::Comma if depth == 0 => {
                            arguments.push(self.shape_argument(piece_start, index)?);
                            piece_start = index + 1;
                        }
                        _ => {}
                    }
                }
                arguments.push(self.shape_argument(piece_start, end - 1)?);
                if (name == "vec" || name == "Vec") && arguments.len() == 1 {
                    return match arguments.as_slice() {
                        [ShapeArg::Value(Type::String)] => Some(ShapeArg::Value(Type::Vector(PRELUDE_STR_VEC_ELEM_ID))),
                        [ShapeArg::Value(Type::Float(FloatTy::F64))] => Some(ShapeArg::Value(Type::Vector(PRELUDE_F64_VEC_ELEM_ID))),
                        [ShapeArg::Value(Type::Int(IntTy::I64))] => Some(ShapeArg::Value(Type::Vector(PRELUDE_I64_VEC_ELEM_ID))),
                        _ => None,
                    };
                }
                let gid = self.tables.generics.struct_names.get(name).copied()?;
                Some(ShapeArg::StructInstance { gid, args: arguments })
            }
            _ => None,
        }
    }

    fn shape_value(&self, name: &str) -> Option<ShapeArg> {
        if let Some(ty) = self.sig.subst.get(name) {
            return Some(ShapeArg::Value(*ty));
        }
        match name {
            "string" => Some(ShapeArg::Value(Type::String)),
            "vec" | "Vec" => Some(ShapeArg::Value(Type::Vector(PRELUDE_I64_VEC_ELEM_ID))),
            _ => scalar_type(name)
                .map(ShapeArg::Value)
                .or_else(|| self.tables.struct_names.get(name).copied().map(|sid| ShapeArg::Value(Type::Struct(sid))))
                .or_else(|| self.tables.enum_names.get(name).copied().map(|id| ShapeArg::Value(Type::Enum(self.tables.enums[id].name, id)))),
        }
    }

    // A concrete type argument. A struct is an owned payload too
    // (`Option[Box[Node]]`); the instantiation trace bounds recursive shapes.
    pub(in crate::frontend) fn type_argument(&mut self) -> Result<Type, ae_span::Diagnostic> {
        let ty = self.named_type()?;
        if !matches!(ty, Type::Int(_) | Type::Bool | Type::Float(_) | Type::Char | Type::Unit | Type::String | Type::Vector(_) | Type::Fn(_) | Type::Enum(..) | Type::Struct(_)) {
            return Err(self.fail("type arguments must be a scalar, string, vec, fn(...), (), enum, or struct"));
        }
        Ok(ty)
    }

    // A field type in a generic declaration: a type parameter, a concrete
    // named type, or a *nested instantiation* whose arguments may themselves
    // be the declaration's parameters — `inner: Pair[string, V]` inside
    // `struct Boxed[V]` stays a shape until the outer declaration is
    // instantiated (M1.10).
    pub(in crate::frontend) fn field_type(&mut self, params: &[String]) -> Result<Payload, ae_span::Diagnostic> {
        if *self.current() == Kind::Star {
            // `*mut T` where T is the declaration's own type parameter: the
            // pointer interning defers to instantiation (P4.1 — a `Box[T]`
            // stores `*mut T`). Any other pointee re-parses as a concrete
            // pointer from the Star.
            let star = self.cursor.pos;
            self.cursor.pos += 1;
            let mutable = ae_syntax::declaration::pointer_mutability(
                &self.cursor.file, self.cursor.source, &self.cursor.tokens[self.cursor.pos],
            )?;
            self.cursor.pos += 1;
            if let Kind::Ident(name) = self.current()
                && let Some(index) = params.iter().position(|p| p == name)
            {
                self.cursor.pos += 1;
                return Ok(Payload::PointerParam { mutable, param: index });
            }
            self.cursor.pos = star;
            return Ok(Payload::Concrete(self.pointer_type()?));
        }
        if let Kind::Ident(name) = self.current() {
            if let Some(index) = params.iter().position(|p| p == name) {
                self.cursor.pos += 1;
                return Ok(Payload::Param(index));
            }
            // A generic declaration may store a `Vec[T]` field: keep the
            // element as a payload so the concrete vector type is interned
            // only when the outer struct is instantiated.
            if matches!(name.as_str(), "vec" | "Vec")
                && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                self.cursor.pos += 1; // the name
                self.cursor.pos += 1; // '['
                let element = self.payload_argument(params)?;
                self.take(Kind::RBracket)?;
                return Ok(match element {
                    Payload::Concrete(ty) => {
                        let id = self.tables.ctx.intern_vector_elem(ty);
                        Payload::Concrete(Type::Vector(id))
                    }
                    other => Payload::Vector(Box::new(other)),
                });
            }
            if matches!(name.as_str(), "map" | "Map")
                && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                self.cursor.pos += 2; // name + '['
                let key = self.payload_argument(params)?;
                self.take(Kind::Comma)?;
                let value = self.payload_argument(params)?;
                self.take(Kind::RBracket)?;
                return Ok(Payload::Map(Box::new(key), Box::new(value)));
            }
            let is_generic_struct = self.tables.generics.struct_names.contains_key(name.as_str());
            let is_generic_enum = self.tables.generics.names.contains_key(name.as_str());
            if (is_generic_struct || is_generic_enum)
                && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                let gid = if is_generic_struct { self.tables.generics.struct_names[name.as_str()] } else { self.tables.generics.names[name.as_str()] };
                self.cursor.pos += 1; // the name
                self.cursor.pos += 1; // '['
                let mut args = Vec::new();
                loop {
                    args.push(self.payload_argument(params)?);
                    if *self.current() != Kind::Comma { break; }
                    self.cursor.pos += 1;
                }
                self.take(Kind::RBracket)?;
                let index = self.tables.generics.nested_shapes.len();
                self.tables.generics.nested_shapes.push(NestedShape { gid, is_struct: is_generic_struct, args });
                return Ok(Payload::Nested(index));
            }
        }
        Ok(Payload::Concrete(self.named_type()?))
    }

    // One argument inside a nested instantiation: the enclosing declaration's
    // parameter, another nested instantiation, or a concrete named type.
    fn payload_argument(&mut self, params: &[String]) -> Result<Payload, ae_span::Diagnostic> {
        if let Kind::Ident(name) = self.current() {
            if let Some(index) = params.iter().position(|p| p == name) {
                self.cursor.pos += 1;
                return Ok(Payload::Param(index));
            }
            if matches!(name.as_str(), "vec" | "Vec")
                && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                self.cursor.pos += 2;
                let element = self.payload_argument(params)?;
                self.take(Kind::RBracket)?;
                return Ok(match element {
                    Payload::Concrete(ty) => {
                        let id = self.tables.ctx.intern_vector_elem(ty);
                        Payload::Concrete(Type::Vector(id))
                    }
                    other => Payload::Vector(Box::new(other)),
                });
            }
            if matches!(name.as_str(), "map" | "Map")
                && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                self.cursor.pos += 2;
                let key = self.payload_argument(params)?;
                self.take(Kind::Comma)?;
                let value = self.payload_argument(params)?;
                self.take(Kind::RBracket)?;
                return Ok(Payload::Map(Box::new(key), Box::new(value)));
            }
            let is_generic_struct = self.tables.generics.struct_names.contains_key(name.as_str());
            let is_generic_enum = self.tables.generics.names.contains_key(name.as_str());
            if (is_generic_struct || is_generic_enum)
                && self.cursor.tokens.get(self.cursor.pos + 1).map(|t| &t.kind) == Some(&Kind::LBracket) {
                return self.field_type(params);
            }
        }
        Ok(Payload::Concrete(self.named_type()?))
    }

    // Resolve one payload against an argument list, instantiating nested
    // shapes recursively. Shared by struct fields, enum payloads, and the
    // nested-shape resolver itself.
    pub(in crate::frontend) fn resolve_payload(&mut self, payload: &Payload, args: &[Type], offset: usize) -> Result<Type, ae_span::Diagnostic> {
        match payload {
            Payload::Concrete(ty) => Ok(*ty),
            Payload::Param(index) => Ok(args[*index]),
            Payload::PointerParam { mutable, param } => {
                let id = self.tables.ctx.intern_pointee(args[*param]);
                Ok(if *mutable { Type::PtrMut(id) } else { Type::Ptr(id) })
            }
            Payload::Vector(element) => {
                let element = self.resolve_payload(element, args, offset)?;
                Ok(Type::Vector(self.tables.ctx.intern_vector_elem(element)))
            }
            Payload::Map(key, value) => {
                let key = self.resolve_payload(key, args, offset)?;
                let value = self.resolve_payload(value, args, offset)?;
                if !matches!(key, Type::String | Type::Int(crate::frontend::IntTy::I64)) {
                    return Err(self.error_at(offset, "map keys must be string or i64"));
                }
                if !crate::frontend::types::map_pair_supported(key, value) {
                    return Err(self.error_at(offset, "map values must be a Copy scalar, string, Vec[T], a struct, a map, or an enum"));
                }
                if let Type::Vector(elem) = value {
                    let inner = self.tables.ctx.vector_elem(elem);
                    if !super::map_vector_elem_ok(inner, self.tables.ctx, self.tables.structs, self.tables.enums) {
                        return Err(self.error_at(offset, "map values must be a Copy scalar, string, Vec[T], a struct, a map, or an enum"));
                    }
                }
                if let Type::Struct(sid) = value
                    && !super::map_struct_value_ok(sid, self.tables.ctx, self.tables.structs, self.tables.enums)
                {
                    return Err(self.error_at(offset, "map values must be a Copy scalar, string, Vec[T], a struct, a map, or an enum"));
                }
                if let Type::MapOf(id) = value {
                    let (inner_key, inner_value) = self.tables.ctx.map_types(id);
                    if !crate::frontend::types::map_pair_supported(inner_key, inner_value) {
                        return Err(self.error_at(offset, "map values must be a Copy scalar, string, Vec[T], a struct, a map, or an enum"));
                    }
                }
                if let Type::Enum(_, eid) = value
                    && !super::map_enum_value_ok(eid, self.tables.ctx, self.tables.structs, self.tables.enums)
                {
                    return Err(self.error_at(offset, "map values must be a Copy scalar, string, Vec[T], a struct, a map, or an enum"));
                }
                Ok(Type::MapOf(self.tables.ctx.intern_map_types(key, value)))
            }
            Payload::Nested(index) => {
                let shape = self.tables.generics.nested_shapes[*index].clone();
                let mut resolved = Vec::new();
                for arg in &shape.args {
                    resolved.push(self.resolve_payload(arg, args, offset)?);
                }
                if shape.is_struct {
                    let sid = self.instantiate_struct(shape.gid, resolved, offset)?;
                    Ok(Type::Struct(sid))
                } else {
                    let eid = self.instantiate_enum(shape.gid, resolved, offset)?;
                    Ok(Type::Enum(self.tables.enums[eid].name, eid))
                }
            }
        }
    }

    // One C layout per (declaration, argument) pair, generated on first use.
    pub(in crate::frontend) fn instantiate_struct(&mut self, gid: usize, args: Vec<Type>, offset: usize) -> Result<usize, ae_span::Diagnostic> {
        let def = self.tables.generics.struct_defs[gid].clone();
        if args.len() != def.params.len() {
            return Err(self.error_at(offset, &format!("'{}' takes {} type argument(s), found {}", def.name, def.params.len(), args.len())));
        }
        let key = specialization_key(gid, &args, self.tables.ctx);
        if let Some(&sid) = self.tables.generics.struct_done.get(&key) { return Ok(sid); }
        let display = self.instantiation_display(&def.name, &args);
        if self.tables.generics.instantiation_trace.iter().any(|(kind, active, _)| *kind == "struct" && *active == key) {
            return Err(self.error_at(offset, &format!("'{}' is already being instantiated with these type arguments; the expansion would never finish (instantiated: {})",
                def.name, self.instantiation_trace(&display))));
        }
        let active_layouts = self.tables.generics.instantiation_trace.iter().filter(|(kind, _, _)| *kind == "struct").count();
        let user_structs = self.tables.structs.len().saturating_sub(PRELUDE_STRUCT_COUNT);
        if user_structs + active_layouts >= MAX_STRUCT_TYPES {
            return Err(self.error_at(offset, &format!("generic instantiation budget exceeded ({MAX_STRUCT_TYPES} struct types) at '{}' (instantiated: {})",
                def.name, self.instantiation_trace(&display))));
        }
        self.tables.generics.instantiation_trace.push(("struct", key.clone(), display));
        let fields = (|| {
            let mut fields: Vec<(String, Type)> = Vec::new();
            for (fname, payload) in def.fields.iter() {
                let ty = self.resolve_payload(payload, &args, offset)?;
                fields.push((fname.clone(), ty));
            }
            Ok(fields)
        })();
        self.tables.generics.instantiation_trace.pop();
        let fields = fields?;
        if def.is_copy {
            for (fname, ty) in &fields {
                if !is_copy_type(*ty, self.tables.structs, self.tables.enums) {
                    return Err(self.error_at(offset, &format!(
                        "cannot derive Copy for struct '{}': field '{}' of type {} is not Copy",
                        def.name, fname, ty.name(self.tables.ctx),
                    )).with_code("E0302"));
                }
            }
            if self.tables.generics.generic_impls.get(&def.name).is_some_and(|imp| imp.methods.iter().any(|m| m.name == "drop")) {
                return Err(self.error_at(offset, &format!("cannot implement 'drop' for Copy struct '{}'", def.name)).with_code("E0302"));
            }
        }
        let display = format!("{}[{}]", def.name, args.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(", "));
        let sid = self.tables.structs.len();
        self.tables.structs.push(StructDef { name: display, fields, file: def.file, public: def.public, repr_c: false, is_copy: def.is_copy, drop_fn: None, drop_returns_unit: false });
        self.tables.generics.struct_done.insert(key, sid);
        // Remember which declaration and arguments produced this layout, so
        // method calls on the instantiation can resolve through its generic
        // impl block (ADR-0187).
        self.tables.generics.struct_origin.insert(sid, (gid, args.clone()));
        if self.tables.generics.generic_impls.get(&def.name).is_some_and(|imp| imp.methods.iter().any(|m| m.name == "drop")) {
            let drop_inst = self.instantiate_impl_method(&def.name, "drop", sid, gid, &args, offset)?;
            self.tables.structs[sid].drop_fn = Some(drop_inst.0);
            self.tables.structs[sid].drop_returns_unit = drop_inst.2 == Type::Unit;
        }
        Ok(sid)
    }
}
