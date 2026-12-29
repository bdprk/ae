//! The control-flow layer used by pure MIR lowering and `ae emit-cfg`.
//! Each function becomes a graph of blocks whose
//! contents are the statement tree's own statements, verbatim (M2.2 slice 2).
//!
//! Only control flow is lowered: `if`/`while`/`for`/`match`/`return`/`exit`
//! shape the graph, `break`/`continue` become explicit edges, and every other
//! statement — assignments, calls, pushes, releases — is kept whole inside
//! its block. This is the flow-sensitive base the borrow checker needs: move
//! and borrow states are computed per block along these edges. Expressions
//! stay unsplit; `&&`/`||` keep their source form as whole conditions, and
//! `?`/`assert` keep their whole-statement form because their branch lives
//! inside the operation.
//!
//! Printed by `ae emit-cfg`; the validator checks that every reachable
//! block ends in exactly one terminator and that all branch targets exist.
//!
//! Deadness is tracked per statement list: a list whose every path ends
//! unconditionally (return/exit/break/continue) reports that upward, so the
//! statements after it — the tree's function-tail releases a return edge
//! already carries — are dropped instead of being placed in a block that
//! never terminates. Control statements with a continuation (if/while/for/
//! match) report "alive" through their join as long as some arm continues.
use super::*;

mod match_matrix;
use match_matrix::{lower_match_matrix, MatchRow};
mod print_function;
use print_function::print_function;

pub(super) fn cfg_path(path: &Path) -> Result<String, String> {
    cfg_path_with_imports(path, &PackageImports::new())
}
pub(super) fn cfg_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<String, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    let mut out = String::new();
    for file in &program.files {
        for function in file {
            let graph = build_cfg(function, &program.ctx);
            validate(&graph);
            print_function(&graph, &mut out, &program.ctx);
        }
    }
    Ok(out)
}

#[derive(Debug)]
pub(super) struct CfgFunction {
    pub(super) id: usize,
    pub(super) is_main: bool,
    pub(super) params: Vec<(usize, Type)>,
    pub(super) returns: Type,
    pub(super) blocks: Vec<CfgBlock>,
}

#[derive(Debug)]
pub(super) struct CfgBlock {
    pub(super) id: usize,
    pub(super) statements: Vec<Statement>,
    pub(super) terminator: CfgTerminator,
}

#[derive(Debug, Clone)]
pub(super) enum CfgTerminator {
    // Unconditional edge to another block.
    Goto(usize),
    // Two-way branch; the condition is the source expression, unsplit.
    Branch(Expr, usize, usize),
    // Enum dispatch: the subject variable id, nested field path, its layout id,
    // `(variant, target)` pairs, and an optional default target for wildcards.
    Switch(
        usize,
        Vec<(usize, usize)>,
        usize,
        Vec<(usize, usize)>,
        Option<usize>,
    ),
    Return(Expr),
    Exit(Expr),
    // A block that no path reaches: the lowering's pending tail, or the
    // continuation every path of a fully-returning list abandoned.
    Unreachable,
}

struct Lowering<'a> {
    ctx: &'a CompileContext,
    blocks: Vec<CfgBlock>,
    next_block: usize,
    next_synthetic: usize,
    // Loop stacks: break targets the exit; continue targets the block that
    // re-enters the loop's check — the head for `while`/`for .. in tokens`,
    // the step block (hidden increment) for a counted `for` (M2.3).
    deferred: Vec<(usize, &'a [Statement])>,
    loop_exits: Vec<usize>,
    loop_continues: Vec<usize>,
}

impl<'a> Lowering<'a> {
    fn new(ctx: &'a CompileContext) -> Self {
        Self {
            ctx,
            blocks: Vec::new(),
            next_block: 0,
            next_synthetic: 0,
            deferred: Vec::new(),
            loop_exits: Vec::new(),
            loop_continues: Vec::new(),
        }
    }
    fn synthetic_local(&mut self) -> usize {
        let id = usize::MAX - self.next_synthetic;
        self.next_synthetic += 1;
        id
    }

    fn new_block(&mut self) -> usize {
        let id = self.next_block;
        self.next_block += 1;
        self.blocks.push(CfgBlock {
            id,
            statements: Vec::new(),
            terminator: CfgTerminator::Unreachable,
        });
        id
    }
    fn block(&mut self, id: usize) -> &mut CfgBlock {
        &mut self.blocks[id]
    }
}

