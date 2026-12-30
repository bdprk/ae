//! Stable definition identity shared by the resolver, HIR and compiler (P1.2).

/// One definition in the flat def table. Locals and items share the table so
/// an occurrence needs a single id to point at its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefId(pub u32);

impl DefId {
    /// Nominal identity of the built-in vector, outside source DefId ranges.
    pub const VECTOR: Self = Self(u32::MAX);

    /// Preserve the runtime ABI's FNV-1a mapping, disjoint from source ids.
    pub fn runtime(name: &str) -> Self {
        let mut hash = 0x811c_9dc5u32;
        for &byte in name.as_bytes() {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        Self(hash | 0x8000_0000)
    }
}
