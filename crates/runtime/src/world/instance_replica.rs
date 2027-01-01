use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use asterune_game_protocol::{InstanceUpdate, PlayerId};

use crate::instance::{
    BuildIdHasher, ClassId, InstanceArena, InstanceComponent, InstanceId, InstanceNode,
};
use crate::place::{Record, record_for};
use crate::reflection::{ReflectionRegistry, Variant};
use crate::serialize::props;
use crate::serialize::props::{PropMap, PropVal, live_props};
use crate::world::World;
use crate::{place, reflection, serialize};

type IdMap<V> = HashMap<InstanceId, V, BuildIdHasher>;
type IdSet = HashSet<InstanceId, BuildIdHasher>;

pub const METADATA: &str = "@metadata";

const SERVICES: &[ClassId] = &[
    ClassId::World,
    ClassId::Shared,
    ClassId::Client,
    ClassId::Audio,
    ClassId::Materials,
    ClassId::Chat,
    ClassId::Settings,
    ClassId::Physics,
];

pub fn replicates_to_clients(class: ClassId) -> bool {
    SERVICES.contains(&class)
}

const RECORDS_PER_BATCH: usize = 256;

const BODY_MOTION: &[&str] = &[
    "Transform",
    "LocalTransform",
    "RigidBody.LinearVelocity",
    "RigidBody.AngularVelocity",
];

fn is_body(node: &InstanceNode) -> bool {
    matches!(&node.component, InstanceComponent::Object(object) if object.body.is_some())
}

struct Scope {
    world_root: InstanceId,
}

