//! Expression type inference and container type helpers.

use crate::frontend::{CompileContext, Expr, FloatTy, IntTy, MapKind, Type, map_element_ty};

/// Whether a lowered string expression observes bytes owned elsewhere: a
/// struct field read, a string-vector element, a slice view, or a view
/// binding. Such a value is *copied* when a container takes it, never moved.
pub(in crate::frontend) fn string_expr_is_view(expr: &Expr) -> bool {
    match expr {
        Expr::StrVecIndex(..) | Expr::SliceView(..) => true,
        Expr::Variable(_, Type::StrView, ..) => true,
        Expr::Field(_, _, fty) => *fty == Type::String,
        _ => false,
    }
}

pub(in crate::frontend) fn map_kind_type(kind: &MapKind, ctx: &CompileContext) -> Type {
    let (key, value) = match kind {
        MapKind::Int => (Type::String, Type::Int(IntTy::I64)),
        MapKind::Float => (Type::String, Type::Float(FloatTy::F64)),
        MapKind::Str => (Type::String, Type::String),
        MapKind::IInt => (Type::Int(IntTy::I64), Type::Int(IntTy::I64)),
        MapKind::IStr => (Type::Int(IntTy::I64), Type::String),
        MapKind::IFloat => (Type::Int(IntTy::I64), Type::Float(FloatTy::F64)),
    };
    Type::MapOf(ctx.find_map_types(key, value).unwrap_or(0))
}

pub(in crate::frontend) fn vector_type(ctx: &CompileContext, elem: Type, borrowed: bool) -> Type {
    let id = ctx.find_vector_elem(elem).unwrap_or(0);
    if borrowed {
        Type::VectorRef(id)
    } else {
        Type::Vector(id)
    }
}

