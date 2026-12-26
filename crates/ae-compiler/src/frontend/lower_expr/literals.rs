use crate::frontend::*;
use crate::frontend::parser::SharedExpressionEffects;
use crate::frontend::route_marks::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_scalar_struct(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Struct { target, fields } = &expression.kind else {
            unreachable!("lower_scalar_struct is only called for its own expression variant")
        };
        Ok({
        // Validate in source order and emit in layout order.
        let sid = match &target.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => {
                if name == "Self" {
                    // `Self { .. }` inside a concrete impl body builds
                    // the impl target's struct layout.
                    match self.sig.impl_self {
                        Some(Type::Struct(sid)) => sid,
                        _ => return Err(self.fail("'Self' does not name a struct here; write the struct's name")),
                    }
                } else {
                    // A permissive scan can hand a construction whose
                    // name the registry does not hold (a mutant, or a
                    // name bound only as a value): the typed route
                    // reads it as a variable, so report the same.
                    match self.tables.struct_names.get(name) {
                        Some(&sid) => sid,
                        None if self.tables.generics.struct_names.contains_key(name) => {
                            let gid = self.tables.generics.struct_names[name];
                            let gdef = self.tables.generics.struct_defs[gid].clone();
                            let mut field_vals: Vec<Option<(Expr, Type)>> = vec![None; gdef.fields.len()];
                            let mut inferred: Vec<Option<Type>> = vec![None; gdef.params.len()];
                            let mut has_closure = false;
                            for field in fields {
                                let Some(pos) = gdef.fields.iter().position(|(fnm, _)| fnm == &field.name) else {
                                    return Err(self.error_at(field.name_range.start, &format!("struct '{}' has no field '{}'", gdef.name, field.name)));
                                };
                                if field_vals[pos].is_some() {
                                    return Err(self.error_at(field.name_range.start, &format!("duplicate field '{}' in '{}'", field.name, gdef.name)));
                                }
                                let (mut val, mut actual) = self.lower_scalar_body_expression(&field.value, slots)?;
                                if let Some(cid) = match (&val, actual) {
                                    (Expr::ClosureLit(cid), _) => Some(*cid),
                                    (_, Type::Closure(cid)) => Some(cid),
                                    _ => None,
                                } {
                                    has_closure = true;
                                    let (slit, env_info) = self.materialize_closure_struct_lit(cid, None, field.value.range.start)?;
                                    val = slit;
                                    actual = Type::Struct(env_info.env_sid);
                                } else if matches!(actual, Type::Struct(env_sid) if self.tables.generics.closure_envs.contains_key(&env_sid)) {
                                    has_closure = true;
                                }
                                if let Payload::Param(tp_idx) = gdef.fields[pos].1
                                    && inferred[tp_idx].is_none()
                                {
                                    inferred[tp_idx] = Some(actual);
                                }
                                field_vals[pos] = Some((val, actual));
                            }
                            if !has_closure {
                                return Err(self.error_at(target.range.start, &format!("'{name}' is a generic struct; write its type arguments, e.g. {name}[i64] {{ ... }}")));
                            }
                            let args: Vec<Type> = inferred.into_iter().collect::<Option<Vec<_>>>()
                                .ok_or_else(|| self.error_at(target.range.start, &format!("cannot infer type arguments for generic struct '{name}'")))?;
                            let sid = self.instantiate_struct(gid, args, target.range.start)?;
                            let mut values: Vec<Option<Expr>> = vec![None; self.tables.structs[sid].fields.len()];
                            for (pos, entry) in field_vals.into_iter().enumerate() {
                                if let Some((val, actual)) = entry {
                                    let expected = self.tables.structs[sid].fields[pos].1;
                                    self.check_field_value_type(&self.tables.structs[sid].fields[pos].0.clone(), expected, actual, None)?;
                                    if self.is_owned(actual)
                                        && let Expr::Variable(slot, ..) = &val
                                    {
                                        self.check_variable_move(*slot)?;
                                        self.legacy_borrow.moved.insert(*slot);
                                    }
                                    values[pos] = Some(val);
                                }
                            }
                            return self.finish_struct_literal(sid, target.range.start, values);
                        }
                        None => return Err(self.error_at(target.range.start, &format!("unknown variable '{name}'")).with_code("E0101")),
                    }
                }
            }
            // A generic instance (`Cell[T] { .. }`): the body was parsed
            // with `T` substituted, so the registry already holds the
            // concrete `StructDef` under the instance name.
            ExpressionKind::Specialization { base, arguments } => {
                let ExpressionKind::Atom(Kind::Ident(name)) = &base.kind else {
                    return Err(self.error_at(base.range.start, "a generic struct literal needs a named target"));
                };
                if let Some(sid) = self.cached_struct_specialization(name, arguments) {
                    sid
                } else {
                    // The typed route instantiates a generic struct
                    // literal on first sight; do the same here.
                    let &gid = self.tables.generics.struct_names.get(name)
                        .ok_or_else(|| self.fail(&format!("'{name}' is not a generic struct")))?;
                    // A struct literal may name structs (even nested
                    // generic instances) as type arguments, which the
                    // strict call-site reader rejects by design.
                    let args = if let Some(shapes) = self.loose_shape_arguments(arguments) {
                        shapes.iter().map(|shape| self.shape_type(shape, target.range.start))
                            .collect::<Option<Vec<_>>>()
                            .ok_or_else(|| self.error_at(target.range.start, &format!("cannot read the type arguments of '{name}'")))?
                    } else {
                        let mut parsed = Vec::with_capacity(arguments.len());
                        for arg in arguments {
                            self.seek_scalar_offset(arg.start);
                            parsed.push(self.named_type()?);
                        }
                        parsed
                    };
                    self.instantiate_struct(gid, args, target.range.start)?
                }
            }
            _ => return Err(self.error_at(target.range.start, "this construction form is not supported by the body route")),
        };
        if self.tables.structs[sid].file != self.cursor.file && !self.tables.structs[sid].public {
            let (name, file) = (self.tables.structs[sid].name.clone(), self.tables.structs[sid].file.clone());
            return Err(self.error_at(target.range.start, &format!("struct '{name}' is private to {file} (mark it 'pub' to export it)")));
        }
        let mut values: Vec<Option<Expr>> = (0..self.tables.structs[sid].fields.len()).map(|_| None).collect();
        for field in fields {
            let next = self.cursor.tokens.partition_point(|token| token.offset < field.name_range.end);
            let (slot, expected) = self.constructor_field(sid, &field.name, &values, Some(self.cursor.tokens[next].offset))?;
            // B2: an empty vector literal in a struct field takes its
            // element type from the declared field type.
            let (value, actual) = if let ExpressionKind::Vector(elements) = &field.value.kind
                && elements.is_empty()
                && let Type::Vector(_) = expected
            {
                self.seek_scalar_offset(field.value.range.start);
                let (line, column) = self.position();
                (Expr::VecLit(Vec::new(), expected, line, column), expected)
            } else if let Some(pair) = self.lower_expected_map_new(&field.value, expected)? {
                pair
            } else if let Some(pair) = self.lower_annotation_enum_construction(&field.value, expected, slots)? {
                // A bare prelude variant in a field (`P { y: Option::None }`)
                // takes its type arguments from the declared field type.
                self.seek_scalar_offset(field.value.range.end);
                pair
            } else {
                self.lower_scalar_body_expression(&field.value, slots)?
            };
            let (value, actual) = self.coerce_to_fn(value, actual, expected, &format!("field '{}'", field.name))?;
            self.check_field_value_type(&field.name, expected, actual, Some(&field.value.range))?;
            // An owned field value moves into the struct: the literal
            // owns it, so the source slot's Frees is trimmed (the same
            // rule the typed struct literal applies).
            if self.is_owned(actual)
                && let Expr::Variable(slot, ..) = &value {
                    self.seek_scalar_offset(field.value.range.end);
                    self.check_variable_move(*slot)?;
                    self.legacy_borrow.moved.insert(*slot);
                }
            values[slot] = Some(value);
        }
        self.finish_struct_literal(sid, target.range.start, values)?
        })
    }

    pub(in crate::frontend) fn lower_shared_enum_construction(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        // The shared variant lowering already answers generic instances
        // (`Option[i64]::Some`) and tracks argument effects; reuse it first.
        let mut nodes_left = 128;
        let mut effects = SharedExpressionEffects::default();
        if let Some((value, ty)) = self.lower_shared_variant(expression, arguments, 64, &mut nodes_left, &mut effects) {
            self.commit_shared_effects(effects);
            self.seek_scalar_offset(expression.range.end);
            return Ok(Some((value, ty)));
        }
        let ExpressionKind::Qualified { base, name: vname } = &expression.kind else {
            return Ok(None);
        };
        let eid = match &base.kind {
            ExpressionKind::Atom(Kind::Ident(enum_name)) => {
                if enum_name == "Self" {
                    match self.sig.impl_self {
                        Some(Type::Enum(_, eid)) => eid,
                        _ => return Ok(None),
                    }
                } else {
                    match self.tables.enum_names.get(enum_name) {
                        Some(&eid) => eid,
                        None => return Ok(None),
                    }
                }
            }
            // A generic instance (`Option[i64]::Some(..)`): the cached
            // instance answers first; otherwise instantiate it here, exactly
            // like the shared struct-literal arm. A shape the reader cannot
            // finish returns None and keeps the typed delegation.
            ExpressionKind::Specialization { base, arguments }
            | ExpressionKind::BracketedCallTarget { base, arguments } => {
                let ExpressionKind::Atom(Kind::Ident(name)) = &base.kind else {
                    return Ok(None);
                };
                if let Some(eid) = self.cached_enum_specialization(name, arguments) {
                    eid
                } else {
                    let Some(&gid) = self.tables.generics.names.get(name) else {
                        return Ok(None);
                    };
                    let args = if let Some(shapes) = self.loose_shape_arguments(arguments) {
                        let Some(args) = shapes.iter().map(|shape| self.shape_type(shape, base.range.start)).collect::<Option<Vec<_>>>() else {
                            return Ok(None);
                        };
                        args
                    } else {
                        let mut parsed = Vec::with_capacity(arguments.len());
                        for arg in arguments {
                            self.seek_scalar_offset(arg.start);
                            parsed.push(self.named_type()?);
                        }
                        parsed
                    };
                    // A generic enum's type argument names a payload-capable
                    // type. A struct argument (`Option[Box[Node]]`) is an owned
                    // payload too; the recursive-shape guard is the
                    // instantiation trace, not this list.
                    if let Some((index, _)) = args.iter().enumerate().find(|(_, ty)| !matches!(ty, Type::Int(_) | Type::Bool | Type::Float(FloatTy::F64) | Type::Char | Type::Unit | Type::String | Type::Vector(_) | Type::Fn(_) | Type::Enum(..) | Type::Struct(_))) {
                        return Err(self.error_at(arguments[index].start, "type arguments must be a scalar, string, vec, fn(...), (), enum, or struct"));
                    }
                    self.instantiate_enum(gid, args, base.range.start)?
                }
            }
            _ => return Ok(None),
        };
        let def = self.tables.enums[eid].clone();
        let Some((vidx, fields)) = def.variant_payload(vname) else {
            return Ok(None);
        };
        self.require_public("enum", def.name, &def.file, def.public)?;
        if arguments.len() > fields.len() {
            self.seek_scalar_offset(arguments[fields.len()].range.start);
            return Err(self.fail(&format!("variant '{}::{}' takes {} payload value(s)", def.name, vname, fields.len())));
        }
        let mut values = Vec::with_capacity(fields.len());
        for (index, field) in fields.iter().enumerate() {
            let Some(argument) = arguments.get(index) else {
                // A unit payload may be omitted: `StatusResult::Ok` and
                // `Result[(), string]::Ok` both mean `Ok(())` (P2.4).
                if fields.len() == 1 && *field == Type::Unit {
                    values.push(Expr::Unit);
                    continue;
                }
                self.seek_scalar_offset(expression.range.end);
                return Err(self.fail(&format!("variant '{}::{}' needs {} payload value(s)", def.name, vname, fields.len())));
            };
            // B2: an empty vector payload takes its element type from the
            // variant's declared payload type.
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
                self.lower_scalar_body_expression(argument, slots)?
            };
            let (value, actual) = self.coerce_to_fn(raw, raw_ty, *field, &format!("payload {} of '{}::{}'", index + 1, def.name, vname))?;
            if !self.matches_value_type(*field, actual, Some(&argument.range)) {
                self.seek_scalar_offset(argument.range.end);
                return Err(self.fail(&format!("payload {} of '{}::{}' must be {}", index + 1, def.name, vname, field.name(self.tables.ctx))).with_code("E0212"));
            }
            // An owned field cannot be moved out of its struct into a
            // payload: the struct owns its fields as a whole, and the payload
            // and the field would both release the same buffer (a double
            // free). The binding path enforces the same rule.
            if self.is_owned(actual)
                && matches!(&argument.kind, ae_syntax::expression::ExpressionKind::Field { .. }) {
                self.seek_scalar_offset(argument.range.end);
                return Err(self.fail("cannot move a field out of a struct; use it where a borrow works").with_code("E0106"));
            }
            // An owned payload value moves into the variant, exactly like an
            // owned struct field: the source slot's Frees is trimmed.
            if self.is_owned(actual)
                && let Expr::Variable(slot, ..) = &value {
                    self.check_variable_move(*slot)?;
                    self.legacy_borrow.moved.insert(*slot);
                }
            values.push(value);
        }
        self.seek_scalar_offset(expression.range.end);
        Ok(Some((Expr::EnumLit(def.name, eid, vidx, values), Type::Enum(def.name, eid))))
    }

}

