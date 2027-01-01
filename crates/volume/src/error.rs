use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    NotAVolume(String),
    Corrupt(String),
    Key(String),
    Path(String),
    NotFound(String),
    TooLarge {
        path: String,
        bytes: u64,
        limit: u64,
    },
    Slot(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::NotAVolume(why) => write!(f, "not an Asterune volume: {why}"),
            Self::Corrupt(why) => write!(f, "the volume is damaged: {why}"),
            Self::Key(why) => write!(f, "{why}"),
            Self::Path(path) => write!(f, "{path:?} is not a path a volume can hold"),
            Self::NotFound(path) => write!(f, "{path} is not in the volume"),
            Self::TooLarge { path, bytes, limit } => {
                write!(f, "{path} is {bytes} bytes, more than the {limit} allowed")
            }
            Self::Slot(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<Error> for std::io::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Io(error) => error,
            Error::NotFound(path) => std::io::Error::new(std::io::ErrorKind::NotFound, path),
            other => std::io::Error::new(std::io::ErrorKind::InvalidData, other.to_string()),
        }
    }
}
