//! The compilation context: type interning, extern/exposure registries,
//! editions and closure bookkeeping.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use super::{Edition, FloatTy, IntTy, PackageImports, Type, closures};
#[cfg(test)]
use super::c_families;
use super::{
    PRELUDE_F64_MAP_ID, PRELUDE_F64_VEC_ELEM_ID, PRELUDE_I64_ARRAY_ELEM_ID,
    PRELUDE_I64_MAP_ID, PRELUDE_I64_VEC_ELEM_ID, PRELUDE_STR_VEC_ELEM_ID,
};
use super::ReceiverKind;

#[derive(Debug, Clone)]
pub(super) struct DynVtableMethod {
    pub(super) function_id: usize,
    pub(super) params: Vec<Type>,
    pub(super) ret: Type,
    pub(super) receiver: ReceiverKind,
}

#[derive(Debug, Clone)]
pub(super) struct DynVtable {
    pub(super) trait_id: usize,
    pub(super) concrete: Type,
    pub(super) methods: Vec<DynVtableMethod>,
}

#[derive(Debug, Clone)]
pub struct CompileContext {
    pub(super) types: ae_ty::TypeInterner,
    extern_names: BTreeMap<usize, (String, Vec<Type>, Type)>,
    exposure_names: HashMap<usize, String>,
    unsafe_fns: HashSet<usize>,
    closure_fn_ids: Vec<usize>,
    #[allow(dead_code)]
    spawned_threads: Vec<closures::SpawnedThread>,
    closure_borrow_captures: Vec<Vec<(usize, Type)>>,
    closure_lits: Vec<(usize, usize)>,
    /// Direct closure calls keyed by callee ID and source position. Only
    /// leading value captures are implicit moves of the enclosing locals.
    pub(super) closure_calls: HashMap<(usize, usize, usize), (String, usize)>,
    fn_names: HashMap<usize, String>,
    deferred_stmt_errors: Vec<ae_span::Diagnostic>,
    trait_names: Vec<String>,
    dyn_vtables: Vec<DynVtable>,
    package_imports: PackageImports,
    /// Names declared `#[deprecated]` (S1.D.1); `warned_deprecated` keeps the
    /// warning to one line per name per compilation.
    pub(super) deprecated_fns: HashSet<String>,
    pub(super) warned_deprecated: HashSet<String>,
    /// Names declared `#[unstable]` (S1.D.2); the warning is once per name.
    pub(super) unstable_fns: HashSet<String>,
    pub(super) emitted_warning: bool,
    pub(super) warned_unstable: HashSet<String>,
    /// Grammar edition of the file currently being parsed. The loader sets
    /// this per package source root (roadmap D3); bare-file compilation and
    /// unit tests default to the legacy grammar.
    current_edition: Edition,
}

impl Default for CompileContext {
    fn default() -> Self {
        Self::new()
    }
}

impl CompileContext {
    pub fn new() -> Self {
        let mut ctx = Self {
            types: ae_ty::TypeInterner::default(),
            extern_names: BTreeMap::new(),
            exposure_names: HashMap::new(),
            unsafe_fns: HashSet::new(),
            closure_fn_ids: Vec::new(),
            spawned_threads: Vec::new(),
            closure_borrow_captures: Vec::new(),
            closure_lits: Vec::new(),
            closure_calls: HashMap::new(),
            fn_names: HashMap::new(),
            deferred_stmt_errors: Vec::new(),
            trait_names: Vec::new(),
            dyn_vtables: Vec::new(),
            package_imports: PackageImports::default(),
            deprecated_fns: HashSet::new(),
            warned_deprecated: HashSet::new(),
            unstable_fns: HashSet::new(),
            emitted_warning: false,
            warned_unstable: HashSet::new(),
            current_edition: Edition::Legacy,
        };
        let i64_id = ctx.intern_vector_elem(Type::Int(IntTy::I64));
        let str_id = ctx.intern_vector_elem(Type::String);
        let f64_id = ctx.intern_vector_elem(Type::Float(FloatTy::F64));
        debug_assert_eq!(i64_id, PRELUDE_I64_VEC_ELEM_ID);
        debug_assert_eq!(str_id, PRELUDE_STR_VEC_ELEM_ID);
        debug_assert_eq!(f64_id, PRELUDE_F64_VEC_ELEM_ID);
        let i64_map_id = ctx.intern_map_types(Type::String, Type::Int(IntTy::I64));
        let f64_map_id = ctx.intern_map_types(Type::String, Type::Float(FloatTy::F64));
        debug_assert_eq!(i64_map_id, PRELUDE_I64_MAP_ID);
        debug_assert_eq!(f64_map_id, PRELUDE_F64_MAP_ID);
        let i64_arr_id = ctx.intern_array_elem(Type::Int(IntTy::I64));
        debug_assert_eq!(i64_arr_id, PRELUDE_I64_ARRAY_ELEM_ID);
        ctx
    }

