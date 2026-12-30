use crate::{Body, BorrowError, validate};
use std::collections::{BTreeMap, BTreeSet};

/// Check loans before optimization and recheck the transformed CFG.
/// Callers provide source-aware formatting without coupling MIR to the parser.
pub fn optimize_and_check(
    bodies: &mut Vec<Body>,
    diagnose: impl Fn(&Body, &[BorrowError]) -> String,
) -> Result<(), String> {
    optimize_and_check_with(bodies, OptimizationScope::Program, diagnose)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OptimizationScope {
    /// Preserve every source function for inspection.
    Function,
    /// Inline calls and prune functions unreachable from program entry points.
    Program,
}

/// Preserve structured diagnostics through both ownership checks.
pub fn optimize_and_check_with<E: From<String>>(
    bodies: &mut Vec<Body>,
    scope: OptimizationScope,
    diagnose: impl Fn(&Body, &[BorrowError]) -> E,
) -> Result<(), E> {
    for body in bodies.iter() {
        if let Err(errors) = crate::borrowck::check_body(body) {
            return Err(diagnose(body, &errors));
        }
    }

    for body in bodies.iter_mut() {
        crate::opt::optimize_body(body);
    }

    if scope == OptimizationScope::Program && bodies.len() > 1 {
        let unique_names: BTreeSet<&str> = bodies.iter().map(|b| b.name.as_str()).collect();
        if unique_names.len() == bodies.len() {
            let order: Vec<String> = bodies.iter().map(|b| b.name.clone()).collect();
            let mut body_map = BTreeMap::new();
            for body in bodies.drain(..) {
                body_map.insert(body.name.clone(), body);
            }
            let inline_stats = crate::opt::inline_small_leaf_functions(&mut body_map);
            if inline_stats.calls_inlined > 0 {
                for body in body_map.values_mut() {
                    crate::opt::optimize_body(body);
                }
            }
            if body_map.contains_key("main") {
                let roots: Vec<String> = body_map
                    .iter()
                    .filter(|(name, body)| name.as_str() == "main" || body.exposure.is_some())
                    .map(|(name, _)| name.clone())
                    .collect();
                let root_refs: Vec<&str> = roots.iter().map(String::as_str).collect();
                crate::opt::prune_unreachable_functions(&mut body_map, &root_refs);
            }
            for name in order {
                if let Some(body) = body_map.remove(&name) {
                    bodies.push(body);
                }
            }
        }
    }

    for body in bodies.iter() {
        if let Err(errors) = validate(body) {
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!(
                "MIR validation failed for `{}`: {formatted}",
                body.name
            ).into());
        }
        if let Err(errors) = crate::borrowck::check_body(body) {
            return Err(diagnose(body, &errors));
        }
    }
    Ok(())
}
