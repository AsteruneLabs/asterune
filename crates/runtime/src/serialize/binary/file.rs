use std::collections::{BTreeMap, HashSet};

use super::super::props::{
    PropMap, PropRecord, PropVal, from_prop_record, intern_prop_name, to_live_prop_record,
    to_prop_record,
};
use super::{
    CHUNK_DONE, CHUNK_FIELD, CHUNK_TREE, CHUNK_TYPE, F_BLOB, F_BLOB_REF, F_BLOB_TABLE, F_BOOL,
    F_COLOR, F_DOUBLE, F_ENUM, F_FLOAT, F_INT, F_PHYSICAL, F_REF, F_STRING, F_TRANSFORM_QUAT,
    F_UDIM2, F_VECTOR2, F_VECTOR3, FORMAT_VERSION,
};
use crate::instance::{InstanceArena, InstanceId, SaveFilter};
use crate::place::{PlaceError, Record, arena_from_records, build_records, build_records_where};
use crate::serialize::binary::codec::{
    Reader, Writer, as_bool, as_color, as_f32, as_f64, as_i32, as_string, as_transform, as_u32,
    as_udim2, as_vector2, as_vector3, default_like, read_chunk, read_column, write_chunk,
    write_header, write_planar,
};

#[derive(Debug)]
pub enum BinaryError {
    Truncated,
    UnsupportedVersion(u16),
    Corrupt(&'static str),
    Place(PlaceError),
}
impl From<PlaceError> for BinaryError {
    fn from(value: PlaceError) -> Self {
        Self::Place(value)
    }
}

impl std::fmt::Display for BinaryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("place data ended mid-record"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported place format version {version}")
            }
            Self::Corrupt(what) => write!(f, "corrupt place data: {what}"),
            Self::Place(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for BinaryError {}

pub fn save_binary(arena: &InstanceArena) -> Vec<u8> {
    save_binary_filtered(arena, SaveFilter::SaveAll)
}

pub fn save_binary_filtered(arena: &InstanceArena, filter: SaveFilter) -> Vec<u8> {
    save_binary_records(build_records(arena, filter))
}

pub fn save_binary_subtree(arena: &InstanceArena, root: InstanceId) -> Vec<u8> {
    save_binary_records(subtree_records(arena, root))
}

pub(crate) fn save_binary_local(arena: &InstanceArena, excluded: &[InstanceId]) -> Vec<u8> {
    let mut out: HashSet<InstanceId> = HashSet::new();
    for root in excluded {
        out.insert(*root);
        out.extend(arena.descendants(*root));
    }
    let mut records: Vec<Record> = build_records(arena, SaveFilter::SaveAll)
        .into_iter()
        .filter(|record| !out.contains(&record.id))
        .collect();
    component_refs_to_referents(&mut records, None);
    let registry = crate::reflection::ReflectionRegistry::standard();
    use rayon::prelude::*;
    let mut items: Vec<PropRecord> = records
        .par_iter()
        .with_min_len(64)
        .map(|record| to_prop_record(record, registry))
        .collect();
    blobs_by_hash(&mut items);
    let bytes = write_items(&items, false, Vec::new()).0;
    drop_on_workers(items, records);
    bytes
}

fn drop_on_workers(items: Vec<PropRecord>, records: Vec<Record>) {
    use rayon::prelude::*;
    if items.len() < PARALLEL_FROM {
        return;
    }
    rayon::join(
        || items.into_par_iter().with_min_len(256).for_each(drop),
        || records.into_par_iter().with_min_len(256).for_each(drop),
    );
}

pub(crate) fn save_binary_records_open_local(
    mut records: Vec<Record>,
) -> (Vec<u8>, Vec<InstanceId>) {
    let mut outside = Vec::new();
    component_refs_to_referents(&mut records, Some(&mut outside));
    let registry = crate::reflection::ReflectionRegistry::standard();
    use rayon::prelude::*;
    let mut items: Vec<PropRecord> = records
        .par_iter()
        .with_min_len(64)
        .map(|record| to_live_prop_record(record, registry))
        .collect();
    blobs_by_hash(&mut items);
    write_items(&items, true, outside)
}

fn blobs_by_hash(items: &mut [PropRecord]) {
    let store = crate::blobs::project_store();
    let mut written: HashSet<(crate::blobs::BlobKind, crate::blobs::BlobHash)> = HashSet::new();
    for item in items {
        for (name, value) in item.props.iter_mut() {
            let kind = match *name {
                crate::serialize::props::objects::GEOMETRY_MESH => crate::blobs::BlobKind::Mesh,
                crate::serialize::props::objects::GEOMETRY_DEFORMATION => {
                    crate::blobs::BlobKind::Deform
                }
                _ => continue,
            };
            let PropVal::Blob(bytes) = value else {
                continue;
            };
            let hash = crate::blobs::hash_shared(bytes);
            if written.insert((kind, hash))
                && let Some(store) = &store
            {
                let _ = store.write_hashed(kind, hash, bytes);
            }
            *value = PropVal::BlobRef(kind, hash);
        }
    }
}

pub fn save_binary_excluding(arena: &InstanceArena, excluded: &[InstanceId]) -> Vec<u8> {
    let mut out: HashSet<InstanceId> = HashSet::new();
    for root in excluded {
        out.insert(*root);
        out.extend(arena.descendants(*root));
    }
    save_binary_records(
        build_records(arena, SaveFilter::SaveAll)
            .into_iter()
            .filter(|record| !out.contains(&record.id))
            .collect(),
    )
}

fn subtree_records(arena: &InstanceArena, root: InstanceId) -> Vec<Record> {
    let mut scope: HashSet<InstanceId> = arena.descendants(root).into_iter().collect();
    scope.insert(root);
    build_records_where(arena, SaveFilter::SaveAll, |id| scope.contains(&id))
        .into_iter()
        .map(|mut record| {
            if record.id == root {
                record.parent = None;
                if let crate::place::Component::Object(saved) = &mut record.component
                    && let Some(world) = arena.world_pose(root)
                {
                    saved.object.frame = world;
                }
            }
            record
        })
        .collect()
}

pub(crate) fn save_binary_records(records: Vec<Record>) -> Vec<u8> {
    save_records(records, false).0
}

pub(crate) fn save_binary_records_open(records: Vec<Record>) -> (Vec<u8>, Vec<InstanceId>) {
    save_records(records, true)
}

fn save_records(mut records: Vec<Record>, open: bool) -> (Vec<u8>, Vec<InstanceId>) {
    let mut outside = Vec::new();
    component_refs_to_referents(&mut records, open.then_some(&mut outside));
    let registry = crate::reflection::ReflectionRegistry::standard();
    let prop_record = if open {
        to_live_prop_record
    } else {
        to_prop_record
    };
    use rayon::prelude::*;
    let items: Vec<PropRecord> = if records.len() < PARALLEL_FROM {
        records
            .iter()
            .map(|record| prop_record(record, registry))
            .collect()
    } else {
        records
            .par_iter()
            .with_min_len(64)
            .map(|record| prop_record(record, registry))
            .collect()
    };
    let written = write_items(&items, open, outside);
    drop_on_workers(items, records);
    written
}

const PARALLEL_FROM: usize = 2048;

pub(crate) fn save_prop_records(items: &[PropRecord]) -> (Vec<u8>, Vec<InstanceId>) {
    let (payload, outside) = write_items(items, true, Vec::new());
    let mut ids: Vec<InstanceId> = items.iter().map(|item| item.id).collect();
    ids.extend(outside);
    (payload, ids)
}

pub(crate) fn load_prop_records(
    bytes: &[u8],
    ids: &[InstanceId],
) -> Result<Vec<PropRecord>, BinaryError> {
    read_items(bytes, ids).map(|(items, _)| items)
}

fn write_items(
    items: &[PropRecord],
    open: bool,
    mut outside: Vec<InstanceId>,
) -> (Vec<u8>, Vec<InstanceId>) {
    use rayon::prelude::*;

    let mut referent = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        referent.insert(item.id, index as i32);
    }
    if open {
        for &id in &outside {
            referent.insert(id, referent.len() as i32);
        }
        for item in items {
            for value in item.props.values() {
                if let PropVal::Ref(Some(id)) = value
                    && !referent.contains_key(id)
                {
                    referent.insert(*id, referent.len() as i32);
                    outside.push(*id);
                }
            }
        }
    }

    let mut by_class: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        by_class.entry(item.class.as_str()).or_default().push(index);
    }

