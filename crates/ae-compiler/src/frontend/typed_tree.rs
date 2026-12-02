//! The typed tree the parser lowers source into: expressions, statements,
//! declarations, generic instances and match/closure metadata.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{
    CompileContext, FloatTy, IntTy, Kind, Token, Type,
    PRELUDE_F64_MAP_ID, PRELUDE_F64_VEC_ELEM_ID, PRELUDE_I64_ARRAY_ELEM_ID,
    PRELUDE_I64_MAP_ID, PRELUDE_I64_VEC_ELEM_ID, PRELUDE_STR_VEC_ELEM_ID,
};

#[allow(clippy::vec_box)]
#[derive(Debug, Clone)]
pub(super) enum Expr { Number(i64), FloatLit(f64), ToF64(Box<Expr>, usize, usize), ToI64(Box<Expr>, Type, usize, usize), FloatToString(Box<Expr>, usize, usize), BoolLit(bool), StrLit(String, usize, usize), Variable(usize, Type, usize, usize), Call(usize, Vec<Argument>, Type), Index(usize, usize, Box<Expr>, usize, usize, Type), VecLit(Vec<Expr>, Type, usize, usize), VecIndex(usize, Box<Expr>, usize, usize, bool, Type), Len(Box<Expr>, usize, usize), ReadFile(Box<Expr>, usize, usize), ReadFileBytes(Box<Expr>, Box<Expr>, Box<Expr>, Type, usize, usize), WriteFile(Box<Expr>, Box<Expr>, usize, usize), Bytes(Box<Expr>, usize, usize), Contains(Box<Expr>, Box<Expr>, usize, usize), Slice(Box<Expr>, Box<Expr>, Box<Expr>, usize, usize), Split(Box<Expr>, Box<Expr>, usize, usize), Args(usize, usize), Join(usize, Box<Expr>, bool, usize, usize), StrVecIndex(usize, Box<Expr>, usize, usize, bool), SliceView(usize, Option<String>, Box<Expr>, Box<Expr>, usize, usize),
    // Lazy token cursor: (base variable, base field, separator, line, column).
    Tokens(usize, Option<String>, Box<Expr>, usize, usize), Lines(Box<Expr>, usize, usize), CountLinesWith(Box<Expr>, Box<Expr>, usize, usize), StructLit(usize, Vec<Expr>), EnumLit(&'static str, usize, usize, Vec<Expr>), TryReadFile(Box<Expr>, Type, usize, usize), TryListDir(Box<Expr>, Type, usize, usize), PathExists(Box<Expr>, usize, usize), PathIsDir(Box<Expr>, usize, usize), TryWriteFile(Box<Expr>, Box<Expr>, Type, usize, usize), ParseInt(Box<Expr>, Type, usize, usize), ParseF64(Box<Expr>, usize, usize), ToString(Box<Expr>, usize, usize), PathJoin(Box<Expr>, Box<Expr>, usize, usize), PathName(Box<Expr>, usize, usize), PathParent(Box<Expr>, usize, usize), TryFileInfo(Box<Expr>, Type, usize, usize), TryCopyFile(Box<Expr>, Box<Expr>, Type, usize, usize), TryRenamePath(Box<Expr>, Box<Expr>, Type, usize, usize), TryRemoveFile(Box<Expr>, Type, usize, usize), TryRemoveDir(Box<Expr>, Type, usize, usize), TryCreateDir(Box<Expr>, Type, usize, usize), SetCwd(Box<Expr>, Type, usize, usize), MapNew(usize, usize, MapKind), MapGet(MapPlace, Box<Expr>, Type, usize, usize), MapHas(MapPlace, Box<Expr>, usize, usize), MapRemove(MapPlace, Box<Expr>, usize, usize), MapInc(MapPlace, Box<Expr>, Box<Expr>, usize, usize), MapKeys(MapPlace, usize, usize), MapValues(MapPlace, usize, usize), TcpListen(Box<Expr>, usize, usize), TcpAccept(Box<Expr>, usize, usize), TcpConnect(Box<Expr>, Box<Expr>, usize, usize), TcpSend(Box<Expr>, Box<Expr>, usize, usize), TcpRecv(Box<Expr>, Box<Expr>, usize, usize), TcpRecvExact(Box<Expr>, Box<Expr>, usize, usize), TcpRecvTimeout(Box<Expr>, Box<Expr>, Box<Expr>, Type, usize, usize), TcpSetNonblocking(Box<Expr>, Box<Expr>, usize, usize), TcpWaitRead(Box<Expr>, Box<Expr>, usize, usize), TcpTryRecv(Box<Expr>, Box<Expr>, Type, usize, usize), TcpAcceptTimeout(Box<Expr>, Box<Expr>, Type, usize, usize), TcpShutdownWrite(Box<Expr>, usize, usize), UdpBind(Box<Expr>, usize, usize), UdpPort(Box<Expr>, usize, usize), UdpSendTo(Box<Expr>, Box<Expr>, Box<Expr>, Box<Expr>, usize, usize), UdpRecvFrom(Box<Expr>, Box<Expr>, usize, usize), UdpRecvTimeout(Box<Expr>, Box<Expr>, Box<Expr>, Type, usize, usize), TcpClose(Box<Expr>, usize, usize), TcpPort(Box<Expr>, usize, usize), TcpRecvQueued(Box<Expr>, usize, usize), Utf8Len(Box<Expr>, usize, usize), Utf8Prefix(Box<Expr>, Box<Expr>, usize, usize), Trim(Box<Expr>, usize, usize), StartsWith(Box<Expr>, Box<Expr>), EndsWith(Box<Expr>, Box<Expr>),
    TryAppendFile(Box<Expr>, Box<Expr>, Type, usize, usize), Env(Box<Expr>, Type, usize, usize), JsonGet(Box<Expr>, Box<Expr>, Type, usize, usize), JsonInt(Box<Expr>, Box<Expr>, Type, usize, usize), JsonBool(Box<Expr>, Box<Expr>, Type, usize, usize), JsonLen(Box<Expr>, Box<Expr>, Type, usize, usize), JsonHas(Box<Expr>, Box<Expr>, usize, usize), Find(Box<Expr>, Box<Expr>, Type, usize, usize), ReadStdin(Type, usize, usize), Cwd(Type, usize, usize), StrVecNew(usize, usize), F64VecNew(usize, usize), RunCommand(Box<Expr>, usize, Type, usize, usize), NowMs, NowS, Field(Box<Expr>, String, Type), StrEq(Box<Expr>, Box<Expr>, bool), Neg(Box<Expr>, usize, usize), Not(Box<Expr>),
    // Math builtin (ADR-60): index into MATH_FNS, arguments, source position.
    MathCall(u8, Vec<Box<Expr>>, usize, usize), Binary(Box<Expr>, Kind, Box<Expr>, usize, usize, Type),
    // A closure literal names its generated function and stores nothing
    // (ADR-0188): the declaration emits no C, and the call site reads the
    // captures at the moment of the call. Passed as a function value, the
    // emitted pointer is the literal's function id (ADR-0189).
    ClosureLit(usize), FnCall(usize, Vec<Argument>, Type, usize),
    // ADR-0214 / spec/concurrency.md: spawn moves its capture slots (the
    // leading expressions, in capture order) into a heap context the thread
    // consumes, and wait blocks on the handle and hands back the spawned
    // callable's owned return. The callable is a closure literal or a
    // zero-parameter function value; the return type rides the variant so
    // wait's result is typed without a second lookup.
    Spawn(Vec<Expr>, Box<Expr>, usize, usize, usize), Wait(Box<Expr>, Type, usize, usize),
    // spec/concurrency.md §8: copy-semantics handles over one process-
    // lifetime i64 cell. Every operation is C11 seq_cst; the store is a
    // statement, the rest are expressions. The handle never moves.
    AtomicNew(Box<Expr>), AtomicLoad(Box<Expr>), AtomicAdd(Box<Expr>, Box<Expr>), AtomicCas(Box<Expr>, Box<Expr>, Box<Expr>),
    SharedNew(Box<Expr>, usize), SharedGet(Box<Expr>, usize),
    MutexNew, MutexLock(Box<Expr>),
    ChanNew(Box<Expr>), ChanSend(Box<Expr>, Box<Expr>), ChanTrySend(Box<Expr>, Box<Expr>), ChanRecv(Box<Expr>), ChanSelect(Box<Expr>, Box<Expr>),
    // M4.2 / ADR-0218: single-worker deterministic FIFO task executor.
    ExecNew, ExecRun(Box<Expr>),
    // M4.2.04 / M4.2.07 / ADR-0220: task scope and work-stealing pool. The
    // cancel token moved to std/sync (ADR-0224 R2.4).
    ScopeNew,
    PoolNew(Box<Expr>), PoolJoin(Box<Expr>),
    // M3.2.01 / M3.2.02 / ADR-0221: scripted byte streams and buffered readers.
    // A raw pointer (M2.12 slice 2/3): `&expr as *const T` and
    // `&mut expr as *mut T` take the address of a local; the bool records
    // mutability. `p.deref()` reads through it, inside `unsafe` only.
    #[allow(dead_code)]
    BorrowAs(Box<Expr>, bool, usize, usize), #[allow(dead_code)] DerefPtr(Box<Expr>, usize, usize), #[allow(dead_code)] PtrOffset(Box<Expr>, Box<Expr>, bool, usize, usize), #[allow(dead_code)] PtrCast(Box<Expr>, bool, usize, usize, usize), #[allow(dead_code)] PtrDropInPlace(Box<Expr>, Type, usize, usize), #[allow(dead_code)] PtrWrite(Box<Expr>, Box<Expr>, Type, usize, usize), #[allow(dead_code)] PtrNull(usize, usize, usize), PtrIsNull(Box<Expr>), ScalarCast(Box<Expr>, Type, Type, usize, usize), CharLit(char), Unit, IntMethod(IntMethodKind, Box<Expr>, Option<Box<Expr>>, Type, usize, usize), FnRef(usize, usize), FnExprCall(Box<Expr>, Vec<Argument>, Type, usize),
    // P2.4: an element read through a non-slot receiver (`r.cells[0]`, a
    // struct's vector field): the base expression is the vector lvalue, the
    // index is a value, and the element type names the storage element. The
    // result is a value for Copy elements and a view for owned ones.
    VecIndexOf(Box<Expr>, Box<Expr>, usize, usize, Type),
    // ADR-0236: a slice value built at a call site from a vector, an array
    // or another slice (the source kind picks the C construction), an
    // element read through a slice parameter, and a sub-range of any of the
    // three (`&v[start..end]`, rung 3: start/end are i64 expressions).
    SliceOf(usize, Type, Type, usize, usize), SliceIndex(usize, Box<Expr>, usize, usize, Type),
    SliceRange(usize, Type, Type, Box<Expr>, Box<Expr>, usize, usize) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum IntMethodKind {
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
    pub(super) fn from_name(name: &str) -> Option<Self> {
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

    pub(super) fn mir_name(self) -> &'static str {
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

    pub(super) fn is_unary(self) -> bool {
        matches!(self, Self::WrappingNeg | Self::CheckedNeg)
    }

    pub(super) fn is_checked(self) -> bool {
        matches!(
            self,
            Self::CheckedAdd | Self::CheckedSub | Self::CheckedMul | Self::CheckedDiv | Self::CheckedRem | Self::CheckedNeg
        )
    }
}
// Which value type a map holds: the builtins dispatch on it (ADR-65).
// `Str` values are owned strings: the runtime copies a value on write and
// copies it out on read (the result enum owns that copy), so no map-held
// string is ever aliased into program storage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum MapKind { Int, Float, Str }
impl MapKind {
    /// The AE spelling the dumps print (`v1[i64]`, `v1[string]`, ...).
    pub(super) fn label(self) -> &'static str {
        match self {
            MapKind::Int => "i64",
            MapKind::Float => "f64",
            MapKind::Str => "string",
        }
    }
}
// A map reachable without a move: a variable slot, a field of one, or a
// borrow-typed local (ADR-0245: `let view = raw.deref();` on a heap slot —
// the local's C form is the `const ae_map *` pointer, so the map calls take
// it bare instead of by address).
#[derive(Debug, Clone)]
pub(super) enum MapPlace { Var(usize, MapKind), Field(usize, String, MapKind), FieldPtr(usize, String, MapKind), VarBorrow(usize, MapKind), Pointer(Box<Expr>, MapKind) }
impl MapPlace {
    pub(super) fn text(&self) -> String {
        match self {
            MapPlace::Var(id, _) | MapPlace::VarBorrow(id, _) => format!("v{id}"),
            MapPlace::Field(id, name, _) => format!("v{id}.{name}"),
            // A `&mut self` receiver is the C pointer: field access goes
            // through `->`.
            MapPlace::FieldPtr(id, name, _) => format!("v{id}->{name}"),
            // The pointer form renders through the emitter (its C text is a
            // materialized temp); the call sites branch before calling this.
            MapPlace::Pointer(..) => String::new(),
        }
    }
    /// Whether the C call sites take the place's address: value places do,
    /// a borrow-typed local already is the pointer.
    pub(super) fn by_ref(&self) -> bool {
        !matches!(self, MapPlace::VarBorrow(..))
    }
    pub(super) fn slot(&self) -> usize {
        match self {
            MapPlace::Var(id, _) | MapPlace::Field(id, _, _) | MapPlace::FieldPtr(id, _, _) | MapPlace::VarBorrow(id, _) => *id,
            MapPlace::Pointer(..) => usize::MAX,
        }
    }
    pub(super) fn f64_value(&self) -> bool {
        matches!(self, MapPlace::Var(_, MapKind::Float) | MapPlace::Field(_, _, MapKind::Float) | MapPlace::FieldPtr(_, _, MapKind::Float) | MapPlace::VarBorrow(_, MapKind::Float) | MapPlace::Pointer(_, MapKind::Float))
    }
    /// The stored value kind; the C call sites select their family from it.
    pub(super) fn kind(&self) -> MapKind {
        match self {
            MapPlace::Var(_, kind) | MapPlace::Field(_, _, kind) | MapPlace::FieldPtr(_, _, kind) | MapPlace::VarBorrow(_, kind) | MapPlace::Pointer(_, kind) => *kind,
        }
    }
    /// Whether the map holds string values (the `ae_maps` family).
    pub(super) fn str_value(&self) -> bool { self.kind() == MapKind::Str }
    /// The C family that carries this map kind: `ae_map` (i64),
    /// `ae_mapf` (f64) or `ae_maps` (string).
    pub(super) fn family(&self) -> &'static str { map_family_name(self.kind()) }
}
pub(super) fn map_kind_of(ty: Type, ctx: &CompileContext) -> MapKind {
    // A borrowed map (MapRef) names the same interned pair as its owner.
    if let Type::MapOf(id) | Type::MapRef(id) = ty {
        return map_kind_from_type(ctx.map_types(id).1);
    }
    MapKind::Int
}
pub(super) fn map_kind_from_type(value: Type) -> MapKind {
    match value {
        Type::Float(FloatTy::F64) => MapKind::Float,
        Type::String => MapKind::Str,
        _ => MapKind::Int,
    }
}
pub(super) fn map_element_ty(kind: MapKind) -> Type {
    match kind {
        MapKind::Int => Type::Int(IntTy::I64),
        MapKind::Float => Type::Float(FloatTy::F64),
        MapKind::Str => Type::String,
    }
}
pub(super) fn map_family_name(kind: MapKind) -> &'static str {
    match kind {
        MapKind::Int => "ae_map",
        MapKind::Float => "ae_mapf",
        MapKind::Str => "ae_maps",
    }
}
#[derive(Debug, Clone)]
pub(super) enum Argument { Value(Expr), Borrow(usize, bool), View(Expr), FnPtr(usize, usize) } // Borrow bool: pass &slot vs array (decays); View: read-only string borrow; FnPtr: internal function ID + its signature ID (ADR-0189)
#[derive(Debug, Clone)]
pub(super) enum Printed { Expr(Expr), Text(String) }
// `BindPayload` exists only in lowered statement lists (M2.3): the CFG's match
// lowering materializes each arm's payload bindings as these statements at the
// top of the arm's block, so the MIR backend can emit them from the block
// graph. The parser never produces one; the tree form of a match keeps its
// bindings on the `MatchArm`.
#[derive(Debug, Clone)]
pub(super) struct FieldMove {
    pub(super) source: usize,
    /// The field steps from the source binding to the moved leaf, each with
    /// its declared field type. A bare `p.field` has one step; `a.b.c` has
    /// one step per segment.
    pub(super) path: Vec<(String, Type)>,
}

impl FieldMove {
    pub(super) fn field_ty(&self) -> Type {
        self.path.last().map(|(_, ty)| *ty).expect("a field move names at least one field")
    }
}

/// A lowered field-move place: the source binding, its declared type, and the
/// field steps to the moved leaf. Kept named so the lowering signature stays
/// readable.
pub(super) type FieldMovePlace = (usize, Type, Vec<(String, Type)>);

// ADR-0250 vector rung: `let dest = source[index]` moves one owned element
// out of a local vector. The vector keeps its length and its other elements;
// only the moved slot is forfeited.
#[derive(Debug, Clone)]
pub(super) struct ElementMove {
    pub(super) source: usize,
    pub(super) source_ty: Type,
    pub(super) index: Box<Expr>,
    pub(super) elem_ty: Type,
    pub(super) line: usize,
    pub(super) column: usize,
}

#[derive(Debug, Default, Clone)]
pub(super) struct PartialElements {
    pub(super) indices: std::collections::HashSet<i64>,
    pub(super) dynamic: bool,
}

#[derive(Debug, Default, Clone)]
pub(super) struct PartialMoves {
    pub(super) roots: std::collections::HashSet<usize>,
    pub(super) fields: HashMap<usize, std::collections::HashSet<String>>,
    pub(super) elements: HashMap<usize, PartialElements>,
}

impl PartialMoves {
    pub(super) fn is_partial(&self, root: usize) -> bool {
        self.roots.contains(&root) || self.elements.contains_key(&root)
    }

