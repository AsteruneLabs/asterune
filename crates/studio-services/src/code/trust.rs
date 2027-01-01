use std::path::{Path, PathBuf};

use anyhow::Result;

pub fn share_link(root: &Path) -> PathBuf {
    root.join(".asterune").join("collaborate.json")
}

pub fn shared(root: &Path) -> bool {
    asterune_platform::fs::exists(share_link(root))
}

fn marker(root: &Path, shared: bool) -> Option<PathBuf> {
    let directory = crate::session::state_directory()?;
    let key = crate::session::project_key(root);
    Some(
        directory
            .join("trusted-code")
            .join(if shared { format!("{key}.shared") } else { key }),
    )
}

pub fn trusted(root: &Path) -> bool {
    if cfg!(any(test, feature = "test-support")) && crate::session::state_directory().is_none() {
        return true;
    }
    marker(root, shared(root)).is_some_and(|marker| asterune_platform::fs::is_file(&marker))
}

pub fn trust(root: &Path) -> Result<()> {
    let Some(marker) = marker(root, shared(root)) else {
        return Ok(());
    };
    if let Some(parent) = marker.parent() {
        asterune_platform::fs::create_dir_all(parent)?;
    }
    let full = asterune_fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    crate::atomic_file::write(&marker, full.to_string_lossy().as_bytes())
}

pub fn distrust(root: &Path) -> Result<()> {
    for marker in [false, true].map(|shared| marker(root, shared)) {
        if let Some(marker) = marker
            && asterune_platform::fs::exists(&marker)
        {
            asterune_platform::fs::remove_file(marker)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_sharing_requires_renewed_trust() {
        let folder = asterune_testkit::scratch("trust-shared");
        crate::session::pin_state_for_test(Some(folder.join("state")));
        let root = folder.join("Castle");
        std::fs::create_dir_all(root.join(".asterune")).unwrap();
        trust(&root).unwrap();
        assert!(trusted(&root));

        std::fs::write(share_link(&root), "{}").unwrap();
        assert!(!trusted(&root), "trusted before others could edit it");
        trust(&root).unwrap();
        assert!(trusted(&root));

        distrust(&root).unwrap();
        assert!(!trusted(&root));
        std::fs::remove_file(share_link(&root)).unwrap();
        assert!(!trusted(&root), "no earlier trust comes back");
        crate::session::pin_state_for_test(None);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
