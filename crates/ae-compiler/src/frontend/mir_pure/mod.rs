//! Pure CFG-based MIR lowering (P3.1 Slice 2).
//!
//! Lowers `ae-compiler`'s CFG (`cfg::build_cfg`) into `ae_mir::Body` with
//! zero AST `Statement` or `Expr` nodes retained. Short-circuit `&&` and `||`
//! expressions are lowered into explicit basic blocks and `SwitchInt` branches.

mod builtins;
mod expr;
mod place;
mod stmt;
mod types;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use ae_mir::{
    BasicBlockData, BasicBlockId, Body, ConstValue, Constant, LocalDecl, LocalId, LocalKind,
    Mutability, Operand, Place, Rvalue, Statement as MirStatement, StatementKind, Terminator,
    TerminatorKind, format_body, validate,
};
use ae_span::Span;
use ae_ty::{DefId, IntTy, TyKind};

use self::expr::classify_cast;
use super::cfg::{CfgFunction, build_cfg};
use super::{CompileContext, Function, PackageImports, Program, StructDef, loader};

/// Lowers every function in the AE program at `path` into validated `ae_mir::Body` graphs.
pub fn lower_path_to_pure_mir(path: &Path) -> Result<Vec<Body>, String> {
    lower_path_with_imports(path, &PackageImports::new())
}

/// Lowers, optimizes, validates, and borrow-checks every function in the AE program at `path`.
pub fn compile_path_pure_mir_bodies(path: &Path) -> Result<Vec<Body>, String> {
    compile_path_pure_mir_bodies_with_imports(path, &PackageImports::new())
}

/// [`compile_path_pure_mir_bodies`] with a package import map: the same checks
/// over a program that may import other files.
pub fn compile_path_pure_mir_bodies_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<Vec<Body>, String> {
    let mut bodies = lower_path_with_imports(path, imports)?;
    for body in &mut bodies {
        ae_mir::opt::optimize_body(body);
        if let Err(errors) = validate(body) {
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("MIR validation failed for `{}`: {formatted}", body.name));
        }
        if let Err(errors) = ae_mir::borrowck::check_body(body) {
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("MIR borrow check failed for `{}`: {formatted}", body.name));
        }
    }
    Ok(bodies)
}

/// Compiles the AE program at `path` end-to-end through pure MIR optimization,
/// validation, borrow checking, and C11 code generation.
pub fn compile_path_pure_mir_to_c(
    path: &Path,
    config: &ae_codegen_c::EmitConfig,
) -> Result<String, String> {
    let bodies = compile_path_pure_mir_bodies(path)?;
    ae_codegen_c::emit_module_c(&bodies, config).map_err(|e| e.to_string())
}

/// Lowers and deterministically formats every function in the AE program at `path`.
pub fn format_pure_mir_path(path: &Path) -> Result<String, String> {
    let bodies = lower_path_to_pure_mir(path)?;
    let mut out = String::new();
    for (idx, body) in bodies.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format_body(body));
        out.push('\n');
    }
    Ok(out)
}

pub(super) fn lower_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<Vec<Body>, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    lower_program_to_pure_mir(&program)
}

pub(super) fn lower_program_to_pure_mir(program: &Program) -> Result<Vec<Body>, String> {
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
                // shadow; choose it here, where field names are known.
                let mut live = "ae_live".to_owned();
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
            )?;
            bodies.push(body);
        }
    }
    Ok(bodies)
}

pub(super) fn lower_function_to_pure_mir(
    function: &Function,
    structs: &[StructDef],
    ctx: &CompileContext,
    enum_layouts: &BTreeMap<usize, Vec<Vec<TyKind>>>,
    drop_fns: &BTreeMap<usize, (DefId, TyKind, String)>,
    copy_structs: &BTreeSet<usize>,
    copy_enums: &BTreeSet<usize>,
) -> Result<Body, String> {
    let cfg = build_cfg(function, ctx);
    let mut builder = PureMirBuilder::new(
        function,
        &cfg,
        structs,
        ctx,
        enum_layouts,
        drop_fns,
        copy_structs,
        copy_enums,
    );
    builder.lower_cfg(&cfg);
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
    name: String,
    exposure: Option<String>,
    def: Option<DefId>,
    arg_count: usize,
    locals: Vec<LocalDecl>,
    blocks: Vec<BasicBlockData>,
    var_map: HashMap<usize, (LocalId, TyKind)>,
    cfg_entry_bbs: Vec<BasicBlockId>,
    cur_bb: BasicBlockId,
    structs: &'a [StructDef],
    ctx: &'a CompileContext,
    /// Synthetic intrinsic `DefId`s registered while lowering, carried on
    /// the body so a backend can emit the builtin itself.
    intrinsics: BTreeMap<DefId, String>,
    /// Signatures seen on function-value constants (`FnRef`, fn-pointer
    /// arguments), merged with the locals' signatures at `finish`.
    fn_sigs_seen: BTreeMap<usize, (Vec<TyKind>, TyKind)>,
    /// Declared extern callees seen while lowering, carried on the body so
    /// the backend can name the symbol instead of reporting a raw DefId.
    externs: BTreeMap<DefId, String>,
    enum_layouts: &'a BTreeMap<usize, Vec<Vec<TyKind>>>,
    drop_fns: &'a BTreeMap<usize, (DefId, TyKind, String)>,
    copy_structs: &'a BTreeSet<usize>,
    copy_enums: &'a BTreeSet<usize>,
    /// Shapes this function uses that the pure pipeline cannot lower yet;
    /// a non-empty list turns the whole lowering into an error (fail closed)
    /// instead of emitting ill-formed MIR.
    unsupported: Vec<String>,
    /// Source position of the trap-capable expression being lowered; the
    /// next statement or terminator consumes it.
    pending_span: Option<Span>,
}