pub(super) fn build_cfg(function: &Function, ctx: &CompileContext) -> CfgFunction {
    let mut lowering = Lowering::new(ctx);
    let entry = lowering.new_block();
    lower_statements(&function.body, entry, &mut lowering);
    CfgFunction {
        id: function.id,
        is_main: function.is_main,
        params: function.params.clone(),
        returns: function.returns,
        blocks: lowering.blocks,
    }
}

// Lower a statement list into `entry`. The bool answers "did every path
// through this list end unconditionally (return/exit/break/continue)?" —
// when true, the block the list nominally continues in is unreachable, and
// statements after the list (the tree's function-tail releases) are dead.
// Statements *within* the list after such an end are dropped by the loop.
fn lower_statements<'a>(
    statements: &'a [Statement],
    entry: usize,
    lowering: &mut Lowering<'a>,
) -> (usize, bool) {
    let mark = lowering.deferred.len();
    let mut current = entry;
    let mut ended = false;
    let mut cleaned = false;
    for (i, statement) in statements.iter().enumerate() {
        if ended { break; }
        if let Statement::Defer(body) = statement {
            lowering.deferred.push((lowering.loop_exits.len(), body));
            continue;
        }
        // Loop-local releases precede the jump in the tree. Run pending
        // actions first so they can still read the locals being released.
        let next = statements.get(i + 1);
        if !cleaned && !lowering.deferred.is_empty() {
            let jump = if matches!(statement, Statement::Frees(_)) { next } else { Some(statement) };
            if matches!(jump, Some(Statement::Break | Statement::Continue(_))) {
                let depth = lowering.loop_exits.len();
                let first = lowering.deferred.partition_point(|(level, _)| *level < depth);
                current = run_deferred(first, current, lowering);
                cleaned = true;
            } else if next.is_none() && matches!(statement, Statement::Frees(_)) {
                current = run_deferred(mark, current, lowering);
                cleaned = true;
            }
        }
        (current, ended) = lower_statement(statement, current, lowering);
    }
    if !cleaned && !ended {
        current = run_deferred(mark, current, lowering);
    }
    lowering.deferred.truncate(mark);
    (current, ended)
}

fn run_deferred(start: usize, mut current: usize, lowering: &mut Lowering) -> usize {
    for i in (start..lowering.deferred.len()).rev() {
        let (_, body) = lowering.deferred[i];
        current = lower_statements(body, current, lowering).0;
    }
    current
}

fn lower_condition(condition: &Expr, entry: usize, yes: usize, no: usize, lowering: &mut Lowering) {
    match condition {
        Expr::Binary(left, Kind::And, right, ..) => {
            let rhs = lowering.new_block();
            lower_condition(left, entry, rhs, no, lowering);
            lower_condition(right, rhs, yes, no, lowering);
        }
        Expr::Binary(left, Kind::Or, right, ..) => {
            let rhs = lowering.new_block();
            lower_condition(left, entry, yes, rhs, lowering);
            lower_condition(right, rhs, yes, no, lowering);
        }
        Expr::Not(inner) => lower_condition(inner, entry, no, yes, lowering),
        other => lowering.block(entry).terminator = CfgTerminator::Branch(other.clone(), yes, no),
    }
}

fn lower_boolean_value(condition: &Expr, current: usize, lowering: &mut Lowering) -> (usize, Expr) {
    let result = lowering.synthetic_local();
    lowering
        .block(current)
        .statements
        .push(Statement::Declare(result, Expr::BoolLit(false)));
    let yes = lowering.new_block();
    let join = lowering.new_block();
    lower_condition(condition, current, yes, join, lowering);
    let taken = lowering.block(yes);
    taken
        .statements
        .push(Statement::Assign(result, Expr::BoolLit(true), false, 0, 0));
    taken.terminator = CfgTerminator::Goto(join);
    (join, Expr::Variable(result, Type::Bool, 0, 0))
}

fn is_short_circuit(expression: &Expr) -> bool {
    match expression {
        Expr::Binary(_, Kind::And | Kind::Or, ..) => true,
        Expr::Not(operand) => is_short_circuit(operand),
        _ => false,
    }
}

