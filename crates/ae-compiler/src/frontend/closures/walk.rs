use crate::frontend::*;

pub(super) fn borrow_capture_form(ty: &Type) -> Option<Type> {
    match ty {
        Type::String => Some(Type::StrView),
        Type::Vector(id) => Some(Type::VectorRef(*id)),
        Type::Struct(sid) => Some(Type::StructRef(*sid)),
        _ => None,
    }
}

// Which variables a parsed body actually touches, and which of them it
// mutates. A capture is a variable the body reads; a mutation through a
// capture would silently write a copy, so it is rejected instead.
pub(super) fn collect_capture_uses(
    function: &Function,
) -> (
    std::collections::HashSet<usize>,
    std::collections::HashSet<usize>,
) {
    let mut used = std::collections::HashSet::new();
    let mut mutated = std::collections::HashSet::new();
    walk_statements(&function.body, &mut used, &mut mutated);
    (used, mutated)
}

// Depth-first over the statement list. Every expression walks; every slot a
// statement writes — assignments, element stores, container updates — is a
// mutation of that slot, which is what the capture check rejects.
fn walk_statements(
    statements: &[Statement],
    used: &mut std::collections::HashSet<usize>,
    mutated: &mut std::collections::HashSet<usize>,
) {
    for statement in statements {
        match statement {
            Statement::Unsafe(inner) | Statement::Defer(inner) => walk_statements(inner, used, mutated),
            // A pointer write uses the pointer variable and the value; the
            // target storage is untracked (M2.12).
            Statement::PtrStore(id, value, ..) => {
                used.insert(*id);
                walk_expr(value, used, mutated);
            }
            // An atomic store reads the handle and the value; the cell is
            // shared by copy, so neither side is a mutation of tracked state.
            Statement::AtomicStore(handle, value) | Statement::SharedSet(handle, value, _) => {
                walk_expr(handle, used, mutated);
                walk_expr(value, used, mutated);
            }
            Statement::ChanClose(handle) => walk_expr(handle, used, mutated),
            Statement::TaskSpawn(ex, slots, callable, ..)
            | Statement::ScopeSpawn(ex, slots, callable, ..)
            | Statement::PoolSpawn(ex, slots, callable, ..) => {
                walk_expr(ex, used, mutated);
                for s in slots {
                    walk_expr(s, used, mutated);
                }
                walk_expr(callable, used, mutated);
            }
            Statement::TaskYield => {}
            Statement::Return(expr, _) | Statement::Declare(_, expr) => {
                walk_expr(expr, used, mutated)
            }
            // ADR-0250: a field move reads (and invalidates) the source
            // binding, which is a mutation of the captured variable.
            Statement::DeclareFromField {
                value: expr,
                field_move,
                ..
            }
            | Statement::ReturnField {
                value: expr,
                field_move,
                ..
            } => {
                walk_expr(expr, used, mutated);
                mutated.insert(field_move.source);
            }
            // ADR-0250 vector rung: the element move writes the source
            // vector's slot, a mutation of the captured variable.
            Statement::DeclareFromElement {
                value: expr,
                element_move,
                ..
            } => {
                walk_expr(expr, used, mutated);
                mutated.insert(element_move.source);
            }
            Statement::Array(_, values, _) => {
                for v in values {
                    walk_expr(v, used, mutated);
                }
            }
            Statement::Assign(id, expr, _, _, _) => {
                mutated.insert(*id);
                walk_expr(expr, used, mutated);
            }
            // ADR-0250 assignment rung: the destination is rewritten and the
            // source loses one field, a mutation of both captured bindings.
            Statement::AssignFromField {
                dest,
                value: expr,
                field_move,
            } => {
                mutated.insert(*dest);
                walk_expr(expr, used, mutated);
                mutated.insert(field_move.source);
            }
            Statement::Store(id, _, index, value, _, _, _) => {
                mutated.insert(*id);
                walk_expr(index, used, mutated);
                walk_expr(value, used, mutated);
            }
            Statement::StrVecPush(id, value, _, _, _) | Statement::GVecPush(id, value, _, _, _) => {
                mutated.insert(*id);
                walk_expr(value, used, mutated);
            }
            Statement::VecPushField(id, _, _, value, ..) => {
                mutated.insert(*id);
                walk_expr(value, used, mutated);
            }
            Statement::VecStoreField(id, _, _, index, value, ..) => {
                mutated.insert(*id);
                walk_expr(index, used, mutated);
                walk_expr(value, used, mutated);
            }
            Statement::VecPopField(id, ..) | Statement::VecSortField(id, ..) => {
                mutated.insert(*id);
            }
            Statement::Sort(id, ..)
            | Statement::Reverse(id, ..)
            | Statement::StrVecPop(id, ..)
            | Statement::GVecPop(id, ..) => {
                mutated.insert(*id);
            }
            Statement::VecSwap(id, _, first, second, ..) => {
                mutated.insert(*id);
                walk_expr(first, used, mutated);
                walk_expr(second, used, mutated);
            }
            Statement::VecInsert(id, index, value, ..) => {
                mutated.insert(*id);
                walk_expr(index, used, mutated);
                walk_expr(value, used, mutated);
            }
            Statement::VecRemoveAt(id, index, ..) => {
                mutated.insert(*id);
                walk_expr(index, used, mutated);
            }
            Statement::StrVecStore(id, index, value, _, _, _)
            | Statement::GVecStore(id, index, value, _, _, _)
            | Statement::SliceStore(id, index, value, _, _, _) => {
                mutated.insert(*id);
                walk_expr(index, used, mutated);
                walk_expr(value, used, mutated);
            }
            Statement::FieldStore(id, _, _, value, _, field_move) => {
                mutated.insert(*id);
                walk_expr(value, used, mutated);
                if let Some(field_move) = field_move {
                    mutated.insert(field_move.source);
                }
            }
            Statement::Print(printed) => {
                if let Printed::Expr(expr) = printed {
                    walk_expr(expr, used, mutated);
                }
            }
            Statement::Assert(expr, _, _) => walk_expr(expr, used, mutated),
            Statement::If(cond, yes, no) => {
                walk_expr(cond, used, mutated);
                walk_statements(yes, used, mutated);
                walk_statements(no, used, mutated);
            }
            Statement::While(cond, body) => {
                walk_expr(cond, used, mutated);
                walk_statements(body, used, mutated);
            }
            Statement::For(_, container, body, ..) => {
                used.insert(*container);
                walk_statements(body, used, mutated);
            }
            Statement::ForTokens(cursor, _, body, ..) => {
                used.insert(*cursor);
                walk_statements(body, used, mutated);
            }
            Statement::Match(subject, _, arms) => {
                used.insert(*subject);
                for arm in arms {
                    walk_statements(&arm.body, used, mutated);
                }
            }
            // CFG-only (M2.3): a payload binding reads its subject.
            Statement::BindPayload(_, subject, ..)
            | Statement::TakePropagationPayload(subject, ..) => {
                used.insert(*subject);
            }
            Statement::MapPut(place, key, value, _, _) => {
                record_place(place, used, mutated);
                walk_expr(key, used, mutated);
                walk_expr(value, used, mutated);
            }
            Statement::ResetTokens(cursor, _) | Statement::AdvanceTokens(cursor, ..) => {
                used.insert(*cursor);
            }
            Statement::Propagate(expr, _, _, _, _, _) => walk_expr(expr, used, mutated),
            Statement::Exit(code, _) => walk_expr(code, used, mutated),
            Statement::LoopBorrow(_, container, ..) => walk_expr(container, used, mutated),
            Statement::Break | Statement::Continue(_) | Statement::Frees(_) | Statement::LoopRelease(_) => {}
        }
    }
}

