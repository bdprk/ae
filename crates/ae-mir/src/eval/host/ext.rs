//! Remaining host builtins: alloc, dyn, process, strings, and small helpers.

use std::cell::RefCell;
use std::process::Command;
use std::rc::Rc;

use super::{as_int, as_str, as_vector, need, wrap_result};
use crate::eval::{MirEvalError, MirValue};
use crate::ir::{BasicBlockId, Body, Place};

pub(super) fn dispatch(
    host: &mut super::BuiltinHost,
    body: &Body,
    dest: &Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    if let Some(value) = super::sync::dispatch(host, block, name, args)? {
        return Ok(value);
    }
    if let Some(value) = super::net::dispatch(host, body, dest, block, name, args)? {
        return Ok(value);
    }
    match name {
        "ae_std_alloc" | "ae_std_alloc_aligned" => {
            let size = as_int(block, need(block, args, 0, name)?)?;
            if !(0..=64 * 1024 * 1024).contains(&size) {
                let line = args.get(1).and_then(|v| as_int(block, v).ok()).unwrap_or(0) as usize;
                let column = args.get(2).and_then(|v| as_int(block, v).ok()).unwrap_or(0) as usize;
                return Err(MirEvalError::Spanned {
                    line,
                    column,
                    source: Box::new(trap(block, "out of memory")),
                });
            }
            let slots = (size as usize).max(1);
            Ok(MirValue::ptr(
                Rc::new(RefCell::new(vec![MirValue::Unit; slots])),
                0,
            ))
        }
        "ae_std_free" | "ae_std_free_aligned" => Ok(need(block, args, 0, name)?.clone()),
        "ptr_null" => Ok(MirValue::i64(0)),
        "ptr_is_null" => Ok(MirValue::Bool(is_null(need(block, args, 0, name)?))),
        "ptr_cast" | "ptr_cast_mut" => Ok(need(block, args, 0, name)?.clone()),
        "ptr_write" => {
            write_ptr(block, need(block, args, 0, name)?, need(block, args, 1, name)?.peel())?;
            Ok(MirValue::i64(0))
        }
        "ptr_drop_in_place" => {
            // Scalar pointees have no owned state; dropping them is a no-op.
            if let Ok((buf, index)) = ptr_parts(block, need(block, args, 0, name)?) {
                let current = buf.borrow().get(index).map(MirValue::peel);
                if !matches!(
                    current,
                    Some(
                        MirValue::Int(_, _)
                            | MirValue::Bool(_)
                            | MirValue::Float(_, _)
                            | MirValue::Char(_)
                            | MirValue::Unit
                    ) | None
                ) {
                    write_ptr(block, need(block, args, 0, name)?, MirValue::Unit)?;
                }
            }
            Ok(MirValue::i64(0))
        }
        "ptr_offset" | "byte_offset" => {
            ptr_offset(block, name, need(block, args, 0, name)?, need(block, args, 1, name)?)
        }
        "dyn_cast" => {
            let vtid = as_int(block, need(block, args, 1, name)?)? as usize;
            Ok(MirValue::Dyn {
                vtid,
                data: Box::new(need(block, args, 0, name)?.peel()),
            })
        }
        "sort_field" | "reverse_field" => {
            let vec = as_vector(block, need(block, args, 0, name)?)?;
            if name == "reverse_field" {
                vec.borrow_mut().reverse();
            } else {
                vec.borrow_mut().sort_by(|a, b| match (a.peel(), b.peel()) {
                    (MirValue::Int(x, _), MirValue::Int(y, _)) => x.cmp(&y),
                    (MirValue::Float(x, _), MirValue::Float(y, _)) => super::math::float_order(x, y),
                    (MirValue::String(x), MirValue::String(y)) => x.cmp(&y),
                    _ => std::cmp::Ordering::Equal,
                });
            }
            Ok(MirValue::Unit)
        }
        "swap" | "swap_strings" => {
            let vec = as_vector(block, need(block, args, 0, name)?)?;
            let i = as_int(block, need(block, args, 1, name)?)? as usize;
            let j = as_int(block, need(block, args, 2, name)?)? as usize;
            let mut elems = vec.borrow_mut();
            if i >= elems.len() || j >= elems.len() {
                return Err(MirEvalError::IndexOutOfBounds {
                    block,
                    index: i.max(j) as i128,
                    len: elems.len(),
                });
            }
            elems.swap(i, j);
            Ok(MirValue::Unit)
        }
        "ae_bits_f64" => {
            let bits = as_int(block, need(block, args, 0, name)?)? as u64;
            Ok(MirValue::f64(f64::from_bits(bits)))
        }
        "ae_extern_probe" => {
            let v = as_int(block, need(block, args, 0, name)?)? as i64;
            Ok(MirValue::i64(v * 2 + 1))
        }
        "ae_borrowed_probe" | "ae_owned_probe" => probe_sum(block, args),
        "ae_callback_register" => {
            host.store_callback(Some(need(block, args, 0, name)?.peel()));
            Ok(MirValue::i64(0))
        }
        "ae_callback_unregister" => {
            host.store_callback(None);
            Ok(MirValue::i64(0))
        }
        "ae_callback_registered" => Ok(MirValue::i64(i64::from(host.load_callback().is_some()))),
        "ae_f64_bits" | "ae_f" => {
            let v = match need(block, args, 0, name)?.peel() {
                MirValue::Float(v, _) => v,
                other => {
                    return Err(MirEvalError::TypeMismatch {
                        block,
                        detail: format!("expected float, found {other:?}"),
                    });
                }
            };
            Ok(MirValue::i64(v.to_bits() as i64))
        }
        "checked_add" | "checked_sub" | "checked_mul" | "checked_div" | "checked_rem" => {
            checked_int(body, dest, block, name, args)
        }
        "checked_neg" => checked_neg(body, dest, block, args),
        "saturating_add" | "saturating_sub" | "saturating_mul" => super::math::saturate(block, name, args),
        "utf8_prefix" => {
            let text = as_str(block, need(block, args, 0, name)?)?;
            let n = as_int(block, need(block, args, 1, name)?)?;
            if n < 0 {
                return Err(MirEvalError::Trap { block, message: "character index out of bounds".into() });
            }
            Ok(MirValue::String(text.chars().take(n as usize).collect()))
        }
        "count_lines_with" => {
            let text = as_str(block, need(block, args, 0, name)?)?;
            let pattern = as_str(block, need(block, args, 1, name)?)?;
            let count = if text.is_empty() {
                0
            } else {
                text.lines().filter(|line| line.contains(&pattern)).count()
            };
            Ok(MirValue::i64(count as i64))
        }
        "read_file_bytes" => {
            let path = as_str(block, need(block, args, 0, name)?)?;
            let offset = as_int(block, need(block, args, 1, name)?)?;
            let limit = as_int(block, need(block, args, 2, name)?)?.max(0) as usize;
            if offset < 0 {
                wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String("negative file read offset".to_string()),
                )
            } else {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        let offset = offset as usize;
                        let end = (offset + limit).min(bytes.len());
                        let slice = if offset >= bytes.len() {
                            &[]
                        } else {
                            &bytes[offset..end]
                        };
                        wrap_result(
                            body,
                            dest,
                            block,
                            true,
                            MirValue::vector(slice.iter().map(|b| MirValue::i64(i64::from(*b))).collect()),
                        )
                    }
                    Err(_) => wrap_result(
                        body,
                        dest,
                        block,
                        false,
                        MirValue::String("cannot open file".to_string()),
                    ),
                }
            }
        }
        "read_stdin" | "read_stdin_line" => {
            let mut buf = String::new();
            let _ = std::io::stdin().read_line(&mut buf);
            if name == "read_stdin_line" {
                while buf.ends_with('\n') || buf.ends_with('\r') {
                    buf.pop();
                }
            }
            Ok(MirValue::String(buf))
        }
        "run_command" => run_command(body, dest, block, args),
        "proc_spawn" | "proc_spawn_pty" | "proc_wait" | "proc_read" | "proc_write" | "proc_kill"
        | "proc_close" | "proc_pty_resize" | "ae_proc_wait_read_ffi" => {
            super::proc::dispatch(host, block, name, args)
        }
        "term_cols" => Ok(MirValue::i64(80)),
        "term_rows" => Ok(MirValue::i64(24)),
        "term_raw_on" => Ok(MirValue::i64(0)),
        "term_raw_off" => Ok(MirValue::Unit),
        "term_read_key" => Ok(MirValue::String(String::new())),
        "ae_term_resize_pending_ffi" => Ok(MirValue::i64(0)),
        "plugin_open" | "plugin_call" | "plugin_close" => Ok(MirValue::i64(0)),
        other => Err(MirEvalError::UnknownFunction {
            block,
            name: other.to_string(),
        }),
    }
}

