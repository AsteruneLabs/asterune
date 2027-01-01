pub mod ids;
pub(crate) mod scene;
pub(crate) mod schema;
pub mod syntax;
pub(crate) mod values;

use std::collections::HashMap;
use std::sync::Arc;

pub use ids::{decode_id, derived_id, encode_id};
pub use scene::SceneFileError;
pub use syntax::{Json, ParseError, parse, parse_members, print};

use crate::blobs::{BlobHash, BlobKind, BlobSource};
use crate::instance::{InstanceArena, InstanceId};
use crate::place::Record;
use crate::reflection::ReflectionRegistry;
use crate::serialize::props::{PropMap, PropRecord, PropVal, from_prop_record, to_prop_record};
use scene::{
    BlobSink, ReadInstance, instance_object, order_matters, ordered_children, read_object,
    sibling_key, with_children,
};

pub(crate) fn unique_prop_record(
    arena: &InstanceArena,
    id: InstanceId,
    unique_of: &dyn Fn(InstanceId) -> Option<u64>,
) -> Option<PropRecord> {
    let node = arena.get(id)?;
    let unique = unique_of(id)?;
    let mut record = Record {
        components: arena.component_wire(id),
        ..crate::place::record_for(node)
    };
    record.unique_id = Some(unique);
    crate::instance::ecs::refs::remap_wire(&mut record.components, &mut |target| unique_of(target));
    crate::reflection::remap_attribute_refs(&mut record.attributes, &mut |target| {
        unique_of(target)
    });
    let mut props = to_prop_record(&record, ReflectionRegistry::standard());
    for value in props.props.values_mut() {
        if let PropVal::Ref(Some(target)) = value {
            *value = PropVal::Ref(unique_of(*target));
        }
    }
    props.id = unique;
    props.parent = node.parent.and_then(unique_of);
    Some(props)
}

pub fn saved_property_texts(
    arena: &InstanceArena,
    id: InstanceId,
    map: &dyn Fn(InstanceId) -> Option<u64>,
) -> Vec<(&'static str, String)> {
    let Some(record) = unique_prop_record(arena, id, map) else {
        return Vec::new();
    };
    record
        .props
        .into_iter()
        .map(|(name, value)| {
            let text = match &value {
                PropVal::Blob(bytes) => format!("blob {}", crate::blobs::BlobHash::of(bytes)),
                other => format!("{other:?}"),
            };
            (name, text)
        })
        .collect()
}

pub fn alike_across(
    a: &InstanceArena,
    a_id: InstanceId,
    b: &InstanceArena,
    b_id: InstanceId,
) -> bool {
    let record = |arena: &InstanceArena, id: InstanceId| {
        let mut record =
            unique_prop_record(arena, id, &|target| arena.unique_id(target)).or_else(|| {
                let node = arena.get(id)?;
                let mut record = to_prop_record(
                    &crate::place::record_for(node),
                    ReflectionRegistry::standard(),
                );
                for value in record.props.values_mut() {
                    if let PropVal::Ref(Some(target)) = value {
                        *value = PropVal::Ref(arena.unique_id(*target));
                    }
                }
                Some(record)
            })?;
        record.props.remove(crate::serialize::props::UNIQUE_ID_PROP);
        for value in record.props.values_mut() {
            let hash = match value {
                PropVal::Blob(bytes) => crate::blobs::hash_shared(bytes),
                PropVal::BlobRef(_, hash) => *hash,
                _ => continue,
            };
            *value = PropVal::BlobRef(BlobKind::Mesh, hash);
        }
        Some((record.class, record.props))
    };
    match (record(a, a_id), record(b, b_id)) {
        (Some((a_class, a_props)), Some((b_class, b_props))) => {
            a_class == b_class && a_props == b_props
        }
        _ => false,
    }
}

