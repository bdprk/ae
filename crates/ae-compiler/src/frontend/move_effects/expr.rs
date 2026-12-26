use super::MoveTracker;
use crate::frontend::*;

pub(in crate::frontend) fn walk_expr(expr: &Expr, moved: &mut dyn MoveTracker) -> Option<usize> {
    match expr {
        // Taking an address reads the slot and never moves it; dereferencing
        // reads the pointer variable (M2.12 slice 2).
        // A spawn moves its capture slots into the thread and reads its
        // callable (ADR-0214); wait consumes the handle.
        Expr::Spawn(slots, callable, ..) => {
            if let Some(violation) = walk_expr(callable, moved) {
                return Some(violation);
            }
            for slot in slots {
                if let Some(violation) = walk_moving_expr(slot, moved) {
                    return Some(violation);
                }
            }
            None
        }
        Expr::Wait(handle, ..) => walk_moving_expr(handle, moved),
        // An atomic operation reads its handle and value operands; copy
        // semantics make every operand a read (spec/concurrency.md §8).
        Expr::AtomicNew(value) => walk_expr(value, moved),
        Expr::AtomicLoad(handle) => walk_expr(handle, moved),
        Expr::SharedNew(value, _) => walk_expr(value, moved),
        Expr::SharedGet(handle, _) => walk_expr(handle, moved),
        Expr::MutexNew => None,
        Expr::MutexLock(handle) => walk_expr(handle, moved),
        Expr::ChanNew(cap) => walk_expr(cap, moved),
        Expr::ChanSend(ch, val) | Expr::ChanTrySend(ch, val) | Expr::ChanSelect(ch, val) => {
            walk_expr(ch, moved);
            walk_expr(val, moved);
            None
        }
        Expr::ChanRecv(ch) => walk_expr(ch, moved),
        Expr::ExecNew | Expr::ScopeNew => None,
        Expr::ExecRun(ex) | Expr::PoolNew(ex) | Expr::PoolJoin(ex) => walk_expr(ex, moved),
        Expr::AtomicAdd(handle, value) => {
            walk_expr(handle, moved);
            walk_expr(value, moved);
            None
        }
        Expr::AtomicCas(handle, expect, new) => {
            if let Some(violation) = walk_expr(handle, moved) {
                return Some(violation);
            }
            if let Some(violation) = walk_expr(expect, moved) {
                return Some(violation);
            }
            if let Some(violation) = walk_expr(new, moved) {
                return Some(violation);
            }
            None
        }
        Expr::BorrowAs(e, ..) | Expr::DerefPtr(e, ..) | Expr::PtrIsNull(e) => walk_expr(e, moved),
        Expr::PtrNull(..) => None,
        // A field receiver and its index are reads (`r.cells[0]`).
        Expr::VecIndexOf(base, index, ..) => {
            if let Some(violation) = walk_expr(base, moved) {
                return Some(violation);
            }
            walk_expr(index, moved)
        }
        // A slice is a read of its owner; the index is an ordinary read.
        Expr::SliceOf(slot, ..) => moved.read(*slot),
        Expr::SliceIndex(slot, index, ..) => {
            if let Some(violation) = moved.read(*slot) {
                return Some(violation);
            }
            walk_expr(index, moved)
        }
        // A sub-slice reads its owner and both bounds.
        Expr::SliceRange(slot, _, _, start, end, ..) => {
            if let Some(violation) = moved.read(*slot) {
                return Some(violation);
            }
            if let Some(violation) = walk_expr(start, moved) {
                return Some(violation);
            }
            walk_expr(end, moved)
        }
        // The pointer itself is only read; the count can contain calls and
        // therefore reads or moves of its own, after evaluating the base.
        Expr::PtrOffset(base, count, ..) => {
            let base_result = walk_expr(base, moved);
            let count_result = walk_expr(count, moved);
            base_result.or(count_result)
        }
        Expr::PtrWrite(base, val, ..) => {
            let base_result = walk_expr(base, moved);
            let val_result = walk_moving_expr(val, moved);
            base_result.or(val_result)
        }
        // A retag moves no value either.
        Expr::PtrCast(e, ..) | Expr::PtrDropInPlace(e, ..) | Expr::ScalarCast(e, ..) => {
            walk_expr(e, moved)
        }
        Expr::DynCast(e, ..) => walk_moving_expr(e, moved),
        Expr::DynCall(receiver, _, _, args, ..) => {
            if let Some(violation) = walk_expr(receiver, moved) {
                return Some(violation);
            }
            for arg in args {
                match arg {
                    Argument::Value(e) => {
                        if let Some(violation) = walk_moving_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::View(e) => {
                        if let Some(violation) = walk_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::Borrow(id, _) => {
                        if let Some(violation) = moved.read(*id) {
                            return Some(violation);
                        }
                    }
                    Argument::FnPtr(..) => {}
                }
            }
            None
        }
        Expr::IntMethod(_, recv, arg, ..) => {
            if let Some(slot) = walk_expr(recv, moved) {
                return Some(slot);
            }
            if let Some(arg) = arg {
                return walk_expr(arg, moved);
            }
            None
        }
        Expr::Variable(id, ..) => {
            // A moving context consumes the value; the caller decides which
            // reads are moves, so nothing is inserted here.
            moved.read(*id)
        }
        Expr::Field(base, _, _) => walk_expr(base, moved),
        Expr::Call(sig, args, _, _, _) => {
            for (position, arg) in args.iter().enumerate() {
                match arg {
                    // By-value arguments move; borrows and views read.
                    Argument::Value(e) => {
                        // A bare owned variable as a by-value argument moves.
                        if let Some(violation) = walk_moving_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::View(e) => {
                        if let Some(violation) = walk_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::Borrow(id, _) => {
                        // The callee id names a signature, so the adjudication
                        // can tell whether this borrow lends mutably (the
                        // callee's parameter type says so).
                        moved.mut_release(*sig, position, *id);
                        if let Some(violation) = moved.read(*id) {
                            return Some(violation);
                        }
                    }
                    Argument::FnPtr(..) => {}
                }
            }
            None
        }
        Expr::FnCall(slot, args, _, sig) => {
            if let Some(violation) = moved.read(*slot) {
                return Some(violation);
            }
            for (position, arg) in args.iter().enumerate() {
                match arg {
                    Argument::Value(e) => {
                        if let Some(violation) = walk_moving_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::View(e) => {
                        if let Some(violation) = walk_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::Borrow(id, _) => {
                        if let Some((params, _)) = moved.fn_sig(*sig)
                            && matches!(params.get(position), Some(Type::StructMut(_)))
                        {
                            moved.release_borrowed_base(*id);
                        }
                        if let Some(violation) = moved.read(*id) {
                            return Some(violation);
                        }
                    }
                    Argument::FnPtr(..) => {}
                }
            }
            None
        }
        Expr::FnExprCall(callee, args, _, sig) => {
            if let Some(violation) = walk_expr(callee, moved) {
                return Some(violation);
            }
            for (position, arg) in args.iter().enumerate() {
                match arg {
                    Argument::Value(e) => {
                        if let Some(violation) = walk_moving_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::View(e) => {
                        if let Some(violation) = walk_expr(e, moved) {
                            return Some(violation);
                        }
                    }
                    Argument::Borrow(id, _) => {
                        if let Some((params, _)) = moved.fn_sig(*sig)
                            && matches!(params.get(position), Some(Type::StructMut(_)))
                        {
                            moved.release_borrowed_base(*id);
                        }
                        if let Some(violation) = moved.read(*id) {
                            return Some(violation);
                        }
                    }
                    Argument::FnPtr(..) => {}
                }
            }
            None
        }
        Expr::Binary(a, op, b, ..) => {
            // Both operands walk even after a violation: a plain read
            // returns None, and `?` here would abandon the walk before the
            // second operand — the recorder would miss every move to the
            // right of the first read, and the verifier's flow states would
            // stop there too.
            let left = walk_expr(a, moved);
            let right = walk_expr(b, moved);
            // `+` on strings consumes owned string operands.
            if *op == Kind::Plus {
                for side in [a, b] {
                    if let Expr::Variable(id, ty, ..) = &**side {
                        // `s + s` consumes one binding written twice; the
                        // reads above already passed, so this only records.
                        if moved.is_owned(*ty) {
                            moved.mark(*id);
                        }
                    }
                }
            }
            left.or(right)
        }
        Expr::StructLit(_, values) => {
            for v in values {
                // A bare owned variable moved into a field.
                if let Some(violation) = walk_moving_expr(v, moved) {
                    return Some(violation);
                }
            }
            None
        }
        Expr::EnumLit(_, _, _, values) => {
            for v in values {
                if let Some(violation) = walk_moving_expr(v, moved) {
                    return Some(violation);
                }
            }
            None
        }
        Expr::VecLit(values, ..) => {
            for v in values {
                if let Some(violation) = walk_moving_expr(v, moved) {
                    return Some(violation);
                }
            }
            None
        }
        Expr::Index(id, _, index, ..)
        | Expr::VecIndex(id, index, ..)
        | Expr::StrVecIndex(id, index, ..) => {
            let base_result = moved.read(*id);
            let index_result = walk_expr(index, moved);
            base_result.or(index_result)
        }
        Expr::Len(a, ..)
        | Expr::WriteStdout(a)
        | Expr::WriteStderr(a)
        | Expr::SleepMs(a)
        | Expr::TermReadKey(a, ..)
        | Expr::Neg(a, ..)
        | Expr::Not(a)
        | Expr::TcpListen(a, ..)
        | Expr::TcpAccept(a, ..)
        | Expr::TcpShutdownWrite(a, ..)
        | Expr::TcpClose(a, ..)
        | Expr::TlsClose(a, ..)
        | Expr::TcpPort(a, ..)
        | Expr::TcpRecvQueued(a, ..)
        | Expr::UdpBind(a, ..)
        | Expr::UdpPort(a, ..)
        | Expr::ReadFile(a, ..)
        | Expr::Bytes(a, ..)
        | Expr::ReadFileBytes(a, ..)
        | Expr::Trim(a, ..)
        | Expr::Lines(a, ..)
        | Expr::Utf8Len(a, ..)
        | Expr::ToString(a, ..)
        | Expr::BoolToString(a, ..)
        | Expr::FloatToString(a, ..)
        | Expr::ToF64(a, ..)
        | Expr::ParseInt(a, ..)
        | Expr::ParseF64(a, ..)
        | Expr::TryReadFile(a, ..)
        | Expr::TryListDir(a, ..)
        | Expr::PathExists(a, ..)
        | Expr::PathIsDir(a, ..)
        | Expr::PathName(a, ..)
        | Expr::PathParent(a, ..)
        | Expr::TryFileInfo(a, ..)
        | Expr::TryRemoveFile(a, ..)
        | Expr::TryRemoveDir(a, ..)
        | Expr::TryCreateDir(a, ..)
        | Expr::SetCwd(a, ..)
        | Expr::Env(a, ..)
        | Expr::ToI64(a, ..)
        | Expr::UnlockFile(a, ..)
        | Expr::TryReadLink(a, ..)
        | Expr::TryRealPath(a, ..)
        | Expr::PluginOpen(a, ..) => walk_expr(a, moved),
        Expr::Tokens(id, _, sep, ..) => {
            let base = moved.read(*id);
            let separator = walk_expr(sep, moved);
            base.or(separator)
        }
        Expr::ProcRead(a, b, c, ..)
        | Expr::LockFile(a, b, c, ..)
        | Expr::ProcPtyResize(a, b, c, ..) => {
            let first = walk_expr(a, moved);
            let second = walk_expr(b, moved);
            let third = walk_expr(c, moved);
            first.or(second).or(third)
        }
        Expr::PluginCall(a, b, c, ..) => {
            let first = walk_expr(a, moved);
            let second = walk_expr(b, moved);
            let third = walk_expr(c, moved);
            first.or(second).or(third)
        }
        Expr::StrEq(a, b, _)
        | Expr::Contains(a, b, ..)
        | Expr::Split(a, b, ..)
        | Expr::WriteFile(a, b, ..)
        | Expr::Slice(a, b, ..)
        | Expr::TryWriteFile(a, b, ..)
        | Expr::TryCopyFile(a, b, ..)
        | Expr::TryRenamePath(a, b, ..)
        | Expr::PathJoin(a, b, ..)
        | Expr::StartsWith(a, b)
        | Expr::EndsWith(a, b)
        | Expr::CountLinesWith(a, b, ..)
        | Expr::Find(a, b, ..)
        | Expr::JsonGet(a, b, ..)
        | Expr::JsonInt(a, b, ..)
        | Expr::JsonBool(a, b, ..)
        | Expr::JsonLen(a, b, ..)
        | Expr::TryAppendFile(a, b, ..)
        | Expr::Utf8Prefix(a, b, ..)
        | Expr::TcpConnect(a, b, ..)
        | Expr::TcpSend(a, b, ..)
        | Expr::TcpRecv(a, b, ..)
        | Expr::TcpRecvExact(a, b, ..)
        | Expr::TlsConnect(a, b, ..)
        | Expr::TlsSend(a, b, ..)
        | Expr::TlsRecv(a, b, ..)
        | Expr::ProcWrite(a, b, ..)
        | Expr::TrySymlink(a, b, ..) => {
            let left = walk_expr(a, moved);
            let right = walk_expr(b, moved);
            left.or(right)
        }
        Expr::TcpRecvTimeout(a, b, c, ..) => {
            if let Some(violation) = walk_expr(a, moved) {
                return Some(violation);
            }
            if let Some(violation) = walk_expr(b, moved) {
                return Some(violation);
            }
            walk_expr(c, moved)
        }
        Expr::UdpSendTo(a, b, c, d, ..) => {
            if let Some(violation) = walk_expr(a, moved) {
                return Some(violation);
            }
            if let Some(violation) = walk_expr(b, moved) {
                return Some(violation);
            }
            if let Some(violation) = walk_expr(c, moved) {
                return Some(violation);
            }
            walk_expr(d, moved)
        }
        Expr::UdpRecvTimeout(a, b, c, ..) => {
            if let Some(violation) = walk_expr(a, moved) {
                return Some(violation);
            }
            if let Some(violation) = walk_expr(b, moved) {
                return Some(violation);
            }
            walk_expr(c, moved)
        }
        Expr::TcpSetNonblocking(a, b, ..)
        | Expr::TcpWaitRead(a, b, ..)
        | Expr::TcpTryRecv(a, b, ..)
        | Expr::TcpAcceptTimeout(a, b, ..)
        | Expr::UdpRecvFrom(a, b, ..) => {
            if let Some(violation) = walk_expr(a, moved) {
                return Some(violation);
            }
            walk_expr(b, moved)
        }
        Expr::SliceView(id, _, start, end, ..) => {
            let base = moved.read(*id);
            let left = walk_expr(start, moved);
            let right = walk_expr(end, moved);
            base.or(left).or(right)
        }
        Expr::Join(id, sep, ..) => {
            let base = moved.read(*id);
            let separator = walk_expr(sep, moved);
            base.or(separator)
        }
        Expr::MapGet(place, key, ..)
        | Expr::MapHas(place, key, ..)
        | Expr::MapRemove(place, key, ..) => {
            let map = moved.read(place.slot());
            let key_result = walk_expr(key, moved);
            map.or(key_result)
        }
        Expr::MapInc(place, key, delta, ..) => {
            let map = moved.read(place.slot());
            let key_walk = walk_expr(key, moved);
            let delta_walk = walk_expr(delta, moved);
            map.or(key_walk).or(delta_walk)
        }
        Expr::MathCall(_, args, ..) => {
            let mut violation = None;
            for arg in args {
                if let Some(found) = walk_expr(arg, moved) {
                    violation = Some(found);
                }
            }
            violation
        }
        Expr::IntMathCall(_, a, b, ..) => {
            let mut violation = walk_expr(a, moved);
            if let Some(b) = b
                && let Some(found) = walk_expr(b, moved)
            {
                violation = Some(found);
            }
            violation
        }
        Expr::StrReplace(s, from, to, ..) => {
            let mut violation = walk_expr(s, moved);
            if let Some(found) = walk_expr(from, moved) {
                violation = Some(found);
            }
            if let Some(found) = walk_expr(to, moved) {
                violation = Some(found);
            }
            violation
        }
        Expr::StrRepeat(s, n, ..) => {
            let mut violation = walk_expr(s, moved);
            if let Some(found) = walk_expr(n, moved) {
                violation = Some(found);
            }
            violation
        }
        // map_keys borrows its map; run_command borrows its argument vector.
        Expr::MapKeys(place, ..) | Expr::MapValues(place, ..) => moved.read(place.slot()),
        Expr::RunCommand(program, vid, ..) => {
            let program_result = walk_expr(program, moved);
            let args_result = moved.read(*vid);
            program_result.or(args_result)
        }
        Expr::ClosureLit(_)
        | Expr::FnRef(..)
        | Expr::NowMs
        | Expr::NowS
        | Expr::TermRawOn(..)
        | Expr::TermRawOff(..)
        | Expr::TermCols(..)
        | Expr::TermRows(..)
        | Expr::ProcSpawn(..)
        | Expr::ProcSpawnPty(..)
        | Expr::ProcWait(..)
        | Expr::ProcKill(..)
        | Expr::ProcClose(..)
        | Expr::PluginClose(..)
        | Expr::Args(..)
        | Expr::ReadStdin(..)
        | Expr::ReadLine(..)
        | Expr::Cwd(..)
        | Expr::StrVecNew(..)
        | Expr::F64VecNew(..)
        | Expr::MapNew(..)
        | Expr::JsonHas(..) => None,
        // Literals and constants own nothing and reference nothing.
        Expr::Number(_)
        | Expr::FloatLit(_)
        | Expr::BoolLit(_)
        | Expr::CharLit(_)
        | Expr::Unit
        | Expr::StrLit(..) => None,
    }
}

// A read in a moving position: an owned variable is consumed (checked, then
// marked); any other shape is a read.
pub(super) fn walk_moving_expr(expr: &Expr, moved: &mut dyn MoveTracker) -> Option<usize> {
    if let Expr::Variable(id, ty, ..) = expr {
        if moved.is_owned(*ty) {
            return moved.consume(*id);
        }
        return moved.read(*id);
    }
    walk_expr(expr, moved)
}