    // Whether using `path` (a full field chain from `root`) overlaps a moved
    // place: the same place, a place inside it, or a place that contains it.
    pub(super) fn path_conflicts(&self, root: usize, path: &[(String, Type)]) -> bool {
        let key = Self::field_key(path);
        self.fields.get(&root).is_some_and(|moved| {
            moved.iter().any(|m| {
                m == &key || m.starts_with(&format!("{key}.")) || key.starts_with(&format!("{m}."))
            })
        })
    }

    pub(super) fn field_key(path: &[(String, Type)]) -> String {
        path.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(".")
    }

    pub(super) fn record_path(&mut self, root: usize, path: &[(String, Type)]) {
        self.record(root, Self::field_key(path));
    }

    // Whether this vector has lost at least one element to a move.
    pub(super) fn elements_moved(&self, root: usize) -> bool {
        self.elements.contains_key(&root)
    }

    // A constant index whose element was moved: a later read or move of the
    // same slot is a use after move.
    pub(super) fn element_moved(&self, root: usize, index: i64) -> bool {
        self.elements.get(&root).is_some_and(|moved| moved.indices.contains(&index))
    }

    // A move through a non-constant index could have taken any slot, so no
    // later element move or dynamic read can be proven disjoint.
    pub(super) fn dynamic_element_moved(&self, root: usize) -> bool {
        self.elements.get(&root).is_some_and(|moved| moved.dynamic)
    }