pub(crate) fn unkept_props(record: &PropRecord) -> Vec<&'static str> {
    let registry = ReflectionRegistry::standard();
    let given = PropRecord {
        id: record.id,
        class: record.class.clone(),
        parent: record.parent,
        props: record.props.clone(),
    };
    let Some(made) = from_prop_record(given, registry) else {
        return Vec::new();
    };
    let back = to_prop_record(&made, registry);
    record
        .props
        .iter()
        .filter(|(name, _)| !schema::SPECIAL_PROPS.contains(name))
        .filter(|(_, value)| !matches!(value, PropVal::BlobRef(..)))
        .filter(|(name, _)| !back.props.contains_key(*name))
        .filter(|(name, _)| {
            let frames = [
                crate::serialize::props::objects::LOCAL_TRANSFORM,
                crate::serialize::props::objects::WORLD_TRANSFORM,
            ];
            !(frames.contains(name) && frames.iter().any(|frame| back.props.contains_key(frame)))
        })
        .map(|(name, _)| *name)
        .collect()
}

#[derive(Clone, Copy)]
pub(crate) struct WriteSubtree<'a> {
    pub implicit_name: Option<&'a str>,
    pub baseline: Option<&'a PropMap>,
    pub alone: bool,
    pub keep: Option<&'a dyn Fn(InstanceId) -> bool>,
    pub templates: Option<&'a dyn Fn(&str) -> Option<std::sync::Arc<crate::scene::SceneTemplate>>>,
}

struct Walk<'a, 'b> {
    arena: &'a InstanceArena,
    keep: Option<&'a dyn Fn(InstanceId) -> bool>,
    templates: Option<&'a dyn Fn(&str) -> Option<std::sync::Arc<crate::scene::SceneTemplate>>>,
    unique_of: &'a dyn Fn(InstanceId) -> Option<u64>,
    object_for: &'b mut dyn FnMut(InstanceId, &Json) -> Json,
    blobs: &'b mut BlobSink<'a>,
}

impl Walk<'_, '_> {
    fn node(
        &mut self,
        id: InstanceId,
        implicit_name: Option<&str>,
        baseline: Option<&PropMap>,
        alone: bool,
    ) -> Result<Json, SceneFileError> {
        let arena = self.arena;
        let unique_of = self.unique_of;
        let record = unique_prop_record(arena, id, unique_of).ok_or_else(|| SceneFileError {
            line: 0,
            message: format!(
                "{} has no unique id to be written with",
                arena.full_name(id).unwrap_or_default()
            ),
        })?;
        if !alone && let Some(link) = arena.get(id).and_then(|node| node.scene.as_deref()) {
            let template = self
                .templates
                .and_then(|templates| templates(&link.source))
                .filter(|_| !link.is_broken());
            if let Some(template) = template {
                let link = link.clone();
                return crate::scene::write::instance_json(
                    arena,
                    id,
                    &link,
                    &template,
                    implicit_name,
                    unique_of,
                    self,
                );
            }
        }
        let mut made = instance_object(&record, implicit_name, baseline, self.blobs)?;
        if let Some(link) = arena.get(id).and_then(|node| node.scene.as_deref())
            && let Some(scene) = link
                .unresolved
                .as_deref()
                .and_then(|raw| parse(raw).ok())
                .and_then(|raw| raw.get("scene").cloned())
            && let Json::Object(members) = &mut made
        {
            let at = members
                .iter()
                .position(|member| member.key == "locked")
                .unwrap_or(members.len());
            members.insert(
                at,
                syntax::Member {
                    key: "scene".into(),
                    value: scene,
                    line: 0,
                },
            );
        }
        let object = (self.object_for)(id, &made);
        if alone {
            return Ok(object);
        }
        let kept: Vec<InstanceId> = arena
            .children(id)
            .into_iter()
            .filter(|child| match self.keep {
                Some(keep) => keep(*child),
                None => arena.get(*child).is_some_and(|node| node.archivable),
            })
            .collect();
        let ordered = order_matters(
            kept.iter()
                .filter_map(|child| arena.get(*child).map(|node| node.class)),
        );
        let mut children = Vec::with_capacity(kept.len());
        for (index, child) in kept.into_iter().enumerate() {
            let mut object = self.node(child, None, None, false)?;
            if ordered {
                insert_order(&mut object, index as i64);
            }
            children.push(object);
        }
        children.sort_by_cached_key(|child| sibling_key(child, None));
        Ok(with_children(object, children))
    }
}

