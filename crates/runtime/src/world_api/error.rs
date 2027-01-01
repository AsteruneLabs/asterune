use std::fmt;

use crate::instance::InstanceId;

#[derive(Clone, Debug, PartialEq)]
pub enum WorldError {
    Gone {
        class: &'static str,
        id: InstanceId,
    },
    WrongClass {
        expected: &'static str,
        found: &'static str,
        id: InstanceId,
    },
    OtherScene,
    Invalid {
        property: &'static str,
        reason: String,
    },
    Refused {
        operation: &'static str,
        reason: String,
    },
}

impl fmt::Display for WorldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone { class, id } => write!(f, "the {class} ({id}) is destroyed"),
            Self::WrongClass {
                expected,
                found,
                id,
            } => {
                write!(f, "instance {id} is a {found}, not a {expected}")
            }
            Self::OtherScene => f.write_str("the handle belongs to another scene"),
            Self::Invalid { property, reason } => write!(f, "{property} {reason}"),
            Self::Refused { operation, reason } => write!(f, "cannot {operation}: {reason}"),
        }
    }
}

impl std::error::Error for WorldError {}
