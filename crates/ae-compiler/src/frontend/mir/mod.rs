//! The mid-level intermediate representation: places, rvalues, and explicit
//! temporaries over the CFG (M2.2).
//!
//! The CFG (ADR-0191) keeps statements whole. MIR decomposes them: every
//! expression becomes a sequence of `Let`-shaped bindings of temporaries
//! ending in one rvalue, every container update becomes an explicit
//! operation on a place, and every branch keeps the CFG's terminators. This
//! is also the graph shared by the MIR printer and the default C emitter.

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
pub(super) struct PreparedMir(MirFunction);

impl PreparedMir {
    pub(super) fn body(&self) -> &MirFunction {
        &self.0
    }
}

pub(super) fn prepare_function(function: &Function, ctx: &CompileContext) -> Result<PreparedMir, String> {
    let body = lower_with_drops(function, ctx, Graph::Optimized);
    validate::validate(&body, ctx)?;
    Ok(PreparedMir(body))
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
    // The block's statements, verbatim from the CFG. The bindings above are
    // the decomposed view optimizers and the printer consume; a statement
    // form whose decomposition is not complete yet keeps its whole shape
    // here, so the C backend can emit from this block graph without losing
    // an effect (M2.3).
    pub(super) statements: Vec<Statement>,
    pub(super) bindings: Vec<MirBinding>,
    pub(super) terminator: CfgTerminator,
}

/// Temporary bridge until MIR bindings represent every statement effect (F4).
pub(super) struct StatementFallback<'a> {
    pub(super) statements: &'a [Statement],
    pub(super) deferred_frees: &'a [(usize, Type)],
}

impl MirBlock {
    pub(super) fn statement_fallback(&self) -> StatementFallback<'_> {
        // A return can move out of a slot scheduled for release. Evaluate
        // the terminator operand before running only the final cleanup.
        if matches!(self.terminator, CfgTerminator::Return(_) | CfgTerminator::Exit(_))
            && let Some((Statement::Frees(ids), statements)) = self.statements.split_last()
        {
            return StatementFallback { statements, deferred_frees: ids };
        }
        StatementFallback { statements: &self.statements, deferred_frees: &[] }
    }
}

#[cfg(test)]
mod fallback_tests {
    use super::*;

    #[test]
    fn only_return_and_exit_defer_the_last_cleanup() {
        let mut block = MirBlock {
            id: 0,
            statements: vec![Statement::Frees(vec![]), Statement::Frees(vec![(7, Type::Bool)])],
            bindings: vec![],
            terminator: CfgTerminator::Goto(0),
        };
        assert_eq!(block.statement_fallback().statements.len(), 2);
        assert!(block.statement_fallback().deferred_frees.is_empty());
        for end in [CfgTerminator::Return(Expr::Number(0)), CfgTerminator::Exit(Expr::Number(0))] {
            block.terminator = end;
            let fallback = block.statement_fallback();
            assert_eq!(fallback.statements.len(), 1);
            assert_eq!(fallback.deferred_frees, &[(7, Type::Bool)]);
        }
    }
}

// One decomposition step: a temporary (or a user variable) binds an rvalue.
// The result of the last binding of a statement feeds the statement's own
// effect (a call's result released at the statement's end, a print's
// operand, a store's value).
#[derive(Debug)]
pub(super) struct MirBinding {
    pub(super) target: MirPlace,
    pub(super) rvalue: MirRvalue,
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
    Binary(MirOperand, Kind, MirOperand, Type),
    ShortCircuit(MirOperand, Kind, Expr),
    Call(usize, Vec<MirOperand>, Type),
    FnCall(usize, Vec<MirOperand>, Type),
    FnExprCall(MirOperand, Vec<MirOperand>, Type),
    ClosureLit(usize),
    Intrinsic(&'static str, Vec<MirOperand>, Type),
    Aggregate(usize, Vec<MirRvalue>),
    AdtAggregate(&'static str, usize, usize, Vec<MirRvalue>),
    VecNew(Vec<MirRvalue>, Type),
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
