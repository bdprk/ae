use crate::frontend::*;
use crate::frontend::parser::moved_value_hint;

impl<'a> Parser<'a> {
    pub(super) fn try_lower_builtin_collection(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
        line: usize,
        column: usize,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let result: Result<(Expr, Type), ae_span::Diagnostic> = match name {
                "len" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let argument = &arguments[0];
                    // The typed route's fast path: a bare local's array length
                    // is a compile-time constant, and a vector or map length
                    // borrows the slot. Either way the variable must not be
                    // moved.
                    if let ExpressionKind::Atom(Kind::Ident(argument_name)) = &argument.kind
                        && let Some(&def) = self.resolved_expressions().scalar_reads.get(&argument.range.start)
                        && let Some(&(slot, ty)) = slots.get(&def)
                    {
                                self.seek_scalar_offset(argument.range.start);
                                if self.legacy_borrow.moved.contains(&slot) {
                                    return Err(moved_value_hint(self.binding_label(
                                        self.fail(&format!("cannot use '{argument_name}' because it was moved")).with_code("E0102"), slot)));
                                }
                                if let Type::ArrayOf(_, n) = ty {
                                    self.seek_scalar_offset(expression.range.end);
                                    return Ok(Some((Expr::Number(n as i64), Type::Int(IntTy::I64))));
                                }
                                if matches!(ty, Type::Vector(_) | Type::VectorRef(_) | Type::MapOf(_) | Type::MapRef(_) | Type::Slice(_) | Type::SliceMut(_)) {
                                    // The typed fast path stamps the operand with
                                    // the `len` call's position, not the variable's.
                                    let value = Expr::Variable(slot, ty, line, column);
                                    self.seek_scalar_offset(expression.range.end);
                                    return Ok(Some((Expr::Len(Box::new(value), line, column), Type::Int(IntTy::I64))));
                                }
                    }
                    let (value, ty) = self.lower_scalar_body_expression(argument, slots)?;
                    if ty == Type::Tokens {
                        // The typed route consumes len's `)` before it checks
                        // the operand type, so the cursor is one token past it.
                        self.seek_scalar_offset(expression.range.end);
                        return Err(self.fail("a token cursor has no len: counting would consume the stream, so use split(text, sep) when the count is needed"));
                    }
                    if !matches!(ty, Type::String | Type::StrView | Type::Vector(_) | Type::VectorRef(_) | Type::MapOf(_) | Type::MapRef(_) | Type::Slice(_) | Type::SliceMut(_)) {
                        self.seek_scalar_offset(expression.range.end);
                        return Err(self.fail("len expects a string, vec, map, array, or slice variable"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::Len(Box::new(value), line, column), Type::Int(IntTy::I64)))
                }
"to_string" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let argument = &arguments[0];
                    let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
                    let value = match actual {
                        Type::Int(_) | Type::Char => Expr::ToString(Box::new(value), line, column),
                        Type::Float(_) => Expr::FloatToString(Box::new(value), line, column),
                        Type::Bool => Expr::BoolToString(Box::new(value), line, column),
                        // A string view copies into a fresh owned string:
                        // concatenation with an empty literal is the
                        // view-to-owned conversion.
                        Type::StrView => Expr::Binary(
                            Box::new(value),
                            Kind::Plus,
                            Box::new(Expr::StrLit(String::new(), line, column)),
                            line,
                            column,
                            Type::String,
                        ),
                        // An owned string must NOT be moved here: `s + ""`
                        // would consume the operand, and a later read of `s`
                        // would read a released buffer. `slice(s, 0, len(s))`
                        // is the copying conversion (the slice borrows its
                        // operand), so `to_string(s)` leaves `s` owned.
                        Type::String => Expr::Slice(
                            Box::new(value.clone()),
                            Box::new(Expr::Number(0)),
                            Box::new(Expr::Len(Box::new(value), line, column)),
                            line,
                            column,
                        ),
                        _ => {
                            self.seek_scalar_offset(argument.range.end);
                            return Err(self.fail("to_string expects an i64, f64, bool, string or string view"));
                        }
                    };
                    self.seek_scalar_offset(expression.range.end);
                    Ok((value, Type::String))
                }
                "to_f64" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let argument = &arguments[0];
                    let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
                    if actual != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(argument.range.end);
                        return Err(self.fail("to_f64 expects an i64"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ToF64(Box::new(value), line, column), Type::Float(FloatTy::F64)))
                }
                "trim" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let argument = &arguments[0];
                    let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
                    if !matches!(actual, Type::String | Type::StrView) {
                        self.seek_scalar_offset(argument.range.end);
                        return Err(self.fail("trim expects a string or string view argument"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::Trim(Box::new(value), line, column), Type::String))
                }
                "replace" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (text, from, to) = (&arguments[0], &arguments[1], &arguments[2]);
                    let (first, first_ty) = self.lower_scalar_body_expression(text, slots)?;
                    if !matches!(first_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(text.range.end);
                        return Err(self.fail("replace expects a string or string view argument"));
                    }
                    let (second, second_ty) = self.lower_scalar_body_expression(from, slots)?;
                    if !matches!(second_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(from.range.end);
                        return Err(self.fail("replace expects a string or string view argument"));
                    }
                    let (third, third_ty) = self.lower_scalar_body_expression(to, slots)?;
                    if !matches!(third_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(to.range.end);
                        return Err(self.fail("replace expects a string or string view argument"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::StrReplace(Box::new(first), Box::new(second), Box::new(third), line, column), Type::String))
                }
                "repeat" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (text, count) = (&arguments[0], &arguments[1]);
                    let (first, first_ty) = self.lower_scalar_body_expression(text, slots)?;
                    if !matches!(first_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(text.range.end);
                        return Err(self.fail("repeat expects a string or string view argument"));
                    }
                    self.seek_scalar_offset(count.range.start);
                    let (second, second_ty) = self.lower_scalar_body_expression(count, slots)?;
                    if second_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(count.range.end);
                        return Err(self.fail("repeat expects an i64 count"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::StrRepeat(Box::new(first), Box::new(second), line, column), Type::String))
                }
                "slice" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (text, start, end) = (&arguments[0], &arguments[1], &arguments[2]);
                    let (first, first_ty) = self.lower_scalar_body_expression(text, slots)?;
                    if !matches!(first_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(text.range.end);
                        return Err(self.fail("slice expects a string or string view argument"));
                    }
                    self.seek_scalar_offset(start.range.start);
                    let (from, from_ty) = self.lower_scalar_body_expression(start, slots)?;
                    if from_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(start.range.end);
                        return Err(self.fail("slice start must be i64"));
                    }
                    self.seek_scalar_offset(end.range.start);
                    let (to, to_ty) = self.lower_scalar_body_expression(end, slots)?;
                    if to_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(end.range.end);
                        return Err(self.fail("slice end must be i64"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::Slice(Box::new(first), Box::new(from), Box::new(to), line, column), Type::String))
                }
                "split" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (text, separator) = (&arguments[0], &arguments[1]);
                    let (first, first_ty) = self.lower_scalar_body_expression(text, slots)?;
                    if !matches!(first_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(text.range.end);
                        return Err(self.fail("split expects a string or string view argument"));
                    }
                    self.seek_scalar_offset(separator.range.start);
                    let (second, second_ty) = self.lower_scalar_body_expression(separator, slots)?;
                    if !matches!(second_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(separator.range.end);
                        return Err(self.fail("split expects a string or string view separator"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let ty = Type::Vector(self.tables.ctx.intern_vector_elem(Type::String));
                    Ok((Expr::Split(Box::new(first), Box::new(second), line, column), ty))
                }
                "contains" | "starts_with" | "ends_with" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (text, pattern) = (&arguments[0], &arguments[1]);
                    let (first, first_ty) = self.lower_scalar_body_expression(text, slots)?;
                    if !matches!(first_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(text.range.end);
                        return Err(self.fail(&format!("{name} expects a string or string view argument")));
                    }
                    self.seek_scalar_offset(pattern.range.start);
                    let (second, second_ty) = self.lower_scalar_body_expression(pattern, slots)?;
                    if !matches!(second_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(pattern.range.end);
                        return Err(self.fail(&format!("{name} expects a string or string view pattern")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let value = match name {
                        "contains" => Expr::Contains(Box::new(first), Box::new(second), line, column),
                        "starts_with" => Expr::StartsWith(Box::new(first), Box::new(second)),
                        _ => Expr::EndsWith(Box::new(first), Box::new(second)),
                    };
                    Ok((value, Type::Bool))
                }
                "map_new" | "f64map_new" | "strmap_new" | "imap_new" | "istrmap_new" | "imapf_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    let (kind, key_ty, val_ty) = match name {
                        "f64map_new" => (MapKind::Float, Type::String, Type::Float(FloatTy::F64)),
                        "strmap_new" => (MapKind::Str, Type::String, Type::String),
                        "imap_new" => (MapKind::IInt, Type::Int(IntTy::I64), Type::Int(IntTy::I64)),
                        "istrmap_new" => (MapKind::IStr, Type::Int(IntTy::I64), Type::String),
                        "imapf_new" => (MapKind::IFloat, Type::Int(IntTy::I64), Type::Float(FloatTy::F64)),
                        _ => (MapKind::Int, Type::String, Type::Int(IntTy::I64)),
                    };
                    let ty = Type::MapOf(self.tables.ctx.intern_map_types(key_ty, val_ty));
                    self.seek_scalar_offset(expression.range.end);
                    let map_id = match ty { Type::MapOf(id) => id, _ => 0 };
                    Ok((Expr::MapNew(line, column, kind, map_id), ty))
                }
                "map_get" | "map_has" | "map_remove" | "map_inc" | "keys" | "map_values" => {
                    let expected = if matches!(name, "map_inc") { 3 } else if matches!(name, "keys" | "map_values") { 1 } else { 2 };
                    self.expect_resolved_builtin_arity(expression, arguments, expected)?;
                    // The map argument is a bare map variable, or a map field of
                    // a struct *variable* (the borrow stays statement-scoped).
                    // A `&name` borrow argument (ADR-0245) names the same
                    // binding; the calls already take it by pointer.
                    let map_argument = match &arguments[0].kind {
                        ae_syntax::expression::ExpressionKind::BorrowArgument { name: borrowed, fields, .. } if fields.is_empty() => {
                            let &(slot, _, ty) = self.bindings.names.get(borrowed.as_str()).ok_or_else(|| {
                                self.fail(&format!("unknown variable '{borrowed}'")).with_code("E0101")
                            })?;
                            self.seek_scalar_offset(arguments[0].range.start);
                            let (line, column) = self.position();
                            Expr::Variable(slot, ty, line, column)
                        }
                        _ => self.lower_scalar_body_expression(&arguments[0], slots)?.0,
                    };
                    let map_ty = crate::frontend::mir::expr_type(&map_argument, self.tables.ctx);
                    let map = map_argument;
                    let kind = map_kind_of(map_ty, self.tables.ctx);
                    let (declared_key, declared_value, map_id) = match map_ty {
                        Type::MapOf(id) | Type::MapRef(id) => {
                            let (key, value) = self.tables.ctx.map_types(id);
                            (key, value, id)
                        }
                        _ => (Type::String, Type::Int(IntTy::I64), 0),
                    };
                    let place = match (&map, map_ty) {
                        (Expr::Variable(id, inner, ..), t) if *inner == t && matches!(t, Type::MapOf(_)) => MapPlace::Var(*id, kind, map_id),
                        // A borrow-typed local (ADR-0245: `let view =
                        // raw.deref();` on a heap slot) reads as the pointer
                        // the map calls consume directly.
                        (Expr::Variable(id, inner, ..), t) if *inner == t && matches!(t, Type::MapRef(_)) => MapPlace::VarBorrow(*id, kind, map_id),
                        // An unbound deref chain (`map_get(raw.deref(), k)`,
                        // ADR-0245 rung 5): the expression travels to the
                        // emitters, which materialize the borrow pointer.
                        (_, Type::MapRef(_)) => MapPlace::Pointer(Box::new(map.clone()), kind, map_id),
                        // A vector element read stores `MapOf` and is a borrow
                        // of the slot: `map_get(xs[0], k)` takes that header
                        // pointer instead of copying the map out.
                        (Expr::VecIndex(..) | Expr::VecIndexOf(..), t) if matches!(t, Type::MapOf(_)) => {
                            MapPlace::Pointer(Box::new(map.clone()), kind, map_id)
                        }
                        (Expr::Field(..), _) if matches!(map_ty, Type::MapOf(_)) => {
                            let Some(place) = map_field_place(&map, kind, map_id) else {
                                self.seek_scalar_offset(arguments[0].range.end);
                                return Err(self.fail(&format!("{name} needs a map variable or a field of one")));
                            };
                            place
                        }
                        _ => {
                            self.seek_scalar_offset(arguments[0].range.end);
                            return Err(self.fail(&format!("{name} expects a map variable or a field of one")));
                        }
                    };
                    if self.legacy_borrow.moved.contains(&place.slot()) {
                        return Err(self.binding_label(self.fail(&format!("cannot use '{name}' on a moved map")).with_code("E0102"), place.slot()));
                    }
                    if matches!(name, "keys") {
                        self.seek_scalar_offset(expression.range.end);
                        let ty = Type::Vector(self.tables.ctx.intern_vector_elem(declared_key));
                        return Ok(Some((Expr::MapKeys(place, line, column), ty)));
                    }
                    // `map_values(m)`: a fresh vector of the stored values in key
                    // byte order (strings are owned copies, matching keys()).
                    if matches!(name, "map_values") {
                        self.seek_scalar_offset(expression.range.end);
                        let elem = declared_value;
                        let ty = Type::Vector(self.tables.ctx.intern_vector_elem(elem));
                        return Ok(Some((Expr::MapValues(place, line, column), ty)));
                    }
                    let (key, key_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    let key_ok = match declared_key {
                        Type::String => matches!(key_ty, Type::String | Type::StrView),
                        Type::Int(IntTy::I64) => key_ty == Type::Int(IntTy::I64),
                        _ => false,
                    };
                    if !key_ok {
                        self.seek_scalar_offset(arguments[1].range.end);
                        let expected = if matches!(declared_key, Type::Int(_)) { "i64" } else { "string" };
                        let message = if matches!(name, "map_inc") { format!("map_inc expects an {expected} key") } else { format!("{name} expects an {expected} key") };
                        return Err(self.fail(&message));
                    }
                    if matches!(name, "map_inc") {
                        // A string value has no additive notion; the map's
                        // write form is `m[key] = value`.
                        if matches!(kind, MapKind::Str | MapKind::IStr | MapKind::Generic) {
                            self.seek_scalar_offset(arguments[2].range.end);
                            return Err(self.fail("map_inc is not supported for this map value type; assign through m[key] = value"));
                        }
                        let (delta, delta_ty) = self.lower_scalar_body_expression(&arguments[2], slots)?;
                        if delta_ty != map_element_ty(kind) {
                            self.seek_scalar_offset(arguments[2].range.end);
                            return Err(self.fail(&format!("map_inc expects a {} delta", map_element_ty(kind).name(self.tables.ctx))));
                        }
                        self.seek_scalar_offset(expression.range.end);
                        return Ok(Some((Expr::MapInc(place, Box::new(key), Box::new(delta), line, column), map_element_ty(kind))));
                    }
                    let ty = match name {
                        // A string read's Ok payload is the owned copy the
                        // runtime makes; ReadResult is the same
                        // Result[string, string] shape read_file returns.
                        "map_get" if matches!(kind, MapKind::Str | MapKind::IStr) => self.prelude_type("ReadResult"),
                        "map_get" if matches!(kind, MapKind::Generic) => self.result_of_payload(declared_value, expression.range.start)?,
                        "map_get" => self.prelude_type(if matches!(kind, MapKind::Float | MapKind::IFloat) { "FloatResult" } else { "IntResult" }),
                        _ => Type::Bool,
                    };
                    let value = match name {
                        "map_get" => Expr::MapGet(place, Box::new(key), ty, line, column),
                        "map_has" => Expr::MapHas(place, Box::new(key), line, column),
                        _ => Expr::MapRemove(place, Box::new(key), line, column),
                    };
                    self.seek_scalar_offset(expression.range.end);
                    Ok((value, ty))
                }
            _ => return Ok(None),
        };
        Ok(Some(result?))
    }
}

