use super::*;

pub(super) fn is_flat_pattern(pattern: &CompiledPattern) -> bool {
    match pattern {
        CompiledPattern::Wildcard | CompiledPattern::Binding => true,
        CompiledPattern::Variant { fields, .. } => fields
            .iter()
            .all(|(_, _, sub)| matches!(sub, CompiledPattern::Wildcard | CompiledPattern::Binding)),
    }
}

pub(super) fn specialize_row<'a>(
    row: &[&'a CompiledPattern],
    variant: usize,
    arity: usize,
) -> Option<Vec<&'a CompiledPattern>> {
    let first = row.first()?;
    let mut out = Vec::new();
    match first {
        CompiledPattern::Wildcard | CompiledPattern::Binding => {
            static WILDCARD: CompiledPattern = CompiledPattern::Wildcard;
            for _ in 0..arity {
                out.push(&WILDCARD);
            }
        }
        CompiledPattern::Variant {
            variant: v, fields, ..
        } => {
            if *v != variant {
                return None;
            }
            for (_, _, sub) in fields {
                out.push(sub);
            }
        }
    }
    out.extend_from_slice(&row[1..]);
    Some(out)
}

pub(super) fn specialize_matrix<'a>(
    matrix: &[Vec<&'a CompiledPattern>],
    variant: usize,
    arity: usize,
) -> Vec<Vec<&'a CompiledPattern>> {
    matrix
        .iter()
        .filter_map(|row| specialize_row(row, variant, arity))
        .collect()
}

pub(super) fn default_matrix<'a>(matrix: &[Vec<&'a CompiledPattern>]) -> Vec<Vec<&'a CompiledPattern>> {
    matrix
        .iter()
        .filter_map(|row| match row.first() {
            Some(CompiledPattern::Wildcard | CompiledPattern::Binding) => Some(row[1..].to_vec()),
            _ => None,
        })
        .collect()
}

pub(super) fn is_useful(
    matrix: &[Vec<&CompiledPattern>],
    row: &[&CompiledPattern],
    enums: &[EnumDef],
) -> bool {
    if row.is_empty() {
        return matrix.is_empty();
    }
    if matrix.is_empty() {
        return true;
    }
    match row[0] {
        CompiledPattern::Variant {
            variant, fields, ..
        } => {
            let sub_matrix = specialize_matrix(matrix, *variant, fields.len());
            if let Some(sub_row) = specialize_row(row, *variant, fields.len()) {
                is_useful(&sub_matrix, &sub_row, enums)
            } else {
                false
            }
        }
        CompiledPattern::Wildcard | CompiledPattern::Binding => {
            let mut head_eid: Option<usize> = None;
            let mut seen_variants = std::collections::HashSet::new();
            for r in matrix {
                if let Some(CompiledPattern::Variant { eid, variant, .. }) = r.first() {
                    head_eid = Some(*eid);
                    seen_variants.insert(*variant);
                }
            }
            let Some(eid) = head_eid else {
                return is_useful(&default_matrix(matrix), &row[1..], enums);
            };
            let variants = &enums[eid].variants;
            if seen_variants.len() == variants.len() {
                variants.iter().enumerate().any(|(vidx, (_, field_types))| {
                    let arity = if field_types.len() == 1 && field_types[0] == Type::Unit {
                        0
                    } else {
                        field_types.len()
                    };
                    let sub_matrix = specialize_matrix(matrix, vidx, arity);
                    if let Some(sub_row) = specialize_row(row, vidx, arity) {
                        is_useful(&sub_matrix, &sub_row, enums)
                    } else {
                        false
                    }
                })
            } else {
                is_useful(&default_matrix(matrix), &row[1..], enums)
            }
        }
    }
}

pub(super) fn missing_witness(
    matrix: &[Vec<&CompiledPattern>],
    eid: usize,
    enums: &[EnumDef],
) -> Option<String> {
    let variants = &enums[eid].variants;
    let mut seen_variants = std::collections::HashSet::new();
    for r in matrix {
        match r.first() {
            Some(CompiledPattern::Wildcard | CompiledPattern::Binding) => return None,
            Some(CompiledPattern::Variant { variant, .. }) => {
                seen_variants.insert(*variant);
            }
            None => {}
        }
    }
    for (vidx, (vname, _)) in variants.iter().enumerate() {
        if !seen_variants.contains(&vidx) {
            return Some(format!("{}::{}", enums[eid].name, vname));
        }
    }
    for (vidx, (vname, field_types)) in variants.iter().enumerate() {
        let arity = if field_types.len() == 1 && field_types[0] == Type::Unit {
            0
        } else {
            field_types.len()
        };
        let sub_matrix = specialize_matrix(matrix, vidx, arity);
        let row: Vec<&CompiledPattern> = vec![&CompiledPattern::Wildcard; arity];
        if is_useful(&sub_matrix, &row, enums) {
            let mut parts = Vec::with_capacity(arity);
            for (fidx, fty) in field_types.iter().take(arity).enumerate() {
                if let Type::Enum(_, sub_eid) = *fty {
                    let col_matrix: Vec<Vec<&CompiledPattern>> = sub_matrix
                        .iter()
                        .filter_map(|r| r.get(fidx).map(|p| vec![*p]))
                        .collect();
                    if let Some(sub_witness) = missing_witness(&col_matrix, sub_eid, enums) {
                        parts.push(sub_witness);
                        continue;
                    }
                }
                parts.push("_".to_owned());
            }
            if parts.is_empty() {
                return Some(format!("{}::{}", enums[eid].name, vname));
            }
            return Some(format!(
                "{}::{}({})",
                enums[eid].name,
                vname,
                parts.join(", ")
            ));
        }
    }
    None
}
