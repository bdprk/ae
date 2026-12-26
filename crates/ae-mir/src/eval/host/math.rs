//! Math and parse builtins for the MIR host adapter.

use ae_ty::{FloatTy, IntTy};

use super::{as_int, as_str, need, wrap_result};
use crate::eval::{MirEvalError, MirValue};
use crate::ir::BasicBlockId;

pub(super) fn float_unop(
    block: BasicBlockId,
    name: &str,
    value: &MirValue,
) -> Result<MirValue, MirEvalError> {
    let v = match value.peel() {
        MirValue::Float(v, _) => v,
        MirValue::Int(v, _) => v as f64,
        other => {
            return Err(MirEvalError::TypeMismatch {
                block,
                detail: format!("expected float, found {other:?}"),
            });
        }
    };
    let out = match name {
        "sqrt" => v.sqrt(),
        "floor" => v.floor(),
        "ceil" => v.ceil(),
        "round" => v.round(),
        "exp" => v.exp(),
        "log" => v.ln(),
        "sin" => v.sin(),
        "cos" => v.cos(),
        _ => v.abs(),
    };
    Ok(MirValue::Float(out, FloatTy::F64))
}

pub(super) fn float_binop(
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let a = as_float(block, need(block, args, 0, name)?)?;
    let b = as_float(block, need(block, args, 1, name)?)?;
    Ok(MirValue::Float(
        if name == "pow" { a.powf(b) } else { a.atan2(b) },
        FloatTy::F64,
    ))
}

pub(super) fn min_max(
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let a = need(block, args, 0, name)?.peel();
    let b = need(block, args, 1, name)?.peel();
    match (a, b) {
        (MirValue::Int(x, ty), MirValue::Int(y, _)) => {
            let v = if name.contains("min") { x.min(y) } else { x.max(y) };
            Ok(MirValue::Int(v, ty))
        }
        (MirValue::Float(x, ty), MirValue::Float(y, _)) => {
            let v = if name.contains("min") { x.min(y) } else { x.max(y) };
            Ok(MirValue::Float(v, ty))
        }
        (x, _) => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected numeric pair, found {x:?}"),
        }),
    }
}

pub(super) fn parse_int(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let s = as_str(block, need(block, args, 0, "parse_int")?)?;
    match parse_i64_text(&s) {
        Ok(v) => wrap_result(body, dest, block, true, MirValue::i64(v)),
        Err(message) => wrap_result(body, dest, block, false, MirValue::String(message)),
    }
}

pub(super) fn parse_f64(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let s = as_str(block, need(block, args, 0, "parse_f64")?)?;
    match s.parse::<f64>() {
        Ok(v) => wrap_result(body, dest, block, true, MirValue::f64(v)),
        Err(_) => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String("invalid float literal".to_string()),
        ),
    }
}

pub(super) fn wrap_arith(
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let left = need(block, args, 0, name)?.peel();
    let right = need(block, args, 1, name)?.peel();
    let ty = int_ty(&left);
    let a = as_int(block, &left)?;
    let b = as_int(block, &right)?;
    let raw = match name {
        "wrapping_add" => a.wrapping_add(b),
        "wrapping_sub" => a.wrapping_sub(b),
        _ => a.wrapping_mul(b),
    };
    Ok(MirValue::Int(wrap_width(raw, ty), ty))
}

pub(super) fn wrap_neg(block: BasicBlockId, value: &MirValue) -> Result<MirValue, MirEvalError> {
    let peeled = value.peel();
    let ty = int_ty(&peeled);
    let v = as_int(block, &peeled)?;
    Ok(MirValue::Int(wrap_width(v.wrapping_neg(), ty), ty))
}

pub(super) fn saturate(
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let left = need(block, args, 0, name)?.peel();
    let right = need(block, args, 1, name)?.peel();
    let ty = int_ty(&left);
    let a = as_int(block, &left)?;
    let b = as_int(block, &right)?;
    let raw = match name {
        "saturating_sub" => a.saturating_sub(b),
        "saturating_mul" => a.saturating_mul(b),
        _ => a.saturating_add(b),
    };
    Ok(MirValue::Int(clamp_width(raw, ty), ty))
}

pub(super) fn to_i64(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    value: &MirValue,
) -> Result<MirValue, MirEvalError> {
    match value.peel() {
        MirValue::Int(v, _) => wrap_result(body, dest, block, true, MirValue::i64(v as i64)),
        MirValue::Float(v, _) => {
            if !v.is_finite() {
                wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String("f64 value is not finite".to_string()),
                )
            } else if v < i64::MIN as f64 || v >= 9223372036854775808.0 {
                wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String("f64 value is outside the i64 range".to_string()),
                )
            } else if (v as i64) as f64 != v {
                wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String("f64 value is not an exact integer".to_string()),
                )
            } else {
                wrap_result(body, dest, block, true, MirValue::i64(v as i64))
            }
        }
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected integer or float, found {other:?}"),
        }),
    }
}

