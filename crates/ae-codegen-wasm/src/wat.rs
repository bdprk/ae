//! Deterministic WebAssembly Text (WAT) formatter for inspection and snapshots.

use std::fmt::Write;

use crate::encode::{BlockType, WasmFunc, WasmInstr, WasmModule};

/// Formats a [`WasmModule`] into deterministic, indented WAT text.
pub fn format_wat(module: &WasmModule) -> String {
    let mut out = String::from("(module\n");
    if let Some(mem) = &module.memory {
        out.push_str("  (memory");
        if let Some(name) = &mem.export_name {
            let escaped = escape_wat_string(name);
            let _ = write!(out, " (export \"{escaped}\")");
        }
        let _ = write!(out, " {}", mem.initial_pages);
        if let Some(max) = mem.max_pages {
            let _ = write!(out, " {max}");
        }
        out.push_str(")\n");
    }
    for (idx, g) in module.globals.iter().enumerate() {
        let name = g
            .name
            .as_deref()
            .map(sanitize_ident)
            .unwrap_or_else(|| format!("g{idx}"));
        let ty = if g.mutable {
            format!("(mut {})", g.val_type.wat_name())
        } else {
            g.val_type.wat_name().to_owned()
        };
        let _ = write!(out, "  (global ${name} {ty} (");
        format_simple_instr(&g.init, &mut out);
        out.push_str("))\n");
    }
    for (idx, func) in module.funcs.iter().enumerate() {
        format_func(func, idx, &mut out);
    }
    for exp in &module.exports {
        let escaped = escape_wat_string(&exp.name);
        let _ = writeln!(out, "  (export \"{escaped}\" (func {}))", exp.func_index);
    }
    crate::data::format_data_segments(&module.data, &mut out);
    out.push_str(")\n");
    out
}

fn format_func(func: &WasmFunc, idx: usize, out: &mut String) {
    let _ = write!(out, "  (func ${} (;{};)", sanitize_ident(&func.name), idx);
    for (p_idx, p) in func.params.iter().enumerate() {
        let _ = write!(out, " (param $p{p_idx} {})", p.wat_name());
    }
    for r in &func.results {
        let _ = write!(out, " (result {})", r.wat_name());
    }
    out.push('\n');

    if !func.locals.is_empty() {
        let param_count = func.params.len();
        out.push_str("   ");
        for (l_idx, l) in func.locals.iter().enumerate() {
            let _ = write!(out, " (local $l{} {})", param_count + l_idx, l.wat_name());
        }
        out.push('\n');
    }

    let mut indent = 2usize;
    for instr in &func.body {
        match instr {
            WasmInstr::Else => {
                indent = indent.saturating_sub(1);
                push_indent(out, indent);
                out.push_str("else\n");
                indent += 1;
            }
            WasmInstr::End => {
                indent = indent.saturating_sub(1);
                push_indent(out, indent);
                out.push_str("end\n");
            }
            WasmInstr::Block(bt) => {
                push_indent(out, indent);
                let _ = writeln!(out, "block{}", format_block_type(*bt));
                indent += 1;
            }
            WasmInstr::Loop(bt) => {
                push_indent(out, indent);
                let _ = writeln!(out, "loop{}", format_block_type(*bt));
                indent += 1;
            }
            WasmInstr::If(bt) => {
                push_indent(out, indent);
                let _ = writeln!(out, "if{}", format_block_type(*bt));
                indent += 1;
            }
            _ => {
                push_indent(out, indent);
                format_simple_instr(instr, out);
                out.push('\n');
            }
        }
    }

    out.push_str("  )\n");
}

fn push_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn format_block_type(bt: BlockType) -> String {
    match bt {
        BlockType::Empty => String::new(),
        BlockType::Val(ty) => format!(" (result {})", ty.wat_name()),
    }
}