    pub fn with_package_imports(package_imports: PackageImports) -> Self {
        Self { package_imports, ..Self::new() }
    }

    /// The grammar edition of the file being parsed (roadmap D3).
    pub(super) fn current_edition(&self) -> Edition {
        self.current_edition
    }

    pub(super) fn set_current_edition(&mut self, edition: Edition) {
        self.current_edition = edition;
    }

    /// The edition a file belongs to, from the longest matching package root.
    pub(super) fn edition_for(&self, path: &Path) -> Edition {
        self.package_imports.edition_for(path).unwrap_or(Edition::Legacy)
    }

    pub(super) fn register_extern(&mut self, id: usize, c_name: String, params: Vec<Type>, ret: Type) {
        self.extern_names.insert(id, (c_name, params, ret));
    }

    pub(super) fn extern_name(&self, id: usize) -> Option<String> {
        self.extern_names.get(&id).map(|(name, _, _)| name.clone())
    }

    pub(super) fn is_extern_fn(&self, id: usize) -> bool {
        self.extern_names.contains_key(&id)
    }

    pub(super) fn extern_entries(&self) -> &BTreeMap<usize, (String, Vec<Type>, Type)> {
        &self.extern_names
    }

    pub(super) fn register_exposure(&mut self, id: usize, c_name: String) {
        self.exposure_names.insert(id, c_name);
    }

    pub(super) fn exposure_name(&self, id: usize) -> Option<String> {
        self.exposure_names.get(&id).cloned()
    }

    pub(super) fn register_fn_name(&mut self, id: usize, name: String) {
        self.fn_names.insert(id, name);
    }

    pub(super) fn fn_name(&self, id: usize) -> Option<&str> {
        self.fn_names.get(&id).map(String::as_str)
    }

    pub(super) fn defer_stmt_error(&mut self, diagnostic: ae_span::Diagnostic) {
        self.deferred_stmt_errors.push(diagnostic);
    }

    pub(super) fn take_deferred_stmt_error(&self) -> Option<&ae_span::Diagnostic> {
        self.deferred_stmt_errors.first()
    }

    pub(super) fn register_unsafe_fn(&mut self, id: usize) {
        self.unsafe_fns.insert(id);
    }

    pub(super) fn is_unsafe_fn(&self, id: usize) -> bool {
        self.unsafe_fns.contains(&id)
    }

    pub(super) fn intern_pointee(&mut self, pointee: Type) -> usize {
        self.types.intern_pointee(pointee)
    }

    pub(super) fn find_pointee(&self, pointee: Type) -> Option<usize> {
        self.types.find_pointee(pointee)
    }

    pub(super) fn ptr_pointee(&self, id: usize) -> Type {
        self.types.pointee(id)
    }

    /// A bounds-checked pointee lookup: some lowering temps carry a
    /// placeholder pointer id (`PtrMut(0)`) without an interned pointee.
    pub(super) fn pointee_checked(&self, id: usize) -> Option<Type> {
        (id < self.types.pointee_count()).then(|| self.types.pointee(id))
    }

    pub(super) fn intern_shared(&mut self, elem: Type) -> usize {
        self.types.intern_shared(elem)
    }

    /// ADR-0235: the element type of a generic vector.
    pub(super) fn intern_vector_elem(&mut self, elem: Type) -> usize {
        self.types.intern_vector_elem(elem)
    }

