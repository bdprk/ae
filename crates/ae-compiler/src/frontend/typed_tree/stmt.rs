use crate::frontend::*;

// lowering materializes each arm's payload bindings as these statements at the
// top of the arm's block, so the MIR backend can emit them from the block
// graph. The parser never produces one; the tree form of a match keeps its
// bindings on the `MatchArm`.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct FieldMove {
    pub(in crate::frontend) source: usize,
    /// The field steps from the source binding to the moved leaf, each with
    /// its declared field type. A bare `p.field` has one step; `a.b.c` has
    /// one step per segment.
    pub(in crate::frontend) path: Vec<(String, Type)>,
}

impl FieldMove {
    pub(in crate::frontend) fn field_ty(&self) -> Type {
        self.path
            .last()
            .map(|(_, ty)| *ty)
            .expect("a field move names at least one field")
    }
}

/// A lowered field-move place: the source binding, its declared type, and the
/// field steps to the moved leaf. Kept named so the lowering signature stays
/// readable.
pub(in crate::frontend) type FieldMovePlace = (usize, Type, Vec<(String, Type)>);

// ADR-0250 vector rung: `let dest = source[index]` moves one owned element
// out of a local vector. The vector keeps its length and its other elements;
// only the moved slot is forfeited.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct ElementMove {
    pub(in crate::frontend) source: usize,
    pub(in crate::frontend) source_ty: Type,
    pub(in crate::frontend) index: Box<Expr>,
    pub(in crate::frontend) elem_ty: Type,
    pub(in crate::frontend) line: usize,
    pub(in crate::frontend) column: usize,
}

#[derive(Debug, Default, Clone)]
pub(in crate::frontend) struct PartialElements {
    pub(in crate::frontend) indices: std::collections::HashSet<i64>,
    pub(in crate::frontend) dynamic: bool,
}

#[derive(Debug, Default, Clone)]
pub(in crate::frontend) struct PartialMoves {
    pub(in crate::frontend) roots: std::collections::HashSet<usize>,
    pub(in crate::frontend) fields: HashMap<usize, std::collections::HashSet<String>>,
    pub(in crate::frontend) elements: HashMap<usize, PartialElements>,
}

impl PartialMoves {
    pub(in crate::frontend) fn is_partial(&self, root: usize) -> bool {
        self.roots.contains(&root) || self.elements.contains_key(&root)
    }

    // Whether using `path` (a full field chain from `root`) overlaps a moved
    // place: the same place, a place inside it, or a place that contains it.
    pub(in crate::frontend) fn path_conflicts(&self, root: usize, path: &[(String, Type)]) -> bool {
        let key = Self::field_key(path);
        self.fields.get(&root).is_some_and(|moved| {
            moved.iter().any(|m| {
                m == &key || m.starts_with(&format!("{key}.")) || key.starts_with(&format!("{m}."))
            })
        })
    }

    pub(in crate::frontend) fn field_key(path: &[(String, Type)]) -> String {
        path.iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(".")
    }

    // Whether two field paths rooted at the same variable overlap: the same
    // place, a place inside the other, or the whole binding (an empty path).
    // The assignment rung uses this to reject `a.inner = a.inner` and other
    // source/destination aliases before codegen releases the destination.
    pub(in crate::frontend) fn paths_overlap(
        left: &[(String, Type)],
        right: &[(String, Type)],
    ) -> bool {
        if left.is_empty() || right.is_empty() {
            return true;
        }
        let left = Self::field_key(left);
        let right = Self::field_key(right);
        left == right
            || left.starts_with(&format!("{right}."))
            || right.starts_with(&format!("{left}."))
    }

    pub(in crate::frontend) fn record_path(&mut self, root: usize, path: &[(String, Type)]) {
        self.record(root, Self::field_key(path));
    }

    // Whether this vector has lost at least one element to a move.
    pub(in crate::frontend) fn elements_moved(&self, root: usize) -> bool {
        self.elements.contains_key(&root)
    }

    // A constant index whose element was moved: a later read or move of the
    // same slot is a use after move.
    pub(in crate::frontend) fn element_moved(&self, root: usize, index: i64) -> bool {
        self.elements
            .get(&root)
            .is_some_and(|moved| moved.indices.contains(&index))
    }

    // A move through a non-constant index could have taken any slot, so no
    // later element move or dynamic read can be proven disjoint.
    pub(in crate::frontend) fn dynamic_element_moved(&self, root: usize) -> bool {
        self.elements.get(&root).is_some_and(|moved| moved.dynamic)
    }

