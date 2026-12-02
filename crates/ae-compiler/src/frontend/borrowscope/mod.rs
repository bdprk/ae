//! CFG borrow region verification (M2.5 L2) and deferred write-conflict / spawn adjudication.
mod deferred;
mod regions;
#[cfg(test)]
mod tests;

use super::*;
use super::cfg::build_cfg;
use regions::BorrowRegions;

pub(super) use deferred::{adjudicate_borrow_spawns, adjudicate_deferred};

pub(super) fn verify_program_borrows(program: &Program, mut_sigs: &MutSigs) -> Result<(), String> {
    for file in &program.files {
        for function in file {
            let graph = build_cfg(function, &program.ctx);
            BorrowRegions::run(&graph, mut_sigs, &program.ctx)?;
        }
    }
    Ok(())
}

// The signatures whose parameters lend a struct mutably: signature id ->
// the positions of the `&mut Struct` parameters. A call through such a
// signature releases the viewed bytes of the borrowed slot at the call
// point, because the callee may write any field of it — the same reason a
// whole-variable write is a release site. The parser builds this from the
// shared signature table once per function assembly (M2.5).
pub(super) type MutSigs = HashMap<usize, Vec<usize>>;

pub(super) fn mut_borrow_positions(functions: &SharedFunctions, generics: &Generics) -> MutSigs {
    // Every id an `Expr::Call` can carry comes from one of these four
    // tables: free functions and trait impls, inherent methods, generic
    // function instances, generic method instances. A fifth source would
    // make the parser's deferral unsound, which the deferral sites guard
    // against by rejecting on sight.
    fn positions_of(params: &[Type]) -> Vec<usize> {
        params.iter().enumerate()
            .filter(|&(_, ty)| matches!(ty, Type::StructMut(_)))
            .map(|(position, _)| position)
            .collect()
    }
    fn add_instance(id: usize, params: &[Type], sigs: &mut MutSigs) {
        let positions = positions_of(params);
        if !positions.is_empty() { sigs.insert(id, positions); }
    }
    let mut sigs: MutSigs = HashMap::new();
    for signature in functions.values() { add_instance(signature.id, &signature.params, &mut sigs); }
    for method in generics.inherent.values() { add_instance(method.signature.id, &method.signature.params, &mut sigs); }
    for (id, params, _) in generics.fn_done.values() { add_instance(*id, params, &mut sigs); }
    for (id, params, _) in generics.generic_impl_done.values() { add_instance(*id, params, &mut sigs); }
    sigs
}

// The declared views grouped by their base slot: a mut call on the base
// releases every view of it (field views included — the callee may write
// any field).
