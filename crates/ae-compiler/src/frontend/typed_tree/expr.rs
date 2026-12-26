use crate::frontend::*;

#[derive(Debug, Clone)]
pub(in crate::frontend) enum Expr {
    Number(i64),
    FloatLit(f64),
    ToF64(Box<Expr>, usize, usize),
    ToI64(Box<Expr>, Type, usize, usize),
    FloatToString(Box<Expr>, usize, usize),
    BoolToString(Box<Expr>, usize, usize),
    BoolLit(bool),
    StrLit(String, usize, usize),
    Variable(usize, Type, usize, usize),
    Call(usize, Vec<Argument>, Type),
    Index(usize, usize, Box<Expr>, usize, usize, Type),
    VecLit(Vec<Expr>, Type, usize, usize),
    VecIndex(usize, Box<Expr>, usize, usize, bool, Type),
    Len(Box<Expr>, usize, usize),
    ReadFile(Box<Expr>, usize, usize),
    ReadFileBytes(Box<Expr>, Box<Expr>, Box<Expr>, Type, usize, usize),
    WriteFile(Box<Expr>, Box<Expr>, usize, usize),
    WriteStdout(Box<Expr>),
    WriteStderr(Box<Expr>),
    Bytes(Box<Expr>, usize, usize),
    Contains(Box<Expr>, Box<Expr>, usize, usize),
    Slice(Box<Expr>, Box<Expr>, Box<Expr>, usize, usize),
    Split(Box<Expr>, Box<Expr>, usize, usize),
    StrReplace(Box<Expr>, Box<Expr>, Box<Expr>, usize, usize),
    StrRepeat(Box<Expr>, Box<Expr>, usize, usize),
    Args(usize, usize),
    Join(usize, Box<Expr>, bool, usize, usize),
    StrVecIndex(usize, Box<Expr>, usize, usize, bool),
    SliceView(usize, Option<String>, Box<Expr>, Box<Expr>, usize, usize),
    // Lazy token cursor: (base variable, base field, separator, line, column).
    Tokens(usize, Option<String>, Box<Expr>, usize, usize),
    Lines(Box<Expr>, usize, usize),
    CountLinesWith(Box<Expr>, Box<Expr>, usize, usize),
    StructLit(usize, Vec<Expr>),
    EnumLit(&'static str, usize, usize, Vec<Expr>),
    TryReadFile(Box<Expr>, Type, usize, usize),
    TryListDir(Box<Expr>, Type, usize, usize),
    PathExists(Box<Expr>, usize, usize),
    PathIsDir(Box<Expr>, usize, usize),
    TryWriteFile(Box<Expr>, Box<Expr>, Type, usize, usize),
    ParseInt(Box<Expr>, Type, usize, usize),
    ParseF64(Box<Expr>, usize, usize),
    ToString(Box<Expr>, usize, usize),
    PathJoin(Box<Expr>, Box<Expr>, usize, usize),
    PathName(Box<Expr>, usize, usize),
    PathParent(Box<Expr>, usize, usize),
    TryFileInfo(Box<Expr>, Type, usize, usize),
    TryCopyFile(Box<Expr>, Box<Expr>, Type, usize, usize),
    TryReadLink(Box<Expr>, Type, usize, usize),
    TryRealPath(Box<Expr>, Type, usize, usize),
    TrySymlink(Box<Expr>, Box<Expr>, Type, usize, usize),
    TryRenamePath(Box<Expr>, Box<Expr>, Type, usize, usize),
    TryRemoveFile(Box<Expr>, Type, usize, usize),
    TryRemoveDir(Box<Expr>, Type, usize, usize),
    TryCreateDir(Box<Expr>, Type, usize, usize),
    SetCwd(Box<Expr>, Type, usize, usize),
    MapNew(usize, usize, MapKind, usize),
    MapGet(MapPlace, Box<Expr>, Type, usize, usize),
    MapHas(MapPlace, Box<Expr>, usize, usize),
    MapRemove(MapPlace, Box<Expr>, usize, usize),
    MapInc(MapPlace, Box<Expr>, Box<Expr>, usize, usize),
    MapKeys(MapPlace, usize, usize),
    MapValues(MapPlace, usize, usize),
    TcpListen(Box<Expr>, usize, usize),
    TcpAccept(Box<Expr>, usize, usize),
    TcpConnect(Box<Expr>, Box<Expr>, usize, usize),
    TcpSend(Box<Expr>, Box<Expr>, usize, usize),
    TcpRecv(Box<Expr>, Box<Expr>, usize, usize),
    TcpRecvExact(Box<Expr>, Box<Expr>, usize, usize),
    TcpRecvTimeout(Box<Expr>, Box<Expr>, Box<Expr>, Type, usize, usize),
    TcpSetNonblocking(Box<Expr>, Box<Expr>, usize, usize),
    TcpWaitRead(Box<Expr>, Box<Expr>, usize, usize),
    TcpTryRecv(Box<Expr>, Box<Expr>, Type, usize, usize),
    TcpAcceptTimeout(Box<Expr>, Box<Expr>, Type, usize, usize),
    TcpShutdownWrite(Box<Expr>, usize, usize),
    UdpBind(Box<Expr>, usize, usize),
    UdpPort(Box<Expr>, usize, usize),
    UdpSendTo(Box<Expr>, Box<Expr>, Box<Expr>, Box<Expr>, usize, usize),
    UdpRecvFrom(Box<Expr>, Box<Expr>, usize, usize),
    UdpRecvTimeout(Box<Expr>, Box<Expr>, Box<Expr>, Type, usize, usize),
    TcpClose(Box<Expr>, usize, usize),
    TlsConnect(Box<Expr>, Box<Expr>, usize, usize),
    TlsSend(Box<Expr>, Box<Expr>, usize, usize),
    TlsRecv(Box<Expr>, Box<Expr>, usize, usize),
    TlsClose(Box<Expr>, usize, usize),
    TcpPort(Box<Expr>, usize, usize),
    TcpRecvQueued(Box<Expr>, usize, usize),
    TermRawOn(usize, usize),
    TermRawOff(usize, usize),
    TermCols(usize, usize),
    TermRows(usize, usize),
    TermReadKey(Box<Expr>, usize, usize),
    ProcSpawn(Box<Expr>, usize, usize),
    ProcSpawnPty(Box<Expr>, usize, usize),
    ProcPtyResize(Box<Expr>, Box<Expr>, Box<Expr>, usize, usize),
    ProcRead(Box<Expr>, Box<Expr>, Box<Expr>, usize, usize),
    ProcWrite(Box<Expr>, Box<Expr>, usize, usize),
    ProcWait(Box<Expr>, usize, usize),
    ProcKill(Box<Expr>, usize, usize),
    ProcClose(Box<Expr>, usize, usize),
    PluginOpen(Box<Expr>, usize, usize),
    PluginCall(Box<Expr>, Box<Expr>, Box<Expr>, usize, usize),
    PluginClose(Box<Expr>, usize, usize),
    LockFile(Box<Expr>, Box<Expr>, Box<Expr>, usize, usize),
    UnlockFile(Box<Expr>, usize, usize),
    Utf8Len(Box<Expr>, usize, usize),
    Utf8Prefix(Box<Expr>, Box<Expr>, usize, usize),
    Trim(Box<Expr>, usize, usize),
    StartsWith(Box<Expr>, Box<Expr>),
    EndsWith(Box<Expr>, Box<Expr>),
    TryAppendFile(Box<Expr>, Box<Expr>, Type, usize, usize),
    Env(Box<Expr>, Type, usize, usize),
    JsonGet(Box<Expr>, Box<Expr>, Type, usize, usize),
    JsonInt(Box<Expr>, Box<Expr>, Type, usize, usize),
    JsonBool(Box<Expr>, Box<Expr>, Type, usize, usize),
    JsonLen(Box<Expr>, Box<Expr>, Type, usize, usize),
    JsonHas(Box<Expr>, Box<Expr>, usize, usize),
    Find(Box<Expr>, Box<Expr>, Type, usize, usize),
    ReadStdin(Type, usize, usize),
    ReadLine(Type, usize, usize),
    Cwd(Type, usize, usize),
    StrVecNew(usize, usize),
    F64VecNew(usize, usize),
    RunCommand(Box<Expr>, usize, Type, usize, usize),
    NowMs,
    NowS,
    SleepMs(Box<Expr>),
    Field(Box<Expr>, String, Type),
    StrEq(Box<Expr>, Box<Expr>, bool),
    Neg(Box<Expr>, usize, usize),
    Not(Box<Expr>),
    // Math builtin (ADR-60): index into MATH_FNS, arguments, source position.
    MathCall(u8, Vec<Expr>, usize, usize),
    Binary(Box<Expr>, Kind, Box<Expr>, usize, usize, Type),
    // Integer math builtins (min/max/abs) on i64, distinct from the f64
    // MathCall surface: the i64 forms have no libm dependency.
    IntMathCall(IntMathKind, Box<Expr>, Option<Box<Expr>>, usize, usize),
    // A closure literal names its generated function and stores nothing
    // (ADR-0188): the declaration emits no C, and the call site reads the
    // captures at the moment of the call. Passed as a function value, the
    // emitted pointer is the literal's function id (ADR-0189).
    ClosureLit(usize),
    FnCall(usize, Vec<Argument>, Type, usize),
    // ADR-0214 / spec/concurrency.md: spawn moves its capture slots (the
    // leading expressions, in capture order) into a heap context the thread
    // consumes, and wait blocks on the handle and hands back the spawned
    // callable's owned return. The callable is a closure literal or a
    // zero-parameter function value; the return type rides the variant so
    // wait's result is typed without a second lookup.
    Spawn(Vec<Expr>, Box<Expr>, usize, usize, usize),
    Wait(Box<Expr>, Type, usize, usize),
    // spec/concurrency.md §8: copy-semantics handles over one process-
    // lifetime i64 cell. Every operation is C11 seq_cst; the store is a
    // statement, the rest are expressions. The handle never moves.
    AtomicNew(Box<Expr>),
    AtomicLoad(Box<Expr>),
    AtomicAdd(Box<Expr>, Box<Expr>),
    AtomicCas(Box<Expr>, Box<Expr>, Box<Expr>),
    SharedNew(Box<Expr>, usize),
    SharedGet(Box<Expr>, usize),
    MutexNew,
    MutexLock(Box<Expr>),
    ChanNew(Box<Expr>),
    ChanSend(Box<Expr>, Box<Expr>),
    ChanTrySend(Box<Expr>, Box<Expr>),
    ChanRecv(Box<Expr>),
    ChanSelect(Box<Expr>, Box<Expr>),
    // M4.2 / ADR-0218: single-worker deterministic FIFO task executor.
    ExecNew,
    ExecRun(Box<Expr>),
    // M4.2.04 / M4.2.07 / ADR-0220: task scope and work-stealing pool. The
    // cancel token moved to std/sync (ADR-0224 R2.4).
    ScopeNew,
    PoolNew(Box<Expr>),
    PoolJoin(Box<Expr>),
    // M3.2.01 / M3.2.02 / ADR-0221: scripted byte streams and buffered readers.
    // A raw pointer (M2.12 slice 2/3): `&expr as *const T` and
    // `&mut expr as *mut T` take the address of a local; the bool records
    // mutability. `p.deref()` reads through it, inside `unsafe` only.
    #[allow(dead_code)]
    BorrowAs(Box<Expr>, bool, usize, usize),
    #[allow(dead_code)]
    DerefPtr(Box<Expr>, usize, usize),
    #[allow(dead_code)]
    PtrOffset(Box<Expr>, Box<Expr>, bool, usize, usize),
    #[allow(dead_code)]
    PtrCast(Box<Expr>, bool, usize, usize, usize),
    #[allow(dead_code)]
    PtrDropInPlace(Box<Expr>, Type, usize, usize),
    #[allow(dead_code)]
    PtrWrite(Box<Expr>, Box<Expr>, Type, usize, usize),
    #[allow(dead_code)]
    PtrNull(usize, usize, usize),
    PtrIsNull(Box<Expr>),
    ScalarCast(Box<Expr>, Type, Type, usize, usize),
    CharLit(char),
    Unit,
    IntMethod(
        IntMethodKind,
        Box<Expr>,
        Option<Box<Expr>>,
        Type,
        usize,
        usize,
    ),
    FnRef(usize, usize),
    FnExprCall(Box<Expr>, Vec<Argument>, Type, usize),
    // P2.4: an element read through a non-slot receiver (`r.cells[0]`, a
    // struct's vector field): the base expression is the vector lvalue, the
    // index is a value, and the element type names the storage element. The
    // result is a value for Copy elements and a view for owned ones.
    VecIndexOf(Box<Expr>, Box<Expr>, usize, usize, Type),
    // ADR-0236: a slice value built at a call site from a vector, an array
    // or another slice (the source kind picks the C construction), an
    // element read through a slice parameter, and a sub-range of any of the
    // three (`&v[start..end]`, rung 3: start/end are i64 expressions).
    SliceOf(usize, Type, Type, usize, usize),
    SliceIndex(usize, Box<Expr>, usize, usize, Type),
    SliceRange(usize, Type, Type, Box<Expr>, Box<Expr>, usize, usize),
    DynCast(Box<Expr>, usize, usize, usize),
    DynCall(Box<Expr>, usize, usize, Vec<Argument>, Type, usize, usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::frontend) enum IntMethodKind {
    WrappingAdd,
    WrappingSub,
    WrappingMul,
    WrappingNeg,
    SaturatingAdd,
    SaturatingSub,
    SaturatingMul,
    CheckedAdd,
    CheckedSub,
    CheckedMul,
    CheckedDiv,
    CheckedRem,
    CheckedNeg,
}

impl IntMethodKind {
    pub(in crate::frontend) fn from_name(name: &str) -> Option<Self> {
        match name {
            "wrapping_add" => Some(Self::WrappingAdd),
            "wrapping_sub" => Some(Self::WrappingSub),
            "wrapping_mul" => Some(Self::WrappingMul),
            "wrapping_neg" => Some(Self::WrappingNeg),
            "saturating_add" => Some(Self::SaturatingAdd),
            "saturating_sub" => Some(Self::SaturatingSub),
            "saturating_mul" => Some(Self::SaturatingMul),
            "checked_add" => Some(Self::CheckedAdd),
            "checked_sub" => Some(Self::CheckedSub),
            "checked_mul" => Some(Self::CheckedMul),
            "checked_div" => Some(Self::CheckedDiv),
            "checked_rem" => Some(Self::CheckedRem),
            "checked_neg" => Some(Self::CheckedNeg),
            _ => None,
        }
    }

    pub(in crate::frontend) fn mir_name(self) -> &'static str {
        match self {
            Self::WrappingAdd => "wrapping_add",
            Self::WrappingSub => "wrapping_sub",
            Self::WrappingMul => "wrapping_mul",
            Self::WrappingNeg => "wrapping_neg",
            Self::SaturatingAdd => "saturating_add",
            Self::SaturatingSub => "saturating_sub",
            Self::SaturatingMul => "saturating_mul",
            Self::CheckedAdd => "checked_add",
            Self::CheckedSub => "checked_sub",
            Self::CheckedMul => "checked_mul",
            Self::CheckedDiv => "checked_div",
            Self::CheckedRem => "checked_rem",
            Self::CheckedNeg => "checked_neg",
        }
    }

    pub(in crate::frontend) fn is_unary(self) -> bool {
        matches!(self, Self::WrappingNeg | Self::CheckedNeg)
    }

    pub(in crate::frontend) fn is_checked(self) -> bool {
        matches!(
            self,
            Self::CheckedAdd
                | Self::CheckedSub
                | Self::CheckedMul
                | Self::CheckedDiv
                | Self::CheckedRem
                | Self::CheckedNeg
        )
    }
}
// Integer math builtins (min/max/abs) on i64, distinct from the f64
// MathCall surface: `abs` overflows on INT64_MIN, `min`/`max` are
// branch-free comparisons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::frontend) enum IntMathKind {
    Abs,
    Min,
    Max,
}

