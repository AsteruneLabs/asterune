mod assets;
mod call;
mod document;
mod files;
mod manager;
mod method;
mod settings;

use std::path::{Path, PathBuf};

use asterune_game_core::{Payload, api};
use serde_json::{Value, json};

use super::StudioHost;
use crate::plugins;

#[derive(Default)]
pub(super) struct PluginHost {
    pub(super) hub: plugins::Hub,
    files: files::FilePicks,
    serial: u64,
    pub(super) testing: Option<super::plugin_testing::TestRun>,
}

impl PluginHost {
    fn next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }
}

impl StudioHost {
    fn project_root(&self) -> PathBuf {
        self.project.borrow().root().to_path_buf()
    }

    pub(super) fn plugins_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "plugins.call" => {
                let id = payload
                    .text("plugin")
                    .ok_or("a plugin call names its plugin")?;
                let call = payload
                    .text("method")
                    .ok_or("a plugin call names its method")?;
                let arguments = payload["payload"].clone();
                self.plugin_call(id, call, &arguments)
            }
            method if method.starts_with("plugins.test") => {
                self.plugin_test_invoke(method, payload)
            }
            "plugins.pickFile" => self.pick_file(payload),
            "plugins.pickPoll" => self.poll_pick(payload, None),
            "plugins.importFile" => {
                let path = payload
                    .text("path")
                    .ok_or("plugins.importFile expects a path")?;
                files::file_payload(Path::new(path))
            }
            "plugins.allow" => {
                let id = payload
                    .text("plugin")
                    .ok_or("a plugin call names its plugin")?;
                let call = payload
                    .text("method")
                    .ok_or("a plugin call names its method")?;
                self.plugin_view_allowed(id, call)
            }
            "plugins.selectionFacts" => {
                let project = self.project.borrow();
                let document = project.document();
                let arena = document.arena();
                Ok(Value::Array(
                    document
                        .selection()
                        .filter_map(|id| {
                            let node = arena.get(id)?;
                            Some(json!({
                                "id": id,
                                "class": node.class.name(),
                                "attributes": node.attributes.keys().collect::<Vec<_>>(),
                                "tags": node.tags.iter().collect::<Vec<_>>(),
                            }))
                        })
                        .collect(),
                ))
            }
            "plugins.session" => Ok(self.session_state(None)),
            "plugins.cancelSession" => Ok(json!(self.cancel_session(None, "cancelled"))),
            "plugins.changes" => Ok(self.plugin_changes(payload.text("since").unwrap_or(""))),
            "plugins.isA" => Ok(json!(api::is_a(
                payload.text("class").unwrap_or_default(),
                payload.text("ancestor").unwrap_or_default(),
            ))),
            _ => self.plugin_manager_invoke(method, payload),
        }
    }
}
