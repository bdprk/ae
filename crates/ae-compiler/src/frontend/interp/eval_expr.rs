//! Expression evaluation, scalar casts, integer-width methods and value formatting.

use super::*;

pub(super) fn eval_expr(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
    moving: bool,
) -> Result<Val, Flow> {
    match expr {
        Expr::Number(n) => Ok(Val::Int(*n)),
        Expr::FloatLit(x) => Ok(Val::Float(*x)),
        Expr::BoolLit(b) => Ok(Val::Bool(*b)),
        Expr::CharLit(c) => Ok(Val::Char(*c)),
        Expr::Unit => Ok(Val::Unit),
        Expr::StrLit(s, _, _) => Ok(Val::Str(unescape_str(s))),
        Expr::Variable(id, ty, line, col) => {
            let val = read_var(locals, caller_locals, *id, *line, *col)?;
            if moving
                && is_owned_type(*ty, &env.program.structs, &env.program.enums)
                && !matches!(locals.get(id), Some(Val::Ref(_)))
            {
                locals.insert(*id, Val::Moved);
            }
            Ok(val)
        }
        Expr::Field(base, fname, _) => {
            let base_val = eval_expr(env, base, locals, caller_locals, false)?;
            match base_val {
                // A read only observes the bytes; a clone is the same value.
                Val::Struct(_, fields) => fields.get(fname).cloned().ok_or_else(|| Flow::Trap(format!("internal: missing field {fname}"))),
                // A &mut receiver is a reference: the field read goes
                // through to the lender's storage (the write path already
                // does the same through Statement::FieldStore).
                Val::Ref(target_id) => {
                    let Some(caller) = caller_locals.as_ref() else {
                        return Err(Flow::Trap("internal: dangling reference in interpreter".to_owned()));
                    };
                    match caller.get(&target_id) {
                        Some(Val::Struct(_, fields)) => fields.get(fname).cloned().ok_or_else(|| Flow::Trap(format!("internal: missing field {fname}"))),
                        _ => Err(Flow::Trap("internal: field access on non-struct".to_owned())),
                    }
                }
                _ => Err(Flow::Trap("internal: field access on non-struct".to_owned())),
            }
        }
        Expr::StructLit(sid, values) => {
            let def = env.program.structs.get(*sid).ok_or_else(|| Flow::Trap("internal: missing struct def".to_owned()))?.clone();
            let mut fields = HashMap::new();
            for ((fname, _), vexpr) in def.fields.iter().zip(values.iter()) {
                let v = eval_expr(env, vexpr, locals, caller_locals, true)?;
                fields.insert(fname.clone(), v);
            }
            Ok(Val::Struct(*sid, fields))
        }
        Expr::EnumLit(_, eid, vidx, values) => {
            let mut payloads = Vec::with_capacity(values.len());
            for vexpr in values {
                payloads.push(eval_expr(env, vexpr, locals, caller_locals, true)?);
            }
            Ok(Val::Enum(*eid, *vidx, payloads))
        }
        Expr::VecLit(values, ty, _, _) => {
            match ty {
                Type::Vector(id) => match env.program.ctx.vector_elem(*id) {
                    // `elem` is bound below in each arm that needs it.
                    Type::Int(IntTy::I64) => {
                        let mut out = Vec::with_capacity(values.len());
                        for v in values {
                            if let Val::Int(n) = eval_expr(env, v, locals, caller_locals, false)? { out.push(n); }
                        }
                        Ok(Val::VecI(out))
                    }
                    Type::Float(FloatTy::F64) => {
                        let mut out = Vec::with_capacity(values.len());
                        for v in values {
                            if let Val::Float(x) = eval_expr(env, v, locals, caller_locals, false)? { out.push(x); }
                        }
                        Ok(Val::VecF(out))
                    }
                    Type::String => {
                        let mut out = Vec::with_capacity(values.len());
                        for v in values {
                            // An owned string moves into the literal; a view
                            // is copied (the interpreter's Str values are
                            // independent, so the copy is the same bytes).
                            let moving = matches!(v, Expr::Variable(..));
                            match eval_expr(env, v, locals, caller_locals, moving)? {
                                Val::Str(s) => out.push(s),
                                _ => return Err(Flow::Trap("internal: string vec literal element".to_owned())),
                            }
                        }
                        Ok(Val::VecS(out))
                    }
                    elem => {
                        let mut out = Vec::with_capacity(values.len());
                        let moving = is_owned_type(elem, &env.program.structs, &env.program.enums);
                        for v in values {
                            out.push(eval_expr(env, v, locals, caller_locals, moving)?);
                        }
                        Ok(Val::VecG(out))
                    }
                },
                _ => Err(Flow::Trap("internal: unsupported vec literal type".to_owned())),
            }
        }
        Expr::StrVecNew(_, _) => Ok(Val::VecS(Vec::new())),
        Expr::F64VecNew(_, _) => Ok(Val::VecF(Vec::new())),
        Expr::Index(id, len, idx_expr, line, col, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: index type".to_owned())),
            };
            if idx < 0 || (idx as usize) >= *len {
                return Err(trap("array index out of bounds", *line, *col));
            }
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::Array(arr) => Ok(arr[idx as usize].clone()),
                _ => Err(Flow::Trap("internal: array index on non-array".to_owned())),
            }
        }
        Expr::VecIndex(id, idx_expr, line, col, _, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: vec index type".to_owned())),
            };
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::VecI(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(Val::Int(v[idx as usize]))
                }
                Val::VecF(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(Val::Float(v[idx as usize]))
                }
                Val::VecG(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(v[idx as usize].clone())
                }
                _ => Err(Flow::Trap("internal: vec index on non-vec".to_owned())),
            }
        }
        Expr::VecIndexOf(base, idx_expr, line, col, _elem_ty) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: vec index type".to_owned())),
            };
            match eval_expr(env, base, locals, caller_locals, false)? {
                Val::VecI(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(Val::Int(v[idx as usize]))
                }
                Val::VecF(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(Val::Float(v[idx as usize]))
                }
                Val::VecS(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(Val::Str(v[idx as usize].clone()))
                }
                Val::VecG(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(v[idx as usize].clone())
                }
                _ => Err(Flow::Trap("internal: vec index on non-vec".to_owned())),
            }
        }
        Expr::SliceOf(slot, source, ..) => {
            // A read-only borrow is a snapshot here: the visible elements are
            // copied, exactly like a `&vec` parameter's value.
            let value = read_var(locals, caller_locals, *slot, 0, 0)?;
            let elements = match (*source, value) {
                (Type::Slice(_), Val::Slice(values)) => values,
                (Type::ArrayOf(..), Val::Array(values)) => values,
                (_, Val::VecI(values)) => values.into_iter().map(Val::Int).collect(),
                (_, Val::VecF(values)) => values.into_iter().map(Val::Float).collect(),
                (_, Val::VecS(values)) => values.into_iter().map(Val::Str).collect(),
                (_, Val::VecG(values)) => values,
                _ => return Err(Flow::Trap("internal: slice source kind".to_owned())),
            };
            Ok(Val::Slice(elements))
        }
        Expr::SliceIndex(slot, idx_expr, line, col, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice index type".to_owned())),
            };
            match read_var(locals, caller_locals, *slot, *line, *col)? {
                Val::Slice(values) => {
                    if idx < 0 || (idx as usize) >= values.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(values[idx as usize].clone())
                }
                // A mutable slice reads through to the owner's storage in the
                // calling frame (ADR-0236 rung 4).
                Val::SliceMutRef { owner, start, len } => {
                    if idx < 0 || idx >= len {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    let abs = (start + idx) as usize;
                    let Some(caller) = caller_locals.as_ref() else {
                        return Err(Flow::Trap("internal: dangling mutable slice".to_owned()));
                    };
                    let value = match caller.get(&owner) {
                        Some(Val::VecI(values)) => values.get(abs).copied().map(Val::Int),
                        Some(Val::VecF(values)) => values.get(abs).copied().map(Val::Float),
                        Some(Val::VecS(values)) => values.get(abs).cloned().map(Val::Str),
                        Some(Val::VecG(values)) => values.get(abs).cloned(),
                        Some(Val::Array(values)) => values.get(abs).cloned(),
                        Some(Val::Moved) => return Err(trap("use of moved value", *line, *col)),
                        _ => None,
                    };
                    value.ok_or_else(|| trap("array index out of bounds", *line, *col))
                }
                _ => Err(Flow::Trap("internal: slice index on non-slice".to_owned())),
            }
        }
        Expr::SliceRange(slot, source, _, start, end, line, col) => {
            // ADR-0236 rung 3: the bounds evaluate first; the visible window
            // is clipped from the same snapshot a whole slice would copy.
            let start = match eval_expr(env, start, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice range bound type".to_owned())),
            };
            let end = match eval_expr(env, end, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice range bound type".to_owned())),
            };
            let value = read_var(locals, caller_locals, *slot, *line, *col)?;
            let elements = match (*source, value) {
                (Type::Slice(_), Val::Slice(values)) => values,
                (Type::ArrayOf(..), Val::Array(values)) => values,
                (_, Val::VecI(values)) => values.into_iter().map(Val::Int).collect(),
                (_, Val::VecF(values)) => values.into_iter().map(Val::Float).collect(),
                (_, Val::VecS(values)) => values.into_iter().map(Val::Str).collect(),
                (_, Val::VecG(values)) => values,
                _ => return Err(Flow::Trap("internal: slice source kind".to_owned())),
            };
            if start < 0 || end < start || end as usize > elements.len() {
                return Err(trap("slice range out of bounds", *line, *col));
            }
            Ok(Val::Slice(elements[start as usize..end as usize].to_vec()))
        }
        Expr::StrVecIndex(id, idx_expr, line, col, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: strvec index type".to_owned())),
            };
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::VecS(v) => {
                    if idx < 0 || (idx as usize) >= v.len() { return Err(trap("array index out of bounds", *line, *col)); }
                    Ok(Val::Str(v[idx as usize].clone()))
                }
                _ => Err(Flow::Trap("internal: strvec index on non-vec".to_owned())),
            }
        }
        // `join` totals the length in the runtime and traps on overflow;
        // the interpreter's strings are heap-backed Rust strings, so the
        // overflow case cannot arise here (the fuzzer's seeds never
        // approach it) and the join is exact.
        Expr::Join(id, sep_expr, by_ref, line, col) => {
            let sep = match eval_expr(env, sep_expr, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: join separator".to_owned())),
            };
            // A `&vec[string]` parameter is bound as a copy of the caller's
            // vector (the borrow argument resolves through the caller frame),
            // so the same read answers it.
            let _ = by_ref;
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::VecS(v) => Ok(Val::Str(v.join(&sep))),
                _ => Err(Flow::Trap("internal: join on non-strvec".to_owned())),
            }
        }
        // `bytes(s)` copies the string's bytes into an i64 vector: the same
        // values the runtime's ae_bytes fills.
        Expr::Bytes(inner, ..) => {
            let text = match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: bytes operand".to_owned())),
            };
            Ok(Val::VecI(text.as_bytes().iter().map(|byte| *byte as i64).collect()))
        }
        Expr::Contains(haystack, needle, ..) => {
            let hay = match eval_expr(env, haystack, locals, caller_locals, false)? { Val::Str(s) => s, _ => return Err(Flow::Trap("internal: contains haystack".to_owned())) };
            let needle = match eval_expr(env, needle, locals, caller_locals, false)? { Val::Str(s) => s, _ => return Err(Flow::Trap("internal: contains needle".to_owned())) };
            Ok(Val::Bool(hay.contains(&needle)))
        }
        // to_i64 is an EXACT conversion: non-finite, out-of-range, and
        // fractional values are IntResult::Err with the runtime's exact
        // texts — no truncation.
        Expr::ToI64(inner, ty, ..) => {
            let value = eval_expr(env, inner, locals, caller_locals, false)?;
            match value {
                Val::Int(n) => {
                    let (eid, ok, _) = result_enum_of(env, "IntResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
                    Ok(Val::Enum(eid, ok, vec![Val::Int(n)]))
                }
                Val::Float(x) => {
                    let (eid, ok, err) = result_enum_of(env, "IntResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
                    if !x.is_finite() {
                        return Ok(Val::Enum(eid, err, vec![Val::Str("f64 value is not finite".to_owned())]));
                    }
                    if x < -9223372036854775808.0 || x >= 9223372036854775808.0 {
                        return Ok(Val::Enum(eid, err, vec![Val::Str("f64 value is outside the i64 range".to_owned())]));
                    }
                    let converted = x as i64;
                    if converted as f64 != x {
                        return Ok(Val::Enum(eid, err, vec![Val::Str("f64 value is not an exact integer".to_owned())]));
                    }
                    let _ = ty;
                    Ok(Val::Enum(eid, ok, vec![Val::Int(converted)]))
                }
                _ => Err(Flow::Trap("internal: to_i64 operand".to_owned())),
            }
        }
        Expr::Trim(inner, _, _) => {
            match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => Ok(Val::Str(s.trim().to_owned())),
                _ => Err(Flow::Trap("internal: trim operand".to_owned())),
            }
        }
        Expr::StartsWith(a, b) | Expr::EndsWith(a, b) => {
            let is_start = matches!(expr, Expr::StartsWith(..));
            let hay = match eval_expr(env, a, locals, caller_locals, false)? { Val::Str(s) => s, _ => return Err(Flow::Trap("internal: starts/ends operand".to_owned())) };
            let prefix = match eval_expr(env, b, locals, caller_locals, false)? { Val::Str(s) => s, _ => return Err(Flow::Trap("internal: starts/ends operand".to_owned())) };
            Ok(Val::Bool(if is_start { hay.starts_with(&prefix) } else { hay.ends_with(&prefix) }))
        }
        // find: the first byte offset (an empty needle matches at 0).
        Expr::Find(text, pattern, ..) => {
            let hay = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: find text".to_owned())),
            };
            let needle = match eval_expr(env, pattern, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: find pattern".to_owned())),
            };
            let (eid, ok, err) = result_enum_of(env, "IntResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match hay.find(&needle) {
                Some(offset) => Ok(Val::Enum(eid, ok, vec![Val::Int(offset as i64)])),
                None => Ok(Val::Enum(eid, err, vec![Val::Str("substring not found".to_owned())])),
            }
        }
        Expr::Utf8Prefix(text, limit, ..) => {
            let s = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(v) => v,
                _ => return Err(Flow::Trap("internal: utf8_prefix text".to_owned())),
            };
            let n = match eval_expr(env, limit, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: utf8_prefix limit".to_owned())),
            };
            let out: String = s.chars().take(n.max(0) as usize).collect();
            Ok(Val::Str(out))
        }
        Expr::Utf8Len(inner, _, _) => {
            match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => Ok(Val::Int(s.chars().count() as i64)),
                _ => Err(Flow::Trap("internal: utf8_len operand".to_owned())),
            }
        }
        Expr::Len(inner, line, col) => {
            match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => Ok(Val::Int(s.len() as i64)),
                Val::VecI(v) => Ok(Val::Int(v.len() as i64)),
                Val::VecS(v) => Ok(Val::Int(v.len() as i64)),
                Val::VecF(v) => Ok(Val::Int(v.len() as i64)),
                Val::VecG(v) => Ok(Val::Int(v.len() as i64)),
                Val::Slice(v) => Ok(Val::Int(v.len() as i64)),
                Val::SliceMutRef { len, .. } => Ok(Val::Int(len)),
                Val::Array(v) => Ok(Val::Int(v.len() as i64)),
                Val::Map(m) => Ok(Val::Int(m.len() as i64)),
                Val::MapF(m) => Ok(Val::Int(m.len() as i64)),
                Val::MapS(m) => Ok(Val::Int(m.len() as i64)),
                Val::Moved => Err(trap("use of moved value", *line, *col)),
                _ => Err(Flow::Trap("internal: len on unsupported value".to_owned())),
            }
        }
        Expr::Tokens(id, field, sep, ..) => {
            // The cursor copies the separator and reads through a view of
            // the base; the interp copies the base's current bytes, which
            // the borrow rules make equivalent (the base cannot move or be
            // reassigned while the cursor lives).
            let (base, sep) = {
                let sep = match eval_expr(env, sep, locals, caller_locals, false)? {
                    Val::Str(s) => s,
                    _ => return Err(Flow::Trap("internal: tokenize separator".to_owned())),
                };
                let base_val = read_var(locals, caller_locals, *id, 0, 0)?;
                let base = match (&base_val, field) {
                    (Val::Str(text), None) => text.clone(),
                    (Val::Struct(_, fields), Some(fname)) => match fields.get(fname) {
                        Some(Val::Str(text)) => text.clone(),
                        _ => return Err(Flow::Trap("internal: tokenize field".to_owned())),
                    },
                    _ => return Err(Flow::Trap("internal: tokenize base".to_owned())),
                };
                (base, sep)
            };
            Ok(Val::Tokens { base: Rc::from(base), sep: Rc::from(sep) })
        }
        // The string builtins the run corpus uses. The split/lines/slice
        // semantics mirror the runtime's exactly: split retains empty
        // segments and traps on an empty separator; lines keep internal
        // empties and drop the trailing newline's empty tail; slice checks
        // the UTF-8 boundaries before cutting.
        Expr::SliceView(base, field, start, end, line, col) => {
            // A view reads as the bytes it points at; the interp materialises
            // a copy, which the borrow rules make equivalent (the base
            // cannot move or be reassigned while the view lives).
            let bytes = match read_var(locals, caller_locals, *base, *line, *col)? {
                Val::Str(text) => text,
                Val::Struct(_, fields) => match field {
                    Some(fname) => match fields.get(fname) {
                        Some(Val::Str(text)) => text.clone(),
                        _ => return Err(Flow::Trap("internal: view field".to_owned())),
                    },
                    None => return Err(Flow::Trap("internal: view base".to_owned())),
                },
                _ => return Err(Flow::Trap("internal: view operand".to_owned())),
            };
            let start = match eval_expr(env, start, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: view start".to_owned())),
            };
            let end = match eval_expr(env, end, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: view end".to_owned())),
            };
            if start < 0 || end < start || (end as usize) > bytes.len() {
                return Err(trap("slice index out of bounds", *line, *col));
            }
            let (s, e) = (start as usize, end as usize);
            if !bytes.is_char_boundary(s) || !bytes.is_char_boundary(e) {
                return Err(trap("string index splits a UTF-8 character", *line, *col));
            }
            Ok(Val::Str(bytes[s..e].to_owned()))
        }
        // count_lines_with: the runtime's single-pass scan. The interp
        // counts lines containing the pattern with the same semantics
        // (empty pattern matches every line; empty text is zero).
        Expr::CountLinesWith(text, pattern, ..) => {
            let hay = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: count_lines_with text".to_owned())),
            };
            let needle = match eval_expr(env, pattern, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: count_lines_with pattern".to_owned())),
            };
            if hay.is_empty() { return Ok(Val::Int(0)); }
            let mut count = 0i64;
            for line in hay.split(LF_CHAR) {
                if needle.is_empty() || line.contains(&needle) { count += 1; }
            }
            Ok(Val::Int(count))
        }
        Expr::Split(base, sep, line, col) => {
            let base = match eval_expr(env, base, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: split operand".to_owned())),
            };
            let sep = match eval_expr(env, sep, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: split separator".to_owned())),
            };
            if sep.is_empty() { return Err(trap("empty separator", *line, *col)); }
            Ok(Val::VecS(base.split(&sep).map(|part| part.to_owned()).collect()))
        }
        Expr::Lines(inner, _, _) => {
            match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => {
                    if s.is_empty() { return Ok(Val::VecS(Vec::new())); }
                    let mut lines: Vec<String> = s.split(LF_CHAR).map(|part| part.to_owned()).collect();
                    if lines.last().map(|last| last.is_empty()).unwrap_or(false) { lines.pop(); }
                    Ok(Val::VecS(lines))
                }
                _ => Err(Flow::Trap("internal: lines operand".to_owned())),
            }
        }
        Expr::Slice(base, start, end, line, col) => {
            let base = match eval_expr(env, base, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: slice operand".to_owned())),
            };
            let start = match eval_expr(env, start, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice start".to_owned())),
            };
            let end = match eval_expr(env, end, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice end".to_owned())),
            };
            if start < 0 || end < start || (end as usize) > base.len() {
                return Err(trap("slice index out of bounds", *line, *col));
            }
            let (s, e) = (start as usize, end as usize);
            if !base.is_char_boundary(s) || !base.is_char_boundary(e) {
                return Err(trap("string index splits a UTF-8 character", *line, *col));
            }
            Ok(Val::Str(base[s..e].to_owned()))
        }
        // The file builtins. read_file traps (the runtime's ae_fail);
        // the try_* family wraps failures in their result enum, whose error
        // text differs from the C runtime's strerror wording — programs
        // cannot rely on it. Listings sort by bytes, file_info's mtime is
        // seconds since the Unix epoch, and write_file returns the byte
        // count.
        Expr::ReadFile(path, line, col) => {
            let Some(p) = path_string(eval_expr(env, path, locals, caller_locals, false)?) else {
                return Err(Flow::Trap("internal: path operand".to_owned()));
            };
            match std::fs::read_to_string(&p) {
                Ok(text) => Ok(Val::Str(text)),
                Err(_) => Err(trap("cannot read file", *line, *col)),
            }
        }
        Expr::TryReadFile(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::read_to_string(&p) {
                Ok(text) => result_value(env, ty, true, vec![Val::Str(text)]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::ReadFileBytes(path, offset, limit, ty, ..) => {
            // The C runtime's contract: a negative bound is a reported
            // failure; a huge limit yields "vector too large" instead of a
            // panic; a short read at EOF is a success. The try form reports
            // through the enum, the plain form traps.
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let off = match eval_expr(env, offset, locals, caller_locals, false)? { Val::Int(v) => v, _ => return Err(Flow::Trap("internal: read offset".to_owned())) };
            let lim = match eval_expr(env, limit, locals, caller_locals, false)? { Val::Int(v) => v, _ => return Err(Flow::Trap("internal: read limit".to_owned())) };
            let fail_with = |ty: &Type, message: &'static str| -> Result<Val, Flow> {
                match ty {
                    Type::Enum(..) => result_value(env, ty, false, vec![Val::Str(message.to_owned())]),
                    _ => Err(trap(message, 0, 0)),
                }
            };
            if off < 0 { return fail_with(ty, "negative file read offset"); }
            if lim < 0 { return fail_with(ty, "negative file read limit"); }
            let mut file = match std::fs::File::open(&p) {
                Ok(file) => file,
                Err(_) => return fail_with(ty, "cannot open file"),
            };
            use std::io::{Read as _, Seek as _};
            if file.seek(std::io::SeekFrom::Start(off as u64)).is_err() {
                return fail_with(ty, "cannot seek file");
            }
            let mut bytes: Vec<i64> = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut remaining = lim.max(0) as u64;
            loop {
                if remaining == 0 { break; }
                let want = chunk.len().min(remaining as usize);
                let read = match file.read(&mut chunk[..want]) {
                    Ok(read) => read,
                    Err(_) => return fail_with(ty, "cannot read file"),
                };
                if read == 0 { break; }
                bytes.extend(chunk[..read].iter().map(|byte| *byte as i64));
                remaining -= read as u64;
                if read < want { break; }
            }
            match ty {
                Type::Enum(..) => result_value(env, ty, true, vec![Val::VecI(bytes)]),
                _ => Ok(Val::VecI(bytes)),
            }
        }
        Expr::WriteFile(path, text, line, col) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            match std::fs::write(&p, &t) {
                Ok(()) => Ok(Val::Int(t.len() as i64)),
                Err(_) => Err(trap("cannot write file", *line, *col)),
            }
        }
        Expr::TryWriteFile(path, text, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            match std::fs::write(&p, &t) {
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
                Ok(()) => result_value(env, ty, true, vec![Val::Int(t.len() as i64)]),
            }
        }
        Expr::TryAppendFile(path, text, ty, ..) => {
            use std::io::Write as _;
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            let t = path_operand(eval_expr(env, text, locals, caller_locals, false))?;
            match std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                Ok(mut file) => match file.write_all(t.as_bytes()) {
                    Ok(()) => result_value(env, ty, true, vec![Val::Int(t.len() as i64)]),
                    Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
                },
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryListDir(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::read_dir(&p) {
                Ok(entries) => {
                    let mut names: Vec<String> = entries.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
                    // Byte order, the same sort the runtime applies.
                    names.sort();
                    result_value(env, ty, true, vec![Val::VecS(names)])
                }
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::PathExists(path, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            Ok(Val::Bool(std::path::Path::new(&p).exists()))
        }
        Expr::PathIsDir(path, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            Ok(Val::Bool(std::path::Path::new(&p).is_dir()))
        }
        Expr::TryFileInfo(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::metadata(&p) {
                Ok(meta) => {
                    let size = meta.len() as i64;
                    let modified = meta.modified().ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    let is_dir = meta.is_dir();
                    let sid = payload_struct_of(env, "FileInfo").ok_or_else(|| Flow::Trap("internal: FileInfo payload struct missing".to_owned()))?;
                    let info = Val::Struct(sid, HashMap::from([
                        ("size".to_owned(), Val::Int(size)),
                        ("mtime".to_owned(), Val::Int(modified)),
                        ("is_dir".to_owned(), Val::Bool(is_dir)),
                    ]));
                    result_value(env, ty, true, vec![info])
                }
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryCopyFile(from, to, ty, ..) => {
            let from = path_operand(eval_expr(env, from, locals, caller_locals, false))?;
            let to = path_operand(eval_expr(env, to, locals, caller_locals, false))?;
            match std::fs::copy(&from, &to) {
                Ok(_) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryRenamePath(from, to, ty, ..) => {
            let from = path_operand(eval_expr(env, from, locals, caller_locals, false))?;
            let to = path_operand(eval_expr(env, to, locals, caller_locals, false))?;
            match std::fs::rename(&from, &to) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryRemoveFile(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::remove_file(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryRemoveDir(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::fs::remove_dir(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::TryCreateDir(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            // The runtime creates every missing level of the path.
            match std::fs::create_dir_all(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(os_error_text(&error))]),
            }
        }
        Expr::SetCwd(path, ty, ..) => {
            let p = path_operand(eval_expr(env, path, locals, caller_locals, false))?;
            match std::env::set_current_dir(&p) {
                Ok(()) => result_value(env, ty, true, vec![]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(format!("cannot set cwd: {error}"))]),
            }
        }
        Expr::PathJoin(dir, name, ..) => {
            let d = path_operand(eval_expr(env, dir, locals, caller_locals, false))?;
            let n = path_operand(eval_expr(env, name, locals, caller_locals, false))?;
            // The runtime's join: an empty side returns the other, an
            // absolute name wins, and a separator is inserted only when the
            // directory does not already end with one.
            if n.is_empty() { return Ok(Val::Str(d)); }
            if d.is_empty() { return Ok(Val::Str(n)); }
            if path_is_absolute(&n) { return Ok(Val::Str(n)); }
            let separated = d.chars().last().map(is_separator).unwrap_or(false);
            if separated { return Ok(Val::Str(format!("{d}{n}"))); }
            Ok(Val::Str(format!("{d}/{n}")))
        }
        Expr::PathName(path, ..) => Ok(Val::Str(path_name(&path_operand(eval_expr(env, path, locals, caller_locals, false))?))),
        Expr::PathParent(path, ..) => Ok(Val::Str(path_parent(&path_operand(eval_expr(env, path, locals, caller_locals, false))?))),
        Expr::Args(..) => Ok(Val::VecS(env.args.clone())),
        // now_s is now_ms in whole seconds.
        Expr::NowS => {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(Val::Int(millis / 1000))
        }
        Expr::NowMs => {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(Val::Int(millis))
        }
        // The CommandResult enum comes from the name table, so the carried
        // result type is redundant here.
        Expr::RunCommand(program, vid, ..) => {
            // The runtime spawns the program with the vector's elements as
            // argv and captures stdout plus the exit code into CommandResult
            // (Ok(code, output), Err(output-on-failure-to-spawn)). The
            // interp spawns through std::process with the same shape.
            let program = path_operand(eval_expr(env, program, locals, caller_locals, false))?;
            let args: Vec<String> = match read_var(locals, caller_locals, *vid, 0, 0)? {
                Val::VecS(v) => v,
                _ => return Err(Flow::Trap("internal: run_command argv".to_owned())),
            };
            let (eid, ok, err) = result_enum_of(env, "CommandResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            let output = std::process::Command::new(&program).args(&args).output();
            match output {
                Ok(out) => {
                    if out.status.success() {
                        let sid = payload_struct_of(env, "CommandOutput").ok_or_else(|| Flow::Trap("internal: CommandOutput payload struct missing".to_owned()))?;
                        let result = Val::Struct(sid, HashMap::from([
                            ("status".to_owned(), Val::Int(out.status.code().unwrap_or(0) as i64)),
                            ("output".to_owned(), Val::Str(String::from_utf8_lossy(&out.stdout).to_string())),
                        ]));
                        Ok(Val::Enum(eid, ok, vec![result]))
                    } else {
                        Ok(Val::Enum(eid, err, vec![Val::Str(String::from_utf8_lossy(&out.stdout).to_string())]))
                    }
                }
                Err(error) => {
                    // Same shape as `ae_status_message`: the language's own
                    // phrase plus the platform status code.
                    let status = error.raw_os_error().unwrap_or(0);
                    Ok(Val::Enum(eid, err, vec![Val::Str(format!("cannot start the program (status {status})"))]))
                }
            }
        }
        Expr::Env(variable, ty, ..) => {
            // ae_try_env: found -> Ok(value), missing -> Err(the same
            // read-only constant family the runtime hands back).
            let name = path_operand(eval_expr(env, variable, locals, caller_locals, false))?;
            match std::env::var(&name) {
                Ok(value) => result_value(env, ty, true, vec![Val::Str(value)]),
                Err(std::env::VarError::NotPresent) => result_value(env, ty, false, vec![Val::Str("environment variable not found".to_owned())]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(format!("environment variable: {error}"))]),
            }
        }
        Expr::ReadStdin(ty, ..) => {
            let mut line = String::new();
            let read = std::io::stdin().read_line(&mut line);
            match read {
                Ok(0) => result_value(env, ty, false, vec![Val::Str("end of input".to_owned())]),
                Ok(_) => result_value(env, ty, true, vec![Val::Str(line.trim_end_matches(['\r', '\n']).to_owned())]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(format!("cannot read stdin: {error}"))]),
            }
        }
        Expr::Cwd(ty, ..) => {
            match std::env::current_dir() {
                Ok(dir) => result_value(env, ty, true, vec![Val::Str(dir.to_string_lossy().to_string())]),
                Err(error) => result_value(env, ty, false, vec![Val::Str(format!("cannot read the working directory: {error}"))]),
            }
        }
        // json_get: strings decode escapes; numbers, true/false/null, and
        // containers come back as their raw slices. A missing segment is
        // Err("key not found") — the runtime's constant.
        Expr::JsonGet(text, path, ..) => {
            let doc = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(v) => v,
                _ => return Err(Flow::Trap("internal: json text".to_owned())),
            };
            let path = match eval_expr(env, path, locals, caller_locals, false)? {
                Val::Str(v) => v,
                _ => return Err(Flow::Trap("internal: json path".to_owned())),
            };
            let (eid, ok, err) = result_enum_of(env, "ReadResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Ok(raw) => {
                    let decoded = if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
                        json_decode_string(&raw[1..raw.len() - 1])
                    } else {
                        raw
                    };
                    Ok(Val::Enum(eid, ok, vec![Val::Str(decoded)]))
                }
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
            }
        }
        // json_bool: only true/false are accepted; anything else is Err.
        Expr::JsonBool(text, path, ..) => {
            let doc = match eval_expr(env, text, locals, caller_locals, false) {
                Ok(Val::Str(v)) => v,
                Ok(_) => return Err(Flow::Trap("internal: json text".to_owned())),
                Err(f) => return Err(f),
            };
            let path = match eval_expr(env, path, locals, caller_locals, false) {
                Ok(Val::Str(v)) => v,
                Ok(_) => return Err(Flow::Trap("internal: json path".to_owned())),
                Err(f) => return Err(f),
            };
            let (eid, ok, err) = result_enum_of(env, "BoolResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
                Ok(raw) => {
                    let kind = match raw.trim().as_bytes().first() {
                        Some(b'"') => "a string",
                        Some(b'{') => "an object",
                        Some(b'[') => "an array",
                        Some(b't') | Some(b'f') => "a boolean",
                        Some(b'n') => "null",
                        Some(_) => "a number",
                        None => "nothing",
                    };
                    if kind == "a boolean" {
                        Ok(Val::Enum(eid, ok, vec![Val::Bool(raw.trim() == "true")]))
                    } else {
                        Ok(Val::Enum(eid, err, vec![Val::Str(format!("'{}' is {}, not a boolean", path, kind))]))
                    }
                }
            }
        }
        // json_len: the element or member count of the selected container.
        // json_has: existence only — null counts as existent, and a failed
        // locate is simply false (a plain bool, no result enum).
        Expr::JsonHas(text, path, ..) => {
            let doc = match eval_expr(env, text, locals, caller_locals, false) {
                Ok(Val::Str(v)) => v,
                Ok(_) => return Err(Flow::Trap("internal: json text".to_owned())),
                Err(f) => return Err(f),
            };
            let path = match eval_expr(env, path, locals, caller_locals, false) {
                Ok(Val::Str(v)) => v,
                Ok(_) => return Err(Flow::Trap("internal: json path".to_owned())),
                Err(f) => return Err(f),
            };
            Ok(Val::Bool(json_locate(&doc, &path).is_ok()))
        }
        Expr::JsonLen(text, path, ..) => {
            let doc = match eval_expr(env, text, locals, caller_locals, false) {
                Ok(Val::Str(v)) => v,
                Ok(_) => return Err(Flow::Trap("internal: json text".to_owned())),
                Err(f) => return Err(f),
            };
            let path = match eval_expr(env, path, locals, caller_locals, false) {
                Ok(Val::Str(v)) => v,
                Ok(_) => return Err(Flow::Trap("internal: json path".to_owned())),
                Err(f) => return Err(f),
            };
            let (eid, ok, err) = result_enum_of(env, "IntResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
                Ok(raw) => {
                    let bytes = raw.as_bytes();
                    let start = json_skip_ws(bytes, 0);
                    let count = match bytes.get(start) {
                        Some(b'[') => json_array_elements(bytes, start).len() as i64,
                        Some(b'{') => json_object_members(bytes, start).len() as i64,
                        _ => -1,
                    };
                    if count < 0 {
                        return Ok(Val::Enum(eid, err, vec![Val::Str(format!("'{}' is {}; only arrays and objects have a member count", path, "a value"))]));
                    }
                    Ok(Val::Enum(eid, ok, vec![Val::Int(count)]))
                }
            }
        }
        // json_int: the selected value must be a strictly pure integer —
        // decimals or exponents are errors, as is i64 overflow.
        Expr::JsonInt(text, path, ..) => {
            let doc = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(v) => v,
                _ => return Err(Flow::Trap("internal: json text".to_owned())),
            };
            let path = match eval_expr(env, path, locals, caller_locals, false)? {
                Val::Str(v) => v,
                _ => return Err(Flow::Trap("internal: json path".to_owned())),
            };
            let (eid, ok, err) = result_enum_of(env, "IntResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
                Ok(raw) => {
                    let kind = match raw.trim().as_bytes().first() {
                        Some(b'"') => "a string",
                        Some(b'{') => "an object",
                        Some(b'[') => "an array",
                        Some(b't') | Some(b'f') => "a boolean",
                        Some(b'n') => "null",
                        Some(_) => "a number",
                        None => "nothing",
                    };
                    if kind != "a number" {
                        return Ok(Val::Enum(eid, err, vec![Val::Str(format!("'{}' is {}, not a number", path, kind))]));
                    }
                    let trimmed = raw.trim();
                    if trimmed.contains('.') || trimmed.contains('e') || trimmed.contains('E') {
                        return Ok(Val::Enum(eid, err, vec![Val::Str(format!("'{}' is not an integer", path))]));
                    }
                    match trimmed.parse::<i64>() {
                        Ok(n) => Ok(Val::Enum(eid, ok, vec![Val::Int(n)])),
                        Err(_) => Ok(Val::Enum(eid, err, vec![Val::Str(format!("'{}' does not fit in i64", path))])),
                    }
                }
            }
        }
        Expr::MapNew(_, _, kind) => match kind {
            MapKind::Int => Ok(Val::Map(HashMap::new())),
            MapKind::Float => Ok(Val::MapF(HashMap::new())),
            MapKind::Str => Ok(Val::MapS(HashMap::new())),
        },
        // The map builtins the corpus uses: has/remove are predicates, inc
        // inserts-or-increments and returns the new value, keys returns the
        // key set in byte order — the same order the runtime sorts into.
        Expr::MapHas(place, key, ..) => {
            let key = match eval_expr(env, key, locals, caller_locals, false)? {
                Val::Str(k) => k,
                _ => return Err(Flow::Trap("internal: map key type".to_owned())),
            };
            match map_val_ref(place, locals, caller_locals)? {
                MapVal::MapI(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::MapF(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::MapS(m) => Ok(Val::Bool(m.contains_key(&key))),
                _ => Err(Flow::Trap("internal: map has on non-map".to_owned())),
            }
        }
        Expr::MapRemove(place, key, ..) => {
            let key = match eval_expr(env, key, locals, caller_locals, false)? {
                Val::Str(k) => k,
                _ => return Err(Flow::Trap("internal: map key type".to_owned())),
            };
            match map_val_ref(place, locals, caller_locals)? {
                MapVal::MapI(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::MapF(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::MapS(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                _ => Err(Flow::Trap("internal: map remove on non-map".to_owned())),
            }
        }
        Expr::MapGet(place, key, ty, ..) => {
            // A hit is Ok(value); a miss is Err("key not found") — the same
            // read-only constant the runtime hands back, zero-allocation.
            let key = match eval_expr(env, key, locals, caller_locals, false)? {
                Val::Str(k) => k,
                _ => return Err(Flow::Trap("internal: map key type".to_owned())),
            };
            let float_result = matches!(ty, Type::Enum(name, _) if *name == "FloatResult");
            let (result_name, ok_value) = match map_val_ref(place, locals, caller_locals)? {
                MapVal::MapI(m) => ("IntResult", Val::Int(*m.get(&key).unwrap_or(&0))),
                MapVal::MapF(m) => ("FloatResult", Val::Float(*m.get(&key).unwrap_or(&0.0))),
                // A string read hands back an owned copy, the way the runtime
                // does; the enum temporary owns it just like read_file's.
                MapVal::MapS(m) => ("ReadResult", Val::Str(m.get(&key).cloned().unwrap_or_default())),
                _ => return Err(Flow::Trap("internal: map get on non-map".to_owned())),
            };
            let _ = float_result;
            let (eid, ok, err) = result_enum_of(env, result_name).ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            if m_contains_ref(place, locals, caller_locals, &key) {
                Ok(Val::Enum(eid, ok, vec![ok_value]))
            } else {
                let _ = err;
                Ok(Val::Enum(eid, err, vec![Val::Str("key not found".to_owned())]))
            }
        }
        Expr::ParseInt(inner, ty, line, col) => {
            // The runtime's parser: optional sign, base-10 digits, the i64
            // range, and the same three error strings.
            let text = match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: parse_int operand".to_owned())),
            };
            let (eid, ok, err) = result_enum_of(env, "IntResult").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            let _ = ty;
            let mut at = 0usize;
            let bytes = text.as_bytes();
            let mut negative = false;
            if !bytes.is_empty() && (bytes[0] == b'-' || bytes[0] == b'+') {
                negative = bytes[0] == b'-';
                at = 1;
            }
            if at >= bytes.len() {
                let payload = "empty or sign-only integer";
                let (_, e, _) = (eid, err, ok);
                return Ok(Val::Enum(eid, e, vec![Val::Str(payload.to_owned())]));
            }
            let mut magnitude: u64 = 0;
            let limit: u64 = if negative { (u64::MAX - 1) / 2 + 1 } else { i64::MAX as u64 };
            for &byte in &bytes[at..] {
                if !byte.is_ascii_digit() {
                    return Ok(Val::Enum(eid, err, vec![Val::Str("not a base-10 integer".to_owned())]));
                }
                let digit = (byte - b'0') as u64;
                if magnitude > (limit - digit) / 10 {
                    return Ok(Val::Enum(eid, err, vec![Val::Str("integer out of i64 range".to_owned())]));
                }
                magnitude = magnitude * 10 + digit;
            }
            let _ = line;
            let _ = col;
            let value = if negative {
                if magnitude > (i64::MAX as u64) + 1 { return Ok(Val::Enum(eid, err, vec![Val::Str("integer out of i64 range".to_owned())])); }
                (0u64).wrapping_sub(magnitude) as i64
            } else {
                if magnitude > i64::MAX as u64 { return Ok(Val::Enum(eid, err, vec![Val::Str("integer out of i64 range".to_owned())])); }
                magnitude as i64
            };
            Ok(Val::Enum(eid, ok, vec![Val::Int(value)]))
        }
        Expr::ParseF64(inner, line, col) => {
            // Correctly-rounded decimal parse, the f64 companion to parse_int.
            // Rust's `str::parse::<f64>` and the runtime's `strtod` agree on
            // every decimal literal; a malformed whole string is a trap.
            let text = match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: parse_f64 operand".to_owned())),
            };
            match text.parse::<f64>() {
                Ok(value) => Ok(Val::Float(value)),
                Err(_) => Err(trap("invalid float literal", *line, *col)),
            }
        }
        Expr::MapInc(place, key, delta, ..) => {
            // Both operands evaluate before the map resolves: the map borrow
            // lasts to the end of the arm, and the operand evaluation needs
            // the same locals.
            let key = match eval_expr(env, key, locals, caller_locals, false)? {
                Val::Str(k) => k,
                _ => return Err(Flow::Trap("internal: map key type".to_owned())),
            };
            let int_delta = match eval_expr(env, delta, locals, caller_locals, false)? {
                Val::Int(n) => Some(n),
                Val::Float(_) => None,
                _ => return Err(Flow::Trap("internal: map inc type".to_owned())),
            };
            let float_delta = match eval_expr(env, delta, locals, caller_locals, false)? {
                Val::Float(x) => Some(x),
                _ => None,
            };
            match map_val_ref(place, locals, caller_locals)? {
                MapVal::MapI(m) => {
                    let Some(n) = int_delta else { return Err(Flow::Trap("internal: map inc type".to_owned())) };
                    // `checked_add` on the `&mut` slot would compute the sum
                    // and drop it: the entry has to be written back for the
                    // next `map_get` to see it.
                    let slot = m.entry(key).or_insert(0);
                    *slot = slot.checked_add(n).ok_or_else(|| trap("integer overflow", 0, 0))?;
                    Ok(Val::Int(*slot))
                }
                MapVal::MapF(m) => {
                    let Some(x) = float_delta else { return Err(Flow::Trap("internal: map inc type".to_owned())) };
                    let entry = m.entry(key).or_insert(0.0);
                    *entry += x;
                    Ok(Val::Float(*entry))
                }
                _ => Err(Flow::Trap("internal: map inc on non-map".to_owned())),
            }
        }
        Expr::MapKeys(place, ..) => {
            match map_val_ref(place, locals, caller_locals)? {
                MapVal::MapI(m) => {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecS(keys))
                }
                MapVal::MapF(m) => {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecS(keys))
                }
                MapVal::MapS(m) => {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecS(keys))
                }
                _ => Err(Flow::Trap("internal: keys on non-map".to_owned())),
            }
        }
        // `values(m)`: the stored values in key byte order, a fresh vector.
        Expr::MapValues(place, ..) => {
            match map_val_ref(place, locals, caller_locals)? {
                MapVal::MapI(m) => {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecI(keys.iter().map(|k| m[k]).collect()))
                }
                MapVal::MapF(m) => {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecF(keys.iter().map(|k| m[k]).collect()))
                }
                MapVal::MapS(m) => {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecS(keys.iter().map(|k| m[k].clone()).collect()))
                }
                _ => Err(Flow::Trap("internal: values on non-map".to_owned())),
            }
        }
        // The math builtins are libm calls in the C; the interp computes
        // the same f64 operations. min/max are the language's documented
        // NaN-aware total order (ae_f64_min/max), not f64::min/max.
        Expr::MathCall(index, args, ..) => {
            let name = super::MATH_FNS[*index as usize].0;
            let mut values: Vec<f64> = Vec::new();
            for arg in args {
                match eval_expr(env, arg, locals, caller_locals, false)? {
                    Val::Float(x) => values.push(x),
                    _ => return Err(Flow::Trap("internal: math operand".to_owned())),
                }
            }
            let x = values.first().copied().unwrap_or(f64::NAN);
            let y = values.get(1).copied().unwrap_or(f64::NAN);
            let out = match name {
                "sqrt" => x.sqrt(),
                "abs" => x.abs(),
                "floor" => x.floor(),
                "ceil" => x.ceil(),
                "round" => x.round(),
                "exp" => x.exp(),
                "log" => x.ln(),
                "sin" => x.sin(),
                "cos" => x.cos(),
                "pow" => x.powf(y),
                "atan2" => x.atan2(y),
                // NaN-aware: the non-NaN side wins, both NaN -> NaN. The
                // remaining tie is the signed zero: the runtime answers
                // max(0.0, -0.0) = 0.0 and min(0.0, -0.0) = -0.0, so the
                // comparison alone is not enough.
                "min" => {
                    if x.is_nan() { y } else if y.is_nan() { x }
                    else if x == 0.0 && y == 0.0 { if x.is_sign_negative() && !y.is_sign_negative() { x } else { y } }
                    else if x < y { x } else { y }
                }
                "max" => {
                    if x.is_nan() { y } else if y.is_nan() { x }
                    else if x == 0.0 && y == 0.0 { if x.is_sign_negative() && !y.is_sign_negative() { y } else { x } }
                    else if x > y { x } else { y }
                }
                _ => return Err(Flow::Trap("internal: math function".to_owned())),
            };
            Ok(Val::Float(out))
        }
        Expr::Neg(inner, line, col) => {
            match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Int(n) => n.checked_neg().map(Val::Int).ok_or_else(|| trap("integer overflow", *line, *col)),
                Val::I8(n) => n.checked_neg().map(Val::I8).ok_or_else(|| trap("integer overflow", *line, *col)),
                Val::I16(n) => n.checked_neg().map(Val::I16).ok_or_else(|| trap("integer overflow", *line, *col)),
                Val::I32(n) => n.checked_neg().map(Val::I32).ok_or_else(|| trap("integer overflow", *line, *col)),
                Val::Isize(n) => n.checked_neg().map(Val::Isize).ok_or_else(|| trap("integer overflow", *line, *col)),
                Val::F32(x) => Ok(Val::F32(-x)),
                Val::Float(x) => Ok(Val::Float(-x)),
                _ => Err(Flow::Trap("internal: neg operand".to_owned())),
            }
        }
        Expr::Not(inner) => {
            match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Bool(b) => Ok(Val::Bool(!b)),
                _ => Err(Flow::Trap("internal: not operand".to_owned())),
            }
        }
        Expr::StrEq(a, b, negated) => {
            let Val::Str(sa) = eval_expr(env, a, locals, caller_locals, false)? else { return Err(Flow::Trap("internal: streq".to_owned())); };
            let Val::Str(sb) = eval_expr(env, b, locals, caller_locals, false)? else { return Err(Flow::Trap("internal: streq".to_owned())); };
            Ok(Val::Bool(if *negated { sa != sb } else { sa == sb }))
        }
        Expr::ToString(inner, _, _) | Expr::FloatToString(inner, _, _) => {
            let v = eval_expr(env, inner, locals, caller_locals, false)?;
            Ok(Val::Str(format_val(&v)))
        }
        Expr::ScalarCast(inner, from, to, line, col) => {
            let value = eval_expr(env, inner, locals, caller_locals, false)?;
            eval_scalar_cast(from, to, value, *line, *col)
        }
        Expr::IntMethod(kind, receiver, arg, result_ty, _, _) => {
            let recv = eval_expr(env, receiver, locals, caller_locals, false)?;
            let rhs = match arg {
                Some(a) => Some(eval_expr(env, a, locals, caller_locals, false)?),
                None => None,
            };
            dispatch_int_method(*kind, recv, rhs, result_ty)
        }
        Expr::ToF64(inner, line, col) => {
            let Val::Int(n) = eval_expr(env, inner, locals, caller_locals, false)? else { return Err(Flow::Trap("internal: to_f64".to_owned())); };
            if !(-9007199254740992..=9007199254740992).contains(&n) {
                return Err(trap("i64 to f64 conversion would lose precision", *line, *col));
            }
            Ok(Val::Float(n as f64))
        }
        Expr::Binary(a, op, b, line, col, _) => {
            if *op == Kind::And {
                let Val::Bool(la) = eval_expr(env, a, locals, caller_locals, false)? else { return Err(Flow::Trap("internal: &&".to_owned())); };
                if !la { return Ok(Val::Bool(false)); }
                return eval_expr(env, b, locals, caller_locals, false);
            }
            if *op == Kind::Or {
                let Val::Bool(la) = eval_expr(env, a, locals, caller_locals, false)? else { return Err(Flow::Trap("internal: ||".to_owned())); };
                if la { return Ok(Val::Bool(true)); }
                return eval_expr(env, b, locals, caller_locals, false);
            }
            let va = eval_expr(env, a, locals, caller_locals, false)?;
            let vb = eval_expr(env, b, locals, caller_locals, false)?;
            match (va, vb) {
                (Val::Int(x), Val::Int(y)) => match op {
                    Kind::Plus => x.checked_add(y).map(Val::Int).ok_or_else(|| trap("integer overflow", *line, *col)),
                    Kind::Minus => x.checked_sub(y).map(Val::Int).ok_or_else(|| trap("integer overflow", *line, *col)),
                    Kind::Star => x.checked_mul(y).map(Val::Int).ok_or_else(|| trap("integer overflow", *line, *col)),
                    Kind::Slash => {
                        if y == 0 { return Err(trap("division by zero", *line, *col)); }
                        x.checked_div(y).map(Val::Int).ok_or_else(|| trap("integer overflow", *line, *col))
                    }
                    Kind::Pipe => Ok(Val::Int(x | y)),
                    Kind::Caret => Ok(Val::Int(x ^ y)),
                    Kind::Amp => Ok(Val::Int(x & y)),
                    Kind::Shl => {
                        let s = y.valid_shift().ok_or_else(|| trap("shift count out of range", *line, *col))?;
                        Ok(Val::Int(x.wrapping_shl(s)))
                    }
                    Kind::Shr => {
                        let s = y.valid_shift().ok_or_else(|| trap("shift count out of range", *line, *col))?;
                        Ok(Val::Int(x.wrapping_shr(s)))
                    }
                    Kind::Percent => {
                        if y == 0 { return Err(trap("division by zero", *line, *col)); }
                        x.checked_rem(y).map(Val::Int).ok_or_else(|| trap("integer overflow", *line, *col))
                    }
                    Kind::EqEq => Ok(Val::Bool(x == y)),
                    Kind::NotEq => Ok(Val::Bool(x != y)),
                    Kind::Less => Ok(Val::Bool(x < y)),
                    Kind::LessEq => Ok(Val::Bool(x <= y)),
                    Kind::Greater => Ok(Val::Bool(x > y)),
                    Kind::GreaterEq => Ok(Val::Bool(x >= y)),
                    _ => Err(Flow::Trap("internal: int op".to_owned())),
                },
                (Val::I8(x), Val::I8(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::I16(x), Val::I16(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::I32(x), Val::I32(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::Isize(x), Val::Isize(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::U8(x), Val::U8(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::U16(x), Val::U16(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::U32(x), Val::U32(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::U64(x), Val::U64(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::Usize(x), Val::Usize(y)) => eval_width_binop(x, y, op, *line, *col),
                (Val::F32(x), Val::F32(y)) => match op {
                    Kind::Plus => Ok(Val::F32(x + y)),
                    Kind::Minus => Ok(Val::F32(x - y)),
                    Kind::Star => Ok(Val::F32(x * y)),
                    Kind::Slash => {
                        if y == 0.0 { return Err(trap("f32 division by zero", *line, *col)); }
                        Ok(Val::F32(x / y))
                    }
                    Kind::EqEq => Ok(Val::Bool(x == y)),
                    Kind::NotEq => Ok(Val::Bool(x != y)),
                    Kind::Less => Ok(Val::Bool(x < y)),
                    Kind::LessEq => Ok(Val::Bool(x <= y)),
                    Kind::Greater => Ok(Val::Bool(x > y)),
                    Kind::GreaterEq => Ok(Val::Bool(x >= y)),
                    _ => Err(Flow::Trap("internal: float op".to_owned())),
                },
                (Val::Float(x), Val::Float(y)) => match op {
                    Kind::Plus => Ok(Val::Float(x + y)),
                    Kind::Minus => Ok(Val::Float(x - y)),
                    Kind::Star => Ok(Val::Float(x * y)),
                    Kind::Slash => {
                        if y == 0.0 { return Err(trap("f64 division by zero", *line, *col)); }
                        Ok(Val::Float(x / y))
                    }
                    Kind::EqEq => Ok(Val::Bool(x == y)),
                    Kind::NotEq => Ok(Val::Bool(x != y)),
                    Kind::Less => Ok(Val::Bool(x < y)),
                    Kind::LessEq => Ok(Val::Bool(x <= y)),
                    Kind::Greater => Ok(Val::Bool(x > y)),
                    Kind::GreaterEq => Ok(Val::Bool(x >= y)),
                    _ => Err(Flow::Trap("internal: float op".to_owned())),
                },
                (Val::Bool(x), Val::Bool(y)) => match op {
                    Kind::EqEq => Ok(Val::Bool(x == y)),
                    Kind::NotEq => Ok(Val::Bool(x != y)),
                    _ => Err(Flow::Trap("internal: bool op".to_owned())),
                },
                (Val::Char(x), Val::Char(y)) => match op {
                    Kind::EqEq => Ok(Val::Bool(x == y)),
                    Kind::NotEq => Ok(Val::Bool(x != y)),
                    Kind::Less => Ok(Val::Bool(x < y)),
                    Kind::LessEq => Ok(Val::Bool(x <= y)),
                    Kind::Greater => Ok(Val::Bool(x > y)),
                    Kind::GreaterEq => Ok(Val::Bool(x >= y)),
                    _ => Err(Flow::Trap("internal: char op".to_owned())),
                },
                (Val::Str(x), Val::Str(y)) if *op == Kind::Plus => Ok(Val::Str(x + &y)),
                _ => Err(Flow::Trap("internal: binary operand mismatch".to_owned())),
            }
        }
        Expr::ClosureLit(cid) => Ok(Val::Closure(*cid)),
        // `&v as *const T` (M2.12 slice 2): the operand is a bare variable,
        // so the pointer carries its slot; a deref reads the slot's current
        // value, exactly what the compiled backends read through the address.
        Expr::BorrowAs(operand, mutable, ..) => match &**operand {
            Expr::Variable(id, ..) => Ok(Val::Ptr(*id)),
            _ if !*mutable => eval_expr(env, operand, locals, caller_locals, false),
            _ => Err(Flow::Trap("internal: pointer operand is not a variable".to_owned())),
        },
        // ADR-0209 step A: a retag keeps the address and only changes the
        // view — the slot model is type-erased, so the passthrough is exact
        // for same-typed store/load pairs. Cross-type punning (store as i64,
        // read as f64) has no interpreter model: the compiled backends
        // reinterpret the bits, the slot hands back the stored value —
        // corpus shapes avoid the punning, and the limitation is stated in
        // the ADR rather than papered over.
        Expr::PtrCast(operand, ..) => match eval_expr(env, operand, locals, caller_locals, moving)? {
            Val::Usize(addr) => Ok(Val::Ptr(addr.wrapping_sub(0x1000))),
            other => Ok(other),
        },
        // ADR-0209 step A: the interpreter's pointers are slots into the
        // frame, not addresses, so byte/element arithmetic has no model here
        // — the same story as extern calls (which trap by name). The
        // compiled backends run the arithmetic; the corpus pins their
        // behavior without asserting interp agreement.
        Expr::PtrOffset(..) => Err(Flow::Trap("pointer arithmetic cannot run in the interpreter; run the compiled program".to_owned())),
        // A scalar pointee has nothing to release: the drop reads nothing and
        // reports 0, exactly what the compiled backends emit for scalars. An
        // owned pointee has no interpreter model — its pointer cannot even be
        // constructed here (the frame-slot casts reject owned operands), so
        // it keeps a named trap; heap slots are extern-bridge shapes the
        // interpreter never builds.
        Expr::PtrDropInPlace(pointer, pointee, ..) => match eval_expr(env, pointer, locals, caller_locals, false)? {
            Val::Ptr(_) if matches!(pointee, Type::String | Type::Vector(_) | Type::MapOf(_) | Type::Struct(_) | Type::Enum(..)) => {
                Err(Flow::Trap("ptr_drop_in_place on an owned pointee cannot run in the interpreter; run the compiled program".to_owned()))
            }
            Val::Ptr(_) | Val::NullPtr => Ok(Val::Int(0)),
            _ => Err(Flow::Trap("internal: drop of a non-pointer".to_owned())),
        },
        // The frame-slot model: a pointer from `&v` names a slot, so the
        // write is exactly `Statement::PtrStore`'s mechanism, and the heap
        // shapes (an extern-bridge slot) keep their named trap because the
        // interpreter never builds one. Ownership follows the slot: the value
        // moves in, the source slot is forfeited like any other move.
        Expr::PtrWrite(pointer, value, pointee, ..) => {
            let target = match eval_expr(env, pointer, locals, caller_locals, false)? {
                Val::Ptr(slot) => slot,
                Val::NullPtr => return Err(Flow::Trap("ptr_write through null".to_owned())),
                _ => return Err(Flow::Trap("internal: ptr_write through a non-pointer".to_owned())),
            };
            let written = eval_expr(env, value, locals, caller_locals, true)?;
            if pointee.owned()
                && let Expr::Variable(source, ..) = &**value
            {
                locals.insert(*source, Val::Moved);
            }
            locals.insert(target, written);
            Ok(Val::Int(0))
        }
        Expr::PtrNull(..) => Ok(Val::NullPtr),
        Expr::PtrIsNull(pointer) => Ok(Val::Bool(matches!(eval_expr(env, pointer, locals, caller_locals, false)?, Val::NullPtr))),
        Expr::DerefPtr(pointer, ..) => match eval_expr(env, pointer, locals, caller_locals, false)? {
            Val::Ptr(slot) => match locals.get(&slot).cloned() {
                Some(Val::Moved) => Err(trap("reading through a pointer to a moved value", 0, 0)),
                Some(value) => Ok(value),
                None => Err(Flow::Trap("internal: pointer target vanished".to_owned())),
            },
            _ => Err(Flow::Trap("internal: deref of a non-pointer".to_owned())),
        },
        // Native TCP blocks on the OS; the interpreter has no socket layer,
        // so the compiled routes own this surface.
        Expr::TcpListen(..) | Expr::TcpAccept(..) | Expr::TcpConnect(..)
        | Expr::TcpSend(..) | Expr::TcpRecv(..) | Expr::TcpRecvExact(..) | Expr::TcpRecvTimeout(..) | Expr::TcpSetNonblocking(..) | Expr::TcpWaitRead(..) | Expr::TcpTryRecv(..) | Expr::TcpAcceptTimeout(..) | Expr::TcpShutdownWrite(..) | Expr::TcpClose(..) | Expr::TcpPort(..) | Expr::TcpRecvQueued(..)
        | Expr::UdpBind(..) | Expr::UdpPort(..) | Expr::UdpSendTo(..) | Expr::UdpRecvFrom(..) | Expr::UdpRecvTimeout(..) =>
            Err(Flow::Trap("network calls cannot run in the interpreter; run the compiled program".to_owned())),
        Expr::Call(fn_id, args, _) => invoke_call(env, *fn_id, args, locals, caller_locals),
        Expr::FnRef(fid, _) => Ok(Val::FnPtr(*fid)),
        Expr::FnCall(var_id, args, ..) => {
            let val = read_var(locals, caller_locals, *var_id, 0, 0)?;
            invoke_fn_val(env, val, args, locals, caller_locals)
        }
        Expr::FnExprCall(callee, args, ..) => {
            let val = eval_expr(env, callee, locals, caller_locals, false)?;
            invoke_fn_val(env, val, args, locals, caller_locals)
        }
        // ADR-0214: the spawned callable runs to completion here (its capture
        // slots evaluate as by-value arguments, so the interpreter's move
        // markers match the compiled move), and wait reads the stashed value.
        Expr::Spawn(slots, callable, ..) => {
            let mut args = slots.iter().map(|slot| Argument::Value(slot.clone())).collect::<Vec<_>>();
            let outcome = match &**callable {
                Expr::ClosureLit(cid) => {
                    // The borrow captures read the caller's frame through the
                    // same read-only forms the compiled context packages.
                    for (outer_id, hidden) in env.program.ctx.closure_borrow_captures(*cid) {
                        match hidden {
                            Type::StrView => args.push(Argument::View(Expr::Variable(outer_id, Type::String, 0, 0))),
                            _ => args.push(Argument::Borrow(outer_id, matches!(hidden, Type::VectorRef(_)))),
                        }
                    }
                    invoke_call(env, env.program.ctx.closure_fn_id(*cid), &args, locals, caller_locals)
                }
                Expr::Variable(_, Type::Closure(cid), ..) => {
                    for (outer_id, hidden) in env.program.ctx.closure_borrow_captures(*cid) {
                        match hidden {
                            Type::StrView => args.push(Argument::View(Expr::Variable(outer_id, Type::String, 0, 0))),
                            _ => args.push(Argument::Borrow(outer_id, matches!(hidden, Type::VectorRef(_)))),
                        }
                    }
                    invoke_call(env, env.program.ctx.closure_fn_id(*cid), &args, locals, caller_locals)
                }
                Expr::Variable(id, Type::Fn(_), ..) => {
                    let target = match read_var(locals, caller_locals, *id, 0, 0)? {
                        Val::FnPtr(fid) => fid,
                        _ => return Err(Flow::Trap("internal: spawn of a non-function value".to_owned())),
                    };
                    invoke_call(env, target, &args, locals, caller_locals)
                }
                _ => return Err(Flow::Trap("internal: spawn callable shape".to_owned())),
            };
            // A body's failure is recorded and re-raised at wait, so the
            // failure surfaces at the same program point as the compiled
            // backend; process-wide outcomes (exit) still leave immediately.
            let stored = match outcome {
                Ok(value) => Ok(value),
                Err(Flow::Trap(message)) => Err(Flow::Trap(message)),
                Err(other) => return Err(other),
            };
            env.threads.push(Some(stored));
            Ok(Val::Thread(env.threads.len() - 1))
        }
        Expr::Wait(handle, ..) => match eval_expr(env, handle, locals, caller_locals, true)? {
            Val::Thread(seq) => match env.threads[seq].take() {
                Some(Ok(value)) => Ok(value),
                Some(Err(flow)) => Err(flow),
                None => Err(Flow::Trap("internal: thread value already taken".to_owned())),
            },
            _ => Err(Flow::Trap("internal: wait on a non-handle".to_owned())),
        },
        // spec/concurrency.md §8: the cell table is indexed by handle, so a
        // cloned handle reads and writes the same cell.
        Expr::AtomicNew(value) => {
            let seed = match eval_expr(env, value, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_new seed".to_owned())),
            };
            env.atomics.push(seed);
            Ok(Val::Atomic(env.atomics.len() - 1))
        }
        Expr::AtomicLoad(handle) => match eval_expr(env, handle, locals, caller_locals, false)? {
            Val::Atomic(cell) => Ok(Val::Int(env.atomics[cell])),
            _ => Err(Flow::Trap("internal: cell_load on a non-handle".to_owned())),
        },
        Expr::AtomicAdd(handle, value) => {
            let cell = match eval_expr(env, handle, locals, caller_locals, false)? {
                Val::Atomic(cell) => cell,
                _ => return Err(Flow::Trap("internal: cell_add on a non-handle".to_owned())),
            };
            let delta = match eval_expr(env, value, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_add delta".to_owned())),
            };
            let old_value = env.atomics[cell];
            env.atomics[cell] = env.atomics[cell].wrapping_add(delta);
            Ok(Val::Int(old_value))
        }
        Expr::AtomicCas(handle, expect, new) => {
            let cell = match eval_expr(env, handle, locals, caller_locals, false)? {
                Val::Atomic(cell) => cell,
                _ => return Err(Flow::Trap("internal: cell_cas on a non-handle".to_owned())),
            };
            let expected = match eval_expr(env, expect, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_cas expected".to_owned())),
            };
            let replacement = match eval_expr(env, new, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_cas replacement".to_owned())),
            };
            if env.atomics[cell] == expected {
                env.atomics[cell] = replacement;
                Ok(Val::Bool(true))
            } else {
                Ok(Val::Bool(false))
            }
        }
        Expr::SharedNew(value, _) => {
            let v = eval_expr(env, value, locals, caller_locals, false)?;
            env.shared.push(v);
            Ok(Val::Shared(env.shared.len() - 1))
        }
        Expr::SharedGet(handle, _) => match eval_expr(env, handle, locals, caller_locals, false)? {
            Val::Shared(id) => Ok(env.shared[id].clone()),
            _ => Err(Flow::Trap("internal: shared_get on a non-handle".to_owned())),
        },
        Expr::MutexNew => Ok(Val::Mutex),
        Expr::MutexLock(handle) => match eval_expr(env, handle, locals, caller_locals, false)? {
            Val::Mutex => Ok(Val::Guard),
            _ => Err(Flow::Trap("internal: mutex_lock on a non-handle".to_owned())),
        },
        Expr::ChanNew(cap) => {
            let c = match eval_expr(env, cap, locals, caller_locals, false)? {
                Val::Int(n) if n >= 0 => n,
                Val::Int(_) => return Err(Flow::Trap("chan_new capacity must be non-negative".to_owned())),
                _ => return Err(Flow::Trap("internal: chan_new capacity".to_owned())),
            };
            env.chans.push((std::collections::VecDeque::new(), c, false));
            Ok(Val::Chan(env.chans.len() - 1))
        }
        Expr::ExecNew => {
            env.execs.push(std::collections::VecDeque::new());
            Ok(Val::Exec(env.execs.len() - 1))
        }
        Expr::ExecRun(ex) => {
            let eid = match eval_expr(env, ex, locals, caller_locals, false)? {
                Val::Exec(id) => id,
                _ => return Err(Flow::Trap("internal: exec_run on a non-exec".to_owned())),
            };
            let completed = drain_exec_queue(env, eid)?;
            Ok(Val::Int(completed))
        }
        Expr::ScopeNew => {
            env.execs.push(std::collections::VecDeque::new());
            Ok(Val::TaskScope(env.execs.len() - 1))
        }
        Expr::PoolNew(n) => {
            let _ = eval_expr(env, n, locals, caller_locals, false)?;
            env.execs.push(std::collections::VecDeque::new());
            Ok(Val::Pool(env.execs.len() - 1))
        }
        Expr::PoolJoin(p) => {
            let pid = match eval_expr(env, p, locals, caller_locals, false)? {
                Val::Pool(id) => id,
                _ => return Err(Flow::Trap("internal: pool_join on non-pool".to_owned())),
            };
            let completed = drain_exec_queue(env, pid)?;
            Ok(Val::Int(completed))
        }
        Expr::ChanSend(ch, val) => {
            let id = match eval_expr(env, ch, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => return Err(Flow::Trap("internal: chan_send on a non-handle".to_owned())),
            };
            let v = match eval_expr(env, val, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: chan_send value".to_owned())),
            };
            let (buf, _cap, closed) = &mut env.chans[id];
            if *closed {
                Ok(Val::Bool(false))
            } else {
                buf.push_back(v);
                Ok(Val::Bool(true))
            }
        }
        Expr::ChanTrySend(ch, val) => {
            let id = match eval_expr(env, ch, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => return Err(Flow::Trap("internal: chan_try_send on a non-handle".to_owned())),
            };
            let v = match eval_expr(env, val, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: chan_try_send value".to_owned())),
            };
            let (buf, cap, closed) = &mut env.chans[id];
            if *closed || *cap <= 0 || (buf.len() as i64) >= *cap {
                Ok(Val::Bool(false))
            } else {
                buf.push_back(v);
                Ok(Val::Bool(true))
            }
        }
        Expr::ChanRecv(ch) => {
            let id = match eval_expr(env, ch, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => return Err(Flow::Trap("internal: chan_recv on a non-handle".to_owned())),
            };
            let (buf, _cap, _closed) = &mut env.chans[id];
            Ok(Val::Int(buf.pop_front().unwrap_or(0)))
        }
        Expr::ChanSelect(c1, c2) => {
            let id1 = match eval_expr(env, c1, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => return Err(Flow::Trap("internal: chan_select on a non-handle".to_owned())),
            };
            let id2 = match eval_expr(env, c2, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => return Err(Flow::Trap("internal: chan_select on a non-handle".to_owned())),
            };
            // M4.3.05: a closed arm wins over an arm that merely holds a
            // value, so a cancelled receiver returns without consuming.
            let closed1 = env.chans[id1].2;
            let closed2 = env.chans[id2].2;
            let ready1 = !env.chans[id1].0.is_empty();
            let ready2 = !env.chans[id2].0.is_empty();
            if closed1 { Ok(Val::Int(0)) } else if closed2 { Ok(Val::Int(1)) } else if ready1 { Ok(Val::Int(0)) } else if ready2 { Ok(Val::Int(1)) } else { Ok(Val::Int(0)) }
        }
        // Every expression variant is handled above: the interpreter is the
        // differential oracle, so a new variant must add its arm here (the
        // build fails otherwise) instead of silently trapping.
    }
}

pub(super) fn unescape_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('0') => out.push('\0'),
                Some(other) => { out.push('\\'); out.push(other); }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// The runtime's canonical spelling (ADR-37), reproduced so `--interp` prints
// what the compiled program prints: specials are spelled here, a finite value
// takes the shortest precision that round-trips, the shorter of fixed and
// scientific notation wins (ties go to fixed), the exponent marker is
// lowercase with an explicit sign, and a plain integer form gains ".0".
fn format_float(x: f64) -> String {
    if x.is_nan() { return "nan".to_owned(); }
    if x.is_infinite() { return if x < 0.0 { "-inf".to_owned() } else { "inf".to_owned() }; }
    let fixed = if x > -1e17 && x < 1e17 { fixed_float_text(x) } else { None };
    let scientific = scientific_float_text(x);
    let chosen = match (fixed, scientific) {
        // The length comparison is made on the printf spelling, whose
        // exponent always carries at least two digits ("1.23e-04"): a value
        // like 0.000123 ties with the fixed form and stays fixed.
        (Some(fixed), Some((scientific, scientific_len))) => {
            if scientific_len < fixed.len() { scientific } else { fixed }
        }
        (Some(fixed), None) => fixed,
        (None, Some((scientific, _))) => scientific,
        (None, None) => return "nan".to_owned(),
    };
    if !chosen.contains('.') && !chosen.contains('e') {
        return format!("{chosen}.0");
    }
    chosen
}

fn fixed_float_text(x: f64) -> Option<String> {
    for decimals in 0..=17 {
        let mut text = format!("{x:.decimals$}");
        if text.parse::<f64>().ok() != Some(x) { continue; }
        if let Some(dot) = text.find('.') {
            // Keep one fractional digit: "1.0" reads as a float, "1." does not.
            while text.len() > dot + 2 && text.ends_with('0') { text.pop(); }
        }
        return Some(text);
    }
    None
}

/// The printf spelling of the shortest round-tripping scientific form, plus
/// the length it would have as a C `%e` conversion, which is the yardstick the
/// runtime uses when it compares the two forms.
fn scientific_float_text(x: f64) -> Option<(String, usize)> {
    for digits in 1..=17 {
        let raw = format!("{x:.*e}", digits - 1);
        if raw.parse::<f64>().ok() == Some(x) {
            // Rust writes "1.5e-5" / "1e308"; the language always spells the
            // sign and never keeps a leading zero in the exponent.
            let (mantissa, exponent) = raw.split_once('e')?;
            let (sign, digits_text) = match exponent.strip_prefix('-') {
                Some(rest) => ('-', rest),
                None => ('+', exponent.strip_prefix('+').unwrap_or(exponent)),
            };
            let text = format!("{mantissa}e{sign}{digits_text}");
            // "e", the sign, and at least two exponent digits.
            let printf_len = mantissa.len() + 2 + digits_text.len().max(2);
            return Some((text, printf_len));
        }
    }
    None
}

/// The platform message a hosted call reports. The C runtime hands back
/// `strerror` text, which is the POSIX spelling and never localized; Rust's
/// `io::Error` text follows the host locale, so the kinds the language
/// classifies are spelled here and the rest keep the host text.
fn os_error_text(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "No such file or directory".to_owned(),
        std::io::ErrorKind::PermissionDenied => "Permission denied".to_owned(),
        std::io::ErrorKind::AlreadyExists => "File exists".to_owned(),
        _ => error.to_string(),
    }
}

pub(super) fn format_val(val: &Val) -> String {
    match val {
        Val::Int(n) => n.to_string(),
        Val::I8(n) => n.to_string(),
        Val::I16(n) => n.to_string(),
        Val::I32(n) => n.to_string(),
        Val::Isize(n) => n.to_string(),
        Val::U8(n) => n.to_string(),
        Val::U16(n) => n.to_string(),
        Val::U32(n) => n.to_string(),
        Val::U64(n) => n.to_string(),
        Val::Usize(n) => n.to_string(),
        Val::Bool(b) => if *b { "true".to_owned() } else { "false".to_owned() },
        Val::Char(c) => c.to_string(),
        Val::Unit => "()".to_owned(),
        Val::Str(s) => s.clone(),
        Val::F32(x) => format_float(*x as f64),
        Val::Float(x) => format_float(*x),
        _ => "<val>".to_owned(),
    }
}

fn eval_scalar_cast(from: &Type, to: &Type, value: Val, line: usize, col: usize) -> Result<Val, Flow> {
    match (from, to, &value) {
        (Type::Char, Type::Int(IntTy::U32), Val::Char(c)) => return Ok(Val::U32(*c as u32)),
        (Type::Int(IntTy::U32), Type::Char, Val::U32(v)) => {
            return char::from_u32(*v)
                .map(Val::Char)
                .ok_or_else(|| trap("invalid Unicode scalar value", line, col));
        }
        (Type::Ptr(_) | Type::PtrMut(_), Type::Int(IntTy::Usize), Val::Ptr(slot)) => {
            return Ok(Val::Usize(slot.wrapping_add(0x1000)));
        }
        (Type::Float(FloatTy::F32), Type::Float(FloatTy::F64), Val::F32(x)) => return Ok(Val::Float(*x as f64)),
        (Type::Float(FloatTy::F64), Type::Float(FloatTy::F32), Val::Float(x)) => return Ok(Val::F32(*x as f32)),
        (Type::Float(FloatTy::F32), Type::Float(FloatTy::F32), Val::F32(x)) => return Ok(Val::F32(*x)),
        (Type::Float(FloatTy::F64), Type::Float(FloatTy::F64), Val::Float(x)) => return Ok(Val::Float(*x)),
        _ => {}
    }
    if let Type::Float(ft) = to {
        let as_f64 = match (from, &value) {
            (Type::Int(IntTy::I64), Val::Int(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::I8), Val::I8(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::I16), Val::I16(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::I32), Val::I32(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::Isize), Val::Isize(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::U8), Val::U8(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::U16), Val::U16(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::U32), Val::U32(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::U64), Val::U64(n)) => Some((*n as f64, *n as f32)),
            (Type::Int(IntTy::Usize), Val::Usize(n)) => Some((*n as f64, *n as f32)),
            _ => None,
        };
        if let Some((v64, v32)) = as_f64 {
            return Ok(match ft {
                FloatTy::F64 => Val::Float(v64),
                FloatTy::F32 => Val::F32(v32),
            });
        }
    }
    let bits: Option<u64> = match (from, &value) {
        (Type::Int(IntTy::I64), Val::Int(n)) => Some(*n as u64),
        (Type::Int(IntTy::I8), Val::I8(n)) => Some(*n as i64 as u64),
        (Type::Int(IntTy::I16), Val::I16(n)) => Some(*n as i64 as u64),
        (Type::Int(IntTy::I32), Val::I32(n)) => Some(*n as i64 as u64),
        (Type::Int(IntTy::Isize), Val::Isize(n)) => Some(*n as i64 as u64),
        (Type::Int(IntTy::U8), Val::U8(n)) => Some(*n as u64),
        (Type::Int(IntTy::U16), Val::U16(n)) => Some(*n as u64),
        (Type::Int(IntTy::U32), Val::U32(n)) => Some(*n as u64),
        (Type::Int(IntTy::U64), Val::U64(n)) => Some(*n),
        (Type::Int(IntTy::Usize), Val::Usize(n)) => Some(*n as u64),
        _ => None,
    };
    if let Some(b) = bits {
        return match to {
            Type::Int(IntTy::I64) => Ok(Val::Int(b as i64)),
            Type::Int(IntTy::I8) => Ok(Val::I8(b as i8)),
            Type::Int(IntTy::I16) => Ok(Val::I16(b as i16)),
            Type::Int(IntTy::I32) => Ok(Val::I32(b as i32)),
            Type::Int(IntTy::Isize) => Ok(Val::Isize(b as i64 as isize)),
            Type::Int(IntTy::U8) => Ok(Val::U8(b as u8)),
            Type::Int(IntTy::U16) => Ok(Val::U16(b as u16)),
            Type::Int(IntTy::U32) => Ok(Val::U32(b as u32)),
            Type::Int(IntTy::U64) => Ok(Val::U64(b)),
            Type::Int(IntTy::Usize) => Ok(Val::Usize(b as usize)),
            _ => Err(Flow::Trap(format!("internal: scalar cast on {value:?}"))),
        };
    }
    if let (Type::Float(FloatTy::F64), Type::Int(ity), Val::Float(x)) = (from, to, &value) {
        let out_of_range = !x.is_finite()
            || match ity {
                IntTy::I8 => *x <= -129.0 || *x >= 128.0,
                IntTy::U8 => *x <= -1.0 || *x >= 256.0,
                IntTy::I16 => *x <= -32769.0 || *x >= 32768.0,
                IntTy::U16 => *x <= -1.0 || *x >= 65536.0,
                IntTy::I32 => *x <= -2147483649.0 || *x >= 2147483648.0,
                IntTy::U32 => *x <= -1.0 || *x >= 4294967296.0,
                IntTy::I64 | IntTy::Isize => *x < -9223372036854775808.0 || *x >= 9223372036854775808.0,
                IntTy::U64 | IntTy::Usize => *x <= -1.0 || *x >= 18446744073709551616.0,
            };
        if out_of_range {
            return Err(trap("float-to-integer cast out of range", line, col));
        }
        return Ok(match ity {
            IntTy::I8 => Val::I8(*x as i8),
            IntTy::U8 => Val::U8(*x as u8),
            IntTy::I16 => Val::I16(*x as i16),
            IntTy::U16 => Val::U16(*x as u16),
            IntTy::I32 => Val::I32(*x as i32),
            IntTy::U32 => Val::U32(*x as u32),
            IntTy::I64 => Val::Int(*x as i64),
            IntTy::Isize => Val::Isize(*x as isize),
            IntTy::U64 => Val::U64(*x as u64),
            IntTy::Usize => Val::Usize(*x as usize),
        });
    }
    if let (Type::Float(FloatTy::F32), Type::Int(ity), Val::F32(x)) = (from, to, &value) {
        let out_of_range = !x.is_finite()
            || match ity {
                IntTy::I8 => *x <= -129.0f32 || *x >= 128.0f32,
                IntTy::U8 => *x <= -1.0f32 || *x >= 256.0f32,
                IntTy::I16 => *x <= -32769.0f32 || *x >= 32768.0f32,
                IntTy::U16 => *x <= -1.0f32 || *x >= 65536.0f32,
                IntTy::I32 => *x < -2147483648.0f32 || *x >= 2147483648.0f32,
                IntTy::U32 => *x <= -1.0f32 || *x >= 4294967296.0f32,
                IntTy::I64 | IntTy::Isize => *x < -9223372036854775808.0f32 || *x >= 9223372036854775808.0f32,
                IntTy::U64 | IntTy::Usize => *x <= -1.0f32 || *x >= 18446744073709551616.0f32,
            };
        if out_of_range {
            return Err(trap("float-to-integer cast out of range", line, col));
        }
        return Ok(match ity {
            IntTy::I8 => Val::I8(*x as i8),
            IntTy::U8 => Val::U8(*x as u8),
            IntTy::I16 => Val::I16(*x as i16),
            IntTy::U16 => Val::U16(*x as u16),
            IntTy::I32 => Val::I32(*x as i32),
            IntTy::U32 => Val::U32(*x as u32),
            IntTy::I64 => Val::Int(*x as i64),
            IntTy::Isize => Val::Isize(*x as isize),
            IntTy::U64 => Val::U64(*x as u64),
            IntTy::Usize => Val::Usize(*x as usize),
        });
    }
    Err(Flow::Trap(format!("internal: scalar cast on {value:?}")))
}

trait WidthInt: Copy + Ord + Eq {
    const ZERO: Self;
    fn checked_add(self, rhs: Self) -> Option<Self>;
    fn checked_sub(self, rhs: Self) -> Option<Self>;
    fn checked_mul(self, rhs: Self) -> Option<Self>;
    fn checked_div(self, rhs: Self) -> Option<Self>;
    fn checked_rem(self, rhs: Self) -> Option<Self>;
    fn checked_neg(self) -> Option<Self>;
    fn wrapping_add(self, rhs: Self) -> Self;
    fn wrapping_sub(self, rhs: Self) -> Self;
    fn wrapping_mul(self, rhs: Self) -> Self;
    fn wrapping_neg(self) -> Self;
    fn saturating_add(self, rhs: Self) -> Self;
    fn saturating_sub(self, rhs: Self) -> Self;
    fn saturating_mul(self, rhs: Self) -> Self;
    fn bit_or(self, rhs: Self) -> Self;
    fn bit_xor(self, rhs: Self) -> Self;
    fn bit_and(self, rhs: Self) -> Self;
    fn wrapping_shl(self, rhs: u32) -> Self;
    fn wrapping_shr(self, rhs: u32) -> Self;
    fn valid_shift(self) -> Option<u32>;
    fn from_val(val: &Val) -> Option<Self>;
    fn into_val(self) -> Val;
}

macro_rules! impl_width_int {
    ($ty:ty, $variant:ident, signed) => {
        impl WidthInt for $ty {
            const ZERO: Self = 0;
            fn checked_add(self, rhs: Self) -> Option<Self> { <$ty>::checked_add(self, rhs) }
            fn checked_sub(self, rhs: Self) -> Option<Self> { <$ty>::checked_sub(self, rhs) }
            fn checked_mul(self, rhs: Self) -> Option<Self> { <$ty>::checked_mul(self, rhs) }
            fn checked_div(self, rhs: Self) -> Option<Self> { <$ty>::checked_div(self, rhs) }
            fn checked_rem(self, rhs: Self) -> Option<Self> { <$ty>::checked_rem(self, rhs) }
            fn checked_neg(self) -> Option<Self> { <$ty>::checked_neg(self) }
            fn wrapping_add(self, rhs: Self) -> Self { <$ty>::wrapping_add(self, rhs) }
            fn wrapping_sub(self, rhs: Self) -> Self { <$ty>::wrapping_sub(self, rhs) }
            fn wrapping_mul(self, rhs: Self) -> Self { <$ty>::wrapping_mul(self, rhs) }
            fn wrapping_neg(self) -> Self { <$ty>::wrapping_neg(self) }
            fn saturating_add(self, rhs: Self) -> Self { <$ty>::saturating_add(self, rhs) }
            fn saturating_sub(self, rhs: Self) -> Self { <$ty>::saturating_sub(self, rhs) }
            fn saturating_mul(self, rhs: Self) -> Self { <$ty>::saturating_mul(self, rhs) }
            fn bit_or(self, rhs: Self) -> Self { self | rhs }
            fn bit_xor(self, rhs: Self) -> Self { self ^ rhs }
            fn bit_and(self, rhs: Self) -> Self { self & rhs }
            fn wrapping_shl(self, rhs: u32) -> Self { <$ty>::wrapping_shl(self, rhs) }
            fn wrapping_shr(self, rhs: u32) -> Self { <$ty>::wrapping_shr(self, rhs) }
            fn valid_shift(self) -> Option<u32> {
                (self >= 0 && (self as u64) < (<$ty>::BITS as u64)).then_some(self as u32)
            }
            fn from_val(val: &Val) -> Option<Self> {
                if let Val::$variant(v) = val { Some(*v) } else { None }
            }
            fn into_val(self) -> Val { Val::$variant(self) }
        }
    };
    ($ty:ty, $variant:ident, unsigned) => {
        impl WidthInt for $ty {
            const ZERO: Self = 0;
            fn checked_add(self, rhs: Self) -> Option<Self> { <$ty>::checked_add(self, rhs) }
            fn checked_sub(self, rhs: Self) -> Option<Self> { <$ty>::checked_sub(self, rhs) }
            fn checked_mul(self, rhs: Self) -> Option<Self> { <$ty>::checked_mul(self, rhs) }
            fn checked_div(self, rhs: Self) -> Option<Self> { <$ty>::checked_div(self, rhs) }
            fn checked_rem(self, rhs: Self) -> Option<Self> { <$ty>::checked_rem(self, rhs) }
            fn checked_neg(self) -> Option<Self> { None }
            fn wrapping_add(self, rhs: Self) -> Self { <$ty>::wrapping_add(self, rhs) }
            fn wrapping_sub(self, rhs: Self) -> Self { <$ty>::wrapping_sub(self, rhs) }
            fn wrapping_mul(self, rhs: Self) -> Self { <$ty>::wrapping_mul(self, rhs) }
            fn wrapping_neg(self) -> Self { <$ty>::wrapping_neg(self) }
            fn saturating_add(self, rhs: Self) -> Self { <$ty>::saturating_add(self, rhs) }
            fn saturating_sub(self, rhs: Self) -> Self { <$ty>::saturating_sub(self, rhs) }
            fn saturating_mul(self, rhs: Self) -> Self { <$ty>::saturating_mul(self, rhs) }
            fn bit_or(self, rhs: Self) -> Self { self | rhs }
            fn bit_xor(self, rhs: Self) -> Self { self ^ rhs }
            fn bit_and(self, rhs: Self) -> Self { self & rhs }
            fn wrapping_shl(self, rhs: u32) -> Self { <$ty>::wrapping_shl(self, rhs) }
            fn wrapping_shr(self, rhs: u32) -> Self { <$ty>::wrapping_shr(self, rhs) }
            fn valid_shift(self) -> Option<u32> {
                ((self as u64) < (<$ty>::BITS as u64)).then_some(self as u32)
            }
            fn from_val(val: &Val) -> Option<Self> {
                if let Val::$variant(v) = val { Some(*v) } else { None }
            }
            fn into_val(self) -> Val { Val::$variant(self) }
        }
    };
}

impl_width_int!(i8, I8, signed);
impl_width_int!(i16, I16, signed);
impl_width_int!(i32, I32, signed);
impl_width_int!(i64, Int, signed);
impl_width_int!(isize, Isize, signed);
impl_width_int!(u8, U8, unsigned);
impl_width_int!(u16, U16, unsigned);
impl_width_int!(u32, U32, unsigned);
impl_width_int!(u64, U64, unsigned);
impl_width_int!(usize, Usize, unsigned);

fn dispatch_int_method(kind: IntMethodKind, recv: Val, rhs: Option<Val>, result_ty: &Type) -> Result<Val, Flow> {
    match recv {
        Val::Int(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::I8(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::I16(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::I32(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::Isize(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::U8(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::U16(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::U32(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::U64(x) => eval_int_method(kind, x, rhs, result_ty),
        Val::Usize(x) => eval_int_method(kind, x, rhs, result_ty),
        _ => Err(Flow::Trap("internal: integer method on non-integer".to_owned())),
    }
}

fn eval_int_method<T: WidthInt>(kind: IntMethodKind, x: T, rhs: Option<Val>, result_ty: &Type) -> Result<Val, Flow> {
    let option_val = |opt: Option<T>| -> Result<Val, Flow> {
        let Type::Enum(_, eid) = result_ty else {
            return Err(Flow::Trap("internal: checked_* result not enum".to_owned()));
        };
        Ok(match opt {
            Some(v) => Val::Enum(*eid, 0, vec![v.into_val()]),
            None => Val::Enum(*eid, 1, Vec::new()),
        })
    };
    let get_rhs = || -> Result<T, Flow> {
        rhs.as_ref()
            .and_then(T::from_val)
            .ok_or_else(|| Flow::Trap("internal: integer method rhs mismatch".to_owned()))
    };
    match kind {
        IntMethodKind::WrappingAdd => Ok(x.wrapping_add(get_rhs()?).into_val()),
        IntMethodKind::WrappingSub => Ok(x.wrapping_sub(get_rhs()?).into_val()),
        IntMethodKind::WrappingMul => Ok(x.wrapping_mul(get_rhs()?).into_val()),
        IntMethodKind::WrappingNeg => Ok(x.wrapping_neg().into_val()),
        IntMethodKind::SaturatingAdd => Ok(x.saturating_add(get_rhs()?).into_val()),
        IntMethodKind::SaturatingSub => Ok(x.saturating_sub(get_rhs()?).into_val()),
        IntMethodKind::SaturatingMul => Ok(x.saturating_mul(get_rhs()?).into_val()),
        IntMethodKind::CheckedAdd => option_val(x.checked_add(get_rhs()?)),
        IntMethodKind::CheckedSub => option_val(x.checked_sub(get_rhs()?)),
        IntMethodKind::CheckedMul => option_val(x.checked_mul(get_rhs()?)),
        IntMethodKind::CheckedDiv => option_val(x.checked_div(get_rhs()?)),
        IntMethodKind::CheckedRem => option_val(x.checked_rem(get_rhs()?)),
        IntMethodKind::CheckedNeg => option_val(x.checked_neg()),
    }
}

fn eval_width_binop<T: WidthInt>(x: T, y: T, op: &Kind, line: usize, col: usize) -> Result<Val, Flow> {
    match op {
        Kind::Plus => x.checked_add(y).map(T::into_val).ok_or_else(|| trap("integer overflow", line, col)),
        Kind::Minus => x.checked_sub(y).map(T::into_val).ok_or_else(|| trap("integer overflow", line, col)),
        Kind::Star => x.checked_mul(y).map(T::into_val).ok_or_else(|| trap("integer overflow", line, col)),
        Kind::Slash => {
            if y == T::ZERO { return Err(trap("division by zero", line, col)); }
            x.checked_div(y).map(T::into_val).ok_or_else(|| trap("integer overflow", line, col))
        }
        Kind::Percent => {
            if y == T::ZERO { return Err(trap("division by zero", line, col)); }
            x.checked_rem(y).map(T::into_val).ok_or_else(|| trap("integer overflow", line, col))
        }
        Kind::Pipe => Ok(x.bit_or(y).into_val()),
        Kind::Caret => Ok(x.bit_xor(y).into_val()),
        Kind::Amp => Ok(x.bit_and(y).into_val()),
        Kind::Shl => {
            let s = y.valid_shift().ok_or_else(|| trap("shift count out of range", line, col))?;
            Ok(x.wrapping_shl(s).into_val())
        }
        Kind::Shr => {
            let s = y.valid_shift().ok_or_else(|| trap("shift count out of range", line, col))?;
            Ok(x.wrapping_shr(s).into_val())
        }
        Kind::EqEq => Ok(Val::Bool(x == y)),
        Kind::NotEq => Ok(Val::Bool(x != y)),
        Kind::Less => Ok(Val::Bool(x < y)),
        Kind::LessEq => Ok(Val::Bool(x <= y)),
        Kind::Greater => Ok(Val::Bool(x > y)),
        Kind::GreaterEq => Ok(Val::Bool(x >= y)),
        _ => Err(Flow::Trap("internal: int op".to_owned())),
    }
}
