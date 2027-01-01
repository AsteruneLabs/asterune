use serde::{Deserialize, Serialize};

use crate::instance::InstanceId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathfindingComponent {
    pub label: String,
    pub attachment0: Option<InstanceId>,
    pub attachment1: Option<InstanceId>,
    pub bidirectional: bool,
}

impl Default for PathfindingComponent {
    fn default() -> Self {
        Self {
            label: String::new(),
            attachment0: None,
            attachment1: None,
            bidirectional: true,
        }
    }
}
