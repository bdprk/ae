//! The mid-level intermediate representation: places, rvalues, and explicit
//! temporaries over the CFG (M2.2).
//!
//! The CFG (ADR-0191) keeps statements whole. MIR decomposes them: every
//! expression becomes a sequence of `Let`-shaped bindings of temporaries
//! ending in one rvalue, every container update becomes an explicit
//! operation on a place, and every branch keeps the CFG's terminators. This
//! is the shape the optimizers (constant propagation, inlining, bounds-check
//! elimination) and the UB-interpreting interpreter operate on; the C
//! backend continues to consume the statement tree until the MIR backend
//! lands, so this module's contract is "every accepted program lowers, and
//! the printer shows it".

mod lower;
mod opt;
mod print;
mod types;
mod validate;

use std::path::Path;
use std::rc::Rc;

use super::cfg::CfgTerminator;
use super::{CompileContext, Expr, Kind, PackageImports, Statement, Type, loader};

pub(super) use self::lower::lower_function;
pub(super) use self::opt::{elaborate_drops, optimize_function};
pub(super) use self::types::expr_type;
pub(super) use self::validate::validate;

pub(super) fn mir_path(path: &Path) -> Result<String, String> {
    mir_path_with_imports(path, &PackageImports::new())
}

pub(super) fn mir_path_with_imports(path: &Path, imports: &PackageImports) -> Result<String, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    let mut out = String::new();
    for file in &program.files {
        for function in file {
            let mut mir = lower_function(function, &program.ctx);
            optimize_function(&mut mir);
            // The printed graph is the one the C backend ships, releases
            // included (M2.4), so `emit-mir` shows exactly which drops
            // survived elaboration.
            elaborate_drops(&mut mir);
            validate(&mir, &program.ctx)?;
            print::print_function(&mir, &mut out, &program.ctx);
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
