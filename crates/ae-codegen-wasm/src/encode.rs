//! WebAssembly 1.0 binary section and LEB128 encoder.

/// WASM 1.0 magic header + version 1 (`\0asm\x01\0\0\0`).
pub const WASM_MAGIC_AND_VERSION: [u8; 8] = [0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];

/// WebAssembly 1.0 value types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
}

impl ValType {
    pub const fn byte(self) -> u8 {
        match self {
            Self::I32 => 0x7F,
            Self::I64 => 0x7E,
            Self::F32 => 0x7D,
            Self::F64 => 0x7C,
        }
    }

    pub const fn wat_name(self) -> &'static str {
        match self {
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }
}

/// WebAssembly 1.0 block result type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockType {
    Empty,
    Val(ValType),
}

impl BlockType {
    pub const fn byte(self) -> u8 {
        match self {
            Self::Empty => 0x40,
            Self::Val(ty) => ty.byte(),
        }
    }
}

/// WebAssembly 1.0 function signature.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FuncType {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
}

/// WebAssembly 1.0 export entry (function export).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmExport {
    pub name: String,
    pub func_index: u32,
}

/// Lowered WebAssembly function ready for binary or WAT emission.
#[derive(Clone, Debug, PartialEq)]
pub struct WasmFunc {
    pub name: String,
    pub type_index: u32,
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
    /// Non-parameter local variable types, in local index order after params.
    pub locals: Vec<ValType>,
    pub body: Vec<WasmInstr>,
}

/// WebAssembly 1.0 linear memory definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmMemory {
    pub initial_pages: u32,
    pub max_pages: Option<u32>,
    pub export_name: Option<String>,
}

/// WebAssembly 1.0 global variable definition.
#[derive(Clone, Debug, PartialEq)]
pub struct WasmGlobal {
    pub name: Option<String>,
    pub val_type: ValType,
    pub mutable: bool,
    pub init: WasmInstr,
}

/// Complete WebAssembly 1.0 module.
#[derive(Clone, Debug, PartialEq)]
pub struct WasmModule {
    pub types: Vec<FuncType>,
    pub funcs: Vec<WasmFunc>,
    pub memory: Option<WasmMemory>,
    pub globals: Vec<WasmGlobal>,
    pub exports: Vec<WasmExport>,
    pub data: Vec<crate::data::WasmDataSegment>,
}

/// WebAssembly 1.0 instructions used by the Pure-MIR lowering pass.
#[derive(Clone, Debug, PartialEq)]
pub enum WasmInstr {
    Unreachable,
    Nop,
    Block(BlockType),
    Loop(BlockType),
    If(BlockType),
    Else,
    End,
    Br(u32),
    BrIf(u32),
    BrTable(Vec<u32>, u32),
    Return,
    Call(u32),
    Drop,
    Select,
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),
    I32Load { align: u32, offset: u32 },
    I64Load { align: u32, offset: u32 },
    F32Load { align: u32, offset: u32 },
    F64Load { align: u32, offset: u32 },
    I32Load8S { align: u32, offset: u32 },
    I32Load8U { align: u32, offset: u32 },
    I32Load16S { align: u32, offset: u32 },
    I32Load16U { align: u32, offset: u32 },
    I32Store { align: u32, offset: u32 },
    I64Store { align: u32, offset: u32 },
    F32Store { align: u32, offset: u32 },
    F64Store { align: u32, offset: u32 },
    I32Store8 { align: u32, offset: u32 },
    I32Store16 { align: u32, offset: u32 },
    I32Const(i32),
    I64Const(i64),
    F32Const(f32),
    F64Const(f64),
    I32Eqz,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32GeS,
    I32GeU,
    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I64GeS,
    I64GeU,
    F32Eq,
    F32Ne,
    F32Lt,
    F32Gt,
    F32Le,
    F32Ge,
    F64Eq,
    F64Ne,
    F64Lt,
    F64Gt,
    F64Le,
    F64Ge,
    I32Add,
    I32Sub,
    I32Mul,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I64Add,
    I64Sub,
    I64Mul,
    I64DivS,
    I64DivU,
    I64RemS,
    I64RemU,
    I64And,
    I64Or,
    I64Xor,
    I64Shl,
    I64ShrS,
    I64ShrU,
    F32Neg,
    F32Add,
    F32Sub,
    F32Mul,
    F32Div,
    F64Neg,
    F64Add,
    F64Sub,
    F64Mul,
    F64Div,
    I32WrapI64,
    I32TruncF32S,
    I32TruncF32U,
    I32TruncF64S,
    I32TruncF64U,
    I64ExtendI32S,
    I64ExtendI32U,
    I64TruncF32S,
    I64TruncF32U,
    I64TruncF64S,
    I64TruncF64U,
    F32ConvertI32S,
    F32ConvertI32U,
    F32ConvertI64S,
    F32ConvertI64U,
    F32DemoteF64,
    F64ConvertI32S,
    F64ConvertI32U,
    F64ConvertI64S,
    F64ConvertI64U,
    F64PromoteF32,
}

/// Encodes an unsigned integer as ULEB128.
pub fn encode_uleb128(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

/// Encodes a signed integer as SLEB128.
pub fn encode_sleb128(mut value: i64, out: &mut Vec<u8>) {
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        let sign_bit = (byte & 0x40) != 0;
        let done = (value == 0 && !sign_bit) || (value == -1 && sign_bit);
        if !done {
            byte |= 0x80;
        }
        out.push(byte);
        if done {
            break;
        }
    }
}

