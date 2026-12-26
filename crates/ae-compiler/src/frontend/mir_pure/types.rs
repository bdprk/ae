//! Body finalization, block compaction, and MIR type-metadata collection.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ae_mir::{
    BasicBlockId, Body, DynReceiver, DynVtableInfo, DynVtableMethodInfo, Terminator,
    TerminatorKind,
};
use ae_ty::{DefId, TyKind};

use super::PureMirBuilder;
use crate::frontend::{CompileContext, MapKind, ReceiverKind, StructDef, Type};

impl PureMirBuilder<'_> {
    pub(super) fn finish(mut self) -> Body {
        // Prune unreachable blocks and compact BasicBlockIds densely from bb0.
        let n = self.blocks.len();
        let mut reachable = vec![false; n];
        let mut queue = VecDeque::new();
        if n > 0 {
            reachable[0] = true;
            queue.push_back(BasicBlockId::ENTRY);
        }
        while let Some(bb) = queue.pop_front() {
            if let Some(term) = &self.blocks[bb.index()].terminator {
                for succ in term.kind.successors() {
                    if succ.index() < n && !reachable[succ.index()] {
                        reachable[succ.index()] = true;
                        queue.push_back(succ);
                    }
                }
            }
        }

        let mut remap = vec![BasicBlockId::ENTRY; n];
        let mut compact_blocks = Vec::new();
        for (old_idx, &is_reach) in reachable.iter().enumerate() {
            if is_reach {
                remap[old_idx] = BasicBlockId(compact_blocks.len() as u32);
                let mut bb = std::mem::take(&mut self.blocks[old_idx]);
                if bb.terminator.is_none() {
                    bb.terminator = Some(Terminator::new(TerminatorKind::Unreachable));
                }
                compact_blocks.push(bb);
            }
        }

        for bb in &mut compact_blocks {
            if let Some(term) = &mut bb.terminator {
                remap_terminator(&mut term.kind, &remap);
            }
        }

        // Every pointer type the body can touch (locals, nested container
        // elements, struct fields, enum payloads) contributes its pointee,
        // and every function-pointer type contributes its signature, so a
        // standalone backend can type a dereference and an indirect call.
        let mut pointees = BTreeMap::new();
        let mut fn_sigs = BTreeMap::new();
        let mut vector_elems = BTreeMap::new();
        let mut slice_elems = BTreeMap::new();
        let mut map_types = BTreeMap::new();
        let mut visited_structs = BTreeSet::new();
        for decl in &self.locals {
            collect_pointees(
                decl.ty,
                self.structs,
                self.enum_layouts,
                self.ctx,
                &mut visited_structs,
                &mut pointees,
            );
            collect_fn_sigs(
                decl.ty,
                self.structs,
                self.enum_layouts,
                self.ctx,
                &mut BTreeSet::new(),
                &mut fn_sigs,
            );
            collect_vector_elems(
                decl.ty,
                self.structs,
                self.enum_layouts,
                self.ctx,
                &mut BTreeSet::new(),
                &mut vector_elems,
            );
            collect_slice_elems(
                decl.ty,
                self.structs,
                self.enum_layouts,
                self.ctx,
                &mut BTreeSet::new(),
                &mut slice_elems,
            );
            collect_map_types(
                decl.ty,
                self.structs,
                self.enum_layouts,
                self.ctx,
                &mut BTreeSet::new(),
                &mut map_types,
            );
        }
        for (sig, signature) in &self.fn_sigs_seen {
            fn_sigs.entry(*sig).or_insert_with(|| signature.clone());
        }
        let struct_layouts: BTreeMap<usize, Vec<TyKind>> = self
            .structs
            .iter()
            .enumerate()
            .map(|(id, def)| (id, def.fields.iter().map(|(_, ty)| *ty).collect()))
            .collect();
        let dyn_vtables: BTreeMap<usize, DynVtableInfo> = self
            .dyn_vtables_used
            .iter()
            .map(|&vtid| {
                let vtable = &self.ctx.dyn_vtables()[vtid];
                let methods = vtable
                    .methods
                    .iter()
                    .map(|method| DynVtableMethodInfo {
                        function: DefId(method.function_id as u32),
                        params: method.params.clone(),
                        ret: method.ret,
                        receiver: match method.receiver {
                            ReceiverKind::Shared => DynReceiver::Shared,
                            ReceiverKind::Mutable => DynReceiver::Mutable,
                            ReceiverKind::ByValue => DynReceiver::ByValue,
                        },
                    })
                    .collect();
                (
                    vtid,
                    DynVtableInfo {
                        trait_id: vtable.trait_id,
                        concrete: vtable.concrete,
                        methods,
                    },
                )
            })
            .collect();
        let mut externs = self.externs;
        let mut extern_sigs = self.extern_sigs;
        for (&id, (name, params, ret)) in self.ctx.extern_entries() {
            if self.ctx.exposure_name(id).is_some() {
                continue;
            }
            let def = DefId(id as u32);
            externs.entry(def).or_insert_with(|| name.clone());
            extern_sigs
                .entry(def)
                .or_insert_with(|| (params.clone(), *ret));
        }
        let meta = std::sync::Arc::new(ae_mir::ProgramMeta {
            intrinsics: self.intrinsics,
            pointees,
            fn_sigs,
            externs,
            extern_sigs,
            enum_layouts: self.enum_layouts.clone(),
            drop_fns: self.drop_fns.clone(),
            copy_structs: self.copy_structs.clone(),
            copy_enums: self.copy_enums.clone(),
            vector_elems,
            slice_elems,
            map_types,
            struct_layouts,
            dyn_vtables,
        });
        Body {
            name: self.name,
            exposure: self.exposure,
            def: self.def,
            arg_count: self.arg_count,
            locals: self.locals,
            basic_blocks: compact_blocks,
            meta,
            span: None,
        }
    }
}