    let mut out = Vec::new();
    write_header(&mut out, by_class.len() as u32, items.len() as u32);

    for (type_index, (class, indices)) in by_class.iter().enumerate() {
        let mut body = Writer::default();
        body.u32(type_index as u32);
        body.string(class);
        body.u32(indices.len() as u32);
        let ids: Vec<i32> = indices.iter().map(|&i| referent[&items[i].id]).collect();
        body.id_vector(&ids);
        write_chunk(&mut out, CHUNK_TYPE, &body.0);
    }

    let columns: Vec<(usize, usize, &str, Vec<(u32, &PropVal)>)> = by_class
        .iter()
        .enumerate()
        .flat_map(|(type_index, (_, indices))| {
            class_columns(items, indices)
                .into_iter()
                .map(move |(name, values)| (type_index, indices.len(), name, values))
        })
        .collect();
    let column = |(type_index, rows, name, values): &(usize, usize, &str, Vec<(u32, &PropVal)>)| {
        let mut body = Writer::default();
        body.u32(*type_index as u32);
        body.string(name);
        write_column(&mut body, name, *rows, values, &referent);
        body.0
    };
    let bodies: Vec<Vec<u8>> = if items.len() < PARALLEL_FROM {
        columns.iter().map(column).collect()
    } else {
        columns.par_iter().map(column).collect()
    };
    for body in bodies {
        write_chunk(&mut out, CHUNK_FIELD, &body);
    }

