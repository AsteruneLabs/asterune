use asterune_platform::time::SystemTime;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use asterune_collaborate_protocol::model::FileEntry;
use asterune_collaborate_protocol::{DocKey, Op, State};
use asterune_game_core::blobs::BlobHash;
use asterune_game_core::layout;
use serde::{Deserialize, Serialize};

use super::folder::JSON_FILES;

const TEXT_EXTENSIONS: &[&str] = &[
    "rs", "toml", "lock", "md", "txt", "astra", "lua", "json", "texgraph", "wgsl", "glsl", "hlsl",
    "csv", "yaml", "yml", "xml", "svg", "html", "css", "js", "ts", "ron", "cfg", "ini",
];
const TEXT_LIMIT: usize = 1 << 20;

fn files_path(root: &Path) -> PathBuf {
    root.join(".asterune")
        .join("collaborate")
        .join("files.json")
}

pub(crate) fn fetched_dir(root: &Path) -> PathBuf {
    root.join(".asterune").join("collaborate").join("fetched")
}

pub(crate) fn fetched_path(root: &Path, hash: &str) -> Option<PathBuf> {
    BlobHash::parse(hash).map(|_| fetched_dir(root).join(hash))
}

fn inside(relative: &str) -> bool {
    use std::path::Component;
    !relative.contains(['\\', ':', '\0'])
        && relative
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Path::new(relative)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub(crate) fn shared_path(root: &Path, relative: &str) -> bool {
    if !inside(relative) {
        return false;
    }
    let mut parts = relative.split('/');
    let first = parts.next().unwrap_or_default();
    if first == "scenes" || first == "blobs" || layout::GAME_ROOTS.contains(&first) {
        return false;
    }
    if relative.split('/').any(|part| {
        part.is_empty() || part.starts_with('.') || part == "target" || part == "node_modules"
    }) {
        return false;
    }
    if JSON_FILES.contains(&relative) || relative == "sourcemap.json" {
        return false;
    }
    let generated = layout::assets_module::rust_module_path(root)
        .and_then(|module| module.strip_prefix(root).ok().map(slashed));
    generated.as_deref() != Some(relative)
}

fn slashed(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    modified: u64,
    size: u64,
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = asterune_platform::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_nanos() as u64;
    Some(Stamp {
        modified,
        size: meta.len(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Known {
    hash: String,
    #[serde(flatten)]
    stamp: Stamp,
}

enum Content {
    Text(String),
    Bytes(Vec<u8>),
}

impl Content {
    fn read(path: &Path, relative: &str) -> Option<Self> {
        let bytes = asterune_platform::fs::read(path).ok()?;
        let texty = relative
            .rsplit_once('.')
            .is_some_and(|(_, extension)| TEXT_EXTENSIONS.contains(&extension));
        if texty && bytes.len() <= TEXT_LIMIT {
            match String::from_utf8(bytes) {
                Ok(text) => return Some(Content::Text(text)),
                Err(error) => return Some(Content::Bytes(error.into_bytes())),
            }
        }
        Some(Content::Bytes(bytes))
    }

    fn hash(&self) -> String {
        match self {
            Content::Text(text) => hash_of(text.as_bytes()),
            Content::Bytes(bytes) => hash_of(bytes),
        }
    }
}

fn hash_of(bytes: &[u8]) -> String {
    BlobHash::of(bytes).to_hex()
}

fn shared_hash(view: &State, relative: &str) -> Option<String> {
    if let Some(doc) = view.text(&DocKey::File(relative.to_owned())) {
        return Some(hash_of(doc.text().as_bytes()));
    }
    view.file(relative).map(|entry| entry.blob.clone())
}

pub(crate) fn shared_paths(view: &State) -> BTreeSet<String> {
    let mut paths: BTreeSet<String> = view.files().map(|(path, _)| path.clone()).collect();
    for (key, _) in view.texts() {
        if let DocKey::File(path) = key {
            paths.insert(path.clone());
        }
    }
    paths
}

#[derive(Default)]
pub(crate) struct Outgoing {
    pub texts: Vec<(DocKey, String)>,
    pub ops: Vec<Op>,
    pub blobs: Vec<(BlobHash, Arc<[u8]>)>,
}

impl Outgoing {
    pub(crate) fn is_empty(&self) -> bool {
        self.texts.is_empty() && self.ops.is_empty()
    }
}

pub(crate) struct Files {
    root: PathBuf,
    known: BTreeMap<String, Known>,
    changed: bool,
}

impl Files {
    pub(crate) fn open(root: &Path) -> Self {
        let known = asterune_platform::fs::read(files_path(root))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            root: root.to_path_buf(),
            known,
            changed: false,
        }
    }

    pub(crate) fn save(&mut self) {
        if !self.changed {
            return;
        }
        let path = files_path(&self.root);
        let written = path
            .parent()
            .map_or(Ok(()), asterune_platform::fs::create_dir_all)
            .and_then(|()| {
                let bytes = serde_json::to_vec(&self.known).map_err(std::io::Error::other)?;
                asterune_fs::atomic::write(&path, &bytes)
            });
        match written {
            Ok(()) => self.changed = false,
            Err(error) => tracing::warn!(%error, "Failed to save Collaborate file list"),
        }
    }

    fn scan(&self) -> BTreeMap<String, Stamp> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Stamp>) {
            let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(relative) = path.strip_prefix(root) else {
                    continue;
                };
                let relative = slashed(relative);
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    let skipped =
                        name.starts_with('.') || name == "target" || name == "node_modules";
                    let top = !relative.contains('/');
                    if skipped
                        || (top
                            && (relative == "scenes"
                                || relative == "blobs"
                                || layout::GAME_ROOTS.contains(&relative.as_str())))
                    {
                        continue;
                    }
                    walk(root, &path, out);
                } else if kind.is_file()
                    && shared_path(root, &relative)
                    && let Some(stamp) = stamp_of(&path)
                {
                    out.insert(relative, stamp);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.root, &self.root, &mut out);
        out
    }

    pub(crate) fn capture(&mut self, view: &State) -> Outgoing {
        let mut out = Outgoing::default();
        let on_disk = self.scan();
        for (relative, stamp) in &on_disk {
            if self
                .known
                .get(relative)
                .is_some_and(|known| known.stamp == *stamp)
            {
                continue;
            }
            let Some(content) = Content::read(&self.root.join(relative), relative) else {
                continue;
            };
            let hash = content.hash();
            let unchanged = self
                .known
                .get(relative)
                .is_some_and(|known| known.hash == hash);
            self.known.insert(
                relative.clone(),
                Known {
                    hash: hash.clone(),
                    stamp: *stamp,
                },
            );
            self.changed = true;
            if unchanged || shared_hash(view, relative).as_deref() == Some(hash.as_str()) {
                continue;
            }
            let doc = DocKey::File(relative.clone());
            match content {
                Content::Text(text) => {
                    if view.file(relative).is_some() {
                        out.ops.push(Op::File {
                            path: relative.clone(),
                            entry: None,
                        });
                    }
                    out.texts.push((doc, text));
                }
                Content::Bytes(bytes) => {
                    if view.text(&doc).is_some() {
                        out.ops.push(Op::Text { doc, update: None });
                    }
                    let size = bytes.len() as u64;
                    out.blobs.push((BlobHash::of(&bytes), Arc::from(bytes)));
                    out.ops.push(Op::File {
                        path: relative.clone(),
                        entry: Some(FileEntry { blob: hash, size }),
                    });
                }
            }
        }
        let gone: Vec<String> = self
            .known
            .keys()
            .filter(|relative| !on_disk.contains_key(*relative))
            .cloned()
            .collect();
        for relative in gone {
            let known = self.known.remove(&relative).map(|known| known.hash);
            self.changed = true;
            if shared_hash(view, &relative) != known {
                continue;
            }
            let doc = DocKey::File(relative.clone());
            if view.text(&doc).is_some() {
                out.ops.push(Op::Text { doc, update: None });
            } else {
                out.ops.push(Op::File {
                    path: relative,
                    entry: None,
                });
            }
        }
        out
    }

    pub(crate) fn write(
        &mut self,
        view: &State,
        paths: impl IntoIterator<Item = String>,
        blob: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Vec<(String, String)> {
        let mut missing = Vec::new();
        for relative in paths {
            if !shared_path(&self.root, &relative) {
                continue;
            }
            let path = self.root.join(&relative);
            let on_disk = match (stamp_of(&path), self.known.get(&relative)) {
                (Some(stamp), Some(known)) if known.stamp == stamp => Some(known.hash.clone()),
                (Some(_), _) => Content::read(&path, &relative).map(|content| content.hash()),
                (None, _) => None,
            };
            let wanted = shared_hash(view, &relative);
            if on_disk == wanted {
                self.keep(&relative, &path, wanted);
                continue;
            }
            if on_disk != self.known.get(&relative).map(|known| known.hash.clone()) {
                continue;
            }
            let written = if let Some(doc) = view.text(&DocKey::File(relative.clone())) {
                write_file(&path, doc.text().as_bytes())
            } else if let Some(entry) = view.file(&relative) {
                match blob(&entry.blob) {
                    Some(bytes) if hash_of(&bytes) == entry.blob => write_file(&path, &bytes),
                    _ => {
                        missing.push((relative.clone(), entry.blob.clone()));
                        continue;
                    }
                }
            } else {
                asterune_platform::fs::remove_file(&path).or_else(|error| match error.kind() {
                    std::io::ErrorKind::NotFound => Ok(()),
                    _ => Err(error),
                })
            };
            match written {
                Ok(()) => self.keep(&relative, &path, wanted),
                Err(error) => {
                    tracing::warn!(%error, path = relative, "Failed to write Collaborate file")
                }
            }
        }
        missing
    }

    fn keep(&mut self, relative: &str, path: &Path, hash: Option<String>) {
        let next = hash
            .zip(stamp_of(path))
            .map(|(hash, stamp)| Known { hash, stamp });
        if self.known.get(relative) != next.as_ref() {
            match next {
                Some(known) => self.known.insert(relative.to_owned(), known),
                None => self.known.remove(relative),
            };
            self.changed = true;
        }
    }

    pub(crate) fn forget(&mut self, relative: &str) {
        if self.known.remove(relative).is_some() {
            self.changed = true;
        }
    }

    pub(crate) fn every_path(&self, view: &State) -> BTreeSet<String> {
        let mut paths = shared_paths(view);
        paths.extend(self.known.keys().cloned());
        paths
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent)?;
    }
    asterune_fs::atomic::write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_collaborate_protocol::{Author, Session};

    fn session() -> Session {
        let me = Author {
            account: 1,
            device: 1,
            agent: None,
        };
        Session::new(me, State::new(1), 0)
    }

    fn send(session: &mut Session, out: Outgoing) {
        let mut ops = out.ops;
        ops.extend(session.text_ops(out.texts, "me"));
        if !ops.is_empty() {
            session.edit(ops, "Files", None, 1);
        }
    }

    fn put(root: &Path, relative: &str, bytes: &[u8]) {
        write_file(&root.join(relative), bytes).unwrap();
    }

    #[test]
    fn only_project_files_travel() {
        let root = asterune_testkit::scratch("collaborate-files-filter");
        for (relative, shared) in [
            ("src/lib.rs", true),
            ("assets/Images/a.png", true),
            ("asterune.lock", true),
            ("Cargo.toml", true),
            ("scenes/main/World.json", false),
            ("Shared/Main.astra", false),
            ("blobs/ab/cd", false),
            (".asterune/collaborate/files.json", false),
            ("game/target/debug/x", false),
            ("asterune.json", false),
            ("sourcemap.json", false),
            ("/etc/passwd", false),
            ("C:/Users/x/a.txt", false),
            ("src/a\\..\\..\\..\\evil.bat", false),
            ("src/../../evil.txt", false),
            ("src//a.txt", false),
            ("src/./a.txt", false),
        ] {
            assert_eq!(shared_path(&root, relative), shared, "{relative}");
        }
    }

    #[test]
    fn fetch_path_accepts_only_blob_names() {
        let root = Path::new("project");
        let hash = BlobHash::of(b"bytes").to_hex();
        assert_eq!(
            fetched_path(root, &hash),
            Some(root.join(".asterune/collaborate/fetched").join(&hash))
        );
        let short = &hash[..hash.len() - 1];
        for bad in ["", "../../x", short, &format!("{short}g")] {
            assert_eq!(fetched_path(root, bad), None, "{bad}");
        }
    }

    #[test]
    fn edits_sync_bidirectionally() {
        let a = asterune_testkit::scratch("collaborate-files-a");
        let b = asterune_testkit::scratch("collaborate-files-b");
        put(&a, "src/lib.rs", b"fn main() {}\n");
        put(&a, "assets/a.png", &[0x89, b'P', b'N', b'G', 0xff]);
        put(&a, "scenes/x.json", b"{}");
        let mut shared = session();
        let mut files_a = Files::open(&a);
        let out = files_a.capture(shared.view());
        assert_eq!(out.texts.len(), 1);
        assert_eq!(out.blobs.len(), 1);
        let blobs: BTreeMap<String, Vec<u8>> = out
            .blobs
            .iter()
            .map(|(hash, bytes)| (hash.to_hex(), bytes.to_vec()))
            .collect();
        send(&mut shared, out);
        assert!(
            files_a.capture(shared.view()).is_empty(),
            "nothing new the second time"
        );

        let mut files_b = Files::open(&b);
        let fetch = |hash: &str| blobs.get(hash).cloned();
        let paths = files_b.every_path(shared.view());
        assert!(files_b.write(shared.view(), paths, &fetch).is_empty());
        assert_eq!(
            asterune_platform::fs::read(b.join("src/lib.rs")).unwrap(),
            b"fn main() {}\n"
        );
        assert_eq!(
            asterune_platform::fs::read(b.join("assets/a.png")).unwrap(),
            [0x89, b'P', b'N', b'G', 0xff]
        );
        assert!(!b.join("scenes/x.json").exists());
        assert!(
            files_b.capture(shared.view()).is_empty(),
            "what was written is no edit"
        );

        asterune_platform::fs::remove_file(b.join("assets/a.png")).unwrap();
        let out = files_b.capture(shared.view());
        assert_eq!(out.ops.len(), 1);
        send(&mut shared, out);
        files_a.write(shared.view(), ["assets/a.png".to_owned()], &fetch);
        assert!(!a.join("assets/a.png").exists());
    }

    #[test]
    fn unsent_local_edit_is_not_overwritten() {
        let root = asterune_testkit::scratch("collaborate-files-unsent");
        put(&root, "notes.md", b"one\n");
        let mut shared = session();
        let mut files = Files::open(&root);
        let out = files.capture(shared.view());
        send(&mut shared, out);
        let changed = shared.text_ops(
            [(DocKey::File("notes.md".into()), "theirs\n".to_owned())],
            "them",
        );
        shared.edit(changed, "Theirs", None, 1);
        put(&root, "notes.md", b"mine, longer\n");
        files.write(shared.view(), ["notes.md".to_owned()], &|_| None);
        assert_eq!(
            asterune_platform::fs::read(root.join("notes.md")).unwrap(),
            b"mine, longer\n"
        );
        let out = files.capture(shared.view());
        assert_eq!(
            out.texts,
            vec![(DocKey::File("notes.md".into()), "mine, longer\n".to_owned())]
        );
    }

    #[test]
    fn restart_reads_only_changed_files() {
        let root = asterune_testkit::scratch("collaborate-files-restart");
        put(&root, "a.txt", b"a");
        let mut shared = session();
        let mut files = Files::open(&root);
        let out = files.capture(shared.view());
        send(&mut shared, out);
        files.save();
        let changed = shared.text_ops([(DocKey::File("a.txt".into()), "b".to_owned())], "them");
        shared.edit(changed, "Theirs", None, 1);
        let mut files = Files::open(&root);
        assert!(files.capture(shared.view()).is_empty());
        let paths = files.every_path(shared.view());
        files.write(shared.view(), paths, &|_| None);
        assert_eq!(
            asterune_platform::fs::read(root.join("a.txt")).unwrap(),
            b"b"
        );
    }
}
