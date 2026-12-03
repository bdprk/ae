//! Active WebAssembly 1.0 linear-memory static data segments and Data section encoding.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::WasmEmitOptions;
use crate::encode::{
    ValType, WasmGlobal, WasmInstr, WasmMemory, WasmModule, encode_sleb128, encode_uleb128,
};

/// Default base offset in linear memory for static data segments (leaves 1 KiB null guard).
pub const DEFAULT_DATA_BASE: u32 = 1024;

/// WebAssembly linear memory page size (64 KiB).
pub const WASM_PAGE_SIZE: u32 = 65_536;

/// Active WebAssembly 1.0 linear memory data segment (memory index 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmDataSegment {
    pub offset: u32,
    pub bytes: Vec<u8>,
}

/// Deterministic bump allocator and interner for static byte/string slices in linear memory.
#[derive(Clone, Debug)]
pub struct StaticDataPool {
    next_offset: u32,
    segments: Vec<WasmDataSegment>,
    interned: BTreeMap<(u32, Vec<u8>), u32>,
}

impl Default for StaticDataPool {
    fn default() -> Self {
        Self::new()
    }
}

impl StaticDataPool {
    /// Creates an empty static data pool starting at [`DEFAULT_DATA_BASE`].
    pub fn new() -> Self {
        Self::with_base(DEFAULT_DATA_BASE)
    }

    /// Creates an empty static data pool starting at `base` bytes.
    pub fn with_base(base: u32) -> Self {
        Self {
            next_offset: base,
            segments: Vec::new(),
            interned: BTreeMap::new(),
        }
    }

    /// Interns `bytes` with `align` byte alignment, returning its linear memory offset.
    pub fn intern(&mut self, bytes: &[u8], align: u32) -> u32 {
        let align = align.max(1);
        let key = (align, bytes.to_vec());
        if let Some(&offset) = self.interned.get(&key) {
            return offset;
        }
        let offset = align_up_u32(self.next_offset, align);
        let end = offset.saturating_add(bytes.len() as u32);
        self.next_offset = end;
        self.segments.push(WasmDataSegment {
            offset,
            bytes: bytes.to_vec(),
        });
        self.interned.insert(key, offset);
        offset
    }

    /// Returns `true` if no static data segments have been interned.
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Returns the interned data segments in deterministic emission order.
    pub fn segments(&self) -> &[WasmDataSegment] {
        &self.segments
    }

    /// Consumes the pool and returns the interned data segments.
    pub fn into_segments(self) -> Vec<WasmDataSegment> {
        self.segments
    }

    /// Returns an initial `$sp` value safely above all static data segments.
    pub fn stack_pointer_init(&self) -> i32 {
        let aligned = align_up_u32(self.next_offset, WASM_PAGE_SIZE).max(WASM_PAGE_SIZE);
        i32::try_from(aligned).unwrap_or(i32::MAX)
    }

    /// Returns the minimum initial linear memory pages needed to cover static data and `$sp`.
    pub fn initial_memory_pages(&self) -> u32 {
        let sp = u32::try_from(self.stack_pointer_init()).unwrap_or(WASM_PAGE_SIZE);
        sp.div_ceil(WASM_PAGE_SIZE).max(1)
    }
}

/// Computes the initial `$sp` value safely above any active data segments.
pub fn stack_pointer_above_data(segments: &[WasmDataSegment]) -> i32 {
    let max_end = segments
        .iter()
        .map(|seg| seg.offset.saturating_add(seg.bytes.len() as u32))
        .max()
        .unwrap_or(0);
    let aligned = align_up_u32(max_end, WASM_PAGE_SIZE).max(WASM_PAGE_SIZE);
    i32::try_from(aligned).unwrap_or(i32::MAX)
}

/// Computes the minimum initial memory pages required for `$sp` and all data segments.
pub fn memory_pages_for_sp(sp_init: i32) -> u32 {
    let sp = u32::try_from(sp_init).unwrap_or(WASM_PAGE_SIZE);
    sp.div_ceil(WASM_PAGE_SIZE).max(1)
}

/// Encodes the payload of WebAssembly 1.0 Data section (`0x0B`) for active memory-0 segments.
pub fn encode_data_section_payload(segments: &[WasmDataSegment]) -> Vec<u8> {
    let mut payload = Vec::new();
    encode_uleb128(segments.len() as u64, &mut payload);
    for seg in segments {
        // Active data segment for memory index 0.
        encode_uleb128(0, &mut payload);
        // Offset constant expression: i32.const <offset>; end.
        payload.push(0x41);
        encode_sleb128(i64::from(seg.offset), &mut payload);
        payload.push(0x0B);
        // Byte vector.
        encode_uleb128(seg.bytes.len() as u64, &mut payload);
        payload.extend_from_slice(&seg.bytes);
    }
    payload
}

/// Formats active data segments into deterministic WAT `(data (i32.const <offset>) "...")` lines.
pub fn format_data_segments(segments: &[WasmDataSegment], out: &mut String) {
    for seg in segments {
        let escaped = escape_wat_bytes(&seg.bytes);
        let _ = writeln!(out, "  (data (i32.const {}) \"{escaped}\")", seg.offset);
    }
}

fn escape_wat_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7E => out.push(char::from(b)),
            _ => {
                let _ = write!(out, "\\{b:02x}");
            }
        }
    }
    out
}

/// Attaches static data segments from `pool` to `module`, ensuring linear memory and `$sp`
/// are configured safely above all static data.
pub fn attach_static_data(module: &mut WasmModule, pool: &StaticDataPool, options: WasmEmitOptions) {
    if pool.is_empty() {
        return;
    }
    let sp_init = pool.stack_pointer_init();
    let min_pages = pool.initial_memory_pages();

    match &mut module.memory {
        Some(mem) => {
            mem.initial_pages = mem.initial_pages.max(min_pages);
            mem.export_name = options.export_memory.then(|| "memory".to_owned());
        }
        None => {
            module.memory = Some(WasmMemory {
                initial_pages: min_pages,
                max_pages: None,
                export_name: options.export_memory.then(|| "memory".to_owned()),
            });
        }
    }

    if let Some(sp) = module
        .globals
        .iter_mut()
        .find(|g| g.name.as_deref() == Some("sp"))
    {
        sp.init = WasmInstr::I32Const(sp_init);
    } else {
        module.globals.insert(
            0,
            WasmGlobal {
                name: Some("sp".to_owned()),
                val_type: ValType::I32,
                mutable: true,
                init: WasmInstr::I32Const(sp_init),
            },
        );
    }

    module.data = pool.segments().to_vec();
}

const fn align_up_u32(value: u32, align: u32) -> u32 {
    let rem = value % align;
    if rem == 0 {
        value
    } else {
        value.saturating_add(align - rem)
    }
}
