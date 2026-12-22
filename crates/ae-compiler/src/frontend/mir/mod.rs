//! The mid-level intermediate representation: places, rvalues, and explicit
//! temporaries over the CFG (M2.2).
//!
//! The CFG (ADR-0191) keeps statements whole. MIR decomposes them: every
//! expression becomes a sequence of `Let`-shaped bindings of temporaries
//! ending in one rvalue, every container update becomes an explicit
//! operation on a place, and every branch keeps the CFG's terminators. This
//! is also the graph shared by the MIR printer and the default C emitter.

mod emission;
pub(super) use emission::{AssertCond, BlockEmission, CallArg, CallCallee, FieldValue, MirStmt, MirValue, StrBuiltinKind, StrOperand, StrReadOperand, TempExpr, VecElem};
mod lower;
mod opt;
mod print;
mod types;
mod validate;

use std::path::Path;
use std::rc::Rc;

use super::cfg::CfgTerminator;
use super::{CompileContext, Expr, Function, Kind, PackageImports, Statement, Type, loader};

pub(super) use self::types::expr_type;

enum Graph {
    Original,
    Optimized,
}

fn lower_with_drops(function: &Function, ctx: &CompileContext, graph: Graph) -> MirFunction {
    let mut body = lower::lower_function(function, ctx);
    if matches!(graph, Graph::Optimized) {
        opt::optimize_function(&mut body);
    }
    opt::elaborate_drops(&mut body);
    body
}

/// Pure MIR translates the original CFG and validates its own representation.
pub(super) fn lower_for_pure(function: &Function, ctx: &CompileContext) -> MirFunction {
    lower_with_drops(function, ctx, Graph::Original)
}

/// Only the validated graph can enter the legacy MIR printer and C pipeline.
pub(super) struct PreparedMir(MirFunction, Vec<BlockEmission>);

impl PreparedMir {
    pub(super) fn blocks(&self) -> impl Iterator<Item = (&MirBlock, &BlockEmission)> {
        self.0.blocks.iter().zip(&self.1)
    }

    pub(super) fn body(&self) -> &MirFunction {
        &self.0
    }
}

pub(super) fn prepare_function(function: &Function, ctx: &CompileContext) -> Result<PreparedMir, String> {
    let mut body = lower_with_drops(function, ctx, Graph::Optimized);
    validate::validate(&body, ctx)?;
    let emission = body.blocks.iter_mut().map(BlockEmission::prepare).collect::<Result<_, _>>()?;
    Ok(PreparedMir(body, emission))
}

pub(super) fn mir_path(path: &Path) -> Result<String, String> {
    mir_path_with_imports(path, &PackageImports::new())
}

pub(super) fn mir_path_with_imports(path: &Path, imports: &PackageImports) -> Result<String, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    let mut out = String::new();
    for file in &program.files {
        for function in file {
            let mir = prepare_function(function, &program.ctx)?;
            print::print_function(mir.body(), &mut out, &program.ctx);
        }
    }
    Ok(out)
}

#[derive(Debug)]
pub(super) struct MirFunction {
    pub(super) id: usize,
    pub(super) is_main: bool,
    pub(super) params: Vec<(usize, Type)>,
    pub(super) returns: Type,
    pub(super) blocks: Vec<MirBlock>,
}

#[derive(Debug)]
pub(super) struct MirBlock {
    pub(super) id: usize,
    // Preparation removes standalone releases after drop elaboration. Bindings are
    // the decomposed view optimizers and the printer consume; a statement
    // form whose decomposition is not complete yet keeps its whole shape
    // here, so the C backend can emit from this block graph without losing
    // an effect (M2.3).
    pub(super) statements: Vec<Statement>,
    pub(super) bindings: Vec<MirBinding>,
    pub(super) terminator: CfgTerminator,
}

// One decomposition step: a temporary (or a user variable) binds an rvalue.
// The result of the last binding of a statement feeds the statement's own
// effect (a call's result released at the statement's end, a print's
// operand, a store's value).
// The source span a lowered expression carried: the expression itself and,
// for the container-reading builtins, the base variable occurrence whose
// moved-value probe reports that position.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SourceSpan {
    pub(super) line: usize,
    pub(super) col: usize,
    pub(super) base_line: usize,
    pub(super) base_col: usize,
}

#[derive(Debug)]
pub(super) struct MirBinding {
    pub(super) target: MirPlace,
    pub(super) rvalue: MirRvalue,
    pub(super) span: SourceSpan,
    // Index of the statement in the block that lowered this binding. Effects
    // read only their own statement's bindings, so an unconvertible statement
    // never consumes or shadows another statement's binding.
    pub(super) owner: usize,
}

#[derive(Debug, Clone)]
pub(super) enum MirPlace {
    Local(usize, Type),
    Field(Box<MirPlace>, String, Type),
    Temp(usize, Type),
}

#[derive(Debug, Clone)]
pub(super) enum MirRvalue {
    Use(MirOperand),
    Binary(MirOperand, Kind, MirOperand, Type, usize, usize),
    ShortCircuit(MirOperand, Kind, Expr),
    Call(usize, Vec<MirOperand>, Type),
    FnCall(usize, Vec<MirOperand>, Type),
    FnExprCall(MirOperand, Vec<MirOperand>, Type),
    ClosureLit(usize),
    Intrinsic(&'static str, Vec<MirOperand>, Type),
    Aggregate(usize, Vec<MirRvalue>),
    AdtAggregate(&'static str, usize, usize, Vec<MirRvalue>),
    VecNew(Vec<MirRvalue>, Type, Type, usize, usize),
}

#[derive(Debug, Clone)]
pub(super) enum MirOperand {
    Place(MirPlace),
    Borrow { slot: usize, take_address: bool },
    FnPtr(usize),
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    Unit,
    Str(Rc<str>, usize, usize),
}

#[derive(Debug)]
pub(super) struct MirLowering<'a> {
    next_temp: usize,
    ctx: &'a CompileContext,
}

impl<'a> MirLowering<'a> {
    fn fresh(&mut self, ty: Type) -> MirPlace {
        let id = self.next_temp;
        self.next_temp += 1;
        MirPlace::Temp(id, ty)
    }
}