impl IntMathKind {
    pub(in crate::frontend) fn name(self) -> &'static str {
        match self {
            Self::Abs => "int_abs",
            Self::Min => "int_min",
            Self::Max => "int_max",
        }
    }
}
// Which key/value types a map holds: the builtins dispatch on it (ADR-65).
// `Str` values are owned strings: the runtime copies a value on write and
// copies it out on read (the result enum owns that copy), so no map-held
// string is ever aliased into program storage. The `I`-prefixed kinds carry
// i64 keys (the `ae_imap`/`ae_imaps` families).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::frontend) enum MapKind {
    Int,
    Float,
    Str,
    IInt,
    IStr,
    IFloat,
    /// String keys and a value type the six scalar/string families do not carry.
    Generic,
}
impl MapKind {
    /// The AE spelling the dumps print (`v1[i64]`, `v1[string]`, ...).
    pub(in crate::frontend) fn label(self) -> &'static str {
        match self {
            MapKind::Int | MapKind::IInt => "i64",
            MapKind::Float | MapKind::IFloat => "f64",
            MapKind::Str | MapKind::IStr => "string",
            MapKind::Generic => "generic",
        }
    }
    /// Whether the map's keys are i64 rather than strings.
    pub(in crate::frontend) fn int_key(self) -> bool {
        matches!(self, MapKind::IInt | MapKind::IStr | MapKind::IFloat)
    }
}
// A map reachable without a move: a variable slot, a field of one, or a
// borrow-typed local (ADR-0245: `let view = raw.deref();` on a heap slot —
// the local's C form is the `const ae_map *` pointer, so the map calls take
// it bare instead of by address).
#[derive(Debug, Clone)]
pub(in crate::frontend) enum MapPlace {
    Var(usize, MapKind, usize),
    Field(usize, String, MapKind, usize),
    FieldPtr(usize, String, MapKind, usize),
    VarBorrow(usize, MapKind, usize),
    Pointer(Box<Expr>, MapKind, usize),
    FieldPath(usize, Vec<String>, bool, MapKind, usize),
}
impl MapPlace {
    pub(in crate::frontend) fn text(&self) -> String {
        match self {
            MapPlace::Var(id, _, _) | MapPlace::VarBorrow(id, _, _) => format!("v{id}"),
            MapPlace::Field(id, name, _, _) => format!("v{id}.{name}"),
            // A `&mut self` receiver is the C pointer: field access goes
            // through `->`.
            MapPlace::FieldPtr(id, name, _, _) => format!("v{id}->{name}"),
            // A nested field chain: `v{id}.a.b.c`, or `v{id}->a.b.c` through a
            // borrowed receiver.
            MapPlace::FieldPath(id, path, pointer_root, _, _) => {
                let sep = if *pointer_root { "->" } else { "." };
                format!("v{id}{sep}{}", path.join("."))
            }
            // The pointer form renders through the emitter (its C text is a
            // materialized temp); the call sites branch before calling this.
            MapPlace::Pointer(..) => String::new(),
        }
    }
    /// Whether the C call sites take the place's address: value places do,
    /// a borrow-typed local already is the pointer.
    pub(in crate::frontend) fn by_ref(&self) -> bool {
        !matches!(self, MapPlace::VarBorrow(..))
    }
    pub(in crate::frontend) fn slot(&self) -> usize {
        match self {
            MapPlace::Var(id, _, _)
            | MapPlace::Field(id, _, _, _)
            | MapPlace::FieldPtr(id, _, _, _)
            | MapPlace::VarBorrow(id, _, _)
            | MapPlace::FieldPath(id, _, _, _, _) => *id,
            MapPlace::Pointer(expr, _, _) => map_place_expr_slot(expr),
        }
    }
    pub(in crate::frontend) fn f64_value(&self) -> bool {
        matches!(
            self,
            MapPlace::Var(_, MapKind::Float | MapKind::IFloat, _)
                | MapPlace::Field(_, _, MapKind::Float | MapKind::IFloat, _)
                | MapPlace::FieldPtr(_, _, MapKind::Float | MapKind::IFloat, _)
                | MapPlace::VarBorrow(_, MapKind::Float | MapKind::IFloat, _)
                | MapPlace::Pointer(_, MapKind::Float | MapKind::IFloat, _)
                | MapPlace::FieldPath(_, _, _, MapKind::Float | MapKind::IFloat, _)
        )
    }
    /// The stored value kind; the C call sites select their family from it.
    pub(in crate::frontend) fn kind(&self) -> MapKind {
        match self {
            MapPlace::Var(_, kind, _)
            | MapPlace::Field(_, _, kind, _)
            | MapPlace::FieldPtr(_, _, kind, _)
            | MapPlace::VarBorrow(_, kind, _)
            | MapPlace::Pointer(_, kind, _)
            | MapPlace::FieldPath(_, _, _, kind, _) => *kind,
        }
    }
    pub(in crate::frontend) fn map_id(&self) -> usize {
        match self {
            MapPlace::Var(_, _, id)
            | MapPlace::Field(_, _, _, id)
            | MapPlace::FieldPtr(_, _, _, id)
            | MapPlace::VarBorrow(_, _, id)
            | MapPlace::Pointer(_, _, id)
            | MapPlace::FieldPath(_, _, _, _, id) => *id,
        }
    }
    /// i64 keys, including a generic map whose interned key is `i64`.
    pub(in crate::frontend) fn key_is_int(&self, ctx: &CompileContext) -> bool {
        self.kind().int_key()
            || matches!(ctx.map_types(self.map_id()).0, Type::Int(IntTy::I64))
    }
    /// Whether the map holds string values (the `ae_maps`/`ae_imaps` families).
    pub(in crate::frontend) fn str_value(&self) -> bool {
        matches!(self.kind(), MapKind::Str | MapKind::IStr)
    }
    /// The C family that carries this map kind: `ae_map` (i64),
    /// `ae_mapf` (f64), `ae_maps` (string), `ae_imap` (i64 key, i64 value)
    /// or `ae_imaps` (i64 key, string value).
    pub(in crate::frontend) fn family(&self) -> &'static str {
        map_family_name(self.kind())
    }
}
fn map_place_expr_slot(expr: &Expr) -> usize {
    match expr {
        Expr::Variable(id, ..) | Expr::VecIndex(id, ..) | Expr::Index(id, ..) => *id,
        Expr::VecIndexOf(base, ..) | Expr::Field(base, ..) | Expr::DerefPtr(base, ..) => {
            map_place_expr_slot(base)
        }
        _ => usize::MAX,
    }
}

