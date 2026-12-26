//! Program/function lowering drivers and `PureMirBuilder` core primitives.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ae_mir::{
    BasicBlockData, BasicBlockId, Body, ConstValue, Constant, LocalDecl, LocalId, LocalKind,
    Mutability, Operand, Place, Rvalue, Statement as MirStatement, StatementKind, Terminator,
    TerminatorKind, validate,
};
use ae_span::Span;
use ae_ty::{DefId, IntTy, TyKind};

use super::expr::classify_cast;
use crate::frontend::flow::{build_cfg, CfgFunction};
use crate::frontend::drops;
use crate::frontend::{CompileContext, Function, Program, StructDef};

pub(in crate::frontend) fn lower_program_to_pure_mir(
    program: &Program,
) -> Result<Vec<Body>, String> {
    let enum_layouts: BTreeMap<usize, Vec<Vec<TyKind>>> = program
        .enums
        .iter()
        .enumerate()
        .map(|(id, def)| {
            (
                id,
                def.variants
                    .iter()
                    .map(|(_, fields)| fields.clone())
                    .collect(),
            )
        })
        .collect();
    let drop_fns: BTreeMap<usize, (DefId, TyKind, String)> = program
        .structs
        .iter()
        .enumerate()
        .filter_map(|(sid, def)| {
            def.drop_fn.map(|id| {
                let ret = if def.drop_returns_unit {
                    TyKind::Unit
                } else {
                    TyKind::Int(IntTy::I64)
                };
                // The release helper needs a flag that no declared field can
                // shadow; choose it here, where field names are known. A
                // `#[repr(C)]` struct carries no flag: its layout is a C-ABI
                // promise (`c_size_of` counts the declared fields only), so
                // the release calls the drop directly — the legacy backend
                // does the same.
                let mut live = if def.repr_c {
                    String::new()
                } else {
                    "ae_live".to_owned()
                };
                while def.fields.iter().any(|(name, _)| name == &live) {
                    live.push('_');
                }
                (sid, (DefId(id as u32), ret, live))
            })
        })
        .collect();
    let copy_structs: BTreeSet<usize> = program
        .structs
        .iter()
        .enumerate()
        .filter(|(_, def)| def.is_copy)
        .map(|(sid, _)| sid)
        .collect();
    let copy_enums: BTreeSet<usize> = program
        .enums
        .iter()
        .enumerate()
        .filter(|(_, def)| def.is_copy)
        .map(|(eid, _)| eid)
        .collect();
    let mut callee_params = BTreeMap::new();
    for file in &program.files {
        for function in file {
            callee_params.insert(
                function.id,
                function.params.iter().map(|(_, ty)| *ty).collect(),
            );
        }
    }
    let mut bodies = Vec::new();
    for file in &program.files {
        for function in file {
            let body = lower_function_to_pure_mir(
                function,
                &program.structs,
                &program.ctx,
                &enum_layouts,
                &drop_fns,
                &copy_structs,
                &copy_enums,
                &callee_params,
            )?;
            bodies.push(body);
        }
    }
    if bodies.len() > 1 {
        let mut shared = ae_mir::ProgramMeta {
            enum_layouts,
            drop_fns,
            copy_structs,
            copy_enums,
            ..ae_mir::ProgramMeta::default()
        };
        for body in &bodies {
            let m = &body.meta;
            shared.intrinsics.extend(m.intrinsics.iter().map(|(&k, v)| (k, v.clone())));
            shared.pointees.extend(m.pointees.iter().map(|(&k, &v)| (k, v)));
            shared.fn_sigs.extend(m.fn_sigs.iter().map(|(&k, v)| (k, v.clone())));
            shared.externs.extend(m.externs.iter().map(|(&k, v)| (k, v.clone())));
            shared.extern_sigs.extend(m.extern_sigs.iter().map(|(&k, v)| (k, v.clone())));
            shared.vector_elems.extend(m.vector_elems.iter().map(|(&k, &v)| (k, v)));
            shared.slice_elems.extend(m.slice_elems.iter().map(|(&k, &v)| (k, v)));
            shared.map_types.extend(m.map_types.iter().map(|(&k, &v)| (k, v)));
            shared.struct_layouts.extend(m.struct_layouts.iter().map(|(&k, v)| (k, v.clone())));
            shared.dyn_vtables.extend(m.dyn_vtables.iter().map(|(&k, v)| (k, v.clone())));
        }
        let shared = std::sync::Arc::new(shared);
        for body in &mut bodies {
            body.meta = std::sync::Arc::clone(&shared);
        }
    }
    Ok(bodies)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::frontend) fn lower_function_to_pure_mir(
    function: &Function,
    structs: &[StructDef],
    ctx: &CompileContext,
    enum_layouts: &BTreeMap<usize, Vec<Vec<TyKind>>>,
    drop_fns: &BTreeMap<usize, (DefId, TyKind, String)>,
    copy_structs: &BTreeSet<usize>,
    copy_enums: &BTreeSet<usize>,
    callee_params: &BTreeMap<usize, Vec<TyKind>>,
) -> Result<Body, String> {
    // Drop elaboration prunes the conservative `Frees` lists the parser
    // attached: a moved-from slot is zeroed, and a repr(C) struct has no
    // `ae_live` flag to make its drop idempotent, so an unelaborated
    // release would call the user drop on a zeroed value.
    let mut graph = build_cfg(function, ctx);
    drops::elaborate_cfg(&mut graph);
    let mut builder = PureMirBuilder::new(
        function,
        &graph,
        structs,
        ctx,
        enum_layouts,
        drop_fns,
        copy_structs,
        copy_enums,
        callee_params,
    );
    builder.lower_blocks(&graph);
    if !builder.unsupported.is_empty() {
        return Err(format!(
            "pure MIR lowering cannot handle `{}`: {}",
            builder.name,
            builder.unsupported.join("; ")
        ));
    }
    let body = builder.finish();
    if let Err(errors) = validate(&body) {
        let formatted = errors
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("MIR validation failed for `{}`: {formatted}", body.name));
    }
    Ok(body)
}