impl crate::scene::write::InstanceSink for Walk<'_, '_> {
    fn blob(&mut self, kind: BlobKind, bytes: &Arc<[u8]>) -> BlobHash {
        (self.blobs)(kind, bytes)
    }

    fn added(&mut self, id: InstanceId) -> Result<Json, SceneFileError> {
        self.node(id, None, None, false)
    }
}

pub(crate) fn subtree_json(
    arena: &InstanceArena,
    root: InstanceId,
    options: &WriteSubtree<'_>,
    unique_of: &dyn Fn(InstanceId) -> Option<u64>,
    object_for: &mut dyn FnMut(InstanceId, &Json) -> Json,
    blobs: &mut BlobSink<'_>,
) -> Result<Json, SceneFileError> {
    let mut walk = Walk {
        arena,
        keep: options.keep,
        templates: options.templates,
        unique_of,
        object_for,
        blobs,
    };
    walk.node(root, options.implicit_name, options.baseline, options.alone)
}

fn insert_order(object: &mut Json, order: i64) {
    if let Json::Object(members) = object {
        members.retain(|member| member.key != "order");
        let at = members
            .iter()
            .position(|member| !matches!(member.key.as_str(), "class" | "id" | "name"))
            .unwrap_or(members.len());
        members.insert(
            at,
            syntax::Member {
                key: "order".into(),
                value: Json::int(order),
                line: 0,
            },
        );
    }
}

pub(crate) struct ReadFile {
    pub instances: Vec<ReadInstance>,
}

pub(crate) fn read_scene(
    root: &Json,
    implicit_name: Option<&str>,
    root_parent: Option<u64>,
    baseline: Option<&PropMap>,
    mint: &mut dyn FnMut() -> u64,
) -> Result<ReadFile, SceneFileError> {
    fn walk(
        object: &Json,
        implicit_name: Option<&str>,
        parent: Option<u64>,
        baseline: Option<&PropMap>,
        mint: &mut dyn FnMut() -> u64,
        line: u32,
        out: &mut Vec<ReadInstance>,
    ) -> Result<(), SceneFileError> {
        let read = read_object(object, implicit_name, parent, baseline, mint, line)?;
        let id = read.record.id;
        out.push(read);
        if let Some(children) = object.get("children") {
            let line = object.member("children").map_or(line, |member| member.line);
            let items = children.as_array().ok_or_else(|| SceneFileError {
                line,
                message: "children is a list of instances".into(),
            })?;
            for child in ordered_children(items) {
                walk(child, None, Some(id), None, mint, line, out)?;
            }
        }
        Ok(())
    }
    let mut instances = Vec::new();
    walk(
        root,
        implicit_name,
        root_parent,
        baseline,
        mint,
        1,
        &mut instances,
    )?;
    Ok(ReadFile { instances })
}

pub fn objects_by_id(root: &Json) -> HashMap<u64, Json> {
    fn walk(object: &Json, out: &mut HashMap<u64, Json>) {
        if let Some(id) = object.get("id").and_then(Json::as_str).and_then(decode_id) {
            let own = Json::Object(
                object
                    .members()
                    .iter()
                    .filter(|member| member.key != "children")
                    .cloned()
                    .collect(),
            );
            out.insert(id, own);
        }
        for child in object
            .get("children")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            walk(child, out);
        }
    }
    let mut out = HashMap::new();
    walk(root, &mut out);
    out
}

pub(crate) fn resolve_blobs(
    records: &mut [PropRecord],
    source: &dyn BlobSource,
    read: &mut HashMap<(BlobKind, BlobHash), Arc<[u8]>>,
) -> Result<(), crate::blobs::BlobError> {
    resolve_blobs_with(records, source, read, None)
}

