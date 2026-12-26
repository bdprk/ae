use super::*;

impl<'a> Parser<'a> {
    pub(super) fn supports_resolved_body(&self) -> bool {
        // Array parameters are borrowed views (`&[i64; N]` is the only array
        // parameter form, and `Type::Array` bakes the borrow in): their
        // element reads and stores flow through the same arms as local
        // arrays. File-local struct parameters join as borrowed field
        // receivers: `&P` reads its scalar fields, and `&mut P` also writes
        // them (a FieldStore, nothing moves through the borrow). By-value
        // struct parameters carry ownership effects (moves, drop at scope
        // exit) and stay typed.
        // Borrows of aggregates themselves (`&a`, `&p`) stay typed too — a
        // borrow occurrence never lands in `scalar_reads` — and so do calls
        // to aggregate-taking functions, which `supports_call` excludes.
        // Generic functions arrive here after the instance machinery has
        // substituted their signature. Keep non-scalar substitutions on
        // the typed route until their ownership and layout are covered.
        // A substitution may be any value type the body route handles:
// scalars and `string` both lower through the same arms (owned
// fields, concatenation, comparisons).
        // Every clause is named so `AE_ROUTE_REASONS=1` can say which one kept the
        // body off the route: the guard is the one rejection path with no
        // statement to point at.
        let subst_supported = self.sig.subst.values().copied().all(|ty| {
            scalar_type(ty) || matches!(ty, Type::String | Type::Enum(..) | Type::Vector(_) | Type::Fn(_) | Type::DynTrait(_))
                || owned_plain_struct(ty, self.tables.structs)
                || owned_field_struct(ty, self.tables.structs)
                // A drop-carrying struct with plain fields as a substitution:
                // the instantiated body owns and releases it.
                || plain_drop_struct(ty, self.tables.structs)
                || matches!(ty, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid))
        });
        let receiver_supported = !self.sig.receiver.is_some_and(|ty| !matches!(ty, Type::Struct(_) | Type::StructRef(_) | Type::StructMut(_) | Type::Enum(..)));
        // A receiver-less impl body (an associated function, or a trait impl's
        // concrete method) routes like any function: a body that spells `Self`
        // in a way the marking pass cannot classify falls back at the scan.
        let impl_body_supported = true;
        // A raw pointer is a copy-semantics value: returning one moves no
        // ownership and releases nothing, so any pointee routes (`*mut Node`
        // out of a builder, for instance).
        let return_supported = scalar_type(self.sig.return_type) || matches!(self.sig.return_type, Type::Enum(..) | Type::String | Type::Fn(_) | Type::Ptr(_) | Type::PtrMut(_) | Type::DynTrait(_))
            || matches!(self.sig.return_type, Type::Vector(_) | Type::MapOf(_))
            || matches!(self.sig.return_type, Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool)
            || (matches!(self.sig.return_type, Type::Struct(_))
                && (self.sig.receiver == Some(self.sig.return_type)
                    || owned_plain_struct(self.sig.return_type, self.tables.structs)
                    || owned_field_struct(self.sig.return_type, self.tables.structs)
                    || plain_drop_struct(self.sig.return_type, self.tables.structs)
                    || matches!(self.sig.return_type, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid))));
        let slots_supported = self.bindings.names.iter().all(|(name, &(_, _, ty))| {
            // A value capture moves into the closure's slot; the body's
            // own Frees releases it after the call (the FnOnce shape),
            // and a string vector's Frees releases its elements in the
            // same order the typed path emits.
            // A `&mut` struct parameter is a borrowed receiver: its field
            // writes are FieldStore on a StructMut slot (the Checked arm
            // already lowers them), and nothing moves or drops through
            // the borrow.
            // A `string` *parameter* is owned by this body; `live_owned`
            // carries it in every `return`, so the callee releases what it
            // did not move out. A closure's string capture is the same owned
            // value (a value capture, the FnOnce shape): the exit Frees
            // releases it unless the body moved it out, and the move checks
            // reject a second read after a move.
            let ok = scalar_type(ty) || matches!(ty, Type::ArrayOf(..) | Type::Slice(_) | Type::SliceMut(_) | Type::StructRef(_) | Type::StructMut(_) | Type::VectorRef(_) | Type::Vector(_) | Type::MapOf(_) | Type::MapRef(_) | Type::Enum(..) | Type::Fn(_) | Type::Closure(_) | Type::DynTrait(_))
                || matches!(ty, Type::String)
                // A captured token cursor: the closure borrows the outer
                // cursor (the capture form is the cursor itself), and the
                // loop's borrow rules apply inside.
                || matches!(ty, Type::Tokens)
                // A raw pointer slot is copy-semantics whatever the pointee:
                // binding, comparing, passing and deref-reading it releases
                // nothing (the pointee's own ownership stays with the block
                // the pointer came from).
                || matches!(ty, Type::Ptr(_) | Type::PtrMut(_))
                || ty == Type::StrView
                // A handle is a copy-semantics value: passing one never
                // moves or releases anything, so a body whose locals are
                // `atomic`/`shared`/`mutex`/`chan`/`exec`/`pool` values
                // reads and passes them like scalars.
                || matches!(ty, Type::Atomic | Type::Shared(_) | Type::Mutex | Type::Chan | Type::Exec | Type::Pool | Type::Guard)
                // A thread handle (`spawn`) and a task scope (`scope_new`) are
                // owned values the body may bind, pass, and join.
                || matches!(ty, Type::Thread(_) | Type::TaskScope)
                // A by-value plain struct parameter is owned here, but it
                // carries nothing a release routine walks, so the callee
                // needs no exit drop: reads (and moving it back out) are
                // the whole surface.
                || owned_plain_struct(ty, self.tables.structs)
                // A capture of a struct with owned fields is bound by value
                // in the closure's generated function; the caller's move
                // rules already made that capture a value.
                || owned_field_struct(ty, self.tables.structs)
                // A drop-carrying struct with plain fields: the exit Frees
                // runs its generated release, which calls the user's drop.
                || plain_drop_struct(ty, self.tables.structs)
                || matches!(ty, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid))
                || (name == "self" && self.sig.receiver == Some(ty) && matches!(ty, Type::Struct(_) | Type::StructMut(_) | Type::Enum(..)));
            if !ok && std::env::var_os("AE_ROUTE_REASONS").is_some() {
                eprintln!("route reason blocked function: guard slot '{name}' of type {}", ty.name(self.tables.ctx));
            }
            ok
        });
        if !(subst_supported && receiver_supported && impl_body_supported && return_supported && slots_supported) {
            if std::env::var_os("AE_ROUTE_REASONS").is_some() {
                let mut failed = Vec::new();
                if !subst_supported { failed.push("substitution"); }
                if !receiver_supported { failed.push("receiver"); }
                if !impl_body_supported { failed.push("impl body"); }
                if !return_supported { failed.push("return type"); }
                if !slots_supported { failed.push("slot"); }
                eprintln!("route reason blocked function at {}: guard ({})",
                    self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0), failed.join(", "));
            }
            return false;
        }
        true
    }
}