fn format_simple_instr(instr: &WasmInstr, out: &mut String) {
    match instr {
        WasmInstr::Br(lbl) => {
            let _ = write!(out, "br {lbl}");
        }
        WasmInstr::BrIf(lbl) => {
            let _ = write!(out, "br_if {lbl}");
        }
        WasmInstr::BrTable(targets, default) => {
            out.push_str("br_table");
            for t in targets {
                let _ = write!(out, " {t}");
            }
            let _ = write!(out, " {default}");
        }
        WasmInstr::Call(idx) => {
            let _ = write!(out, "call {idx}");
        }
        WasmInstr::LocalGet(idx) => {
            let _ = write!(out, "local.get {idx}");
        }
        WasmInstr::LocalSet(idx) => {
            let _ = write!(out, "local.set {idx}");
        }
        WasmInstr::LocalTee(idx) => {
            let _ = write!(out, "local.tee {idx}");
        }
        WasmInstr::GlobalGet(idx) => {
            let _ = write!(out, "global.get {idx}");
        }
        WasmInstr::GlobalSet(idx) => {
            let _ = write!(out, "global.set {idx}");
        }
        WasmInstr::I32Load { align, offset } => format_mem_op("i32.load", *align, 2, *offset, out),
        WasmInstr::I64Load { align, offset } => format_mem_op("i64.load", *align, 3, *offset, out),
        WasmInstr::F32Load { align, offset } => format_mem_op("f32.load", *align, 2, *offset, out),
        WasmInstr::F64Load { align, offset } => format_mem_op("f64.load", *align, 3, *offset, out),
        WasmInstr::I32Load8S { align, offset } => format_mem_op("i32.load8_s", *align, 0, *offset, out),
        WasmInstr::I32Load8U { align, offset } => format_mem_op("i32.load8_u", *align, 0, *offset, out),
        WasmInstr::I32Load16S { align, offset } => format_mem_op("i32.load16_s", *align, 1, *offset, out),
        WasmInstr::I32Load16U { align, offset } => format_mem_op("i32.load16_u", *align, 1, *offset, out),
        WasmInstr::I32Store { align, offset } => format_mem_op("i32.store", *align, 2, *offset, out),
        WasmInstr::I64Store { align, offset } => format_mem_op("i64.store", *align, 3, *offset, out),
        WasmInstr::F32Store { align, offset } => format_mem_op("f32.store", *align, 2, *offset, out),
        WasmInstr::F64Store { align, offset } => format_mem_op("f64.store", *align, 3, *offset, out),
        WasmInstr::I32Store8 { align, offset } => format_mem_op("i32.store8", *align, 0, *offset, out),
        WasmInstr::I32Store16 { align, offset } => format_mem_op("i32.store16", *align, 1, *offset, out),
        WasmInstr::I32Const(v) => {
            let _ = write!(out, "i32.const {v}");
        }
        WasmInstr::I64Const(v) => {
            let _ = write!(out, "i64.const {v}");
        }
        WasmInstr::F32Const(v) => {
            let _ = write!(out, "f32.const {}", format_f32(*v));
        }
        WasmInstr::F64Const(v) => {
            let _ = write!(out, "f64.const {}", format_f64(*v));
        }
        _ => {
            out.push_str(mnemonic(instr));
        }
    }
}

fn format_mem_op(op: &str, align: u32, natural_align: u32, offset: u32, out: &mut String) {
    out.push_str(op);
    if offset != 0 {
        let _ = write!(out, " offset={offset}");
    }
    if align != natural_align {
        let _ = write!(out, " align={}", 1u64 << align);
    }
}

fn format_f32(v: f32) -> String {
    if v.is_nan() {
        "nan".to_owned()
    } else if v.is_infinite() {
        if v.is_sign_negative() { "-inf" } else { "inf" }.to_owned()
    } else {
        format!("{v}")
    }
}

fn format_f64(v: f64) -> String {
    if v.is_nan() {
        "nan".to_owned()
    } else if v.is_infinite() {
        if v.is_sign_negative() { "-inf" } else { "inf" }.to_owned()
    } else {
        format!("{v}")
    }
}

fn sanitize_ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("fn");
    }
    out
}

fn escape_wat_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

