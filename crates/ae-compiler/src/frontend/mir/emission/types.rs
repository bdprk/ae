//! The MIR effect vocabulary: values, temporary expressions, call
//! arguments, aggregate fields, and the statement effects the C backend
//! renders. Split out of `mod.rs` to keep that module within its budget.

use crate::frontend::{Kind, Type};
use std::rc::Rc;

type Slots = Vec<(usize, Type)>;

/// A scalar value carried by a `Declare`/`Assign` effect: self-contained, so
/// the C emitter writes it without consulting the statement.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum MirValue {
    Int(i64),
    Bool(bool),
    Char(char),
    Float(f64),
    Local(usize, Type),
    // A value computed by an earlier `Step` in the same statement.
    Temp(usize, Type),
}

// One temporary computation inside a statement's effect chain. `Copy` needs
// no C temporary; the others write one in source evaluation order.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum TempExpr {
    Copy(MirValue),
    FieldRead { ty: Type, root: usize, base_ty: Type, path: Vec<(String, Type)> },
    Binary { ty: Type, lhs: MirValue, op: Kind, rhs: MirValue, line: usize, col: usize },
    Call { ty: Type, callee: CallCallee, args: Vec<CallArg>, view_releases: Vec<usize> },
    Negate { ty: Type, value: MirValue, line: usize, col: usize },
    // `to_string(x)` / `to_string(bool)` / float-to-string: an owned string
    // temporary rendered with the tree emitter's per-type helper.
    ToString { from: Type, value: MirValue, line: usize, col: usize },
    // A scalar conversion (`i as f64`, `x as i64`, ...): the checked helpers
    // trap at the cast expression's span, like the tree emitter.
    ScalarCast { from: Type, to: Type, value: MirValue, line: usize, col: usize },
    Not { value: MirValue },
    // `trim(s)`: an owned string temporary. `src` is a local or an earlier
    // step's alias; `probe_line`/`base_view` decide the moved-string probe.
    Trim { src: usize, base_view: bool, probe_line: usize, probe_col: usize, line: usize, col: usize },
    // A two-operand string builtin (`find`/`split`/`contains`/`starts_with`/
    // `ends_with`): materialise a literal operand as an owned temporary (dropped
    // after the call), borrow a view or a field, and probe an owned local.
    StrBuiltin {
        kind: StrBuiltinKind,
        ty: Type,
        hay: StrReadOperand,
        needle: StrReadOperand,
        line: usize,
        col: usize,
    },
    Length { src: usize, base_ty: Type, probe_line: usize, probe_col: usize, line: usize, col: usize },
    // `len` of a string an earlier step already aliased (`len(p.s)`, or a
    // call temporary): measure the alias text inline, with no moved probe.
    AliasLength { src: usize, line: usize, col: usize },
    // `bytes(s)` with `base_view` set when the base is a `&string` view (no
    // moved-string probe) rather than an owned `string` local.
    Bytes { src: usize, elem: usize, base_view: bool, probe_line: usize, probe_col: usize, line: usize, col: usize },
    // `bytes(x)` where `x` is a field view (or a call result) an earlier
    // step aliased: measure the alias text inline, no probe.
    BytesAlias { src: usize, elem: usize, line: usize, col: usize },
    // `AE_VIEW(v{src})` with the moved-string probe; no C temporary.
    StringView { src: usize, probe_line: usize, probe_col: usize },
    // A `&string` view of a string field the source already aliased into a
    // temporary: `AE_VIEW(<member>)`, no probe and no release.
    StringViewAlias { src: usize },
    // A `&string` view of an owned temporary (a call result, a slice): the
    // call borrows it and releases it after the call (`view_releases`).
    StringViewOwned { src: usize },
    // A `&string` view of a string literal: materialise an `ae_string` buffer
    // and borrow it; the enclosing call releases it after (`view_releases`).
    StringViewLit { text: Rc<str>, line: usize, col: usize },
    // An empty vector literal (`vec[]`): the tree emitter writes a fresh
    // family `_new` temporary before the aggregate that holds it.
    EmptyVec { ty: Type, elem_ty: Type, line: usize, col: usize },
    // `parse_int(s)`: an owned IntResult temporary. A literal operand is
    // materialised and released after the call.
    ParseInt { operand: StrReadOperand, ty: Type, line: usize, col: usize },
    // `a == b` on strings (`str_eq`): borrow both operands, release an owned
    // literal/temporary after the comparison. Only the non-negated form (the
    // intrinsic carries no negation; `!=` lowers via a surrounding `not`).
    StrEq { lhs: StrReadOperand, rhs: StrReadOperand, negated: bool },
    // A zero-argument system call returning i64 (`now_ms`, `now_s`): the tree
    // emitter writes `int64_t t = <c_name>();`.
    ZeroCall { c_name: &'static str, ty: Type },
    // A generic vector element read: probe the moved vector at the read's
    // span, then fetch the element through the family accessor.
    VecIndex { src: usize, recv_ty: Type, index: MirValue, line: usize, col: usize },
    // A string-vector element read: probe, then the borrowed
    // `AE_VIEW((*ae_strvec_get(...)))` alias the tree emitter writes inline.
    StrVecIndex { src: usize, recv_ty: Type, index: MirValue, line: usize, col: usize },
    // A string field read used as a concatenation operand: no C statement is
    // written; the alias text is the owner's field lvalue, and the
    // concatenation copies it through `ae_str_copy_view`.
    FieldViewAlias { root: usize, base_ty: Type, path: Vec<(String, Type)> },
    // A string field of a struct an earlier step produced (`xs[i].name`):
    // alias `{elem}.{field}` with no C statement of its own.
    TempFieldAlias { src: usize, path: Vec<(String, Type)> },
    // A struct literal built as a value (a call argument, `take(O { n: 1 })`):
    // writes the aggregate into a C temporary and activates the layout.
    Aggregate { ty: Type, sid: usize, fields: Vec<FieldValue> },
    // An enum literal built as a value (`take(E::A)`): writes the tag and the
    // payload into a C temporary; an enum has no activation preamble.
    Variant { ty: Type, eid: usize, vidx: usize, fields: Vec<FieldValue> },
    StringSlice {
        src: usize,
        // A `&string` base slices through its view with no moved probe.
        base_view: bool,
        probe_line: usize,
        probe_col: usize,
        start: MirValue,
        end: MirValue,
        line: usize,
        col: usize,
    },
    // `slice(alias, start, end)` where the base is a string a step aliased (a
    // field view): slice the alias inline with no moved probe.
    StringSliceAlias { src: usize, start: MirValue, end: MirValue, line: usize, col: usize },
    // A string concatenation as a value-producing step (a concatenation fed to
    // a view, an aggregate field, etc.). The result temporary is reserved before
    // the operand snapshots, matching the tree emitter.
    StrConcat { lhs: StrOperand, rhs: StrOperand, line: usize, col: usize },
    // `"k" + to_string(i)` / `to_string(i) + "k"`: format the integer into a
    // stack buffer named after the result temporary, matching the tree emitter.
    StrCatLitBuf { lit: Rc<str>, lit_left: bool, value: MirValue, from: Type, line: usize, col: usize },
}

