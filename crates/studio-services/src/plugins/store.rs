use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::tr;
use crate::{atomic_file, settings};

pub fn config_dir() -> Option<PathBuf> {
    settings::location().and_then(|path| path.parent().map(Path::to_path_buf))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginState {
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<String>,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub id: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub commit: String,
    pub installed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Previous>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Previous {
    pub commit: String,
    pub version: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub plugins: BTreeMap<String, PluginState>,
    #[serde(default)]
    pub packages: Vec<Package>,
    #[serde(default)]
    pub linked: Vec<PathBuf>,
}

pub fn state_key(origin: super::Origin, id: &str, project: Option<&Path>) -> String {
    match (origin, project) {
        (super::Origin::Project, Some(project)) => {
            let project = project
                .canonicalize()
                .map(asterune_fs::path::simplified)
                .unwrap_or_else(|_| project.to_path_buf());
            format!("{}:{}:{id}", origin.name(), project.display())
        }
        (origin, _) => format!("{}:{id}", origin.name()),
    }
}

impl Store {
    pub fn path() -> Option<PathBuf> {
        config_dir().map(|dir| dir.join("plugins.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| asterune_platform::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = Self::path() else {
            return Err(tr!(
                "plugins.messages.plugin_preferences_require_settings_folder"
            ));
        };
        if let Some(parent) = path.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut store = self.clone();
        store.version = 1;
        let bytes = serde_json::to_vec_pretty(&store).map_err(|error| error.to_string())?;
        atomic_file::write(&path, &bytes).map_err(|error| format!("{error:#}"))
    }

    pub fn state(&self, key: &str) -> PluginState {
        self.plugins.get(key).cloned().unwrap_or(PluginState {
            enabled: true,
            approved: None,
        })
    }

    pub fn update(&mut self, key: &str, change: impl FnOnce(&mut PluginState)) {
        let mut state = self.state(key);
        change(&mut state);
        if state == PluginState::default_on() {
            self.plugins.remove(key);
        } else {
            self.plugins.insert(key.to_owned(), state);
        }
    }

    pub fn package(&self, id: &str) -> Option<&Package> {
        self.packages.iter().find(|package| package.id == id)
    }
}

impl PluginState {
    fn default_on() -> Self {
        Self {
            enabled: true,
            approved: None,
        }
    }
}

pub fn user_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("plugins"))
}

pub fn packages_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("plugin-packages"))
}

const DATA_LIMIT: usize = 512 * 1024;

fn data_path(id: &str) -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("plugin-data").join(format!("{id}.json")))
}

pub fn read_data(id: &str) -> serde_json::Map<String, Value> {
    data_path(id)
        .and_then(|path| asterune_platform::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn write_data(id: &str, data: &serde_json::Map<String, Value>) -> Result<(), String> {
    let path = data_path(id)
        .ok_or_else(|| tr!("plugins.messages.plugin_settings_require_settings_folder"))?;
    let bytes = serde_json::to_vec(data).map_err(|error| error.to_string())?;
    if bytes.len() > DATA_LIMIT {
        return Err(tr!(
            "plugins.messages.plugin_settings_exceed_kilobytes_kb_limit_kilobytes2",
            kilobytes = DATA_LIMIT / 1024,
            kilobytes2 = bytes.len() / 1024
        ));
    }
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    atomic_file::write(&path, &bytes).map_err(|error| format!("{error:#}"))
}
