//! Structural and type validation for legacy MIR graphs.

use std::collections::HashSet;

use super::opt::{collect_place_temps, collect_rvalue_temps};
use super::types::expr_type;
use super::{MirFunction, MirPlace, MirRvalue};
use crate::frontend::cfg::CfgTerminator;
use crate::frontend::context::TypeDisplay;
use crate::frontend::{CompileContext, IntTy, Type};

// Check block identity, successor references and the declared type of each
// call result before a consumer uses the optimized graph.
pub(in crate::frontend) fn validate(function: &MirFunction, ctx: &CompileContext) -> Result<(), String> {
    // Unreachable-block elimination leaves the surviving ids sparse, so a
    // target is valid when it names a surviving block, not when it indexes
    // the block vector.
    let ids: HashSet<usize> = function.blocks.iter().map(|block| block.id).collect();
    if function.blocks.first().map(|block| block.id) != Some(0) || ids.len() != function.blocks.len() {
        return Err(format!("internal: fn #{} has a missing entry block or duplicate block IDs", function.id));
    }
    let mut all_temps = HashSet::new();
    let mut defined = HashSet::new();
    let mut used = HashSet::new();
    for block in &function.blocks {
        defined.clear();
        for binding in &block.bindings {
            used.clear();
            collect_rvalue_temps(&binding.rvalue, &mut used);
            if let MirPlace::Field(base, ..) = &binding.target {
                collect_place_temps(base, &mut used);
            }
            if let Some(id) = used.difference(&defined).min() {
                return Err(format!(
                    "internal: fn #{} block {} uses undefined temporary t{id}",
                    function.id, block.id,
                ));
            }
            if let MirPlace::Temp(id, _) = binding.target {
                if !all_temps.insert(id) {
                    return Err(format!("internal: fn #{} defines temporary t{id} twice", function.id));
                }
                defined.insert(id);
            }

            let returns = match &binding.rvalue {
                MirRvalue::Call(_, _, ty) | MirRvalue::FnCall(_, _, ty) => ty,
                _ => continue,
            };
            let target = match &binding.target {
                MirPlace::Local(_, ty) | MirPlace::Field(_, _, ty) | MirPlace::Temp(_, ty) => ty,
            };
            if target != returns {
                return Err(format!(
                    "internal: fn #{} block {} assigns a call result of type {} to a place of type {}",
                    function.id, block.id, returns.name(ctx), target.name(ctx),
                ));
            }
        }
        match &block.terminator {
            CfgTerminator::Goto(target) => if !ids.contains(target) { return Err(format!("internal: fn #{} block {} branches to missing block {}", function.id, block.id, target)); },
            CfgTerminator::Branch(condition, yes, no) => {
                if expr_type(condition, ctx) != Type::Bool {
                    return Err(format!("internal: fn #{} block {} has a non-boolean branch condition", function.id, block.id));
                }
                if !ids.contains(yes) || !ids.contains(no) {
                    return Err(format!("internal: fn #{} block {} branches to missing blocks", function.id, block.id));
                }
            }
            CfgTerminator::Switch(_, _, _, targets, default) => {
                for (_, t) in targets {
                    if !ids.contains(t) {
                        return Err(format!("internal: fn #{} switch target missing", function.id));
                    }
                }
                if let Some(d) = default
                    && !ids.contains(d)
                {
                    return Err(format!("internal: fn #{} switch default target missing", function.id));
                }
            }
            CfgTerminator::Return(value) if expr_type(value, ctx) != function.returns => {
                return Err(format!(
                    "internal: fn #{} block {} returns {}, expected {}",
                    function.id, block.id, expr_type(value, ctx).name(ctx), function.returns.name(ctx),
                ));
            }
            CfgTerminator::Exit(code) if expr_type(code, ctx) != Type::Int(IntTy::I64) => {
                return Err(format!("internal: fn #{} block {} exits with a non-i64 value", function.id, block.id));
            }
            CfgTerminator::Return(_) | CfgTerminator::Exit(_) | CfgTerminator::Unreachable => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod validation_tests {
    use super::super::{MirBinding, MirBlock, MirFunction, MirOperand, MirPlace, MirRvalue};
    use super::validate;
    use crate::frontend::cfg::CfgTerminator;
    use crate::frontend::{CompileContext, Expr, IntTy, Type};

    #[test]
    fn rejects_a_call_result_with_the_wrong_destination_type() {
        let mut function = MirFunction {
            id: 0,
            is_main: false,
            params: vec![],
            returns: Type::Int(IntTy::I64),
            blocks: vec![MirBlock {
                id: 0,
                statements: vec![],
                bindings: vec![MirBinding {
                    span: crate::frontend::mir::SourceSpan::default(),
                    owner: 0,
                    target: MirPlace::Temp(0, Type::Int(IntTy::I64)),
                    rvalue: MirRvalue::Call(1, vec![], Type::Bool),
                }],
                terminator: CfgTerminator::Return(Expr::Number(0)),
            }],
        };
        let error = validate(&function, &CompileContext::new()).unwrap_err();
        assert!(error.contains("call result of type bool to a place of type i64"), "{error}");
        function.blocks[0].bindings[0].target = MirPlace::Temp(0, Type::Bool);
        assert!(validate(&function, &CompileContext::new()).is_ok());
    }

    #[test]
    fn rejects_a_temporary_used_before_its_definition() {
        let mut function = MirFunction {
            id: 0,
            is_main: false,
            params: vec![],
            returns: Type::Int(IntTy::I64),
            blocks: vec![MirBlock {
                id: 0,
                statements: vec![],
                bindings: vec![
                    MirBinding {
                        span: crate::frontend::mir::SourceSpan::default(),
                        owner: 0,
                        target: MirPlace::Temp(1, Type::Int(IntTy::I64)),
                        rvalue: MirRvalue::Use(MirOperand::Place(MirPlace::Temp(0, Type::Int(IntTy::I64)))),
                    },
                    MirBinding {
                        span: crate::frontend::mir::SourceSpan::default(),
                        owner: 0,
                        target: MirPlace::Temp(0, Type::Int(IntTy::I64)),
                        rvalue: MirRvalue::Use(MirOperand::Int(42)),
                    },
                ],
                terminator: CfgTerminator::Return(Expr::Number(0)),
            }],
        };
        let error = validate(&function, &CompileContext::new()).unwrap_err();
        assert!(error.contains("uses undefined temporary t0"), "{error}");
        function.blocks[0].bindings.swap(0, 1);
        assert!(validate(&function, &CompileContext::new()).is_ok());
    }

    #[test]
    fn rejects_terminators_with_wrong_operand_types() {
        let mut function = MirFunction {
            id: 0,
            is_main: false,
            params: vec![],
            returns: Type::Int(IntTy::I64),
            blocks: vec![MirBlock {
                id: 0,
                statements: vec![],
                bindings: vec![],
                terminator: CfgTerminator::Return(Expr::BoolLit(false)),
            }],
        };
        assert!(validate(&function, &CompileContext::new()).unwrap_err().contains("returns bool, expected i64"));
        function.blocks[0].terminator = CfgTerminator::Exit(Expr::BoolLit(false));
        assert!(validate(&function, &CompileContext::new()).unwrap_err().contains("exits with a non-i64 value"));
        function.blocks[0].terminator = CfgTerminator::Exit(Expr::Number(0));
        assert!(validate(&function, &CompileContext::new()).is_ok());
    }
}
