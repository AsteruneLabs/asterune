use asterune_platform::time::{Duration, Instant};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use asterune_game_core::assets::{self, Library};
use asterune_studio_services::session::watch;

const FRESH_FOR: Duration = Duration::from_secs(1);

const IN_MEMORY: &[&str] = &[
    "document.",
    "selection.",
    "lang.",
    "lineage.",
    "process.",
    "settings.",
    "viewport.",
];

const WRITES: &[&str] = &[
    "save",
    "write",
    "create",
    "new",
    "move",
    "rename",
    "delete",
    "remove",
    "import",
    "export",
    "apply",
    "bake",
    "seed",
    "install",
    "uninstall",
    "revert",
    "discard",
    "restore",
    "reload",
    "commit",
    "copy",
    "duplicate",
    "fix",
    "add",
    "run",
    "update",
    "publish",
    "relocate",
    "generate",
    "capture",
    "finish",
    "make",
    "set",
    "use",
    "unlink",
    "edit",
    "reset",
    "folder",
    "convert",
];

fn may_write(method: &str) -> bool {
    if IN_MEMORY.iter().any(|domain| method.starts_with(domain)) {
        return false;
    }
    let operation = method
        .rsplit_once('.')
        .map_or(method, |(_, operation)| operation);
    WRITES.iter().any(|verb| operation.starts_with(verb))
}

struct Look<T> {
    root: PathBuf,
    own_writes: u64,
    at: Instant,
    value: T,
}

#[derive(Default)]
pub(super) struct DiskLooks {
    assets: RefCell<Option<Look<Rc<Library>>>>,
    scenes: RefCell<Option<Look<u64>>>,
}

fn reuse<T: Clone>(slot: &RefCell<Option<Look<T>>>, root: &Path, make: impl FnOnce() -> T) -> T {
    let own_writes = watch::own_writes();
    if let Some(look) = &*slot.borrow()
        && look.root == root
        && look.own_writes == own_writes
        && look.at.elapsed() < FRESH_FOR
    {
        return look.value.clone();
    }
    let value = make();
    *slot.borrow_mut() = Some(Look {
        root: root.to_path_buf(),
        own_writes,
        at: Instant::now(),
        value: value.clone(),
    });
    value
}

impl DiskLooks {
    pub(super) fn assets(&self, root: &Path) -> Rc<Library> {
        reuse(&self.assets, root, || Rc::new(assets::scan(root)))
    }

    pub(super) fn scenes(&self, root: &Path, stamp: impl FnOnce(&Path) -> u64) -> u64 {
        reuse(&self.scenes, root, || stamp(root))
    }

    pub(super) fn note_call(&self, method: &str) {
        if may_write(method) {
            self.forget();
        }
    }

    pub(super) fn forget(&self) {
        self.assets.borrow_mut().take();
        self.scenes.borrow_mut().take();
    }
}

#[cfg(test)]
mod tests {
    use super::may_write;

    #[test]
    fn may_write_by_verb_outside_memory_domains() {
        for write in [
            "project.save",
            "assets.move",
            "bake.run",
            "texgraph.exportAll",
            "assets.createFolder",
        ] {
            assert!(may_write(write), "{write}");
        }
        for read in [
            "curves.describe",
            "rig.of",
            "debugger.poll",
            "agents.activity",
            "assets.list",
            "document.command",
            "settings.setTheme",
            "viewport.state",
        ] {
            assert!(!may_write(read), "{read}");
        }
    }
}