fn is_null(value: &MirValue) -> bool {
    matches!(value.peel(), MirValue::Int(0, _) | MirValue::Unit)
}

type PtrParts = (Rc<RefCell<Vec<MirValue>>>, usize);

fn ptr_parts(block: BasicBlockId, ptr: &MirValue) -> Result<PtrParts, MirEvalError> {
    match ptr.peel() {
        MirValue::Ptr { buf, index } => Ok((buf, index)),
        MirValue::Alias(cell) | MirValue::Owner(cell) => Ok((
            Rc::new(RefCell::new(vec![cell.borrow().clone()])),
            0,
        )),
        found => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("expected pointer, found {found:?}"),
        }),
    }
}

fn write_ptr(block: BasicBlockId, ptr: &MirValue, value: MirValue) -> Result<(), MirEvalError> {
    let (buf, index) = ptr_parts(block, ptr)?;
    let mut slots = buf.borrow_mut();
    if index >= slots.len() {
        return Err(MirEvalError::IndexOutOfBounds {
            block,
            index: index as i128,
            len: slots.len(),
        });
    }
    slots[index] = value;
    Ok(())
}

fn ptr_offset(
    block: BasicBlockId,
    name: &str,
    ptr: &MirValue,
    count: &MirValue,
) -> Result<MirValue, MirEvalError> {
    let (buf, index) = ptr_parts(block, ptr)?;
    let mut delta = as_int(block, count)?;
    if name == "byte_offset" {
        delta /= 8;
    }
    let next = index as i128 + delta;
    if next < 0 {
        return Err(trap(block, "pointer offset out of bounds"));
    }
    Ok(MirValue::ptr(buf, next as usize))
}

