use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use asterune_collaborate_protocol::client::{TokenStore, new_replica};
use asterune_collaborate_protocol::model::Snapshot;
use asterune_collaborate_protocol::{Op, RegionEvent, State, Value};
use asterune_game_core::blobs::{BlobError, BlobHash, BlobKind, BlobSource, BlobStore};
use asterune_game_core::layout;
use asterune_studio_document::document::Captured;
use serde::{Deserialize, Serialize};

use crate::StudioDocument;

pub(crate) const JSON_FILES: [&str; 3] = ["asterune.json", "settings.json", "input.json"];
pub(crate) const SCENES_DOC: &str = "collaborate.scenes";

pub(crate) fn has_scene(state: &State, key: &str) -> bool {
    state
        .json(SCENES_DOC)
        .is_some_and(|document| document.get(&[key.to_owned()]).is_some())
}

pub(crate) fn scene_ops(root: &Path, key: &str, state: &State, open: Captured) -> Captured {
    let mut ops = Vec::new();
    let mut fresh = HashSet::new();
    for op in open.ops {
        match op {
            Op::Create { records } => {
                let records: Vec<_> = records
                    .into_iter()
                    .filter(|record| !state.contains(record.id))
                    .collect();
                fresh.extend(records.iter().map(|record| record.id));
                if !records.is_empty() {
                    ops.push(Op::Create { records });
                }
            }
            op @ Op::Region { .. } => ops.push(op),
            _ => {}
        }
    }
    let title = layout::read_scene_template(root, key, &layout::ReadOptions::default())
        .map(|template| template.about.title.clone())
        .unwrap_or_default();
    ops.push(Op::Json {
        doc: SCENES_DOC.to_owned(),
        path: vec![key.to_owned()],
        value: Some(Value::json(&serde_json::json!({ "title": title }))),
    });
    let texts = open
        .texts
        .into_iter()
        .filter(|(id, _)| fresh.contains(id))
        .collect();
    Captured {
        ops,
        blobs: open.blobs,
        texts,
    }
}
pub(crate) const WORKSPACE: &str = "main";
const BATCH_BYTES: usize = 2 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CollaborateLink {
    pub server: String,
    pub project: String,
    pub workspace: String,
    pub replica: u64,
}

fn collaborate_directory(root: &Path) -> PathBuf {
    root.join(".asterune").join("collaborate")
}

pub(crate) fn link_path(root: &Path) -> PathBuf {
    crate::code::trust::share_link(root)
}

fn json_synced_path(root: &Path) -> PathBuf {
    collaborate_directory(root).join("json-synced.json")
}

pub(crate) fn read_json_synced(root: &Path) -> HashMap<String, serde_json::Value> {
    asterune_platform::fs::read(json_synced_path(root))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn write_json_synced(root: &Path, synced: &HashMap<String, serde_json::Value>) {
    let path = json_synced_path(root);
    let written = serde_json::to_vec(synced)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            if let Some(parent) = path.parent() {
                asterune_platform::fs::create_dir_all(parent)?;
            }
            asterune_fs::atomic::write(&path, &bytes)
        });
    if let Err(error) = written {
        tracing::warn!(%error, "Failed to write Collaborate JSON sync record");
    }
}

pub(crate) fn pending_path(root: &Path) -> PathBuf {
    collaborate_directory(root).join("pending.log")
}

fn cache_path(root: &Path) -> PathBuf {
    collaborate_directory(root).join("state.bin")
}

pub(crate) fn read_link(root: &Path) -> Option<CollaborateLink> {
    let bytes = asterune_platform::fs::read(link_path(root)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn write_link(root: &Path, link: &CollaborateLink) -> Result<()> {
    let path = link_path(root);
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent)?;
    }
    asterune_fs::atomic::write(&path, &serde_json::to_vec_pretty(link)?)?;
    Ok(())
}

fn review_next_path(root: &Path) -> PathBuf {
    collaborate_directory(root).join("review-next")
}

pub(crate) fn write_review_next(root: &Path, branch: &str) -> Result<()> {
    asterune_platform::fs::create_dir_all(collaborate_directory(root))?;
    asterune_platform::fs::write(review_next_path(root), branch)?;
    Ok(())
}

