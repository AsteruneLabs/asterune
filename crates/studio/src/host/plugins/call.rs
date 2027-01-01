use asterune_game_core::{Payload, api};
use serde_json::{Value, json};

use super::method::{Method, Permission, ViewMethod};
use crate::host::StudioHost;
use crate::plugins::Loaded;

impl StudioHost {
    #[cfg(test)]
    pub(crate) fn plugin_is_running(&self, id: &str) -> bool {
        self.plugins.borrow().hub.loaded.contains_key(id)
    }

    fn running_plugin(&self, id: &str) -> Result<Loaded, String> {
        self.plugins
            .borrow()
            .hub
            .loaded
            .get(id)
            .cloned()
            .ok_or_else(|| format!("the plugin {id} is not running"))
    }

    pub(super) fn plugin_call(
        &self,
        id: &str,
        name: &str,
        payload: &Value,
    ) -> Result<Value, String> {
        let loaded = self.running_plugin(id)?;
        let method = Method::parse(name).ok_or_else(|| format!("{name} is not a plugin method"))?;
        method
            .permission()
            .check(&loaded.permissions, &loaded.name)?;
        match method {
            Method::Output => {
                let severity = match payload.text("severity") {
                    Some("warning") => "warning",
                    Some("error") => "error",
                    _ => "info",
                };
                self.push_output_from(
                    payload.text("text").unwrap_or_default(),
                    severity,
                    &loaded.name,
                );
                Ok(Value::Null)
            }
            Method::ClassIsA => Ok(json!(api::is_a(
                payload.text("class").unwrap_or_default(),
                payload.text("ancestor").unwrap_or_default(),
            ))),
            Method::ClassSuperclass => Ok(json!(api::superclass_of(
                payload.text("class").unwrap_or_default()
            ))),
            Method::Document(method) => self.plugin_document(id, &loaded, method, payload),
            Method::Settings(method) => self.plugin_settings(id, method, payload),
            Method::Files(method) => self.plugin_file(id, method, payload),
            Method::Assets(method) => self.plugin_asset(&loaded.name, method, payload),
        }
    }

    pub(super) fn plugin_view_allowed(&self, id: &str, name: &str) -> Result<Value, String> {
        let loaded = self.running_plugin(id)?;
        ViewMethod::parse(name).ok_or_else(|| format!("{name} is not a plugin method"))?;
        Ok(json!({ "read": Permission::Read.allows(&loaded.permissions) }))
    }
}