pub(crate) fn resolve_blobs_with(
    records: &mut [PropRecord],
    source: &dyn BlobSource,
    read: &mut HashMap<(BlobKind, BlobHash), Arc<[u8]>>,
    lazy_meshes: Option<&crate::blobs::BlobStore>,
) -> Result<(), crate::blobs::BlobError> {
    use rayon::prelude::*;
    let lazy = |name: &str, value: &PropVal| {
        lazy_meshes.is_some()
            && name == crate::serialize::props::objects::GEOMETRY_MESH
            && matches!(value, PropVal::BlobRef(BlobKind::Mesh, _))
    };
    let (meshes, read_now): (Vec<BlobHash>, Vec<usize>) = records
        .par_iter()
        .enumerate()
        .with_min_len(256)
        .map(|(index, record)| {
            let mut meshes = Vec::new();
            let mut reads = false;
            for (name, value) in record.props.iter() {
                if lazy(name, value) {
                    if let PropVal::BlobRef(_, hash) = value {
                        meshes.push(*hash);
                    }
                } else if matches!(value, PropVal::BlobRef(..)) {
                    reads = true;
                }
            }
            (meshes, reads.then_some(index))
        })
        .fold(
            || (Vec::new(), Vec::new()),
            |(mut meshes, mut reads), (found, read)| {
                meshes.extend(found);
                reads.extend(read);
                (meshes, reads)
            },
        )
        .reduce(
            || (Vec::new(), Vec::new()),
            |(mut meshes, mut reads), (more, more_reads)| {
                meshes.extend(more);
                reads.extend(more_reads);
                (meshes, reads)
            },
        );
    if let Some(store) = lazy_meshes {
        let unique: std::collections::HashSet<BlobHash> = meshes.into_iter().collect();
        for hash in unique {
            if !store.contains(BlobKind::Mesh, hash) {
                return Err(crate::blobs::BlobError::Missing(
                    store.path(BlobKind::Mesh, hash),
                ));
            }
        }
    }
    let mut read_now = read_now;
    read_now.sort_unstable();
    for index in read_now {
        for (name, value) in records[index].props.iter_mut() {
            if lazy(name, value) {
                continue;
            }
            if let PropVal::BlobRef(kind, hash) = *value {
                let bytes = match read.get(&(kind, hash)) {
                    Some(bytes) => Arc::clone(bytes),
                    None => {
                        let bytes = source.blob(kind, hash)?;
                        crate::blobs::remember_hash(&bytes, hash);
                        read.insert((kind, hash), Arc::clone(&bytes));
                        bytes
                    }
                };
                *value = PropVal::Blob(bytes);
            }
        }
    }
    Ok(())
}

pub(crate) fn arena_records(
    records: Vec<PropRecord>,
    arena_of: &(dyn Fn(u64) -> Option<InstanceId> + Sync),
) -> Vec<Record> {
    use rayon::prelude::*;
    let registry = ReflectionRegistry::standard();
    records
        .into_par_iter()
        .with_min_len(64)
        .filter_map(|mut prop_record| {
            prop_record.id = arena_of(prop_record.id)?;
            prop_record.parent = prop_record.parent.and_then(arena_of);
            for value in prop_record.props.values_mut() {
                if let PropVal::Ref(Some(target)) = value {
                    *value = PropVal::Ref(arena_of(*target));
                }
            }
            let mut record = from_prop_record(prop_record, registry)?;
            crate::instance::ecs::refs::remap_wire(&mut record.components, &mut |target| {
                arena_of(target)
            });
            crate::reflection::remap_attribute_refs(&mut record.attributes, &mut |target| {
                arena_of(target)
            });
            Some(record)
        })
        .collect()
}

pub fn instance_object_of(
    arena: &InstanceArena,
    id: InstanceId,
    blobs: &mut dyn FnMut(BlobKind, &Arc<[u8]>) -> BlobHash,
) -> Result<Option<(Json, Option<u64>)>, SceneFileError> {
    if !arena.is_in_save_scope(id, crate::instance::SaveFilter::SaveAll) {
        return Ok(None);
    }
    let unique_of = |target: InstanceId| arena.unique_id(target);
    let Some(record) = unique_prop_record(arena, id, &unique_of) else {
        return Ok(None);
    };
    let parent = record.parent;
    Ok(Some((instance_object(&record, None, None, blobs)?, parent)))
}

