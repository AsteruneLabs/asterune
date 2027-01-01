use std::collections::HashMap;
use std::path::{Path, PathBuf};

use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::method::FileMethod as Method;
use crate::dialog::{Answer, Dialog};
use crate::host::StudioHost;
use crate::{atomic_file, dialog};

enum PickKind {
    One,
    Many,
    Save(Vec<u8>),
}

struct PendingPick {
    dialog: Dialog<Vec<PathBuf>>,
    answer: Option<Result<Value, String>>,
    owner: Option<String>,
    kind: PickKind,
}

#[derive(Default)]
pub(super) struct FilePicks {
    pending: HashMap<u64, PendingPick>,
    #[cfg(test)]
    next_pick: Option<PathBuf>,
}

impl FilePicks {
    pub(super) fn close(&mut self, owner: &str) {
        self.pending
            .retain(|_, pick| pick.owner.as_deref() != Some(owner));
    }
}

const FILE_LIMIT: u64 = 32 * 1024 * 1024;

pub(super) fn file_payload(path: &Path) -> Result<Value, String> {
    let metadata = asterune_platform::fs::metadata(path).map_err(|error| error.to_string())?;
    if metadata.len() > FILE_LIMIT {
        return Err(format!(
            "{} is {} MB. The plugin file limit is {} MB",
            path.display(),
            metadata.len() / 1024 / 1024,
            FILE_LIMIT / 1024 / 1024
        ));
    }
    if !metadata.is_file() {
        return Err("choose a regular file".into());
    }
    use std::io::Read;
    let file = asterune_platform::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err("the chosen file exceeds the plugin file size limit".into());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let size = bytes.len();
    Ok(match String::from_utf8(bytes) {
        Ok(text) => json!({ "name": name, "extension": extension, "size": size, "text": text }),
        Err(error) => {
            use base64::Engine;
            json!({
                "name": name,
                "extension": extension,
                "size": size,
                "base64": base64::engine::general_purpose::STANDARD.encode(error.into_bytes()),
            })
        }
    })
}

fn spawn_chooser(
    title: String,
    extensions: Vec<String>,
    mode: (bool, Option<String>),
) -> Dialog<Vec<PathBuf>> {
    let mut dialog = dialog::titled(title, None);
    if !extensions.is_empty() {
        let label = extensions
            .iter()
            .map(|extension| format!(".{extension}"))
            .collect::<Vec<_>>()
            .join(", ");
        dialog = dialog.add_filter(label, &extensions);
    }
    match mode {
        (_, Some(name)) => dialog
            .set_file_name(name)
            .save_file()
            .map(|path| vec![path]),
        (true, None) => dialog.pick_files(),
        (false, None) => dialog.pick_file().map(|path| vec![path]),
    }
}