pub(crate) fn take_review_next(root: &Path) -> Option<String> {
    let path = review_next_path(root);
    let name = asterune_platform::fs::read_to_string(&path).ok()?;
    let _ = asterune_platform::fs::remove_file(&path);
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

pub(crate) fn forget_workspace(root: &Path) -> Result<()> {
    for path in [cache_path(root), pending_path(root)] {
        match asterune_platform::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn read_cache(root: &Path, text_client: u64) -> Option<(State, u64)> {
    let bytes = asterune_platform::fs::read(cache_path(root)).ok()?;
    let (seq, snapshot): (u64, Vec<u8>) = bincode::deserialize(&bytes).ok()?;
    let snapshot = Snapshot::decode(&snapshot).ok()?;
    let state = State::from_snapshot_owned(snapshot, text_client).ok()?;
    Some((state, seq))
}

pub(crate) fn write_cache(root: &Path, state: &State, seq: u64) -> Result<()> {
    let path = cache_path(root);
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent)?;
    }
    let bytes = bincode::serialize(&(seq, state.to_snapshot().encode()))?;
    asterune_fs::atomic::write(&path, &bytes)?;
    Ok(())
}

pub(crate) fn batches(ops: Vec<Op>) -> Vec<Vec<Op>> {
    let size = |op: &Op| bincode::serialized_size(op).unwrap_or(u64::MAX) as usize;
    let mut out: Vec<Vec<Op>> = Vec::new();
    let mut current: Vec<Op> = Vec::new();
    let mut bytes = 0;
    let push = |op: Op,
                op_bytes: usize,
                out: &mut Vec<Vec<Op>>,
                current: &mut Vec<Op>,
                bytes: &mut usize| {
        if *bytes + op_bytes > BATCH_BYTES && !current.is_empty() {
            out.push(std::mem::take(current));
            *bytes = 0;
        }
        *bytes += op_bytes;
        current.push(op);
    };
    for op in ops {
        let op_bytes = size(&op);
        match op {
            Op::Create { records } if op_bytes > BATCH_BYTES / 2 => {
                let mut part = Vec::new();
                let mut part_bytes = 0;
                for record in records {
                    let record_bytes = bincode::serialized_size(&record).unwrap_or(0) as usize;
                    if part_bytes + record_bytes > BATCH_BYTES / 2 && !part.is_empty() {
                        let chunk = Op::Create {
                            records: std::mem::take(&mut part),
                        };
                        push(chunk, part_bytes, &mut out, &mut current, &mut bytes);
                        part_bytes = 0;
                    }
                    part_bytes += record_bytes;
                    part.push(record);
                }
                if !part.is_empty() {
                    push(
                        Op::Create { records: part },
                        part_bytes,
                        &mut out,
                        &mut current,
                        &mut bytes,
                    );
                }
            }
            op => push(op, op_bytes, &mut out, &mut current, &mut bytes),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

pub(crate) fn share_ops(
    root: &Path,
    project_id: &str,
    open_key: Option<&str>,
    open: Captured,
) -> Result<Captured> {
    let mut ops = open.ops;
    let mut blobs = open.blobs;
    let mut texts = open.texts;
    let mut sent: HashSet<u64> = ops
        .iter()
        .flat_map(|op| match op {
            Op::Create { records } => records.iter().map(|record| record.id).collect(),
            _ => Vec::new(),
        })
        .collect();
    let mut scenes = serde_json::Map::new();
    let mut regions = Vec::new();
    for key in layout::scene_keys(root)? {
        let title = layout::read_scene_template(root, &key, &layout::ReadOptions::default())
            .ok()
            .map(|template| template.about.title.clone())
            .unwrap_or_default();
        scenes.insert(key.clone(), serde_json::json!({ "title": title }));
        if Some(key.as_str()) == open_key {
            continue;
        }
        let (world, _) = layout::read_scene_world(root, &key)
            .with_context(|| format!("Failed to read scene {key}"))?;
        let mut document = StudioDocument::from_arena(world.instances().share())?;
        document.collaborate_start(project_id, Some(&key));
        let captured = document.collaborate_records()?;
        for op in captured.ops {
            if let Op::Region { .. } = op {
                regions.push(op);
            } else if let Op::Create { records } = op {
                let records: Vec<_> = records
                    .into_iter()
                    .filter(|record| sent.insert(record.id))
                    .collect();
                let fresh: HashSet<u64> = records.iter().map(|record| record.id).collect();
                texts.extend(
                    captured
                        .texts
                        .iter()
                        .filter(|(id, _)| fresh.contains(id))
                        .cloned(),
                );
                if !records.is_empty() {
                    ops.push(Op::Create { records });
                }
            }
        }
        blobs.extend(captured.blobs);
    }
    ops.append(&mut regions);
    let mut synced = HashMap::new();
    for name in JSON_FILES {
        let path = root.join(name);
        let mut shared = serde_json::json!({});
        if let Ok(text) = asterune_platform::fs::read_to_string(&path) {
            let value = Value::parse(&text).map_err(|problem| anyhow!("{name}: {problem}"))?;
            if let Ok(json) = serde_json::from_str(&text) {
                shared = json;
            }
            ops.push(Op::Json {
                doc: name.to_owned(),
                path: Vec::new(),
                value: Some(value),
            });
        }
        synced.insert(name.to_owned(), shared);
    }
    write_json_synced(root, &synced);
    ops.push(Op::Json {
        doc: SCENES_DOC.to_owned(),
        path: Vec::new(),
        value: Some(Value::json(&serde_json::Value::Object(scenes))),
    });
    let mut seen = HashSet::new();
    blobs.retain(|(_, hash, _)| seen.insert(*hash));
    Ok(Captured { ops, blobs, texts })
}

pub(crate) struct CollaborateBlobs {
    pub store: BlobStore,
    pub tokens: Arc<TokenStore>,
    pub project: String,
    pub fetch: bool,
    pub missing: std::sync::Mutex<Vec<(BlobKind, BlobHash)>>,
}

impl CollaborateBlobs {
    pub(crate) fn new(
        store: BlobStore,
        tokens: Arc<TokenStore>,
        project: String,
        fetch: bool,
    ) -> Self {
        Self {
            store,
            tokens,
            project,
            fetch,
            missing: std::sync::Mutex::default(),
        }
    }

    pub(crate) fn take_missing(&self) -> Vec<(BlobKind, BlobHash)> {
        self.missing
            .lock()
            .map(|mut missing| std::mem::take(&mut *missing))
            .unwrap_or_default()
    }

    pub(crate) fn fetch(&self, kind: BlobKind, hash: BlobHash) -> Result<Arc<[u8]>, BlobError> {
        let missing = || BlobError::Missing(self.store.path(kind, hash));
        let token = self.tokens.access().map_err(|_| missing())?;
        let bytes = self
            .tokens
            .api()
            .download_blob(&token, &self.project, &hash.to_hex())
            .map_err(|error| {
                tracing::warn!(%error, hash = %hash.to_hex(), "Failed to fetch Collaborate blob");
                missing()
            })?;
        self.store.write_hashed(kind, hash, &bytes)?;
        Ok(Arc::from(bytes))
    }
}

impl BlobSource for CollaborateBlobs {
    fn blob(&self, kind: BlobKind, hash: BlobHash) -> Result<Arc<[u8]>, BlobError> {
        if self.store.contains(kind, hash) {
            return self.store.blob(kind, hash);
        }
        if self.fetch {
            return self.fetch(kind, hash);
        }
        if let Ok(mut missing) = self.missing.lock() {
            missing.push((kind, hash));
        }
        Err(BlobError::Missing(self.store.path(kind, hash)))
    }
}

pub(crate) fn upload_blobs(
    tokens: &TokenStore,
    project: &str,
    blobs: &[(BlobHash, Arc<[u8]>)],
) -> Result<()> {
    if blobs.is_empty() {
        return Ok(());
    }
    let token = tokens.access()?;
    let api = tokens.api();
    let names: Vec<String> = blobs.iter().map(|(hash, _)| hash.to_hex()).collect();
    let missing: HashSet<String> = api
        .missing_blobs(&token, project, &names)?
        .into_iter()
        .collect();
    for (hash, bytes) in blobs {
        if missing.contains(&hash.to_hex()) {
            let sent = api.upload_blob(&|| tokens.access(), project, bytes)?;
            if sent != hash.to_hex() {
                bail!("blob {} was sent as {sent}", hash.to_hex());
            }
        }
    }
    Ok(())
}

pub(crate) fn clone_project(
    tokens: &Arc<TokenStore>,
    server: &str,
    project: &str,
    parent: &Path,
) -> Result<PathBuf> {
    let token = tokens.access()?;
    let replica = new_replica();
    let (state, seq) = tokens
        .api()
        .snapshot(&token, project, WORKSPACE, replica)
        .context("failed to fetch workspace snapshot")?;
    let regions = tokens
        .api()
        .regions(&token, project, WORKSPACE, 0, seq)
        .context("failed to fetch workspace terrain")?
        .into_iter()
        .map(|(_, region, delta)| (region, delta, RegionEvent::Remote))
        .collect::<Vec<_>>();
    let root = free_folder(parent, project);
    asterune_platform::fs::create_dir_all(&root)?;
    let made = write_folder(&root, &state, &regions, tokens, project);
    if let Err(error) = made {
        let _ = asterune_platform::fs::remove_dir_all(&root);
        return Err(error);
    }
    write_link(
        &root,
        &CollaborateLink {
            server: server.to_owned(),
            project: project.to_owned(),
            workspace: WORKSPACE.to_owned(),
            replica,
        },
    )?;
    write_cache(&root, &state, seq)?;
    Ok(root)
}

fn free_folder(parent: &Path, name: &str) -> PathBuf {
    let first = parent.join(name);
    if !asterune_platform::fs::exists(&first) {
        return first;
    }
    (2..)
        .map(|index| parent.join(format!("{name} {index}")))
        .find(|path| !asterune_platform::fs::exists(path))
        .expect("some name is free")
}

fn write_folder(
    root: &Path,
    state: &State,
    regions: &[(
        asterune_collaborate_protocol::RegionKey,
        Vec<u8>,
        RegionEvent,
    )],
    tokens: &Arc<TokenStore>,
    project: &str,
) -> Result<()> {
    let blobs = CollaborateBlobs::new(
        BlobStore::of_project(root),
        Arc::clone(tokens),
        project.to_owned(),
        true,
    );
    let fetch = |hash: &str| {
        let token = tokens.access().ok()?;
        tokens.api().download_blob(&token, project, hash).ok()
    };
    render(root, state, regions, &blobs, &fetch)?;
    layout::git::write_git_files(root, is_rust(state))?;
    Ok(())
}

fn is_rust(state: &State) -> bool {
    state.json("asterune.json").is_some_and(|manifest| {
        manifest
            .root()
            .get("runtime")
            .and_then(|runtime| runtime.get("language"))
            .and_then(serde_json::Value::as_str)
            == Some("rust")
    })
}

pub(crate) fn render(
    root: &Path,
    state: &State,
    regions: &[(
        asterune_collaborate_protocol::RegionKey,
        Vec<u8>,
        RegionEvent,
    )],
    blobs: &dyn BlobSource,
    fetch: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<()> {
    let manifest = state
        .json("asterune.json")
        .ok_or_else(|| anyhow!("Cannot share this project. The workspace has no asterune.json"))?
        .root()
        .clone();
    let mut synced = HashMap::new();
    for name in JSON_FILES {
        let value = match state.json(name) {
            Some(document) => {
                let text = serde_json::to_string_pretty(document.root())? + "\n";
                asterune_fs::atomic::write(&root.join(name), text.as_bytes())?;
                document.root().clone()
            }
            None => serde_json::json!({}),
        };
        synced.insert(name.to_owned(), value);
    }
    write_json_synced(root, &synced);
    let project_id = manifest
        .get("projectId")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("asterune.json has no projectId"))?
        .to_owned();
    let scenes = state
        .json(SCENES_DOC)
        .map(|document| document.root().clone())
        .unwrap_or_default();
    let mut keys = HashSet::new();
    for (key, scene) in scenes.as_object().into_iter().flatten() {
        let key = key.as_str();
        keys.insert(key.to_owned());
        if !layout::scene_keys(root)?.iter().any(|known| known == key) {
            let about = asterune_game_core::scene::SceneAbout {
                title: scene
                    .get("title")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                ..Default::default()
            };
            layout::create_scene(root, key, about)?;
        }
        let (world, files) = layout::read_scene_world(root, key)?;
        let mut document = StudioDocument::from_arena(world.instances().share())?;
        document.collaborate_start(&project_id, Some(key));
        document.collaborate_apply_all(state, blobs)?;
        document.collaborate_apply_regions(state, regions)?;
        let mut arena = document.arena().share();
        layout::write_scene(root, &files, &mut arena, false)
            .with_context(|| format!("failed to write scene {key}"))?;
    }
    for key in layout::scene_keys(root)? {
        if !keys.contains(&key) {
            let directory = root.join(layout::SCENES_DIRECTORY).join(&key);
            let _ = asterune_platform::fs::remove_dir_all(&directory);
            let _ = asterune_platform::fs::remove_file(layout::scene_root_file(root, &key));
        }
    }
    let mut files = super::files::Files::open(root);
    let paths = files.every_path(state);
    let missing = files.write(state, paths, fetch);
    files.save();
    if let Some((path, _)) = missing.first() {
        bail!("failed to fetch {path}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_collaborate_protocol::Record;

    #[test]
    fn big_creates_split_parents_first() {
        let records: Vec<Record> = (1..=4000u64)
            .map(|id| {
                Record::new(id, "Part", (id > 1).then_some(id - 1)).with(
                    asterune_collaborate_protocol::Field::Name,
                    Value::string(&"x".repeat(600)),
                )
            })
            .collect();
        let split = batches(vec![Op::Create { records }, Op::Delete { id: 9 }]);
        assert!(split.len() > 1);
        let mut seen = HashSet::new();
        for batch in &split {
            assert!(bincode::serialized_size(batch).unwrap() < 4 << 20);
            for op in batch {
                if let Op::Create { records } = op {
                    for record in records {
                        assert!(record.parent.is_none_or(|parent| seen.contains(&parent)));
                        seen.insert(record.id);
                    }
                }
            }
        }
        assert_eq!(seen.len(), 4000);
        assert!(matches!(
            split.last().unwrap().last(),
            Some(Op::Delete { id: 9 })
        ));
    }
}