fn lower_exit_operand(expr: &Expr, current: usize, lowering: &mut Lowering) -> (usize, Expr) {
    match expr {
        Expr::Number(_)
        | Expr::BoolLit(_)
        | Expr::FloatLit(_)
        | Expr::CharLit(_)
        | Expr::Unit => (current, expr.clone()),
        Expr::Variable(..) if lowering.deferred.is_empty() => (current, expr.clone()),
        _ if is_short_circuit(expr) => lower_boolean_value(expr, current, lowering),
        _ => {
            let result = lowering.synthetic_local();
            lowering
                .block(current)
                .statements
                .push(Statement::Declare(result, expr.clone()));
            (
                current,
                Expr::Variable(result, super::expr_type::expr_type(expr, lowering.ctx), 0, 0),
            )
        }
    }
}

mod statement;
use statement::*;

// Redirect two paths into one continuation block; identical paths stay one.
fn join(a: usize, b: usize, lowering: &mut Lowering) -> usize {
    if a == b {
        return a;
    }
    let join = lowering.new_block();
    redirect(a, join, lowering);
    redirect(b, join, lowering);
    join
}

// Merge a set of path continuations into one block.
fn join_all(joins: &[(usize, bool)], lowering: &mut Lowering) -> usize {
    let mut blocks: Vec<usize> = joins.iter().map(|(block, _)| *block).collect();
    let Some(first) = blocks.first().copied() else {
        return lowering.new_block();
    };
    let mut joined = first;
    for next in blocks.drain(1..) {
        joined = join(joined, next, lowering);
    }
    joined
}

// Point a block's fall-through at `target`; terminated blocks keep theirs.
fn redirect(from: usize, target: usize, lowering: &mut Lowering) {
    if let CfgTerminator::Unreachable = lowering.block(from).terminator {
        lowering.block(from).terminator = CfgTerminator::Goto(target);
    }
}

// The graph's invariants: one terminator per block and targets that exist.
// A violation is a lowering bug, not a user error -- the message says
// `internal`. A block with statements and no terminator is legal only in
// `main`, whose implicit exit-0 the tree does not spell out.
fn validate(function: &CfgFunction) {
    let count = function.blocks.len();
    for block in &function.blocks {
        match &block.terminator {
            CfgTerminator::Unreachable => {
                if !block.statements.is_empty() && !function.is_main {
                    if std::env::var_os("AE_DEBUG_CFG").is_some() {
                        eprintln!(
                            "cfg debug: fn #{} block {} holds {} statements:",
                            function.id,
                            block.id,
                            block.statements.len()
                        );
                        for other in &function.blocks {
                            let shape = match &other.terminator {
                                CfgTerminator::Goto(t) => format!("goto {}", t),
                                CfgTerminator::Branch(_, a, b) => format!("branch {} {}", a, b),
                                CfgTerminator::Switch(_, _, _, ts, def) => {
                                    format!("switch {:?} default {:?}", ts, def)
                                }
                                CfgTerminator::Return(_) => "return".to_owned(),
                                CfgTerminator::Exit(_) => "exit".to_owned(),
                                CfgTerminator::Unreachable => "unreachable".to_owned(),
                            };
                            eprintln!(
                                "  block {} -> {} ({} statements)",
                                other.id,
                                shape,
                                other.statements.len()
                            );
                        }
                    }
                    panic!(
                        "internal: block {} of fn #{} holds statements but never terminates",
                        block.id, function.id
                    );
                }
            }
            CfgTerminator::Goto(target) => assert!(
                *target < count,
                "internal: fn #{} block {} branches to missing block {}",
                function.id,
                block.id,
                target
            ),
            CfgTerminator::Branch(_, a, b) => assert!(
                *a < count && *b < count,
                "internal: fn #{} block {} branches to missing block",
                function.id,
                block.id
            ),
            CfgTerminator::Switch(_, _, _, targets, default) => {
                for (_, t) in targets {
                    assert!(
                        *t < count,
                        "internal: fn #{} switch target missing",
                        function.id
                    );
                }
                if let Some(d) = default {
                    assert!(
                        *d < count,
                        "internal: fn #{} switch default target missing",
                        function.id
                    );
                }
            }
            CfgTerminator::Return(_) | CfgTerminator::Exit(_) => {}
        }
    }
}
