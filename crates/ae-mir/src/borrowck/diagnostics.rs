use super::*;

/// A program point within a MIR [`Body`].
///
/// `statement_index == body.basic_blocks[block.index()].statements.len()` denotes
/// the block's terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Location {
    pub block: BasicBlockId,
    pub statement_index: usize,
}

impl Location {
    pub const fn new(block: BasicBlockId, statement_index: usize) -> Self {
        Self {
            block,
            statement_index,
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bb{}[{}]", self.block.0, self.statement_index)
    }
}

/// A borrow loan created by [`crate::ir::Rvalue::Ref`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Loan {
    pub id: usize,
    pub kind: BorrowKind,
    pub place: Place,
    pub issued_at: Location,
}

/// Classification of an access that conflicted with an active loan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccessKind {
    Read,
    Write,
    Move,
    Borrow(BorrowKind),
}

impl fmt::Display for AccessKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read => f.write_str("read"),
            Self::Write => f.write_str("write"),
            Self::Move => f.write_str("move"),
            Self::Borrow(BorrowKind::Shared) => f.write_str("shared borrow"),
            Self::Borrow(BorrowKind::Mut) => f.write_str("mutable borrow"),
        }
    }
}

/// Specific borrow/initialization violation detected by [`check_body`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BorrowErrorKind {
    /// Reading, moving, or borrowing a place that was never initialized.
    UseOfUninitialized { place: Place },
    /// Reading, moving, or borrowing a place that was already moved.
    UseOfMoved { place: Place },
    /// Reading, moving, or borrowing a place that may be uninitialized or moved on some path.
    UseOfMaybeUninitialized { place: Place },
    /// Accessing a place in a way that conflicts with a live loan.
    BorrowConflict {
        access: AccessKind,
        place: Place,
        loan: Loan,
    },
    /// Returning a reference that originates from local storage rather than an input borrow.
    EscapingReference { local: LocalId, loan: Loan },
    /// Dropping a spawn handle that still holds a borrow of caller storage.
    UnjoinedSpawn { handle: Place, loan: Loan },
    /// Using a struct after one of its fields was moved.
    PartialMove { place: Place },
}

/// Borrow-checker error paired with the [`Location`] where it occurred.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BorrowError {
    pub location: Location,
    pub kind: BorrowErrorKind,
}

impl fmt::Display for BorrowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            BorrowErrorKind::UseOfUninitialized { place } => {
                write!(f, "{}: use of uninitialized place `{place}`", self.location)
            }
            BorrowErrorKind::UseOfMoved { place } => {
                write!(f, "{}: use of moved place `{place}`", self.location)
            }
            BorrowErrorKind::PartialMove { place } => {
                write!(f, "{}: use of partially moved place `{place}`", self.location)
            }
            BorrowErrorKind::UseOfMaybeUninitialized { place } => {
                write!(
                    f,
                    "{}: use of possibly uninitialized or moved place `{place}`",
                    self.location
                )
            }
            BorrowErrorKind::BorrowConflict {
                access,
                place,
                loan,
            } => {
                let loan_kind = match loan.kind {
                    BorrowKind::Shared => "shared",
                    BorrowKind::Mut => "mutable",
                };
                write!(
                    f,
                    "{}: cannot {access} `{place}` while `{}` is {loan_kind}ly borrowed (loan #{} issued at {})",
                    self.location, loan.place, loan.id, loan.issued_at
                )
            }
            BorrowErrorKind::UnjoinedSpawn { handle, loan } => {
                write!(
                    f,
                    "{}: spawn handle `{handle}` still borrows `{}` (loan #{} issued at {})",
                    self.location, loan.place, loan.id, loan.issued_at
                )
            }
            BorrowErrorKind::EscapingReference { local, loan } => {
                write!(
                    f,
                    "{}: returning `_{}` escapes local borrow `{}` (loan #{} issued at {})",
                    self.location, local.0, loan.place, loan.id, loan.issued_at
                )
            }
        }
    }
}