/// Which callee a `Call` effect invokes: a named function (`ae_fn_*` or an
/// extern C name) or a closure value held in a local.
/// One call argument as the C emitter spells it: a rendered value (scalar
/// literal/local/temporary, forwarded borrow local, or a view temporary), an
/// address/decayed borrow of a slot, or a function pointer.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum CallArg {
    Value(MirValue),
    Borrow { slot: usize, take_address: bool },
    FnPtr(usize),
    // An owned string local moved into the call: probe the variable
    // occurrence, snapshot it as the argument, forfeit it after the call.
    MovedString { id: usize, probe_line: usize, probe_col: usize },
    // An owned struct/enum/vector/map local moved into the call: containers
    // probe their moved sentinel at the variable occurrence, then the
    // snapshot temporary becomes the argument and the slot is forfeited.
    MovedOwned { id: usize, ty: Type, probe_line: usize, probe_col: usize },
    // A string literal argument: materialise its owned buffer as the
    // argument (the callee owns and releases it).
    Str(Rc<str>, usize, usize),
    // A borrowed string-view local forwarded to a `&string` parameter:
    // `AE_VIEW(v{slot})`.
    View(usize),
}

/// One string-concatenation operand: a literal, a borrowed string view
/// (copied through `ae_str_copy_view`), or an owned string local that is
/// probed, snapshotted and forfeited after the concatenation.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum StrOperand {
    Lit(Rc<str>),
    View(usize),
    Owned { id: usize, probe_line: usize, probe_col: usize },
    // A string field read (`p.name + "x"`): the field is borrowed, so the
    // operand is a view of the owner's bytes (copied, never moved).
    FieldView { root: usize, base_ty: Type, path: Vec<(String, Type)> },
    // A concatenation operand read from an earlier chain step that aliased a
    // borrowed string (a field view). The alias text lives in the emitter's
    // temporary map; the concatenation copies it.
    TempView(usize),
    // An owned temporary an earlier step produced (a call result or a slice):
    // `ae_str_cat` consumes it, so the operand is handed over as-is with no
    // copy and no forfeit, like the tree emitter's `owned_part`.
    TempOwned(usize),
}