fn probe_sum(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let (buf, index) = ptr_parts(block, need(block, args, 0, "probe")?)?;
    let len = as_int(block, need(block, args, 1, "probe")?)?.max(0) as usize;
    let slots = buf.borrow();
    let mut total = 0i64;
    for at in 0..len {
        if let Some(MirValue::Int(v, _)) = slots.get(index + at).map(MirValue::peel) {
            total += v as i64;
        }
    }
    Ok(MirValue::i64(total))
}

fn run_command(
    body: &Body,
    dest: &Place,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let program = as_str(block, need(block, args, 0, "run_command")?)?;
    let argv = as_vector(block, need(block, args, 1, "run_command")?)?;
    let mut cmd = Command::new(&program);
    for arg in argv.borrow().iter() {
        cmd.arg(as_str(block, arg)?);
    }
    match cmd.output() {
        Ok(out) => wrap_result(
            body,
            dest,
            block,
            true,
            MirValue::Aggregate {
                kind: crate::ir::AggregateKind::Struct(0),
                fields: vec![
                    MirValue::i64(out.status.code().unwrap_or(1) as i64),
                    MirValue::String(String::from_utf8_lossy(&out.stdout).into_owned()),
                    MirValue::String(String::from_utf8_lossy(&out.stderr).into_owned()),
                ],
            },
        ),
        Err(_) => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String("cannot start the program".to_string()),
        ),
    }
}

fn checked_int(
    body: &Body,
    dest: &Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let left = need(block, args, 0, name)?.peel();
    let ty = match left {
        MirValue::Int(_, ty) => ty,
        _ => ae_ty::IntTy::I64,
    };
    let a = as_int(block, &left)?;
    let b = as_int(block, need(block, args, 1, name)?)?;
    let result = checked_width(a, b, ty, name);
    match result {
        Some(n) => wrap_result(body, dest, block, true, MirValue::Int(n, ty)),
        None => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String("integer overflow".to_string()),
        ),
    }
}

fn checked_neg(
    body: &Body,
    dest: &Place,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let left = need(block, args, 0, "checked_neg")?.peel();
    let ty = match left {
        MirValue::Int(_, ty) => ty,
        _ => ae_ty::IntTy::I64,
    };
    let v = as_int(block, &left)?;
    match checked_width(v, 0, ty, "checked_neg") {
        Some(n) => wrap_result(body, dest, block, true, MirValue::Int(n, ty)),
        None => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String("integer overflow".to_string()),
        ),
    }
}

fn checked_width(a: i128, b: i128, ty: ae_ty::IntTy, name: &str) -> Option<i128> {
    macro_rules! signed {
        ($t:ty) => {{
            let a = <$t>::try_from(a).ok()?;
            let b = <$t>::try_from(b).ok()?;
            let out = match name {
                "checked_sub" => a.checked_sub(b),
                "checked_mul" => a.checked_mul(b),
                "checked_div" => {
                    if b == 0 {
                        None
                    } else {
                        a.checked_div(b)
                    }
                }
                "checked_rem" => {
                    if b == 0 {
                        None
                    } else {
                        a.checked_rem(b)
                    }
                }
                "checked_neg" => a.checked_neg(),
                _ => a.checked_add(b),
            }?;
            Some(i128::from(out))
        }};
    }
    macro_rules! unsigned {
        ($t:ty) => {{
            let a = <$t>::try_from(a).ok()?;
            let b = <$t>::try_from(b).ok()?;
            let out = match name {
                "checked_sub" => a.checked_sub(b),
                "checked_mul" => a.checked_mul(b),
                "checked_div" => {
                    if b == 0 {
                        None
                    } else {
                        a.checked_div(b)
                    }
                }
                "checked_rem" => {
                    if b == 0 {
                        None
                    } else {
                        a.checked_rem(b)
                    }
                }
                "checked_neg" => a.checked_neg(),
                _ => a.checked_add(b),
            }?;
            Some(i128::from(out))
        }};
    }
    match ty {
        ae_ty::IntTy::I8 => signed!(i8),
        ae_ty::IntTy::I16 => signed!(i16),
        ae_ty::IntTy::I32 => signed!(i32),
        ae_ty::IntTy::U8 => unsigned!(u8),
        ae_ty::IntTy::U16 => unsigned!(u16),
        ae_ty::IntTy::U32 => unsigned!(u32),
        ae_ty::IntTy::U64 | ae_ty::IntTy::Usize => unsigned!(u64),
        _ => signed!(i64),
    }
}

fn trap(block: BasicBlockId, message: &str) -> MirEvalError {
    MirEvalError::AssertionFailed {
        block,
        message: message.to_string(),
    }
}
