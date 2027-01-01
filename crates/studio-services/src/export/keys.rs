use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use asterune_volume::Key;

pub fn key_file(project_root: &Path) -> PathBuf {
    project_root.join(".asterune").join("export.key")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    Environment,
    Project,
    New,
}

pub fn source(project_root: &Path) -> KeySource {
    if asterune_env::EXPORT_KEY.os().is_some() {
        KeySource::Environment
    } else if asterune_platform::fs::is_file(key_file(project_root)) {
        KeySource::Project
    } else {
        KeySource::New
    }
}

pub fn project_key(project_root: &Path) -> Result<Key> {
    if let Some(value) = asterune_env::EXPORT_KEY.os() {
        let text = value.to_string_lossy();
        return Key::from_hex(&text)
            .map_err(|error| anyhow::anyhow!("{}: {error}", asterune_env::EXPORT_KEY.name()));
    }
    let path = key_file(project_root);
    if let Ok(text) = asterune_platform::fs::read_to_string(&path) {
        return Key::from_hex(&text).with_context(|| {
            format!(
                "invalid export key in {}; delete it to regenerate",
                path.display()
            )
        });
    }
    let key = Key::generate()?;
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    asterune_fs::atomic::write_private(&path, format!("{}\n", key.to_hex()).as_bytes())
        .with_context(|| format!("failed to write project export key to {}", path.display()))?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_key_persists_and_rejects_corruption() {
        if asterune_env::EXPORT_KEY.os().is_some() {
            return;
        }
        let root = asterune_testkit::scratch("export-key");
        assert_eq!(source(&root), KeySource::New);
        let first = project_key(&root).unwrap();
        assert_eq!(source(&root), KeySource::Project);
        assert_eq!(
            project_key(&root).unwrap(),
            first,
            "the same key every build"
        );
        asterune_platform::fs::write(key_file(&root), "nonsense").unwrap();
        assert!(
            project_key(&root).is_err(),
            "a damaged key is not replaced quietly"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
