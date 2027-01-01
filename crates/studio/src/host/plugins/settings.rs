use std::path::PathBuf;

use asterune_game_core::Payload;
use serde_json::Value;

use super::method::SettingsMethod as Method;
use crate::atomic_file;
use crate::host::StudioHost;
use crate::plugins::{self, store};

impl StudioHost {
    pub(super) fn plugin_settings(
        &self,
        id: &str,
        method: Method,
        payload: &Value,
    ) -> Result<Value, String> {
        match method {
            Method::Get => Ok(Value::Object(self.settings_data(id, payload)?)),
            Method::Set => {
                let key = payload.text("key").ok_or("Setting key required")?;
                if key.is_empty() || key.len() > 200 {
                    return Err("Setting keys must be 1 to 200 bytes long".into());
                }
                let mut data = self.settings_data(id, payload)?;
                match payload.get("value") {
                    None | Some(Value::Null) => {
                        data.remove(key);
                    }
                    Some(value) => {
                        data.insert(key.to_owned(), value.clone());
                    }
                }
                self.write_settings(id, payload, &data)?;
                Ok(Value::Null)
            }
            Method::Replace => {
                let data = payload
                    .object("data")
                    .cloned()
                    .ok_or("settings.replace requires the complete settings object in 'data'")?;
                self.write_settings(id, payload, &data)?;
                Ok(Value::Null)
            }
        }
    }

    fn settings_file(&self, id: &str, payload: &Value) -> Result<Option<PathBuf>, String> {
        match payload.text("scope") {
            None | Some("user") => Ok(None),
            Some("project") => Ok(Some(
                self.project_root()
                    .join(plugins::PROJECT_SETTINGS_FOLDER)
                    .join(format!("{id}.json")),
            )),
            Some(other) => Err(format!(
                "Invalid settings scope \"{other}\". Use \"user\" or \"project\""
            )),
        }
    }

    fn settings_data(
        &self,
        id: &str,
        payload: &Value,
    ) -> Result<serde_json::Map<String, Value>, String> {
        Ok(match self.settings_file(id, payload)? {
            None => store::read_data(id),
            Some(path) => asterune_platform::fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default(),
        })
    }

    fn write_settings(
        &self,
        id: &str,
        payload: &Value,
        data: &serde_json::Map<String, Value>,
    ) -> Result<(), String> {
        match self.settings_file(id, payload)? {
            None => store::write_data(id, data),
            Some(path) => {
                let bytes = serde_json::to_vec_pretty(data).map_err(|error| error.to_string())?;
                if bytes.len() > 512 * 1024 {
                    return Err("Plugin settings for this project exceed 512 KB".into());
                }
                if let Some(parent) = path.parent() {
                    asterune_platform::fs::create_dir_all(parent)
                        .map_err(|error| error.to_string())?;
                }
                atomic_file::write(&path, &bytes).map_err(|error| format!("{error:#}"))
            }
        }
    }
}
