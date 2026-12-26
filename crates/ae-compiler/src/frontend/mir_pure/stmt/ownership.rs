use super::*;

impl PureMirBuilder<'_> {
    /// Whether an rvalue still reads a place rooted at `local` (an operand
    /// copy or a length probe). Such an rvalue must be materialized before the
    /// local is released, or the read would land after the drop.
    pub(super) fn rvalue_reads_local(&self, rvalue: &Rvalue, local: LocalId) -> bool {
        fn operand_reads(op: &Operand, local: LocalId) -> bool {
            match op {
                Operand::Copy(place) | Operand::Move(place) => place.local == local,
                Operand::Constant(_) => false,
            }
        }
        match rvalue {
            Rvalue::Use(op) => operand_reads(op, local),
            Rvalue::BinaryOp(_, lhs, rhs) => {
                operand_reads(lhs, local) || operand_reads(rhs, local)
            }
            Rvalue::UnaryOp(_, op) => operand_reads(op, local),
            Rvalue::Aggregate(_, ops) => ops.iter().any(|op| operand_reads(op, local)),
            Rvalue::Ref { place, .. } | Rvalue::AddressOf(place) => place.local == local,
            Rvalue::Len(place) => place.local == local,
            Rvalue::Discriminant(place) => place.local == local,
            Rvalue::Cast(_, op, _) => operand_reads(op, local),
        }
    }

    pub(super) fn drop_discarded(&mut self, local: ae_mir::LocalId, ty: TyKind) {
        if ty.owned() && !self.is_copy_ty(ty) {
            self.push_stmt(StatementKind::Drop(Place::from_local(local)));
        }
    }
}
