use asterune_platform::time::Duration;

use asterune_game_core::baked_lighting::BakeQuality;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct HeadlessBake {
    pub place: Option<String>,
    pub scope: String,
    pub quality: BakeQuality,
    pub timeout: Duration,
}

#[derive(Clone, Debug, Default)]
pub struct HeadlessBakeReport {
    pub said: String,
    pub status: Value,
    pub seconds: f64,
    pub up_to_date: bool,
}