pub(super) fn format_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x < 0.0 {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    let fixed = if x > -1e17 && x < 1e17 {
        fixed_float_text(x)
    } else {
        None
    };
    let scientific = scientific_float_text(x);
    let chosen = match (fixed, scientific) {
        (Some(fixed), Some((scientific, scientific_len))) => {
            if scientific_len < fixed.len() {
                scientific
            } else {
                fixed
            }
        }
        (Some(fixed), None) => fixed,
        (None, Some((scientific, _))) => scientific,
        (None, None) => return "nan".to_owned(),
    };
    if !chosen.contains('.') && !chosen.contains('e') {
        return format!("{chosen}.0");
    }
    chosen
}

pub(super) fn float_order(x: f64, y: f64) -> std::cmp::Ordering {
    match (x.is_nan(), y.is_nan()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (false, false) => x.total_cmp(&y),
    }
}

fn parse_i64_text(text: &str) -> Result<i64, String> {
    let bytes = text.as_bytes();
    let mut at = 0usize;
    let mut negative = false;
    if !bytes.is_empty() && (bytes[0] == b'-' || bytes[0] == b'+') {
        negative = bytes[0] == b'-';
        at = 1;
    }
    if at >= bytes.len() {
        return Err("empty or sign-only integer".to_string());
    }
    let mut magnitude: u64 = 0;
    let limit = if negative {
        (i64::MAX as u64) + 1
    } else {
        i64::MAX as u64
    };
    for &byte in &bytes[at..] {
        if !byte.is_ascii_digit() {
            return Err("not a base-10 integer".to_string());
        }
        let digit = u64::from(byte - b'0');
        if magnitude > (limit - digit) / 10 {
            return Err("integer out of i64 range".to_string());
        }
        magnitude = magnitude * 10 + digit;
    }
    if negative {
        if magnitude == (i64::MAX as u64) + 1 {
            Ok(i64::MIN)
        } else {
            Ok(-(magnitude as i64))
        }
    } else {
        Ok(magnitude as i64)
    }
}

fn int_ty(value: &MirValue) -> IntTy {
    match value {
        MirValue::Int(_, ty) => *ty,
        _ => IntTy::I64,
    }
}

fn wrap_width(value: i128, ty: IntTy) -> i128 {
    match ty {
        IntTy::I8 => i128::from(value as i8),
        IntTy::I16 => i128::from(value as i16),
        IntTy::I32 => i128::from(value as i32),
        IntTy::Isize => (value as isize) as i128,
        IntTy::U8 => i128::from(value as u8),
        IntTy::U16 => i128::from(value as u16),
        IntTy::U32 => i128::from(value as u32),
        IntTy::U64 | IntTy::Usize => (value as u64) as i128,
        _ => i128::from(value as i64),
    }
}

fn clamp_width(value: i128, ty: IntTy) -> i128 {
    let (min, max) = match ty {
        IntTy::I8 => (i128::from(i8::MIN), i128::from(i8::MAX)),
        IntTy::I16 => (i128::from(i16::MIN), i128::from(i16::MAX)),
        IntTy::I32 => (i128::from(i32::MIN), i128::from(i32::MAX)),
        IntTy::Isize => (isize::MIN as i128, isize::MAX as i128),
        IntTy::U8 => (0, i128::from(u8::MAX)),
        IntTy::U16 => (0, i128::from(u16::MAX)),
        IntTy::U32 => (0, i128::from(u32::MAX)),
        IntTy::U64 | IntTy::Usize => (0, u64::MAX as i128),
        _ => (i128::from(i64::MIN), i128::from(i64::MAX)),
    };
    value.clamp(min, max)
}

fn fixed_float_text(x: f64) -> Option<String> {
    for decimals in 0..=17 {
        let mut text = format!("{x:.decimals$}");
        if text.parse::<f64>().ok() != Some(x) {
            continue;
        }
        if let Some(dot) = text.find('.') {
            while text.len() > dot + 2 && text.ends_with('0') {
                text.pop();
            }
        }
        return Some(text);
    }
    None
}

fn scientific_float_text(x: f64) -> Option<(String, usize)> {
    for digits in 1..=17 {
        let raw = format!("{x:.*e}", digits - 1);
        if raw.parse::<f64>().ok() == Some(x) {
            let (mantissa, exponent) = raw.split_once('e')?;
            let (sign, digits_text) = match exponent.strip_prefix('-') {
                Some(rest) => ('-', rest),
                None => ('+', exponent.strip_prefix('+').unwrap_or(exponent)),
            };
            let text = format!("{mantissa}e{sign}{digits_text}");
            let printf_len = mantissa.len() + 2 + digits_text.len().max(2);
            return Some((text, printf_len));
        }
    }
    None
}

fn as_float(block: BasicBlockId, value: &MirValue) -> Result<f64, MirEvalError> {
    match value.peel() {
        MirValue::Float(v, _) => Ok(v),
        MirValue::Int(v, _) => Ok(v as f64),
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected float, found {other:?}"),
        }),
    }
}