    pub(in crate::frontend) fn record(&mut self, root: usize, field: String) {
        self.roots.insert(root);
        self.fields.entry(root).or_default().insert(field);
    }

    pub(in crate::frontend) fn record_element(&mut self, root: usize, index: Option<i64>) {
        let moved = self.elements.entry(root).or_default();
        match index {
            Some(index) => {
                moved.indices.insert(index);
            }
            None => moved.dynamic = true,
        }
    }

    // Reassignment installs a fresh value: every partial move on the old
    // value is gone with it.
    pub(in crate::frontend) fn clear(&mut self, root: usize) {
        self.roots.remove(&root);
        self.fields.remove(&root);
        self.elements.remove(&root);
    }

    pub(in crate::frontend) fn merge(&mut self, other: PartialMoves) {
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
pub(in crate::frontend) enum PropagationTarget {
    Same,
    ErrorContextFromString {
        target_ty: Type,
        target_error: Type,
        struct_id: usize,
        context: String,
    },
    FromFn {
        target_ty: Type,
        target_error: Type,
        source_error: Type,
        fn_id: usize,
    },
}

#[derive(Debug, Clone)]
pub(in crate::frontend) enum Statement {
    Return(Expr, Vec<(usize, Type)>),
    Declare(usize, Expr),
    Array(usize, Vec<Expr>, Type),
    Assign(usize, Expr, bool, usize, usize),
    // ADR-0250 assignment rung: `dest = source.path` moves one owned field
    // out of a local struct into an existing binding. The old destination is
    // released after the moved leaf is copied to a temporary, the leaf is
    // stored into the destination, and the source leaf is forfeited.
    AssignFromField {
        dest: usize,
        value: Expr,
        field_move: FieldMove,
    },
    Store(usize, usize, Expr, Expr, usize, usize, Type),
    Sort(usize, Type, usize, usize),
    Reverse(usize, Type, usize, usize),
    VecSwap(usize, Type, Expr, Expr, usize, usize),
    VecInsert(usize, Expr, Expr, Type, usize, usize),
    VecRemoveAt(usize, Expr, Type, usize, usize),
    StrVecPush(usize, Expr, usize, usize, bool),
    StrVecPop(usize, usize, usize),
    StrVecStore(usize, Expr, Expr, usize, usize, bool),
    GVecPush(usize, Expr, Type, usize, usize),
    GVecPop(usize, Type, usize, usize),
    GVecStore(usize, Expr, Expr, Type, usize, usize),
    SliceStore(usize, Expr, Expr, Type, usize, usize),
    // A field write; the optional `FieldMove` names an owned source field
    // moved into the written field by `dest.path = source.path`.
    FieldStore(
        usize,
        Vec<(String, Type)>,
        Type,
        Expr,
        Type,
        Option<FieldMove>,
    ),
    Print(Printed),
    Assert(Expr, usize, usize),
    If(Expr, Vec<Statement>, Vec<Statement>),
    While(Expr, Vec<Statement>),
    For(usize, usize, Vec<Statement>, usize, usize, usize),
    ForTokens(usize, usize, Vec<Statement>, usize, usize, usize),
    /// Shared borrow of a for-in container, held in `guard` until `LoopRelease`.
    LoopBorrow(usize, Expr, usize, usize),
    /// Ends the for-in container loan held by `guard`.
    LoopRelease(usize),
    ResetTokens(usize, usize),
    AdvanceTokens(usize, usize, usize, usize),
    Match(usize, Type, Vec<MatchArm>),
    BindPayload(usize, usize, Vec<(usize, usize)>, Type),
    TakePropagationPayload(usize, Type, usize, Vec<Type>, Option<(usize, Type)>),
    MapPut(MapPlace, Expr, Expr, usize, usize),
    Propagate(
        Expr,
        Type,
        Vec<Type>,
        Option<(usize, Type)>,
        Vec<(usize, Type)>,
        PropagationTarget,
    ),
    Break,
    Continue(Option<usize>),
    Exit(Expr, Vec<(usize, Type)>),
    Frees(Vec<(usize, Type)>),
    Unsafe(Vec<Statement>),
    PtrStore(usize, Expr, usize, usize),
    AtomicStore(Box<Expr>, Box<Expr>),
    SharedSet(Box<Expr>, Box<Expr>, usize),
    ChanClose(Box<Expr>),
    TaskSpawn(Box<Expr>, Vec<Expr>, Box<Expr>, usize, usize, usize),
    TaskYield,
    ScopeSpawn(Box<Expr>, Vec<Expr>, Box<Expr>, usize, usize, usize),
    PoolSpawn(Box<Expr>, Vec<Expr>, Box<Expr>, usize, usize, usize),
    // P2.4: vector operations on a struct's vector field (`r.cells`).
    // The statement carries the root slot, the field name and the root's
    // declared type (a `&mut` root reads through its pointer), so the
    // codegen can address the field lvalue and the interpreter can
    // mutate the field value in place.
    VecPushField(
        usize,
        Vec<(String, Type)>,
        Type,
        Expr,
        Type,
        bool,
        usize,
        usize,
    ),
    VecPopField(usize, Vec<(String, Type)>, Type, Type, usize, usize),
    VecStoreField(
        usize,
        Vec<(String, Type)>,
        Type,
        Expr,
        Expr,
        Type,
        bool,
        usize,
        usize,
    ),
    VecSortField(usize, Vec<(String, Type)>, Type, Type, bool, usize, usize),
    // ADR-0250: `let dest = source.field` moves one owned field out of a
    // local struct. `FieldMove` names the source place explicitly; the
    // destination owns the bytes and only that field is forfeited.
    DeclareFromField {
        dest: usize,
        value: Expr,
        field_move: FieldMove,
    },
    // ADR-0250 return-position rung: `return source.path` moves one owned
    // field out of a local struct and hands it to the caller. The field is
    // forfeited in place before the scope releases run, so the remaining
    // fields free exactly once.
    ReturnField {
        value: Expr,
        field_move: FieldMove,
        frees: Vec<(usize, Type)>,
    },
    // ADR-0250 vector rung: `let dest = source[index]` moves one owned
    // element out of a local vector. The value is the element read used by
    // display/walks; `ElementMove` carries the place the codegen forfeits.
    DeclareFromElement {
        dest: usize,
        value: Expr,
        element_move: ElementMove,
    },
}
#[derive(Debug, Clone)]
pub(in crate::frontend) struct Function {
    pub(in crate::frontend) id: usize,
    pub(in crate::frontend) params: Vec<(usize, Type)>,
    pub(in crate::frontend) body: Vec<Statement>,
    pub(in crate::frontend) is_main: bool,
    pub(in crate::frontend) returns: Type,
    /// Source names for binding slots, kept so borrowck diagnostics can
    /// name the user's variable after the parser tables are gone.
    pub(in crate::frontend) slot_names: HashMap<usize, String>,
    /// Byte ranges of binding names, kept so JSON diagnostics can point at
    /// `binding declared here` after the parser tables are gone.
    pub(in crate::frontend) binding_ranges: HashMap<usize, std::ops::Range<usize>>,
    pub(in crate::frontend) source_file: String,
}
pub(in crate::frontend) fn returns(stmts: &[Statement]) -> bool {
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
        Statement::Match(_, _, arms) => {
            !arms.is_empty() && arms.iter().all(|arm| returns(&arm.body))
        }
        _ => false,
    })
}
#[derive(Debug, Clone)]
pub(in crate::frontend) struct StructDef {
    pub(in crate::frontend) name: String,
    pub(in crate::frontend) fields: Vec<(String, Type)>,
    pub(in crate::frontend) file: String,
    pub(in crate::frontend) public: bool,
    pub(in crate::frontend) repr_c: bool,
    pub(in crate::frontend) is_copy: bool,
    pub(in crate::frontend) drop_fn: Option<usize>,
    pub(in crate::frontend) drop_returns_unit: bool,
}

