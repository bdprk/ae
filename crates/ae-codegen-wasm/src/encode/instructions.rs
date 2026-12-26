use super::*;

pub(super) fn encode_instr(instr: &WasmInstr, out: &mut Vec<u8>) {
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

pub(super) fn encode_mem_op(opcode: u8, align: u32, offset: u32, out: &mut Vec<u8>) {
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
