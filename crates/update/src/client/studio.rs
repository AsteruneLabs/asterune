use std::path::{Path, PathBuf};

use asterune_platform::fs::{File, OpenOptions, TryLockError};
use asterune_version::{Channel, Os};
use sha2::{Digest, Sha256};

pub const HISTORY: &str = ".asterune/history";

pub fn project_key(root: &Path) -> String {
    let full = asterune_fs::canonicalize(root)
        .or_else(|_| std::path::absolute(root))
        .unwrap_or_else(|_| root.to_path_buf());
    let hash: String = Sha256::digest(full.to_string_lossy().as_bytes())[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let name: String = full
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if name.is_empty() {
        hash
    } else {
        format!("{name}-{hash}")
    }
}

fn pinned() -> Option<PathBuf> {
    let named = |value: Option<std::ffi::OsString>| {
        value.filter(|value| !value.is_empty()).map(PathBuf::from)
    };
    named(asterune_env::STUDIO_STATE_DIR.os()).or_else(|| {
        let settings = named(asterune_env::STUDIO_SETTINGS_PATH.os())?;
        Some(settings.parent()?.join("studio"))
    })
}

fn of_channel(channel: Channel) -> Option<PathBuf> {
    Some(super::config_dir_named(channel.settings_folder(Os::current()))?.join("studio"))
}

pub fn locks_directory() -> Option<PathBuf> {
    Some(
        pinned()
            .or_else(|| of_channel(Channel::Stable))?
            .join("locks"),
    )
}

pub fn recovery_directories(root: &Path) -> Vec<PathBuf> {
    let key = project_key(root);
    let states = match pinned() {
        Some(state) => vec![state],
        None => [
            Channel::Stable,
            Channel::Beta,
            Channel::Nightly,
            Channel::Dev,
        ]
        .into_iter()
        .filter_map(of_channel)
        .collect(),
    };
    states
        .into_iter()
        .map(|state| state.join("recovery").join(&key))
        .collect()
}

#[derive(Debug)]
pub struct Hold {
    _lock: Option<File>,
}

pub fn hold(root: &Path) -> std::io::Result<Option<Hold>> {
    hold_in(locks_directory().as_deref(), root)
}

fn hold_in(locks: Option<&Path>, root: &Path) -> std::io::Result<Option<Hold>> {
    let Some(locks) = locks.filter(|locks| asterune_platform::fs::is_dir(locks)) else {
        return Ok(Some(Hold { _lock: None }));
    };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(locks.join(format!("{}.lock", project_key(root))))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Hold { _lock: Some(file) })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_lock_rejects_concurrent_holder() {
        let locks = asterune_testkit::scratch("update-studio-locks");
        let root = asterune_testkit::scratch("update-studio-project");
        let first = hold_in(Some(&locks), &root).unwrap();
        assert!(first.is_some());
        assert!(hold_in(Some(&locks), &root).unwrap().is_none());
        assert!(hold_in(Some(&locks), &locks).unwrap().is_some());
        drop(first);
        assert!(hold_in(Some(&locks), &root).unwrap().is_some());
        std::fs::remove_dir_all(locks).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