/// Decodes an unsigned ULEB128 integer from `bytes`, returning `(value, bytes_consumed)`.
pub fn decode_uleb128(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut result = 0u64;
    let mut shift = 0u32;
    for (idx, &byte) in bytes.iter().enumerate() {
        if shift >= 64 {
            return None;
        }
        result |= u64::from(byte & 0x7F) << shift;
        if (byte & 0x80) == 0 {
            return Some((result, idx + 1));
        }
        shift += 7;
    }
    None
}

/// Decodes a signed SLEB128 integer from `bytes`, returning `(value, bytes_consumed)`.
pub fn decode_sleb128(bytes: &[u8]) -> Option<(i64, usize)> {
    let mut result = 0i64;
    let mut shift = 0u32;
    for (idx, &byte) in bytes.iter().enumerate() {
        if shift >= 64 {
            return None;
        }
        result |= i64::from(byte & 0x7F) << shift;
        shift += 7;
        if (byte & 0x80) == 0 {
            if shift < 64 && (byte & 0x40) != 0 {
                result |= !0i64 << shift;
            }
            return Some((result, idx + 1));
        }
    }
    None
}

/// Encodes a complete [`WasmModule`] into WebAssembly 1.0 binary format.
pub fn encode_module(module: &WasmModule) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&WASM_MAGIC_AND_VERSION);

    if !module.types.is_empty() {
        let mut payload = Vec::new();
        encode_uleb128(module.types.len() as u64, &mut payload);
        for ty in &module.types {
            payload.push(0x60);
            encode_uleb128(ty.params.len() as u64, &mut payload);
            for p in &ty.params {
                payload.push(p.byte());
            }
            encode_uleb128(ty.results.len() as u64, &mut payload);
            for r in &ty.results {
                payload.push(r.byte());
            }
        }
        write_section(1, &payload, &mut out);
    }

    if !module.funcs.is_empty() {
        let mut payload = Vec::new();
        encode_uleb128(module.funcs.len() as u64, &mut payload);
        for func in &module.funcs {
            encode_uleb128(u64::from(func.type_index), &mut payload);
        }
        write_section(3, &payload, &mut out);
    }

    if let Some(mem) = &module.memory {
        let mut payload = Vec::new();
        encode_uleb128(1, &mut payload);
        if let Some(max) = mem.max_pages {
            payload.push(0x01);
            encode_uleb128(u64::from(mem.initial_pages), &mut payload);
            encode_uleb128(u64::from(max), &mut payload);
        } else {
            payload.push(0x00);
            encode_uleb128(u64::from(mem.initial_pages), &mut payload);
        }
        write_section(5, &payload, &mut out);
    }

    if !module.globals.is_empty() {
        let mut payload = Vec::new();
        encode_uleb128(module.globals.len() as u64, &mut payload);
        for g in &module.globals {
            payload.push(g.val_type.byte());
            payload.push(if g.mutable { 0x01 } else { 0x00 });
            encode_instr(&g.init, &mut payload);
            payload.push(0x0B);
        }
        write_section(6, &payload, &mut out);
    }

    let mem_export = module.memory.as_ref().and_then(|m| m.export_name.as_deref());
    let total_exports = module.exports.len() + usize::from(mem_export.is_some());
    if total_exports > 0 {
        let mut payload = Vec::new();
        encode_uleb128(total_exports as u64, &mut payload);
        for exp in &module.exports {
            let name_bytes = exp.name.as_bytes();
            encode_uleb128(name_bytes.len() as u64, &mut payload);
            payload.extend_from_slice(name_bytes);
            payload.push(0x00); // export kind: func
            encode_uleb128(u64::from(exp.func_index), &mut payload);
        }
        if let Some(mem_name) = mem_export {
            let name_bytes = mem_name.as_bytes();
            encode_uleb128(name_bytes.len() as u64, &mut payload);
            payload.extend_from_slice(name_bytes);
            payload.push(0x02); // export kind: memory
            encode_uleb128(0, &mut payload);
        }
        write_section(7, &payload, &mut out);
    }

    if !module.funcs.is_empty() {
        let mut payload = Vec::new();
        encode_uleb128(module.funcs.len() as u64, &mut payload);
        for func in &module.funcs {
            let body_bytes = encode_func_body(func);
            encode_uleb128(body_bytes.len() as u64, &mut payload);
            payload.extend_from_slice(&body_bytes);
        }
        write_section(10, &payload, &mut out);
    }

    if !module.data.is_empty() {
        let payload = crate::data::encode_data_section_payload(&module.data);
        write_section(11, &payload, &mut out);
    }

    out
}

fn write_section(id: u8, payload: &[u8], out: &mut Vec<u8>) {
    out.push(id);
    encode_uleb128(payload.len() as u64, out);
    out.extend_from_slice(payload);
}

fn encode_func_body(func: &WasmFunc) -> Vec<u8> {
    let mut out = Vec::new();
    let runs = run_length_locals(&func.locals);
    encode_uleb128(runs.len() as u64, &mut out);
    for (count, ty) in runs {
        encode_uleb128(u64::from(count), &mut out);
        out.push(ty.byte());
    }
    for instr in &func.body {
        encode_instr(instr, &mut out);
    }
    out.push(0x0B); // function body end
    out
}

fn run_length_locals(locals: &[ValType]) -> Vec<(u32, ValType)> {
    let mut runs: Vec<(u32, ValType)> = Vec::new();
    for &ty in locals {
        if let Some((count, prev_ty)) = runs.last_mut()
            && *prev_ty == ty
        {
            *count += 1;
            continue;
        }
        runs.push((1, ty));
    }
    runs
}

mod instructions;
use instructions::*;
