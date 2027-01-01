#[cfg(not(target_family = "wasm"))]
pub use std::fs::*;

#[cfg(target_family = "wasm")]
pub use memory::*;

use std::path::Path;

pub fn is_file(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|found| found.is_file())
}

pub fn is_dir(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|found| found.is_dir())
}

pub fn exists(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok()
}

pub fn is_absolute(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    path.is_absolute() || (cfg!(target_family = "wasm") && path.has_root())
}

pub fn temp_dir() -> std::path::PathBuf {
    #[cfg(target_family = "wasm")]
    return "/tmp".into();
    #[cfg(not(target_family = "wasm"))]
    std::env::temp_dir()
}

#[cfg(target_family = "wasm")]
pub mod web {
    pub use super::memory::{Change, put, take_changes, take_finished};
    pub use super::saved::{changes_kept, keep_changes, open_saves, refused};
    pub use super::shared::{borrow, hand_over, share};
}

#[cfg(target_family = "wasm")]
mod saved;

#[cfg(target_family = "wasm")]
mod shared;

#[cfg(all(test, not(target_family = "wasm")))]
mod shared {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use super::memory::Metadata;

    thread_local! {
        pub(super) static AROUND: RefCell<BTreeMap<PathBuf, Vec<u8>>> = RefCell::default();
    }

    pub(super) fn metadata(path: &Path) -> Option<Metadata> {
        AROUND.with_borrow(|files| {
            let file = files.get(path);
            let folder = files.keys().any(|file| file.starts_with(path));
            (file.is_some() || folder).then(|| {
                let length = file.map_or(0, |bytes| bytes.len() as u64);
                Metadata::new(file.is_none(), length, crate::time::SystemTime::now())
            })
        })
    }

    pub(super) fn contents(path: &Path) -> Option<Vec<u8>> {
        AROUND.with_borrow(|files| files.get(path).cloned())
    }

    pub(super) fn names(path: &Path) -> Vec<PathBuf> {
        AROUND.with_borrow(|files| {
            files
                .keys()
                .filter_map(|file| file.strip_prefix(path).ok()?.iter().next())
                .map(PathBuf::from)
                .collect()
        })
    }

    pub(super) fn gone(path: &Path) {
        AROUND.with_borrow_mut(|files| files.remove(path));
    }
}

#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod memory;
