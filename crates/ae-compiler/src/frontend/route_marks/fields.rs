use super::*;

/// The registry struct a field expression reads from: a parameter's
/// immutable borrowed spelling names a file-local struct item; a nested
/// field's struct is the declared type of the field it reads. Generic
/// instances and imported structs have no registry entry here and stay on
/// the typed route.
pub(in super::super) fn field_owner_struct(
    base: &ae_syntax::expression::Expression,
    resolved: &ResolvedExpressions,
    struct_names: &HashMap<String, usize>,
    structs: &[StructDef],
) -> Option<usize> {
    match &base.kind {
        ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(_)) => {
            // Reads and writes are keyed by occurrence offset, so one merged
            // lookup answers both: a read base names its binding, a store base
            // names the `&mut` view it writes through. The pre-resolved name
            // map answers for this module's structs and imported ones alike.
            let def = resolved
                .scalar_reads
                .get(&base.range.start)
                .or_else(|| resolved.scalar_writes.get(&base.range.start))?;
            let name = resolved.struct_definition_names.get(def)?;
            struct_names.get(name.as_str()).copied()
        }
        ae_syntax::expression::ExpressionKind::Field {
            base: inner_base,
            name,
        } => {
            let sid = field_owner_struct(inner_base, resolved, struct_names, structs)?;
            let fty = field_ty_in(sid, name, structs)?;
            match fty {
                Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) => Some(sid),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(in super::super) fn field_ty_in(sid: usize, field: &str, structs: &[StructDef]) -> Option<Type> {
    let defn = structs.get(sid)?;
    defn.fields
        .iter()
        .find(|(name, _)| name == field)
        .map(|(_, ty)| *ty)
}

/// The declared shape of one field read in a resolved body, including a
/// generic instance spelled in source (`let p = Pair[i64, Label] { .. };`
/// → `p.left` is `i64`, `p.right.name` walks through `Label`). Nested
/// generic instances (`Pair[string, Pair[string, string]].right.left`) stay
/// shapes until the final field resolves to a value. No layout is
/// instantiated, so the answer is stateless.
pub(in super::super) fn resolved_field_shape(
    base: &ae_syntax::expression::Expression,
    field: &str,
    resolved: &ResolvedExpressions,
    struct_names: &HashMap<String, usize>,
    structs: &[StructDef],
    generics: &Generics,
) -> Option<ShapeArg> {
    use ae_syntax::expression::ExpressionKind;
    match &base.kind {
        ExpressionKind::Atom(Kind::Ident(_)) => {
            let def = resolved
                .scalar_reads
                .get(&base.range.start)
                .or_else(|| resolved.scalar_writes.get(&base.range.start))?;
            if let Some((gid, args)) = resolved.generic_struct_bindings.get(def) {
                let instance = ShapeArg::StructInstance {
                    gid: *gid,
                    args: args.clone(),
                };
                return shape_field(&instance, field, structs, generics);
            }
            let name = resolved.struct_definition_names.get(def)?;
            let sid = struct_names.get(name.as_str())?;
            field_ty_in(*sid, field, structs).map(ShapeArg::Value)
        }
        ExpressionKind::Field { base: inner, name } => {
            let inner_shape =
                resolved_field_shape(inner, name, resolved, struct_names, structs, generics)?;
            shape_field(&inner_shape, field, structs, generics)
        }
        _ => None,
    }
}

pub(in super::super) fn shape_field(
    shape: &ShapeArg,
    field: &str,
    structs: &[StructDef],
    generics: &Generics,
) -> Option<ShapeArg> {
    match shape {
        ShapeArg::Value(Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid)) => {
            field_ty_in(*sid, field, structs).map(ShapeArg::Value)
        }
        ShapeArg::StructInstance { gid, args } => {
            let defn = generics.struct_defs.get(*gid)?;
            let (_, payload) = defn.fields.iter().find(|(name, _)| name == field)?;
            payload_shape(payload, args, generics)
        }
        _ => None,
    }
}

pub(in super::super) fn payload_shape(
    payload: &Payload,
    args: &[ShapeArg],
    generics: &Generics,
) -> Option<ShapeArg> {
    match payload {
        Payload::Concrete(ty) => Some(ShapeArg::Value(*ty)),
        Payload::Param(index) => args.get(*index).cloned(),
        // A pointer-to-param has no value shape; the typed route's deferred
        // interning answers at instantiation.
        Payload::PointerParam { .. } => None,
        Payload::Vector(_) | Payload::Map(_, _) => None,
        Payload::Nested(index) => {
            let shape = generics.nested_shapes.get(*index)?;
            let resolved: Option<Vec<ShapeArg>> = shape
                .args
                .iter()
                .map(|payload| payload_shape(payload, args, generics))
                .collect();
            resolved.map(|args| ShapeArg::StructInstance {
                gid: shape.gid,
                args,
            })
        }
    }
}

pub(in super::super) fn receiver_field_root(expression: &ae_syntax::expression::Expression) -> Option<usize> {
    use ae_syntax::expression::ExpressionKind;
    match &expression.kind {
        ExpressionKind::Field { base, .. } => receiver_field_root(base),
        ExpressionKind::Atom(Kind::Ident(name)) if name == "self" => Some(expression.range.start),
        _ => None,
    }
}

/// The root identifier of any field chain (`p.x.y` -> the `p` node). The
/// body route's field gate uses it to resolve the chain's type from the
/// slot table, so a plain function's struct parameter works like `self`.
pub(in super::super) fn field_chain_root(
    expression: &ae_syntax::expression::Expression,
) -> Option<&ae_syntax::expression::Expression> {
    use ae_syntax::expression::ExpressionKind;
    match &expression.kind {
        ExpressionKind::Field { base, .. } => field_chain_root(base),
        ExpressionKind::Index { base, .. } => field_chain_root(base),
        ExpressionKind::Atom(Kind::Ident(_)) => Some(expression),
        _ => None,
    }
}

/// Whether a field chain contains an index step (`v[i].x`). A field store
/// through an index has no lowering (the vector owns its element bytes), so
/// the body route's gate refuses it instead of collecting a body the
/// lowering rejects.
pub(in super::super) fn field_chain_has_index(expression: &ae_syntax::expression::Expression) -> bool {
    use ae_syntax::expression::ExpressionKind;
    match &expression.kind {
        ExpressionKind::Field { base, .. } => field_chain_has_index(base),
        ExpressionKind::Index { .. } => true,
        _ => false,
    }
}

/// Whether the expression IS the chain root (no field access on it).
pub(in super::super) fn field_chain_is_bare(expression: &ae_syntax::expression::Expression) -> bool {
    matches!(
        expression.kind,
        ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(_))
    )
}
