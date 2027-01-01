mod mirror;
mod wire;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};

use asterune_game_protocol::{
    AttributesChange, CollectionEdit, ComponentChange, ComponentDeclaration, ComponentRemoval,
    ComponentValue, InstanceShape, PlayerId, ReplicaTarget, ReplicaUpdate, TagsChange,
};

use crate::instance::ecs::{ComponentKey, DefinitionMessage, FieldValue, Replicate};
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId, ecs};
use crate::reflection::{AttributeValue, Variant};
use crate::world::World;

pub use self::mirror::*;
pub use self::wire::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Audience {
    All,
    Owner,
    Group(u64),
}

type Groups = HashMap<u64, BTreeSet<PlayerId>>;

#[derive(Clone, Debug, PartialEq)]
struct Published {
    target: ReplicaTarget,
    owner: Option<PlayerId>,
    tags: Vec<String>,
    attributes: BTreeMap<String, String>,
    rows: BTreeMap<u16, Audience>,
    group: Option<u64>,
}

impl Published {
    fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.attributes.is_empty() && self.rows.is_empty()
    }

    fn sees(&self, audience: Audience, player: PlayerId, groups: &Groups) -> bool {
        match audience {
            Audience::All => true,
            Audience::Owner => self.owner == Some(player),
            Audience::Group(group) => groups
                .get(&group)
                .is_some_and(|players| players.contains(&player)),
        }
    }

    fn tag_audience(&self) -> Audience {
        self.group.map_or(Audience::All, Audience::Group)
    }
}

#[derive(Clone, Debug)]
struct Replicated {
    key: ComponentKey,
    index: u16,
    audience: Audience,
}

#[derive(Debug, Default)]
pub struct ReplicaOutput {
    pub all: ReplicaUpdate,
    pub only: BTreeMap<PlayerId, ReplicaUpdate>,
}

impl ReplicaOutput {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty() && self.only.values().all(ReplicaUpdate::is_empty)
    }

    pub fn for_player(&self, player: PlayerId) -> ReplicaUpdate {
        let Some(own) = self.only.get(&player) else {
            return self.all.clone();
        };
        let mut update = self.all.clone();
        update.declared.extend(own.declared.iter().cloned());
        update.removed.extend(own.removed.iter().copied());
        update.changed.extend(own.changed.iter().cloned());
        update.tags.extend(own.tags.iter().cloned());
        update.attributes.extend(own.attributes.iter().cloned());
        update
    }
}

#[derive(Debug, Default)]
pub struct ReplicaPublisher {
    store: Option<u64>,
    content: HashSet<InstanceId>,
    content_version: u64,
    table: Vec<(String, Vec<String>)>,
    index_of: HashMap<String, u16>,
    view: HashMap<InstanceId, Published>,
    carriers: HashSet<InstanceId>,
    signature: Option<u64>,
    joined: BTreeSet<PlayerId>,
    tree: PublishedTree,
    removal_tick: u64,
    redeclared: bool,
    named: HashMap<InstanceId, ReplicaTarget>,
    sent: std::sync::Mutex<HashMap<(InstanceId, u16, usize), FieldValue>>,
    groups: Groups,
}

#[derive(Debug, Default)]
struct PublishedTree {
    shapes: HashMap<InstanceId, (InstanceShape, u64)>,
    links: HashMap<InstanceId, InstanceId>,
}

fn is_container(class: ClassId) -> bool {
    class == ClassId::Folder
}

fn shape_of(arena: &InstanceArena, id: InstanceId) -> Option<InstanceShape> {
    let node = arena.get(id)?;
    Some(InstanceShape {
        id,
        class: node.class.name().to_owned(),
        name: node.name.clone(),
        parent: node.parent?,
    })
}

enum Place {
    Container(usize),
    Out,
}

fn place_of(world: &World, id: InstanceId) -> Place {
    let arena = world.instances();
    let world_root = world.world_root_id();
    let Some(node) = arena.get(id).filter(|node| !node.destroyed) else {
        return Place::Out;
    };
    let mut depth = 0;
    let mut at = node.parent;
    loop {
        match at {
            None => return Place::Out,
            Some(parent) if parent == world_root => break,
            Some(parent) => {
                let Some(above) = arena.get(parent).filter(|node| !node.destroyed) else {
                    return Place::Out;
                };
                if !is_container(above.class) && world.world_object(parent).is_none() {
                    return Place::Out;
                }
                depth += 1;
                at = above.parent;
            }
        }
    }
    if is_container(node.class) {
        Place::Container(depth)
    } else {
        Place::Out
    }
}