    {
        let mut body = Writer::default();
        body.u32(items.len() as u32);
        let oids: Vec<i32> = items.iter().map(|it| referent[&it.id]).collect();
        let pids: Vec<i32> = items
            .iter()
            .map(|it| {
                it.parent
                    .and_then(|p| referent.get(&p).copied())
                    .filter(|&p| (p as usize) < items.len())
                    .unwrap_or(-1)
            })
            .collect();
        body.id_vector(&oids);
        body.id_vector(&pids);
        write_chunk(&mut out, CHUNK_TREE, &body.0);
    }

    write_chunk(&mut out, CHUNK_DONE, &[]);
    (out, outside)
}

fn component_refs_to_referents(records: &mut [Record], mut outside: Option<&mut Vec<InstanceId>>) {
    if records
        .iter()
        .all(|record| record.components.is_empty() && record.attributes.is_empty())
    {
        return;
    }
    let mut referent: std::collections::HashMap<InstanceId, InstanceId> = records
        .iter()
        .enumerate()
        .map(|(index, record)| (record.id, index as InstanceId))
        .collect();
    let mut number = |id: InstanceId| {
        if let Some(&known) = referent.get(&id) {
            return Some(known);
        }
        let outside = outside.as_deref_mut()?;
        let next = referent.len() as InstanceId;
        referent.insert(id, next);
        outside.push(id);
        Some(next)
    };
    for record in records {
        crate::instance::ecs::refs::remap_wire(&mut record.components, &mut number);
        crate::reflection::remap_attribute_refs(&mut record.attributes, &mut number);
    }
}

pub fn instance_ids(arena: &InstanceArena) -> Vec<InstanceId> {
    arena
        .iter()
        .filter(|node| arena.is_in_save_scope(node.id, SaveFilter::SaveAll))
        .map(|node| node.id)
        .collect()
}

pub(super) fn referent_id(ids: &[InstanceId], referent: usize) -> InstanceId {
    ids.get(referent)
        .copied()
        .unwrap_or(referent as InstanceId + 1)
}

