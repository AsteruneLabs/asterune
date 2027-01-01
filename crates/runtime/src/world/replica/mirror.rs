use super::*;

#[derive(Clone, Debug)]
pub(super) enum Op {
    Row(ComponentChange),
    Removal(ComponentRemoval),
    Tags(TagsChange),
    Attributes(AttributesChange),
}

impl Op {
    fn target(&self) -> ReplicaTarget {
        match self {
            Self::Row(change) => change.target,
            Self::Removal(removal) => removal.target,
            Self::Tags(change) => change.target,
            Self::Attributes(change) => change.target,
        }
    }
}

pub(super) const PENDING_RETRIES: u32 = 600;

pub(super) const PENDING_LIMIT: usize = 16_384;

#[derive(Debug, Default)]
pub struct MirrorOutcome {
    pub definition_messages: Vec<DefinitionMessage>,
    pub applied: usize,
    pub held: usize,
}

#[derive(Debug, Default)]
pub struct ReplicaMirror {
    table: HashMap<u16, (String, Vec<String>)>,
    pending: VecDeque<(u32, Op)>,
    pending_targets: HashMap<ReplicaTarget, usize>,
    shapes: HashMap<InstanceId, InstanceShape>,
    links: HashMap<InstanceId, InstanceId>,
    unsettled: bool,
}

pub(super) enum Built {
    Done,
    Waiting,
    Refused,
}

pub(super) fn ensure_container(arena: &mut InstanceArena, shape: &InstanceShape) -> Built {
    let Some(class) = ClassId::from_name(&shape.class).filter(|class| is_container(*class)) else {
        return Built::Refused;
    };
    if !is_live(arena, shape.parent) {
        return Built::Waiting;
    }
    match arena.get(shape.id) {
        Some(node) if node.destroyed || node.class != class => return Built::Refused,
        Some(_) => {}
        None => {
            if arena.get_including_destroyed(shape.id).is_some() {
                return Built::Refused;
            }
            let component = InstanceComponent::None;
            if arena
                .insert_with_id(shape.id, class, &shape.name, component)
                .is_err()
            {
                return Built::Refused;
            }
        }
    }
    let node = arena.get(shape.id).expect("just checked or made");
    if node.name != shape.name {
        let _ = arena.set_name(shape.id, shape.name.clone());
    }
    if arena.get(shape.id).and_then(|node| node.parent) != Some(shape.parent)
        && arena.set_parent(shape.id, Some(shape.parent)).is_err()
    {
        return Built::Waiting;
    }
    Built::Done
}

impl ReplicaMirror {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn pending(&self) -> usize {
        self.pending.len() + usize::from(self.unsettled)
    }

    pub fn parts_arrived(&mut self) {
        if !self.links.is_empty() || !self.shapes.is_empty() {
            self.unsettled = true;
        }
    }

    fn settle_tree(&mut self, world: &mut World) {
        let arena = world.instances_mut();
        let mut unsettled = false;
        let mut todo: Vec<InstanceId> = self.shapes.keys().copied().collect();
        todo.sort_unstable();
        loop {
            let mut progress = false;
            let mut waiting = Vec::new();
            for id in todo {
                match ensure_container(arena, &self.shapes[&id]) {
                    Built::Done | Built::Refused => progress = true,
                    Built::Waiting => waiting.push(id),
                }
            }
            if waiting.is_empty() || !progress {
                unsettled |= !waiting.is_empty();
                break;
            }
            todo = waiting;
        }
        for (&part, &parent) in &self.links {
            if !is_live(arena, part) || !is_live(arena, parent) {
                unsettled = true;
                continue;
            }
            if arena.get(part).and_then(|node| node.parent) != Some(parent) {
                let _ = arena.set_parent(part, Some(parent));
            }
        }
        self.unsettled = unsettled;
    }

    pub fn apply(
        &mut self,
        world: &mut World,
        local_player: PlayerId,
        update: ReplicaUpdate,
    ) -> MirrorOutcome {
        let mut outcome = MirrorOutcome {
            definition_messages: world.instances_mut().sync_component_definitions(),
            ..Default::default()
        };
        for declaration in update.declared {
            self.table
                .insert(declaration.index, (declaration.name, declaration.fields));
        }
        let tree = !update.instances.is_empty()
            || !update.parents.is_empty()
            || !update.destroyed.is_empty();
        if tree {
            let world_root = world.world_root_id();
            for shape in update.instances {
                if world.in_engine_interface(shape.id) || world.in_engine_interface(shape.parent) {
                    continue;
                }
                self.shapes.insert(shape.id, shape);
            }
            for (part, parent) in update.parents {
                if world.in_engine_interface(part) || world.in_engine_interface(parent) {
                    continue;
                }
                if parent == world_root {
                    self.links.remove(&part);
                    let arena = world.instances_mut();
                    if is_live(arena, part) {
                        let _ = arena.set_parent(part, Some(world_root));
                    }
                } else {
                    self.links.insert(part, parent);
                }
            }
            self.settle_tree(world);
            for id in update.destroyed {
                self.shapes.remove(&id);
                self.links.retain(|_, parent| *parent != id);
                if world.in_engine_interface(id) {
                    continue;
                }
                let arena = world.instances_mut();
                if arena
                    .get(id)
                    .is_some_and(|node| !node.destroyed && is_container(node.class))
                {
                    let _ = arena.destroy(id);
                }
            }
        }
        let ops = update
            .removed
            .into_iter()
            .map(Op::Removal)
            .chain(update.changed.into_iter().map(Op::Row))
            .chain(update.tags.into_iter().map(Op::Tags))
            .chain(update.attributes.into_iter().map(Op::Attributes));
        for op in ops {
            if matches!(op.target(), ReplicaTarget::Instance(id) if world.in_engine_interface(id)) {
                continue;
            }
            if self.pending_targets.contains_key(&op.target())
                || !self.try_apply(world, local_player, &op)
            {
                self.hold(op);
                outcome.held += 1;
            } else {
                outcome.applied += 1;
            }
        }
        outcome
    }