impl<'a> PureMirBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        function: &Function,
        cfg: &CfgFunction,
        structs: &'a [StructDef],
        ctx: &'a CompileContext,
        enum_layouts: &'a BTreeMap<usize, Vec<Vec<TyKind>>>,
        drop_fns: &'a BTreeMap<usize, (DefId, TyKind, String)>,
        copy_structs: &'a BTreeSet<usize>,
        copy_enums: &'a BTreeSet<usize>,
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
        let mut locals = Vec::with_capacity(1 + cfg.params.len());
        locals.push(LocalDecl::new(
            function.returns,
            Mutability::Mut,
            LocalKind::ReturnPlace,
        ));

        let mut var_map = HashMap::new();
        for &(param_id, param_ty) in &cfg.params {
            let local_id = LocalId(locals.len() as u32);
            locals.push(
                LocalDecl::new(param_ty, Mutability::Mut, LocalKind::Arg)
                    .with_name(format!("v{param_id}")),
            );
            var_map.insert(param_id, (local_id, param_ty));
        }

        let mut blocks = Vec::with_capacity(cfg.blocks.len().max(1));
        let mut cfg_entry_bbs = Vec::with_capacity(cfg.blocks.len());
        for i in 0..cfg.blocks.len() {
            cfg_entry_bbs.push(BasicBlockId(i as u32));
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
            arg_count: cfg.params.len(),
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
            enum_layouts,
            drop_fns,
            copy_structs,
            copy_enums,
            unsupported: Vec::new(),
            pending_span: None,
        }
    }

    /// Copy types keep the source binding usable after a by-value use, so a
    /// moving position lowers to a plain copy for them.
    fn is_copy_ty(&self, ty: TyKind) -> bool {
        match ty {
            TyKind::Struct(id) => self.copy_structs.contains(&id),
            TyKind::Enum(_, id) => self.copy_enums.contains(&id),
            other => !other.owned(),
        }
    }

    fn new_block(&mut self) -> BasicBlockId {
        let id = BasicBlockId(self.blocks.len() as u32);
        self.blocks.push(BasicBlockData::default());
        id
    }

    fn fresh_temp(&mut self, ty: TyKind) -> LocalId {
        let id = LocalId(self.locals.len() as u32);
        self.locals
            .push(LocalDecl::new(ty, Mutability::Mut, LocalKind::Temp));
        id
    }

    fn ensure_var(&mut self, var_id: usize, ty: TyKind) -> (LocalId, TyKind) {
        if let Some(&existing) = self.var_map.get(&var_id) {
            return existing;
        }
        let local_id = LocalId(self.locals.len() as u32);
        let label = if var_id >= usize::MAX - 1_000_000 {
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

    fn push_stmt(&mut self, kind: StatementKind) {
        let statement = match self.pending_span.take() {
            Some(span) => MirStatement::with_span(kind, span),
            None => MirStatement::new(kind),
        };
        self.blocks[self.cur_bb.index()].statements.push(statement);
    }

    fn set_terminator(&mut self, kind: TerminatorKind) {
        let terminator = match self.pending_span.take() {
            Some(span) => Terminator::with_span(kind, span),
            None => Terminator::new(kind),
        };
        self.blocks[self.cur_bb.index()].terminator = Some(terminator);
    }

    /// Source position for a trap site: the runtime prints `ae:line:column`.
    fn span_at(&self, line: usize, column: usize) -> Span {
        Span {
            file: None,
            range: 0..0,
            line,
            column,
        }
    }

    fn assign_to_temp(&mut self, ty: TyKind, rvalue: Rvalue) -> LocalId {
        let temp = self.fresh_temp(ty);
        self.push_stmt(StatementKind::Assign(Place::from_local(temp), rvalue));
        temp
    }

    fn lower_cfg(&mut self, cfg: &CfgFunction) {
        for (idx, cfg_block) in cfg.blocks.iter().enumerate() {
            self.cur_bb = self.cfg_entry_bbs[idx];
            for stmt in &cfg_block.statements {
                self.lower_statement(stmt);
            }
            self.lower_terminator(&cfg_block.terminator);
        }
    }

    fn emit_intrinsic_call(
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

    fn assign_checked(
        &mut self,
        place: Place,
        expected_ty: TyKind,
        rvalue: Rvalue,
        actual_ty: TyKind,
    ) {
        if expected_ty == actual_ty {
            self.push_stmt(StatementKind::Assign(place, rvalue));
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
        }
    }

    /// The call operand for a builtin intrinsic. The id is a deterministic
    /// FNV-1a 32-bit hash in the high-bit range (never a source fn id); the
    /// name is recorded on the body so a backend emits the builtin.
    fn intrinsic_fn(&mut self, name: &str) -> Operand {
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
    fn record_fn_sig(&mut self, sig: usize) {
        if !self.fn_sigs_seen.contains_key(&sig)
            && let Some(signature) = self.ctx.fn_sig_checked(sig)
        {
            self.fn_sigs_seen.insert(sig, signature);
        }
    }
}