pub fn arena_of_objects(
    objects: &[(Json, Option<u64>)],
    source: &dyn BlobSource,
) -> Result<InstanceArena, SceneFileError> {
    let failed = |message: String| SceneFileError { line: 0, message };
    let mut mint = || crate::instance::fresh_unique_id();
    let mut records = Vec::with_capacity(objects.len());
    for (object, parent) in objects {
        records.push(read_object(object, None, *parent, None, &mut mint, 0)?.record);
    }
    resolve_blobs(&mut records, source, &mut HashMap::new())
        .map_err(|problem| failed(problem.to_string()))?;
    let numbers: HashMap<u64, InstanceId> = records
        .iter()
        .enumerate()
        .map(|(index, record)| (record.id, index as InstanceId + 1))
        .collect();
    for record in &mut records {
        if record
            .parent
            .is_some_and(|parent| !numbers.contains_key(&parent))
        {
            record.parent = None;
        }
    }
    let first_stand_in = records.len() as InstanceId + 1;
    let stand_ins = std::sync::Mutex::new(HashMap::<u64, InstanceId>::new());
    let mut made = arena_records(records, &|unique| {
        numbers.get(&unique).copied().or_else(|| {
            let mut stand_ins = stand_ins
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let next = first_stand_in + stand_ins.len() as InstanceId;
            Some(*stand_ins.entry(unique).or_insert(next))
        })
    });
    let stand_ins = stand_ins
        .into_inner()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut folders = Vec::with_capacity(stand_ins.len());
    for unique in stand_ins.keys() {
        let mut object = Json::object();
        object.push("class", Json::string("Folder"));
        object.push("id", Json::String(encode_id(*unique)));
        folders.push(read_object(&object, None, None, None, &mut mint, 0)?.record);
    }
    made.extend(arena_records(folders, &|unique| {
        stand_ins.get(&unique).copied()
    }));
    crate::place::arena_from_records(made).map_err(|problem| failed(problem.to_string()))
}

pub fn save_json_subtree(
    arena: &mut InstanceArena,
    root: InstanceId,
    blobs: &mut crate::blobs::MemoryBlobs,
) -> Result<String, SceneFileError> {
    save_subtree(arena, root, None, blobs)
}

pub fn save_json_file(
    arena: &mut InstanceArena,
    root: InstanceId,
    stem: &str,
    blobs: &mut crate::blobs::MemoryBlobs,
) -> Result<String, SceneFileError> {
    let implicit = crate::layout::names::unescape_stem(stem);
    save_subtree(arena, root, Some(&implicit), blobs)
}

fn save_subtree(
    arena: &mut InstanceArena,
    root: InstanceId,
    implicit_name: Option<&str>,
    blobs: &mut crate::blobs::MemoryBlobs,
) -> Result<String, SceneFileError> {
    let mut ids = vec![root];
    ids.extend(arena.descendants(root));
    for id in ids {
        arena.ensure_unique_id(id);
    }
    let arena = &*arena;
    let unique_of = |id: InstanceId| arena.unique_id(id);
    let json = subtree_json(
        arena,
        root,
        &WriteSubtree {
            implicit_name,
            baseline: None,
            alone: false,
            keep: None,
            templates: None,
        },
        &unique_of,
        &mut |_, made| made.clone(),
        &mut |kind, bytes| blobs.insert(kind, Arc::clone(bytes)),
    )?;
    Ok(print(&json))
}

pub fn load_json(text: &str, source: &dyn BlobSource) -> Result<InstanceArena, SceneFileError> {
    let root = parse(text).map_err(|problem| SceneFileError {
        line: problem.line,
        message: problem.message,
    })?;
    let mut mint = || crate::instance::fresh_unique_id();
    let file = read_scene(&root, None, None, None, &mut mint)?;
    let mut records: Vec<PropRecord> = file.instances.into_iter().map(|read| read.record).collect();
    resolve_blobs(&mut records, source, &mut HashMap::new()).map_err(|problem| SceneFileError {
        line: 0,
        message: problem.to_string(),
    })?;
    let numbers: HashMap<u64, InstanceId> = records
        .iter()
        .enumerate()
        .map(|(index, record)| (record.id, index as InstanceId + 1))
        .collect();
    let records = arena_records(records, &|unique| numbers.get(&unique).copied());
    crate::place::arena_from_records(records).map_err(|problem| SceneFileError {
        line: 0,
        message: problem.to_string(),
    })
}

#[cfg(test)]
pub(crate) mod tests;