impl StructDef {
    // The C layout of a `#[repr(C)]` struct: each field sits at its natural
    // alignment (C padding rules), the struct's alignment is the maximum
    // field alignment, and the size rounds up to that alignment (trailing
    // padding). A field of owned type cannot appear — the attribute parse
    // rejects it — so scalars and nested `#[repr(C)]` structs cover all
    // shapes. Returns None for a struct without the attribute: its layout
    // is the compiler's choice, not a promise.
    pub(in crate::frontend) fn c_layout(
        &self,
        structs: &[StructDef],
    ) -> Option<(i64, i64, Vec<i64>)> {
        if !self.repr_c {
            return None;
        }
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

    /// The compilation's own natural layout for an ordinary struct, used as
    /// an allocation size (`Box[Node]` needs the number of bytes the C emitter
    /// will actually reserve). Unlike [`c_layout`] this is not a C-ABI
    /// promise: it only has to agree with what this compilation emits, and a
    /// later compiler version may choose a different layout. Scalars, raw
    /// pointers, nested structs, strings, containers, enums and function
    /// values are answered; the constants are the pure runtime's (a legacy
    /// field may be smaller, so the allocation is never short), and a struct
    /// with a drop routine adds the backend's trailing liveness flag. A field
    /// type with no modelled layout returns None.
    pub(in crate::frontend) fn natural_layout(
        &self,
        structs: &[StructDef],
        enums: &[EnumDef],
    ) -> Option<(i64, i64, Vec<i64>)> {
        self.natural_layout_at(structs, enums, 0)
    }

    fn natural_layout_at(
        &self,
        structs: &[StructDef],
        enums: &[EnumDef],
        depth: u32,
    ) -> Option<(i64, i64, Vec<i64>)> {
        if depth > 64 {
            return None;
        }
        let (mut offset, mut max_align) = (0i64, 1i64);
        let mut offsets = Vec::with_capacity(self.fields.len());
        for (_, ty) in &self.fields {
            let (size, align) = natural_ty_layout(*ty, structs, enums, depth + 1)?;
            offset = (offset + align - 1) / align * align;
            offsets.push(offset);
            offset += size;
            max_align = max_align.max(align);
        }
        // Both C backends emit a trailing `bool ae_live` in a struct that has
        // a drop routine (a move-out clears it so the drop is skipped). It is
        // one byte at the end, before the final padding, and part of the
        // allocated size.
        if self.drop_fn.is_some() {
            offset += 1;
        }
        let size = (offset + max_align - 1) / max_align * max_align;
        Some((size, max_align, offsets))
    }
}
// Enum layouts are closed: variants carry a fixed field list, and the first
// version restricts payload fields to i64/bool/string so no enum can contain
// itself and every payload has a trivial release.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct EnumDef {
    pub(in crate::frontend) name: &'static str,
    pub(in crate::frontend) variants: Vec<(String, Vec<Type>)>,
    pub(in crate::frontend) file: String,
    pub(in crate::frontend) public: bool,
    pub(in crate::frontend) pattern: String,
    /// Alternative declaration names a pattern may use for this type. The
    /// preset result families become `Result[payload, string]` instantiations
    /// (P2.4), so `Result::Ok` and the historical family name both match the
    /// same value; user enums carry no aliases.
    pub(in crate::frontend) aliases: Vec<&'static str>,
    pub(in crate::frontend) is_copy: bool,
}