const fn mnemonic(instr: &WasmInstr) -> &'static str {
    match instr {
        WasmInstr::Unreachable => "unreachable",
        WasmInstr::Nop => "nop",
        WasmInstr::Return => "return",
        WasmInstr::Drop => "drop",
        WasmInstr::Select => "select",
        WasmInstr::I32Eqz => "i32.eqz",
        WasmInstr::I32Eq => "i32.eq",
        WasmInstr::I32Ne => "i32.ne",
        WasmInstr::I32LtS => "i32.lt_s",
        WasmInstr::I32LtU => "i32.lt_u",
        WasmInstr::I32GtS => "i32.gt_s",
        WasmInstr::I32GtU => "i32.gt_u",
        WasmInstr::I32LeS => "i32.le_s",
        WasmInstr::I32LeU => "i32.le_u",
        WasmInstr::I32GeS => "i32.ge_s",
        WasmInstr::I32GeU => "i32.ge_u",
        WasmInstr::I64Eqz => "i64.eqz",
        WasmInstr::I64Eq => "i64.eq",
        WasmInstr::I64Ne => "i64.ne",
        WasmInstr::I64LtS => "i64.lt_s",
        WasmInstr::I64LtU => "i64.lt_u",
        WasmInstr::I64GtS => "i64.gt_s",
        WasmInstr::I64GtU => "i64.gt_u",
        WasmInstr::I64LeS => "i64.le_s",
        WasmInstr::I64LeU => "i64.le_u",
        WasmInstr::I64GeS => "i64.ge_s",
        WasmInstr::I64GeU => "i64.ge_u",
        WasmInstr::F32Eq => "f32.eq",
        WasmInstr::F32Ne => "f32.ne",
        WasmInstr::F32Lt => "f32.lt",
        WasmInstr::F32Gt => "f32.gt",
        WasmInstr::F32Le => "f32.le",
        WasmInstr::F32Ge => "f32.ge",
        WasmInstr::F64Eq => "f64.eq",
        WasmInstr::F64Ne => "f64.ne",
        WasmInstr::F64Lt => "f64.lt",
        WasmInstr::F64Gt => "f64.gt",
        WasmInstr::F64Le => "f64.le",
        WasmInstr::F64Ge => "f64.ge",
        WasmInstr::I32Add => "i32.add",
        WasmInstr::I32Sub => "i32.sub",
        WasmInstr::I32Mul => "i32.mul",
        WasmInstr::I32DivS => "i32.div_s",
        WasmInstr::I32DivU => "i32.div_u",
        WasmInstr::I32RemS => "i32.rem_s",
        WasmInstr::I32RemU => "i32.rem_u",
        WasmInstr::I32And => "i32.and",
        WasmInstr::I32Or => "i32.or",
        WasmInstr::I32Xor => "i32.xor",
        WasmInstr::I32Shl => "i32.shl",
        WasmInstr::I32ShrS => "i32.shr_s",
        WasmInstr::I32ShrU => "i32.shr_u",
        WasmInstr::I64Add => "i64.add",
        WasmInstr::I64Sub => "i64.sub",
        WasmInstr::I64Mul => "i64.mul",
        WasmInstr::I64DivS => "i64.div_s",
        WasmInstr::I64DivU => "i64.div_u",
        WasmInstr::I64RemS => "i64.rem_s",
        WasmInstr::I64RemU => "i64.rem_u",
        WasmInstr::I64And => "i64.and",
        WasmInstr::I64Or => "i64.or",
        WasmInstr::I64Xor => "i64.xor",
        WasmInstr::I64Shl => "i64.shl",
        WasmInstr::I64ShrS => "i64.shr_s",
        WasmInstr::I64ShrU => "i64.shr_u",
        WasmInstr::F32Neg => "f32.neg",
        WasmInstr::F32Add => "f32.add",
        WasmInstr::F32Sub => "f32.sub",
        WasmInstr::F32Mul => "f32.mul",
        WasmInstr::F32Div => "f32.div",
        WasmInstr::F64Neg => "f64.neg",
        WasmInstr::F64Add => "f64.add",
        WasmInstr::F64Sub => "f64.sub",
        WasmInstr::F64Mul => "f64.mul",
        WasmInstr::F64Div => "f64.div",
        WasmInstr::I32WrapI64 => "i32.wrap_i64",
        WasmInstr::I32TruncF32S => "i32.trunc_f32_s",
        WasmInstr::I32TruncF32U => "i32.trunc_f32_u",
        WasmInstr::I32TruncF64S => "i32.trunc_f64_s",
        WasmInstr::I32TruncF64U => "i32.trunc_f64_u",
        WasmInstr::I64ExtendI32S => "i64.extend_i32_s",
        WasmInstr::I64ExtendI32U => "i64.extend_i32_u",
        WasmInstr::I64TruncF32S => "i64.trunc_f32_s",
        WasmInstr::I64TruncF32U => "i64.trunc_f32_u",
        WasmInstr::I64TruncF64S => "i64.trunc_f64_s",
        WasmInstr::I64TruncF64U => "i64.trunc_f64_u",
        WasmInstr::F32ConvertI32S => "f32.convert_i32_s",
        WasmInstr::F32ConvertI32U => "f32.convert_i32_u",
        WasmInstr::F32ConvertI64S => "f32.convert_i64_s",
        WasmInstr::F32ConvertI64U => "f32.convert_i64_u",
        WasmInstr::F32DemoteF64 => "f32.demote_f64",
        WasmInstr::F64ConvertI32S => "f64.convert_i32_s",
        WasmInstr::F64ConvertI32U => "f64.convert_i32_u",
        WasmInstr::F64ConvertI64S => "f64.convert_i64_s",
        WasmInstr::F64ConvertI64U => "f64.convert_i64_u",
        WasmInstr::F64PromoteF32 => "f64.promote_f32",
        _ => "nop",
    }
}
