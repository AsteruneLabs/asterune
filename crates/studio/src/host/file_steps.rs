use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::StudioHost;
use crate::StudioDocument;

#[derive(Clone)]
pub(super) struct FileStep {
    pub(super) files: Vec<(PathBuf, Option<Vec<u8>>, Option<Vec<u8>>)>,
}

impl FileStep {
    pub(super) fn apply(&self, undone: bool) -> Result<(), String> {
        for (path, before, after) in &self.files {
            match if undone { before } else { after } {
                Some(bytes) => write_file(path, bytes)?,
                None => {
                    asterune_studio_services::session::watch::note_own_removal(path);
                    let _ = asterune_platform::fs::remove_file(path);
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct FileSteps(RefCell<HashMap<u64, FileStep>>);

impl FileSteps {
    pub(super) fn record(&self, document: &mut StudioDocument, label: &str, step: FileStep) -> u64 {
        let token = rand::random::<u64>();
        self.0.borrow_mut().insert(token, step);
        document.record_external(label, token);
        token
    }

    pub(super) fn fold(&self, token: u64, step: FileStep) -> Result<(), FileStep> {
        let mut steps = self.0.borrow_mut();
        let Some(held) = steps.get_mut(&token) else {
            return Err(step);
        };
        for (path, before, after) in step.files {
            match held.files.iter_mut().find(|(each, _, _)| *each == path) {
                Some((_, _, held_after)) => *held_after = after,
                None => held.files.push((path, before, after)),
            }
        }
        Ok(())
    }
}

impl StudioHost {
    pub(super) fn put_files_back(
        &self,
        steps: &FileSteps,
        token: u64,
        undone: bool,
        source: &str,
    ) -> Option<FileStep> {
        let step = steps.0.borrow().get(&token).cloned()?;
        if let Err(error) = step.apply(undone) {
            self.push(json!({
                "kind": "output",
                "text": format!("{source}: failed to restore files: {error}"),
                "severity": "error",
                "source": source,
            }));
        }
        Some(step)
    }
}

pub(super) fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    crate::atomic_file::write(path, bytes).map_err(|error| format!("{error:#}"))
}