/// Walk `ty` for raw-pointer pointee ids (and the types reachable through
/// containers, struct fields and enum payloads), recording `id -> pointee`.
fn collect_pointees(
    ty: TyKind,
    structs: &[StructDef],
    enum_layouts: &BTreeMap<usize, Vec<Vec<TyKind>>>,
    ctx: &CompileContext,
    visited_structs: &mut BTreeSet<usize>,
    out: &mut BTreeMap<usize, TyKind>,
) {
    match ty {
        TyKind::Ptr(id) | TyKind::PtrMut(id) => {
            if let Some(pointee) = ctx.pointee_checked(id) {
                out.entry(id).or_insert(pointee);
            }
        }
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            collect_pointees(ctx.vector_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Slice(id) | TyKind::SliceMut(id) => {
            collect_pointees(ctx.slice_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::ArrayOf(id, _) => {
            collect_pointees(ctx.array_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::MapOf(id) => {
            let (key, value) = ctx.map_types(id);
            collect_pointees(key, structs, enum_layouts, ctx, visited_structs, out);
            collect_pointees(value, structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
            if visited_structs.insert(sid) {
                for (_, field) in &structs[sid].fields {
                    collect_pointees(*field, structs, enum_layouts, ctx, visited_structs, out);
                }
            }
        }
        TyKind::Enum(_, eid) => {
            if let Some(variants) = enum_layouts.get(&eid) {
                for fields in variants {
                    for field in fields {
                        collect_pointees(*field, structs, enum_layouts, ctx, visited_structs, out);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Walk `ty` for vector types and record each element type
/// (`elem id -> type`), so a standalone backend can size the storage, type an
/// index, and choose a per-element drop thunk.
fn collect_vector_elems(
    ty: TyKind,
    structs: &[StructDef],
    enum_layouts: &BTreeMap<usize, Vec<Vec<TyKind>>>,
    ctx: &CompileContext,
    visited_structs: &mut BTreeSet<usize>,
    out: &mut BTreeMap<usize, TyKind>,
) {
    match ty {
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            if id < ctx.vector_elem_count() {
                let elem = ctx.vector_elem(id);
                out.entry(id).or_insert(elem);
                collect_vector_elems(elem, structs, enum_layouts, ctx, visited_structs, out);
            }
        }
        TyKind::Ptr(id) | TyKind::PtrMut(id) => {
            if let Some(pointee) = ctx.pointee_checked(id) {
                collect_vector_elems(pointee, structs, enum_layouts, ctx, visited_structs, out);
            }
        }
        TyKind::Slice(id) | TyKind::SliceMut(id) => {
            collect_vector_elems(ctx.slice_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::ArrayOf(id, _) => {
            collect_vector_elems(ctx.array_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::MapOf(id) => {
            let (key, value) = ctx.map_types(id);
            collect_vector_elems(key, structs, enum_layouts, ctx, visited_structs, out);
            collect_vector_elems(value, structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
            if visited_structs.insert(sid) {
                for (_, field) in &structs[sid].fields {
                    collect_vector_elems(*field, structs, enum_layouts, ctx, visited_structs, out);
                }
            }
        }
        TyKind::Enum(_, eid) => {
            if let Some(variants) = enum_layouts.get(&eid) {
                for fields in variants {
                    for field in fields {
                        collect_vector_elems(*field, structs, enum_layouts, ctx, visited_structs, out);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Walk `ty` for slice types and record each element type (`elem id ->
/// type`), so a standalone backend can size an index and type an element
/// read through the fat pointer.
fn collect_slice_elems(
    ty: TyKind,
    structs: &[StructDef],
    enum_layouts: &BTreeMap<usize, Vec<Vec<TyKind>>>,
    ctx: &CompileContext,
    visited_structs: &mut BTreeSet<usize>,
    out: &mut BTreeMap<usize, TyKind>,
) {
    match ty {
        TyKind::Slice(id) | TyKind::SliceMut(id) => {
            if id < ctx.slice_elem_count() {
                let elem = ctx.slice_elem(id);
                out.entry(id).or_insert(elem);
                collect_slice_elems(elem, structs, enum_layouts, ctx, visited_structs, out);
            }
        }
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            if id < ctx.vector_elem_count() {
                collect_slice_elems(
                    ctx.vector_elem(id),
                    structs,
                    enum_layouts,
                    ctx,
                    visited_structs,
                    out,
                );
            }
        }
        TyKind::Ptr(id) | TyKind::PtrMut(id) => {
            if let Some(pointee) = ctx.pointee_checked(id) {
                collect_slice_elems(pointee, structs, enum_layouts, ctx, visited_structs, out);
            }
        }
        TyKind::ArrayOf(id, _) => {
            collect_slice_elems(ctx.array_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::MapOf(id) => {
            let (key, value) = ctx.map_types(id);
            collect_slice_elems(key, structs, enum_layouts, ctx, visited_structs, out);
            collect_slice_elems(value, structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
            if visited_structs.insert(sid) {
                for (_, field) in &structs[sid].fields {
                    collect_slice_elems(*field, structs, enum_layouts, ctx, visited_structs, out);
                }
            }
        }
        TyKind::Enum(_, eid) => {
            if let Some(variants) = enum_layouts.get(&eid) {
                for fields in variants {
                    for field in fields {
                        collect_slice_elems(*field, structs, enum_layouts, ctx, visited_structs, out);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Walk `ty` for map types and record each (key, value) pair (map id ->
/// types), so a standalone backend can lay out one map family and type its
/// reads.
fn collect_map_types(
    ty: TyKind,
    structs: &[StructDef],
    enum_layouts: &BTreeMap<usize, Vec<Vec<TyKind>>>,
    ctx: &CompileContext,
    visited_structs: &mut BTreeSet<usize>,
    out: &mut BTreeMap<usize, (TyKind, TyKind)>,
) {
    match ty {
        TyKind::MapOf(id) => {
            let (key, value) = ctx.map_types(id);
            out.entry(id).or_insert((key, value));
            collect_map_types(key, structs, enum_layouts, ctx, visited_structs, out);
            collect_map_types(value, structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            if id < ctx.vector_elem_count() {
                collect_map_types(ctx.vector_elem(id), structs, enum_layouts, ctx, visited_structs, out);
            }
        }
        TyKind::Ptr(id) | TyKind::PtrMut(id) => {
            if let Some(pointee) = ctx.pointee_checked(id) {
                collect_map_types(pointee, structs, enum_layouts, ctx, visited_structs, out);
            }
        }
        TyKind::Slice(id) | TyKind::SliceMut(id) => {
            collect_map_types(ctx.slice_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::ArrayOf(id, _) => {
            collect_map_types(ctx.array_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
            if visited_structs.insert(sid) {
                for (_, field) in &structs[sid].fields {
                    collect_map_types(*field, structs, enum_layouts, ctx, visited_structs, out);
                }
            }
        }
        TyKind::Enum(_, eid) => {
            if let Some(variants) = enum_layouts.get(&eid) {
                for fields in variants {
                    for field in fields {
                        collect_map_types(*field, structs, enum_layouts, ctx, visited_structs, out);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Walk `ty` for `fn(..) -> ..` types and record each signature
/// (`sig id -> (params, return)`) so a backend can spell the pointer and
/// cast an indirect callee.
fn collect_fn_sigs(
    ty: TyKind,
    structs: &[StructDef],
    enum_layouts: &BTreeMap<usize, Vec<Vec<TyKind>>>,
    ctx: &CompileContext,
    visited_structs: &mut BTreeSet<usize>,
    out: &mut BTreeMap<usize, (Vec<TyKind>, TyKind)>,
) {
    match ty {
        TyKind::Fn(sig) => {
            if let Some((params, ret)) = ctx.fn_sig_checked(sig) {
                out.entry(sig).or_insert((params, ret));
            }
        }
        TyKind::Ptr(id) | TyKind::PtrMut(id) => {
            if let Some(pointee) = ctx.pointee_checked(id) {
                collect_fn_sigs(pointee, structs, enum_layouts, ctx, visited_structs, out);
            }
        }
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            collect_fn_sigs(ctx.vector_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Slice(id) | TyKind::SliceMut(id) => {
            collect_fn_sigs(ctx.slice_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::ArrayOf(id, _) => {
            collect_fn_sigs(ctx.array_elem(id), structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::MapOf(id) => {
            let (key, value) = ctx.map_types(id);
            collect_fn_sigs(key, structs, enum_layouts, ctx, visited_structs, out);
            collect_fn_sigs(value, structs, enum_layouts, ctx, visited_structs, out);
        }
        TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
            if visited_structs.insert(sid) {
                for (_, field) in &structs[sid].fields {
                    collect_fn_sigs(*field, structs, enum_layouts, ctx, visited_structs, out);
                }
            }
        }
        TyKind::Enum(_, eid) => {
            if let Some(variants) = enum_layouts.get(&eid) {
                for fields in variants {
                    for field in fields {
                        collect_fn_sigs(*field, structs, enum_layouts, ctx, visited_structs, out);
                    }
                }
            }
        }
        _ => {}
    }
}

pub(super) fn vector_ty(ctx: &CompileContext, elem: Type, borrowed: bool) -> TyKind {
    let id = ctx.find_vector_elem(elem).unwrap_or(0);
    if borrowed {
        TyKind::VectorRef(id)
    } else {
        TyKind::Vector(id)
    }
}

pub(super) fn map_kind_ty(kind: &MapKind, ctx: &CompileContext) -> TyKind {
    use ae_ty::{FloatTy, IntTy};
    let (key, value) = match kind {
        MapKind::Int => (Type::String, Type::Int(IntTy::I64)),
        MapKind::Float => (Type::String, Type::Float(FloatTy::F64)),
        MapKind::Str => (Type::String, Type::String),
        MapKind::IInt => (Type::Int(IntTy::I64), Type::Int(IntTy::I64)),
        MapKind::IStr => (Type::Int(IntTy::I64), Type::String),
        MapKind::IFloat => (Type::Int(IntTy::I64), Type::Float(FloatTy::F64)),
    };
    TyKind::MapOf(ctx.find_map_types(key, value).unwrap_or(0))
}

fn remap_terminator(kind: &mut TerminatorKind, remap: &[BasicBlockId]) {
    match kind {
        TerminatorKind::Goto { target } => {
            *target = remap[target.index()];
        }
        TerminatorKind::SwitchInt { targets, .. } => {
            for (_, target) in &mut targets.cases {
                *target = remap[target.index()];
            }
            targets.otherwise = remap[targets.otherwise.index()];
        }
        TerminatorKind::Call { target, .. } => {
            if let Some(bb) = target {
                *bb = remap[bb.index()];
            }
        }
        TerminatorKind::Drop { target, unwind, .. } => {
            *target = remap[target.index()];
            if let Some(u) = unwind {
                *u = remap[u.index()];
            }
        }
        TerminatorKind::Assert { target, .. } => {
            *target = remap[target.index()];
        }
        TerminatorKind::Return | TerminatorKind::Unreachable => {}
    }
}
