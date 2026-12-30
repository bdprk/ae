//! Orthogonal type arena (`TyCtx`) and canonical 17-variant `OrthoTyKind`.

use std::collections::HashMap;

use crate::id::DefId;
use crate::numeric::{FloatTy, IntTy};

/// Interned handle into [`TyCtx`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TyId(pub u32);

/// Mutability qualifier shared by references, pointers, and slices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TyMut {
    Not,
    Mut,
}

/// Interned function-pointer signature handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FnSigId(pub u32);

/// Interned slice of [`TyId`] arguments (tuples, generic arguments, closures).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TyListId(pub u32);

/// Function signature stored in [`TyCtx`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FnSig {
    pub params: TyListId,
    pub ret: TyId,
}

/// Orthogonal type algebra (17 top-level variants).
///
/// Composite modifiers (`Ref`, `Ptr`, `Slice`) combine orthogonally with any
/// inner [`TyId`], and nominal containers/concurrency handles (`Vec[T]`,
/// `Map[K, V]`, `String`, `Mutex[T]`, `Chan[T]`) are represented uniformly as
/// `Adt(DefId, TyListId)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrthoTyKind {
    Int(IntTy),
    Float(FloatTy),
    Bool,
    Char,
    Unit,
    Never,
    Str,
    Ref(TyMut, TyId),
    Ptr(TyMut, TyId),
    Slice(TyMut, TyId),
    Array(TyId, usize),
    Tuple(TyListId),
    Adt(DefId, TyListId),
    FnPtr(FnSigId),
    Closure(DefId, TyListId),
    DynTrait(DefId, TyListId),
    Param(u32),
}

/// Program-wide type interning arena.
#[derive(Debug, Clone, Default)]
pub struct TyCtx {
    kinds: Vec<OrthoTyKind>,
    kind_map: HashMap<OrthoTyKind, TyId>,
    lists: Vec<Vec<TyId>>,
    list_map: HashMap<Vec<TyId>, TyListId>,
    sigs: Vec<FnSig>,
    sig_map: HashMap<FnSig, FnSigId>,
}

impl TyCtx {
    pub const MAX_VARIANTS: usize = 18;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, kind: OrthoTyKind) -> TyId {
        if let Some(&id) = self.kind_map.get(&kind) {
            return id;
        }
        let id = TyId(self.kinds.len() as u32);
        self.kinds.push(kind);
        self.kind_map.insert(kind, id);
        id
    }

    pub fn kind(&self, id: TyId) -> OrthoTyKind {
        self.kinds[id.0 as usize]
    }

    pub fn intern_list(&mut self, items: Vec<TyId>) -> TyListId {
        if let Some(&id) = self.list_map.get(&items) {
            return id;
        }
        let id = TyListId(self.lists.len() as u32);
        self.list_map.insert(items.clone(), id);
        self.lists.push(items);
        id
    }

    pub fn list(&self, id: TyListId) -> &[TyId] {
        &self.lists[id.0 as usize]
    }

    pub fn intern_sig(&mut self, params: Vec<TyId>, ret: TyId) -> FnSigId {
        let params = self.intern_list(params);
        let sig = FnSig { params, ret };
        if let Some(&id) = self.sig_map.get(&sig) {
            return id;
        }
        let id = FnSigId(self.sigs.len() as u32);
        self.sig_map.insert(sig.clone(), id);
        self.sigs.push(sig);
        id
    }

    pub fn sig(&self, id: FnSigId) -> &FnSig {
        &self.sigs[id.0 as usize]
    }

    pub fn mk_ref(&mut self, mutability: TyMut, inner: TyId) -> TyId {
        self.intern(OrthoTyKind::Ref(mutability, inner))
    }

    pub fn mk_ptr(&mut self, mutability: TyMut, inner: TyId) -> TyId {
        self.intern(OrthoTyKind::Ptr(mutability, inner))
    }

    pub fn mk_slice(&mut self, mutability: TyMut, inner: TyId) -> TyId {
        self.intern(OrthoTyKind::Slice(mutability, inner))
    }

    pub fn mk_vector(&mut self, element: TyId) -> TyId {
        self.mk_adt(DefId::VECTOR, vec![element])
    }

    pub fn vector_element(&self, ty: TyId) -> Option<TyId> {
        let OrthoTyKind::Adt(DefId::VECTOR, args) = self.kind(ty) else {
            return None;
        };
        match self.list(args) {
            [element] => Some(*element),
            _ => None,
        }
    }

    pub fn mk_adt(&mut self, def: DefId, args: Vec<TyId>) -> TyId {
        let list = self.intern_list(args);
        self.intern(OrthoTyKind::Adt(def, list))
    }

    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_is_structural_and_orthogonal() {
        let mut ctx = TyCtx::new();
        let i64_ty = ctx.intern(OrthoTyKind::Int(IntTy::I64));
        let i64_again = ctx.intern(OrthoTyKind::Int(IntTy::I64));
        assert_eq!(i64_ty, i64_again);

        let vec_def = DefId(1);
        let vec_i64 = ctx.mk_adt(vec_def, vec![i64_ty]);
        let ref_vec = ctx.mk_ref(TyMut::Not, vec_i64);
        let mut_vec = ctx.mk_ref(TyMut::Mut, vec_i64);
        assert_ne!(ref_vec, mut_vec);
        assert_eq!(ctx.kind(ref_vec), OrthoTyKind::Ref(TyMut::Not, vec_i64));
        assert_eq!(ctx.kind(mut_vec), OrthoTyKind::Ref(TyMut::Mut, vec_i64));
    }
}
