use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::atomic_file;

const FORMAT: u32 = 2;

pub type Overlay = asterune_game_core::layout::Overlay;

pub use asterune_game_core::layout::{decode_overlay, encode_overlay};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub format: u32,
    pub root: String,
    pub place: String,
    pub name: String,
    pub saved_at: u64,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buffers: BTreeMap<String, String>,
    #[serde(default)]
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct Recovery {
    directory: PathBuf,
    root: PathBuf,
    serial: Arc<Mutex<WriteOrder>>,
}

#[derive(Debug, Default)]
struct WriteOrder {
    next: u64,
    latest: BTreeMap<String, u64>,
}

impl WriteOrder {
    fn reserve(&mut self, slot: String) -> u64 {
        self.next += 1;
        self.latest.insert(slot, self.next);
        self.next
    }
}

impl Recovery {
    pub fn for_project(root: &Path) -> Option<Self> {
        Some(Self {
            directory: super::state_directory()?
                .join("recovery")
                .join(super::project_key(root)),
            root: root.to_path_buf(),
            serial: Arc::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, WriteOrder> {
        self.serial.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn reserve(&self, place: &str) -> u64 {
        self.lock().reserve(Self::slot(place))
    }

    pub fn slot(place: &str) -> String {
        place
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }

    fn files(&self, slot: &str) -> (PathBuf, PathBuf) {
        (
            self.directory.join(format!("{slot}.files")),
            self.directory.join(format!("{slot}.json")),
        )
    }

    pub fn write(
        &self,
        place: &str,
        name: &str,
        overlay: &Overlay,
        buffers: BTreeMap<String, String>,
        reason: &str,
    ) -> Result<Meta> {
        self.write_if(place, name, overlay, buffers, reason, None, || true)
            .map(|meta| meta.expect("an unconditional recovery copy is written"))
    }

    pub fn write_if(
        &self,
        place: &str,
        name: &str,
        overlay: &Overlay,
        buffers: BTreeMap<String, String>,
        reason: &str,
        reservation: Option<u64>,
        wanted: impl FnOnce() -> bool,
    ) -> Result<Option<Meta>> {
        let mut order = self.lock();
        let slot = Self::slot(place);
        if !wanted() || reservation.is_some_and(|ticket| order.latest.get(&slot) != Some(&ticket)) {
            return Ok(None);
        }
        if reservation.is_none() {
            order.reserve(slot.clone());
        }
        asterune_platform::fs::create_dir_all(&self.directory)
            .with_context(|| format!("cannot create {}", self.directory.display()))?;
        let (document, meta_path) = self.files(&slot);
        atomic_file::write_private(&document, &encode_overlay(overlay))?;
        let meta = Meta {
            format: FORMAT,
            root: self.root.display().to_string(),
            place: place.to_owned(),
            name: name.to_owned(),
            saved_at: super::now_seconds(),
            pid: asterune_platform::process_id(),
            buffers,
            reason: reason.to_owned(),
        };
        atomic_file::write_private(&meta_path, &serde_json::to_vec_pretty(&meta)?)?;
        Ok(Some(meta))
    }

    pub fn read(&self, place: &str) -> Option<(Meta, Overlay)> {
        let _serial = self.lock();
        let (document, meta_path) = self.files(&Self::slot(place));
        let meta: Meta =
            serde_json::from_slice(&asterune_platform::fs::read(meta_path).ok()?).ok()?;
        if meta.format > FORMAT {
            return None;
        }
        let overlay = decode_overlay(&asterune_platform::fs::read(document).ok()?)?;
        Some((meta, overlay))
    }

    pub fn meta(&self, place: &str) -> Option<Meta> {
        let _serial = self.lock();
        let (_, meta_path) = self.files(&Self::slot(place));
        serde_json::from_slice(&asterune_platform::fs::read(meta_path).ok()?).ok()
    }

    pub fn list(&self) -> Vec<Meta> {
        let _serial = self.lock();
        let Ok(entries) = asterune_platform::fs::read_dir(&self.directory) else {
            return Vec::new();
        };
        let mut found: Vec<Meta> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
            })
            .filter_map(|entry| {
                serde_json::from_slice(&asterune_platform::fs::read(entry.path()).ok()?).ok()
            })
            .filter(|meta: &Meta| {
                asterune_platform::fs::is_file(&self.files(&Self::slot(&meta.place)).0)
            })
            .collect();
        found.sort_by_key(|meta| std::cmp::Reverse(meta.saved_at));
        found
    }

    pub fn discard(&self, place: &str) {
        let mut order = self.lock();
        let slot = Self::slot(place);
        order.reserve(slot.clone());
        let (document, meta_path) = self.files(&slot);
        let _ = asterune_platform::fs::remove_file(meta_path);
        let _ = asterune_platform::fs::remove_file(document);
        let _ = asterune_platform::fs::remove_dir(&self.directory);
    }

    pub fn is_orphan(meta: &Meta) -> bool {
        meta.pid != asterune_platform::process_id() && !super::process_alive(meta.pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(path: &str, bytes: &[u8]) -> Overlay {
        let mut overlay = Overlay::new();
        overlay.insert(path.to_owned(), Some(bytes.to_vec()));
        overlay.insert("gone.json".to_owned(), None);
        overlay
    }

    fn pinned(tag: &str) -> (PathBuf, PathBuf) {
        let state = asterune_testkit::scratch(&format!("{tag}-state"));
        let root = asterune_testkit::scratch(&format!("{tag}-project"));
        super::super::pin_state_for_test(Some(state.clone()));
        (state, root)
    }

    #[test]
    fn copy_round_trips_and_is_discarded() {
        let (state, root) = pinned("recovery-round-trip");
        let recovery = Recovery::for_project(&root).expect("a pinned state directory");
        assert!(recovery.read("lobby").is_none());
        let mut buffers = BTreeMap::new();
        buffers.insert("42".to_owned(), "print('unsaved')".to_owned());
        recovery
            .write(
                "lobby",
                "Lobby",
                &one("a.json", b"ASTX"),
                buffers.clone(),
                "autosave",
            )
            .unwrap();
        let (meta, overlay) = recovery.read("lobby").expect("the copy");
        assert_eq!(overlay, one("a.json", b"ASTX"));
        assert_eq!(meta.place, "lobby");
        assert_eq!(meta.name, "Lobby");
        assert_eq!(meta.buffers, buffers);
        assert_eq!(meta.pid, asterune_platform::process_id());
        assert!(!Recovery::is_orphan(&meta), "ours is not an orphan");
        assert_eq!(recovery.list().len(), 1);
        recovery
            .write("main", "World", &one("w", b"W"), BTreeMap::new(), "crash")
            .unwrap();
        assert_eq!(recovery.list().len(), 2);
        recovery.discard("lobby");
        assert!(recovery.read("lobby").is_none());
        assert_eq!(recovery.list().len(), 1);
        recovery.discard("main");
        assert!(recovery.list().is_empty());
        super::super::pin_state_for_test(None);
        asterune_platform::fs::remove_dir_all(state).unwrap();
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn studio_crash_leaves_orphaned_recovery() {
        let meta = Meta {
            pid: u32::MAX - 7,
            ..Meta::default()
        };
        assert!(Recovery::is_orphan(&meta));
    }

    #[test]
    fn slots_are_file_names() {
        assert_eq!(Recovery::slot("lobby-2"), "lobby-2");
        assert_eq!(Recovery::slot("../x"), "___x");
    }

    #[test]
    fn concurrent_copies_are_read_with_own_metadata() {
        let (_state, root) = pinned("recovery-concurrent");
        let recovery = Recovery::for_project(&root).unwrap();
        asterune_platform::thread::scope(|scope| {
            for name in ["first", "second"] {
                let recovery = recovery.clone();
                scope.spawn(move || {
                    for _ in 0..20 {
                        recovery
                            .write(
                                "main",
                                name,
                                &one(name, name.as_bytes()),
                                BTreeMap::new(),
                                "autosave",
                            )
                            .unwrap();
                        let (meta, overlay) = recovery.read("main").unwrap();
                        assert!(overlay.contains_key(&meta.name));
                    }
                });
            }
        });
        crate::session::pin_state_for_test(None);
    }

    #[test]
    fn cancellation_is_checked_under_recovery_write_lock() {
        let (_state, root) = pinned("recovery-cancelled");
        let recovery = Recovery::for_project(&root).unwrap();
        recovery
            .write(
                "main",
                "new",
                &one("new", b"new"),
                BTreeMap::new(),
                "device",
            )
            .unwrap();
        let reservation = recovery.reserve("main");
        let guard = recovery.lock();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writer = recovery.clone();
        let cancelled = Arc::clone(&cancel);
        let thread = asterune_platform::thread::spawn(move || {
            writer
                .write_if(
                    "main",
                    "old",
                    &one("old", b"old"),
                    BTreeMap::new(),
                    "autosave",
                    Some(reservation),
                    || !cancelled.load(std::sync::atomic::Ordering::SeqCst),
                )
                .unwrap()
        });
        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(guard);
        assert!(thread.join().unwrap().is_none());
        assert_eq!(recovery.read("main").unwrap().1, one("new", b"new"));
        crate::session::pin_state_for_test(None);
    }

    #[test]
    fn newer_reservation_supersedes_only_own_scene() {
        let (_state, root) = pinned("recovery-reservation");
        let recovery = Recovery::for_project(&root).unwrap();
        let old = recovery.reserve("lobby");
        let other = recovery.reserve("arena");
        let new = recovery.reserve("lobby");
        assert!(
            recovery
                .write_if(
                    "lobby",
                    "new",
                    &one("new", b"new"),
                    BTreeMap::new(),
                    "device",
                    Some(new),
                    || true
                )
                .unwrap()
                .is_some()
        );
        assert!(
            recovery
                .write_if(
                    "lobby",
                    "old",
                    &one("old", b"old"),
                    BTreeMap::new(),
                    "autosave",
                    Some(old),
                    || true
                )
                .unwrap()
                .is_none()
        );
        assert!(
            recovery
                .write_if(
                    "arena",
                    "other",
                    &one("other", b"other"),
                    BTreeMap::new(),
                    "autosave",
                    Some(other),
                    || true
                )
                .unwrap()
                .is_some()
        );
        assert_eq!(recovery.read("lobby").unwrap().1, one("new", b"new"));
        assert_eq!(recovery.read("arena").unwrap().1, one("other", b"other"));
        crate::session::pin_state_for_test(None);
    }
}
