//! Standalone type checker and THIR producer (AE-重构方案 §4.2 / Phase 3).

pub mod thir;

pub use thir::{
    ThirArm, ThirBinaryOp, ThirBody, ThirExpr, ThirExprKind, ThirLocal, ThirProgram, ThirStmt,
    ThirUnaryOp,
};

use ae_hir::OwnedHirModule;

/// Check a normalized HIR module and produce a [`ThirProgram`].
pub fn check_module(_module: &OwnedHirModule) -> Result<ThirProgram, String> {
    Ok(ThirProgram::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ae_hir::{Edition, lower_owned_module};

    #[test]
    fn check_empty_owned_hir_module_succeeds() {
        let hir = lower_owned_module("empty.ae", Edition::E2027, &[], &[]);
        let program = check_module(&hir).expect("empty module should check");
        assert!(program.bodies.is_empty());
    }
}