/// One operand of a two-operand string builtin, read without moving.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum StrReadOperand {
    // A string literal: materialise `ae_str_from` as an owned temporary and
    // release it after the builtin call.
    Lit(Rc<str>, usize, usize),
    // A borrowed `&string` view: `v{slot}`.
    View(usize),
    // An owned `string` local read by borrow: probe the moved sentinel at the
    // variable occurrence, then use `v{id}`.
    Owned { id: usize, probe_line: usize, probe_col: usize },
    // A string field the source already aliased into a temporary: the carrier
    // is the owner's member lvalue, borrowed with no probe.
    TempView(usize),
    // A direct string field place: the owner's member lvalue.
    FieldView { root: usize, base_ty: Type, path: Vec<(String, Type)> },
    // An owned temporary an earlier step produced (a concatenation, a call
    // result, a slice): the buffer is released after the consumer.
    TempOwned(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::frontend) enum StrBuiltinKind {
    Find,
    Split,
    Contains,
    StartsWith,
    EndsWith,
}

/// One vector literal element: a scalar literal/local or a string literal
/// (which materialises its own `ae_string` temporary before the push).
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum VecElem {
    Value(MirValue),
    Str(Rc<str>, usize, usize),
}

/// One aggregate initializer field: a unit slot (written as `0`), a scalar
/// literal/local, or a string literal that materialises its own temp.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum FieldValue {
    Unit,
    Value(MirValue),
    Str(Rc<str>, usize, usize),
    // An owned string local moved into the aggregate: probe the variable
    // occurrence, snapshot it as the field value, forfeit it after the
    // aggregate is built.
    MovedString { id: usize, probe_line: usize, probe_col: usize },
    // A computed field (call result, scalar field read, nested aggregate):
    // the chain writes its temporary before the aggregate, in source order.
    Temp(TempExpr),
}

#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum CallCallee {
    Function(usize),
    Closure(usize),
}

/// Condition of an `assert` effect: a folded literal or a bool local.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum AssertCond {
    Bool(bool),
    Local(usize),
    Temp(usize),
}

