use std::collections::HashMap;

use super::SceneAbout;
use crate::instance::{InstanceArena, InstanceId};
use crate::serialize::props::PropRecord;

pub struct SceneTemplate {
    pub key: String,
    pub about: SceneAbout,
    pub(crate) records: Vec<PropRecord>,
    index: HashMap<u64, usize>,
    children: HashMap<u64, Vec<u64>>,
    pub arena: InstanceArena,
    pub root: InstanceId,
    pub files: std::collections::BTreeMap<String, crate::layout::Stamp>,
}

impl SceneTemplate {
    pub(crate) fn asset_sources(&self) -> rustc_hash::FxHashSet<String> {
        use crate::serialize::props::PropVal;
        self.records
            .iter()
            .flat_map(|record| record.props.values())
            .filter_map(|value| match value {
                PropVal::Content(text) | PropVal::String(text) if !text.trim().is_empty() => {
                    Some(text.trim().to_owned())
                }
                _ => None,
            })
            .collect()
    }
}

impl std::fmt::Debug for SceneTemplate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceneTemplate")
            .field("key", &self.key)
            .field("nodes", &self.records.len())
            .finish_non_exhaustive()
    }
}

impl SceneTemplate {
    pub(crate) fn new(
        key: String,
        about: SceneAbout,
        records: Vec<PropRecord>,
        files: std::collections::BTreeMap<String, crate::layout::Stamp>,
    ) -> Result<Self, String> {
        let Some(root_uid) = records.first().map(|record| record.id) else {
            return Err(format!("scene '{key}' is empty"));
        };
        let mut index = HashMap::with_capacity(records.len());
        let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
        for (at, record) in records.iter().enumerate() {
            if index.insert(record.id, at).is_some() {
                return Err(format!(
                    "scene '{key}' holds the id {} twice",
                    crate::serialize::json::encode_id(record.id)
                ));
            }
            if at > 0
                && let Some(parent) = record.parent
            {
                children.entry(parent).or_default().push(record.id);
            }
        }
        let numbers: HashMap<u64, InstanceId> = records
            .iter()
            .enumerate()
            .map(|(at, record)| (record.id, at as InstanceId + 1))
            .collect();
        let mut arena_input: Vec<PropRecord> =
            records.iter().map(PropRecord::clone_record).collect();
        if let Some(root) = arena_input.first_mut() {
            root.parent = None;
        }
        let arena_records = crate::serialize::json::arena_records(arena_input, &|unique| {
            numbers.get(&unique).copied()
        });
        let arena = crate::place::arena_from_records(arena_records)
            .map_err(|error| format!("scene '{key}': {error}"))?;
        let root = numbers[&root_uid];
        Ok(Self {
            key,
            about,
            records,
            index,
            children,
            arena,
            root,
            files,
        })
    }

    pub fn from_subtree(
        key: impl Into<String>,
        arena: &InstanceArena,
        root: InstanceId,
    ) -> Result<Self, String> {
        let unique_of = |id: InstanceId| arena.unique_id(id);
        let mut records = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let mut record = crate::serialize::json::unique_prop_record(arena, id, &unique_of)
                .ok_or("every node of a scene has a unique id")?;
            if id == root {
                record.parent = None;
            }
            records.push(record);
            stack.extend(arena.children(id).into_iter().rev());
        }
        Self::new(
            key.into(),
            SceneAbout::default(),
            records,
            Default::default(),
        )
    }

    pub fn from_json(
        key: impl Into<String>,
        text: &str,
        blobs: &dyn crate::blobs::BlobSource,
    ) -> Result<Self, String> {
        let key = key.into();
        let root = crate::serialize::json::syntax::parse(text).map_err(|problem| {
            format!("scene '{key}', line {}: {}", problem.line, problem.message)
        })?;
        let mut mint = crate::instance::fresh_unique_id;
        let file = crate::serialize::json::read_scene(
            &root,
            Some(super::root_name(&key)),
            None,
            None,
            &mut mint,
        )
        .map_err(|error| format!("scene '{key}': {error}"))?;
        let mut records: Vec<PropRecord> =
            file.instances.into_iter().map(|read| read.record).collect();
        crate::serialize::json::resolve_blobs(&mut records, blobs, &mut HashMap::new())
            .map_err(|problem| format!("scene '{key}': {problem}"))?;
        Self::new(key, SceneAbout::default(), records, Default::default())
    }

    pub fn root_uid(&self) -> u64 {
        self.records[0].id
    }

    pub fn contains(&self, uid: u64) -> bool {
        self.index.contains_key(&uid)
    }

    pub fn children_of(&self, uid: u64) -> &[u64] {
        self.children.get(&uid).map_or(&[], Vec::as_slice)
    }

    pub fn node(&self, uid: u64) -> Option<InstanceId> {
        self.index.get(&uid).map(|at| *at as InstanceId + 1)
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn title(&self) -> &str {
        if self.about.title.is_empty() {
            super::root_name(&self.key)
        } else {
            &self.about.title
        }
    }
}
