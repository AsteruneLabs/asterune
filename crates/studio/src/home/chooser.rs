use std::path::PathBuf;

use crate::dialog;
use crate::dialog::Dialog;

pub(crate) fn folder(title: String, start: Option<PathBuf>) -> Dialog<PathBuf> {
    let dialog = dialog::titled(title, start.as_deref()).pick_folder();
    #[cfg(target_family = "wasm")]
    let dialog = dialog.map(crate::web::keep_project);
    dialog
}