pub(in crate::frontend) fn expr_type(expr: &Expr, ctx: &CompileContext) -> Type {
    match expr {
        Expr::Spawn(_, _, tid, ..) => Type::Thread(*tid),
        Expr::Wait(_, ret, ..) => *ret,
        Expr::AtomicNew(..) => Type::Atomic,
        Expr::AtomicLoad(..) | Expr::AtomicAdd(..) => Type::Int(IntTy::I64),
        Expr::AtomicCas(..) => Type::Bool,
        Expr::SharedNew(_, sid) => Type::Shared(*sid),
        Expr::SharedGet(_, sid) => ctx.shared_types_get(*sid),
        Expr::MutexNew => Type::Mutex,
        Expr::MutexLock(..) => Type::Guard,
        Expr::ChanNew(..) => Type::Chan,
        Expr::ChanSend(..) | Expr::ChanTrySend(..) => Type::Bool,
        Expr::ChanRecv(..) | Expr::ChanSelect(..) | Expr::ExecRun(..) | Expr::PoolJoin(..) => {
            Type::Int(IntTy::I64)
        }
        Expr::ExecNew => Type::Exec,
        Expr::ScopeNew => Type::TaskScope,
        Expr::PoolNew(..) => Type::Pool,
        Expr::Number(..) | Expr::Len(..) => Type::Int(IntTy::I64),
        Expr::Index(.., elem_ty) => *elem_ty,
        Expr::VecIndex(_, _, _, _, _, ty) => *ty,
        Expr::VecIndexOf(_, _, _, _, ty) => match *ty {
            Type::String => Type::StrView,
            Type::Vector(id) => Type::VectorRef(id),
            Type::MapOf(id) => Type::MapRef(id),
            other => other,
        },
        Expr::SliceOf(_, _, elem, _, _, mutable) => {
            let id = ctx.find_slice_elem(*elem).unwrap_or(0);
            if *mutable {
                Type::SliceMut(id)
            } else {
                Type::Slice(id)
            }
        }
        Expr::SliceRange(_, _, elem, _, _, _, _, mutable) => {
            let id = ctx.find_slice_elem(*elem).unwrap_or(0);
            if *mutable {
                Type::SliceMut(id)
            } else {
                Type::Slice(id)
            }
        }
        Expr::SliceIndex(_, _, _, _, elem) => *elem,
        Expr::StrVecIndex(..) => Type::StrView,
        Expr::Binary(_, _, _, _, _, ty) => *ty,
        Expr::FloatLit(..) | Expr::ToF64(..) | Expr::ParseF64(..) => Type::Float(FloatTy::F64),
        Expr::CharLit(..) => Type::Char,
        Expr::Unit => Type::Unit,
        Expr::BoolLit(..) | Expr::StrEq(..) | Expr::Contains(..) => Type::Bool,
        Expr::Variable(_, ty, ..) | Expr::Field(_, _, ty) | Expr::VecLit(_, ty, ..) => *ty,
        Expr::StructLit(sid, _) => Type::Struct(*sid),
        Expr::EnumLit(name, layout, ..) => Type::Enum(name, *layout),
        Expr::Call(_, _, ty, _, _) | Expr::FnCall(_, _, ty, _) | Expr::FnExprCall(_, _, ty, _) => *ty,
        Expr::FnRef(_, sig) => Type::Fn(*sig),
        // The printed place types are evidence, so the string-shaped
        // expressions name their real types instead of the integer
        // catch-all (a string literal bound to `v0 (i64)` misleads).
        Expr::StrLit(..)
        | Expr::ReadFile(..)
        | Expr::Join(..)
        | Expr::Trim(..)
        | Expr::Slice(..)
        | Expr::FloatToString(..)
        | Expr::BoolToString(..)
        | Expr::ToString(..)
        | Expr::PathJoin(..)
        | Expr::PathName(..)
        | Expr::PathParent(..)
        | Expr::Utf8Prefix(..) => Type::String,
        Expr::Bytes(..) => vector_type(ctx, Type::Int(IntTy::I64), false),
        Expr::Neg(value, ..) => expr_type(value, ctx),
        Expr::ClosureLit(id) => Type::Closure(*id),
        Expr::MapInc(place, ..) if place.f64_value() => Type::Float(FloatTy::F64),
        Expr::MapHas(..) | Expr::MapRemove(..) => Type::Bool,
        Expr::SliceView(..) => Type::StrView,
        Expr::Tokens(..) => Type::Tokens,
        Expr::Split(..) | Expr::Args(..) | Expr::Lines(..) | Expr::StrVecNew(..) => {
            vector_type(ctx, Type::String, false)
        }
        // keys(m) keeps the map's key kind: string or i64.
        Expr::MapKeys(place, ..) => {
            let elem = if place.kind().int_key() {
                Type::Int(IntTy::I64)
            } else {
                Type::String
            };
            vector_type(ctx, elem, false)
        }
        // values(m) keeps the map's value kind: i64, f64 or string.
        Expr::MapValues(place, ..) => vector_type(ctx, map_element_ty(place.kind()), false),
        Expr::F64VecNew(..) => vector_type(ctx, Type::Float(FloatTy::F64), false),
        Expr::MapNew(_, _, kind) => map_kind_type(kind, ctx),
        // Math calls return f64 by definition (ADR-60); the integer forms return
        // i64.
        Expr::MathCall(..) => Type::Float(FloatTy::F64),
        Expr::IntMathCall(..) => Type::Int(IntTy::I64),
        Expr::StrReplace(..) => Type::String,
        Expr::StrRepeat(..) => Type::String,
        Expr::Not(..)
        | Expr::PathExists(..)
        | Expr::PathIsDir(..)
        | Expr::StartsWith(..)
        | Expr::EndsWith(..)
        | Expr::JsonHas(..) => Type::Bool,
        // M2.12 slice 2: the address takes the pointee's pointer shape; a
        // deref yields the pointee. A borrow of an aggregate keeps its
        // dedicated view type: `&vec`/`&struct` are `VectorRef`/`StructRef`,
        // not raw pointers (ADR-0235 slice 4 binds a `for` variable this way).
        Expr::BorrowAs(e, mutable, ..) => match expr_type(e, ctx) {
            Type::Vector(id) | Type::VectorRef(id) => Type::VectorRef(id),
            // A borrow of a map shares the view form (ADR-0245): the map
            // calls consume the pointer, and the view type never strands a
            // placeholder pointer id (the Ptr(0) fallback used to panic the
            // dump when the pointee was never interned).
            Type::MapOf(id) | Type::MapRef(id) => Type::MapRef(id),
            Type::Struct(sid) => {
                if *mutable {
                    Type::StructMut(sid)
                } else {
                    Type::StructRef(sid)
                }
            }
            Type::StructRef(sid) => Type::StructRef(sid),
            Type::StructMut(sid) => Type::StructMut(sid),
            Type::StrView => Type::StrView,
            Type::Slice(id) => Type::Slice(id),
            Type::SliceMut(id) => Type::SliceMut(id),
            pointee => {
                if let Some(pid) = ctx.find_pointee(pointee) {
                    if *mutable {
                        Type::PtrMut(pid)
                    } else {
                        Type::Ptr(pid)
                    }
                } else if *mutable {
                    Type::PtrMut(0)
                } else {
                    Type::Ptr(0)
                }
            }
        },
        // Both pointer forms deref to their pointee — PtrMut was missing
        // here, so a *mut f64 deref printed through the i64 printer (the
        // slice-3 shapes were i64-only and matched the fallback by luck).
        // An owned pointee reads as a view (ADR-0245 stage 2): a value read
        // would copy the string header and give the allocation a second
        // owner, so `p.deref()` on `*mut string` is a `StrView`.
        Expr::DerefPtr(p, ..) => match expr_type(p, ctx) {
            Type::Ptr(id) | Type::PtrMut(id) => match ctx.ptr_pointee(id) {
                // An owned pointee reads as a view (ADR-0245 stage 2): a
                // value read would copy the owning header and give the
                // allocation a second owner, so `p.deref()` on `*mut string`
                // is a `StrView` and on `*mut vec[E]` a `VectorRef`.
                Type::String => Type::StrView,
                Type::Vector(id) => Type::VectorRef(id),
                Type::MapOf(id) => Type::MapRef(id),
                other => other,
            },
            other => other,
        },
        // Offsetting keeps the base's pointer type.
        Expr::PtrOffset(p, ..) => expr_type(p, ctx),
        Expr::PtrDropInPlace(..) | Expr::PtrWrite(..) => Type::Int(IntTy::I64),
        // A retag's type is the new pointer, taken from the variant's own
        // fields — recursing on the same expression here would not terminate.
        Expr::ScalarCast(_, _, to, ..) => *to,
        Expr::DynCast(_, vtid, ..) => Type::DynTrait(ctx.dyn_vtables()[*vtid].trait_id),
        Expr::DynCall(_, _, _, _, ret, ..) => *ret,
        Expr::IntMethod(_, _, _, ty, ..) => *ty,
        Expr::PtrCast(_, mutable, pointee_id, ..) => {
            if *mutable {
                Type::PtrMut(*pointee_id)
            } else {
                Type::Ptr(*pointee_id)
            }
        }
        Expr::PtrNull(pointee_id, ..) => Type::PtrMut(*pointee_id),
        Expr::PtrIsNull(_) => Type::Bool,
        // Result-returning built-ins carry their result type; the printed
        // temp names the enum the program must match on.
        Expr::ReadFileBytes(_, _, _, ty, ..)
        | Expr::TryReadFile(_, ty, ..)
        | Expr::TryListDir(_, ty, ..)
        | Expr::ParseInt(_, ty, ..)
        | Expr::TryFileInfo(_, ty, ..)
        | Expr::TryRemoveFile(_, ty, ..)
        | Expr::TryRemoveDir(_, ty, ..)
        | Expr::TryReadLink(_, ty, ..)
        | Expr::TryRealPath(_, ty, ..)
        | Expr::TryCreateDir(_, ty, ..)
        | Expr::SetCwd(_, ty, ..)
        | Expr::Env(_, ty, ..)
        | Expr::RunCommand(_, _, ty, ..)
        | Expr::MapGet(_, _, ty, ..)
        | Expr::ReadStdin(ty, ..)
        | Expr::ReadLine(ty, ..)
        | Expr::Cwd(ty, ..) => *ty,
        Expr::TryWriteFile(_, _, ty, ..)
        | Expr::TryCopyFile(_, _, ty, ..)
        | Expr::TryRenamePath(_, _, ty, ..)
        | Expr::TryAppendFile(_, _, ty, ..)
        | Expr::JsonGet(_, _, ty, ..)
        | Expr::JsonInt(_, _, ty, ..)
        | Expr::JsonBool(_, _, ty, ..)
        | Expr::JsonLen(_, _, ty, ..)
        | Expr::Find(_, _, ty, ..)
        | Expr::TrySymlink(_, _, ty, ..) => *ty,
        // to_i64 is fallible: its type is the IntResult enum the parser
        // attached, not a plain i64.
        Expr::ToI64(_, ty, ..) => *ty,
        // map_inc's result is the map's value kind: i64 or f64.
        Expr::MapInc(place, ..) => {
            if place.f64_value() {
                Type::Float(FloatTy::F64)
            } else {
                Type::Int(IntTy::I64)
            }
        }
        Expr::WriteFile(..)
        | Expr::WriteStdout(..)
        | Expr::WriteStderr(..)
        | Expr::SleepMs(..)
        | Expr::CountLinesWith(..)
        | Expr::Utf8Len(..)
        | Expr::NowMs
        | Expr::NowS
        | Expr::TcpListen(..)
        | Expr::TcpAccept(..)
        | Expr::TcpConnect(..)
        | Expr::TcpSend(..)
        | Expr::TcpClose(..)
        | Expr::TcpPort(..)
        | Expr::TcpRecvQueued(..)
        | Expr::TlsConnect(..)
        | Expr::TlsSend(..)
        | Expr::TlsClose(..)
        | Expr::TermRawOn(..)
        | Expr::TermRawOff(..)
        | Expr::TermCols(..)
        | Expr::TermRows(..)
        | Expr::ProcSpawn(..)
        | Expr::ProcSpawnPty(..)
        | Expr::ProcPtyResize(..)
        | Expr::ProcWrite(..)
        | Expr::ProcWait(..)
        | Expr::ProcKill(..)
        | Expr::ProcClose(..)
        | Expr::PluginOpen(..)
        | Expr::PluginClose(..)
        | Expr::LockFile(..)
        | Expr::UnlockFile(..) => Type::Int(IntTy::I64),
        Expr::PluginCall(..) => Type::String,
        // The receive side returns an owned byte string.
        Expr::TcpRecv(..)
        | Expr::TcpRecvExact(..)
        | Expr::TlsRecv(..)
        | Expr::TermReadKey(..)
        | Expr::ProcRead(..)
        | Expr::UdpRecvFrom(..) => Type::String,
        Expr::TcpRecvTimeout(_, _, _, ty, ..)
        | Expr::TcpTryRecv(_, _, ty, ..)
        | Expr::TcpAcceptTimeout(_, _, ty, ..)
        | Expr::UdpRecvTimeout(_, _, _, ty, ..) => *ty,
        Expr::TcpSetNonblocking(..)
        | Expr::TcpShutdownWrite(..)
        | Expr::UdpBind(..)
        | Expr::UdpPort(..)
        | Expr::UdpSendTo(..) => Type::Int(IntTy::I64),
        Expr::TcpWaitRead(..) => Type::Bool,
    }
}