impl Scope {
    fn of(world: &World) -> Self {
        Self {
            world_root: world.world_root_id(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
    Whole,
    Placed,
    Patched,
    Passed,
    Out,
}

fn in_services(world: &World, id: InstanceId) -> bool {
    let arena = world.instances();
    let root = world.data_model.root;
    let mut at = id;
    while let Some(parent) = arena.get(at).and_then(|node| node.parent) {
        if parent == root {
            return arena
                .get(at)
                .is_some_and(|node| SERVICES.contains(&node.class));
        }
        at = parent;
    }
    false
}

fn is_container(class: ClassId) -> bool {
    class == ClassId::Folder
}

fn role(world: &World, scope: &Scope, node: &InstanceNode, chain: bool) -> Role {
    let id = node.id;
    match node.class {
        ClassId::Terrain | ClassId::Players => return Role::Out,
        ClassId::Camera if node.parent == Some(scope.world_root) => return Role::Out,
        ClassId::RemoteEvent | ClassId::RemoteFunction => return Role::Patched,
        _ => {}
    }
    match &node.component {
        InstanceComponent::Script(_)
            if node.class == ClassId::Script
                && !crate::side::reaches_clients(world.instances(), id) =>
        {
            return Role::Out;
        }
        InstanceComponent::Light(_) => return Role::Placed,
        InstanceComponent::MaterialVariant(_)
            if node
                .parent
                .and_then(|parent| world.node(parent))
                .is_some_and(|parent| parent.class == ClassId::Materials) =>
        {
            return Role::Placed;
        }
        _ => {}
    }
    if chain && is_container(node.class) {
        return Role::Passed;
    }
    Role::Whole
}

#[derive(Clone)]
struct Held {
    class: ClassId,
    parent: Option<InstanceId>,
    revision: u64,
    props: Option<Arc<PropMap>>,
    metadata: Option<u64>,
    role: Role,
    seen: u64,
}

fn same_prop(a: &PropVal, b: &PropVal) -> bool {
    let floats = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
    a == b
        || match (a, b) {
            (PropVal::Float(a), PropVal::Float(b)) => a.to_bits() == b.to_bits(),
            (PropVal::Double(a), PropVal::Double(b)) => a.to_bits() == b.to_bits(),
            (PropVal::Color(a), PropVal::Color(b)) | (PropVal::Vector3(a), PropVal::Vector3(b)) => {
                floats(a, b)
            }
            (PropVal::Vector2(a), PropVal::Vector2(b)) => floats(a, b),
            (PropVal::UDim2 { x: ax, y: ay }, PropVal::UDim2 { x: bx, y: by }) => {
                ax.1 == bx.1 && ay.1 == by.1 && floats(&[ax.0, ay.0], &[bx.0, by.0])
            }
            (
                PropVal::Transform {
                    position: ap,
                    rotation: ar,
                },
                PropVal::Transform {
                    position: bp,
                    rotation: br,
                },
            ) => floats(ap, bp) && floats(ar, br),
            (PropVal::PhysicalProperties(Some(a)), PropVal::PhysicalProperties(Some(b))) => {
                floats(a, b)
            }
            _ => false,
        }
}

fn changed_props(was: &PropMap, now: &PropMap) -> Vec<String> {
    let mut names: Vec<String> = now
        .iter()
        .filter(|(name, value)| was.get(*name).is_none_or(|old| !same_prop(old, value)))
        .map(|(name, _)| (*name).to_owned())
        .collect();
    names.extend(
        was.keys()
            .filter(|name| !now.contains_key(*name))
            .map(|name| (*name).to_owned()),
    );
    names
}

fn metadata_of(arena: &InstanceArena, id: InstanceId) -> u64 {
    let Some(node) = arena.get(id) else {
        return 0;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut tags: Vec<&String> = node.tags.iter().collect();
    tags.sort();
    tags.hash(&mut hasher);
    format!("{:?}", node.attributes).hash(&mut hasher);
    hasher.finish()
}

fn wire_record(arena: &InstanceArena, id: InstanceId) -> Option<Record> {
    let node = arena.get(id)?;
    Some(Record {
        parent: None,
        archivable: true,
        locked: false,
        scene: None,
        components: Default::default(),
        ..record_for(node)
    })
}

pub struct InstanceBatch {
    pub updates: Vec<InstanceUpdate>,
    pub records: Vec<InstanceId>,
    pub bytes: Vec<u8>,
    pub local_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Default)]
struct View {
    hidden: IdSet,
}

#[derive(Debug, Default)]
pub struct InstancePublisher {
    content: IdSet,
    loaded_services: HashMap<ClassId, Arc<PropMap>>,
    loaded: IdMap<Held>,
    known: IdMap<Held>,
    order: Vec<InstanceId>,
    pass: u64,
    walked_at: Option<(u64, u64)>,
    views: HashMap<PlayerId, View>,
    local_clients: bool,
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Held")
            .field("class", &self.class)
            .field("parent", &self.parent)
            .finish_non_exhaustive()
    }
}

impl InstancePublisher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_content(&mut self, place: &[u8], ids: &[InstanceId]) {
        match serialize::load_astx_numbered(place, ids) {
            Ok(arena) => self.set_content_arena(&arena, ids),
            Err(_) => self.set_content_arena(&InstanceArena::default(), ids),
        }
    }

    pub fn set_content_arena(&mut self, arena: &InstanceArena, ids: &[InstanceId]) {
        let local_clients = self.local_clients;
        *self = Self::default();
        self.local_clients = local_clients;
        self.walked_at = None;
        self.content = ids.iter().copied().collect();
        let root = arena
            .iter()
            .find(|node| node.parent.is_none())
            .map(|node| node.id);
        for node in arena.iter() {
            if node.parent.is_none() {
                continue;
            }
            let mut service = node.id;
            while let Some(parent) = arena.get(service).and_then(|node| node.parent)
                && Some(parent) != root
            {
                service = parent;
            }
            if !arena
                .get(service)
                .is_some_and(|node| SERVICES.contains(&node.class))
            {
                continue;
            }
            let record = record_for(node);
            if node.parent == root {
                self.loaded_services
                    .insert(node.class, Arc::new(live_props(&record)));
                continue;
            }
            let props = live_props(&record);
            self.loaded.insert(
                node.id,
                Held {
                    class: node.class,
                    parent: node.parent,
                    revision: u64::MAX,
                    props: Some(Arc::new(props)),
                    metadata: None,
                    role: Role::Whole,
                    seen: 0,
                },
            );
        }
        self.known = self.loaded.clone();
    }

    pub fn forget_player(&mut self, player: PlayerId) {
        self.views.remove(&player);
    }

    pub fn set_local_clients(&mut self, any: bool) {
        self.local_clients = any;
    }

    pub fn pass(
        &mut self,
        world: &World,
        players: &[PlayerId],
    ) -> Vec<(PlayerId, Vec<InstanceBatch>)> {
        let arena = world.instances();
        let stamp = (arena.authored_revision(), arena.topology_revision());
        let updates = if self.walked_at == Some(stamp) {
            Vec::new()
        } else {
            self.walked_at = Some(stamp);
            self.walk(world)
        };
        self.send(world, players, updates)
    }

    fn walk(&mut self, world: &World) -> Vec<InstanceUpdate> {
        let arena = world.instances();
        let scope = Scope::of(world);
        let mut updates: Vec<InstanceUpdate> = Vec::new();
        let mut order = Vec::with_capacity(self.order.len());
        self.pass += 1;
        let pass = self.pass;

        let services: Vec<InstanceId> = arena
            .children(world.data_model.root)
            .into_iter()
            .filter(|id| {
                arena
                    .get(*id)
                    .is_some_and(|node| SERVICES.contains(&node.class))
            })
            .collect();
        for service in services {
            let Some(node) = arena.get(service) else {
                continue;
            };
            let held = self.service_held(arena, service);
            if let Some(held) = held {
                let props = Arc::new(live_props(&record_for(node)));
                let names = held
                    .props
                    .as_deref()
                    .map(|was| changed_props(was, &props))
                    .unwrap_or_default();
                if !names.is_empty() {
                    updates.push(InstanceUpdate::Change {
                        id: service,
                        properties: names,
                    });
                }
                self.known.insert(
                    service,
                    Held {
                        props: Some(props),
                        revision: node.mutation_revision(),
                        ..held
                    },
                );
            }
            order.push(service);
            if let Some(held) = self.known.get_mut(&service) {
                held.seen = pass;
            }
            let mut stack: Vec<(InstanceId, bool)> = node
                .children
                .iter()
                .rev()
                .map(|child| (*child, service == scope.world_root))
                .collect();
            while let Some((id, chain)) = stack.pop() {
                let Some(node) = arena.get(id) else {
                    continue;
                };
                let role = role(world, &scope, node, chain);
                if role == Role::Out {
                    continue;
                }
                if role != Role::Passed {
                    self.publish(world, node, role, &mut updates);
                    order.push(id);
                    if let Some(held) = self.known.get_mut(&id) {
                        held.seen = pass;
                    }
                }
                let chain = chain
                    && (is_container(node.class)
                        || matches!(node.component, InstanceComponent::Object(_)));
                stack.extend(node.children.iter().rev().map(|child| (*child, chain)));
            }
        }

        let mut gone: Vec<InstanceId> = self
            .known
            .iter()
            .filter(|(_, held)| held.seen != pass)
            .map(|(id, _)| *id)
            .collect();
        gone.sort_unstable();
        for id in gone {
            self.known.remove(&id);
            if arena.get(id).is_none() {
                updates.push(InstanceUpdate::Destroy { id });
            } else if !in_services(world, id) {
                updates.push(InstanceUpdate::Parent { id, parent: None });
            }
        }
        self.order = order;
        updates
    }

    fn send(
        &mut self,
        world: &World,
        players: &[PlayerId],
        updates: Vec<InstanceUpdate>,
    ) -> Vec<(PlayerId, Vec<InstanceBatch>)> {
        let arena = world.instances();
        let audiences = !world.replication_rules().audiences.is_empty()
            || self.views.values().any(|view| !view.hidden.is_empty());
        let mut out = Vec::new();
        let mut shared: Option<Vec<InstanceBatch>> = None;
        for &player in players {
            let joining = !self.views.contains_key(&player);
            let mine = if joining {
                self.catch_up(world)
            } else {
                updates.clone()
            };
            let view = self.views.entry(player).or_default();
            let mine = if audiences {
                filter_audience(world, player, view, mine, &self.known, &self.order)
            } else {
                mine
            };
            if mine.is_empty() {
                continue;
            }
            let batches = if joining || audiences {
                encode(arena, mine, self.local_clients)
            } else {
                shared
                    .get_or_insert_with(|| encode(arena, mine, self.local_clients))
                    .iter()
                    .map(InstanceBatch::copy)
                    .collect()
            };
            out.push((player, batches));
        }
        out
    }

    fn service_held(&self, arena: &InstanceArena, id: InstanceId) -> Option<Held> {
        if let Some(held) = self.known.get(&id) {
            return Some(held.clone());
        }
        let class = arena.get(id)?.class;
        Some(Held {
            class,
            parent: None,
            revision: u64::MAX,
            props: Some(self.loaded_service(arena.get(id)?)),
            metadata: None,
            role: Role::Whole,
            seen: 0,
        })
    }

    fn loaded_service(&self, service: &InstanceNode) -> Arc<PropMap> {
        if let Some(props) = self.loaded_services.get(&service.class) {
            return props.clone();
        }
        let mut arena = InstanceArena::default();
        let id = arena.allocate(
            service.class,
            service.name.clone(),
            crate::datamodel::default_service_component(service.class),
        );
        let fresh = arena.get(id).map(|node| live_props(&record_for(node)));
        Arc::new(fresh.unwrap_or_default())
    }

    fn publish(
        &mut self,
        world: &World,
        node: &InstanceNode,
        role: Role,
        updates: &mut Vec<InstanceUpdate>,
    ) {
        let arena = world.instances();
        let id = node.id;
        let revision = node.mutation_revision();
        let parent = node.parent;
        if role == Role::Placed
            && let Some(held) = self.known.get(&id)
            && held.class == node.class
            && held.parent == parent
            && held.role == role
        {
            return;
        }
        let held = self
            .known
            .get(&id)
            .filter(|held| held.class == node.class)
            .cloned();
        if role == Role::Placed {
            let fresh = held.is_none();
            let was_parent = match &held {
                Some(held) => held.parent,
                None if self.content.contains(&id) => {
                    self.loaded.get(&id).and_then(|held| held.parent)
                }
                None => None,
            };
            if parent != was_parent || (fresh && !self.content.contains(&id)) {
                updates.push(InstanceUpdate::Parent { id, parent });
            }
            self.known.insert(
                id,
                Held {
                    class: node.class,
                    parent,
                    revision,
                    props: None,
                    metadata: None,
                    role,
                    seen: self.pass,
                },
            );
            return;
        }
        let content = self.content.contains(&id);
        if let Some(held) = &held
            && held.revision == revision
            && held.props.is_some()
        {
            if held.parent != parent {
                updates.push(InstanceUpdate::Parent { id, parent });
                self.known.get_mut(&id).expect("held").parent = parent;
            }
            return;
        }
        let metadata = (!content).then(|| metadata_of(arena, id));
        let Some(held) = held else {
            if role != Role::Patched {
                updates.push(InstanceUpdate::Create { id, parent });
            }
            self.known.insert(
                id,
                Held {
                    class: node.class,
                    parent,
                    revision,
                    props: Some(Arc::new(live_props(&record_for(node)))),
                    metadata,
                    role,
                    seen: self.pass,
                },
            );
            return;
        };
        if held.parent != parent {
            updates.push(InstanceUpdate::Parent { id, parent });
        }
        let props = Arc::new(live_props(&record_for(node)));
        let mut names = held
            .props
            .as_deref()
            .map(|was| changed_props(was, &props))
            .unwrap_or_default();
        let had_body = held
            .props
            .as_deref()
            .is_some_and(|was| was.keys().any(|name| name.starts_with("RigidBody.")));
        let in_world =
            matches!(&node.component, InstanceComponent::Object(object) if object.in_world);
        if is_body(node) && had_body && in_world {
            names.retain(|name| !BODY_MOTION.contains(&name.as_str()));
        }
        if metadata.is_some() && held.metadata != metadata {
            names.push(METADATA.to_owned());
        }
        if !names.is_empty() {
            updates.push(InstanceUpdate::Change {
                id,
                properties: names,
            });
        }
        self.known.insert(
            id,
            Held {
                class: node.class,
                parent,
                revision,
                props: Some(props),
                metadata,
                role,
                seen: self.pass,
            },
        );
    }

    fn catch_up(&self, world: &World) -> Vec<InstanceUpdate> {
        let arena = world.instances();
        let root = world.data_model.root;
        let mut updates = Vec::new();
        for &id in &self.order {
            let Some(now) = self.known.get(&id) else {
                continue;
            };
            if let Some(service) = arena.get(id).filter(|node| node.parent == Some(root)) {
                if let Some(props) = &now.props {
                    let names = changed_props(&self.loaded_service(service), props);
                    if !names.is_empty() {
                        updates.push(InstanceUpdate::Change {
                            id,
                            properties: names,
                        });
                    }
                }
                continue;
            }
            let was = self.loaded.get(&id).filter(|held| held.class == now.class);
            match (was, &now.props) {
                (Some(was), Some(props)) => {
                    if was.parent != now.parent {
                        updates.push(InstanceUpdate::Parent {
                            id,
                            parent: now.parent,
                        });
                    }
                    let mut names = was
                        .props
                        .as_deref()
                        .map(|was| changed_props(was, props))
                        .unwrap_or_default();
                    if now.metadata.is_some() {
                        names.push(METADATA.to_owned());
                    }
                    if !names.is_empty() {
                        updates.push(InstanceUpdate::Change {
                            id,
                            properties: names,
                        });
                    }
                }
                (Some(was), None) => {
                    if was.parent != now.parent {
                        updates.push(InstanceUpdate::Parent {
                            id,
                            parent: now.parent,
                        });
                    }
                }
                (None, Some(_)) if now.role == Role::Patched => {}
                (None, Some(_)) => updates.push(InstanceUpdate::Create {
                    id,
                    parent: now.parent,
                }),
                (None, None) => {
                    updates.push(InstanceUpdate::Parent {
                        id,
                        parent: now.parent,
                    });
                }
            }
        }
        let mut ended: Vec<InstanceId> = self
            .loaded
            .keys()
            .copied()
            .filter(|id| !self.known.contains_key(id))
            .filter(|id| arena.get(*id).is_none() || !in_services(world, *id))
            .collect();
        ended.sort_unstable();
        for id in ended {
            if arena.get(id).is_none() {
                updates.push(InstanceUpdate::Destroy { id });
            } else {
                updates.push(InstanceUpdate::Parent { id, parent: None });
            }
        }
        updates
    }
}

impl InstanceBatch {
    fn copy(&self) -> Self {
        Self {
            updates: self.updates.clone(),
            records: self.records.clone(),
            bytes: self.bytes.clone(),
            local_bytes: self.local_bytes.clone(),
        }
    }
}

fn update_id(update: &InstanceUpdate) -> InstanceId {
    match update {
        InstanceUpdate::Create { id, .. }
        | InstanceUpdate::Change { id, .. }
        | InstanceUpdate::Parent { id, .. }
        | InstanceUpdate::Destroy { id } => *id,
    }
}

fn filter_audience(
    world: &World,
    player: PlayerId,
    view: &mut View,
    updates: Vec<InstanceUpdate>,
    known: &IdMap<Held>,
    order: &[InstanceId],
) -> Vec<InstanceUpdate> {
    let creating: IdSet = updates
        .iter()
        .filter_map(|update| match update {
            InstanceUpdate::Create { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let mut kept = Vec::with_capacity(updates.len());
    let mut shown = IdSet::default();
    for &id in order {
        let Some(held) = known.get(&id) else {
            continue;
        };
        let admitted = world.audience_admits(id, player);
        let hidden = view.hidden.contains(&id);
        if !admitted && !hidden {
            view.hidden.insert(id);
            if !creating.contains(&id) {
                kept.push(InstanceUpdate::Parent { id, parent: None });
            }
        } else if admitted && hidden {
            view.hidden.remove(&id);
            shown.insert(id);
            kept.push(if held.props.is_some() {
                InstanceUpdate::Create {
                    id,
                    parent: held.parent,
                }
            } else {
                InstanceUpdate::Parent {
                    id,
                    parent: held.parent,
                }
            });
        }
    }
    for update in updates {
        let id = update_id(&update);
        if matches!(update, InstanceUpdate::Destroy { .. }) {
            view.hidden.remove(&id);
        } else if view.hidden.contains(&id) || shown.contains(&id) {
            continue;
        }
        kept.push(update);
    }
    kept
}

fn encode(arena: &InstanceArena, updates: Vec<InstanceUpdate>, local: bool) -> Vec<InstanceBatch> {
    let mut batches = Vec::new();
    let mut current: Vec<InstanceUpdate> = Vec::new();
    let mut records: Vec<InstanceId> = Vec::new();
    let mut flush = |current: &mut Vec<InstanceUpdate>, records: &mut Vec<InstanceId>| {
        if current.is_empty() {
            return;
        }
        let mut local_bytes = None;
        let bytes = if records.is_empty() {
            Vec::new()
        } else {
            let wire: Vec<Record> = records
                .iter()
                .filter_map(|id| wire_record(arena, *id))
                .collect();
            if local
                && let Ok((bytes, _)) = serialize::save_astx_records_open_local(
                    records
                        .iter()
                        .filter_map(|id| wire_record(arena, *id))
                        .collect(),
                )
            {
                local_bytes = Some(bytes);
            }
            match serialize::save_astx_records_open(wire) {
                Ok((bytes, outside)) => {
                    records.extend(outside);
                    bytes
                }
                Err(_) => Vec::new(),
            }
        };
        batches.push(InstanceBatch {
            updates: std::mem::take(current),
            records: std::mem::take(records),
            bytes,
            local_bytes,
        });
    };
    for update in updates {
        if let InstanceUpdate::Create { id, .. } | InstanceUpdate::Change { id, .. } = &update
            && !records.contains(id)
        {
            if arena.get(*id).is_none() {
                continue;
            }
            records.push(*id);
        }
        current.push(update);
        if records.len() >= RECORDS_PER_BATCH {
            flush(&mut current, &mut records);
        }
    }
    flush(&mut current, &mut records);
    batches
}

#[derive(Debug, Default)]
pub(crate) struct InstanceMirror {
    pending: Vec<(InstanceId, InstanceId)>,
    patches: Vec<(InstanceNode, Vec<String>)>,
}

impl World {
    pub fn apply_instance_updates(
        &mut self,
        updates: Vec<InstanceUpdate>,
        records: &[InstanceId],
        bytes: &[u8],
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let tree = if records.is_empty() {
            None
        } else {
            match serialize::load_astx_numbered(bytes, records) {
                Ok(tree) => Some(tree),
                Err(error) => {
                    problems.push(format!("invalid instance batch from server: {error}"));
                    None
                }
            }
        };
        for update in updates {
            if let Some(id) = self.engine_interface_target(&update) {
                problems.push(format!(
                    "refused a server's change to the engine's interface (instance {id})"
                ));
                continue;
            }
            match update {
                InstanceUpdate::Create { id, parent } => {
                    let Some(incoming) = tree.as_ref().and_then(|tree| tree.get(id)) else {
                        continue;
                    };
                    if self.make_replicated(incoming) {
                        self.place_replicated(id, parent);
                    }
                }
                InstanceUpdate::Change { id, properties } => {
                    let Some(incoming) = tree.as_ref().and_then(|tree| tree.get(id)) else {
                        continue;
                    };
                    let id = self.service_here(incoming).unwrap_or(id);
                    self.patch_replicated(id, incoming, &properties);
                }
                InstanceUpdate::Parent { id, parent } => self.place_replicated(id, parent),
                InstanceUpdate::Destroy { id } => {
                    self.instance_mirror
                        .pending
                        .retain(|(child, _)| *child != id);
                    self.instance_mirror
                        .patches
                        .retain(|(waiting, _)| waiting.id != id);
                    if self.node(id).is_some() {
                        let _ = self.instances_mut().destroy(id);
                    }
                }
            }
        }
        self.settle_instance_parents();
        self.sync_collision_groups();
        problems
    }

    pub fn settle_instance_parents(&mut self) {
        if !self.instance_mirror.patches.is_empty() {
            let patches = std::mem::take(&mut self.instance_mirror.patches);
            for (incoming, names) in patches {
                self.patch_replicated(incoming.id, &incoming, &names);
            }
        }
        if self.instance_mirror.pending.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.instance_mirror.pending);
        for (id, parent) in pending {
            self.place_replicated(id, Some(parent));
        }
    }

    fn service_here(&self, incoming: &InstanceNode) -> Option<InstanceId> {
        if !SERVICES.contains(&incoming.class) {
            return None;
        }
        let root = self.data_model.root;
        self.instances()
            .find_first_child_of_class(root, incoming.class, false)
    }

    pub fn in_engine_interface(&self, id: InstanceId) -> bool {
        self.data_model
            .get_service(ClassId::EngineUI)
            .is_some_and(|root| id == root || self.instances().is_descendant_of(id, root))
    }

    fn engine_interface_target(&self, update: &InstanceUpdate) -> Option<InstanceId> {
        let (id, parent) = match update {
            InstanceUpdate::Create { id, parent } | InstanceUpdate::Parent { id, parent } => {
                (*id, *parent)
            }
            InstanceUpdate::Change { id, .. } | InstanceUpdate::Destroy { id } => (*id, None),
        };
        [Some(id), parent]
            .into_iter()
            .flatten()
            .find(|id| self.in_engine_interface(*id))
    }

    fn place_replicated(&mut self, id: InstanceId, parent: Option<InstanceId>) {
        if parent.is_some_and(|parent| self.in_engine_interface(parent)) {
            return;
        }
        let instances = &mut self.data_model.instances;
        self.instance_mirror
            .pending
            .retain(|(child, _)| *child != id);
        if instances.get(id).is_none() {
            if let Some(parent) = parent
                && instances.get_including_destroyed(id).is_none()
            {
                self.instance_mirror.pending.push((id, parent));
            }
            return;
        }
        match parent {
            Some(parent) if instances.get(parent).is_none() => {
                self.instance_mirror.pending.push((id, parent));
            }
            parent => {
                if instances.get(id).and_then(|node| node.parent) != parent {
                    let _ = instances.set_parent_keeping_local(id, parent);
                }
            }
        }
    }

    fn make_replicated(&mut self, incoming: &InstanceNode) -> bool {
        let id = incoming.id;
        let instances = self.instances_mut();
        match instances.get(id) {
            Some(existing) if existing.class != incoming.class => {
                if let Some(node) = instances.get_mut(id) {
                    node.class = incoming.class;
                    node.name.clone_from(&incoming.name);
                    node.component = incoming.component.clone();
                }
                instances.note_component_replaced(id);
            }
            Some(existing) => {
                let mine = record_for(existing);
                let record = record_for(incoming);
                let mut names: Vec<String> = live_props(&record)
                    .keys()
                    .map(|name| (*name).to_owned())
                    .collect();
                for name in live_props(&mine).keys() {
                    if !names.iter().any(|known| known == name) {
                        names.push((*name).to_owned());
                    }
                }
                self.patch_replicated(id, incoming, &names);
            }
            None if instances.get_including_destroyed(id).is_some() => return false,
            None => {
                if instances
                    .insert_with_id(
                        id,
                        incoming.class,
                        incoming.name.clone(),
                        incoming.component.clone(),
                    )
                    .is_err()
                {
                    return false;
                }
            }
        }
        self.sync_metadata(id, incoming);
        true
    }

    fn patch_replicated(&mut self, id: InstanceId, incoming: &InstanceNode, names: &[String]) {
        if self.in_engine_interface(id) {
            return;
        }
        let instances = self.instances_mut();
        let Some(node) = instances.get(id) else {
            if instances.get_including_destroyed(id).is_none() {
                if let Some((waiting, pending)) = self
                    .instance_mirror
                    .patches
                    .iter_mut()
                    .find(|(waiting, _)| waiting.id == id)
                {
                    *waiting = incoming.clone();
                    for name in names {
                        if !pending.contains(name) {
                            pending.push(name.clone());
                        }
                    }
                } else {
                    self.instance_mirror
                        .patches
                        .push((incoming.clone(), names.to_vec()));
                }
            }
            return;
        };
        if node.class != incoming.class {
            return;
        }
        let class = node.class;
        let theirs = live_props(&record_for(incoming));
        let record = record_for(node);
        let mut props = live_props(&record);
        let mut changed: Vec<&'static str> = Vec::new();
        let mut rebuild = false;
        for name in names {
            match name.as_str() {
                METADATA => {
                    self.sync_metadata(id, incoming);
                    continue;
                }
                "Name" => {
                    if self.node(id).is_some_and(|node| node.name != incoming.name) {
                        let _ = self.instances_mut().set_name(id, incoming.name.clone());
                    }
                    continue;
                }
                _ => {}
            }
            match theirs.get_key_value(name.as_str()) {
                Some((key, value)) => {
                    if props.get(key).is_none_or(|mine| !same_prop(mine, value)) {
                        props.insert(key, value.clone());
                        changed.push(key);
                        rebuild = true;
                    }
                }
                None => {
                    if let Some((key, _)) = props.remove_entry(name.as_str()) {
                        changed.push(key);
                        rebuild = true;
                    }
                }
            }
        }
        if !rebuild {
            return;
        }
        let instances = self.instances_mut();
        let rebuilt = Record {
            component: props::live_component(class, &props),
            ..record
        };
        let mut component = place::component_from_record(&rebuilt);
        if let Some(node) = instances.get(id) {
            reflection::carry_runtime_state(&node.component, &mut component);
        }
        match component {
            InstanceComponent::Object(object) => {
                if let Err(error) = instances.replace_object(id, object) {
                    tracing::warn!("a replicated Object {id} could not take its update: {error}");
                }
            }
            component => {
                let kinds = |instances: &crate::instance::InstanceArena| {
                    crate::instance::object::ComponentKind::ALL
                        .into_iter()
                        .filter(|kind| instances.has_builtin(id, *kind))
                        .collect::<Vec<_>>()
                };
                let before = kinds(instances);
                if let Some(node) = instances.get_mut(id) {
                    node.component = component;
                }
                if kinds(instances) != before {
                    instances.note_component_replaced(id);
                }
            }
        }
        let registry = ReflectionRegistry::standard();
        for name in changed {
            instances.notify_changed(id, name);
            if let Some(class) = registry.class(class.name()) {
                for member in &class.members {
                    if member.alias_for == Some(name) {
                        instances.notify_changed(id, member.name);
                    }
                }
            }
        }
    }

    fn sync_metadata(&mut self, id: InstanceId, incoming: &InstanceNode) {
        let instances = self.instances_mut();
        let (attributes, tags) = match instances.get(id) {
            Some(node) => (node.attributes.clone(), node.tags.clone()),
            None => return,
        };
        for name in attributes
            .keys()
            .filter(|name| !incoming.attributes.contains_key(*name))
        {
            let _ = instances.set_attribute(id, name, Variant::Nil);
        }
        for (name, value) in &incoming.attributes {
            if attributes.get(name) != Some(value) {
                let _ = instances.set_attribute(id, name, value.clone());
            }
        }
        for tag in tags.difference(&incoming.tags) {
            let _ = instances.remove_tag(id, tag);
        }
        for tag in incoming.tags.difference(&tags) {
            let _ = instances.add_tag(id, tag);
        }
    }
}

#[cfg(test)]
mod tests;
