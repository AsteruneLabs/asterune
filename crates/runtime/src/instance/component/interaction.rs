use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PromptsComponent {
    pub enabled: bool,
    pub max_prompts_visible: usize,
    pub card: String,
}

impl Default for PromptsComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            max_prompts_visible: 4,
            card: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatComponent {
    pub bubble: String,
}