pub(super) struct PureMirBuilder<'a> {
    pub(super) name: String,
    pub(super) exposure: Option<String>,
    pub(super) def: Option<DefId>,
    pub(super) arg_count: usize,
    pub(super) locals: Vec<LocalDecl>,
    pub(super) blocks: Vec<BasicBlockData>,
    pub(super) var_map: HashMap<usize, (LocalId, TyKind)>,
    pub(super) cfg_entry_bbs: Vec<BasicBlockId>,
    pub(super) cur_bb: BasicBlockId,
    pub(super) structs: &'a [StructDef],
    pub(super) ctx: &'a CompileContext,
    /// Synthetic intrinsic `DefId`s registered while lowering, carried on
    /// the body so a backend can emit the builtin itself.
    pub(super) intrinsics: BTreeMap<DefId, String>,
    /// Signatures seen on function-value constants (`FnRef`, fn-pointer
    /// arguments), merged with the locals' signatures at `finish`.
    pub(super) fn_sigs_seen: BTreeMap<usize, (Vec<TyKind>, TyKind)>,
    /// Declared extern callees seen while lowering, carried on the body so
    /// the backend can name the symbol instead of reporting a raw DefId.
    pub(super) externs: BTreeMap<DefId, String>,
    pub(super) extern_sigs: BTreeMap<DefId, (Vec<TyKind>, TyKind)>,
    pub(super) enum_layouts: &'a BTreeMap<usize, Vec<Vec<TyKind>>>,
    pub(super) drop_fns: &'a BTreeMap<usize, (DefId, TyKind, String)>,
    pub(super) copy_structs: &'a BTreeSet<usize>,
    pub(super) copy_enums: &'a BTreeSet<usize>,
    /// Vtable ids this body constructs; only those are carried into MIR so a
    /// pruned program does not emit constructors nothing calls.
    pub(super) dyn_vtables_used: BTreeSet<usize>,
    /// Shapes this function uses that the pure pipeline cannot lower yet;
    /// a non-empty list turns the whole lowering into an error (fail closed)
    /// instead of emitting ill-formed MIR.
    pub(super) unsupported: Vec<String>,
    /// Source position of the trap-capable expression being lowered; the
    /// next statement or terminator consumes it.
    pub(super) pending_span: Option<Span>,
    pub(super) slot_names: HashMap<usize, String>,
    pub(super) source_file: String,
    pub(super) callee_params: &'a BTreeMap<usize, Vec<TyKind>>,
    pub(super) pending_callee: Option<usize>,
    pub(super) pending_sig: Option<usize>,
    pub(super) last_source_pos: Option<(usize, usize)>,
    /// Loan temps issued when a capturing closure literal is created, keyed
    /// by the local that holds that closure so later uses keep the loans live.
    pub(super) closure_loan_temps: HashMap<LocalId, Vec<LocalId>>,
    pub(super) pending_closure_loan_temps: Vec<LocalId>,
}