/// Resolve a struct-field receiver chain (`a.b.cells`) to its root binding
/// and the field path with each field's declared type. The root's slot and
/// declared type come from the binding table; every step names a real field.
pub(in crate::frontend) struct FieldChain {
    pub(in crate::frontend) root: String,
    pub(in crate::frontend) slot: usize,
    pub(in crate::frontend) root_ty: Type,
    pub(in crate::frontend) path: Vec<(String, Type)>,
}

pub(in crate::frontend) fn resolve_field_chain(
    parser: &Parser<'_>,
    target: &ae_syntax::expression::Expression,
) -> Result<FieldChain, ae_span::Diagnostic> {
    use ae_syntax::expression::ExpressionKind;
    let mut fields = Vec::new();
    let mut node = target;
    loop {
        match &node.kind {
            ExpressionKind::Field { base, name } => {
                fields.push((name.clone(), node.range.clone()));
                node = base;
            }
            ExpressionKind::Atom(Kind::Ident(root)) => {
                let &(slot, _, root_ty) = parser.bindings.names.get(root).ok_or_else(|| {
                    parser.error_at(node.range.start, &format!("unknown variable '{root}'")).with_code("E0101")
                })?;
                fields.reverse();
                let mut path = Vec::new();
                let mut current = root_ty;
                for (name, range) in fields {
                    let sid = match current {
                        Type::Struct(sid) | Type::StructMut(sid) | Type::StructRef(sid) => sid,
                        other => {
                            return Err(parser.error_at(range.start, &format!(
                                "only a struct has fields, found {}", other.name(parser.tables.ctx),
                            )));
                        }
                    };
                    let fty = field_ty_in(sid, &name, parser.tables.structs).ok_or_else(|| {
                        parser.error_at(range.start, &format!("struct '{}' has no field '{name}'", parser.tables.structs[sid].name))
                    })?;
                    path.push((name, fty));
                    current = fty;
                }
                return Ok(FieldChain { root: root.clone(), slot, root_ty, path });
            }
            _ => return Err(parser.error_at(node.range.start, "a container receiver needs a named field chain")),
        }
    }
}

/// The type an element read hands back: a view for owned storage (a string
/// element, a nested vector, an owned struct) and the element value itself
/// for Copy elements.
pub(in crate::frontend) fn vector_element_read_type(element: Type, structs: &[StructDef]) -> Type {
    match element {
        Type::String => Type::StrView,
        Type::Vector(inner) => Type::VectorRef(inner),
        Type::MapOf(id) => Type::MapRef(id),
        Type::Struct(sid) if !structs[sid].is_copy => Type::StructRef(sid),
        other => other,
    }
}
