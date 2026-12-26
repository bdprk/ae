use super::*;

/// How a borrowed argument is passed and whether it needs a call-scoped
/// struct borrow. Classification uses concrete compiler type identities.
#[derive(Clone, Copy)]
pub(in crate::frontend) enum CallBorrow {
    Forward,
    Address,
    Struct { address: bool },
}

impl CallBorrow {
    pub(in crate::frontend) fn classify(expected: Type, actual: Type) -> Option<Self> {
        match (expected, actual) {
            (Type::VectorRef(wanted), Type::Vector(found)) if wanted == found => Some(Self::Address),
            (Type::MapRef(wanted), Type::MapOf(found)) if wanted == found => Some(Self::Address),
            (Type::VectorRef(_) | Type::ArrayOf(..) | Type::StructRef(_), actual)
                if expected == actual => Some(Self::Forward),
            (Type::StructRef(wanted) | Type::StructMut(wanted), Type::Struct(found) | Type::StructMut(found))
                if wanted == found => Some(Self::Struct { address: matches!(actual, Type::Struct(_)) }),
            _ => None,
        }
    }

    pub(in crate::frontend) fn address(self) -> bool {
        match self {
            Self::Forward => false,
            Self::Address => true,
            Self::Struct { address } => address,
        }
    }
}