fn depth_below(world: &World, id: InstanceId) -> usize {
    let arena = world.instances();
    let world_root = world.world_root_id();
    let mut depth = 0;
    let mut at = arena.get(id).and_then(|node| node.parent);
    while let Some(parent) = at {
        if parent == world_root {
            break;
        }
        depth += 1;
        at = arena.get(parent).and_then(|node| node.parent);
    }
    depth
}

struct Players {
    instances: HashMap<InstanceId, PlayerId>,
    bodies: HashMap<InstanceId, PlayerId>,
}

impl Players {
    fn named(&self) -> HashMap<InstanceId, ReplicaTarget> {
        self.instances
            .iter()
            .map(|(id, player)| (*id, ReplicaTarget::Player(*player)))
            .collect()
    }

    fn of(world: &World) -> Self {
        Self {
            instances: world
                .data_model
                .player_instances()
                .map(|(player, id)| (id, player))
                .collect(),
            bodies: world
                .player_bodies()
                .into_iter()
                .map(|(player, body)| (body, player))
                .collect(),
        }
    }

    fn signature(&self, hasher: &mut impl Hasher) {
        let mut instances: Vec<_> = self.instances.iter().collect();
        instances.sort_unstable();
        instances.hash(hasher);
        let mut bodies: Vec<_> = self.bodies.iter().collect();
        bodies.sort_unstable();
        bodies.hash(hasher);
    }
}

fn is_live(arena: &InstanceArena, id: InstanceId) -> bool {
    arena.get(id).is_some_and(|node| !node.destroyed)
}

