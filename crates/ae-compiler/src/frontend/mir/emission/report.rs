
//! The statement-kind inventory that still uses the structured-tree fallback
//! and the `AE_MIR_FALLBACK_REPORT=1` counter that tracks it
//! (constitution section 4).

use super::super::Statement;
use crate::frontend::{Expr, Printed};

// Statement shapes that still reach the C backend through the structured
// tree fallback. `AE_MIR_FALLBACK_REPORT=1` prints one line per occurrence so
// the pure-MIR convergence (constitution section 4) can be tracked by count.
pub(super) fn statement_kind(stmt: &Statement) -> &'static str {
    match stmt {
        Statement::Return(..) => "Return",
        Statement::ReturnField { .. } => "ReturnField",
        Statement::Declare(..) => "Declare",
        Statement::DeclareFromField { .. } => "DeclareFromField",
        Statement::DeclareFromElement { .. } => "DeclareFromElement",
        Statement::Array(..) => "Array",
        Statement::Assign(..) => "Assign",
        Statement::AssignFromField { .. } => "AssignFromField",
        Statement::Store(..) => "Store",
        Statement::Sort(..) => "Sort",
        Statement::Reverse(..) => "Reverse",
        Statement::VecSwap(..) => "VecSwap",
        Statement::VecInsert(..) => "VecInsert",
        Statement::VecRemoveAt(..) => "VecRemoveAt",
        Statement::StrVecPush(..) => "StrVecPush",
        Statement::StrVecPop(..) => "StrVecPop",
        Statement::StrVecStore(..) => "StrVecStore",
        Statement::GVecPush(..) => "GVecPush",
        Statement::GVecPop(..) => "GVecPop",
        Statement::GVecStore(..) => "GVecStore",
        Statement::SliceStore(..) => "SliceStore",
        Statement::FieldStore(..) => "FieldStore",
        Statement::Print(..) => "Print",
        Statement::Assert(..) => "Assert",
        Statement::If(..) => "If",
        Statement::While(..) => "While",
        Statement::For(..) => "For",
        Statement::ForTokens(..) => "ForTokens",
        Statement::ResetTokens(..) => "ResetTokens",
        Statement::AdvanceTokens(..) => "AdvanceTokens",
        Statement::Match(..) => "Match",
        Statement::BindPayload(..) => "BindPayload",
        Statement::TakePropagationPayload(..) => "TakePropagationPayload",
        Statement::MapPut(..) => "MapPut",
        Statement::Propagate(..) => "Propagate",
        Statement::Break => "Break",
        Statement::Continue(..) => "Continue",
        Statement::Exit(..) => "Exit",
        Statement::Frees(..) => "Frees",
        Statement::Unsafe(..) => "Unsafe",
        Statement::PtrStore(..) => "PtrStore",
        Statement::AtomicStore(..) => "AtomicStore",
        Statement::SharedSet(..) => "SharedSet",
        Statement::ChanClose(..) => "ChanClose",
        Statement::TaskSpawn(..) => "TaskSpawn",
        Statement::TaskYield => "TaskYield",
        Statement::ScopeSpawn(..) => "ScopeSpawn",
        Statement::PoolSpawn(..) => "PoolSpawn",
        Statement::VecPushField(..) => "VecPushField",
        Statement::VecPopField(..) => "VecPopField",
        Statement::VecStoreField(..) => "VecStoreField",
        Statement::VecSortField(..) => "VecSortField",
    }
}

// Coarse source shape of a value-producing statement, so the fallback report
// says which construct still needs a MIR effect.
pub(super) fn expr_kind(expr: &Expr) -> &'static str {
    match expr {
        Expr::Number(_) => "Number",
        Expr::FloatLit(_) => "FloatLit",
        Expr::BoolLit(_) => "BoolLit",
        Expr::CharLit(_) => "CharLit",
        Expr::StrLit(..) => "StrLit",
        Expr::Variable(..) => "Variable",
        Expr::Binary(..) => "Binary",
        Expr::Call(..) => "Call",
        Expr::FnCall(..) => "FnCall",
        Expr::Field(..) => "Field",
        Expr::StructLit(..) => "StructLit",
        Expr::EnumLit(..) => "EnumLit",
        Expr::VecLit(..) => "VecLit",
        Expr::Index(..) => "Index",
        Expr::VecIndex(..) => "VecIndex",
        _ => "Other",
    }
}

pub(super) fn report_fallback(stmt: &Statement) {
    if std::env::var_os("AE_MIR_FALLBACK_REPORT").is_none() {
        return;
    }
    let detail = match stmt {
        Statement::Declare(_, expr) | Statement::Assign(_, expr, _) | Statement::Print(Printed::Expr(expr)) => {
            let kind = expr_kind(expr);
            if kind == "Other" {
                // Name the concrete expression variant for the remaining bulk.
                let text = format!("{expr:?}");
                text.split(|c| c == '(' || c == ' ' || c == '{').next().unwrap_or("Other").to_owned()
            } else {
                kind.to_owned()
            }
        }
        _ => String::new(),
    };
    if detail.is_empty() {
        eprintln!("MIR_FALLBACK {}", statement_kind(stmt));
    } else {
        eprintln!("MIR_FALLBACK {}:{}", statement_kind(stmt), detail);
    }
}
