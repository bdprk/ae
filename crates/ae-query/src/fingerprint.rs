//! Deterministic 64-bit FNV-1a fingerprinting primitives.

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Deterministic 64-bit FNV-1a content fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint(pub u64);

impl Fingerprint {
    /// Compute the 64-bit FNV-1a fingerprint of a byte slice.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut hasher = FingerprintHasher::new();
        hasher.write_raw(bytes);
        hasher.finish()
    }
}

/// Incremental builder for deterministic 64-bit FNV-1a [`Fingerprint`] values.
#[derive(Debug, Clone)]
pub struct FingerprintHasher {
    state: u64,
}

impl Default for FingerprintHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl FingerprintHasher {
    /// Create a hasher initialized to the 64-bit FNV-1a offset basis.
    #[must_use]
    pub fn new() -> Self {
        Self { state: FNV1A_OFFSET_BASIS }
    }

    /// Feed raw bytes into the FNV-1a state without a length prefix.
    pub fn write_raw(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.state ^= u64::from(byte);
            self.state = self.state.wrapping_mul(FNV1A_PRIME);
        }
    }

    /// Feed a length-prefixed byte slice to prevent boundary collisions.
    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.write_usize(bytes.len());
        self.write_raw(bytes);
    }

    /// Feed a length-prefixed string.
    pub fn write_str(&mut self, text: &str) {
        self.write_bytes(text.as_bytes());
    }

    /// Feed a `u64` in little-endian byte order.
    pub fn write_u64(&mut self, value: u64) {
        self.write_raw(&value.to_le_bytes());
    }

    /// Feed a `u32` in little-endian byte order.
    pub fn write_u32(&mut self, value: u32) {
        self.write_raw(&value.to_le_bytes());
    }

    /// Feed a `usize` normalized as `u64` in little-endian byte order.
    pub fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    /// Feed a boolean byte.
    pub fn write_bool(&mut self, value: bool) {
        self.write_raw(&[u8::from(value)]);
    }

    /// Finalize and return the computed [`Fingerprint`].
    #[must_use]
    pub fn finish(&self) -> Fingerprint {
        Fingerprint(self.state)
    }
}

pub(crate) fn fingerprint_source(path: &str, text: &str) -> Fingerprint {
    let mut hasher = FingerprintHasher::new();
    hasher.write_str("source");
    hasher.write_str(path);
    hasher.write_str(text);
    hasher.finish()
}
