//! Expression evaluation, scalar casts, integer-width methods and value formatting.

mod collections;
mod concurrency;
mod io_os;
mod json_ops;
mod scalars;
mod strings;

use std::collections::HashMap;

use super::*;

pub(super) use scalars::format_val;
pub(super) use strings::unescape_str;

pub(super) fn eval_expr(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
    moving: bool,
) -> Result<Val, Flow> {
    match expr {
        Expr::Number(n) => Ok(Val::Int(*n)),
        Expr::FloatLit(x) => Ok(Val::Float(*x)),
        Expr::BoolLit(b) => Ok(Val::Bool(*b)),
        Expr::CharLit(c) => Ok(Val::Char(*c)),
        Expr::Unit => Ok(Val::Unit),
        Expr::StrLit(s, _, _) => Ok(Val::Str(unescape_str(s))),
        Expr::Variable(id, ty, line, col) => {
            let val = read_var(locals, caller_locals, *id, *line, *col)?;
            if moving
                && is_owned_type(*ty, &env.program.structs, &env.program.enums)
                && !matches!(locals.get(id), Some(Val::Ref(_)))
            {
                locals.insert(*id, Val::Moved);
            }
            Ok(val)
        }
        Expr::Field(base, fname, _) => {
            collections::eval_field_access(env, base, fname, locals, caller_locals)
        }
        Expr::StructLit(sid, values) => {
            let def = env
                .program
                .structs
                .get(*sid)
                .ok_or_else(|| Flow::Trap("internal: missing struct def".to_owned()))?
                .clone();
            let mut fields = HashMap::new();
            for ((fname, _), vexpr) in def.fields.iter().zip(values.iter()) {
                let v = eval_expr(env, vexpr, locals, caller_locals, true)?;
                fields.insert(fname.clone(), v);
            }
            Ok(Val::Struct(*sid, fields))
        }
        Expr::EnumLit(_, eid, vidx, values) => {
            let mut payloads = Vec::with_capacity(values.len());
            for vexpr in values {
                payloads.push(eval_expr(env, vexpr, locals, caller_locals, true)?);
            }
            Ok(Val::Enum(*eid, *vidx, payloads))
        }
        Expr::VecLit(..)
        | Expr::StrVecNew(..)
        | Expr::F64VecNew(..)
        | Expr::Index(..)
        | Expr::VecIndex(..)
        | Expr::VecIndexOf(..)
        | Expr::SliceOf(..)
        | Expr::SliceIndex(..)
        | Expr::SliceRange(..)
        | Expr::StrVecIndex(..)
        | Expr::Len(..)
        | Expr::MapNew(..)
        | Expr::MapHas(..)
        | Expr::MapRemove(..)
        | Expr::MapGet(..)
        | Expr::MapInc(..)
        | Expr::MapKeys(..)
        | Expr::MapValues(..) => {
            collections::eval_collection_expr(env, expr, locals, caller_locals)
        }
        Expr::Join(..)
        | Expr::Bytes(..)
        | Expr::Contains(..)
        | Expr::ToI64(..)
        | Expr::Trim(..)
        | Expr::StrReplace(..)
        | Expr::StrRepeat(..)
        | Expr::StartsWith(..)
        | Expr::EndsWith(..)
        | Expr::Find(..)
        | Expr::Utf8Prefix(..)
        | Expr::Utf8Len(..)
        | Expr::Tokens(..)
        | Expr::SliceView(..)
        | Expr::CountLinesWith(..)
        | Expr::Split(..)
        | Expr::Lines(..)
        | Expr::Slice(..)
        | Expr::ParseInt(..)
        | Expr::ParseF64(..)
        | Expr::StrEq(..) => strings::eval_string_expr(env, expr, locals, caller_locals),
        Expr::ReadFile(..)
        | Expr::TryReadFile(..)
        | Expr::ReadFileBytes(..)
        | Expr::WriteFile(..)
        | Expr::WriteStdout(..)
        | Expr::WriteStderr(..)
        | Expr::SleepMs(..)
        | Expr::TryWriteFile(..)
        | Expr::TryAppendFile(..)
        | Expr::TryListDir(..)
        | Expr::PathExists(..)
        | Expr::PathIsDir(..)
        | Expr::TryFileInfo(..)
        | Expr::TryCopyFile(..)
        | Expr::TryReadLink(..)
        | Expr::TryRealPath(..)
        | Expr::TrySymlink(..)
        | Expr::TryRenamePath(..)
        | Expr::TryRemoveFile(..)
        | Expr::TryRemoveDir(..)
        | Expr::TryCreateDir(..)
        | Expr::SetCwd(..)
        | Expr::PathJoin(..)
        | Expr::PathName(..)
        | Expr::PathParent(..)
        | Expr::Args(..)
        | Expr::NowS
        | Expr::NowMs
        | Expr::RunCommand(..)
        | Expr::Env(..)
        | Expr::ReadStdin(..)
        | Expr::ReadLine(..)
        | Expr::Cwd(..) => io_os::eval_io_os_expr(env, expr, locals, caller_locals),
        Expr::JsonGet(..)
        | Expr::JsonBool(..)
        | Expr::JsonHas(..)
        | Expr::JsonLen(..)
        | Expr::JsonInt(..) => json_ops::eval_json_expr(env, expr, locals, caller_locals),
        Expr::MathCall(..)
        | Expr::IntMathCall(..)
        | Expr::Neg(..)
        | Expr::Not(..)
        | Expr::ToString(..)
        | Expr::BoolToString(..)
        | Expr::FloatToString(..)
        | Expr::ScalarCast(..)
        | Expr::IntMethod(..)
        | Expr::ToF64(..)
        | Expr::Binary(..) => scalars::eval_scalar_expr(env, expr, locals, caller_locals),
        Expr::ClosureLit(cid) => Ok(Val::Closure(*cid)),
        Expr::DynCast(..) | Expr::DynCall(..) => Err(Flow::Trap(
            "trait objects require the compiled backend; run without --interp".to_owned(),
        )),
        Expr::Call(fn_id, args, _) => invoke_call(env, *fn_id, args, locals, caller_locals),
        Expr::FnRef(fid, _) => Ok(Val::FnPtr(*fid)),
        Expr::FnCall(var_id, args, ..) => {
            let val = read_var(locals, caller_locals, *var_id, 0, 0)?;
            invoke_fn_val(env, val, args, locals, caller_locals)
        }
        Expr::FnExprCall(callee, args, ..) => {
            let val = eval_expr(env, callee, locals, caller_locals, false)?;
            invoke_fn_val(env, val, args, locals, caller_locals)
        }
        Expr::BorrowAs(..)
        | Expr::PtrCast(..)
        | Expr::PtrOffset(..)
        | Expr::PtrDropInPlace(..)
        | Expr::PtrWrite(..)
        | Expr::PtrNull(..)
        | Expr::PtrIsNull(..)
        | Expr::DerefPtr(..)
        | Expr::TcpListen(..)
        | Expr::TcpAccept(..)
        | Expr::TcpConnect(..)
        | Expr::TcpSend(..)
        | Expr::TcpRecv(..)
        | Expr::TcpRecvExact(..)
        | Expr::TcpRecvTimeout(..)
        | Expr::TcpSetNonblocking(..)
        | Expr::TcpWaitRead(..)
        | Expr::TcpTryRecv(..)
        | Expr::TcpAcceptTimeout(..)
        | Expr::TcpShutdownWrite(..)
        | Expr::TcpClose(..)
        | Expr::TlsConnect(..)
        | Expr::TlsSend(..)
        | Expr::TlsRecv(..)
        | Expr::TlsClose(..)
        | Expr::TermRawOn(..)
        | Expr::TermRawOff(..)
        | Expr::TermReadKey(..)
        | Expr::TermCols(..)
        | Expr::TermRows(..)
        | Expr::ProcSpawn(..)
        | Expr::ProcSpawnPty(..)
        | Expr::ProcPtyResize(..)
        | Expr::ProcRead(..)
        | Expr::ProcWrite(..)
        | Expr::ProcWait(..)
        | Expr::ProcKill(..)
        | Expr::ProcClose(..)
        | Expr::PluginOpen(..)
        | Expr::PluginCall(..)
        | Expr::PluginClose(..)
        | Expr::LockFile(..)
        | Expr::UnlockFile(..)
        | Expr::TcpPort(..)
        | Expr::TcpRecvQueued(..)
        | Expr::UdpBind(..)
        | Expr::UdpPort(..)
        | Expr::UdpSendTo(..)
        | Expr::UdpRecvFrom(..)
        | Expr::UdpRecvTimeout(..)
        | Expr::Spawn(..)
        | Expr::Wait(..)
        | Expr::AtomicNew(..)
        | Expr::AtomicLoad(..)
        | Expr::AtomicAdd(..)
        | Expr::AtomicCas(..)
        | Expr::SharedNew(..)
        | Expr::SharedGet(..)
        | Expr::MutexNew
        | Expr::MutexLock(..)
        | Expr::ChanNew(..)
        | Expr::ExecNew
        | Expr::ExecRun(..)
        | Expr::ScopeNew
        | Expr::PoolNew(..)
        | Expr::PoolJoin(..)
        | Expr::ChanSend(..)
        | Expr::ChanTrySend(..)
        | Expr::ChanRecv(..)
        | Expr::ChanSelect(..) => {
            concurrency::eval_concurrency_expr(env, expr, locals, caller_locals, moving)
        }
    }
}