impl ReplicaPublisher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_content(&mut self, ids: &[InstanceId]) {
        self.content = ids.iter().copied().collect();
        self.content_version += 1;
    }

    pub fn reset(&mut self) {
        self.store = None;
        self.table.clear();
        self.index_of.clear();
        self.view.clear();
        self.carriers.clear();
        self.signature = None;
        self.tree = PublishedTree::default();
        self.removal_tick = 0;
        self.redeclared = false;
        self.sent_collections().clear();
    }

    fn sent_collections(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<(InstanceId, u16, usize), FieldValue>> {
        self.sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn leave(&mut self, player: PlayerId) {
        self.joined.remove(&player);
    }

    pub fn join(&mut self, world: &World, player: PlayerId) -> ReplicaUpdate {
        self.joined.insert(player);
        let mut update = ReplicaUpdate {
            declared: self
                .table
                .iter()
                .enumerate()
                .map(|(index, (name, fields))| ComponentDeclaration {
                    index: index as u16,
                    name: name.clone(),
                    fields: fields.clone(),
                })
                .collect(),
            instances: {
                let mut shapes: Vec<(usize, &InstanceShape)> = self
                    .tree
                    .shapes
                    .values()
                    .map(|(shape, _)| (depth_below(world, shape.id), shape))
                    .collect();
                shapes.sort_by_key(|(depth, shape)| (*depth, shape.id));
                shapes.into_iter().map(|(_, shape)| shape.clone()).collect()
            },
            parents: {
                let mut links: Vec<(InstanceId, InstanceId)> = self
                    .tree
                    .links
                    .iter()
                    .map(|(part, parent)| (*part, *parent))
                    .collect();
                links.sort_unstable();
                links
            },
            ..Default::default()
        };
        let arena = world.instances();
        let mut ids: Vec<&InstanceId> = self.view.keys().collect();
        ids.sort_unstable();
        for id in ids {
            let published = &self.view[id];
            if !is_live(arena, *id) {
                continue;
            }
            for (&index, &audience) in &published.rows {
                if !published.sees(audience, player, &self.groups) {
                    continue;
                }
                let Some(key) = arena.component_key(&self.table[index as usize].0) else {
                    continue;
                };
                if let Some(change) =
                    full_row(arena, &self.named, *id, key, published.target, index, None)
                {
                    update.changed.push(change);
                }
            }
            if !published.sees(published.tag_audience(), player, &self.groups) {
                continue;
            }
            let tags = arena.tags(*id);
            if !tags.is_empty() {
                update.tags.push(TagsChange {
                    target: published.target,
                    tags,
                });
            }
            let attributes = attributes_json(arena, *id);
            if !attributes.is_empty() {
                update.attributes.push(AttributesChange {
                    target: published.target,
                    attributes: attributes
                        .into_iter()
                        .map(|(name, value)| (name, Some(value)))
                        .collect(),
                });
            }
        }
        update
    }

    pub fn joined(&self) -> impl Iterator<Item = PlayerId> + '_ {
        self.joined.iter().copied()
    }

    pub fn pass(&mut self, world: &mut World) -> ReplicaOutput {
        {
            let view = &self.view;
            let mut sent = self
                .sent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !sent.is_empty() {
                sent.retain(|(id, _, _), _| view.contains_key(id));
            }
        }
        let store_id = world.instances().components().store_id();
        let mut full = false;
        if self.store != Some(store_id) {
            self.reset();
            self.store = Some(store_id);
            let arena = world.instances_mut();
            arena.journal_metadata();
            arena.journal_topology();
            let _ = arena.take_metadata_changes();
            let _ = arena.take_topology_changes();
            self.removal_tick = arena.components().tick();
            self.carriers = arena
                .iter()
                .filter(|node| !node.tags.is_empty() || !node.attributes.is_empty())
                .map(|node| node.id)
                .collect();
            full = true;
        }
        let mut output = ReplicaOutput::default();
        self.groups = world
            .replication_rules()
            .audiences
            .values()
            .map(|players| (group_key(players), players.clone()))
            .collect();
        let players = Players::of(world);
        self.named = players.named();
        let replicated = self.replicated(world, &mut output);
        let arena = world.instances_mut();

        let mut dirty: HashMap<(InstanceId, u16), u64> = HashMap::new();
        for component in &replicated {
            for (id, mask) in arena.take_component_dirty(component.key) {
                dirty.insert((id, component.index), mask);
            }
        }
        let journal = arena.take_metadata_changes();
        for id in &journal {
            let carries = arena.get(*id).is_some_and(|node| {
                !node.destroyed && (!node.tags.is_empty() || !node.attributes.is_empty())
            });
            if carries {
                self.carriers.insert(*id);
            } else {
                self.carriers.remove(id);
            }
        }
        let moved = arena.take_topology_changes();
        let mut removed: Vec<InstanceId> = Vec::new();
        for component in &replicated {
            match arena.components_removed_since(component.key, self.removal_tick) {
                Ok(ids) => removed.extend(ids),
                Err(_) => full = true,
            }
        }
        self.removal_tick = arena.components().tick();

        let signature = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.content_version.hash(&mut hasher);
            for component in &replicated {
                component.index.hash(&mut hasher);
                (component.audience == Audience::Owner).hash(&mut hasher);
            }
            players.signature(&mut hasher);
            world.replication_rules().revision().hash(&mut hasher);
            hasher.finish()
        };
        if self.signature != Some(signature)
            || moved.overflowed
            || std::mem::take(&mut self.redeclared)
        {
            full = true;
        }
        self.signature = Some(signature);

        let arena = world.instances();
        let affected: Vec<InstanceId> = if full {
            Vec::new()
        } else {
            let mut ids: BTreeSet<InstanceId> = BTreeSet::new();
            for &id in &moved.moved {
                ids.insert(id);
                if arena.get(id).is_some_and(|node| !node.destroyed) {
                    ids.extend(arena.descendants(id));
                }
            }
            ids.into_iter().collect()
        };
        self.publish_tree(world, (!full).then_some(&affected), &mut output);

        let arena = world.instances();
        let mut subjects: BTreeSet<InstanceId> = BTreeSet::new();
        if full {
            subjects.extend(self.view.keys().copied());
            subjects.extend(self.carriers.iter().copied());
            for component in &replicated {
                subjects.extend(arena.components().row_ids(component.key).iter().copied());
            }
        } else {
            subjects.extend(journal.iter().copied());
            subjects.extend(dirty.keys().map(|(id, _)| *id));
            subjects.extend(removed.iter().copied());
            subjects.extend(affected.iter().copied().filter(|id| {
                self.view.contains_key(id)
                    || self.carriers.contains(id)
                    || replicated
                        .iter()
                        .any(|component| arena.has_component(*id, component.key))
            }));
        }

        let containers = &self.tree.shapes;
        for id in subjects {
            let reach = reach(world, &self.content, containers, &players, id);
            let previous = self.view.remove(&id);
            let Some((target, owner)) = reach else {
                if let Some(previous) = previous {
                    retract(&previous, &mut output, &self.groups);
                }
                continue;
            };
            let group = world.replication_audience(id).map(group_key);
            let rows: BTreeMap<u16, Audience> = replicated
                .iter()
                .filter(|component| arena.has_component(id, component.key))
                .map(|component| {
                    let audience = match (component.audience, group) {
                        (Audience::All, Some(group)) => Audience::Group(group),
                        (audience, _) => audience,
                    };
                    (component.index, audience)
                })
                .collect();
            let node = arena.get(id).expect("reachable instances are live");
            let current = Published {
                target,
                owner,
                tags: node.tags.iter().cloned().collect(),
                attributes: attributes_json(arena, id),
                rows,
                group,
            };
            match previous {
                Some(previous)
                    if previous.target == target
                        && previous.owner == owner
                        && previous.group == current.group =>
                {
                    self.publish_diff(arena, id, &previous, &current, &dirty, &mut output);
                }
                previous => {
                    if let Some(previous) = previous {
                        retract(&previous, &mut output, &self.groups);
                    }
                    self.publish_whole(arena, id, &current, &mut output);
                }
            }
            if !current.is_empty() {
                self.view.insert(id, current);
            }
        }
        output
            .only
            .retain(|player, update| !update.is_empty() && self.joined.contains(player));
        let order = |change: &ComponentChange| (change.component, change.target);
        output.all.changed.sort_unstable_by_key(order);
        for update in output.only.values_mut() {
            update.changed.sort_unstable_by_key(order);
        }
        output
    }

    fn publish_tree(
        &mut self,
        world: &World,
        affected: Option<&Vec<InstanceId>>,
        output: &mut ReplicaOutput,
    ) {
        let arena = world.instances();
        let world_root = world.world_root_id();
        let tree = &mut self.tree;
        let candidates: Vec<InstanceId> = match affected {
            Some(ids) => ids.clone(),
            None => {
                let mut ids: BTreeSet<InstanceId> =
                    arena.descendants(world_root).into_iter().collect();
                ids.extend(tree.shapes.keys().copied());
                ids.extend(tree.links.keys().copied());
                ids.into_iter().collect()
            }
        };
        let mut appeared: Vec<(usize, InstanceShape)> = Vec::new();
        let mut placed: HashSet<InstanceId> = HashSet::new();
        for id in candidates {
            match place_of(world, id) {
                Place::Container(depth) => {
                    placed.insert(id);
                    tree.links.remove(&id);
                    let Some(shape) = shape_of(arena, id) else {
                        continue;
                    };
                    let revision = arena.get(id).map_or(0, |node| node.mutation_revision());
                    if tree.shapes.get(&id).map(|(sent, _)| sent) != Some(&shape) {
                        appeared.push((depth, shape.clone()));
                    }
                    tree.shapes.insert(id, (shape, revision));
                }
                Place::Out => {
                    if tree.shapes.remove(&id).is_some() {
                        output.all.destroyed.push(id);
                    }
                    if tree.links.remove(&id).is_some() {
                        output.all.parents.push((id, world_root));
                    }
                }
            }
        }
        for (id, (shape, revision)) in tree.shapes.iter_mut() {
            if placed.contains(id) {
                continue;
            }
            let Some(node) = arena.get(*id) else { continue };
            if node.mutation_revision() == *revision {
                continue;
            }
            *revision = node.mutation_revision();
            if let Some(now) = shape_of(arena, *id)
                && now != *shape
            {
                *shape = now.clone();
                appeared.push((depth_below(world, *id), now));
            }
        }
        appeared.sort_by_key(|(depth, shape)| (*depth, shape.id));
        output
            .all
            .instances
            .extend(appeared.into_iter().map(|(_, shape)| shape));
        output.all.destroyed.sort_unstable();
        output.all.parents.sort_unstable();
    }

    fn replicated(&mut self, world: &World, output: &mut ReplicaOutput) -> Vec<Replicated> {
        let arena = world.instances();
        let store = arena.components();
        let mut replicated = Vec::new();
        for key in store.defined() {
            let def = store.definition(key).expect("defined");
            let Some(definition) = arena.definition_of(&def.name) else {
                continue;
            };
            if !self.content.contains(&definition) {
                continue;
            }
            let audience = match def.options.replicate {
                None | Some(Replicate::All) => Audience::All,
                Some(Replicate::Owner) => Audience::Owner,
                Some(Replicate::None) => continue,
            };
            let fields: Vec<String> = def.fields.iter().map(|field| field.name.clone()).collect();
            let index = match self.index_of.get(&def.name) {
                Some(&index) => {
                    if self.table[index as usize].1 != fields {
                        self.table[index as usize].1 = fields.clone();
                        self.redeclared = true;
                        output.all.declared.push(ComponentDeclaration {
                            index,
                            name: def.name.clone(),
                            fields,
                        });
                    }
                    index
                }
                None => {
                    let Ok(index) = u16::try_from(self.table.len()) else {
                        continue;
                    };
                    self.table.push((def.name.clone(), fields.clone()));
                    self.index_of.insert(def.name.clone(), index);
                    output.all.declared.push(ComponentDeclaration {
                        index,
                        name: def.name.clone(),
                        fields,
                    });
                    index
                }
            };
            replicated.push(Replicated {
                key,
                index,
                audience,
            });
        }
        replicated
    }

    fn key_of(&self, arena: &InstanceArena, index: u16) -> Option<ComponentKey> {
        arena.component_key(&self.table.get(index as usize)?.0)
    }

    fn publish_whole(
        &self,
        arena: &InstanceArena,
        id: InstanceId,
        current: &Published,
        output: &mut ReplicaOutput,
    ) {
        for (&index, &audience) in &current.rows {
            let Some(key) = self.key_of(arena, index) else {
                continue;
            };
            if let Some(change) = full_row(
                arena,
                &self.named,
                id,
                key,
                current.target,
                index,
                Some(&mut self.sent_collections()),
            ) {
                deliver(output, audience, current.owner, &self.groups, |update| {
                    update.changed.push(change.clone())
                });
            }
        }
        if !current.tags.is_empty() {
            deliver(
                output,
                current.tag_audience(),
                current.owner,
                &self.groups,
                |update| {
                    update.tags.push(TagsChange {
                        target: current.target,
                        tags: current.tags.clone(),
                    })
                },
            );
        }
        if !current.attributes.is_empty() {
            deliver(
                output,
                current.tag_audience(),
                current.owner,
                &self.groups,
                |update| {
                    update.attributes.push(AttributesChange {
                        target: current.target,
                        attributes: current
                            .attributes
                            .iter()
                            .map(|(name, value)| (name.clone(), Some(value.clone())))
                            .collect(),
                    })
                },
            );
        }
    }

    fn publish_diff(
        &self,
        arena: &InstanceArena,
        id: InstanceId,
        previous: &Published,
        current: &Published,
        dirty: &HashMap<(InstanceId, u16), u64>,
        output: &mut ReplicaOutput,
    ) {
        for (&index, &audience) in &previous.rows {
            if current.rows.get(&index) != Some(&audience) {
                deliver(output, audience, previous.owner, &self.groups, |update| {
                    update.removed.push(ComponentRemoval {
                        target: previous.target,
                        component: index,
                    })
                });
            }
        }
        for (&index, &audience) in &current.rows {
            let Some(key) = self.key_of(arena, index) else {
                continue;
            };
            let change = if previous.rows.get(&index) != Some(&audience) {
                full_row(
                    arena,
                    &self.named,
                    id,
                    key,
                    current.target,
                    index,
                    Some(&mut self.sent_collections()),
                )
            } else {
                match dirty.get(&(id, index)) {
                    Some(&mask) => masked_row(
                        arena,
                        &self.named,
                        id,
                        key,
                        current.target,
                        index,
                        mask,
                        &mut self.sent_collections(),
                    ),
                    None => None,
                }
            };
            if let Some(change) = change {
                deliver(output, audience, current.owner, &self.groups, |update| {
                    update.changed.push(change.clone())
                });
            }
        }
        if previous.tags != current.tags {
            deliver(
                output,
                current.tag_audience(),
                current.owner,
                &self.groups,
                |update| {
                    update.tags.push(TagsChange {
                        target: current.target,
                        tags: current.tags.clone(),
                    })
                },
            );
        }
        if previous.attributes != current.attributes {
            let mut changed = Vec::new();
            for (name, value) in &current.attributes {
                if previous.attributes.get(name) != Some(value) {
                    changed.push((name.clone(), Some(value.clone())));
                }
            }
            for name in previous.attributes.keys() {
                if !current.attributes.contains_key(name) {
                    changed.push((name.clone(), None));
                }
            }
            deliver(
                output,
                current.tag_audience(),
                current.owner,
                &self.groups,
                |update| {
                    update.attributes.push(AttributesChange {
                        target: current.target,
                        attributes: changed.clone(),
                    })
                },
            );
        }
    }
}