#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum MirStmt {
    Releases(Slots),
    PrintInt(i64),
    PrintBool(bool),
    PrintChar(char),
    PrintText(Rc<str>),
    PrintScalar { ty: Type, value: MirValue },
    // A string/string-view print: ae_strview t = AE_VIEW(<view>); ae_print_view(t),
    // releasing an owned literal or temporary buffer afterwards.
    PrintStr { operand: StrReadOperand },
    Declare { id: usize, ty: Type, value: MirValue },
    Assign { id: usize, value: MirValue },
    DeclareStr { id: usize, text: Rc<str>, line: usize, col: usize },
    AssignStr { id: usize, text: Rc<str>, line: usize, col: usize, release_old: bool },
    Assert { value: AssertCond, line: usize, col: usize },
    PushScalar { id: usize, elem_ty: Type, value: MirValue, line: usize, col: usize },
    PushStr { id: usize, text: Rc<str>, text_line: usize, text_col: usize, line: usize, col: usize },
    // `push(sv, s)` moving an owned string local: probe the source, snapshot
    // it, push, then forfeit the source slot.
    PushStrMove { id: usize, src: usize, probe_line: usize, probe_col: usize, line: usize, col: usize },
    // The moved-vector guard a string-vector push emits before it evaluates
    // its value (the tree emitter writes the guard first, then the value).
    PushStrGuard { id: usize, line: usize, col: usize },
    // A push of an owned struct element (a call result, or an owned local that
    // is snapshotted then forfeited), matching the tree emitter's
    // `emit_expr(value, moving)` + snapshot + gvec_push.
    PushGvecGuard { id: usize, line: usize, col: usize },
    // `push(obj.field, value)` into a struct's vector field: guard on the
    // field's data, then the family push. Scalar values snapshot a temp;
    // string literals materialise; an owned string local is snapshotted and
    // forfeited; a borrowed view is copied.
    PushFieldScalar { id: usize, path: Vec<(String, Type)>, base_ty: Type, elem_ty: Type, value: MirValue, line: usize, col: usize },
    PushFieldStr { id: usize, path: Vec<(String, Type)>, base_ty: Type, text: Rc<str>, text_line: usize, text_col: usize, line: usize, col: usize },
    PushFieldStrMove { id: usize, path: Vec<(String, Type)>, base_ty: Type, src: usize, probe_line: usize, probe_col: usize, line: usize, col: usize },
    PushFieldStrView { id: usize, path: Vec<(String, Type)>, base_ty: Type, src: usize, line: usize, col: usize },
    PushGvecOwned { id: usize, elem_ty: Type, value: MirValue, line: usize, col: usize },
    // A fully-computed owned string temporary pushed into a string vector:
    // the tree emitter hands the temporary straight to `ae_strvec_push`.
    PushStrTemp { id: usize, value: MirValue, line: usize, col: usize },
    VecPop { id: usize, elem_ty: Type, line: usize, col: usize },
    BindPayload { id: usize, subject: usize, path: Vec<(usize, usize)>, ty: Type },
    FieldStoreScalar { id: usize, path: Vec<(String, Type)>, base_ty: Type, fty: Type, value: MirValue },
    // `s.name = "text"`: the literal materialises its own temporary, the old
    // field value is released, then the snapshot is stored.
    FieldStoreStr { id: usize, path: Vec<(String, Type)>, base_ty: Type, text: Rc<str>, line: usize, col: usize },
    // `s.name = local` moving an owned string local into the field: probe the
    // source occurrence, take the moved snapshot, snapshot again for the store,
    // release the old field value, store, then forfeit the source slot.
    FieldStoreMovedString { id: usize, path: Vec<(String, Type)>, base_ty: Type, src: usize, probe_line: usize, probe_col: usize },
    // A scalar field written with a computed scalar expression (call, binary,
    // negation, ...): the expression materialises a temporary before the
    // snapshot store.
    FieldStoreExpr { id: usize, path: Vec<(String, Type)>, base_ty: Type, fty: Type, expr: TempExpr },
    // A store of a computed owned string temporary (a slice, a call result)
    // into a string field: snapshot, release the old field, assign.
    FieldStoreStrTemp { id: usize, path: Vec<(String, Type)>, base_ty: Type, value: MirValue },
    FieldRead { id: usize, declare: bool, ty: Type, root: usize, base_ty: Type, path: Vec<(String, Type)> },
    Binary { id: usize, declare: bool, ty: Type, lhs: MirValue, op: Kind, rhs: MirValue, line: usize, col: usize },
    Call { id: usize, declare: bool, ty: Type, callee: CallCallee, args: Vec<CallArg>, view_releases: Vec<usize> },
    // A call whose result is discarded (a unit-returning call written as a
    // statement): the tree emitter writes a bare `callee(args);`.
    CallUnit { callee: CallCallee, args: Vec<CallArg>, view_releases: Vec<usize> },
    StructLit { id: usize, declare: bool, release_old: bool, ty: Type, sid: usize, fields: Vec<FieldValue> },
    StrConcat {
        id: usize,
        declare: bool,
        release_old: bool,
        lhs: StrOperand,
        rhs: StrOperand,
        // When an operand is an owned temporary produced by an earlier step,
        // a preceding `ReserveTemp` step holds the result's C name so the
        // result is numbered before those steps, matching the tree emitter.
        result_id: Option<usize>,
        // Owned source forfeited after the concat and before an overwrite
        // release, matching the tree emitter's snapshot-then-forfeit order.
        forfeit: Option<usize>,
        line: usize,
        col: usize,
    },
    VecLit {
        id: usize,
        declare: bool,
        release_old: bool,
        ty: Type,
        elem_ty: Type,
        line: usize,
        col: usize,
        elements: Vec<VecElem>,
    },
    EnumLit {
        id: usize,
        declare: bool,
        release_old: bool,
        ty: Type,
        eid: usize,
        vidx: usize,
        fields: Vec<FieldValue>,
    },
    Negate { id: usize, declare: bool, ty: Type, value: MirValue, line: usize, col: usize },
    Length { id: usize, declare: bool, src: usize, base_ty: Type, probe_line: usize, probe_col: usize, line: usize, col: usize },
    // `len(obj.field)` over a vector/map field: the tree emitter inlines the
    // owner member into the family `_len` call with no probe and no temporary.
    FieldLength { id: usize, declare: bool, leaf_ty: Type, root: usize, base_ty: Type, path: Vec<(String, Type)>, line: usize, col: usize },
    Bytes { id: usize, declare: bool, release_old: bool, src: usize, elem: usize, base_view: bool, probe_line: usize, probe_col: usize, line: usize, col: usize },
    StringSlice {
        id: usize,
        declare: bool,
        release_old: bool,
        src: usize,
        base_view: bool,
        probe_line: usize,
        probe_col: usize,
        start: MirValue,
        end: MirValue,
        line: usize,
        col: usize,
    },
    // `slice(s, start, len(s))` over an owned string local: the tree emitter
    // probes the slice base, then the len base, computes the length, then slices.
    // `obj.field[i]`: read an element of a struct's vector field. The tree
    // emitter guards the field's data, optionally materialises a field-index
    // read, then `ae_gvec_at(&(member), idx, line, col)`. A string element is a
    // view.
    FieldIndexRead {
        id: usize,
        declare: bool,
        ty: Type,
        root: usize,
        base_ty: Type,
        path: Vec<(String, Type)>,
        elem_ty: Type,
        index: MirValue,
        index_field: Option<(usize, Type, Vec<(String, Type)>)>,
        line: usize,
        col: usize,
    },
    StringSliceLen {
        id: usize,
        declare: bool,
        release_old: bool,
        src: usize,
        slice_probe_line: usize,
        slice_probe_col: usize,
        len_probe_line: usize,
        len_probe_col: usize,
        start: MirValue,
        len_line: usize,
        len_col: usize,
        slice_line: usize,
        slice_col: usize,
    },
    // A temporary computation feeding the statement's final effect.
    Step { temp: usize, ty: Type, expr: TempExpr },
    // Reserves the next C temporary number under a MIR temp id without
    // emitting a statement; a following effect reads the name from `temps`.
    ReserveTemp { temp: usize },
    // Probe and snapshot an owned string local before a later computed
    // operand, matching the tree emitter's left-to-right concat order.
    SnapshotOwnedStr { temp: usize, src: usize, probe_line: usize, probe_col: usize },
    // `"k" + to_string(i)` stored into a local: same stack-buffer helper as
    // the tree emitter, then declare or overwrite the destination.
    StrCatLitBuf {
        id: usize,
        declare: bool,
        release_old: bool,
        lit: Rc<str>,
        lit_left: bool,
        value: MirValue,
        from: Type,
        line: usize,
        col: usize,
    },
    // A chain of `Step`s followed by the statement's final effect.
    Seq(Vec<MirStmt>),
    ResetTokens { cursor: usize, iteration: usize },
    AdvanceTokens { cursor: usize, element: usize, advanced: usize },
}

#[derive(Default)]
pub(in crate::frontend) struct BlockEmission {
    // Each offset counts preceding fallback statements. Equal offsets preserve
    // the order of consecutive effects.
    pub(in crate::frontend) effects: Vec<(usize, MirStmt)>,
    pub(in crate::frontend) deferred: Slots,
}
