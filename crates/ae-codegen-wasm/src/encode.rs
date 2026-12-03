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

fn encode_instr(instr: &WasmInstr, out: &mut Vec<u8>) {
    if let Some(simple) = simple_opcode(instr) {
        out.push(simple);
        return;
    }
    match instr {
        WasmInstr::Block(bt) => {
            out.push(0x02);
            out.push(bt.byte());
        }
        WasmInstr::Loop(bt) => {
            out.push(0x03);
            out.push(bt.byte());
        }
        WasmInstr::If(bt) => {
            out.push(0x04);
            out.push(bt.byte());
        }
        WasmInstr::Br(lbl) => {
            out.push(0x0C);
            encode_uleb128(u64::from(*lbl), out);
        }
        WasmInstr::BrIf(lbl) => {
            out.push(0x0D);
            encode_uleb128(u64::from(*lbl), out);
        }
        WasmInstr::BrTable(targets, default) => {
            out.push(0x0E);
            encode_uleb128(targets.len() as u64, out);
            for &t in targets {
                encode_uleb128(u64::from(t), out);
            }
            encode_uleb128(u64::from(*default), out);
        }
        WasmInstr::Call(idx) => {
            out.push(0x10);
            encode_uleb128(u64::from(*idx), out);
        }
        WasmInstr::LocalGet(idx) => {
            out.push(0x20);
            encode_uleb128(u64::from(*idx), out);
        }
        WasmInstr::LocalSet(idx) => {
            out.push(0x21);
            encode_uleb128(u64::from(*idx), out);
        }
        WasmInstr::LocalTee(idx) => {
            out.push(0x22);
            encode_uleb128(u64::from(*idx), out);
        }
        WasmInstr::GlobalGet(idx) => {
            out.push(0x23);
            encode_uleb128(u64::from(*idx), out);
        }
        WasmInstr::GlobalSet(idx) => {
            out.push(0x24);
            encode_uleb128(u64::from(*idx), out);
        }
        WasmInstr::I32Load { align, offset } => encode_mem_op(0x28, *align, *offset, out),
        WasmInstr::I64Load { align, offset } => encode_mem_op(0x29, *align, *offset, out),
        WasmInstr::F32Load { align, offset } => encode_mem_op(0x2A, *align, *offset, out),
        WasmInstr::F64Load { align, offset } => encode_mem_op(0x2B, *align, *offset, out),
        WasmInstr::I32Load8S { align, offset } => encode_mem_op(0x2C, *align, *offset, out),
        WasmInstr::I32Load8U { align, offset } => encode_mem_op(0x2D, *align, *offset, out),
        WasmInstr::I32Load16S { align, offset } => encode_mem_op(0x2E, *align, *offset, out),
        WasmInstr::I32Load16U { align, offset } => encode_mem_op(0x2F, *align, *offset, out),
        WasmInstr::I32Store { align, offset } => encode_mem_op(0x36, *align, *offset, out),
        WasmInstr::I64Store { align, offset } => encode_mem_op(0x37, *align, *offset, out),
        WasmInstr::F32Store { align, offset } => encode_mem_op(0x38, *align, *offset, out),
        WasmInstr::F64Store { align, offset } => encode_mem_op(0x39, *align, *offset, out),
        WasmInstr::I32Store8 { align, offset } => encode_mem_op(0x3A, *align, *offset, out),
        WasmInstr::I32Store16 { align, offset } => encode_mem_op(0x3B, *align, *offset, out),
        WasmInstr::I32Const(v) => {
            out.push(0x41);
            encode_sleb128(i64::from(*v), out);
        }
        WasmInstr::I64Const(v) => {
            out.push(0x42);
            encode_sleb128(*v, out);
        }
        WasmInstr::F32Const(v) => {
            out.push(0x43);
            out.extend_from_slice(&v.to_le_bytes());
        }
        WasmInstr::F64Const(v) => {
            out.push(0x44);
            out.extend_from_slice(&v.to_le_bytes());
        }
        _ => unreachable!("handled by simple_opcode"),
    }
}

fn encode_mem_op(opcode: u8, align: u32, offset: u32, out: &mut Vec<u8>) {
    out.push(opcode);
    encode_uleb128(u64::from(align), out);
    encode_uleb128(u64::from(offset), out);
}