    pub fn retry(&mut self, world: &mut World, local_player: PlayerId) -> MirrorOutcome {
        let mut outcome = MirrorOutcome::default();
        if self.unsettled {
            self.settle_tree(world);
        }
        if self.pending.is_empty() {
            return outcome;
        }
        outcome.definition_messages = world.instances_mut().sync_component_definitions();
        let held = std::mem::take(&mut self.pending);
        self.pending_targets.clear();
        for (age, op) in held {
            if self.pending_targets.contains_key(&op.target())
                || !self.try_apply(world, local_player, &op)
            {
                if age + 1 < PENDING_RETRIES {
                    *self.pending_targets.entry(op.target()).or_default() += 1;
                    self.pending.push_back((age + 1, op));
                    outcome.held += 1;
                }
            } else {
                outcome.applied += 1;
            }
        }
        outcome
    }

    pub fn forget(&mut self, ids: &[InstanceId]) {
        for id in ids {
            self.links.remove(id);
        }
        if self.pending.is_empty() {
            return;
        }
        let ids: HashSet<InstanceId> = ids.iter().copied().collect();
        self.pending.retain(
            |(_, op)| !matches!(op.target(), ReplicaTarget::Instance(id) if ids.contains(&id)),
        );
        self.recount();
    }

    fn recount(&mut self) {
        self.pending_targets.clear();
        for (_, op) in &self.pending {
            *self.pending_targets.entry(op.target()).or_default() += 1;
        }
    }

    fn hold(&mut self, op: Op) {
        if self.pending.len() >= PENDING_LIMIT {
            self.pending.pop_front();
            self.recount();
        }
        *self.pending_targets.entry(op.target()).or_default() += 1;
        self.pending.push_back((0, op));
    }

    fn resolve(world: &World, target: ReplicaTarget) -> Option<InstanceId> {
        let id = match target {
            ReplicaTarget::Instance(id) => id,
            ReplicaTarget::Player(player) => world.data_model.player_instance(player)?,
        };
        is_live(world.instances(), id).then_some(id)
    }

    fn try_apply(&self, world: &mut World, local_player: PlayerId, op: &Op) -> bool {
        let _ = local_player;
        let Some(id) = Self::resolve(world, op.target()) else {
            return false;
        };
        let values: Vec<(FieldValue, Option<&[CollectionEdit]>)> = match op {
            Op::Row(change) => change
                .values
                .iter()
                .map(|value| match value {
                    ComponentValue::Edits(edits) => (FieldValue::Nil, Some(edits.as_slice())),
                    value => (from_wire_in(world, value), None),
                })
                .collect(),
            _ => Vec::new(),
        };
        let arena = world.instances_mut();
        match op {
            Op::Row(change) => {
                let Some((name, fields)) = self.table.get(&change.component) else {
                    return false;
                };
                let Some(key) = arena.component_key(name) else {
                    return false;
                };
                let Some(def) = arena.components().definition(key).cloned() else {
                    return false;
                };
                let mut local_values: Vec<(usize, FieldValue)> = Vec::new();
                let mut next = values.into_iter();
                for (field, name) in fields.iter().enumerate().take(64) {
                    if change.mask & (1 << field) == 0 {
                        continue;
                    }
                    let Some((value, edits)) = next.next() else {
                        break;
                    };
                    if let Some(local) = def.field_index(name) {
                        let value = match edits {
                            Some(edits) => match arena.component_value(id, key, local) {
                                Some(current) => apply_collection_edits(&current, edits),
                                None => continue,
                            },
                            None => value,
                        };
                        local_values.push((local, value));
                    }
                }
                let values = local_values;
                if !arena.has_component(id, key) {
                    let init: Vec<(&str, FieldValue)> = values
                        .iter()
                        .map(|(field, value)| (def.fields[*field].name.as_str(), value.clone()))
                        .collect();
                    let _ = arena.add_component_alone(id, key, &init);
                } else {
                    for (field, value) in values {
                        let _ = arena.set_component_field(id, key, field, value);
                    }
                }
                true
            }
            Op::Removal(removal) => {
                if let Some((name, _)) = self.table.get(&removal.component)
                    && let Some(key) = arena.component_key(name)
                {
                    let _ = arena.remove_component_forced(id, key);
                }
                true
            }
            Op::Tags(change) => {
                let wanted: BTreeSet<&str> = change.tags.iter().map(String::as_str).collect();
                for tag in arena.tags(id) {
                    if !wanted.contains(tag.as_str()) {
                        let _ = arena.remove_tag(id, &tag);
                    }
                }
                for tag in wanted {
                    let _ = arena.add_tag(id, tag);
                }
                true
            }
            Op::Attributes(change) => {
                for (name, value) in &change.attributes {
                    let value = match value {
                        Some(json) => match serde_json::from_str::<AttributeValue>(json) {
                            Ok(value) => value.into_variant(),
                            Err(_) => continue,
                        },
                        None => Variant::Nil,
                    };
                    let _ = arena.set_attribute(id, name, value);
                }
                true
            }
        }
    }
}