impl<'a> PureMirBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        function: &Function,
        mir: &CfgFunction,
        structs: &'a [StructDef],
        ctx: &'a CompileContext,
        enum_layouts: &'a BTreeMap<usize, Vec<Vec<TyKind>>>,
        drop_fns: &'a BTreeMap<usize, (DefId, TyKind, String)>,
        copy_structs: &'a BTreeSet<usize>,
        copy_enums: &'a BTreeSet<usize>,
        callee_params: &'a BTreeMap<usize, Vec<TyKind>>,
    ) -> Self {
        let exposure = ctx.exposure_name(function.id);
        let name = if let Some(c_name) = exposure.clone() {
            // A `#[no_mangle]` exposure (M2.12 U7): the C name IS the emitted
            // name, with external linkage, so a real C caller can reach it.
            c_name
        } else if function.is_main {
            "main".to_owned()
        } else {
            format!("fn#{}", function.id)
        };
        let mut locals = Vec::with_capacity(1 + mir.params.len());
        locals.push(LocalDecl::new(
            function.returns,
            Mutability::Mut,
            LocalKind::ReturnPlace,
        ));

        let mut var_map = HashMap::new();
        for &(param_id, param_ty) in &mir.params {
            let local_id = LocalId(locals.len() as u32);
            let label = function
                .slot_names
                .get(&param_id)
                .cloned()
                .unwrap_or_else(|| format!("v{param_id}"));
            locals.push(
                LocalDecl::new(param_ty, Mutability::Mut, LocalKind::Arg)
                    .with_name(label),
            );
            var_map.insert(param_id, (local_id, param_ty));
        }

        let mut blocks = Vec::with_capacity(mir.blocks.len().max(1));
        // Block ids stay stable but may be sparse after unreachable-block
        // elimination, so the id→entry-BB table is keyed by id, not by
        // position in the vector.
        let mut cfg_entry_bbs = vec![BasicBlockId::ENTRY; mir.blocks.len().max(1)];
        for (pos, block) in mir.blocks.iter().enumerate() {
            let id = block.id;
            if id >= cfg_entry_bbs.len() {
                cfg_entry_bbs.resize(id + 1, BasicBlockId::ENTRY);
            }
            cfg_entry_bbs[id] = BasicBlockId(pos as u32);
            blocks.push(BasicBlockData::default());
        }
        if blocks.is_empty() {
            blocks.push(BasicBlockData::new(
                Vec::new(),
                Some(Terminator::new(TerminatorKind::Return)),
            ));
        }

        Self {
            name,
            exposure,
            def: Some(DefId(function.id as u32)),
            arg_count: mir.params.len(),
            locals,
            blocks,
            var_map,
            cfg_entry_bbs,
            cur_bb: BasicBlockId::ENTRY,
            structs,
            ctx,
            intrinsics: BTreeMap::new(),
            fn_sigs_seen: BTreeMap::new(),
            externs: BTreeMap::new(),
            extern_sigs: BTreeMap::new(),
            enum_layouts,
            drop_fns,
            copy_structs,
            copy_enums,
            dyn_vtables_used: BTreeSet::new(),
            unsupported: Vec::new(),
            pending_span: None,
            slot_names: function.slot_names.clone(),
            source_file: function.source_file.clone(),
            callee_params,
            pending_callee: None,
            pending_sig: None,
            last_source_pos: None,
            closure_loan_temps: HashMap::new(),
            pending_closure_loan_temps: Vec::new(),
        }
    }

    /// Copy types keep the source binding usable after a by-value use, so a
    /// moving position lowers to a plain copy for them.
    pub(super) fn is_copy_ty(&self, ty: TyKind) -> bool {
        match ty {
            TyKind::Struct(id) => self.copy_structs.contains(&id),
            TyKind::Enum(_, id) => self.copy_enums.contains(&id),
            other => !other.owned(),
        }
    }

    pub(super) fn new_block(&mut self) -> BasicBlockId {
        let id = BasicBlockId(self.blocks.len() as u32);
        self.blocks.push(BasicBlockData::default());
        id
    }

    pub(super) fn fresh_temp(&mut self, ty: TyKind) -> LocalId {
        let id = LocalId(self.locals.len() as u32);
        self.locals
            .push(LocalDecl::new(ty, Mutability::Mut, LocalKind::Temp));
        id
    }

    pub(super) fn ensure_var(&mut self, var_id: usize, ty: TyKind) -> (LocalId, TyKind) {
        if let Some(&existing) = self.var_map.get(&var_id) {
            return existing;
        }
        let local_id = LocalId(self.locals.len() as u32);
        let label = if let Some(name) = self.slot_names.get(&var_id) {
            name.clone()
        } else if var_id >= usize::MAX - 1_000_000 {
            format!("syn#{}", usize::MAX - var_id)
        } else {
            format!("v{var_id}")
        };
        self.locals.push(
            LocalDecl::new(ty, Mutability::Mut, LocalKind::Var).with_name(label),
        );
        self.var_map.insert(var_id, (local_id, ty));
        (local_id, ty)
    }

    pub(super) fn push_stmt(&mut self, kind: StatementKind) {
        if self.pending_span.is_none()
            && matches!(kind, StatementKind::Drop(_))
            && let Some((line, column)) = self.last_source_pos
            && line > 0
            && column > 0
        {
            self.pending_span = Some(self.span_at(line, column));
        }
        let statement = match self.pending_span.take() {
            Some(span) => MirStatement::with_span(kind, span),
            None => MirStatement::new(kind),
        };
        self.blocks[self.cur_bb.index()].statements.push(statement);
    }

    pub(super) fn set_terminator(&mut self, kind: TerminatorKind) {
        let terminator = match self.pending_span.take() {
            Some(span) => Terminator::with_span(kind, span),
            None => Terminator::new(kind),
        };
        self.blocks[self.cur_bb.index()].terminator = Some(terminator);
    }

    /// Source position for a trap site: the runtime prints `ae:line:column`.
    pub(super) fn stamp_expr_span(&mut self, expr: &crate::frontend::Expr) {
        if let crate::frontend::Expr::ClosureLit(cid) = expr {
            let fn_id = self.ctx.closure_fn_id(*cid);
            if let Some((line, column)) = self.ctx.closure_fn_lit_pos(fn_id) {
                self.pending_span = Some(self.span_at(line, column));
                self.last_source_pos = Some((line, column));
            }
            return;
        }
        if let Some((line, column)) = super::expr::expr_source_pos(expr) {
            self.pending_span = Some(self.span_at(line, column));
        }
    }

    pub(super) fn span_at(&self, line: usize, column: usize) -> Span {
        Span {
            file: if self.source_file.is_empty() {
                None
            } else {
                Some(self.source_file.clone())
            },
            range: 0..0,
            line,
            column,
        }
    }

    pub(super) fn assign_to_temp(&mut self, ty: TyKind, rvalue: Rvalue) -> LocalId {
        let temp = self.fresh_temp(ty);
        self.push_stmt(StatementKind::Assign(Place::from_local(temp), rvalue));
        temp
    }

    fn lower_blocks(&mut self, mir: &CfgFunction) {
        for mir_block in &mir.blocks {
            self.cur_bb = self.cfg_entry_bbs[mir_block.id];
            for stmt in &mir_block.statements {
                self.lower_statement(stmt);
            }
            self.lower_terminator(&mir_block.terminator);
        }
    }

    pub(super) fn emit_intrinsic_call(
        &mut self,
        name: &'static str,
        args: Vec<Operand>,
        ret_ty: TyKind,
    ) -> LocalId {
        let dest = self.fresh_temp(ret_ty);
        let next_bb = self.new_block();
        let func = self.intrinsic_fn(name);
        self.set_terminator(TerminatorKind::Call {
            func,
            args,
            destination: Place::from_local(dest),
            target: Some(next_bb),
        });
        self.cur_bb = next_bb;
        dest
    }

    pub(super) fn assign_checked(
        &mut self,
        place: Place,
        expected_ty: TyKind,
        rvalue: Rvalue,
        actual_ty: TyKind,
    ) {
        let dest = place.local;
        if expected_ty == actual_ty {
            self.push_stmt(StatementKind::Assign(place, rvalue));
            self.bind_pending_closure_loans(dest);
        } else {
            let temp = self.assign_to_temp(actual_ty, rvalue);
            self.push_stmt(StatementKind::Assign(
                place,
                Rvalue::Cast(
                    classify_cast(actual_ty, expected_ty),
                    Operand::Copy(Place::from_local(temp)),
                    expected_ty,
                ),
            ));
            self.bind_pending_closure_loans(dest);
        }
    }

    fn bind_pending_closure_loans(&mut self, local: LocalId) {
        if self.pending_closure_loan_temps.is_empty() {
            return;
        }
        let temps = std::mem::take(&mut self.pending_closure_loan_temps);
        self.closure_loan_temps.insert(local, temps);
    }

    pub(super) fn keep_all_closure_loans_live(&mut self) {
        let locals: Vec<LocalId> = self.closure_loan_temps.keys().copied().collect();
        for local in locals {
            self.keep_closure_loans_live(local);
        }
        for temp in self.pending_closure_loan_temps.clone() {
            let ty = self
                .locals
                .get(temp.index())
                .map(|decl| decl.ty)
                .unwrap_or(TyKind::Unit);
            let _ = self.assign_to_temp(ty, Rvalue::Use(Operand::Copy(Place::from_local(temp))));
        }
    }

    pub(super) fn keep_closure_loans_live(&mut self, local: LocalId) {
        let Some(temps) = self.closure_loan_temps.get(&local).cloned() else {
            return;
        };
        for temp in temps {
            let ty = self
                .locals
                .get(temp.index())
                .map(|decl| decl.ty)
                .unwrap_or(TyKind::Unit);
            let _ = self.assign_to_temp(ty, Rvalue::Use(Operand::Copy(Place::from_local(temp))));
        }
    }

    /// The call operand for a builtin intrinsic. The id is a deterministic
    /// FNV-1a 32-bit hash in the high-bit range (never a source fn id); the
    /// name is recorded on the body so a backend emits the builtin.
    pub(super) fn intrinsic_fn(&mut self, name: &str) -> Operand {
        let mut hash: u32 = 0x811c_9dc5;
        for &b in name.as_bytes() {
            hash ^= b as u32;
            hash = hash.wrapping_mul(0x0100_0193);
        }
        let id = 0x8000_0000 | (hash & 0x7fff_ffff);
        self.intrinsics.insert(DefId(id), name.to_owned());
        Operand::Constant(Constant::new(TyKind::Fn(0), ConstValue::FnDef(DefId(id))))
    }

    /// Record a function-value constant's signature (a `FnRef` names it
    /// directly; the id may be absent from the interner for a placeholder).
    pub(super) fn record_fn_sig(&mut self, sig: usize) {
        if !self.fn_sigs_seen.contains_key(&sig)
            && let Some(signature) = self.ctx.fn_sig_checked(sig)
        {
            self.fn_sigs_seen.insert(sig, signature);
        }
    }
}