    pub(super) fn record(&mut self, root: usize, field: String) {
        self.roots.insert(root);
        self.fields.entry(root).or_default().insert(field);
    }

    pub(super) fn record_element(&mut self, root: usize, index: Option<i64>) {
        let moved = self.elements.entry(root).or_default();
        match index {
            Some(index) => { moved.indices.insert(index); }
            None => moved.dynamic = true,
        }
    }

    // Reassignment installs a fresh value: every partial move on the old
    // value is gone with it.
    pub(super) fn clear(&mut self, root: usize) {
        self.roots.remove(&root);
        self.fields.remove(&root);
        self.elements.remove(&root);
    }

    pub(super) fn merge(&mut self, other: PartialMoves) {
        self.roots.extend(other.roots);
        for (root, fields) in other.fields {
            self.fields.entry(root).or_default().extend(fields);
        }
        for (root, moved) in other.elements {
            let entry = self.elements.entry(root).or_default();
            entry.indices.extend(moved.indices);
            entry.dynamic |= moved.dynamic;
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum Statement { Return(Expr, Vec<(usize, Type)>), Declare(usize, Expr), Array(usize, Vec<Expr>, Type), Assign(usize, Expr, bool), Store(usize, usize, Expr, Expr, usize, usize, Type), Sort(usize, bool, usize, usize), Reverse(usize, bool, usize, usize), VecSwap(usize, Type, Expr, Expr, usize, usize), VecInsert(usize, Expr, Expr, Type, usize, usize), VecRemoveAt(usize, Expr, Type, usize, usize), StrVecPush(usize, Expr, usize, usize, bool), StrVecPop(usize, usize, usize), StrVecStore(usize, Expr, Expr, usize, usize, bool), GVecPush(usize, Expr, Type, usize, usize), GVecPop(usize, Type, usize, usize), GVecStore(usize, Expr, Expr, Type, usize, usize), SliceStore(usize, Expr, Expr, Type, usize, usize), FieldStore(usize, Vec<(String, Type)>, Type, Expr, Type), Print(Printed), Assert(Expr, usize, usize), If(Expr, Vec<Statement>, Vec<Statement>), While(Expr, Vec<Statement>), For(usize, usize, Vec<Statement>, usize, usize, usize), ForTokens(usize, usize, Vec<Statement>, usize, usize, usize), ResetTokens(usize, usize), AdvanceTokens(usize, usize, usize, usize), Match(usize, Type, Vec<MatchArm>), BindPayload(usize, usize, Vec<(usize, usize)>, Type), TakePropagationPayload(usize, Type, Vec<Type>, Option<(usize, Type)>), MapPut(MapPlace, Expr, Expr, usize, usize), Propagate(Expr, Type, Vec<Type>, Option<(usize, Type)>, Vec<(usize, Type)>), Break, Continue(Option<usize>), Exit(Expr, Vec<(usize, Type)>), Frees(Vec<(usize, Type)>), Unsafe(Vec<Statement>), PtrStore(usize, Expr, usize, usize), AtomicStore(Box<Expr>, Box<Expr>), SharedSet(Box<Expr>, Box<Expr>, usize), ChanClose(Box<Expr>), TaskSpawn(Box<Expr>, Vec<Expr>, Box<Expr>, usize, usize, usize), TaskYield, ScopeSpawn(Box<Expr>, Vec<Expr>, Box<Expr>, usize, usize, usize), PoolSpawn(Box<Expr>, Vec<Expr>, Box<Expr>, usize, usize, usize),
    // P2.4: vector operations on a struct's vector field (`r.cells`).
    // The statement carries the root slot, the field name and the root's
    // declared type (a `&mut` root reads through its pointer), so the
    // codegen can address the field lvalue and the interpreter can
    // mutate the field value in place.
    VecPushField(usize, Vec<(String, Type)>, Type, Expr, Type, bool, usize, usize),
    VecPopField(usize, Vec<(String, Type)>, Type, Type, usize, usize),
    VecStoreField(usize, Vec<(String, Type)>, Type, Expr, Expr, Type, bool, usize, usize),
    VecSortField(usize, Vec<(String, Type)>, Type, Type, bool, usize, usize),
    // ADR-0250: `let dest = source.field` moves one owned field out of a
    // local struct. `FieldMove` names the source place explicitly; the
    // destination owns the bytes and only that field is forfeited.
    DeclareFromField { dest: usize, value: Expr, field_move: FieldMove },
    // ADR-0250 return-position rung: `return source.path` moves one owned
    // field out of a local struct and hands it to the caller. The field is
    // forfeited in place before the scope releases run, so the remaining
    // fields free exactly once.
    ReturnField { value: Expr, field_move: FieldMove, frees: Vec<(usize, Type)> },
    // ADR-0250 vector rung: `let dest = source[index]` moves one owned
    // element out of a local vector. The value is the element read used by
    // display/walks; `ElementMove` carries the place the codegen forfeits.
    DeclareFromElement { dest: usize, value: Expr, element_move: ElementMove } }
#[derive(Debug)]
#[derive(Clone)]
pub(super) struct Function { pub(super) id: usize, pub(super) params: Vec<(usize, Type)>, pub(super) body: Vec<Statement>, pub(super) is_main: bool, pub(super) returns: Type}
pub(super) fn returns(stmts: &[Statement]) -> bool {
    stmts.iter().any(|s| match s {
        Statement::Return(..) | Statement::ReturnField { .. } => true,
        // Terminating the process is a valid way to end a function that never
        // produces a value.
        Statement::Exit(..) => true,
        Statement::If(_, yes, no) => returns(yes) && returns(no),
        // An `unsafe` block is a scoping container: a `return` inside it
        // returns from the enclosing function exactly as a bare one does.
        Statement::Unsafe(body) => returns(body),
        // Exhaustive coverage means the match always runs one arm, so the
        // match returns whenever every arm does.
        Statement::Match(_, _, arms) => !arms.is_empty() && arms.iter().all(|arm| returns(&arm.body)),
        _ => false,
    })
}
#[derive(Debug, Clone)]
pub(super) struct StructDef { pub(super) name: String, pub(super) fields: Vec<(String, Type)>, pub(super) file: String, pub(super) public: bool, pub(super) repr_c: bool, pub(super) is_copy: bool, pub(super) drop_fn: Option<usize>, pub(super) drop_returns_unit: bool}

impl StructDef {
    // The C layout of a `#[repr(C)]` struct: each field sits at its natural
    // alignment (C padding rules), the struct's alignment is the maximum
    // field alignment, and the size rounds up to that alignment (trailing
    // padding). A field of owned type cannot appear — the attribute parse
    // rejects it — so scalars and nested `#[repr(C)]` structs cover all
    // shapes. Returns None for a struct without the attribute: its layout
    // is the compiler's choice, not a promise.
    pub(super) fn c_layout(&self, structs: &[StructDef]) -> Option<(i64, i64, Vec<i64>)> {
        if !self.repr_c { return None; }
        let (mut offset, mut max_align) = (0i64, 1i64);
        let mut offsets = Vec::with_capacity(self.fields.len());
        for (_, ty) in &self.fields {
            let (size, align) = match ty {
                // Every machine scalar lays out by its width (i8..u64, f32,
                // f64, char, bool): a bindgen'd C struct mixes widths freely.
                Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char => ty.scalar_c_layout()?,
                Type::Struct(k) => {
                    let (inner_size, inner_align, _) = structs[*k].c_layout(structs)?;
                    (inner_size, inner_align)
                }
                // A raw pointer is 8 bytes at 8-byte alignment on the
                // supported targets, whatever it points at: the layout does
                // not recurse into the pointee, so a self-referential struct
                // (`next: *mut Node`) lays out finitely.
                Type::Ptr(_) | Type::PtrMut(_) => (8, 8),
                _ => return None,
            };
            offset = (offset + align - 1) / align * align;
            offsets.push(offset);
            offset += size;
            max_align = max_align.max(align);
        }
        let size = (offset + max_align - 1) / max_align * max_align;
        Some((size, max_align, offsets))
    }
}
// Enum layouts are closed: variants carry a fixed field list, and the first
// version restricts payload fields to i64/bool/string so no enum can contain
// itself and every payload has a trivial release.
#[derive(Debug, Clone)]
pub(super) struct EnumDef {
    pub(super) name: &'static str,
    pub(super) variants: Vec<(String, Vec<Type>)>,
    pub(super) file: String,
    pub(super) public: bool,
    pub(super) pattern: String,
    /// Alternative declaration names a pattern may use for this type. The
    /// preset result families become `Result[payload, string]` instantiations
    /// (P2.4), so `Result::Ok` and the historical family name both match the
    /// same value; user enums carry no aliases.
    pub(super) aliases: Vec<&'static str>,
    pub(super) is_copy: bool,
}

impl EnumDef {
    pub(super) fn c_layout(&self, structs: &[StructDef]) -> (i64, i64) {
        let tag_size = 4i64;
        let tag_align = 4i64;
        let mut max_payload_size = 0i64;
        let mut max_payload_align = 1i64;
        for (_, fields) in &self.variants {
            let (mut v_offset, mut v_max_align) = (0i64, 1i64);
            for ty in fields {
                let (sz, al) = match ty {
                    Type::Int(IntTy::I64) | Type::Float(FloatTy::F64) | Type::Bool => ty.scalar_c_layout().unwrap_or((8, 8)),
                    // The unit payload occupies no storage (the C field is one
                    // `uint8_t`, but it never participates in a layout query).
                    Type::Unit => (0, 1),
                    Type::String => (16, 8),
                    Type::Struct(k) => structs[*k].c_layout(structs).map(|(s, a, _)| (s, a)).unwrap_or((8, 8)),
                    _ => (8, 8),
                };
                v_offset = (v_offset + al - 1) / al * al;
                v_offset += sz;
                v_max_align = v_max_align.max(al);
            }
            let v_size = (v_offset + v_max_align - 1) / v_max_align * v_max_align;
            max_payload_size = max_payload_size.max(v_size);
            max_payload_align = max_payload_align.max(v_max_align);
        }
        if max_payload_size == 0 {
            max_payload_size = 1;
        }
        let total_align = tag_align.max(max_payload_align);
        let union_offset = (tag_size + max_payload_align - 1) / max_payload_align * max_payload_align;
        let total_size = (union_offset + max_payload_size + total_align - 1) / total_align * total_align;
        (total_size, total_align)
    }
}
// A payload type in a generic declaration: either fixed, or one of the
// declaration's type parameters. Substitution replaces every Param with a
// concrete argument, so Param never reaches code generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Payload {
    Concrete(Type),
    Param(usize),
    Nested(usize),
    // `*mut T` / `*const T` inside a generic declaration: the pointee is a
    // type parameter, so the pointer interning defers to instantiation
    // (P4.1: a `Box[T]` stores `*mut T`).
    PointerParam { mutable: bool, param: usize },
}
// The shape behind `Payload::Nested`: a generic declaration (struct or enum)
// and the argument payloads it was spelled with, at least one of which is
// itself a type parameter of the enclosing declaration. Recorded at
// declaration-parse time; instantiated recursively per argument list.
#[derive(Debug, Clone)]
pub(super) struct NestedShape { pub(super) gid: usize, pub(super) is_struct: bool, pub(super) args: Vec<Payload>}
// `enum Option[T] { Some(T), None }` before it is instantiated. Kept apart from
// EnumDef because a declaration has no layout: only instantiations do.
#[derive(Debug, Clone)]
pub(super) struct GenericEnum { pub(super) name: String, pub(super) params: Vec<String>, pub(super) variants: Vec<(String, Vec<Payload>)>, pub(super) file: String, pub(super) public: bool, pub(super) is_copy: bool}
// A trait declares the method signatures every impl must provide. The trait's
// type parameter is always spelled `T`; `Payload::Param(0)` marks the positions
// that stand for it, and every other type must be concrete. V1 deliberately
// has no generic impls and no default method bodies.
#[derive(Debug, Clone)]
pub(super) struct TraitMethod { pub(super) name: String, pub(super) params: Vec<Payload>, pub(super) returns: Payload, pub(super) receiver: ReceiverKind}
#[derive(Debug, Clone)]
pub(super) struct TraitDef { pub(super) name: String, pub(super) methods: Vec<TraitMethod>, pub(super) file: String, pub(super) public: bool}
// `struct Pair[K, V] { left: K, right: V }` before it is instantiated. Same
// reason as GenericEnum: a declaration is a shape, not a layout.
#[derive(Debug, Clone)]
pub(super) struct GenericStruct { pub(super) name: String, pub(super) params: Vec<String>, pub(super) fields: Vec<(String, Payload)>, pub(super) file: String, pub(super) public: bool, pub(super) is_copy: bool}

pub(super) fn is_copy_type(ty: Type, structs: &[StructDef], enums: &[EnumDef]) -> bool {
    match ty {
        Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char | Type::Unit => true,
        Type::Ptr(_) | Type::PtrMut(_) => true,
        Type::StructRef(_) | Type::VectorRef(_) | Type::StrView => true,
        Type::Fn(_) => true,
        // Copy-semantics handles: copying shares the runtime object. `Mutex`
        // matters for the typed facade struct in std/std/sync/mutex.ae.
        Type::Atomic | Type::Shared(_) | Type::Mutex => true,
        Type::Struct(sid) => structs.get(sid).is_some_and(|defn| defn.is_copy),
        Type::Enum(_, eid) => enums.get(eid).is_some_and(|defn| defn.is_copy),
        _ => false,
    }
}

pub(super) fn is_owned_type(ty: Type, structs: &[StructDef], enums: &[EnumDef]) -> bool {
    ty.owned() && !is_copy_type(ty, structs, enums)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallableKind { Fn, FnMut, FnOnce }
impl CallableKind {
    pub(super) fn name(self) -> &'static str {
        match self { CallableKind::Fn => "Fn", CallableKind::FnMut => "FnMut", CallableKind::FnOnce => "FnOnce" }
    }
    pub(super) fn satisfies(self, required: CallableKind) -> bool {
        matches!(
            (self, required),
            (CallableKind::Fn, _)
                | (CallableKind::FnMut, CallableKind::FnMut | CallableKind::FnOnce)
                | (CallableKind::FnOnce, CallableKind::FnOnce)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Bound { Add, Eq, Ord, Copy, Callable(CallableKind, usize) }
impl Bound {
    pub(super) fn name(self) -> &'static str {
        match self {
            Bound::Add => "Add", Bound::Eq => "Eq", Bound::Ord => "Ord", Bound::Copy => "Copy",
            Bound::Callable(kind, _) => kind.name(),
        }
    }
    pub(super) fn allows(self, ty: Type, structs: &[StructDef], enums: &[EnumDef]) -> bool {
        match self {
            Bound::Copy => is_copy_type(ty, structs, enums),
            Bound::Eq => matches!(ty, Type::Int(IntTy::I64) | Type::Bool | Type::String | Type::Float(FloatTy::F64)),
            Bound::Ord => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64)),
            Bound::Add => matches!(ty, Type::Int(IntTy::I64) | Type::String | Type::Float(FloatTy::F64)),
            Bound::Callable(kind, sig) => matches!(kind, CallableKind::Fn | CallableKind::FnMut | CallableKind::FnOnce) && match ty {
                Type::Fn(ty_sig) => ty_sig == sig,
                _ => false,
            },
        }
    }
    pub(super) fn allows_with_generics(self, ty: Type, structs: &[StructDef], enums: &[EnumDef], generics: &Generics) -> bool {
        match self {
            Bound::Callable(kind, sig) => match ty {
                Type::Fn(ty_sig) => ty_sig == sig,
                Type::Struct(sid) => generics.closure_envs.get(&sid)
                    .is_some_and(|env| env.sig == sig && env.kind.satisfies(kind)),
                _ => false,
            },
            other => other.allows(ty, structs, enums),
        }
    }
    pub(super) fn allowed_types(self) -> &'static str {
        match self {
            Bound::Copy => "a Copy type (primitive scalar, raw pointer, shared reference, fn, atomic, shared, or #[derive(Copy)] struct/enum)",
            Bound::Eq => "i64, bool, string, f64",
            Bound::Ord => "i64, f64",
            Bound::Add => "i64, string, f64",
            Bound::Callable(CallableKind::Fn, _) => "a function pointer or non-mutating, non-consuming closure",
            Bound::Callable(CallableKind::FnMut, _) => "a function pointer or non-consuming closure",
            Bound::Callable(CallableKind::FnOnce, _) => "a function pointer or closure with matching signature",
        }
    }
}

// ADR-40. A generic declaration that writes constraints must not admit a type
// that its body cannot use. This is a diagnostic, not a proof: every
// instantiation is still parsed and fully type-checked (ADR-33). The audit can
// only reject a declaration; it never lets unchecked code through.
pub(super) const AUDIT_TYPES: &[Type] = &[
    Type::Int(IntTy::I64), Type::Bool, Type::Float(FloatTy::F64), Type::String, Type::StrView,
    Type::Vector(PRELUDE_I64_VEC_ELEM_ID), Type::Vector(PRELUDE_STR_VEC_ELEM_ID), Type::Vector(PRELUDE_F64_VEC_ELEM_ID),
    Type::VectorRef(PRELUDE_I64_VEC_ELEM_ID), Type::VectorRef(PRELUDE_STR_VEC_ELEM_ID), Type::VectorRef(PRELUDE_F64_VEC_ELEM_ID),
    Type::MapOf(PRELUDE_I64_MAP_ID), Type::MapOf(PRELUDE_F64_MAP_ID),
    Type::ArrayOf(PRELUDE_I64_ARRAY_ELEM_ID, 0), Type::Struct(0), Type::StructRef(0), Type::StructMut(0), Type::Enum("audit", 0),
];

// Capabilities mirror the binary-operator rules in `expression`. They live
// next to `Bound::allows` so adding a scalar type cannot silently desync the
// constraint whitelist and the real type checker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Capability { Add, Arith, Modulo, Ord, Eq, Logic }
impl Capability {
    pub(super) fn from_op(op: &Kind) -> Option<Capability> {
        match op {
            Kind::Plus => Some(Capability::Add),
            Kind::Minus | Kind::Star | Kind::Slash => Some(Capability::Arith),
            Kind::Percent => Some(Capability::Modulo),
            Kind::Less | Kind::LessEq | Kind::Greater | Kind::GreaterEq => Some(Capability::Ord),
            Kind::EqEq | Kind::NotEq => Some(Capability::Eq),
            Kind::And | Kind::Or => Some(Capability::Logic),
            _ => None,
        }
    }
    pub(super) fn symbol(self) -> &'static str {
        match self {
            Capability::Add => "'+'", Capability::Arith => "arithmetic",
            Capability::Modulo => "'%'", Capability::Ord => "ordering comparison",
            Capability::Eq => "equality comparison", Capability::Logic => "'&&' / '||'",
        }
    }
    pub(super) fn supports(self, ty: Type) -> bool {
        match self {
            Capability::Add => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64) | Type::String | Type::StrView),
            Capability::Arith => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64)),
            Capability::Modulo => matches!(ty, Type::Int(IntTy::I64)),
            Capability::Ord => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64)),
            Capability::Eq => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64) | Type::Bool | Type::String | Type::StrView),
            Capability::Logic => matches!(ty, Type::Bool),
        }
    }
    pub(super) fn supported_types(self) -> &'static str {
        match self {
            Capability::Add => "i64, f64, string",
            Capability::Arith => "i64, f64",
            Capability::Modulo => "i64",
            Capability::Ord => "i64, f64",
            Capability::Eq => "i64, f64, bool, string",
            Capability::Logic => "bool",
        }
    }
}

