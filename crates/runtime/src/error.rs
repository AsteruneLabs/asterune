use crate::instance::ArenaError;
use crate::place::PlaceError;
use crate::serialize::BinaryError;

#[derive(Debug)]
pub enum EngineError {
    Arena(ArenaError),
    Binary(BinaryError),
    Place(PlaceError),
}

impl From<ArenaError> for EngineError {
    fn from(value: ArenaError) -> Self {
        EngineError::Arena(value)
    }
}

impl From<BinaryError> for EngineError {
    fn from(value: BinaryError) -> Self {
        EngineError::Binary(value)
    }
}

impl From<PlaceError> for EngineError {
    fn from(value: PlaceError) -> Self {
        EngineError::Place(value)
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::Arena(_) => write!(f, "instance arena error"),
            EngineError::Binary(_) => write!(f, "binary serialization error"),
            EngineError::Place(_) => write!(f, "place error"),
        }
    }
}

impl std::error::Error for EngineError {}