    pub(super) fn find_vector_elem(&self, elem: Type) -> Option<usize> {
        (0..self.types.vector_elem_count()).find(|&id| self.types.vector_elem(id) == elem)
    }

    pub(super) fn vector_elem(&self, id: usize) -> Type {
        self.types.vector_elem(id)
    }

    pub(super) fn vector_elem_count(&self) -> usize {
        self.types.vector_elem_count()
    }

    pub(super) fn intern_slice_elem(&mut self, elem: Type) -> usize {
        self.types.intern_slice_elem(elem)
    }

    pub(super) fn find_slice_elem(&self, elem: Type) -> Option<usize> {
        self.types.find_slice_elem(elem)
    }

    pub(super) fn slice_elem(&self, id: usize) -> Type {
        self.types.slice_elem(id)
    }

    pub(super) fn slice_elem_count(&self) -> usize {
        self.types.slice_elem_count()
    }

    pub(super) fn intern_map_types(&mut self, key: Type, value: Type) -> usize {
        self.types.intern_map_types(key, value)
    }

    pub(super) fn map_types(&self, id: usize) -> (Type, Type) {
        self.types.map_types(id)
    }

    pub(super) fn find_map_types(&self, key: Type, value: Type) -> Option<usize> {
        self.types.find_map_types(key, value)
    }

    pub(super) fn intern_array_elem(&mut self, elem: Type) -> usize {
        self.types.intern_array_elem(elem)
    }

    pub(super) fn array_elem(&self, id: usize) -> Type {
        self.types.array_elem(id)
    }

    pub(super) fn find_array_elem(&self, elem: Type) -> Option<usize> {
        self.types.find_array_elem(elem)
    }

    pub(super) fn shared_types_get(&self, id: usize) -> Type {
        self.types.shared(id)
    }

    pub(super) fn fn_sig(&self, id: usize) -> (Vec<Type>, Type) {
        self.types.fn_sig(id)
    }

    /// The signature an interned id names, or `None` when the id does not
    /// belong to this compilation (a synthetic test expression, or a walker
    /// meeting an id it did not create). The walkers use this so a foreign id
    /// cannot panic.
    pub(super) fn fn_sig_checked(&self, id: usize) -> Option<(Vec<Type>, Type)> {
        self.types.fn_sig_checked(id)
    }

    pub(super) fn intern_fn_sig(&mut self, params: Vec<Type>, ret: Type) -> usize {
        self.types.intern_fn_sig(params, ret)
    }

    pub(super) fn closure_fn_id(&self, cid: usize) -> usize {
        self.closure_fn_ids[cid]
    }

    pub(super) fn is_closure_fn(&self, fn_id: usize) -> bool {
        self.closure_fn_ids.contains(&fn_id)
    }

    pub(super) fn record_spawned(&mut self, entry: closures::SpawnedThread) {
        if !self.spawned_threads.contains(&entry) {
            self.spawned_threads.push(entry);
        }
    }

    pub(super) fn closure_borrow_captures(&self, cid: usize) -> Vec<(usize, Type)> {
        self.closure_borrow_captures[cid].clone()
    }

    pub(super) fn push_closure(
        &mut self,
        fn_id: usize,
        borrow_captures: Vec<(usize, Type)>,
        line: usize,
        column: usize,
    ) {
        self.closure_borrow_captures.push(borrow_captures);
        self.closure_fn_ids.push(fn_id);
        self.closure_lits.push((line, column));
    }

    pub(super) fn closure_fn_lit_pos(&self, fn_id: usize) -> Option<(usize, usize)> {
        self.closure_fn_ids
            .iter()
            .position(|&id| id == fn_id)
            .and_then(|cid| self.closure_lits.get(cid).copied())
    }

    pub(super) fn is_closure_lit_pos(&self, line: usize, column: usize) -> bool {
        self.closure_lits
            .iter()
            .any(|&(lit_line, lit_column)| lit_line == line && lit_column == column)
    }

    pub(super) fn register_trait_name(&mut self, id: usize, name: String) {
        if self.trait_names.len() <= id {
            self.trait_names.resize(id + 1, String::new());
        }
        self.trait_names[id] = name;
    }