pub(in crate::frontend) fn map_kind_of(ty: Type, ctx: &CompileContext) -> MapKind {
    // A borrowed map (MapRef) names the same interned pair as its owner.
    if let Type::MapOf(id) | Type::MapRef(id) = ty {
        let (key, value) = ctx.map_types(id);
        return map_kind_from_types(key, value);
    }
    MapKind::Int
}
pub(in crate::frontend) fn map_kind_from_types(key: Type, value: Type) -> MapKind {
    match value {
        Type::Float(FloatTy::F64) => {
            if matches!(key, Type::Int(IntTy::I64)) {
                MapKind::IFloat
            } else {
                MapKind::Float
            }
        }
        Type::String => {
            if matches!(key, Type::Int(IntTy::I64)) {
                MapKind::IStr
            } else {
                MapKind::Str
            }
        }
        Type::Int(IntTy::I64) => {
            if matches!(key, Type::Int(IntTy::I64)) {
                MapKind::IInt
            } else {
                MapKind::Int
            }
        }
        _ => MapKind::Generic,
    }
}
pub(in crate::frontend) fn map_element_ty(kind: MapKind) -> Type {
    match kind {
        MapKind::Int | MapKind::IInt => Type::Int(IntTy::I64),
        MapKind::Float | MapKind::IFloat => Type::Float(FloatTy::F64),
        MapKind::Str | MapKind::IStr => Type::String,
        MapKind::Generic => Type::Unit,
    }
}
pub(in crate::frontend) fn map_family_name(kind: MapKind) -> &'static str {
    match kind {
        MapKind::Int => "ae_map",
        MapKind::Float => "ae_mapf",
        MapKind::Str => "ae_maps",
        MapKind::IInt => "ae_imap",
        MapKind::IStr => "ae_imaps",
        MapKind::IFloat => "ae_imapf",
        MapKind::Generic => "ae_gmap",
    }
}
#[derive(Debug, Clone)]
pub(in crate::frontend) enum Argument {
    Value(Expr),
    Borrow(usize, bool),
    View(Expr),
    FnPtr(usize, usize),
} // Borrow bool: pass &slot vs array (decays); View: read-only string borrow; FnPtr: internal function ID + its signature ID (ADR-0189)
#[derive(Debug, Clone)]
pub(in crate::frontend) enum Printed {
    Expr(Expr),
    Text(String),
}
// `BindPayload` exists only in lowered statement lists (M2.3): the CFG's match