fn retract(previous: &Published, output: &mut ReplicaOutput, groups: &Groups) {
    for (&index, &audience) in &previous.rows {
        deliver(output, audience, previous.owner, groups, |update| {
            update.removed.push(ComponentRemoval {
                target: previous.target,
                component: index,
            })
        });
    }
}

fn deliver(
    output: &mut ReplicaOutput,
    audience: Audience,
    owner: Option<PlayerId>,
    groups: &Groups,
    mut put: impl FnMut(&mut ReplicaUpdate),
) {
    match (audience, owner) {
        (Audience::All, _) => put(&mut output.all),
        (Audience::Owner, Some(owner)) => put(output.only.entry(owner).or_default()),
        (Audience::Owner, None) => put(output.only.entry(PlayerId::MIN).or_default()),
        (Audience::Group(group), _) => {
            for player in groups.get(&group).into_iter().flatten() {
                put(output.only.entry(*player).or_default());
            }
        }
    }
}

fn group_key(players: &BTreeSet<PlayerId>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    players.hash(&mut hasher);
    hasher.finish() | 1
}

fn reach(
    world: &World,
    content: &HashSet<InstanceId>,
    containers: &HashMap<InstanceId, (InstanceShape, u64)>,
    players: &Players,
    id: InstanceId,
) -> Option<(ReplicaTarget, Option<PlayerId>)> {
    let arena = world.instances();
    if !is_live(arena, id) {
        return None;
    }
    if let Some(&player) = players.instances.get(&id) {
        return Some((ReplicaTarget::Player(player), Some(player)));
    }
    let parent = arena.get(id).and_then(|node| node.parent);
    let part = world.world_object(id).is_some();
    if !part && !content.contains(&id) && !containers.contains_key(&id) {
        return None;
    }
    let mut owner = players.bodies.get(&id).copied();
    let mut at = parent.filter(|_| owner.is_none());
    while let Some(ancestor) = at {
        if let Some(&player) = players
            .instances
            .get(&ancestor)
            .or_else(|| players.bodies.get(&ancestor))
        {
            owner = Some(player);
            break;
        }
        at = arena.get(ancestor).and_then(|node| node.parent);
    }
    Some((ReplicaTarget::Instance(id), owner))
}

