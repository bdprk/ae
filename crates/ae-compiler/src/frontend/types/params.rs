//! Pointer, borrow, array/slice, and callable signature type annotations.

use super::*;

impl Parser<'_> {
    // `*const T` / `*mut T` in a type annotation. The pointee is any named
    // type the cast grammar accepts; the pointer itself is an untracked
    // address (ADR-0207), so the declaration check stays the C-ABI shape
    // test — the pointee's ownership is the deref-side's problem (U11).
    pub(in crate::frontend) fn pointer_type(&mut self) -> Result<Type, ae_span::Diagnostic> {
        let (mutable, pointee) = self.pointer_pointee(None)?;
        let id = self.tables.ctx.intern_pointee(pointee);
        Ok(if mutable { Type::PtrMut(id) } else { Type::Ptr(id) })
    }

    pub(in crate::frontend) fn pointer_cast_pointee(&mut self, required: Option<bool>) -> Result<(bool, Type), ae_span::Diagnostic> {
        if let Some(mutable) = self.shared_pointer_cast_qualifier()
            && (required.is_none() || required == Some(mutable)) {
                self.cursor.pos += 2;
                return Ok((mutable, self.named_type()?));
            }
        self.pointer_pointee(required)
    }

    fn pointer_pointee(&mut self, required: Option<bool>) -> Result<(bool, Type), ae_span::Diagnostic> {
        self.take(Kind::Star)?;
        let mutable = if let Some(required) = required {
            self.take(if required { Kind::Mut } else { Kind::Const })?;
            required
        } else {
            let mutable = ae_syntax::declaration::pointer_mutability(
                &self.cursor.file, self.cursor.source, &self.cursor.tokens[self.cursor.pos],
            )?;
            self.cursor.pos += 1;
            mutable
        };
        Ok((mutable, self.named_type()?))
    }

    pub(in crate::frontend) fn parse_vector_element_type(&mut self) -> Result<Type, ae_span::Diagnostic> {
        self.cursor.pos += 1;
        let elem_ty = self.named_type()?;
        self.take(Kind::RBracket)?;
        if !self.is_vector_element_type(elem_ty) {
            return Err(self.fail("vec[T] element type must be string, a Copy type, an owned struct, or a vec"));
        }
        Ok(elem_ty)
    }

    pub(in crate::frontend) fn is_array_element_type(&self, ty: Type) -> bool {
        match ty {
            Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char
            | Type::Fn(_) | Type::Ptr(_) | Type::PtrMut(_) => true,
            Type::Struct(sid) => self.tables.structs[sid].is_copy,
            Type::Enum(_, eid) => self.tables.enums[eid].is_copy,
            _ => false,
        }
    }

    /// A `vec[T]` element may be a string (its own family), any Copy value
    /// type, an owned struct or map (stored by value, released through the
    /// drop hook), or a nested vector (ADR-0235 slices 4-5). Owned enums wait
    /// for an opaque enum view shape.
    pub(in crate::frontend) fn is_vector_element_type(&self, ty: Type) -> bool {
        ty == Type::String
            || self.is_array_element_type(ty)
            || matches!(ty, Type::Vector(_) | Type::MapOf(_))
            || matches!(ty, Type::DynTrait(_))
            || matches!(ty, Type::Struct(sid) if !self.tables.structs[sid].is_copy)
    }

    // Arrays are borrowed read-only; strings and scalars pass by value.
    pub(in crate::frontend) fn callable_parameter_type(&mut self) -> Result<Type, ae_span::Diagnostic> {
        if *self.current() != Kind::Amp {
            return self.named_type();
        }
        let ty = self.parameter_type()?;
        if matches!(ty, Type::StrView | Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_) | Type::ArrayOf(..) | Type::Slice(_)) {
            Ok(ty)
        } else {
            Err(self.fail("unsupported borrowed parameter type for a callable"))
        }
    }

    pub(in crate::frontend) fn parameter_type(&mut self) -> Result<Type, ae_span::Diagnostic> {
        // `*const T` / `*mut T` in a type annotation (M2.12 slice 4's
        // c_abi_shape already advertises the pointer forms; until now pointer
        // types were only born in the cast grammar, so no annotation could
        // spell one — extern "C" signatures return raw pointers, which
        // ADR-0208's allocator bridge needs).
        if *self.current() == Kind::Star {
            return self.pointer_type();
        }
        if *self.current() == Kind::Amp {
            let amp_offset = self.cursor.tokens[self.cursor.pos].offset;
            self.cursor.pos += 1;
            // `&T` is resolved when a generic function is instantiated: the
            // type parameter already stands for one concrete type, so this is
            // just a spelling for one of the three borrows below. No lifetime
            // or new borrow kind is introduced (ADR-35).
            let parameter: Option<(String, Type)> = match self.current() {
                Kind::Ident(name) => self.sig.subst.get(name).map(|&ty| (name.clone(), ty)),
                _ => None,
            };
            if let Some((name, concrete)) = parameter {
                self.cursor.pos += 1;
                return match concrete {
                    Type::String => Ok(Type::StrView),
                    Type::Vector(id) => Ok(Type::VectorRef(id)),
                    Type::Struct(sid) => Ok(Type::StructRef(sid)),
                    _ => Err(self.error_at(amp_offset, &format!(
                        "'&{name}' is '{}' here, which has no read-only borrow; only string, vec, vec[string] and vec[f64] can be borrowed",
                        concrete.name(self.tables.ctx)))),
                };
            }
            if matches!(self.current(), Kind::Ident(name) if name == "string") {
                // &string borrows a string read-only for the duration of the
                // call: no move, no copy, and it binds as an ordinary view.
                self.cursor.pos += 1;
                return Ok(Type::StrView);
            }
            if matches!(self.current(), Kind::Ident(name) if name == "vec" || name == "Vec") {
                self.cursor.pos += 1;
                if *self.current() == Kind::LBracket {
                    let elem_ty = self.parse_vector_element_type()?;
                    return Ok(Type::VectorRef(self.tables.ctx.intern_vector_elem(elem_ty)));
                }
                return Ok(Type::VectorRef(self.tables.ctx.intern_vector_elem(Type::Int(IntTy::I64))));
            }
            // `&mut Type` (ADR-0185) is the exclusive mutable borrow of a
            // user struct: the callee may write fields through the pointer,
            // and the caller may hold no other borrow of the struct while
            // the call runs.
            if *self.current() == Kind::Mut {
                self.cursor.pos += 1;
                // `&mut [T]` is a mutable slice (ADR-0236 rung 4): the callee
                // may store elements through the fat pointer.
                if *self.current() == Kind::LBracket {
                    self.cursor.pos += 1;
                    let elem_ty = self.named_type()?;
                    if *self.current() != Kind::RBracket {
                        return Err(self.fail("a mutable slice is written '&mut [T]'; fixed arrays stay read-only"));
                    }
                    self.cursor.pos += 1;
                    if !self.is_vector_element_type(elem_ty) {
                        return Err(self.fail("slice elements must be string, a value type, an owned struct, or a vec"));
                    }
                    return Ok(Type::SliceMut(self.tables.ctx.intern_slice_elem(elem_ty)));
                }
                let borrowed = match self.current() {
                    Kind::Ident(text) => text.clone(),
                    _ => return Err(self.fail("'&mut' must be followed by a struct type")),
                };
                if let Some(&concrete) = self.sig.subst.get(borrowed.as_str()) {
                    if let Type::Struct(sid) = concrete {
                        self.cursor.pos += 1;
                        return Ok(Type::StructMut(sid));
                    }
                    return Err(self.error_at(amp_offset, &format!(
                        "'&mut {borrowed}' borrows a struct mutably, but '{borrowed}' is '{}' here; only user structs can be borrowed mutably",
                        concrete.name(self.tables.ctx))));
                }
                if let Some(&sid) = self.tables.struct_names.get(borrowed.as_str()) {
                    let def = &self.tables.structs[sid];
                    self.require_public("struct", &def.name.clone(), &def.file.clone(), def.public)?;
                    self.cursor.pos += 1;
                    return Ok(Type::StructMut(sid));
                }
                if let Some(&gid) = self.tables.generics.struct_names.get(borrowed.as_str()) {
                    let offset = self.cursor.tokens[self.cursor.pos].offset;
                    self.cursor.pos += 1;
                    if *self.current() != Kind::LBracket {
                        return Err(self.fail(&format!("'&mut {borrowed}' is a generic struct; write its type arguments, e.g. &mut {borrowed}[string]")));
                    }
                    self.cursor.pos += 1;
                    let args = self.read_type_arguments(Self::named_type)?;
                    self.take(Kind::RBracket)?;
                    let sid = self.instantiate_struct(gid, args, offset)?;
                    let def = &self.tables.structs[sid];
                    self.require_public("struct", &def.name.clone(), &def.file.clone(), def.public)?;
                    return Ok(Type::StructMut(sid));
                }
                // `&mut map[K, V]` (ADR-0245): the map families carry their
                // mutability in the header pointer itself (the map calls'
                // mutating forms cast), so the mut spelling is an alias for
                // the read borrow — the map surface has no separate
                // exclusive-borrow model.
                if (borrowed == "map" || borrowed == "Map") && self.cursor.tokens.get(self.cursor.pos + 1).map(|tok| &tok.kind) == Some(&Kind::LBracket) {
                    self.cursor.pos += 1;
                    self.take(Kind::LBracket)?;
                    let key = self.named_type()?;
                    self.take(Kind::Comma)?;
                    let value = self.named_type()?;
                    self.take(Kind::RBracket)?;
                    return Ok(Type::MapRef(self.tables.ctx.intern_map_types(key, value)));
                }
                return Err(self.error_at(amp_offset, &format!(
                    "'&mut {borrowed}' borrows a struct mutably, but '{borrowed}' is {}; only user structs can be borrowed mutably",
                    if self.tables.struct_names.contains_key(borrowed.as_str()) || self.tables.generics.struct_names.contains_key(borrowed.as_str()) { "a struct" } else { "not a struct" })));
            }
            if matches!(self.current(), Kind::Ident(name) if name == "mut") {
                return Err(self.error_at(amp_offset,
                    "'&mut' does not exist yet: struct borrows are read-only, so a method that needs to mutate takes 'self' by value"));
            }
            if matches!(self.current(), Kind::Ident(_)) {
                // `&Struct` (ADR-0184) borrows a user struct read-only: the
                // callee reads fields through a pointer and the borrow's
                // lifetime is the call, the same contract the container
                // borrows already give. A generic instantiation borrows its
                // own instantiation, e.g. `&Pair[string, i64]`.
                let borrowed = match self.current() {
                    Kind::Ident(text) => text.clone(),
                    _ => unreachable!("the enclosing guard checked for an identifier"),
                };
                if let Some(&sid) = self.tables.struct_names.get(borrowed.as_str()) {
                    let def = &self.tables.structs[sid];
                    self.require_public("struct", &def.name.clone(), &def.file.clone(), def.public)?;
                    self.cursor.pos += 1;
                    return Ok(Type::StructRef(sid));
                }
                if let Some(&gid) = self.tables.generics.struct_names.get(borrowed.as_str()) {
                    let offset = self.cursor.tokens[self.cursor.pos].offset;
                    self.cursor.pos += 1;
                    if *self.current() != Kind::LBracket {
                        return Err(self.fail(&format!("'&{borrowed}' is a generic struct; write its type arguments, e.g. &{borrowed}[string]")));
                    }
                    self.cursor.pos += 1;
                    let args = self.read_type_arguments(Self::named_type)?;
                    self.take(Kind::RBracket)?;
                    let sid = self.instantiate_struct(gid, args, offset)?;
                    let def = &self.tables.structs[sid];
                    self.require_public("struct", &def.name.clone(), &def.file.clone(), def.public)?;
                    return Ok(Type::StructRef(sid));
                }
                // `&map[K, V]` (ADR-0245) borrows a map read-only: the callee
                // reads and mutates through the pointer the map calls consume
                // directly, with the borrow's lifetime the call's — the same
                // contract `&vec` gives vectors.
                if (borrowed == "map" || borrowed == "Map") && self.cursor.tokens.get(self.cursor.pos + 1).map(|tok| &tok.kind) == Some(&Kind::LBracket) {
                    self.cursor.pos += 1;
                    self.take(Kind::LBracket)?;
                    let key = self.named_type()?;
                    self.take(Kind::Comma)?;
                    let value = self.named_type()?;
                    self.take(Kind::RBracket)?;
                    return Ok(Type::MapRef(self.tables.ctx.intern_map_types(key, value)));
                }
                return Err(self.error_at(amp_offset,
                    "unsupported borrow type; write &string, &vec, &vec[string], &vec[f64], &Struct, &[i64; N], &mut [T], or &T inside a generic function"));
            }
            self.take(Kind::LBracket)?;
            let elem_ty = self.named_type()?;
            // `&[T]` is a slice (ADR-0236); `&[T; N]` keeps its length.
            if *self.current() == Kind::RBracket {
                self.cursor.pos += 1;
                if !self.is_vector_element_type(elem_ty) {
                    return Err(self.fail("slice elements must be string, a value type, an owned struct, or a vec"));
                }
                return Ok(Type::Slice(self.tables.ctx.intern_slice_elem(elem_ty)));
            }
            if !self.is_array_element_type(elem_ty) {
                return Err(self.fail("array elements must be a Copy non-borrow type"));
            }
            self.take(Kind::Semi)?;
            let len = match self.current() {
                Kind::Number(n) if *n >= 1 && *n <= 4096 => *n as usize,
                _ => return Err(self.fail("array parameter length must be between 1 and 4096")),
            };
            self.cursor.pos += 1; self.take(Kind::RBracket)?;
            Ok(Type::ArrayOf(self.tables.ctx.intern_array_elem(elem_ty), len))
        } else {
            self.named_type()
        }
    }

    pub(in crate::frontend) fn parse_callable_sig(&mut self) -> Result<usize, ae_span::Diagnostic> {
        self.take(Kind::LParen)?;
        let mut params = Vec::new();
        if *self.current() != Kind::RParen {
            loop {
                if params.len() >= 8 { return Err(self.fail("function type parameter limit exceeded (8)")); }
                params.push(self.callable_parameter_type()?);
                if *self.current() != Kind::Comma { break; }
                self.cursor.pos += 1;
            }
        }
        self.take(Kind::RParen)?;
        let ret = if *self.current() == Kind::Arrow {
            self.cursor.pos += 1;
            self.return_annotation()?
        } else {
            Type::Unit
        };
        if matches!(ret, Type::StructRef(_) | Type::StructMut(_)) {
            return Err(self.fail("a function type cannot return a borrow"));
        }
        Ok(self.tables.ctx.intern_fn_sig(params, ret))
    }

    pub(in crate::frontend) fn parse_callable_bound(&mut self) -> Result<(CallableKind, usize), ae_span::Diagnostic> {
        let label = self.identifier()?;
        let kind = match label.as_str() {
            "Fn" => CallableKind::Fn,
            "FnMut" => CallableKind::FnMut,
            "FnOnce" => CallableKind::FnOnce,
            _ => return Err(self.fail("expected 'Fn', 'FnMut', or 'FnOnce' after 'impl'")),
        };
        let sig = self.parse_callable_sig()?;
        Ok((kind, sig))
    }

    pub(in crate::frontend) fn return_annotation(&mut self) -> Result<Type, ae_span::Diagnostic> {
        // No borrow can be returned: a borrow of a parameter would outlive the
        // callee's frame, and a borrow of a local would outlive the local.
        // (ADR-0184) Returning a value is always sound, and callers re-borrow.
        if *self.current() == Kind::Amp {
            return Err(self.fail("a function cannot return a borrow; return an owned value and let callers borrow it themselves"));
        }
        // A raw pointer return is an untracked address (ADR-0207) — the C-ABI
        // shape test, not the borrow rules, decides whether it may cross.
        if *self.current() == Kind::Star {
            return self.pointer_type();
        }
        self.named_type()
    }
}
