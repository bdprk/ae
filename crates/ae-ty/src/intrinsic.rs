//! Minimal compiler intrinsic set (`IntrinsicId`, capped at 25 variants).
//!
//! All OS, filesystem, networking, TLS, process, terminal, JSON, and container
//! operations belong to `extern "C"` declarations in `std/os/sys.ae` or pure AE
//! standard library modules, not compiler intrinsics.

/// Compiler-recognized low-level primitives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IntrinsicId {
    SizeOf,
    AlignOf,
    OffsetOf,
    PtrRead,
    PtrWrite,
    PtrOffset,
    PtrDropInPlace,
    Bitcast,
    Trap,
    SliceFromRawParts,
    StrFromRawParts,
    AtomicLoad,
    AtomicStore,
    AtomicAdd,
    AtomicSub,
    AtomicCas,
    AtomicXchg,
    MemCopy,
    MemMove,
    MemSet,
    Unreachable,
    Assert,
    Panic,
}

impl IntrinsicId {
    pub const MAX_INTRINSICS: usize = 25;

    pub const ALL: &'static [IntrinsicId] = &[
        Self::SizeOf,
        Self::AlignOf,
        Self::OffsetOf,
        Self::PtrRead,
        Self::PtrWrite,
        Self::PtrOffset,
        Self::PtrDropInPlace,
        Self::Bitcast,
        Self::Trap,
        Self::SliceFromRawParts,
        Self::StrFromRawParts,
        Self::AtomicLoad,
        Self::AtomicStore,
        Self::AtomicAdd,
        Self::AtomicSub,
        Self::AtomicCas,
        Self::AtomicXchg,
        Self::MemCopy,
        Self::MemMove,
        Self::MemSet,
        Self::Unreachable,
        Self::Assert,
        Self::Panic,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::SizeOf => "size_of",
            Self::AlignOf => "align_of",
            Self::OffsetOf => "offset_of",
            Self::PtrRead => "ptr_read",
            Self::PtrWrite => "ptr_write",
            Self::PtrOffset => "ptr_offset",
            Self::PtrDropInPlace => "ptr_drop_in_place",
            Self::Bitcast => "bitcast",
            Self::Trap => "trap",
            Self::SliceFromRawParts => "slice_from_raw_parts",
            Self::StrFromRawParts => "str_from_raw_parts",
            Self::AtomicLoad => "atomic_load",
            Self::AtomicStore => "atomic_store",
            Self::AtomicAdd => "atomic_add",
            Self::AtomicSub => "atomic_sub",
            Self::AtomicCas => "atomic_cas",
            Self::AtomicXchg => "atomic_xchg",
            Self::MemCopy => "mem_copy",
            Self::MemMove => "mem_move",
            Self::MemSet => "mem_set",
            Self::Unreachable => "unreachable",
            Self::Assert => "assert",
            Self::Panic => "panic",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|id| id.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intrinsic_budget_is_bounded_and_roundtrips() {
        assert!(IntrinsicId::ALL.len() <= IntrinsicId::MAX_INTRINSICS);
        for &id in IntrinsicId::ALL {
            assert_eq!(IntrinsicId::from_name(id.name()), Some(id));
        }
    }
}
