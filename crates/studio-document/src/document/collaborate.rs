use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use asterune_collaborate_protocol::{
    DocKey, Field, Op, Record, RecordId, RegionEvent, RegionKey, State, Value,
};
use asterune_game_core::blobs::{BlobHash, BlobKind, BlobSource, MemoryBlobs};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::layout::GAME_ROOTS;
use asterune_game_core::reflection::ReflectionRegistry;
use asterune_game_core::serialize::json::syntax::{Json, parse};
use asterune_game_core::serialize::json::{
    arena_of_objects, derived_id, encode_id, instance_object_of,
};

use super::collaborate_regions::{
    FOLIAGE, RegionCells, TERRAIN, Waiting, cell_key, foliage_delta, terrain_delta, tile_key,
};
use super::{Document, HistoryState, changes};
use crate::core_scripts;
use crate::text::{Policy, tr};

#[derive(Debug, Default)]
struct Ids {
    to_record: HashMap<u64, u64>,
    to_arena: HashMap<u64, u64>,
    roots: HashSet<u64>,
}

impl Ids {
    fn record(&self, uid: u64) -> u64 {
        self.to_record.get(&uid).copied().unwrap_or(uid)
    }

    fn arena(&self, id: RecordId) -> u64 {
        self.to_arena.get(&id).copied().unwrap_or(id)
    }

    fn holds(&self, view: &State, id: RecordId) -> bool {
        let root = view.ancestors(id).last().copied().unwrap_or(id);
        self.roots.contains(&root)
    }
}

pub(super) struct Bridge {
    ids: Arc<Ids>,
    share: InstanceArena,
    mark: u64,
    known_blobs: HashSet<BlobHash>,
    deferred: BTreeSet<RecordId>,
    deferred_all: bool,
    skipped: usize,
    waiting: HashMap<RegionKey, Waiting>,
}

#[derive(Debug, Default)]
pub struct Captured {
    pub ops: Vec<Op>,
    pub blobs: Vec<(BlobKind, BlobHash, Arc<[u8]>)>,
    pub texts: Vec<(RecordId, String)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub changed: usize,
    pub deferred: bool,
    pub all: bool,
    pub taken: usize,
    pub cancelled: Option<String>,
}

impl Bridge {
    fn new(arena: &InstanceArena, ids: Ids) -> Self {
        Self {
            ids: Arc::new(ids),
            share: arena.share(),
            mark: arena.mutation_mark(),
            known_blobs: HashSet::new(),
            deferred: BTreeSet::new(),
            deferred_all: false,
            skipped: 0,
            waiting: HashMap::new(),
        }
    }
}

struct Scope {
    root: InstanceId,
    core: HashSet<InstanceId>,
    ids: Arc<Ids>,
}

impl Scope {
    fn of(arena: &InstanceArena, root: InstanceId, ids: &Arc<Ids>) -> Self {
        let mut core = HashSet::new();
        for top in core_scripts::pruned(arena, root) {
            core.insert(top);
            core.extend(arena.descendants(top));
        }
        Self {
            root,
            core,
            ids: Arc::clone(ids),
        }
    }

    fn kept(&self, arena: &InstanceArena, id: InstanceId) -> bool {
        if id == self.root || self.core.contains(&id) {
            return false;
        }
        let Some(node) = arena.get(id) else {
            return false;
        };
        if matches!(node.class, ClassId::StatsItem | ClassId::Selection) || !node.archivable {
            return false;
        }
        let beside = |node: &asterune_game_core::instance::InstanceNode| {
            node.scene.as_deref().is_some_and(|link| link.beside)
        };
        if beside(node) {
            return false;
        }
        let mut cursor = node.parent;
        let mut depth = 0;
        while let Some(parent) = cursor {
            if parent == self.root {
                return true;
            }
            let Some(above) = arena.get(parent) else {
                return false;
            };
            if !above.archivable || beside(above) || depth > 4096 {
                return false;
            }
            depth += 1;
            cursor = above.parent;
        }
        false
    }
}

fn script_source(arena: &InstanceArena, id: InstanceId) -> Option<&str> {
    match &arena.get(id)?.component {
        InstanceComponent::Script(script) => Some(&script.source),
        _ => None,
    }
}

fn region_ops(
    before: Option<&InstanceComponent>,
    now: &InstanceComponent,
    owner: RecordId,
    ops: &mut Vec<Op>,
) {
    let region = |kind: &str, key: String| RegionKey {
        owner,
        kind: kind.to_owned(),
        key,
    };
    match now {
        InstanceComponent::Terrain(terrain) => {
            let empty = asterune_game_core::instance::TerrainField::new();
            let old = match before {
                Some(InstanceComponent::Terrain(old)) => &old.field,
                _ => &empty,
            };
            for key in terrain.field.differing_tiles(old) {
                let (was, now) = (old.tile(&key), terrain.field.tile(&key));
                if let Some(delta) = terrain_delta(&key, was.as_ref(), now.as_ref()) {
                    ops.push(Op::Region {
                        region: region(TERRAIN, tile_key(key)),
                        delta,
                    });
                }
            }
        }
        InstanceComponent::Foliage(foliage) => {
            let empty = BTreeMap::new();
            let old = match before {
                Some(InstanceComponent::Foliage(old))
                    if Arc::ptr_eq(&old.cells, &foliage.cells) =>
                {
                    return;
                }
                Some(InstanceComponent::Foliage(old)) => &*old.cells,
                _ => &empty,
            };
            let cells: BTreeSet<_> = old.keys().chain(foliage.cells.keys()).copied().collect();
            for cell in cells {
                let (was, now) = (old.get(&cell), foliage.cells.get(&cell));
                if was == now {
                    continue;
                }
                if let Some(delta) = foliage_delta(cell, was, now) {
                    ops.push(Op::Region {
                        region: region(FOLIAGE, cell_key(cell)),
                        delta,
                    });
                }
            }
        }
        _ => {}
    }
}

fn shared_component<'a>(
    arena: &InstanceArena,
    share: &'a InstanceArena,
    id: InstanceId,
) -> Option<&'a InstanceComponent> {
    let twin = share_twin(arena, share, id)?;
    (share.unique_id(twin) == arena.unique_id(id)).then_some(&share.get(twin)?.component)
}

fn share_twin(arena: &InstanceArena, share: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    if share.get(id).is_some() {
        return Some(id);
    }
    share.find_by_unique_id(arena.unique_id(id)?)
}

fn view_text(view: &State) -> impl Fn(RecordId) -> Option<String> + '_ {
    |id| view.text(&DocKey::Script(id)).map(|text| text.text())
}

fn is_service(class: ClassId) -> bool {
    ReflectionRegistry::standard()
        .class(class.name())
        .is_some_and(|class| class.service)
}