const fn simple_opcode(instr: &WasmInstr) -> Option<u8> {
    Some(match instr {
        WasmInstr::Unreachable => 0x00,
        WasmInstr::Nop => 0x01,
        WasmInstr::Else => 0x05,
        WasmInstr::End => 0x0B,
        WasmInstr::Return => 0x0F,
        WasmInstr::Drop => 0x1A,
        WasmInstr::Select => 0x1B,
        WasmInstr::I32Eqz => 0x45,
        WasmInstr::I32Eq => 0x46,
        WasmInstr::I32Ne => 0x47,
        WasmInstr::I32LtS => 0x48,
        WasmInstr::I32LtU => 0x49,
        WasmInstr::I32GtS => 0x4A,
        WasmInstr::I32GtU => 0x4B,
        WasmInstr::I32LeS => 0x4C,
        WasmInstr::I32LeU => 0x4D,
        WasmInstr::I32GeS => 0x4E,
        WasmInstr::I32GeU => 0x4F,
        WasmInstr::I64Eqz => 0x50,
        WasmInstr::I64Eq => 0x51,
        WasmInstr::I64Ne => 0x52,
        WasmInstr::I64LtS => 0x53,
        WasmInstr::I64LtU => 0x54,
        WasmInstr::I64GtS => 0x55,
        WasmInstr::I64GtU => 0x56,
        WasmInstr::I64LeS => 0x57,
        WasmInstr::I64LeU => 0x58,
        WasmInstr::I64GeS => 0x59,
        WasmInstr::I64GeU => 0x5A,
        WasmInstr::F32Eq => 0x5B,
        WasmInstr::F32Ne => 0x5C,
        WasmInstr::F32Lt => 0x5D,
        WasmInstr::F32Gt => 0x5E,
        WasmInstr::F32Le => 0x5F,
        WasmInstr::F32Ge => 0x60,
        WasmInstr::F64Eq => 0x61,
        WasmInstr::F64Ne => 0x62,
        WasmInstr::F64Lt => 0x63,
        WasmInstr::F64Gt => 0x64,
        WasmInstr::F64Le => 0x65,
        WasmInstr::F64Ge => 0x66,
        WasmInstr::I32Add => 0x6A,
        WasmInstr::I32Sub => 0x6B,
        WasmInstr::I32Mul => 0x6C,
        WasmInstr::I32DivS => 0x6D,
        WasmInstr::I32DivU => 0x6E,
        WasmInstr::I32RemS => 0x6F,
        WasmInstr::I32RemU => 0x70,
        WasmInstr::I32And => 0x71,
        WasmInstr::I32Or => 0x72,
        WasmInstr::I32Xor => 0x73,
        WasmInstr::I32Shl => 0x74,
        WasmInstr::I32ShrS => 0x75,
        WasmInstr::I32ShrU => 0x76,
        WasmInstr::I64Add => 0x7C,
        WasmInstr::I64Sub => 0x7D,
        WasmInstr::I64Mul => 0x7E,
        WasmInstr::I64DivS => 0x7F,
        WasmInstr::I64DivU => 0x80,
        WasmInstr::I64RemS => 0x81,
        WasmInstr::I64RemU => 0x82,
        WasmInstr::I64And => 0x83,
        WasmInstr::I64Or => 0x84,
        WasmInstr::I64Xor => 0x85,
        WasmInstr::I64Shl => 0x86,
        WasmInstr::I64ShrS => 0x87,
        WasmInstr::I64ShrU => 0x88,
        WasmInstr::F32Neg => 0x8C,
        WasmInstr::F32Add => 0x92,
        WasmInstr::F32Sub => 0x93,
        WasmInstr::F32Mul => 0x94,
        WasmInstr::F32Div => 0x95,
        WasmInstr::F64Neg => 0x9A,
        WasmInstr::F64Add => 0xA0,
        WasmInstr::F64Sub => 0xA1,
        WasmInstr::F64Mul => 0xA2,
        WasmInstr::F64Div => 0xA3,
        WasmInstr::I32WrapI64 => 0xA7,
        WasmInstr::I32TruncF32S => 0xA8,
        WasmInstr::I32TruncF32U => 0xA9,
        WasmInstr::I32TruncF64S => 0xAA,
        WasmInstr::I32TruncF64U => 0xAB,
        WasmInstr::I64ExtendI32S => 0xAC,
        WasmInstr::I64ExtendI32U => 0xAD,
        WasmInstr::I64TruncF32S => 0xAE,
        WasmInstr::I64TruncF32U => 0xAF,
        WasmInstr::I64TruncF64S => 0xB0,
        WasmInstr::I64TruncF64U => 0xB1,
        WasmInstr::F32ConvertI32S => 0xB2,
        WasmInstr::F32ConvertI32U => 0xB3,
        WasmInstr::F32ConvertI64S => 0xB4,
        WasmInstr::F32ConvertI64U => 0xB5,
        WasmInstr::F32DemoteF64 => 0xB6,
        WasmInstr::F64ConvertI32S => 0xB7,
        WasmInstr::F64ConvertI32U => 0xB8,
        WasmInstr::F64ConvertI64S => 0xB9,
        WasmInstr::F64ConvertI64U => 0xBA,
        WasmInstr::F64PromoteF32 => 0xBB,
        _ => return None,
    })
}
