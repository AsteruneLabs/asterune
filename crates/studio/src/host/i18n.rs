use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::i18n;
use crate::i18n::catalog;

impl StudioHost {
    pub(super) fn i18n_invoke(&self, method: &str, _payload: &Value) -> Result<Value, String> {
        match method {
            "i18n.state" => Ok(self.localized_shell_state()),
            "i18n.reload" => {
                i18n::reload_preference();
                Ok(self.localized_shell_state())
            }
            "i18n.folder" => {
                let folder = catalog::user_dir()
                    .ok_or_else(|| i18n::tr!("shell.labels.studio_settings_folder_unavailable"))?;
                asterune_platform::fs::create_dir_all(&folder)
                    .map_err(|error| error.to_string())?;
                super::export::reveal(&folder).map_err(|error| error.to_string())?;
                Ok(json!({ "path": folder.display().to_string() }))
            }
            other => Err(unknown_method(other)),
        }
    }

    fn localized_shell_state(&self) -> Value {
        let mut state = i18n::current().shell_state();
        let refusals = self.insert_refusals();
        let project = self.project.borrow();
        let document = project.document();
        let selected = document.selection().next();
        state["readouts"] = json!({
            "properties": super::properties_for(document, selected, selected.and_then(|id| self.animation.staged(id))),
            "insertRefused": refusals,
        });
        state
    }
}
