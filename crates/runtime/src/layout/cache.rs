use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{Stamp, modified_ns};
use crate::serialize::props::{PropRecord, PropVal, SCENE_RAW_PROP};

const SHARD_MAGIC: [u8; 8] = *b"ASTSHD\x01\n";
const INDEX_MAGIC: [u8; 8] = *b"ASTIDX\x01\n";
pub const SHARD_VERSION: u32 = 5;
pub const DEFAULT_CAP_BYTES: u64 = 4 * 1024 * 1024 * 1024;

pub fn cap_bytes() -> u64 {
    asterune_env::CACHE_GB
        .parse::<f64>()
        .filter(|gb| gb.is_finite() && *gb >= 0.0)
        .map_or(DEFAULT_CAP_BYTES, |gb| {
            (gb * 1024.0 * 1024.0 * 1024.0) as u64
        })
}

pub fn cache_dir(root: &Path) -> PathBuf {
    root.join(crate::blobs::CACHE_DIRECTORY)
}

pub(crate) struct ShardCache {
    shards: PathBuf,
    index_path: PathBuf,
    initial: HashMap<String, Stamp>,
    updated: Mutex<HashMap<String, Stamp>>,
    changed: AtomicBool,
}

impl ShardCache {
    pub(crate) fn open(root: &Path, place: &str) -> Self {
        let dir = cache_dir(root);
        let index_path = dir.join(format!("index-{place}.bin"));
        let initial = asterune_platform::fs::read(&index_path)
            .ok()
            .and_then(|bytes| read_index(&bytes))
            .unwrap_or_default();
        Self {
            shards: dir.join("shards"),
            index_path,
            initial,
            updated: Mutex::new(HashMap::new()),
            changed: AtomicBool::new(false),
        }
    }

    fn shard_path(&self, rel: &str, hash: &[u8; 16]) -> PathBuf {
        let mut key = Vec::with_capacity(rel.len() + 17);
        key.extend_from_slice(hash);
        key.push(0);
        key.extend_from_slice(rel.as_bytes());
        self.shards
            .join(format!("{}.bin", crate::blobs::BlobHash::of(&key).to_hex()))
    }

    pub(crate) fn has_entry(&self, rel: &str) -> bool {
        self.initial.contains_key(rel)
    }

    pub(crate) fn lookup(
        &self,
        rel: &str,
        meta: &asterune_platform::fs::Metadata,
    ) -> Option<(Stamp, Vec<PropRecord>)> {
        let stamp = *self.initial.get(rel)?;
        if stamp.len != meta.len()
            || stamp.modified_ns != modified_ns(meta)
            || stamp.modified_ns == 0
        {
            return None;
        }
        let path = self.shard_path(rel, &stamp.hash);
        let bytes = asterune_platform::fs::read(&path).ok()?;
        match read_shard(&bytes) {
            Some(records) => Some((stamp, records)),
            None => {
                let _ = asterune_platform::fs::remove_file(&path);
                None
            }
        }
    }

