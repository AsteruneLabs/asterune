use asterune_engine::player_settings;
use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::i18n::{PREFERENCE, tr};
use crate::{i18n, settings};

impl StudioHost {
    pub(super) fn settings_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "settings.state" => Ok(self.settings_state()),
            "settings.set" => {
                let scope = payload.text("scope").unwrap_or("studio");
                let name = payload
                    .text("name")
                    .ok_or_else(|| "settings.set expects a name".to_owned())?;
                let value = payload
                    .get("value")
                    .ok_or_else(|| "settings.set expects a value".to_owned())?;
                match scope {
                    "studio" => {
                        settings::set_deferred(name, value)?;
                        if name == PREFERENCE {
                            i18n::apply_preference();
                        }
                        if name == settings::LOG_DETAIL {
                            asterune_log::set_filter(settings::log_filter().as_deref());
                        }
                        if name == settings::TELEMETRY_LEVEL {
                            crate::telemetry::apply();
                        }
                    }
                    "client" => {
                        let _ = player_settings::store_deferred(name, value.clone());
                    }
                    other => {
                        return Err(tr!(
                            "shell.errors.unknown_settings_scope_other",
                            other = other
                        ));
                    }
                }
                if payload.flag("delta") {
                    Ok(match scope {
                        "studio" => json!({ "studio": settings::resolved() }),
                        _ => json!({ "client": player_settings::resolved() }),
                    })
                } else {
                    Ok(self.settings_state())
                }
            }
            "settings.openLogs" => {
                let directory = asterune_engine::diagnostics::directory()
                    .ok_or_else(|| tr!("settings.advanced.logs_folder_unknown"))?;
                let _ = asterune_platform::fs::create_dir_all(&directory);
                super::export::reveal(&directory).map_err(|error| {
                    tr!(
                        "assets.errors.failed_open_path_problem",
                        path = directory.display().to_string(),
                        problem = error.to_string()
                    )
                })?;
                Ok(Value::Null)
            }
            other => Err(unknown_method(other)),
        }
    }
}