fn extensions_of(payload: &Value) -> Vec<String> {
    payload
        .array("extensions")
        .map(|extensions| {
            extensions
                .iter()
                .filter_map(Value::as_str)
                .map(|extension| extension.trim_start_matches('.').to_lowercase())
                .filter(|extension| {
                    !extension.is_empty()
                        && extension.len() <= 16
                        && extension.chars().all(|c| c.is_ascii_alphanumeric())
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn contents_of(payload: &Value) -> Result<Vec<u8>, String> {
    if let Some(text) = payload.text("text") {
        return Ok(text.as_bytes().to_vec());
    }
    if let Some(encoded) = payload.text("base64") {
        use base64::Engine;
        return base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| format!("Invalid Base64 file contents: {error}"));
    }
    Err("File contents required".into())
}

impl StudioHost {
    #[cfg(test)]
    pub(in crate::host) fn queue_plugin_pick(&self, path: PathBuf) {
        self.plugins.borrow_mut().files.next_pick = Some(path);
    }

    pub(super) fn plugin_file(
        &self,
        id: &str,
        method: Method,
        payload: &Value,
    ) -> Result<Value, String> {
        match method {
            Method::Pick => {
                let answer = self.dispatch("plugins.pickFile", payload)?;
                if let Some(token) = answer.uint("token")
                    && let Some(pick) = self.plugins.borrow_mut().files.pending.get_mut(&token)
                {
                    pick.owner = Some(id.to_owned());
                }
                Ok(answer)
            }
            Method::Save => {
                let mut request = payload.clone();
                request["save"] = json!({
                    "text": payload["text"].clone(),
                    "base64": payload["base64"].clone(),
                });
                let answer = self.dispatch("plugins.pickFile", &request)?;
                if let Some(token) = answer.uint("token")
                    && let Some(pick) = self.plugins.borrow_mut().files.pending.get_mut(&token)
                {
                    pick.owner = Some(id.to_owned());
                }
                Ok(answer)
            }
            Method::Poll => self.poll_pick(payload, Some(id)),
        }
    }

    pub(super) fn pick_file(&self, payload: &Value) -> Result<Value, String> {
        let multiple = payload.flag("multiple");
        let save = match payload.get("save") {
            Some(save) => Some(contents_of(save)?),
            None => None,
        };
        let name = payload.text("name").map(|name| {
            let leaf = Path::new(name)
                .file_name()
                .map(|leaf| leaf.to_string_lossy().into_owned())
                .unwrap_or_default();
            if leaf.is_empty() {
                "untitled".to_owned()
            } else {
                leaf
            }
        });
        let mut host = self.plugins.borrow_mut();
        let token = host.next();
        #[cfg(test)]
        let queued = host.files.next_pick.take();
        #[cfg(not(test))]
        let queued: Option<PathBuf> = None;
        let dialog = match queued {
            Some(path) => Dialog::Answered(Some(vec![path])),
            None => spawn_chooser(
                payload
                    .text("title")
                    .unwrap_or(if save.is_some() {
                        "Save as"
                    } else {
                        "Choose a file"
                    })
                    .to_owned(),
                extensions_of(payload),
                (multiple, if save.is_some() { name } else { None }),
            ),
        };
        host.files.pending.insert(
            token,
            PendingPick {
                dialog,
                answer: None,
                owner: None,
                kind: match save {
                    Some(bytes) => PickKind::Save(bytes),
                    None if multiple => PickKind::Many,
                    None => PickKind::One,
                },
            },
        );
        Ok(json!({ "token": token }))
    }

    pub(super) fn poll_pick(&self, payload: &Value, owner: Option<&str>) -> Result<Value, String> {
        let token = payload.uint("token").ok_or("File dialog token required")?;
        let mut host = self.plugins.borrow_mut();
        let Some(pick) = host.files.pending.get_mut(&token) else {
            return Err("This file dialog has closed".into());
        };
        if pick.owner.as_deref() != owner {
            return Err("This file dialog belongs to another caller".into());
        }
        if pick.answer.is_none() {
            match pick.dialog.poll() {
                Answer::Chosen(paths) if !paths.is_empty() => {
                    pick.answer = Some(match &pick.kind {
                        PickKind::One => file_payload(&paths[0]),
                        PickKind::Many => paths
                            .iter()
                            .take(64)
                            .map(|path| file_payload(path))
                            .collect::<Result<Vec<_>, _>>()
                            .map(|files| json!({ "files": files })),
                        PickKind::Save(bytes) => atomic_file::write(&paths[0], bytes)
                            .map_err(|error| {
                                format!("{} could not be saved: {error:#}", paths[0].display())
                            })
                            .map(|()| {
                                json!({
                                    "saved": paths[0]
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_default(),
                                })
                            }),
                    });
                }
                Answer::Chosen(_) | Answer::Cancelled => {
                    pick.answer = Some(Ok(json!({ "cancelled": true })));
                }
                Answer::Waiting => {}
            }
        }
        match pick.answer.take() {
            Some(answer) => {
                host.files.pending.remove(&token);
                answer
            }
            None => Ok(json!({ "pending": true })),
        }
    }
}
