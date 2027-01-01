use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::wire::DeviceInfo;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Launch {
    #[serde(default)]
    pub name: String,
    pub game: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub keep_data: bool,
    #[serde(default)]
    pub untrusted: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub orientation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<StudioLink>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioLink {
    pub address: String,
    pub run: String,
    pub token: String,
    #[serde(default)]
    pub device: DeviceInfo,
}

impl Launch {
    pub fn read(path: &Path) -> Result<Self> {
        let text = asterune_platform::fs::read_to_string(path)
            .with_context(|| format!("failed to read the launch file {}", path.display()))?;
        serde_json::from_str(&text)
            .with_context(|| format!("{} is not a launch file", path.display()))
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self).expect("a launch is plain JSON");
        asterune_platform::fs::write(path, text)
            .with_context(|| format!("failed to write the launch file {}", path.display()))
    }
}