impl<'a> Parser<'a> {
    /// `map_new()` takes the `Map[K, V]` the surrounding expected type names,
    /// the same way an empty `Vec[]` takes its element type. Bare `map_new()`
    /// with no expected type stays `Map[string, i64]`.
    pub(in crate::frontend) fn lower_expected_map_new(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        expected: Type,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        let Type::MapOf(id) = expected else { return Ok(None); };
        let ae_syntax::expression::ExpressionKind::Call { callee, arguments } = &expression.kind else {
            return Ok(None);
        };
        let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind else {
            return Ok(None);
        };
        if name != "map_new" {
            return Ok(None);
        }
        self.expect_resolved_builtin_arity(expression, arguments, 0)?;
        let (key, value) = self.tables.ctx.map_types(id);
        if !crate::frontend::types::map_pair_supported(key, value) {
            return Err(self.fail("map_new needs a Map[string or i64, i64 or f64 or string or Vec[T] or struct] annotation"));
        }
        let kind = map_kind_from_types(key, value);
        self.seek_scalar_offset(expression.range.start);
        let (line, column) = self.position();
        self.seek_scalar_offset(expression.range.end);
        let map_id = match expected { Type::MapOf(id) => id, _ => 0 };
        Ok(Some((Expr::MapNew(line, column, kind, map_id), expected)))
    }
}

/// The map place a field chain names: one field keeps `Field`/`FieldPtr`, a
/// deeper chain (`a.m.counts`) becomes a `FieldPath` whose C text joins the
/// names. A borrowed root (`&self`/`&mut self`, a `&Struct` parameter) uses
/// `->` for the first hop.
fn map_field_place(expr: &Expr, kind: MapKind, map_id: usize) -> Option<MapPlace> {
    let mut names = Vec::new();
    let mut current = expr;
    loop {
        match current {
            Expr::Field(base, name, _) => {
                names.push(name.clone());
                current = base.as_ref();
            }
            Expr::Variable(id, ty, ..) => {
                if names.is_empty() {
                    return None;
                }
                names.reverse();
                let pointer_root = matches!(*ty, Type::StructMut(_) | Type::StructRef(_));
                if names.len() == 1 {
                    let name = names.pop().expect("one field");
                    return Some(if pointer_root {
                        MapPlace::FieldPtr(*id, name, kind, map_id)
                    } else {
                        MapPlace::Field(*id, name, kind, map_id)
                    });
                }
                return Some(MapPlace::FieldPath(*id, names, pointer_root, kind, map_id));
            }
            _ => return None,
        }
    }
}