fn value(json: &Json) -> Value {
    Value::from_trusted(json.to_compact())
}

fn fields_of(object: &Json) -> BTreeMap<Field, Value> {
    let mut fields = BTreeMap::new();
    for member in object.members() {
        let json = &member.value;
        match member.key.as_str() {
            "name" => {
                fields.insert(Field::Name, value(json));
            }
            "order" => {
                fields.insert(Field::Order, value(json));
            }
            "scene" => {
                fields.insert(Field::Scene, value(json));
            }
            "locked" => {
                fields.insert(Field::Locked, value(json));
            }
            "properties" => {
                for property in json.members() {
                    fields.insert(
                        Field::Property(property.key.clone()),
                        value(&property.value),
                    );
                }
            }
            "attributes" => {
                for attribute in json.members() {
                    fields.insert(
                        Field::Attribute(attribute.key.clone()),
                        value(&attribute.value),
                    );
                }
            }
            "tags" => {
                for tag in json.as_array().unwrap_or_default() {
                    if let Some(tag) = tag.as_str() {
                        fields.insert(Field::Tag(tag.to_owned()), Value::bool(true));
                    }
                }
            }
            "components" => {
                for component in json.members() {
                    match &component.value {
                        Json::Object(properties) => {
                            fields.insert(
                                Field::Component(component.key.clone()),
                                Value::from_trusted("{}"),
                            );
                            for property in properties {
                                fields.insert(
                                    Field::ComponentProperty(
                                        component.key.clone(),
                                        property.key.clone(),
                                    ),
                                    value(&property.value),
                                );
                            }
                        }
                        whole => {
                            fields.insert(Field::Component(component.key.clone()), value(whole));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    fields
}

fn object_of(record: &Record) -> Result<Json> {
    let json = |value: &Value| {
        parse(value.as_str()).map_err(|problem| anyhow!("{}: {}", record.id, problem.message))
    };
    let mut object = Json::object();
    object.push("class", Json::string(record.class.clone()));
    object.push("id", Json::String(encode_id(record.id)));
    let mut properties = Json::object();
    let mut attributes = Json::object();
    let mut tags = Vec::new();
    let mut components: BTreeMap<String, Json> = BTreeMap::new();
    for (field, value) in &record.fields {
        match field {
            Field::Name => object.push("name", json(value)?),
            Field::Order => object.push("order", json(value)?),
            Field::Scene => object.push("scene", json(value)?),
            Field::Locked => object.push("locked", json(value)?),
            Field::Property(name) => properties.push(name, json(value)?),
            Field::Attribute(name) => attributes.push(name, json(value)?),
            Field::Tag(name) => {
                if value.as_str() == "true" {
                    tags.push(Json::string(name.clone()));
                }
            }
            Field::Component(name) => {
                components.insert(name.clone(), json(value)?);
            }
            Field::ComponentProperty(component, name) => {
                if let Some(Json::Object(_)) = components.get(component) {
                    let value = json(value)?;
                    if let Some(object) = components.get_mut(component) {
                        object.push(name, value);
                    }
                }
            }
        }
    }
    if properties != Json::object() {
        object.push("properties", properties);
    }
    if attributes != Json::object() {
        object.push("attributes", attributes);
    }
    if !tags.is_empty() {
        object.push("tags", Json::Array(tags));
    }
    if !components.is_empty() {
        let mut out = Json::object();
        for (name, value) in components {
            out.push(&name, value);
        }
        object.push("components", out);
    }
    Ok(object)
}

struct Built {
    new: Option<Record>,
    old: Option<Record>,
    blobs: Vec<(BlobKind, BlobHash, Arc<[u8]>)>,
    text: Option<(RecordId, String)>,
    regions: Vec<Op>,
    ops: Vec<Op>,
}

fn text_change(
    arena: &InstanceArena,
    share: &InstanceArena,
    id: InstanceId,
    record: RecordId,
) -> Option<(RecordId, String)> {
    let source = script_source(arena, id)?;
    let twin = share_twin(arena, share, id);
    let changed = twin.and_then(|twin| script_source(share, twin)) != Some(source)
        || twin.and_then(|twin| share.unique_id(twin)) != arena.unique_id(id);
    (changed && !(source.is_empty() && twin.is_none())).then(|| (record, source.to_owned()))
}

fn record_of(
    arena: &InstanceArena,
    scope: &Scope,
    id: InstanceId,
    blobs: &mut dyn FnMut(BlobKind, &Arc<[u8]>) -> BlobHash,
) -> Result<Option<Record>> {
    if !scope.kept(arena, id) {
        return Ok(None);
    }
    let Some((object, parent)) =
        instance_object_of(arena, id, blobs).map_err(|problem| anyhow!("{}", problem.message))?
    else {
        return Ok(None);
    };
    let Some(uid) = arena.unique_id(id) else {
        return Ok(None);
    };
    let class = object
        .get("class")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned();
    let parent = arena
        .get(id)
        .and_then(|node| node.parent)
        .filter(|parent| *parent != scope.root)
        .and(parent);
    let mut fields = fields_of(&object);
    if script_source(arena, id).is_some() {
        fields.remove(&Field::Property("Source".into()));
    }
    Ok(Some(Record {
        id: scope.ids.record(uid),
        class,
        parent: parent.map(|parent| scope.ids.record(parent)),
        fields,
    }))
}

fn depth(arena: &InstanceArena, id: InstanceId) -> usize {
    let mut depth = 0;
    let mut cursor = arena.get(id).and_then(|node| node.parent);
    while let Some(parent) = cursor {
        depth += 1;
        if depth > 4096 {
            break;
        }
        cursor = arena.get(parent).and_then(|node| node.parent);
    }
    depth
}

fn record_ops(old: &Record, new: &Record, ops: &mut Vec<Op>) {
    if old.parent != new.parent {
        ops.push(Op::Move {
            id: new.id,
            parent: new.parent,
        });
    }
    for (field, value) in &new.fields {
        if old.fields.get(field) != Some(value) {
            ops.push(Op::Set {
                id: new.id,
                field: field.clone(),
                value: Some(value.clone()),
            });
        }
    }
    for field in old.fields.keys() {
        if !new.fields.contains_key(field) {
            ops.push(Op::Set {
                id: new.id,
                field: field.clone(),
                value: None,
            });
        }
    }
}

enum Cells {
    Terrain(asterune_game_core::instance::TerrainField),
    Foliage(
        Arc<
            BTreeMap<
                asterune_game_core::instance::FoliageCell,
                asterune_game_core::instance::CellBlob,
            >,
        >,
    ),
}

fn make_match(
    arena: &mut InstanceArena,
    scope: &Scope,
    targets: &BTreeMap<RecordId, Option<Record>>,
    order: &dyn Fn(RecordId) -> usize,
    blobs: &dyn BlobSource,
    texts: &dyn Fn(RecordId) -> Option<String>,
) -> Result<usize> {
    let ids = &scope.ids;
    let mut wanted: Vec<Record> = targets
        .values()
        .flatten()
        .map(|record| Record {
            id: ids.arena(record.id),
            class: record.class.clone(),
            parent: record.parent.map(|parent| ids.arena(parent)),
            fields: record.fields.clone(),
        })
        .collect();
    wanted.sort_by_cached_key(|record| (order(ids.record(record.id)), record.id));
    let objects: Vec<(Json, Option<u64>)> = wanted
        .iter()
        .map(|record| Ok((object_of(record)?, record.parent)))
        .collect::<Result<_>>()?;
    let incoming = arena_of_objects(&objects, blobs)
        .map_err(|problem| anyhow!("{}", problem.message))
        .context("failed to instantiate Collaborate records")?;
    let mut count = 0;
    let mut filled: Vec<(InstanceId, InstanceId)> = Vec::new();
    for record in &wanted {
        let Some(there) = incoming.find_by_unique_id(record.id) else {
            continue;
        };
        let Some(class) = incoming.get(there).map(|node| node.class) else {
            continue;
        };
        let parent = match record.parent {
            Some(parent) => match arena.find_by_unique_id(parent) {
                Some(parent) => parent,
                None => {
                    tracing::warn!(
                        id = record.id,
                        parent,
                        "Collaborate record parent not found"
                    );
                    continue;
                }
            },
            None => scope.root,
        };
        let mut here = arena.find_by_unique_id(record.id);
        if here.is_none() && record.parent.is_none() && is_service(class) {
            here = arena
                .children(scope.root)
                .into_iter()
                .find(|child| arena.get(*child).is_some_and(|node| node.class == class));
            if let Some(service) = here {
                let _ = arena.set_unique_id(service, Some(record.id));
            }
        }
        let id = match here {
            Some(here) if arena.get(here).is_some_and(|node| node.class == class) => {
                if arena.get(here).and_then(|node| node.parent) != Some(parent)
                    && arena.set_parent(here, Some(parent)).is_err()
                {
                    tracing::warn!(id = record.id, "Failed to apply Collaborate reparent");
                    continue;
                }
                here
            }
            here => {
                let children = here.map(|here| arena.children(here)).unwrap_or_default();
                if let Some(here) = here {
                    for child in &children {
                        let _ = arena.set_parent(*child, None);
                    }
                    let _ = arena.destroy(here);
                }
                let made = match arena.graft_node_keeping_identity(&incoming, there, parent) {
                    Ok(made) => made,
                    Err(error) => {
                        tracing::warn!(%error, id = record.id, "Failed to create instance from Collaborate record");
                        continue;
                    }
                };
                for child in children {
                    let _ = arena.set_parent(child, Some(made));
                }
                made
            }
        };
        filled.push((id, there));
    }
    for (id, there) in filled {
        // A script keeps its source unless the view's text says otherwise;
        // terrain and foliage keep their cells (records never hold them).
        let kept = script_source(arena, id).map(str::to_owned);
        let cells = arena.get(id).and_then(|node| match &node.component {
            InstanceComponent::Terrain(terrain) => Some(Cells::Terrain(terrain.field.clone())),
            InstanceComponent::Foliage(foliage) => Some(Cells::Foliage(Arc::clone(&foliage.cells))),
            _ => None,
        });
        if let Err(error) = arena.take_node_from(id, &incoming, there) {
            tracing::warn!(%error, "Failed to apply Collaborate record");
            continue;
        }
        if let Some(node) = arena.get_mut(id) {
            match (&mut node.component, cells) {
                (InstanceComponent::Terrain(terrain), Some(Cells::Terrain(field))) => {
                    terrain.field = field
                }
                (InstanceComponent::Foliage(foliage), Some(Cells::Foliage(cells))) => {
                    foliage.cells = cells;
                    foliage.revision = foliage.revision.wrapping_add(1);
                }
                _ => {}
            }
        }
        if arena.unique_id(id) != incoming.unique_id(there) {
            let _ = arena.set_unique_id(id, incoming.unique_id(there));
        }
        let text = incoming
            .unique_id(there)
            .and_then(|uid| texts(ids.record(uid)))
            .or(kept);
        if let Some(node) = arena.get_mut(id)
            && let InstanceComponent::Script(script) = &mut node.component
        {
            script.source = text.unwrap_or_default();
            arena.notify_changed(id, "Source");
        }
        count += 1;
    }
    for (uid, target) in targets {
        if target.is_some() {
            continue;
        }
        if let Some(id) = arena.find_by_unique_id(ids.arena(*uid))
            && scope.kept(arena, id)
            && !arena
                .get(id)
                .is_some_and(|node| node.parent == Some(scope.root) && is_service(node.class))
            && arena.destroy(id).is_ok()
        {
            count += 1;
        }
    }
    Ok(count)
}

fn remembering(store: &mut MemoryBlobs) -> impl FnMut(BlobKind, &Arc<[u8]>) -> BlobHash + '_ {
    move |kind, bytes| store.insert(kind, Arc::clone(bytes))
}

impl<P: Policy> Document<P> {
    pub fn collaborate_start(&mut self, project_id: &str, scene: Option<&str>) {
        let root = self.root;
        let scope = Scope::of(&self.arena, root, &Arc::default());
        let all: Vec<InstanceId> = self.arena.iter().map(|node| node.id).collect();
        let mut ids = Ids::default();
        for id in all {
            if !scope.kept(&self.arena, id) {
                continue;
            }
            let service = self
                .arena
                .get(id)
                .filter(|node| node.parent == Some(root) && is_service(node.class))
                .map(|node| node.name.clone());
            let Some(name) = service else {
                if self.arena.unique_id(id).is_none() {
                    self.arena.ensure_unique_id(id);
                }
                continue;
            };
            let uid = match self.arena.unique_id(id) {
                Some(uid) => uid,
                None => {
                    let uid = derived_id(project_id, "", &name);
                    let _ = self.arena.set_unique_id(id, Some(uid));
                    uid
                }
            };
            let record = match scene {
                Some(key) if !GAME_ROOTS.contains(&name.as_str()) => {
                    derived_id(project_id, &format!("collaborate:{key}"), &name)
                }
                _ => uid,
            };
            if record != uid {
                ids.to_record.insert(uid, record);
                ids.to_arena.insert(record, uid);
            }
            ids.roots.insert(record);
        }
        self.snapshot = None;
        self.collaborate = Some(Box::new(Bridge::new(&self.arena, ids)));
    }

    pub fn collaborate_stop(&mut self) {
        self.collaborate = None;
    }

    pub fn collaborate_record_of(&self, id: InstanceId) -> Option<RecordId> {
        let collaborate = self.collaborate.as_ref()?;
        self.arena
            .unique_id(id)
            .map(|uid| collaborate.ids.record(uid))
    }

    pub fn collaborate_instance_of(&self, record: RecordId) -> Option<InstanceId> {
        let collaborate = self.collaborate.as_ref()?;
        self.arena.find_by_unique_id(collaborate.ids.arena(record))
    }

    pub fn is_collaborate(&self) -> bool {
        self.collaborate.is_some()
    }

    pub fn collaborate_skipped(&self) -> usize {
        self.collaborate
            .as_ref()
            .map_or(0, |collaborate| collaborate.skipped)
    }

    pub fn collaborate_records(&mut self) -> Result<Captured> {
        let collaborate = self
            .collaborate
            .as_mut()
            .ok_or_else(|| anyhow!("not in Collaborate mode"))?;
        let scope = Scope::of(&self.arena, self.root, &collaborate.ids);
        let mut ids: Vec<InstanceId> = self
            .arena
            .iter()
            .map(|node| node.id)
            .filter(|id| scope.kept(&self.arena, *id))
            .collect();
        ids.sort_by_cached_key(|id| (depth(&self.arena, *id), *id));
        let mut blobs = Vec::new();
        let mut texts = Vec::new();
        let mut regions = Vec::new();
        let mut records = Vec::with_capacity(ids.len());
        {
            let known = &mut collaborate.known_blobs;
            let mut sink = |kind: BlobKind, bytes: &Arc<[u8]>| {
                let hash = BlobHash::of(bytes);
                if known.insert(hash) {
                    blobs.push((kind, hash, Arc::clone(bytes)));
                }
                hash
            };
            for id in ids {
                if let Some(record) = record_of(&self.arena, &scope, id, &mut sink)? {
                    if let Some(source) = script_source(&self.arena, id) {
                        texts.push((record.id, source.to_owned()));
                    }
                    if let Some(node) = self.arena.get(id) {
                        region_ops(None, &node.component, record.id, &mut regions);
                    }
                    records.push(record);
                }
            }
        }
        self.arena.flush_poses();
        collaborate.share = self.arena.share();
        collaborate.mark = self.arena.mutation_mark();
        let mut ops = vec![Op::Create { records }];
        ops.append(&mut regions);
        Ok(Captured { ops, blobs, texts })
    }

    pub fn collaborate_capture(&mut self) -> Result<Captured> {
        if self.preview.is_some() {
            return Ok(Captured::default());
        }
        let Some(collaborate) = self.collaborate.as_mut() else {
            return Ok(Captured::default());
        };
        let differences = self.arena.differences(&collaborate.share);
        let in_place: Option<Vec<InstanceId>> = self
            .arena
            .objects_written_since(collaborate.mark)
            .map(|ids| ids.collect());
        let mut candidates: BTreeSet<InstanceId> = differences
            .written
            .iter()
            .chain(&differences.only_here)
            .copied()
            .collect();
        match in_place {
            Some(ids) => candidates.extend(ids),
            None => candidates.extend(self.arena.iter().map(|node| node.id)),
        }
        if candidates.is_empty() && differences.only_there.is_empty() {
            return Ok(Captured::default());
        }
        let scope = Scope::of(&self.arena, self.root, &collaborate.ids);
        let old_scope = Scope::of(&collaborate.share, self.root, &collaborate.ids);
        for id in &candidates {
            if scope.kept(&self.arena, *id) && self.arena.unique_id(*id).is_none() {
                self.arena.ensure_unique_id(*id);
            }
        }
        let mut blobs = Vec::new();
        let mut ops = Vec::new();
        let mut creates: Vec<(usize, Record)> = Vec::new();
        let mut deletes: Vec<(usize, RecordId)> = Vec::new();
        let mut texts: Vec<(RecordId, String)> = Vec::new();
        let mut regions: Vec<Op> = Vec::new();
        let mut replaced: Vec<RecordId> = Vec::new();
        {
            let known = &mut collaborate.known_blobs;
            let mut made = Vec::new();
            let mut sink = |kind: BlobKind, bytes: &Arc<[u8]>| {
                let hash = BlobHash::of(bytes);
                made.push((kind, hash, Arc::clone(bytes)));
                hash
            };
            let arena = &self.arena;
            let share = &collaborate.share;
            let build = |id: InstanceId| -> Result<Built> {
                let mut found = Vec::new();
                let mut seen = |kind: BlobKind, bytes: &Arc<[u8]>| {
                    let hash = BlobHash::of(bytes);
                    found.push((kind, hash, Arc::clone(bytes)));
                    hash
                };
                let new = record_of(arena, &scope, id, &mut seen)?;
                let mut ignore = |_: BlobKind, bytes: &Arc<[u8]>| BlobHash::of(bytes);
                let old = match share_twin(arena, share, id) {
                    Some(twin) => record_of(share, &old_scope, twin, &mut ignore)?,
                    None => None,
                };
                let mut built = Built {
                    new: None,
                    old: None,
                    blobs: found,
                    text: None,
                    regions: Vec::new(),
                    ops: Vec::new(),
                };
                if let Some(new) = &new {
                    built.text = text_change(arena, share, id, new.id);
                    if let Some(node) = arena.get(id) {
                        let before = shared_component(arena, share, id);
                        region_ops(before, &node.component, new.id, &mut built.regions);
                    }
                }
                if let (Some(old), Some(new)) = (&old, &new)
                    && old.class == new.class
                    && old.id == new.id
                {
                    record_ops(old, new, &mut built.ops);
                }
                built.new = new;
                built.old = old;
                Ok(built)
            };
            let built: Vec<Built> = if candidates.len() > 64 {
                use rayon::prelude::*;
                let ids: Vec<InstanceId> = candidates.iter().copied().collect();
                ids.into_par_iter().map(build).collect::<Result<_>>()?
            } else {
                candidates
                    .iter()
                    .map(|id| build(*id))
                    .collect::<Result<_>>()?
            };
            let mut spent: Vec<Record> = Vec::new();
            for (id, built) in candidates.iter().zip(built) {
                let Built {
                    new,
                    old,
                    blobs: found,
                    text,
                    regions: mut its_regions,
                    ops: mut its_ops,
                } = built;
                for (kind, hash, bytes) in found {
                    if known.insert(hash) {
                        blobs.push((kind, hash, bytes));
                    }
                }
                texts.extend(text);
                regions.append(&mut its_regions);
                ops.append(&mut its_ops);
                match (old, new) {
                    (None, None) => {}
                    (None, Some(new)) => creates.push((depth(&self.arena, *id), new)),
                    (Some(_), None)
                        if collaborate
                            .share
                            .unique_id(*id)
                            .is_some_and(|uid| self.arena.find_by_unique_id(uid).is_some()) => {}
                    (Some(old), None) => deletes.push((depth(&collaborate.share, *id), old.id)),
                    (Some(old), Some(new)) if old.class != new.class || old.id != new.id => {
                        replaced.push(old.id);
                        if let Some(source) = script_source(&self.arena, *id) {
                            texts.push((new.id, source.to_owned()));
                        }
                        creates.push((depth(&self.arena, *id), new));
                        let share = &collaborate.share;
                        let gone = share_twin(&self.arena, share, *id)
                            .map(|twin| share.descendants(twin))
                            .unwrap_or_default();
                        for was in gone {
                            let Some(child) = share
                                .unique_id(was)
                                .and_then(|uid| self.arena.find_by_unique_id(uid))
                            else {
                                continue;
                            };
                            if let Some(record) = record_of(&self.arena, &scope, child, &mut sink)?
                            {
                                if let Some(source) = script_source(&self.arena, child) {
                                    texts.push((record.id, source.to_owned()));
                                }
                                if let Some(node) = self.arena.get(child) {
                                    region_ops(None, &node.component, record.id, &mut regions);
                                }
                                creates.push((depth(&self.arena, child), record));
                            }
                        }
                    }
                    (Some(old), Some(new)) => spent.extend([old, new]),
                }
            }
            if spent.len() > 1000 {
                rayon::spawn(move || drop(spent));
            }
            for (kind, hash, bytes) in made {
                if known.insert(hash) {
                    blobs.push((kind, hash, bytes));
                }
            }
            for id in &differences.only_there {
                if let Some(uid) = collaborate.share.unique_id(*id)
                    && old_scope.kept(&collaborate.share, *id)
                    && self.arena.find_by_unique_id(uid).is_none()
                {
                    deletes.push((depth(&collaborate.share, *id), collaborate.ids.record(uid)));
                }
            }
        }
        creates.sort_by_key(|(depth, record)| (*depth, record.id));
        let mut created: HashSet<RecordId> = HashSet::new();
        let mut records = Vec::new();
        for (_, record) in creates {
            if created.insert(record.id) {
                records.push(record);
            }
        }
        if !records.is_empty() {
            ops.insert(0, Op::Create { records });
        }
        for uid in replaced.into_iter().rev() {
            ops.insert(0, Op::Delete { id: uid });
        }
        for op in &regions {
            if let Op::Region { region, delta } = op {
                let base = || {
                    collaborate
                        .share
                        .find_by_unique_id(collaborate.ids.arena(region.owner))
                        .and_then(|id| collaborate.share.get(id))
                        .and_then(|node| {
                            RegionCells::of(&node.component, &region.kind, &region.key)
                        })
                        .or_else(|| RegionCells::empty(&region.kind, &region.key))
                };
                if !collaborate.waiting.contains_key(region)
                    && let Some(base) = base()
                {
                    collaborate.waiting.insert(
                        region.clone(),
                        Waiting {
                            base,
                            deltas: Default::default(),
                        },
                    );
                }
                if let Some(waiting) = collaborate.waiting.get_mut(region) {
                    waiting.deltas.push_back(delta.clone());
                }
            }
        }
        ops.append(&mut regions);
        deletes.sort();
        deletes.dedup_by_key(|(_, uid)| *uid);
        let removed: HashSet<RecordId> = deletes.iter().map(|(_, uid)| *uid).collect();
        for (_, uid) in deletes {
            let inside_another = collaborate
                .share
                .find_by_unique_id(collaborate.ids.arena(uid))
                .and_then(|id| collaborate.share.get(id))
                .and_then(|node| node.parent)
                .and_then(|parent| collaborate.share.unique_id(parent))
                .is_some_and(|parent| removed.contains(&collaborate.ids.record(parent)));
            if !inside_another {
                ops.push(Op::Delete { id: uid });
            }
        }
        self.arena.flush_poses();
        let old = std::mem::replace(&mut collaborate.share, self.arena.share());
        rayon::spawn(move || drop(old));
        collaborate.mark = self.arena.mutation_mark();
        Ok(Captured { ops, blobs, texts })
    }

    pub fn collaborate_apply(
        &mut self,
        view: &State,
        ids: impl IntoIterator<Item = RecordId>,
        blobs: &dyn BlobSource,
    ) -> Result<Applied> {
        let Some(collaborate) = self.collaborate.as_mut() else {
            return Ok(Applied::default());
        };
        if self.preview.is_none() && self.arena.mutation_mark() != collaborate.mark {
            let differences = self.arena.differences(&collaborate.share);
            let scope = Scope::of(&self.arena, self.root, &collaborate.ids);
            let old_scope = Scope::of(&collaborate.share, self.root, &collaborate.ids);
            let uncaptured = differences
                .written
                .iter()
                .chain(&differences.only_here)
                .any(|id| scope.kept(&self.arena, *id))
                || differences
                    .only_there
                    .iter()
                    .any(|id| old_scope.kept(&collaborate.share, *id));
            if uncaptured {
                return Err(anyhow!(
                    "local edits must be captured before a remote change is applied"
                ));
            }
        }
        collaborate.deferred.extend(ids);
        if collaborate.deferred.is_empty() && !collaborate.deferred_all {
            return Ok(Applied::default());
        }
        let mut cancelled = None;
        if let Some(preview) = &self.preview {
            let removes_edited = collaborate.deferred.iter().any(|uid| {
                !view.contains(*uid)
                    && self
                        .arena
                        .find_by_unique_id(collaborate.ids.arena(*uid))
                        .is_some_and(|id| preview.subjects.contains(&id))
            });
            if !removes_edited {
                return Ok(Applied {
                    deferred: true,
                    ..Applied::default()
                });
            }
            let reason = tr!(P, "document.collaborate.session_target_removed");
            self.end_preview(&reason)?;
            cancelled = Some(reason);
        }
        let Some(collaborate) = self.collaborate.as_mut() else {
            return Ok(Applied::default());
        };
        if collaborate.deferred_all {
            let mut applied = self.collaborate_apply_all(view, blobs)?;
            applied.cancelled = cancelled;
            return Ok(applied);
        }
        let wanted = std::mem::take(&mut collaborate.deferred);
        let ids = Arc::clone(&collaborate.ids);
        let targets: BTreeMap<RecordId, Option<Record>> = wanted
            .into_iter()
            .filter(|uid| !view.contains(*uid) || ids.holds(view, *uid))
            .map(|uid| (uid, view.record(uid).map(|record| (**record).clone())))
            .collect();
        let changed = self.collaborate_make_match(
            &targets,
            &|uid| view.ancestors(uid).len(),
            blobs,
            &view_text(view),
        )?;
        Ok(Applied {
            changed,
            cancelled,
            ..Applied::default()
        })
    }

    pub fn collaborate_waiting(&self) -> bool {
        self.preview.is_none()
            && self.collaborate.as_ref().is_some_and(|collaborate| {
                collaborate.deferred_all || !collaborate.deferred.is_empty()
            })
    }

    pub fn collaborate_apply_regions(
        &mut self,
        view: &State,
        regions: &[(RegionKey, Vec<u8>, RegionEvent)],
    ) -> Result<Applied> {
        let Some(collaborate) = self.collaborate.as_ref() else {
            return Ok(Applied::default());
        };
        if regions.is_empty() {
            return Ok(Applied::default());
        }
        if self.preview.is_some() || self.terrain_stroke_active() || self.foliage_stroke.is_some() {
            return Ok(Applied {
                deferred: true,
                ..Applied::default()
            });
        }
        if self.arena.mutation_mark() != collaborate.mark && self.collaborate_uncaptured() {
            return Err(anyhow!(
                "local edits must be captured before a remote change is applied"
            ));
        }
        let ids = Arc::clone(&collaborate.ids);
        let mut touched: Vec<(InstanceId, &'static str)> = Vec::new();
        let mut taken = 0;
        for (region, delta, event) in regions {
            let Some(id) = self.arena.find_by_unique_id(ids.arena(region.owner)) else {
                if view.contains(region.owner) && ids.holds(view, region.owner) {
                    break;
                }
                taken += 1;
                continue;
            };
            taken += 1;
            let waiting = &mut self
                .collaborate
                .as_mut()
                .expect("in Collaborate mode")
                .waiting;
            let Some(mut cells) = self
                .arena
                .get(id)
                .and_then(|node| RegionCells::of(&node.component, &region.kind, &region.key))
            else {
                continue;
            };
            let before = cells.clone();
            let applied: Result<(), String> = match event {
                RegionEvent::Remote => match waiting.get_mut(region) {
                    Some(wait) => wait
                        .base
                        .apply(delta, false)
                        .and_then(|()| wait.content())
                        .map(|content| cells = content),
                    None => cells.apply(delta, false),
                },
                RegionEvent::Confirmed | RegionEvent::Refused => {
                    let own = waiting.get_mut(region).and_then(|wait| {
                        let at = wait.deltas.iter().position(|own| own == delta)?;
                        wait.deltas.remove(at);
                        Some(wait)
                    });
                    let applied = match own {
                        Some(wait) => {
                            let based = match event {
                                RegionEvent::Confirmed => wait.base.apply(delta, false),
                                _ => Ok(()),
                            };
                            based
                                .and_then(|()| wait.content())
                                .map(|content| cells = content)
                        }
                        None if *event == RegionEvent::Refused => cells.apply(delta, true),
                        None => Ok(()),
                    };
                    if waiting
                        .get(region)
                        .is_some_and(|wait| wait.deltas.is_empty())
                    {
                        waiting.remove(region);
                    }
                    applied
                }
                RegionEvent::Local => {
                    waiting
                        .entry(region.clone())
                        .or_insert_with(|| Waiting {
                            base: cells.clone(),
                            deltas: Default::default(),
                        })
                        .deltas
                        .push_back(delta.clone());
                    cells.apply(delta, false)
                }
            };
            match applied {
                Ok(()) if cells != before => {
                    if let Some(node) = self.arena.get_mut(id)
                        && let Some(what) = cells.write(&mut node.component)
                    {
                        touched.push((id, what));
                    }
                }
                Ok(()) => {}
                Err(problem) => {
                    tracing::warn!(region = ?region, "Failed to apply Collaborate region update: {problem}")
                }
            }
        }
        if touched.is_empty() {
            return Ok(Applied {
                taken,
                ..Applied::default()
            });
        }
        self.arena.drain_events();
        for (id, what) in &touched {
            let mut set = changes::ChangeSet::touched(&self.arena, &[*id], &[what]);
            self.settle_changes(&mut set, BTreeSet::new());
            self.revision += 1;
            self.change_log.push(changes::ChangeRecord {
                revision: self.revision,
                kind: changes::ChangeKind::Remote,
                label: tr!(P, "document.collaborate.remote_change"),
                set,
            });
        }
        self.snapshot = None;
        if let Some(last) = self.history.last_mut() {
            last.coalesce_key = None;
        }
        if let Some(collaborate) = self.collaborate.as_mut() {
            self.arena.flush_poses();
            collaborate.share = self.arena.share();
            collaborate.mark = self.arena.mutation_mark();
        }
        Ok(Applied {
            changed: touched.len(),
            taken,
            ..Applied::default()
        })
    }

    pub fn collaborate_reset_regions(
        &mut self,
        view: &State,
        regions: &[(RegionKey, Vec<u8>, RegionEvent)],
    ) -> Result<Applied> {
        let Some(collaborate) = self.collaborate.as_ref() else {
            return Ok(Applied::default());
        };
        if self.preview.is_some() || self.terrain_stroke_active() || self.foliage_stroke.is_some() {
            return Ok(Applied {
                deferred: true,
                ..Applied::default()
            });
        }
        if self.arena.mutation_mark() != collaborate.mark && self.collaborate_uncaptured() {
            return Err(anyhow!(
                "local edits must be captured before a remote change is applied"
            ));
        }
        let scope = Scope::of(&self.arena, self.root, &collaborate.ids);
        let owners: Vec<InstanceId> = self
            .arena
            .descendants(self.root)
            .into_iter()
            .filter(|id| scope.kept(&self.arena, *id))
            .filter(|id| {
                self.arena.get(*id).is_some_and(|node| {
                    matches!(
                        node.component,
                        InstanceComponent::Terrain(_) | InstanceComponent::Foliage(_)
                    )
                })
            })
            .collect();
        let mut cleared = Vec::new();
        for id in owners {
            let Some(node) = self.arena.get_mut(id) else {
                continue;
            };
            let what = match &mut node.component {
                InstanceComponent::Terrain(terrain) if !terrain.field.is_empty() => {
                    terrain.field.clear();
                    "Ground"
                }
                InstanceComponent::Foliage(foliage) if !foliage.cells.is_empty() => {
                    foliage.cells = Arc::new(BTreeMap::new());
                    foliage.revision = foliage.revision.wrapping_add(1);
                    "FoliageCells"
                }
                _ => continue,
            };
            cleared.push((id, what));
        }
        if let Some(collaborate) = self.collaborate.as_mut() {
            self.arena.flush_poses();
            collaborate.share = self.arena.share();
            collaborate.mark = self.arena.mutation_mark();
        }
        if let Some(collaborate) = self.collaborate.as_mut() {
            collaborate.waiting.clear();
        }
        let mut applied = self.collaborate_apply_regions(view, regions)?;
        if !cleared.is_empty() {
            self.arena.drain_events();
            for (id, what) in &cleared {
                let mut set = changes::ChangeSet::touched(&self.arena, &[*id], &[what]);
                self.settle_changes(&mut set, BTreeSet::new());
                self.revision += 1;
                self.change_log.push(changes::ChangeRecord {
                    revision: self.revision,
                    kind: changes::ChangeKind::Remote,
                    label: tr!(P, "document.collaborate.remote_change"),
                    set,
                });
            }
            self.snapshot = None;
            applied.changed += cleared.len();
        }
        Ok(applied)
    }

    fn collaborate_uncaptured(&self) -> bool {
        let Some(collaborate) = self.collaborate.as_ref() else {
            return false;
        };
        let differences = self.arena.differences(&collaborate.share);
        let scope = Scope::of(&self.arena, self.root, &collaborate.ids);
        let old_scope = Scope::of(&collaborate.share, self.root, &collaborate.ids);
        differences
            .written
            .iter()
            .chain(&differences.only_here)
            .any(|id| scope.kept(&self.arena, *id))
            || differences
                .only_there
                .iter()
                .any(|id| old_scope.kept(&collaborate.share, *id))
    }

    pub fn collaborate_restore(
        &mut self,
        target: &State,
        ids: impl IntoIterator<Item = RecordId>,
        blobs: &dyn BlobSource,
        texts: &dyn Fn(RecordId) -> Option<String>,
        label: &str,
    ) -> Result<usize> {
        let Some(collaborate) = self.collaborate.as_ref() else {
            return Ok(0);
        };
        let map = Arc::clone(&collaborate.ids);
        let root = self.root;
        let targets: BTreeMap<RecordId, Option<Record>> = ids
            .into_iter()
            .filter(|uid| !target.contains(*uid) || map.holds(target, *uid))
            .map(|uid| (uid, target.record(uid).map(|record| (**record).clone())))
            .collect();
        if targets.is_empty() {
            return Ok(0);
        }
        self.edit_internal(label.to_owned(), None, |arena| {
            let scope = Scope::of(arena, root, &map);
            make_match(
                arena,
                &scope,
                &targets,
                &|uid| target.ancestors(uid).len(),
                blobs,
                texts,
            )
        })
    }

    pub fn collaborate_holds(&self, view: &State, id: RecordId) -> bool {
        self.collaborate
            .as_ref()
            .is_some_and(|collaborate| collaborate.ids.holds(view, id))
    }

    pub fn collaborate_apply_all(
        &mut self,
        view: &State,
        blobs: &dyn BlobSource,
    ) -> Result<Applied> {
        let Some(collaborate) = self.collaborate.as_mut() else {
            return Ok(Applied::default());
        };
        if self.preview.is_some() {
            collaborate.deferred_all = true;
            return Ok(Applied {
                deferred: true,
                ..Applied::default()
            });
        }
        use rayon::prelude::*;
        let ids = Arc::clone(&collaborate.ids);
        let scope = Scope::of(&self.arena, self.root, &ids);
        let arena = &self.arena;
        let records: Vec<&Arc<Record>> = view.records().collect();
        let differing: Vec<Record> = records
            .par_iter()
            .filter(|record| ids.holds(view, record.id))
            .filter_map(|record| {
                let same = arena
                    .find_by_unique_id(ids.arena(record.id))
                    .filter(|here| script_source(arena, *here).is_none())
                    .and_then(|here| {
                        let mut hash = |_: BlobKind, bytes: &Arc<[u8]>| BlobHash::of(bytes);
                        record_of(arena, &scope, here, &mut hash).ok().flatten()
                    })
                    .is_some_and(|now| now == ***record);
                (!same).then(|| (***record).clone())
            })
            .collect();
        let mut targets: BTreeMap<RecordId, Option<Record>> = differing
            .into_iter()
            .map(|record| (record.id, Some(record)))
            .collect();
        let strays: Vec<InstanceId> = arena.iter().map(|node| node.id).collect();
        let gone: Vec<(RecordId, bool)> = strays
            .par_iter()
            .filter(|id| scope.kept(arena, **id))
            .filter_map(|id| match arena.unique_id(*id) {
                Some(uid) => {
                    let rid = ids.record(uid);
                    let held = view.record(rid).is_some() && ids.holds(view, rid);
                    (!held).then_some((rid, false))
                }
                None if !arena.get(*id).is_some_and(|node| {
                    node.parent == Some(self.root) && is_service(node.class)
                }) =>
                {
                    Some((*id, true))
                }
                None => None,
            })
            .collect();
        for (key, unnamed) in gone {
            let rid = if unnamed {
                self.arena.ensure_unique_id(key).unwrap_or_default()
            } else {
                key
            };
            targets.insert(rid, None);
        }
        let changed = self.collaborate_make_match(
            &targets,
            &|uid| view.ancestors(uid).len(),
            blobs,
            &view_text(view),
        )?;
        if let Some(collaborate) = self.collaborate.as_mut() {
            collaborate.deferred.clear();
            collaborate.deferred_all = false;
        }
        Ok(Applied {
            changed,
            all: true,
            ..Applied::default()
        })
    }

    fn collaborate_make_match(
        &mut self,
        targets: &BTreeMap<RecordId, Option<Record>>,
        order: &dyn Fn(RecordId) -> usize,
        blobs: &dyn BlobSource,
        texts: &dyn Fn(RecordId) -> Option<String>,
    ) -> Result<usize> {
        if targets.is_empty() {
            return Ok(0);
        }
        let Some(collaborate) = self.collaborate.as_ref() else {
            return Ok(0);
        };
        let scope = Scope::of(&self.arena, self.root, &collaborate.ids);
        self.arena.drain_events();
        let first_new = self.arena.next_id();
        let changed = make_match(&mut self.arena, &scope, targets, order, blobs, texts)?;
        self.sync_ground();
        if self.core_installed {
            core_scripts::sync_overlay(&mut self.arena, self.root);
        }
        let events = self.arena.drain_events();
        let mut set = changes::ChangeSet::from_events(&self.arena, &events, first_new);
        self.settle_changes(&mut set, BTreeSet::new());
        self.revision += 1;
        self.change_log.push(changes::ChangeRecord {
            revision: self.revision,
            kind: changes::ChangeKind::Remote,
            label: tr!(P, "document.collaborate.remote_change"),
            set,
        });
        self.snapshot = None;
        if let Some(last) = self.history.last_mut() {
            last.coalesce_key = None;
        }
        self.prune_selection();
        if let Some(collaborate) = self.collaborate.as_mut() {
            self.arena.flush_poses();
            let old = std::mem::replace(&mut collaborate.share, self.arena.share());
            rayon::spawn(move || drop(old));
            collaborate.mark = self.arena.mutation_mark();
        }
        Ok(changed)
    }

    pub(super) fn collaborate_step(&mut self, index: usize, undo: bool) -> Result<Option<usize>> {
        let Some(collaborate) = self.collaborate.as_mut() else {
            return Ok(None);
        };
        collaborate.skipped = 0;
        let record_ids = Arc::clone(&collaborate.ids);
        let entry = &self.history[index];
        let (HistoryState::Document(before), HistoryState::Document(after)) =
            (&entry.before, &entry.after)
        else {
            return Ok(None);
        };
        let (from, to) = if undo {
            (Arc::clone(&after.arena), Arc::clone(&before.arena))
        } else {
            (Arc::clone(&before.arena), Arc::clone(&after.arena))
        };
        let mut ids: BTreeSet<InstanceId> = BTreeSet::new();
        if entry.changes.everything {
            ids.extend(from.iter().map(|node| node.id));
            ids.extend(to.iter().map(|node| node.id));
        } else {
            let differences = from.differences(&to);
            ids.extend(differences.written);
            ids.extend(differences.only_here);
            ids.extend(differences.only_there);
            ids.extend(entry.changes.added.keys());
            ids.extend(entry.changes.removed.keys());
            ids.extend(entry.changes.changed.keys());
            ids.extend(entry.subjects.iter().copied());
        }
        let scope = Scope::of(&self.arena, self.root, &record_ids);
        let from_scope = Scope::of(&from, self.root, &record_ids);
        let to_scope = Scope::of(&to, self.root, &record_ids);
        let mut store = MemoryBlobs::default();
        let mut targets: BTreeMap<RecordId, Option<Record>> = BTreeMap::new();
        let mut skipped = 0;
        let mut sources: Vec<(InstanceId, String)> = Vec::new();
        let mut made_sources: BTreeMap<RecordId, String> = BTreeMap::new();
        for id in ids {
            let Some(uid) = from.unique_id(id).or_else(|| to.unique_id(id)) else {
                continue;
            };
            if let Some(here) = self.arena.find_by_unique_id(uid)
                && let (Some(was), Some(goes), Some(is)) = (
                    script_source(&from, id),
                    script_source(&to, id),
                    script_source(&self.arena, here),
                )
                && was != goes
            {
                if is == was {
                    sources.push((here, goes.to_owned()));
                } else {
                    skipped += 1;
                }
            }
            let left = record_of(&from, &from_scope, id, &mut remembering(&mut store))?;
            let wanted = record_of(&to, &to_scope, id, &mut remembering(&mut store))?;
            let now = match self.arena.find_by_unique_id(uid) {
                Some(here) => record_of(&self.arena, &scope, here, &mut remembering(&mut store))?,
                None => None,
            };
            match (left, wanted, now) {
                (None, None, _) => {}
                (Some(left), None, Some(_)) => {
                    let here = self.arena.find_by_unique_id(uid);
                    let held_now: BTreeSet<u64> = here
                        .map(|here| self.arena.children(here))
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|child| self.arena.unique_id(child))
                        .collect();
                    let held_then: BTreeSet<u64> = from
                        .children(id)
                        .into_iter()
                        .filter_map(|child| from.unique_id(child))
                        .collect();
                    if held_now.is_subset(&held_then) {
                        targets.insert(left.id, None);
                    } else {
                        skipped += 1;
                    }
                }
                (Some(_), None, None) => {}
                (None, Some(wanted), None) => {
                    if let Some(source) = script_source(&to, id) {
                        made_sources.insert(wanted.id, source.to_owned());
                    }
                    targets.insert(wanted.id, Some(wanted));
                }
                (None, Some(_), Some(_)) => skipped += 1,
                (Some(left), Some(wanted), None) => {
                    if left != wanted {
                        skipped += 1;
                    }
                }
                (Some(left), Some(wanted), Some(now)) => {
                    if left.class != wanted.class {
                        if now == left {
                            if let Some(source) = script_source(&to, id) {
                                made_sources.insert(wanted.id, source.to_owned());
                            }
                            targets.insert(wanted.id, Some(wanted));
                        } else {
                            skipped += 1;
                        }
                        continue;
                    }
                    let mut target = now.clone();
                    if left.parent != wanted.parent {
                        if now.parent == left.parent {
                            target.parent = wanted.parent;
                        } else {
                            skipped += 1;
                        }
                    }
                    let fields: BTreeSet<&Field> =
                        left.fields.keys().chain(wanted.fields.keys()).collect();
                    for field in fields {
                        let (was, goes) = (left.fields.get(field), wanted.fields.get(field));
                        if was == goes {
                            continue;
                        }
                        if now.fields.get(field) != was {
                            skipped += 1;
                            continue;
                        }
                        match goes {
                            Some(value) => target.fields.insert(field.clone(), value.clone()),
                            None => target.fields.remove(field),
                        };
                    }
                    if target != now {
                        targets.insert(target.id, Some(target));
                    }
                }
            }
        }
        let to_for_order = Arc::clone(&to);
        let order = move |uid: RecordId| {
            to_for_order
                .find_by_unique_id(record_ids.arena(uid))
                .map_or(0, |id| depth(&to_for_order, id))
        };
        let made_source = |record: RecordId| made_sources.get(&record).cloned();
        self.collaborate_make_match_quietly(&targets, &order, &store, &made_source)?;
        if !sources.is_empty() {
            for (here, source) in sources {
                if let Some(node) = self.arena.get_mut(here)
                    && let InstanceComponent::Script(script) = &mut node.component
                {
                    script.source = source;
                    self.arena.notify_changed(here, "Source");
                }
            }
            self.arena.drain_events();
            self.snapshot = None;
            self.revision += 1;
        }
        if let Some(collaborate) = self.collaborate.as_mut() {
            collaborate.skipped = skipped;
        }
        Ok(Some(skipped))
    }

    fn collaborate_make_match_quietly(
        &mut self,
        targets: &BTreeMap<RecordId, Option<Record>>,
        order: &dyn Fn(RecordId) -> usize,
        blobs: &dyn BlobSource,
        texts: &dyn Fn(RecordId) -> Option<String>,
    ) -> Result<()> {
        if targets.is_empty() {
            return Ok(());
        }
        let Some(collaborate) = self.collaborate.as_ref() else {
            return Ok(());
        };
        let scope = Scope::of(&self.arena, self.root, &collaborate.ids);
        make_match(&mut self.arena, &scope, targets, order, blobs, texts)?;
        self.sync_ground();
        if self.core_installed {
            core_scripts::sync_overlay(&mut self.arena, self.root);
        }
        self.arena.drain_events();
        self.snapshot = None;
        self.revision += 1;
        Ok(())
    }
}

#[cfg(test)]
#[path = "collaborate_tests.rs"]
mod tests;
