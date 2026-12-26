use super::*;

pub(super) struct MatchRow<'a> {
    pub(super) tests: Vec<(Vec<(usize, usize)>, &'a CompiledPattern)>,
    pub(super) arm_block: usize,
}

pub(super) fn lower_match_matrix(
    subject: usize,
    rows: &[MatchRow<'_>],
    current: usize,
    lowering: &mut Lowering,
) {
    let Some(first) = rows.first() else {
        return;
    };
    let Some(test_pos) = first
        .tests
        .iter()
        .position(|(_, pat)| matches!(pat, CompiledPattern::Variant { .. }))
    else {
        lowering.block(current).terminator = CfgTerminator::Goto(first.arm_block);
        return;
    };
    let (ref test_path, CompiledPattern::Variant { eid, .. }) = first.tests[test_pos] else {
        unreachable!();
    };
    let test_path = test_path.clone();
    let eid = *eid;

    let mut variants_seen = Vec::new();
    for row in rows {
        if let Some((_, CompiledPattern::Variant { variant, .. })) =
            row.tests.iter().find(|(p, _)| *p == test_path)
            && !variants_seen.contains(variant)
        {
            variants_seen.push(*variant);
        }
    }

    let mut targets = Vec::with_capacity(variants_seen.len());
    for v in &variants_seen {
        let mut sub_rows = Vec::new();
        for row in rows {
            if let Some(pos) = row.tests.iter().position(|(p, _)| *p == test_path) {
                match row.tests[pos].1 {
                    CompiledPattern::Variant {
                        variant, fields, ..
                    } if variant == v => {
                        let mut new_tests = row.tests.clone();
                        new_tests.remove(pos);
                        let mut insert_at = pos;
                        for (fidx, _, subpat) in fields {
                            if matches!(subpat, CompiledPattern::Variant { .. }) {
                                let mut sub_path = test_path.clone();
                                sub_path.push((*v, *fidx));
                                new_tests.insert(insert_at, (sub_path, subpat));
                                insert_at += 1;
                            }
                        }
                        sub_rows.push(MatchRow {
                            tests: new_tests,
                            arm_block: row.arm_block,
                        });
                    }
                    CompiledPattern::Variant { .. } => {}
                    CompiledPattern::Wildcard | CompiledPattern::Binding => {
                        let mut new_tests = row.tests.clone();
                        new_tests.remove(pos);
                        sub_rows.push(MatchRow {
                            tests: new_tests,
                            arm_block: row.arm_block,
                        });
                    }
                }
            } else {
                sub_rows.push(MatchRow {
                    tests: row.tests.clone(),
                    arm_block: row.arm_block,
                });
            }
        }
        let target = if let Some(first_sub) = sub_rows.first()
            && !first_sub
                .tests
                .iter()
                .any(|(_, pat)| matches!(pat, CompiledPattern::Variant { .. }))
        {
            first_sub.arm_block
        } else {
            let dispatch = lowering.new_block();
            lower_match_matrix(subject, &sub_rows, dispatch, lowering);
            dispatch
        };
        targets.push((*v, target));
    }

    let mut default_rows = Vec::new();
    for row in rows {
        let matches_default = row
            .tests
            .iter()
            .find(|(p, _)| *p == test_path)
            .is_none_or(|(_, pat)| !matches!(pat, CompiledPattern::Variant { .. }));
        if matches_default {
            let mut new_tests = row.tests.clone();
            new_tests.retain(|(p, _)| *p != test_path);
            default_rows.push(MatchRow {
                tests: new_tests,
                arm_block: row.arm_block,
            });
        }
    }
    let default_target = if default_rows.is_empty() {
        None
    } else if let Some(first_def) = default_rows.first()
        && !first_def
            .tests
            .iter()
            .any(|(_, pat)| matches!(pat, CompiledPattern::Variant { .. }))
    {
        Some(first_def.arm_block)
    } else {
        let dispatch = lowering.new_block();
        lower_match_matrix(subject, &default_rows, dispatch, lowering);
        Some(dispatch)
    };

    lowering.block(current).terminator =
        CfgTerminator::Switch(subject, test_path, eid, targets, default_target);
}