    pub(super) fn trait_name(&self, id: usize) -> &str {
        self.trait_names.get(id).map(String::as_str).unwrap_or("Trait")
    }

    pub(super) fn register_dyn_vtable(&mut self, vtable: DynVtable) -> usize {
        if let Some(index) = self.dyn_vtables.iter().position(|existing| {
            existing.trait_id == vtable.trait_id && existing.concrete == vtable.concrete
        }) {
            return index;
        }
        self.dyn_vtables.push(vtable);
        self.dyn_vtables.len() - 1
    }

    pub(super) fn dyn_vtables(&self) -> &[DynVtable] {
        &self.dyn_vtables
    }

    pub(super) fn package_imports(&self) -> &PackageImports {
        &self.package_imports
    }
}
pub(crate) trait TypeDisplay {
    fn name(self, ctx: &CompileContext) -> String;
    #[cfg(test)]
    fn c_temp(self, ctx: &CompileContext) -> String;
}
// The concrete enum lives in `ae-ty` (P1.2); the context-dependent
// spelling/layout lookups stay with the compiler's registries as a trait.
impl TypeDisplay for Type {
    fn name(self, ctx: &CompileContext) -> String {
        match self {
            Type::Int(width) => width.name().to_owned(),
            Type::Bool => "bool".to_owned(),
            Type::Float(width) => width.name().to_owned(),
            Type::Char => "char".to_owned(),
            Type::Unit => "()".to_owned(),
            Type::String => "string".to_owned(),
            Type::StrView => "string view".to_owned(),
            // Generic containers (ADR-0235): one spelling from the interned
            // element type, whatever it is. `Vec`/`Map` are the 1.0 canonical
            // spellings (roadmap D3); the 0.x lowercase forms remain parseable
            // in old editions but never appear in diagnostics.
            Type::Vector(id) => format!("Vec[{}]", ctx.vector_elem(id).name(ctx)),
            Type::VectorRef(id) => format!("&Vec[{}]", ctx.vector_elem(id).name(ctx)),
            Type::Slice(id) => format!("&[{}]", ctx.slice_elem(id).name(ctx)),
            Type::SliceMut(id) => format!("&mut [{}]", ctx.slice_elem(id).name(ctx)),
            Type::MapOf(id) => {
                let (k, v) = ctx.map_types(id);
                format!("Map[{}, {}]", k.name(ctx), v.name(ctx))
            }
            // A read-only borrow of a map (ADR-0245): same layout, the `&`
            // keeps the header from copying or releasing.
            Type::MapRef(id) => {
                let (k, v) = ctx.map_types(id);
                format!("&Map[{}, {}]", k.name(ctx), v.name(ctx))
            }
            Type::ArrayOf(elem, n) => format!("&[{}; {n}]", ctx.array_elem(elem).name(ctx)),
            Type::Struct(id) => format!("struct #{}", id),
            // A read-only borrow of a struct (ADR-0184). It names the same
            // layout as `Struct(id)`; the `&` is what keeps it from moving.
            Type::StructRef(id) => format!("&struct #{}", id),
            // The exclusive mutable borrow (ADR-0185): same layout, plus the
            // right to write through the pointer while the borrow is live.
            Type::StructMut(id) => format!("&mut struct #{}", id),
            Type::Enum(name, _) => name.to_owned(),
            // A single-pass cursor over a string; it owns no memory and only
            // `for` consumes it (ADR-53).
            Type::Tokens => "token cursor".to_owned(),
            // A closure value names its generated function; the captures are
            // hidden parameters, so the value itself has no storage.
            Type::Closure(_) => "closure".to_owned(),
            // A function type: `fn(params) -> ret`, interned in the shared
            // signature registry. Only non-capturing closures can be passed
            // as one (ADR-0189).
            Type::Fn(sig) => {
                let (params, ret) = ctx.fn_sig(sig);
                format!("fn({}) -> {}", params.iter().map(|t| t.name(ctx)).collect::<Vec<_>>().join(", "), ret.name(ctx))
            }
            // A raw pointer (M2.12): an address typed by pointee layout only.
            Type::Ptr(id) => format!("*const {}", ctx.ptr_pointee(id).name(ctx)),
            Type::PtrMut(id) => format!("*mut {}", ctx.ptr_pointee(id).name(ctx)),
            Type::DynTrait(id) => format!("dyn {}", ctx.trait_name(id)),
            // A thread handle (ADR-0214 / spec/concurrency.md): owns its heap
            // slot; the return type rides the interned slot, not the spelling.
            Type::Thread(id) => format!("Thread#{}", id),
            // A copy-semantics handle to one process-lifetime cell
            // (spec/concurrency.md §8): copying shares, nothing moves.
            Type::Atomic => "atomic".to_owned(),
            // A copy-semantics handle to one process-lifetime box holding an
            // owned value (ADR-0216): copying shares, reads copy out.
            Type::Shared(id) => format!("shared[{}]", ctx.shared_types_get(id).name(ctx)),
            Type::Mutex => "mutex".to_owned(),
            Type::Guard => "guard".to_owned(),
            Type::Chan => "chan".to_owned(),
            Type::Exec => "exec".to_owned(),
            Type::TaskScope => "task_scope".to_owned(),
            Type::Pool => "pool".to_owned(),
        }
    }
    #[cfg(test)]
    fn c_temp(self, ctx: &CompileContext) -> String {
        match self {
            Type::Bool => "bool ".to_owned(),
            Type::Float(FloatTy::F64) => "double ".to_owned(),
            Type::String => "ae_string ".to_owned(),
            Type::StrView => "ae_strview ".to_owned(),
            Type::Vector(id) => format!("{} ", c_families::vector_family(ctx, id)),
            // A slice is a value: a 3-word fat pointer passed by value.
            Type::Slice(_) | Type::SliceMut(_) => "ae_slice ".to_owned(),
            // A borrow has no storage of its own; the declaration form exists
            // for a loop variable bound to an owned element's storage
            // (ADR-0235 slice 4), which is a pointer to the element.
            Type::VectorRef(id) => format!("const {} *", c_families::vector_family(ctx, id)),
            Type::MapOf(id) => format!("{} ", c_families::map_family(ctx, id)),
            // A borrowed map is the pointer to the owner's header (ADR-0245).
            Type::MapRef(id) => format!("const {} *", c_families::map_family(ctx, id)),
            Type::Struct(k) => format!("ae_t{k} "),
            // A borrow has no storage of its own, so a temporary of these
            // types is never declared; the arms exist so a stray use fails
            // the build instead of formatting a bad C type. The read-only
            // form keeps `const` (a `for` element binding takes the address
            // of a const element place).
            Type::StructRef(k) => format!("const ae_t{k}* "),
            Type::StructMut(k) => format!("ae_t{k}* "),
            Type::Enum(_, k) => format!("ae_e{k} "),
            Type::Tokens => "ae_tokens ".to_owned(),
            // Never declared: a closure has no storage, and this arm exists
            // so a stray use fails the build instead of printing a bad type.
            Type::Closure(_) => "void ".to_owned(),
            Type::Fn(sig) => format!("ae_fn_t{sig} "),
            Type::Ptr(id) => format!("const {}* ", ctx.ptr_pointee(id).c_temp(ctx).trim_end()),
            Type::PtrMut(id) => format!("{}* ", ctx.ptr_pointee(id).c_temp(ctx).trim_end()),
            Type::DynTrait(_) => "AeDynObj *".to_owned(),
            Type::Thread(_) => "void *".to_owned(),
            Type::Atomic => "ae_atomic ".to_owned(),
            Type::Shared(_) => "ae_shared ".to_owned(),
            Type::Mutex => "ae_mutex ".to_owned(),
            Type::Guard => "ae_guard ".to_owned(),
            Type::Chan => "ae_chan ".to_owned(),
            Type::Exec => "ae_exec ".to_owned(),
            Type::TaskScope => "ae_task_scope ".to_owned(),
            Type::Pool => "ae_pool ".to_owned(),
            Type::Int(width) => format!("{} ", width.c_name()),
            Type::Float(width) => format!("{} ", width.c_name()),
            _ => "int64_t ".to_owned(),
        }
    }
}

// Names owned by the prelude rather than by any file on disk.