fn attributes_json(arena: &InstanceArena, id: InstanceId) -> BTreeMap<String, String> {
    let Some(node) = arena.get(id) else {
        return BTreeMap::new();
    };
    node.attributes
        .iter()
        .filter_map(|(name, value)| {
            let wire = AttributeValue::from_variant(value)?;
            Some((name.clone(), serde_json::to_string(&wire).ok()?))
        })
        .collect()
}

type SentCollections = HashMap<(InstanceId, u16, usize), FieldValue>;

fn full_row(
    arena: &InstanceArena,
    named: &HashMap<InstanceId, ReplicaTarget>,
    id: InstanceId,
    key: ComponentKey,
    target: ReplicaTarget,
    index: u16,
    sent: Option<&mut SentCollections>,
) -> Option<ComponentChange> {
    let values = arena.component_values(id, key)?;
    if let Some(sent) = sent {
        for (field, value) in values.iter().enumerate() {
            if is_collection(value) {
                sent.insert((id, index, field), value.clone());
            }
        }
    }
    let mask = if values.len() >= 64 {
        u64::MAX
    } else {
        (1u64 << values.len()) - 1
    };
    Some(ComponentChange {
        target,
        component: index,
        added: true,
        mask,
        values: values
            .iter()
            .map(|value| to_wire_named(value, named))
            .collect(),
    })
}

fn masked_row(
    arena: &InstanceArena,
    named: &HashMap<InstanceId, ReplicaTarget>,
    id: InstanceId,
    key: ComponentKey,
    target: ReplicaTarget,
    index: u16,
    mask: u64,
    sent: &mut SentCollections,
) -> Option<ComponentChange> {
    let values = arena.component_values(id, key)?;
    let picked: Vec<ComponentValue> = values
        .iter()
        .enumerate()
        .filter(|(field, _)| *field < 64 && mask & (1 << field) != 0)
        .map(|(field, value)| {
            if !is_collection(value) {
                return to_wire_named(value, named);
            }
            let wire = match sent
                .get(&(id, index, field))
                .and_then(|old| collection_edits(old, value))
            {
                Some(edits) => ComponentValue::Edits(edits),
                None => to_wire_named(value, named),
            };
            sent.insert((id, index, field), value.clone());
            wire
        })
        .collect();
    if picked.is_empty() {
        return None;
    }
    Some(ComponentChange {
        target,
        component: index,
        added: false,
        mask,
        values: picked,
    })
}
