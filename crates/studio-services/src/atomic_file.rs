use asterune_platform::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::i18n::tr;
use crate::session::watch;

pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    note_write(path, asterune_fs::atomic::write(path, bytes))
}

pub fn copy(path: &Path, source: &Path) -> Result<()> {
    note_write(path, asterune_fs::atomic::copy(path, source))
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    note_write(path, asterune_fs::atomic::write_private(path, bytes))
}

pub fn read_json_object(path: Option<PathBuf>) -> serde_json::Map<String, serde_json::Value> {
    path.and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn write_json_object(
    path: Option<PathBuf>,
    store: &serde_json::Map<String, serde_json::Value>,
) {
    let Some(path) = path else {
        return;
    };
    if let Some(parent) = path.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        tracing::error!("Cannot create {}: {error}", parent.display());
        return;
    }
    let contents = serde_json::to_string_pretty(store).unwrap_or_else(|_| "{}".into());
    if let Err(error) = write(&path, contents.as_bytes()) {
        tracing::error!("Cannot write {}: {error:#}", path.display());
    }
}

fn note_write(path: &Path, result: std::io::Result<()>) -> Result<()> {
    result.with_context(|| {
        tr!(
            "shell.errors.failed_replace_path",
            path = path.display().to_string()
        )
    })?;
    watch::note_own_write(path);
    Ok(())
}
