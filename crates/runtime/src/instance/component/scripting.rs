use serde::{Deserialize, Serialize};

use crate::enums::EXECUTION_MODE_PARALLEL;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptComponent {
    pub source: String,
    pub disabled: bool,
    #[serde(default)]
    pub runs_on: u8,
    #[serde(default)]
    pub starts_early: bool,
    #[serde(default)]
    pub cooked: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExecutionGroupComponent {
    pub mode: u8,
}

impl ExecutionGroupComponent {
    pub const fn is_parallel(self) -> bool {
        self.mode == EXECUTION_MODE_PARALLEL
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteComponent {
    pub delivery_mode: RemoteDeliveryMode,
    pub channel: u8,
    /// Higher goes first when a tick cannot send everything. Advisory: the
    /// transport makes no promise about it and a game must not depend on one.
    pub priority: i8,
    pub rate_limit: u16,
}

impl Default for RemoteComponent {
    fn default() -> Self {
        Self {
            delivery_mode: RemoteDeliveryMode::ReliableOrdered,
            channel: 0,
            priority: 0,
            rate_limit: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteDeliveryMode {
    #[default]
    ReliableOrdered,
    UnreliableSequenced,
    Unreliable,
}

impl RemoteDeliveryMode {
    pub const fn key(self) -> &'static str {
        match self {
            Self::ReliableOrdered => "ReliableOrdered",
            Self::UnreliableSequenced => "UnreliableSequenced",
            Self::Unreliable => "Unreliable",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "ReliableOrdered" => Some(Self::ReliableOrdered),
            "UnreliableSequenced" => Some(Self::UnreliableSequenced),
            "Unreliable" => Some(Self::Unreliable),
            _ => None,
        }
    }

    pub const fn wire(self) -> u8 {
        match self {
            Self::ReliableOrdered => 0,
            Self::UnreliableSequenced => 1,
            Self::Unreliable => 2,
        }
    }

    pub const fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::UnreliableSequenced,
            2 => Self::Unreliable,
            _ => Self::ReliableOrdered,
        }
    }
}