pub fn load_binary(bytes: &[u8]) -> Result<InstanceArena, BinaryError> {
    load_binary_numbered(bytes, &[])
}

pub(crate) fn blobs_in(
    arena: &InstanceArena,
    wanted: &HashSet<(crate::blobs::BlobKind, crate::blobs::BlobHash)>,
) -> std::collections::HashMap<(crate::blobs::BlobKind, crate::blobs::BlobHash), std::sync::Arc<[u8]>>
{
    let mut found = std::collections::HashMap::new();
    if wanted.is_empty() {
        return found;
    }
    let registry = crate::reflection::ReflectionRegistry::standard();
    for record in build_records(arena, SaveFilter::SaveAll) {
        if !matches!(&record.component, crate::place::Component::Object(object)
            if object.mesh.is_some())
        {
            continue;
        }
        let item = to_prop_record(&record, registry);
        for (name, value) in &item.props {
            let kind = match *name {
                crate::serialize::props::objects::GEOMETRY_MESH => crate::blobs::BlobKind::Mesh,
                crate::serialize::props::objects::GEOMETRY_DEFORMATION => {
                    crate::blobs::BlobKind::Deform
                }
                _ => continue,
            };
            if let PropVal::Blob(bytes) = value {
                let hash = crate::blobs::hash_shared(bytes);
                if wanted.contains(&(kind, hash)) {
                    found.insert((kind, hash), std::sync::Arc::clone(bytes));
                }
            }
        }
        if found.len() == wanted.len() {
            break;
        }
    }
    found
}

pub(crate) fn blob_refs_of(
    bytes: &[u8],
) -> Result<Vec<(crate::blobs::BlobKind, crate::blobs::BlobHash)>, BinaryError> {
    let (items, _) = read_items(bytes, &[])?;
    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for item in &items {
        for value in item.props.values() {
            if let PropVal::BlobRef(kind, hash) = value
                && seen.insert((*kind, *hash))
            {
                refs.push((*kind, *hash));
            }
        }
    }
    Ok(refs)
}

pub fn load_binary_numbered(
    bytes: &[u8],
    ids: &[InstanceId],
) -> Result<InstanceArena, BinaryError> {
    let (mut items, object_count) = read_items(bytes, ids)?;
    if let Some(item) = items
        .iter()
        .find(|item| crate::instance::ClassId::from_name(&item.class).is_none())
    {
        return Err(BinaryError::Place(crate::place::class_error(&item.class)));
    }
    if items.iter().any(|item| {
        item.props
            .values()
            .any(|value| matches!(value, PropVal::BlobRef(..)))
    }) {
        let store = crate::blobs::project_store().ok_or(BinaryError::Corrupt(
            "a local snapshot names blobs, and no project says where they are",
        ))?;
        let mut read = std::collections::HashMap::new();
        crate::serialize::json::resolve_blobs_with(&mut items, &store, &mut read, Some(&store))
            .map_err(|_| {
                BinaryError::Corrupt("a blob the snapshot names is missing from the project")
            })?;
    }
    let registry = crate::reflection::ReflectionRegistry::standard();
    use rayon::prelude::*;
    let mut records: Vec<_> = if items.len() < PARALLEL_FROM {
        items
            .into_iter()
            .filter_map(|rec| from_prop_record(rec, registry))
            .collect()
    } else {
        items
            .into_par_iter()
            .with_min_len(64)
            .filter_map(|rec| from_prop_record(rec, registry))
            .collect()
    };
    let referents = object_count.max(ids.len());
    for record in &mut records {
        crate::instance::ecs::refs::remap_wire(&mut record.components, &mut |referent| {
            ((referent as usize) < referents).then(|| referent_id(ids, referent as usize))
        });
        crate::reflection::remap_attribute_refs(&mut record.attributes, &mut |referent| {
            ((referent as usize) < referents).then(|| referent_id(ids, referent as usize))
        });
    }
    Ok(arena_from_records(records)?)
}