pub(super) static AUDIT_EOF: Kind = Kind::Eof;
// Borrow instead of cloning: the audit walks every token of a declaration, and
// cloning `Kind::Ident(String)` on each visit would add a heap allocation per
// identifier for a check that must stay cheap on the front-end path.
#[derive(Debug, Clone)]
pub(super) struct GenericFn { pub(super) name: String, pub(super) bindings: Option<Rc<[ae_syntax::declaration::TypedName]>>, pub(super) returns: Option<std::ops::Range<usize>>, pub(super) params: Vec<String>, pub(super) bounds: Vec<Vec<Bound>>, pub(super) trait_bounds: Vec<Vec<usize>>, pub(super) start: usize, pub(super) tokens: Rc<Vec<Token>>, pub(super) source: Rc<str>, pub(super) file: String, pub(super) public: bool}
// An instantiated generic function: its id, parameter types and return type.
pub(super) type Instance = (usize, Vec<Type>, Type);
// Instantiated generic enums, structs and functions, keyed by declaration and
// arguments (ADR-21, ADR-30, ADR-31). `next_fn_id` is the one id space shared
// by ordinary and instantiated functions, so C names never collide.
#[derive(Default, Clone)]
pub(super) struct Generics { pub(super) defs: Vec<GenericEnum>, pub(super) names: HashMap<String, usize>, pub(super) done: HashMap<String, usize>, pub(super) struct_defs: Vec<GenericStruct>, pub(super) struct_names: HashMap<String, usize>, pub(super) struct_done: HashMap<String, usize>, pub(super) struct_origin: HashMap<usize, (usize, Vec<Type>)>, pub(super) enum_origin: HashMap<usize, (usize, Vec<Type>)>, pub(super) fn_defs: Vec<GenericFn>, pub(super) fn_names: HashMap<String, usize>, pub(super) fn_done: HashMap<String, Instance>, pub(super) fn_in_progress: std::collections::HashSet<String>, pub(super) next_fn_id: usize, pub(super) traits: Vec<TraitDef>, pub(super) trait_names: HashMap<String, usize>, pub(super) impls: std::collections::HashSet<(usize, String)>, pub(super) inherent: HashMap<String, MethodDef>, pub(super) generic_impls: HashMap<String, GenericImplDef>, pub(super) generic_impl_done: HashMap<String, Instance>, pub(super) impl_in_progress: std::collections::HashSet<String>, pub(super) closures: Vec<ClosureDef>, pub(super) closure_envs: HashMap<usize, ClosureEnvInfo>, pub(super) impl_fns: HashMap<usize, ImplFnInfo>, pub(super) threads: Vec<Type>, pub(super) nested_shapes: Vec<NestedShape>, pub(super) instantiation_trace: Vec<(&'static str, String, String)>}
#[derive(Debug, Clone)]
pub(super) enum CompiledPattern {
    Wildcard,
    Binding,
    Variant {
        eid: usize,
        variant: usize,
        fields: Vec<(usize, Type, CompiledPattern)>,
    },
}
pub(super) type MatchPath = Vec<(usize, usize)>;
pub(super) type MatchBinding = (usize, Type, MatchPath);
#[derive(Debug, Clone)]
pub(super) struct MatchArm {
    pub(super) pattern: CompiledPattern,
    pub(super) bindings: Vec<MatchBinding>,
    pub(super) body: Vec<Statement>,
}

// A function signature as seen by importers. `file` and `public` let a call
// site reject a name that exists but was not exported (ADR-18).
#[derive(Debug, Clone)]
pub(super) struct Signature { pub(super) id: usize, pub(super) params: Vec<Type>, pub(super) ret: Type, pub(super) file: String, pub(super) public: bool, pub(super) extern_c: bool}

// The type an inherent impl block targets (ADR-0186). Both forms resolve
// methods through the same (type, method) name space, and `Self` inside the
// block stands for exactly this type. Enum receivers are by value only.
#[derive(Debug, Clone, Copy)]
pub(super) enum ImplTarget { Struct(usize), Enum(usize) }
pub(super) fn sid_of(target: &ImplTarget) -> usize {
    match target { ImplTarget::Struct(sid) => *sid, ImplTarget::Enum(_) => unreachable!("enum receivers are by value only") }
}

// A method declared inside a generic impl block (ADR-0187). Only the shape
// the call site needs is stored: the name, how the receiver was spelled, and
// where the signature starts. The signature and body are parsed once per
// (method, argument list) pair with the impl's parameters substituted —
// exactly how a generic function instantiates — so signatures may use the
// parameters anywhere a type can appear.
#[derive(Debug, Clone)]
pub(super) struct GenericImplMethod { pub(super) name: String, pub(super) receiver: Option<ReceiverKind>, pub(super) body_start: usize, pub(super) tokens: Rc<Vec<Token>>, pub(super) source: Rc<str>}
// How a generic impl method receives its receiver; the receiver's concrete
// type is built from the instantiation, never spelled in the signature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReceiverKind { ByValue, Shared, Mutable }
// One generic impl block: `impl Pair[K, V] { ... }`. Coherence keeps it in
// the file that declares the struct, one per generic struct.
#[derive(Debug, Clone)]
pub(super) struct GenericImplDef { pub(super) params: Vec<String>, pub(super) methods: Vec<GenericImplMethod>, pub(super) file: String}

// A closure literal's contract (ADR-0188). The generated function takes the
// captured variables as hidden leading parameters, then the visible ones:
// a value capture moves its outer variable at each call (the callee owns the
// copy), a borrow capture forwards a read-only borrow of storage that stays
// with the enclosing scope. A closure value itself has no storage — it is a
// name for the function id — so it cannot be stored, returned, or moved.
#[derive(Debug, Clone)]
pub(super) struct ClosureEnvInfo {
    pub(super) env_sid: usize,
    pub(super) wrapper_fn_id: usize,
    pub(super) kind: CallableKind,
    pub(super) sig: usize,
}

#[derive(Debug, Clone)]
pub(super) struct ImplFnInfo {
    pub(super) env_sid: usize,
    pub(super) wrapper_fn_id: usize,
    pub(super) kind: CallableKind,
    pub(super) sig: usize,
}

#[derive(Debug, Clone)]
pub(super) struct ClosureDef {
    pub(super) fn_id: usize,
    pub(super) params: Vec<Type>,
    pub(super) ret: Type,
    pub(super) value_captures: Vec<(usize, Type)>,
    pub(super) borrow_captures: Vec<(usize, Type)>,
    pub(super) mut_captures: Vec<(usize, Type)>,
    pub(super) kind: CallableKind,
    pub(super) env: Option<ClosureEnvInfo>,
    pub(super) file: String,
}

// One entry of an inherent `impl` block. `receiver` records the type the first
// parameter was bound to — the struct by value for `self`, a read-only borrow
// for `&self` — and `None` marks an associated function. The call form follows
// from it: a method is reached through a value, an associated function through
// the type name, and a borrowed receiver is auto-borrowed at the call site.
#[derive(Debug, Clone)]
pub(super) struct MethodDef { pub(super) signature: Signature, pub(super) receiver: Option<Type>}

pub(super) type SharedFunctions = HashMap<String, Signature>;

// The kind of a persistent borrow the parser registers. A **View** borrow
// hangs off a view binding (`slice_view`/`tokenize`) whose NLL region dies
// after the view's last use, so a write conflict on it can be deferred to
// the graph's adjudication. A **Container** borrow is the whole-statement
// shape — a for's container, a match's subject, a strvec element read, a
// closure capture — whose region runs to the scope's end and whose
// rejections stay with the parser.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum BorrowKind { View, Container }

/// A source-spelled type argument of a generic instance, kept for the
/// stateless field walk: a value type, or a nested generic struct instance
/// (`Pair[string, Pair[string, string]]`). No layout is instantiated here.
#[derive(Clone, Debug)]
pub(super) enum ShapeArg { Value(Type), StructInstance { gid: usize, args: Vec<ShapeArg> } }

#[derive(Default)]
pub(super) struct ResolvedExpressions {
    pub(super) local_bindings: HashMap<usize, std::ops::Range<usize>>,
    pub(super) direct_calls: HashSet<usize>,
    pub(super) unresolved_calls: HashSet<usize>,
    /// Calls whose spelling no declaration answers (not a function, generic
    /// function, trait method or reserved builtin). The scan admits them so
    /// the lowering can report the typed route's `unknown function 'name'`
    /// (E0207) at the callee, before any argument or return-type question.
    pub(super) unknown_calls: HashSet<usize>,
    pub(super) specialization_arguments: HashMap<usize, std::sync::Arc<[std::ops::Range<usize>]>>,
    pub(super) specialized_call_arguments: HashMap<usize, Rc<[ae_syntax::expression::Expression]>>,
    pub(super) specialized_struct_fields: HashMap<usize, (usize, Rc<[ae_syntax::expression::FieldInitializer]>)>,
    pub(super) struct_constructors: HashSet<usize>,
    pub(super) enum_variants: HashSet<usize>,
    pub(super) pointer_cast_targets: HashMap<usize, bool>,
    pub(super) closure_headers: HashMap<usize, std::sync::Arc<ae_syntax::expression::Expression>>,
    pub(super) values: HashMap<usize, Rc<ae_syntax::expression::Expression>>,
    pub(super) pointer_store_names: HashMap<usize, String>,
    pub(super) match_patterns: HashMap<usize, ae_syntax::pattern::Pattern>,
    pub(super) scalar_bodies: HashMap<usize, std::sync::Arc<[ae_syntax::statement::Statement]>>,
    pub(super) scalar_definitions: HashMap<usize, ae_resolve::DefId>,
    pub(super) scalar_reads: HashMap<usize, ae_resolve::DefId>,
    pub(super) scalar_pointer_receivers: HashSet<usize>,
    pub(super) scalar_address_casts: HashSet<usize>,
    pub(super) vector_definitions: HashSet<ae_resolve::DefId>,
    pub(super) owned_vectors: HashSet<ae_resolve::DefId>,
    /// A local bound from a generic struct literal or constructor, kept as
    /// its template and source-spelled type arguments: the field walk types
    /// one field's payload from them without instantiating a layout
    /// (stateless, so the index does not depend on parse order).
    pub(super) generic_struct_bindings: HashMap<ae_resolve::DefId, (usize, Vec<ShapeArg>)>,
    pub(super) owned_text_bindings: HashSet<ae_resolve::DefId>,
    pub(super) enum_bindings: HashSet<ae_resolve::DefId>,
    pub(super) enum_constructors: HashSet<usize>,
    pub(super) token_cursor_definitions: HashSet<ae_resolve::DefId>,
    pub(super) scalar_expression_types: HashMap<std::ops::Range<usize>, ae_resolve::resolve::ExpressionType>,
    pub(super) scalar_writes: HashMap<usize, ae_resolve::DefId>,
    /// Reads of an owned string through a closure capture slot.
    pub(super) closure_capture_reads: HashSet<usize>,
    pub(super) array_definitions: HashSet<ae_resolve::DefId>,
    // A `&[T]` slice parameter (ADR-0236): a view, so a bare name is not a
    // value, but it may be forwarded to a slice parameter by name.
    pub(super) slice_definitions: HashSet<ae_resolve::DefId>,
    pub(super) struct_definitions: HashSet<ae_resolve::DefId>,
    /// The struct name each struct-typed local or parameter spells, resolved
    /// through the registry: a `Named` spelling reaches this module's def
    /// table, while an imported type (`Unknown`) names the struct directly.
    pub(super) struct_definition_names: HashMap<ae_resolve::DefId, String>,
    /// Struct-typed bindings that hold the struct by value (spelled `Named`,
    /// not borrowed). `return binding;` moves one out of the body.
    pub(super) owned_struct_bindings: HashSet<ae_resolve::DefId>,
    /// Locals bound to a struct *borrow* (`r: &Rect`): a value-position read
    /// is the typed route's "cannot store a borrowed struct in a variable"
    /// error, so the scan admits the read for the binding arm to answer.
    pub(super) struct_borrow_reads: HashSet<ae_resolve::DefId>,
    /// Statement-level errors the shared module parse recovered from, keyed
    /// by the body's opening brace (the same key a collected body uses). The
    /// deny switch reports the shared diagnostic for that body; the default
    /// route still falls back to the typed parser, whose message matches.
    pub(super) shared_body_errors: HashMap<usize, ae_span::Diagnostic>,
    pub(super) struct_field_reads: HashSet<usize>,
    pub(super) struct_field_chains: HashSet<usize>,
    /// String-typed field reads: a view, never a move. Lowered in concat
    /// operands, print arguments, and call arguments (a builtin or a
    /// `&string` parameter only borrows it).
    pub(super) struct_field_views: HashSet<usize>,
    /// Field reads of a copy-semantics handle (`atomic`/`shared`/`mutex`):
    /// admissible where a handle is consumed (`cell_load(t.cancelled)`).
    pub(super) struct_field_handles: HashSet<usize>,
    /// Field store targets on a mutable struct receiver (`r.n = v`): the
    /// base is a `&mut` view, so the write joins the body route exactly as
    /// an impl method's `self.n = v` does.
    pub(super) struct_field_writes: HashSet<usize>,
    pub(super) drop_free_constructions: HashSet<usize>,
    /// Constructions of a file-local struct that declares `fn drop(&mut
    /// self)` and whose fields are all plain: the generated `ae_tN_release`
    /// calls the user's drop (then clears the handle), so the body route owns
    /// the value exactly as the typed route does.
    pub(super) drop_constructions: HashSet<usize>,
    /// Constructions of a file-local struct whose fields are scalar or
    /// `string`: the literal itself is pure, and every owned field value
    /// moves into it (the generated `ae_tN_release` releases them later).
    pub(super) owned_constructions: HashSet<usize>,
    /// Locals that own a string by value: a `string` parameter or a binding
    /// initialized from a text literal. A construction may move one into an
    /// owned field.
    pub(super) owned_string_bindings: HashSet<ae_resolve::DefId>,
    /// Local bindings and parameters whose spelling is a map (`Composite`
    /// family "map"): map builtins and `m[key] = v` stores borrow them.
    pub(super) map_definitions: HashSet<ae_resolve::DefId>,
    /// Locals whose spelling is `fn(T, …) -> R`: a call through the value
    /// lowers as `Expr::FnCall` on the binding's slot.
    pub(super) fn_value_bindings: HashSet<ae_resolve::DefId>,
    /// Bindings initialized by a closure literal: a call on such a name is a
    /// closure call (captures read at the call site), not a plain function.
    pub(super) closure_bindings: HashSet<ae_resolve::DefId>,
    /// Bindings initialized by an explicit generic call (`let x = f[T](..)`) or
    /// a method call (`let x = r.shifted(..)`): the concrete return type exists
    /// only at lowering time, so field and method use of such a local is
    /// admitted permissively there.
    pub(super) generic_call_bindings: HashSet<ae_resolve::DefId>,
    /// Call sites whose callee is a local binding (a function value): the
    /// callee offset names the def.
    pub(super) call_definitions: HashMap<usize, ae_resolve::DefId>,
    /// Stores of an owned value into a `string` field through a `&mut`
    /// receiver (`p.buf = ...`): the codegen releases the old value first
    /// and consumes the right-hand side.
    pub(super) owned_field_writes: HashSet<usize>,
}

