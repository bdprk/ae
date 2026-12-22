//! Deterministic textual formatting for legacy MIR functions.

use super::{MirFunction, MirOperand, MirPlace, MirRvalue};
use crate::frontend::cfg::CfgTerminator;
use crate::frontend::context::TypeDisplay;
use crate::frontend::{CompileContext, Expr, tree};

pub(super) fn print_function(function: &MirFunction, out: &mut String, ctx: &CompileContext) {
    let name = if function.is_main { "main".to_owned() } else { format!("#{}", function.id) };
    let params = function.params.iter().map(|(id, t)| format!("v{}: {}", id, t.name(ctx))).collect::<Vec<_>>().join(", ");
    out.push_str(&format!("fn {}({}) -> {} ({} blocks)\n", name, params, function.returns.name(ctx), function.blocks.len()));
    for block in &function.blocks {
        out.push_str(&format!("  block {}:\n", block.id));
        for binding in &block.bindings {
            let mut text = String::new();
            print_place(&binding.target, &mut text, ctx);
            text.push_str(" = ");
            print_rvalue(&binding.rvalue, &mut text, ctx);
            out.push_str(&format!("    {}\n", text));
        }
        let tail = match &block.terminator {
            CfgTerminator::Goto(target) => format!("goto block {}", target),
            CfgTerminator::Branch(cond, a, b) => format!("branch {} -> then block {} else block {}", mir_text(cond, ctx), a, b),
            CfgTerminator::Switch(subject, _, _, targets, default) => format!(
                "switch v{} -> {}{}",
                subject,
                targets.iter().map(|(v, t)| format!("v{v}: block {t}")).collect::<Vec<_>>().join(", "),
                default.map(|d| format!(", default: block {d}")).unwrap_or_default(),
            ),
            CfgTerminator::Return(expr) => format!("return {}", mir_text(expr, ctx)),
            CfgTerminator::Exit(code) => format!("exit {}", mir_text(code, ctx)),
            CfgTerminator::Unreachable if function.is_main => "implicit exit (main)".to_owned(),
            CfgTerminator::Unreachable => "unreachable".to_owned(),
        };
        out.push_str(&format!("    {}\n", tail));
    }
}

fn mir_text(expr: &Expr, ctx: &CompileContext) -> String {
    tree::expression_text(expr, ctx)
}

fn print_place(place: &MirPlace, out: &mut String, ctx: &CompileContext) {
    match place {
        MirPlace::Local(id, ty) => out.push_str(&format!("v{} ({})", id, ty.name(ctx))),
        MirPlace::Temp(id, ty) => out.push_str(&format!("t{} ({})", id, ty.name(ctx))),
        MirPlace::Field(base, fname, ty) => {
            print_place(base, out, ctx);
            out.push_str(&format!(".{} ({})", fname, ty.name(ctx)));
        }
    }
}

fn print_operand(operand: &MirOperand, out: &mut String, ctx: &CompileContext) {
    match operand {
        MirOperand::Place(place) => print_place(place, out, ctx),
        MirOperand::Int(n) => out.push_str(&n.to_string()),
        // Debug formatting keeps the decimal point: `4.0` prints as `4.0`,
        // not `4`, which would read as an integer operand.
        MirOperand::Float(x) => out.push_str(&format!("{x:?}")),
        MirOperand::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        MirOperand::Char(c) => out.push_str(&format!("{c:?}")),
        MirOperand::Unit => out.push_str("()"),
        MirOperand::Borrow { slot, take_address } => {
            let operation = if *take_address { "address_of" } else { "forward_borrow" };
            out.push_str(&format!("{operation}(v{slot})"));
        }
        MirOperand::FnPtr(id) => out.push_str(&format!("fnptr#{id}")),
        MirOperand::Str(text, line, col) => out.push_str(&format!("{:?} @{}:{}", text, line, col)),
    }
}

fn print_rvalue(rvalue: &MirRvalue, out: &mut String, ctx: &CompileContext) {
    match rvalue {
        MirRvalue::Use(operand) => print_operand(operand, out, ctx),
        MirRvalue::ShortCircuit(lhs, op, rhs) => {
            print_operand(lhs, out, ctx);
            out.push_str(&format!(" {} lazy {{ {} }} -> bool", tree::operator_text(op), mir_text(rhs, ctx)));
        }
        MirRvalue::Binary(a, op, b, ty, ..) => {
            print_operand(a, out, ctx);
            out.push(' ');
            out.push_str(tree::operator_text(op));
            out.push(' ');
            print_operand(b, out, ctx);
            out.push_str(&format!(" -> {}", ty.name(ctx)));
        }
        MirRvalue::Call(id, args, ret) => {
            out.push_str(&format!("fn#{}(", id));
            print_operands(args, out, ctx);
            out.push_str(&format!(") -> {}", ret.name(ctx)));
        }
        MirRvalue::FnCall(id, args, ret) => {
            out.push_str(&format!("v{}(", id));
            print_operands(args, out, ctx);
            out.push_str(&format!(") -> {}", ret.name(ctx)));
        }
        MirRvalue::FnExprCall(callee, args, ret) => {
            print_operand(callee, out, ctx);
            out.push('(');
            print_operands(args, out, ctx);
            out.push_str(&format!(") -> {}", ret.name(ctx)));
        }
        MirRvalue::ClosureLit(id) => {
            out.push_str(&format!("closure#{}", id));
        }
        // Keep the literal temporary's existing textual MIR representation.
        MirRvalue::Intrinsic("print_scalar", args, _) if args.len() == 1 => {
            print_operand(&args[0], out, ctx);
        }
        MirRvalue::Intrinsic(name, args, ret) => {
            out.push_str(&format!("{}(", name));
            print_operands(args, out, ctx);
            out.push_str(&format!(") -> {}", ret.name(ctx)));
        }
        MirRvalue::Aggregate(sid, values) => {
            out.push_str(&format!("struct #{} {{ ", sid));
            for (index, value) in values.iter().enumerate() {
                if index > 0 { out.push_str(", "); }
                print_rvalue(value, out, ctx);
            }
            out.push_str(" }");
        }
        MirRvalue::AdtAggregate(name, eid, vidx, values) => {
            out.push_str(&format!("{}#{}::variant#{}(", name, eid, vidx));
            for (index, value) in values.iter().enumerate() {
                if index > 0 { out.push_str(", "); }
                print_rvalue(value, out, ctx);
            }
            out.push(')');
        }
        MirRvalue::VecNew(values, ty, ..) => {
            out.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 { out.push_str(", "); }
                print_rvalue(value, out, ctx);
            }
            out.push_str(&format!("] ({})", ty.name(ctx)));
        }
    }
}

fn print_operands(args: &[MirOperand], out: &mut String, ctx: &CompileContext) {
    for (index, arg) in args.iter().enumerate() {
        if index > 0 { out.push_str(", "); }
        print_operand(arg, out, ctx);
    }
}