impl EnumDef {
    pub(in crate::frontend) fn c_layout(&self, structs: &[StructDef]) -> (i64, i64) {
        let tag_size = 4i64;
        let tag_align = 4i64;
        let mut max_payload_size = 0i64;
        let mut max_payload_align = 1i64;
        for (_, fields) in &self.variants {
            let (mut v_offset, mut v_max_align) = (0i64, 1i64);
            for ty in fields {
                let (sz, al) = match ty {
                    Type::Int(IntTy::I64) | Type::Float(FloatTy::F64) | Type::Bool => {
                        ty.scalar_c_layout().unwrap_or((8, 8))
                    }
                    // The unit payload occupies no storage (the C field is one
                    // `uint8_t`, but it never participates in a layout query).
                    Type::Unit => (0, 1),
                    Type::String => (16, 8),
                    Type::Struct(k) => structs[*k]
                        .c_layout(structs)
                        .map(|(s, a, _)| (s, a))
                        .unwrap_or((8, 8)),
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
        let union_offset =
            (tag_size + max_payload_align - 1) / max_payload_align * max_payload_align;
        let total_size =
            (union_offset + max_payload_size + total_align - 1) / total_align * total_align;
        (total_size, total_align)
    }

    /// The enum's natural layout for allocation sizing: tag + the largest
    /// variant payload, at the payload's alignment. Payload types use the
    /// same [`natural_ty_layout`] constants as a struct field, so a recursive
    /// `Option[Box[Node]]` field sizes the box the emitter actually writes.
    fn natural_layout_at(
        &self,
        structs: &[StructDef],
        enums: &[EnumDef],
        depth: u32,
    ) -> Option<(i64, i64)> {
        if depth > 64 {
            return None;
        }
        let (tag_size, tag_align) = (4i64, 4i64);
        let mut max_payload_size = 0i64;
        let mut max_payload_align = 1i64;
        for (_, fields) in &self.variants {
            let (mut v_offset, mut v_max_align) = (0i64, 1i64);
            for ty in fields {
                let (sz, al) = natural_ty_layout(*ty, structs, enums, depth + 1)?;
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
        let union_offset =
            (tag_size + max_payload_align - 1) / max_payload_align * max_payload_align;
        let total_size =
            (union_offset + max_payload_size + total_align - 1) / total_align * total_align;
        Some((total_size, total_align))
    }
}

/// One value's natural layout: the constants the pure runtime uses for the
/// owned families, machine-scalar widths, pointer-sized handles, and a
/// recursive struct/enum lookup bounded by depth. A type with no modelled
/// layout answers None (the allocation query reports that instead of
/// guessing a short size).
fn natural_ty_layout(
    ty: Type,
    structs: &[StructDef],
    enums: &[EnumDef],
    depth: u32,
) -> Option<(i64, i64)> {
    if depth > 64 {
        return None;
    }
    match ty {
        Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char => ty.scalar_c_layout(),
        Type::Unit => Some((0, 1)),
        Type::Ptr(_)
        | Type::PtrMut(_)
        | Type::Fn(_)
        | Type::Atomic
        | Type::Shared(_)
        | Type::Mutex
        | Type::Guard
        | Type::Chan
        | Type::Exec
        | Type::TaskScope
        | Type::Pool
        | Type::Thread(_) => Some((8, 8)),
        Type::String => Some((24, 8)),
        Type::StrView | Type::Slice(_) | Type::SliceMut(_) => Some((16, 8)),
        Type::Vector(_) | Type::VectorRef(_) => Some((48, 8)),
        Type::MapOf(_) | Type::MapRef(_) => Some((40, 8)),
        Type::Struct(k) => structs
            .get(k)?
            .natural_layout_at(structs, enums, depth + 1)
            .map(|(s, a, _)| (s, a)),
        Type::Enum(_, eid) => enums.get(eid)?.natural_layout_at(structs, enums, depth + 1),
        _ => None,
    }
}
// A payload type in a generic declaration: either fixed, or one of the
// declaration's type parameters. Substitution replaces every Param with a
// concrete argument, so Param never reaches code generation.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::frontend) enum Payload {
    Concrete(Type),
    Param(usize),
    Nested(usize),
    // `Vec[T]` / `Vec[Name[T]]` inside a generic declaration: the element
    // payload is resolved at instantiation and interned as the vector family.
    Vector(Box<Payload>),
    // `Map[K, V]` inside a generic declaration: both sides resolve at
    // instantiation and are interned as the map family.
    Map(Box<Payload>, Box<Payload>),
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
pub(in crate::frontend) struct NestedShape {
    pub(in crate::frontend) gid: usize,
    pub(in crate::frontend) is_struct: bool,
    pub(in crate::frontend) args: Vec<Payload>,
}
// `enum Option[T] { Some(T), None }` before it is instantiated. Kept apart from
// EnumDef because a declaration has no layout: only instantiations do.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct GenericEnum {
    pub(in crate::frontend) name: String,
    pub(in crate::frontend) params: Vec<String>,
    pub(in crate::frontend) variants: Vec<(String, Vec<Payload>)>,
    pub(in crate::frontend) file: String,
    pub(in crate::frontend) public: bool,
    pub(in crate::frontend) is_copy: bool,
}
// A trait declares the method signatures every impl must provide. The trait's
// type parameter is always spelled `T`; `Payload::Param(0)` marks the positions
// that stand for it, and every other type must be concrete. V1 deliberately
// has no generic impls and no default method bodies.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct TraitMethod {
    pub(in crate::frontend) name: String,
    pub(in crate::frontend) params: Vec<Payload>,
    pub(in crate::frontend) returns: Payload,
    pub(in crate::frontend) receiver: ReceiverKind,
}
#[derive(Debug, Clone)]
pub(in crate::frontend) struct TraitDef {
    pub(in crate::frontend) name: String,
    pub(in crate::frontend) methods: Vec<TraitMethod>,
    pub(in crate::frontend) file: String,
    pub(in crate::frontend) public: bool,
}
// `struct Pair[K, V] { left: K, right: V }` before it is instantiated. Same
// reason as GenericEnum: a declaration is a shape, not a layout.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct GenericStruct {
    pub(in crate::frontend) name: String,
    pub(in crate::frontend) params: Vec<String>,
    pub(in crate::frontend) fields: Vec<(String, Payload)>,
    pub(in crate::frontend) file: String,
    pub(in crate::frontend) public: bool,
    pub(in crate::frontend) is_copy: bool,
}

pub(in crate::frontend) fn is_copy_type(
    ty: Type,
    structs: &[StructDef],
    enums: &[EnumDef],
) -> bool {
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

pub(in crate::frontend) fn is_owned_type(
    ty: Type,
    structs: &[StructDef],
    enums: &[EnumDef],
) -> bool {
    ty.owned() && !is_copy_type(ty, structs, enums)
}
