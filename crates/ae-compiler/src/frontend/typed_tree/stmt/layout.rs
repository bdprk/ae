use super::*;

impl StructDef {
    // The C layout of a `#[repr(C)]` struct: each field sits at its natural
    // alignment (C padding rules), the struct's alignment is the maximum
    // field alignment, and the size rounds up to that alignment (trailing
    // padding). A field of owned type cannot appear — the attribute parse
    // rejects it — so scalars and nested `#[repr(C)]` structs cover all
    // shapes. Returns None for a struct without the attribute: its layout
    // is the compiler's choice, not a promise.
    pub(in crate::frontend) fn c_layout(
        &self,
        structs: &[StructDef],
    ) -> Option<(i64, i64, Vec<i64>)> {
        if !self.repr_c {
            return None;
        }
        let (mut offset, mut max_align) = (0i64, 1i64);
        let mut offsets = Vec::with_capacity(self.fields.len());
        for (_, ty) in &self.fields {
            let (size, align) = match ty {
                // Every machine scalar lays out by its width (i8..u64, f32,
                // f64, char, bool): a bindgen'd C struct mixes widths freely.
                Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char => ty.scalar_c_layout()?,
                Type::Struct(k) => {
                    let (inner_size, inner_align, _) = structs[*k].c_layout(structs)?;
                    (inner_size, inner_align)
                }
                // A raw pointer is 8 bytes at 8-byte alignment on the
                // supported targets, whatever it points at: the layout does
                // not recurse into the pointee, so a self-referential struct
                // (`next: *mut Node`) lays out finitely.
                Type::Ptr(_) | Type::PtrMut(_) => (8, 8),
                _ => return None,
            };
            offset = (offset + align - 1) / align * align;
            offsets.push(offset);
            offset += size;
            max_align = max_align.max(align);
        }
        let size = (offset + max_align - 1) / max_align * max_align;
        Some((size, max_align, offsets))
    }

    /// The compilation's own natural layout for an ordinary struct, used as
    /// an allocation size (`Box[Node]` needs the number of bytes the C emitter
    /// will actually reserve). Unlike [`c_layout`] this is not a C-ABI
    /// promise: it only has to agree with what this compilation emits, and a
    /// later compiler version may choose a different layout. Scalars, raw
    /// pointers, nested structs, strings, containers, enums and function
    /// values are answered; the constants are the pure runtime's (a legacy
    /// field may be smaller, so the allocation is never short), and a struct
    /// with a drop routine adds the backend's trailing liveness flag. A field
    /// type with no modelled layout returns None.
    pub(in crate::frontend) fn natural_layout(
        &self,
        structs: &[StructDef],
        enums: &[EnumDef],
    ) -> Option<(i64, i64, Vec<i64>)> {
        self.natural_layout_at(structs, enums, 0)
    }

    pub(super) fn natural_layout_at(
        &self,
        structs: &[StructDef],
        enums: &[EnumDef],
        depth: u32,
    ) -> Option<(i64, i64, Vec<i64>)> {
        if depth > 64 {
            return None;
        }
        let (mut offset, mut max_align) = (0i64, 1i64);
        let mut offsets = Vec::with_capacity(self.fields.len());
        for (_, ty) in &self.fields {
            let (size, align) = natural_ty_layout(*ty, structs, enums, depth + 1)?;
            offset = (offset + align - 1) / align * align;
            offsets.push(offset);
            offset += size;
            max_align = max_align.max(align);
        }
        // Both C backends emit a trailing `bool ae_live` in a struct that has
        // a drop routine (a move-out clears it so the drop is skipped). It is
        // one byte at the end, before the final padding, and part of the
        // allocated size.
        if self.drop_fn.is_some() {
            offset += 1;
        }
        let size = (offset + max_align - 1) / max_align * max_align;
        Some((size, max_align, offsets))
    }
}
