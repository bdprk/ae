use super::*;

pub(super) fn print_function(function: &CfgFunction, out: &mut String, ctx: &CompileContext) {
    let name = if function.is_main {
        "main".to_owned()
    } else {
        format!("#{}", function.id)
    };
    let params = function
        .params
        .iter()
        .map(|(id, t)| format!("v{}: {}", id, t.name(ctx)))
        .collect::<Vec<_>>()
        .join(", ");
    out.push_str(&format!(
        "fn {}({}) -> {} ({} blocks)\n",
        name,
        params,
        function.returns.name(ctx),
        function.blocks.len()
    ));
    for block in &function.blocks {
        out.push_str(&format!("  block {}:\n", block.id));
        for statement in &block.statements {
            out.push_str("    ");
            out.push_str(&crate::frontend::tree::statement_text(statement, ctx));
            out.push('\n');
        }
        let tail = match &block.terminator {
            CfgTerminator::Goto(target) => format!("goto block {}", target),
            CfgTerminator::Branch(cond, a, b) => format!(
                "branch on {} -> then block {} else block {}",
                crate::frontend::tree::expression_text(cond, ctx),
                a,
                b
            ),
            CfgTerminator::Switch(subject, _, eid, targets, default) => format!(
                "switch v{} (enum #{}) -> {}{}",
                subject,
                eid,
                targets
                    .iter()
                    .map(|(v, t)| format!("v{v}: block {t}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                default
                    .map(|d| format!(", default: block {d}"))
                    .unwrap_or_default(),
            ),
            CfgTerminator::Return(expr) => format!(
                "return {}",
                crate::frontend::tree::expression_text(expr, ctx)
            ),
            CfgTerminator::Exit(code) => {
                format!("exit {}", crate::frontend::tree::expression_text(code, ctx))
            }
            // Only main can end this way: the implicit exit-0.
            CfgTerminator::Unreachable if function.is_main && !block.statements.is_empty() => {
                "implicit exit (main)".to_owned()
            }
            CfgTerminator::Unreachable => "unreachable".to_owned(),
        };
        out.push_str(&format!("    {}\n", tail));
    }
}
