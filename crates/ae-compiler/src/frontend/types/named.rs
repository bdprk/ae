//! Named type parsing and scalar type spelling resolution.

use super::*;

pub(in crate::frontend) fn scalar_type(name: &str) -> Option<Type> {
    ae_ty::Scalar::from_spelling(name).map(|scalar| scalar.ty())
}

impl Parser<'_> {
    pub(in crate::frontend) fn read_type_arguments(
        &mut self,
        parse_type: impl FnMut(&mut Self) -> Result<Type, ae_span::Diagnostic>,
    ) -> Result<Vec<Type>, ae_span::Diagnostic> {
        let mut parse_type = parse_type;
        ae_syntax::parse_comma_list(
            self,
            |parser, _| parse_type(parser),
            |parser| {
                if *parser.current() != Kind::Comma {
                    return false;
                }
                parser.cursor.pos += 1;
                true
            },
        )
    }

    pub(in crate::frontend) fn named_type(&mut self) -> Result<Type, ae_span::Diagnostic> {
        if *self.current() == Kind::LParen {
            self.cursor.pos += 1;
            self.take(Kind::RParen)?;
            return Ok(Type::Unit);
        }
        // `fn(T, U) -> R` (or `fn(T, U)` defaulting to `()`): a storable
        // function pointer value.
        if *self.current() == Kind::Fn {
            self.cursor.pos += 1;
            let sig = self.parse_callable_sig()?;
            return Ok(Type::Fn(sig));
        }
        if matches!(self.current(), Kind::Ident(text) if text == "dyn") {
            let offset = self.cursor.tokens[self.cursor.pos].offset;
            self.cursor.pos += 1;
            let trait_name = self.identifier()?;
            let Some(&tid) = self.tables.generics.trait_names.get(&trait_name) else {
                return Err(self.error_at(offset, &format!("unknown trait '{trait_name}' in 'dyn {trait_name}'")).with_code("E0301"));
            };
            let def = &self.tables.generics.traits[tid];
            self.require_public("trait", &def.name.clone(), &def.file.clone(), def.public)?;
            return Ok(Type::DynTrait(tid));
        }
        let name = self.identifier()?;
        // Inside a generic instantiation a type parameter stands for the
        // argument the call site supplied; nothing must reach code generation
        // with a parameter still in it.
        if let Some(&concrete) = self.sig.subst.get(&name) { return Ok(concrete); }
        if let Some(ty) = scalar_type(&name) { return Ok(ty); }
        match name.as_str() {
            "string" | "String" => Ok(Type::String),
            // `Bytes` is not a compiler type name: std/alloc/bytes.ae owns it
            // as a nominal `pub struct Bytes { data: Vec[u8] }`, so the normal
            // struct lookup gives it its own identity (D2/B5).
            // The copy-semantics cell handle (spec/concurrency.md §8): a
            // parameter typed `atomic` shares the caller's cell.
            "atomic" => Ok(Type::Atomic),
            // The copy-semantics mutex handle and owned lock guard (ADR-0216).
            "mutex" => Ok(Type::Mutex),
            "guard" => Ok(Type::Guard),
            // Copy-semantics i64 channel handle (M4.3, spec/concurrency.md §10).
            "chan" => Ok(Type::Chan),
            // Copy-semantics single-worker task executor handle (M4.2, ADR-0218).
            "exec" => Ok(Type::Exec),
            // Owned structured task scope and copy-semantics work-stealing pool
            // (ADR-0220); cancel tokens are ae source since ADR-0224 R2.4.
            "task_scope" => Ok(Type::TaskScope),
            "pool" => Ok(Type::Pool),
            // The copy-semantics shared box handle (ADR-0216, spec/concurrency.md §9):
            // copying the handle shares the process-lifetime box; no handle towers.
            "shared" => {
                if *self.current() != Kind::LBracket {
                    return Err(self.fail("'shared' requires a type argument, e.g. shared[i64]"));
                }
                self.cursor.pos += 1;
                let elem = self.named_type()?;
                self.take(Kind::RBracket)?;
                if matches!(elem, Type::Shared(_)) {
                    return Err(self.fail("cannot nest a shared handle inside shared[...] (no handle towers)"));
                }
                if !matches!(elem, Type::Int(IntTy::I64) | Type::Bool | Type::Float(FloatTy::F64) | Type::Atomic) {
                    return Err(self.fail("shared[T] in v1 requires a copy-semantics element type (i64, bool, f64, or atomic)"));
                }
                Ok(Type::Shared(self.tables.ctx.intern_shared(elem)))
            }
            "vec" | "Vec" => {
                // Roadmap D3: the 1.0 edition accepts only `Vec[T]`; 0.x
                // packages keep the lowercase spelling during migration.
                if name == "vec" && self.tables.ctx.current_edition().requires_canonical_containers() {
                    return Err(self.fail("the lowercase 'vec' spelling is not available in edition 2026; write 'Vec[T]' (run `ae fix --migrate` to rewrite old sources)"));
                }
                // `vec` alone is the i64 vector; `vec[T]` names any
                // supported element type (string or a Copy non-borrow type).
                if *self.current() != Kind::LBracket {
                    let elem = self.tables.ctx.intern_vector_elem(Type::Int(IntTy::I64));
                    return Ok(Type::Vector(elem));
                }
                let elem_ty = self.parse_vector_element_type()?;
                Ok(Type::Vector(self.tables.ctx.intern_vector_elem(elem_ty)))
            }
            // B7 spellings: `Chan[T]`, `Arc[T]`, `Mutex[T]`. The runtime types
            // are still the i64/copy-handle families; the generic spelling is
            // accepted so user code can migrate before the runtime widens.
            "Chan" => {
                self.take(Kind::LBracket)?;
                let elem = self.named_type()?;
                self.take(Kind::RBracket)?;
                // B7: f64 payloads ride the i64 channel as IEEE-754 bits
                // (std/std/sync/bits.ae), so the spelling joins i64/bool.
                if !matches!(elem, Type::Int(IntTy::I64) | Type::Bool | Type::Float(FloatTy::F64)) {
                    return Err(self.fail("Chan[T] requires i64, bool, or f64 in this rung"));
                }
                Ok(Type::Chan)
            }
            "Arc" => {
                self.take(Kind::LBracket)?;
                let elem = self.named_type()?;
                self.take(Kind::RBracket)?;
                if !matches!(elem, Type::Int(IntTy::I64) | Type::Bool | Type::Float(FloatTy::F64) | Type::Atomic) {
                    return Err(self.fail("Arc[T] in this rung requires a copy-semantics element type (i64, bool, f64, or atomic)"));
                }
                Ok(Type::Shared(self.tables.ctx.intern_shared(elem)))
            }
            "Mutex" => {
                // A std import may define the typed `Mutex[T]` facade struct
                // (std/std/sync/mutex.ae). When that declaration is in scope
                // the spelling names the value+lock facade; without it the
                // spelling stays the opaque runtime mutex handle.
                if let Some(&gid) = self.tables.generics.struct_names.get("Mutex") {
                    if *self.current() != Kind::LBracket {
                        return Err(self.fail("'Mutex' is a generic struct; write its type arguments, e.g. Mutex[i64]"));
                    }
                    let offset = self.cursor.tokens[self.cursor.pos].offset;
                    self.cursor.pos += 1;
                    let args = self.read_type_arguments(Self::named_type)?;
                    self.take(Kind::RBracket)?;
                    let sid = self.instantiate_struct(gid, args, offset)?;
                    let def = &self.tables.structs[sid];
                    self.require_public("struct", &def.name.clone(), &def.file.clone(), def.public)?;
                    return Ok(Type::Struct(sid));
                }
                self.take(Kind::LBracket)?;
                let elem = self.named_type()?;
                self.take(Kind::RBracket)?;
                if !matches!(elem, Type::Int(IntTy::I64) | Type::Bool | Type::Float(FloatTy::F64) | Type::Atomic) {
                    return Err(self.fail("Mutex[T] requires a scalar/atomic element type in this rung"));
                }
                Ok(Type::Mutex)
            }
            "map" | "Map" => {
                if name == "map" && self.tables.ctx.current_edition().requires_canonical_containers() {
                    return Err(self.fail("the lowercase 'map' spelling is not available in edition 2026; write 'Map[K, V]' (run `ae fix --migrate` to rewrite old sources)"));
                }
                // The key is a string or an i64 (the `ae_imap`/`ae_imaps`
                // families); the value is a scalar or an owned string.
                self.take(Kind::LBracket)?;
                let key = self.identifier()?;
                let key_ty = match key.as_str() {
                    "string" => Type::String,
                    "i64" => Type::Int(IntTy::I64),
                    _ => return Err(self.fail("map keys must be string or i64")),
                };
                self.take(Kind::Comma)?;
                let value = self.identifier()?;
                self.take(Kind::RBracket)?;
                let val_ty = match value.as_str() {
                    "i64" => Type::Int(IntTy::I64),
                    "f64" => Type::Float(FloatTy::F64),
                    "string" => Type::String,
                    _ => return Err(self.fail("map values must be i64, f64 or string")),
                };
                Ok(Type::MapOf(self.tables.ctx.intern_map_types(key_ty, val_ty)))
            }
            other => {
                if let Some(&gid) = self.tables.generics.names.get(other) {
                    if *self.current() != Kind::LBracket {
                        return Err(self.fail(&format!("'{other}' is a generic enum; write its type arguments, e.g. {other}[string]")));
                    }
                    let offset = self.cursor.tokens[self.cursor.pos].offset;
                    self.cursor.pos += 1;
                    let args = self.read_type_arguments(Self::type_argument)?;
                    self.take(Kind::RBracket)?;
                    let eid = self.instantiate_enum(gid, args, offset)?;
                    let def = &self.tables.enums[eid];
                    self.require_public("enum", def.name, &def.file.clone(), def.public)?;
                    return Ok(Type::Enum(def.name, eid));
                }
                if let Some(&gid) = self.tables.generics.struct_names.get(other) {
                    if *self.current() != Kind::LBracket {
                        return Err(self.fail(&format!("'{other}' is a generic struct; write its type arguments, e.g. {other}[string]")));
                    }
                    let offset = self.cursor.tokens[self.cursor.pos].offset;
                    self.cursor.pos += 1;
                    let args = self.read_type_arguments(Self::named_type)?;
                    self.take(Kind::RBracket)?;
                    let sid = self.instantiate_struct(gid, args, offset)?;
                    let def = &self.tables.structs[sid];
                    self.require_public("struct", &def.name.clone(), &def.file.clone(), def.public)?;
                    return Ok(Type::Struct(sid));
                }
                if other == "Self" {
                    // `Self` (ADR-0186) stands for the type the enclosing impl
                    // block targets; outside one, there is nothing to stand for.
                    return self.sig.impl_self.ok_or_else(|| {
                        self.fail("'Self' is only available inside an impl block").with_code("E0107")
                    });
                }
                match self.tables.struct_names.get(other) {
                    Some(&id) => {
                        let def = &self.tables.structs[id];
                        self.require_public("struct", &def.name.clone(), &def.file.clone(), def.public)?;
                        Ok(Type::Struct(id))
                    }
                    None => match self.tables.enum_names.get(other) {
                        Some(&id) => {
                            let (name, file, public) = (self.tables.enums[id].name, self.tables.enums[id].file.clone(), self.tables.enums[id].public);
                            self.require_public("enum", name, &file, public)?;
                            Ok(Type::Enum(name, id))
                        }
                        None => Err(self.fail(&format!("unknown type '{}'", other))),
                    },
                }
            }
        }
    }
}