fn read_items(bytes: &[u8], ids: &[InstanceId]) -> Result<(Vec<PropRecord>, usize), BinaryError> {
    let mut r = Reader::new(bytes);
    let version = r.u16().ok_or(BinaryError::Truncated)?;
    if version != FORMAT_VERSION {
        return Err(BinaryError::UnsupportedVersion(version));
    }
    let type_count = r.u32().ok_or(BinaryError::Truncated)? as usize;
    let object_count = r.u32().ok_or(BinaryError::Truncated)? as usize;

    let remaining = bytes.len().saturating_sub(r.offset);
    if object_count > remaining / 4 {
        return Err(BinaryError::Corrupt("object count exceeds the payload"));
    }
    if type_count > remaining / (8 + 4 + 4 + 4) {
        return Err(BinaryError::Corrupt("type count exceeds the payload"));
    }

    let mut type_referents: Vec<Vec<i32>> = vec![Vec::new(); type_count];
    let mut classes: Vec<Option<String>> = vec![None; object_count];
    let mut props: Vec<Vec<(&'static str, super::super::props::PropVal)>> =
        vec![Vec::new(); object_count];
    let mut parents: Vec<Option<usize>> = vec![None; object_count];
    let mut blob_budget = 512 * 1024 * 1024usize;

    let referent_ok = |r: i32| r >= 0 && (r as usize) < object_count;

    loop {
        let (name, body) = read_chunk(&mut r)?;
        let mut c = Reader::new(&body);
        match name {
            CHUNK_TYPE => {
                let type_index = c.u32().ok_or(BinaryError::Truncated)? as usize;
                if type_index >= type_count {
                    return Err(BinaryError::Corrupt("type index"));
                }
                let class = c.string().ok_or(BinaryError::Truncated)?;
                let count = c.u32().ok_or(BinaryError::Truncated)? as usize;
                let ids = c.id_vector(count).ok_or(BinaryError::Truncated)?;
                for &referent in &ids {
                    if !referent_ok(referent) {
                        return Err(BinaryError::Corrupt("instance referent"));
                    }
                    classes[referent as usize] = Some(class.clone());
                }
                type_referents[type_index] = ids;
            }
            CHUNK_FIELD => {
                let type_index = c.u32().ok_or(BinaryError::Truncated)? as usize;
                if type_index >= type_count {
                    return Err(BinaryError::Corrupt("type index"));
                }
                let prop_name = c.string().ok_or(BinaryError::Truncated)?;
                let referents = &type_referents[type_index];
                let column = read_column(&mut c, referents.len(), ids, &mut blob_budget)?;
                if let Some(name) = intern_prop_name(&prop_name) {
                    for (slot, value) in referents.iter().zip(column) {
                        if matches!(&value, PropVal::BlobRef(_, hash) if *hash == crate::blobs::BlobHash::default())
                        {
                            continue;
                        }
                        if matches!(&value, PropVal::Blob(bytes) if bytes.is_empty())
                            && crate::serialize::props::objects::is_builtin_prop(name)
                        {
                            continue;
                        }
                        props[*slot as usize].push((name, value));
                    }
                }
            }
            CHUNK_TREE => {
                let count = c.u32().ok_or(BinaryError::Truncated)? as usize;
                let oids = c.id_vector(count).ok_or(BinaryError::Truncated)?;
                let pids = c.id_vector(count).ok_or(BinaryError::Truncated)?;
                for (oid, pid) in oids.into_iter().zip(pids) {
                    if !referent_ok(oid) {
                        return Err(BinaryError::Corrupt("parent link"));
                    }
                    parents[oid as usize] = referent_ok(pid).then_some(pid as usize);
                }
            }
            CHUNK_DONE => break,
            _ => {}
        }
    }

    let items = (0..object_count)
        .filter_map(|referent| {
            let class = classes[referent].take()?;
            let props = std::mem::take(&mut props[referent]);
            Some(PropRecord {
                id: referent_id(ids, referent),
                class,
                parent: parents[referent].map(|p| referent_id(ids, p)),
                props: props.into_iter().collect::<PropMap>(),
            })
        })
        .collect();
    Ok((items, object_count))
}

fn class_columns<'a>(
    items: &'a [PropRecord],
    indices: &[usize],
) -> Vec<(&'static str, Vec<(u32, &'a PropVal)>)> {
    use rayon::prelude::*;
    type Columns<'a> = std::collections::HashMap<&'static str, Vec<(u32, &'a PropVal)>>;
    const ROWS_PER_TASK: usize = 2048;
    let gather = |first: usize, rows: &[usize]| {
        let mut columns = Columns::new();
        for (row, &index) in rows.iter().enumerate() {
            for (name, value) in &items[index].props {
                columns
                    .entry(*name)
                    .or_default()
                    .push(((first + row) as u32, value));
            }
        }
        columns
    };
    let mut columns = if indices.len() < PARALLEL_FROM {
        gather(0, indices)
    } else {
        let parts: Vec<Columns<'a>> = indices
            .par_chunks(ROWS_PER_TASK)
            .enumerate()
            .map(|(part, rows)| gather(part * ROWS_PER_TASK, rows))
            .collect();
        let mut parts = parts.into_iter();
        let mut columns = parts.next().unwrap_or_default();
        for part in parts {
            for (name, values) in part {
                columns.entry(name).or_default().extend(values);
            }
        }
        columns
    };
    let mut columns: Vec<_> = columns.drain().collect();
    columns.sort_unstable_by(|a, b| a.0.cmp(b.0));
    columns
}

fn omitted_default(name: &str) -> Option<PropVal> {
    if let Some(value) = crate::serialize::props::objects::field_default(name) {
        return Some(value.clone());
    }
    match name {
        crate::serialize::props::objects::SCALE => Some(PropVal::Float(1.0)),
        "ViewDistance" => Some(PropVal::Float(crate::instance::DEFAULT_VIEW_DISTANCE)),
        _ => None,
    }
}

fn write_column(
    body: &mut Writer,
    name: &str,
    rows: usize,
    values: &[(u32, &PropVal)],
    referent: &BTreeMap<u64, i32>,
) {
    let fallback = PropVal::Int(0);
    let sample = values.first().map_or(&fallback, |(_, value)| *value);
    let default = omitted_default(name).unwrap_or_else(|| default_like(sample));
    let mut column: Vec<&PropVal> = vec![&default; rows];
    for &(row, value) in values {
        column[row as usize] = value;
    }

    match sample {
        PropVal::String(_) | PropVal::Content(_) => {
            body.u8(F_STRING);
            for v in &column {
                body.string(as_string(v));
            }
        }
        PropVal::Blob(_) => {
            let blobs: Vec<&[u8]> = column
                .iter()
                .map(|value| match value {
                    PropVal::Blob(bytes) => &bytes[..],
                    _ => &[],
                })
                .collect();
            let mut by_address = std::collections::HashMap::<(usize, usize), u32>::new();
            let mut by_key = std::collections::HashMap::<u64, Vec<u32>>::new();
            let mut unique: Vec<&[u8]> = Vec::new();
            let references: Vec<u32> = blobs
                .iter()
                .map(|&bytes| {
                    let address = (bytes.as_ptr() as usize, bytes.len());
                    if let Some(&slot) = by_address.get(&address) {
                        return slot;
                    }
                    let candidates = by_key
                        .entry(crate::instance::geometry::blob_key(bytes))
                        .or_default();
                    let slot = match candidates
                        .iter()
                        .find(|&&slot| unique[slot as usize] == bytes)
                    {
                        Some(&slot) => slot,
                        None => {
                            let slot = unique.len() as u32;
                            unique.push(bytes);
                            candidates.push(slot);
                            slot
                        }
                    };
                    by_address.insert(address, slot);
                    slot
                })
                .collect();
            let plain_size: usize = blobs.iter().map(|b| 4 + b.len()).sum();
            let table_size: usize =
                4 + unique.iter().map(|b| 4 + b.len()).sum::<usize>() + references.len() * 4;
            if table_size < plain_size {
                body.u8(F_BLOB_TABLE);
                body.u32(unique.len() as u32);
                for bytes in unique {
                    body.u32(bytes.len() as u32);
                    body.raw(bytes);
                }
                for index in references {
                    body.u32(index);
                }
            } else {
                body.u8(F_BLOB);
                for bytes in blobs {
                    body.u32(bytes.len() as u32);
                    body.raw(bytes);
                }
            }
        }
        PropVal::BlobRef(..) => {
            body.u8(F_BLOB_REF);
            for value in &column {
                let (code, hash) = match value {
                    PropVal::BlobRef(kind, hash) => (
                        crate::blobs::BlobKind::ALL
                            .iter()
                            .position(|k| k == kind)
                            .unwrap_or(0) as u8,
                        hash.0,
                    ),
                    _ => (0, [0; 16]),
                };
                body.u8(code);
                body.raw(&hash);
            }
        }
        PropVal::Bool(_) => {
            body.u8(F_BOOL);
            for v in &column {
                body.u8(as_bool(v) as u8);
            }
        }
        PropVal::Int(_) => {
            body.u8(F_INT);
            body.int_vector(&column.iter().map(|v| as_i32(v)).collect::<Vec<_>>());
        }
        PropVal::Float(_) => {
            body.u8(F_FLOAT);
            body.float_vector(&column.iter().map(|v| as_f32(v)).collect::<Vec<_>>());
        }
        PropVal::Double(_) => {
            body.u8(F_DOUBLE);
            for v in &column {
                body.f64(as_f64(v));
            }
        }
        PropVal::Token(_) => {
            body.u8(F_ENUM);
            body.uint_vector(&column.iter().map(|v| as_u32(v)).collect::<Vec<_>>());
        }
        PropVal::Color(_) => {
            body.u8(F_COLOR);
            write_planar(body, &column, 3, |v, k| as_color(v)[k]);
        }
        PropVal::Vector2(_) => {
            body.u8(F_VECTOR2);
            write_planar(body, &column, 2, |v, k| as_vector2(v)[k]);
        }
        PropVal::Vector3(_) => {
            body.u8(F_VECTOR3);
            write_planar(body, &column, 3, |v, k| as_vector3(v)[k]);
        }
        PropVal::UDim2 { .. } => {
            body.u8(F_UDIM2);
            body.float_vector(&column.iter().map(|v| as_udim2(v).0.0).collect::<Vec<_>>());
            body.float_vector(&column.iter().map(|v| as_udim2(v).1.0).collect::<Vec<_>>());
            body.int_vector(&column.iter().map(|v| as_udim2(v).0.1).collect::<Vec<_>>());
            body.int_vector(&column.iter().map(|v| as_udim2(v).1.1).collect::<Vec<_>>());
        }
        PropVal::Transform { .. } => {
            body.u8(F_TRANSFORM_QUAT);
            for v in &column {
                let (_, rotation) = as_transform(v);
                body.u8(0);
                for f in rotation {
                    body.f32(f);
                }
            }
            body.float_vector(
                &column
                    .iter()
                    .map(|v| as_transform(v).0[0])
                    .collect::<Vec<_>>(),
            );
            body.float_vector(
                &column
                    .iter()
                    .map(|v| as_transform(v).0[1])
                    .collect::<Vec<_>>(),
            );
            body.float_vector(
                &column
                    .iter()
                    .map(|v| as_transform(v).0[2])
                    .collect::<Vec<_>>(),
            );
        }
        PropVal::Ref(_) => {
            body.u8(F_REF);
            let ids: Vec<i32> = column
                .iter()
                .map(|v| match v {
                    PropVal::Ref(Some(id)) => referent.get(id).copied().unwrap_or(-1),
                    _ => -1,
                })
                .collect();
            body.id_vector(&ids);
        }
        PropVal::PhysicalProperties(_) => {
            body.u8(F_PHYSICAL);
            for v in &column {
                match v {
                    PropVal::PhysicalProperties(Some(c)) => {
                        body.u8(1);
                        for f in c {
                            body.f32(*f);
                        }
                    }
                    _ => body.u8(0),
                }
            }
        }
    }
}