fn walk_expr(
    expr: &Expr,
    used: &mut std::collections::HashSet<usize>,
    mutated: &mut std::collections::HashSet<usize>,
) {
    match expr {
        Expr::Variable(id, ..) => {
            used.insert(*id);
        }
        // A pointer takes the address of (or reads through) the slot (M2.12).
        Expr::BorrowAs(e, ..) | Expr::DerefPtr(e, ..) | Expr::PtrIsNull(e) => {
            walk_expr(e, used, mutated)
        }
        // A null pointer is a constant: nothing to capture.
        Expr::PtrNull(..) => {}
        // A field receiver and its index reference captured values.
        Expr::VecIndexOf(base, index, ..) => {
            walk_expr(base, used, mutated);
            walk_expr(index, used, mutated);
        }
        // A slice reads its owner; its index reads are ordinary reads.
        Expr::SliceOf(slot, ..) => {
            used.insert(*slot);
        }
        Expr::SliceIndex(slot, index, ..) => {
            used.insert(*slot);
            walk_expr(index, used, mutated);
        }
        // A sub-slice reads its owner and both bounds.
        Expr::SliceRange(slot, _, _, start, end, ..) => {
            used.insert(*slot);
            walk_expr(start, used, mutated);
            walk_expr(end, used, mutated);
        }
        // Both the pointer and its offset can reference captured values.
        Expr::PtrOffset(base, count, ..) | Expr::PtrWrite(base, count, ..) => {
            walk_expr(base, used, mutated);
            walk_expr(count, used, mutated);
        }
        // A retag uses the base without consuming it.
        Expr::PtrCast(e, ..) | Expr::PtrDropInPlace(e, ..) | Expr::ScalarCast(e, ..) => {
            walk_expr(e, used, mutated)
        }
        Expr::DynCast(e, ..) => walk_expr(e, used, mutated),
        Expr::DynCall(receiver, _, _, args, ..) => {
            walk_expr(receiver, used, mutated);
            for arg in args {
                match arg {
                    Argument::Value(e) | Argument::View(e) => walk_expr(e, used, mutated),
                    Argument::Borrow(id, _) => {
                        used.insert(*id);
                    }
                    Argument::FnPtr(..) => {}
                }
            }
        }
        Expr::IntMethod(_, recv, arg, ..) => {
            walk_expr(recv, used, mutated);
            if let Some(arg) = arg {
                walk_expr(arg, used, mutated);
            }
        }
        Expr::Index(id, _, index, ..)
        | Expr::VecIndex(id, index, ..)
        | Expr::StrVecIndex(id, index, ..) => {
            used.insert(*id);
            walk_expr(index, used, mutated);
        }
        Expr::Tokens(id, _, sep, ..) => {
            used.insert(*id);
            walk_expr(sep, used, mutated);
        }
        Expr::Join(id, sep, ..) => {
            used.insert(*id);
            walk_expr(sep, used, mutated);
        }
        // The call's program name is an expression like any other; the
        // borrowed argument vector is a bare variable slot.
        Expr::RunCommand(prog, id, ..) => {
            walk_expr(prog, used, mutated);
            used.insert(*id);
        }
        Expr::Field(base, _, _) => walk_expr(base, used, mutated),
        Expr::FnCall(slot, args, ..) => {
            used.insert(*slot);
            for arg in args {
                match arg {
                    Argument::Value(e) | Argument::View(e) => walk_expr(e, used, mutated),
                    Argument::Borrow(id, _) => {
                        used.insert(*id);
                    }
                    Argument::FnPtr(..) => {}
                }
            }
        }
        Expr::FnExprCall(callee, args, ..) => {
            walk_expr(callee, used, mutated);
            for arg in args {
                match arg {
                    Argument::Value(e) | Argument::View(e) => walk_expr(e, used, mutated),
                    Argument::Borrow(id, _) => {
                        used.insert(*id);
                    }
                    Argument::FnPtr(..) => {}
                }
            }
        }
        Expr::Call(_, args, _, _, _) => {
            for arg in args {
                match arg {
                    Argument::Value(e) | Argument::View(e) => walk_expr(e, used, mutated),
                    Argument::Borrow(id, _) => {
                        used.insert(*id);
                    }
                    Argument::FnPtr(..) => {}
                }
            }
        }
        Expr::MapGet(place, key, ..) | Expr::MapHas(place, key, ..) => {
            used.insert(place.slot());
            walk_expr(key, used, mutated);
        }
        Expr::MapRemove(place, key, ..) => {
            record_place(place, used, mutated);
            walk_expr(key, used, mutated);
        }
        Expr::MapInc(place, key, delta, ..) => {
            record_place(place, used, mutated);
            walk_expr(key, used, mutated);
            walk_expr(delta, used, mutated);
        }
        Expr::MapKeys(place, ..) | Expr::MapValues(place, ..) => {
            used.insert(place.slot());
        }
        Expr::Binary(a, _, b, ..)
        | Expr::StrEq(a, b, _)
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
        | Expr::Utf8Prefix(a, b, ..)
        | Expr::Find(a, b, ..)
        | Expr::JsonGet(a, b, ..)
        | Expr::JsonInt(a, b, ..)
        | Expr::JsonBool(a, b, ..)
        | Expr::JsonLen(a, b, ..)
        | Expr::JsonHas(a, b, ..)
        | Expr::TcpConnect(a, b, ..)
        | Expr::TcpSend(a, b, ..)
        | Expr::TcpRecv(a, b, ..)
        | Expr::TcpRecvExact(a, b, ..)
        | Expr::TlsConnect(a, b, ..)
        | Expr::TlsSend(a, b, ..)
        | Expr::TlsRecv(a, b, ..)
        | Expr::ProcWrite(a, b, ..)
        | Expr::TrySymlink(a, b, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
        }
        Expr::ProcRead(a, b, c, ..)
        | Expr::LockFile(a, b, c, ..)
        | Expr::ProcPtyResize(a, b, c, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
            walk_expr(c, used, mutated);
        }
        Expr::PluginCall(a, b, c, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
            walk_expr(c, used, mutated);
        }
        Expr::UnlockFile(a, ..) => {
            walk_expr(a, used, mutated);
        }
        Expr::TcpRecvTimeout(a, b, c, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
            walk_expr(c, used, mutated);
        }
        Expr::UdpSendTo(a, b, c, d, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
            walk_expr(c, used, mutated);
            walk_expr(d, used, mutated);
        }
        Expr::UdpRecvTimeout(a, b, c, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
            walk_expr(c, used, mutated);
        }
        Expr::TcpSetNonblocking(a, b, ..)
        | Expr::TcpWaitRead(a, b, ..)
        | Expr::TcpTryRecv(a, b, ..)
        | Expr::TcpAcceptTimeout(a, b, ..)
        | Expr::UdpRecvFrom(a, b, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
        }
        Expr::Neg(a, ..)
        | Expr::Not(a)
        | Expr::Len(a, ..)
        | Expr::WriteStdout(a)
        | Expr::WriteStderr(a)
        | Expr::SleepMs(a)
        | Expr::TermReadKey(a, ..)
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
        | Expr::PluginOpen(a, ..) => walk_expr(a, used, mutated),
        Expr::SliceView(_, _, a, b, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
        }

        Expr::StructLit(_, values) | Expr::EnumLit(_, _, _, values) | Expr::VecLit(values, ..) => {
            for v in values {
                walk_expr(v, used, mutated);
            }
        }
        Expr::MathCall(_, args, ..) => {
            for v in args {
                walk_expr(v, used, mutated);
            }
        }
        Expr::IntMathCall(_, a, b, ..) => {
            walk_expr(a, used, mutated);
            if let Some(b) = b {
                walk_expr(b, used, mutated);
            }
        }
        Expr::StrReplace(s, from, to, ..) => {
            walk_expr(s, used, mutated);
            walk_expr(from, used, mutated);
            walk_expr(to, used, mutated);
        }
        Expr::StrRepeat(s, n, ..) => {
            walk_expr(s, used, mutated);
            walk_expr(n, used, mutated);
        }
        Expr::TryReadFile(a, ..)
        | Expr::TryListDir(a, ..)
        | Expr::PathExists(a, ..)
        | Expr::PathIsDir(a, ..)
        | Expr::ParseInt(a, ..)
        | Expr::ParseF64(a, ..)
        | Expr::PathName(a, ..)
        | Expr::PathParent(a, ..)
        | Expr::TryFileInfo(a, ..)
        | Expr::TryRemoveFile(a, ..)
        | Expr::TryRemoveDir(a, ..)
        | Expr::TryCreateDir(a, ..)
        | Expr::SetCwd(a, ..)
        | Expr::Env(a, ..)
        | Expr::ToI64(a, ..)
        | Expr::TryReadLink(a, ..)
        | Expr::TryRealPath(a, ..) => walk_expr(a, used, mutated),
        Expr::TryAppendFile(a, b, ..) => {
            walk_expr(a, used, mutated);
            walk_expr(b, used, mutated);
        }
        // A spawn reads its callable and its capture slots (the slots move
        // into the thread — ADR-0214), so a nested spawn captures what its
        // slots and callable read.
        Expr::Spawn(slots, callable, ..) => {
            for slot in slots {
                walk_expr(slot, used, mutated);
            }
            walk_expr(callable, used, mutated);
        }
        Expr::Wait(handle, ..) => walk_expr(handle, used, mutated),
        // An atomic operation reads its handle (and its value operands);
        // copy semantics make every operand a read (spec/concurrency.md §8).
        Expr::AtomicNew(value) => walk_expr(value, used, mutated),
        Expr::AtomicLoad(handle) => walk_expr(handle, used, mutated),
        Expr::SharedNew(value, _) => walk_expr(value, used, mutated),
        Expr::SharedGet(handle, _) => walk_expr(handle, used, mutated),
        Expr::MutexNew => {}
        Expr::MutexLock(handle) => walk_expr(handle, used, mutated),
        Expr::ChanNew(cap) => walk_expr(cap, used, mutated),
        Expr::ChanSend(ch, val) | Expr::ChanTrySend(ch, val) | Expr::ChanSelect(ch, val) => {
            walk_expr(ch, used, mutated);
            walk_expr(val, used, mutated);
        }
        Expr::ChanRecv(ch) => walk_expr(ch, used, mutated),
        Expr::ExecNew | Expr::ScopeNew => {}
        Expr::ExecRun(ex) | Expr::PoolNew(ex) | Expr::PoolJoin(ex) => walk_expr(ex, used, mutated),
        Expr::AtomicAdd(handle, value) => {
            walk_expr(handle, used, mutated);
            walk_expr(value, used, mutated);
        }
        Expr::AtomicCas(handle, expect, new) => {
            walk_expr(handle, used, mutated);
            walk_expr(expect, used, mutated);
            walk_expr(new, used, mutated);
        }
        Expr::Number(_)
        | Expr::FloatLit(_)
        | Expr::BoolLit(_)
        | Expr::CharLit(_)
        | Expr::Unit
        | Expr::StrLit(..)
        | Expr::Args(..)
        | Expr::ReadStdin(..)
        | Expr::ReadLine(..)
        | Expr::Cwd(..)
        | Expr::StrVecNew(..)
        | Expr::F64VecNew(..)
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
        | Expr::ClosureLit(_)
        | Expr::FnRef(..)
        | Expr::MapNew(..) => {}
    }
}

fn record_place(
    place: &MapPlace,
    used: &mut std::collections::HashSet<usize>,
    mutated: &mut std::collections::HashSet<usize>,
) {
    let id = place.slot();
    used.insert(id);
    mutated.insert(id);
}