    pub(crate) fn store(&self, rel: &str, stamp: &Stamp, records: &[&PropRecord]) {
        let path = self.shard_path(rel, &stamp.hash);
        if !asterune_platform::fs::is_file(&path) {
            let items: Vec<PropRecord> = records
                .iter()
                .map(|record| (*record).clone_record())
                .collect();
            let shards = self.shards.clone();
            crate::blobs::background(move || {
                let bytes = write_shard(&items);
                let cache = shards.parent().map(Path::to_path_buf).unwrap_or_default();
                if crate::blobs::cache_owner_exists(&cache)
                    && asterune_platform::fs::create_dir_all(&shards).is_ok()
                {
                    let _ = asterune_fs::atomic::Options::default()
                        .sync(false)
                        .write(&path, &bytes);
                }
            });
        }
        if let Ok(mut updated) = self.updated.lock() {
            updated.insert(rel.to_owned(), *stamp);
            self.changed.store(true, Ordering::Relaxed);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn note_written(&self, rel: &str, stamp: &Stamp, records: &[&PropRecord]) {
        self.store(rel, stamp, records);
    }

    pub(crate) fn save_index(&self) {
        if !self.changed.load(Ordering::Relaxed) {
            return;
        }
        let Ok(updated) = self.updated.lock() else {
            return;
        };
        let mut merged = self.initial.clone();
        for (key, stamp) in updated.iter() {
            merged.insert(key.clone(), *stamp);
        }
        drop(updated);
        if let Some(parent) = self.index_path.parent()
            && crate::blobs::cache_owner_exists(parent)
            && asterune_platform::fs::create_dir_all(parent).is_ok()
        {
            let _ = asterune_fs::atomic::Options::default()
                .sync(false)
                .write(&self.index_path, &write_index(&merged));
        }
    }
}

impl PropRecord {
    pub(crate) fn clone_record(&self) -> PropRecord {
        PropRecord {
            id: self.id,
            class: self.class.clone(),
            parent: self.parent,
            props: self.props.clone(),
        }
    }
}

fn write_shard(items: &[PropRecord]) -> Vec<u8> {
    let (payload, ids) = crate::serialize::save_prop_records(items);
    let mut out = Vec::with_capacity(16 + ids.len() * 8 + payload.len());
    out.extend_from_slice(&SHARD_MAGIC);
    out.extend_from_slice(&SHARD_VERSION.to_le_bytes());
    out.extend_from_slice(&(ids.len() as u32).to_le_bytes());
    for id in &ids {
        out.extend_from_slice(&id.to_le_bytes());
    }
    out.extend_from_slice(&payload);
    out
}

fn read_shard(bytes: &[u8]) -> Option<Vec<PropRecord>> {
    if bytes.len() < 16 || bytes[..8] != SHARD_MAGIC {
        return None;
    }
    if u32::from_le_bytes(bytes[8..12].try_into().ok()?) != SHARD_VERSION {
        return None;
    }
    let count = u32::from_le_bytes(bytes[12..16].try_into().ok()?) as usize;
    let ids_end = 16usize.checked_add(count.checked_mul(8)?)?;
    let ids: Vec<u64> = bytes
        .get(16..ids_end)?
        .as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| u64::from_le_bytes(*chunk))
        .collect();
    let mut records = crate::serialize::load_prop_records(&bytes[ids_end..], &ids).ok()?;
    for record in &mut records {
        if let Some(PropVal::String(raw)) = record.props.get(SCENE_RAW_PROP)
            && raw.is_empty()
        {
            record.props.remove(SCENE_RAW_PROP);
        }
    }
    Some(records)
}

fn write_index(index: &HashMap<String, Stamp>) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + index.len() * 64);
    out.extend_from_slice(&INDEX_MAGIC);
    out.extend_from_slice(&SHARD_VERSION.to_le_bytes());
    out.extend_from_slice(&(index.len() as u32).to_le_bytes());
    let mut entries: Vec<_> = index.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    for (path, stamp) in entries {
        out.extend_from_slice(&(path.len() as u32).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&stamp.len.to_le_bytes());
        out.extend_from_slice(&stamp.modified_ns.to_le_bytes());
        out.extend_from_slice(&stamp.hash);
    }
    out
}

fn read_index(bytes: &[u8]) -> Option<HashMap<String, Stamp>> {
    if bytes.len() < 16 || bytes[..8] != INDEX_MAGIC {
        return None;
    }
    if u32::from_le_bytes(bytes[8..12].try_into().ok()?) != SHARD_VERSION {
        return None;
    }
    let count = u32::from_le_bytes(bytes[12..16].try_into().ok()?) as usize;
    let mut at = 16usize;
    let mut index = HashMap::with_capacity(count.min(1 << 20));
    for _ in 0..count {
        let len = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        at += 4;
        let path = std::str::from_utf8(bytes.get(at..at + len)?)
            .ok()?
            .to_owned();
        at += len;
        let file_len = u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?);
        at += 8;
        let modified = u128::from_le_bytes(bytes.get(at..at + 16)?.try_into().ok()?);
        at += 16;
        let hash: [u8; 16] = bytes.get(at..at + 16)?.try_into().ok()?;
        at += 16;
        index.insert(
            path,
            Stamp {
                len: file_len,
                modified_ns: modified,
                hash,
            },
        );
    }
    Some(index)
}

pub fn prune(root: &Path, cap: u64) -> u64 {
    let mut files = Vec::new();
    for sub in ["shards", "meshes"] {
        let Ok(entries) = asterune_platform::fs::read_dir(cache_dir(root).join(sub)) else {
            continue;
        };
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                let used = meta.accessed().or_else(|_| meta.modified()).ok();
                files.push((used, meta.len(), entry.path()));
            }
        }
    }
    let total: u64 = files.iter().map(|(_, len, _)| len).sum();
    if total <= cap {
        return 0;
    }
    files.sort_by_key(|(used, _, _)| *used);
    let mut removed = 0;
    for (_, len, path) in files {
        if total - removed <= cap {
            break;
        }
        if asterune_platform::fs::remove_file(&path).is_ok() {
            removed += len;
        }
    }
    removed
}
