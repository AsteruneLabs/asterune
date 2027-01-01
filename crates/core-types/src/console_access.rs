use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleAccess {
    #[default]
    Log,
    Full,
    Off,
}

impl ConsoleAccess {
    pub fn key(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Full => "full",
            Self::Off => "off",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "log" => Self::Log,
            "full" => Self::Full,
            "off" => Self::Off,
            _ => return None,
        })
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

static ACCESS: AtomicU8 = AtomicU8::new(0);

pub fn set_console_access(access: ConsoleAccess) {
    ACCESS.store(access as u8 + 1, Ordering::Relaxed);
}

pub fn console_access() -> ConsoleAccess {
    match ACCESS.load(Ordering::Relaxed) {
        1 => ConsoleAccess::Log,
        3 => ConsoleAccess::Off,
        _ => ConsoleAccess::Full,
    }
}
