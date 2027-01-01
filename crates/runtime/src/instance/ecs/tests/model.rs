use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::*;
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::world::World;
use crate::{place, serialize};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())])
    }
}

const DEFINED: [&str; 4] = ["Vitality", "Mode", "Buoy", "Link"];

fn definitions() -> Vec<ComponentDef> {
    vec![
        ComponentDef::new("Vitality")
            .field(FieldDef::number("Current", 100.0).min(0.0).max(1000.0))
            .field(FieldDef::number("Max", 100.0)),
        ComponentDef::new("Mode")
            .field(FieldDef::enumeration("State", &["Idle", "Chase"], None))
            .field(FieldDef::integer("Count", 0)),
        ComponentDef::new("Buoy")
            .field(FieldDef::number("Density", 0.5))
            .on(["Object"]),
        ComponentDef::new("Link")
            .field(FieldDef::reference("To", None, OnDestroy::Clear))
            .field(FieldDef::number("Weight", 1.0)),
    ]
}

fn define_all(arena: &mut InstanceArena) {
    for def in definitions() {
        arena.define_component(def).unwrap();
    }
}

fn stored(component: &str, field: usize, value: &FieldValue) -> FieldValue {
    match (component, field, value) {
        ("Vitality", 0, FieldValue::Float(number)) => FieldValue::Float(number.clamp(0.0, 1000.0)),
        ("Mode", 0, FieldValue::String(name)) => FieldValue::Enum(name.clone()),
        ("Mode", 1, FieldValue::Float(number)) => FieldValue::Int(*number as i64),
        _ => value.clone(),
    }
}

fn defaults(component: &str) -> Vec<FieldValue> {
    definitions()
        .into_iter()
        .find(|def| def.name == component)
        .unwrap()
        .fields
        .into_iter()
        .map(|field| field.default)
        .collect()
}

fn random_value(rng: &mut Rng, component: &str, field: usize, live: &[InstanceId]) -> FieldValue {
    match (component, field) {
        ("Link", 0) => FieldValue::Ref(rng.pick(live).filter(|_| rng.chance(80))),
        ("Vitality", _) => FieldValue::Float([-5.0, 0.0, 1.0, 50.5, 100.0, 5000.0][rng.below(6)]),
        ("Mode", 0) => FieldValue::String(["Idle", "Chase"][rng.below(2)].into()),
        ("Mode", _) => FieldValue::Float(rng.below(4) as f64),
        _ => FieldValue::Float([0.25, 0.5, 2.0][rng.below(3)]),
    }
}

#[derive(Clone, Debug, Default)]
struct Node {
    is_part: bool,
    archivable: bool,
    components: BTreeMap<&'static str, Vec<FieldValue>>,
    orphans: BTreeSet<String>,
}

#[derive(Clone, Default)]
struct Model {
    nodes: HashMap<InstanceId, Node>,
    changed: HashMap<&'static str, BTreeSet<InstanceId>>,
    removed: HashMap<&'static str, BTreeSet<InstanceId>>,
}

struct Harness {
    rng: Rng,
    arena: InstanceArena,
    model: Model,
    root: InstanceId,
    part_template: InstanceComponent,
    queries: Vec<Query>,
    changes: Vec<Query>,
    readers: Vec<RemovedReader>,
    reloaded: bool,
}

fn part_template() -> InstanceComponent {
    let mut world = World::new();
    let part = world.spawn(crate::world_api::Object::block());
    world.node(part).unwrap().component.clone()
}

impl Harness {
    fn new(seed: u64, part_template: InstanceComponent) -> Self {
        let mut arena = InstanceArena::new();
        define_all(&mut arena);
        let root = arena.allocate(ClassId::Folder, "Root", InstanceComponent::None);
        let mut model = Model::default();
        model.nodes.insert(
            root,
            Node {
                archivable: true,
                ..Node::default()
            },
        );
        let mut harness = Self {
            rng: Rng(seed),
            arena,
            model,
            root,
            part_template,
            queries: Vec::new(),
            changes: Vec::new(),
            readers: Vec::new(),
            reloaded: false,
        };
        harness.fresh_observers();
        harness
    }

    fn key(&self, name: &str) -> ComponentKey {
        self.arena.component_key(name).unwrap()
    }

    fn fresh_observers(&mut self) {
        self.queries = DEFINED
            .iter()
            .map(|name| Query::new([self.key(name)]))
            .collect();
        self.changes = DEFINED
            .iter()
            .map(|name| Query::new([self.key(name)]).changed(self.key(name)))
            .collect();
        self.readers = DEFINED
            .iter()
            .map(|name| RemovedReader::new(self.key(name)))
            .collect();
        for query in &mut self.changes {
            query.count(&self.arena).unwrap();
        }
        for reader in &mut self.readers {
            let _ = reader.read(&self.arena);
        }
        self.model.changed.clear();
        self.model.removed.clear();
    }

    fn live(&self) -> Vec<InstanceId> {
        let mut ids: Vec<InstanceId> = self.model.nodes.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    fn allocate(&mut self, parent: InstanceId) -> InstanceId {
        let is_part = self.rng.chance(40);
        let id = if is_part {
            self.arena
                .allocate(ClassId::Object, "Object", self.part_template.clone())
        } else {
            self.arena
                .allocate(ClassId::Folder, "Folder", InstanceComponent::None)
        };
        self.arena.set_parent(id, Some(parent)).unwrap();
        self.model.nodes.insert(
            id,
            Node {
                is_part,
                archivable: true,
                ..Node::default()
            },
        );
        id
    }

    fn destroy(&mut self, id: InstanceId) {
        let mut doomed = vec![id];
        doomed.extend(self.arena.descendants(id));
        self.arena.destroy(id).unwrap();
        for id in &doomed {
            let node = self.model.nodes.remove(id).unwrap();
            for name in node.components.keys() {
                self.model.removed.entry(name).or_default().insert(*id);
            }
        }
        for (holder, node) in &mut self.model.nodes {
            if let Some(values) = node.components.get_mut("Link")
                && let FieldValue::Ref(Some(target)) = values[0]
                && doomed.contains(&target)
            {
                values[0] = FieldValue::Ref(None);
                self.model
                    .changed
                    .entry("Link")
                    .or_default()
                    .insert(*holder);
            }
        }
    }

    fn add(&mut self, id: InstanceId, name: &'static str) {
        let key = self.key(name);
        let mut init = Vec::new();
        let field_count = defaults(name).len();
        let live = self.live();
        for field in 0..field_count {
            if self.rng.chance(40) {
                init.push((field, random_value(&mut self.rng, name, field, &live)));
            }
        }
        let def = self.arena.components().definition(key).unwrap().clone();
        let named: Vec<(&str, FieldValue)> = init
            .iter()
            .map(|(field, value)| (def.fields[*field].name.as_str(), value.clone()))
            .collect();
        let result = self.arena.add_component(id, key, &named);
        let node = self.model.nodes.get_mut(&id).unwrap();
        if name == "Buoy" && !node.is_part {
            assert!(
                matches!(result, Err(ComponentError::ClassNotAllowed { .. })),
                "{result:?}"
            );
            return;
        }
        match node.components.get_mut(name) {
            Some(values) => {
                assert_eq!(result, Ok(false));
                let mut changed = false;
                for (field, value) in init {
                    let value = stored(name, field, &value);
                    if values[field] != value {
                        values[field] = value;
                        changed = true;
                    }
                }
                if changed {
                    self.model.changed.entry(name).or_default().insert(id);
                }
            }
            None => {
                assert_eq!(result, Ok(true));
                let mut values = defaults(name);
                for (field, value) in init {
                    values[field] = stored(name, field, &value);
                }
                node.components.insert(name, values);
                self.model.changed.entry(name).or_default().insert(id);
            }
        }
    }

    fn remove(&mut self, id: InstanceId, name: &'static str) {
        let result = self.arena.remove_component(id, self.key(name));
        let node = self.model.nodes.get_mut(&id).unwrap();
        let typed = node.components.remove(name).is_some();
        let orphan = node.orphans.remove(name);
        assert_eq!(result, Ok(typed || orphan));
        if typed {
            self.model.removed.entry(name).or_default().insert(id);
        }
    }

    fn write(&mut self, id: InstanceId, name: &'static str) {
        let field = self.rng.below(defaults(name).len());
        let live = self.live();
        let value = random_value(&mut self.rng, name, field, &live);
        let result = self
            .arena
            .set_component_field(id, self.key(name), field, value.clone());
        let node = self.model.nodes.get_mut(&id).unwrap();
        match node.components.get_mut(name) {
            None => assert!(
                matches!(result, Err(ComponentError::NotPresent { .. })),
                "{result:?}"
            ),
            Some(values) => {
                let value = stored(name, field, &value);
                let changed = values[field] != value;
                assert_eq!(result, Ok(changed));
                values[field] = value;
                if changed {
                    self.model.changed.entry(name).or_default().insert(id);
                }
            }
        }
    }

    fn pairs(
        source: &InstanceArena,
        from: InstanceId,
        target: &InstanceArena,
        to: InstanceId,
        archivable_only: bool,
        out: &mut Vec<(InstanceId, InstanceId)>,
    ) {
        out.push((from, to));
        let children: Vec<InstanceId> = source
            .children(from)
            .into_iter()
            .filter(|child| !archivable_only || source.get(*child).unwrap().archivable)
            .collect();
        let copies = target.children(to);
        assert_eq!(children.len(), copies.len());
        for (child, copy) in children.into_iter().zip(copies) {
            Self::pairs(source, child, target, copy, archivable_only, out);
        }
    }

    fn clone_subtree(&mut self, id: InstanceId) {
        if !self.model.nodes[&id].archivable {
            assert!(self.arena.clone_subtree(id).is_err());
            return;
        }
        let copy = self.arena.clone_subtree(id).unwrap();
        self.arena.set_parent(copy, Some(self.root)).unwrap();
        let mut pairs = Vec::new();
        Self::pairs(&self.arena, id, &self.arena, copy, true, &mut pairs);
        let copies: HashMap<InstanceId, InstanceId> = pairs.iter().copied().collect();
        for (from, to) in pairs {
            let mut node = self.model.nodes[&from].clone();
            node.archivable = self.arena.get(to).unwrap().archivable;
            if let Some(values) = node.components.get_mut("Link")
                && let FieldValue::Ref(Some(target)) = values[0]
                && let Some(copy) = copies.get(&target)
            {
                values[0] = FieldValue::Ref(Some(*copy));
            }
            for name in node.components.keys() {
                self.model.changed.entry(name).or_default().insert(to);
            }
            self.model.nodes.insert(to, node);
        }
    }

    fn graft(&mut self, parent: InstanceId) {
        let mut source = InstanceArena::new();
        let health = source.define_component(definitions().remove(0)).unwrap().0;
        let buoy = source
            .define_component(ComponentDef::new("Buoy").field(FieldDef::number("Density", 0.5)))
            .unwrap()
            .0;
        let loot = source
            .define_component(ComponentDef::new("Loot").field(FieldDef::integer("Gold", 1)))
            .unwrap()
            .0;
        let top = source.allocate(ClassId::Folder, "Crate", InstanceComponent::None);
        let mut all = vec![top];
        for _ in 0..self.rng.below(3) {
            let child = if self.rng.chance(50) {
                source.allocate(ClassId::Object, "Plank", self.part_template.clone())
            } else {
                source.allocate(ClassId::Folder, "Box", InstanceComponent::None)
            };
            source.set_parent(child, Some(top)).unwrap();
            all.push(child);
        }
        for &id in &all {
            if self.rng.chance(60) {
                let value = random_value(&mut self.rng, "Vitality", 0, &[]);
                source
                    .add_component(id, health, &[("Current", value)])
                    .unwrap();
            }
            if self.rng.chance(50) {
                source
                    .add_component(id, buoy, &[("Density", FieldValue::Float(2.0))])
                    .unwrap();
            }
            if self.rng.chance(30) {
                source.add_component(id, loot, &[]).unwrap();
            }
        }
        let copy = self.arena.graft_subtree(&source, top, parent).unwrap();
        let mut pairs = Vec::new();
        Self::pairs(&source, top, &self.arena, copy, false, &mut pairs);
        for (from, to) in pairs {
            let is_part = source.get(from).unwrap().class == ClassId::Object;
            let mut node = Node {
                is_part,
                archivable: true,
                ..Node::default()
            };
            if let Some(values) = source.component_values(from, health) {
                node.components.insert("Vitality", values);
                self.model.changed.entry("Vitality").or_default().insert(to);
            }
            if let Some(values) = source.component_values(from, buoy) {
                if is_part {
                    node.components.insert("Buoy", values);
                    self.model.changed.entry("Buoy").or_default().insert(to);
                } else {
                    node.orphans.insert("Buoy".into());
                }
            }
            if source.has_component(from, loot) {
                node.orphans.insert("Loot".into());
            }
            self.model.nodes.insert(to, node);
        }
    }

    fn roll_back(&mut self) {
        let before = self.model.clone();
        let checkpoint = self.arena.checkpoint();
        let mut fresh = Vec::new();
        for _ in 0..1 + self.rng.below(4) {
            let parent = self
                .rng
                .pick(&fresh)
                .filter(|_| self.rng.chance(50))
                .unwrap_or(self.root);
            let id = self.allocate(parent);
            fresh.push(id);
            if self.rng.chance(70) {
                let name = DEFINED[self.rng.below(DEFINED.len())];
                self.add(id, name);
            }
        }
        if self.rng.chance(40) {
            let id = fresh[self.rng.below(fresh.len())];
            let mut doomed = vec![id];
            doomed.extend(self.arena.descendants(id));
            self.arena.destroy(id).unwrap();
            fresh.retain(|id| !doomed.contains(id));
        }
        if self.rng.chance(30) {
            self.graft(self.root);
        }
        self.arena.roll_back(checkpoint);
        self.model = before;
    }

    fn reload(&mut self) {
        for id in self.live() {
            self.arena.get_mut(id).unwrap().archivable = true;
            self.model.nodes.get_mut(&id).unwrap().archivable = true;
        }
        self.arena.drain_events();
        self.arena = if self.rng.chance(50) {
            let json = place::save_place(&self.arena).unwrap();
            place::load_place(&json).unwrap()
        } else {
            let ids = serialize::instance_ids(&self.arena);
            let bytes = serialize::save_astx(&self.arena).unwrap();
            serialize::load_astx_numbered(&bytes, &ids).unwrap()
        };
        for id in self.live() {
            let node = &self.model.nodes[&id];
            let mut expected: BTreeSet<String> = node.orphans.clone();
            expected.extend(node.components.keys().map(|name| (*name).to_owned()));
            let found: BTreeSet<String> = self.arena.orphan_components_of(id).into_iter().collect();
            assert_eq!(
                found, expected,
                "instance {id} after load, before definitions"
            );
        }
        define_all(&mut self.arena);
        self.queries = DEFINED
            .iter()
            .map(|name| Query::new([self.key(name)]))
            .collect();
        self.changes = DEFINED
            .iter()
            .map(|name| Query::new([self.key(name)]).changed(self.key(name)))
            .collect();
        self.readers = DEFINED
            .iter()
            .map(|name| RemovedReader::new(self.key(name)))
            .collect();
        self.reloaded = true;
    }

    fn step(&mut self) {
        let live = self.live();
        let target = self.rng.pick(&live).unwrap();
        let name = DEFINED[self.rng.below(DEFINED.len())];
        match self.rng.below(100) {
            0..=17 => {
                self.allocate(target);
            }
            18..=25 => {
                if target != self.root {
                    self.destroy(target);
                }
            }
            26..=31 => {
                self.arena.drain_events();
            }
            32..=49 => self.add(target, name),
            50..=57 => self.remove(target, name),
            58..=73 => self.write(target, name),
            74..=78 => {
                if target != self.root {
                    self.clone_subtree(target);
                }
            }
            79..=83 => self.graft(target),
            84..=87 => {
                if target != self.root {
                    let archivable = self.rng.chance(50);
                    self.arena.get_mut(target).unwrap().archivable = archivable;
                    self.model.nodes.get_mut(&target).unwrap().archivable = archivable;
                }
            }
            88..=94 => self.roll_back(),
            _ => self.reload(),
        }
    }

    fn check(&mut self, context: &str) {
        self.arena
            .check_invariants()
            .unwrap_or_else(|error| panic!("{context}: {error}"));
        let live = self.live();
        for &id in &live {
            let node = &self.model.nodes[&id];
            for name in DEFINED {
                assert_eq!(
                    self.arena.component_values(id, self.key(name)).as_ref(),
                    node.components.get(name),
                    "{context}: {name} on instance {id}"
                );
            }
            let orphans: BTreeSet<String> =
                self.arena.orphan_components_of(id).into_iter().collect();
            assert_eq!(orphans, node.orphans, "{context}: orphans of {id}");
            let linking: Vec<InstanceId> = live
                .iter()
                .copied()
                .filter(|holder| {
                    self.model.nodes[holder]
                        .components
                        .get("Link")
                        .is_some_and(|values| values[0] == FieldValue::Ref(Some(id)))
                })
                .collect();
            assert_eq!(
                self.arena.referencing(id, self.key("Link"), None),
                linking,
                "{context}: what links to {id}"
            );
        }
        for (index, name) in DEFINED.iter().enumerate() {
            let holders: Vec<InstanceId> = live
                .iter()
                .copied()
                .filter(|id| self.model.nodes[id].components.contains_key(name))
                .collect();
            assert_eq!(
                self.queries[index].collect(&self.arena).unwrap(),
                holders,
                "{context}: the {name} query"
            );
            let changed: Vec<InstanceId> = if self.reloaded {
                holders.clone()
            } else {
                self.model
                    .changed
                    .get(name)
                    .map(|ids| {
                        ids.iter()
                            .copied()
                            .filter(|id| holders.contains(id))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            assert_eq!(
                self.changes[index].collect(&self.arena).unwrap(),
                changed,
                "{context}: the {name} change query"
            );
            let heard = self.readers[index].read(&self.arena);
            let removed: Vec<InstanceId> = if self.reloaded {
                Vec::new()
            } else {
                self.model
                    .removed
                    .get(name)
                    .map(|ids| ids.iter().copied().collect())
                    .unwrap_or_default()
            };
            assert_eq!(heard, Ok(removed), "{context}: removals of {name}");
        }
        self.reloaded = false;
        self.model.changed.clear();
        self.model.removed.clear();
    }
}

#[test]
fn store_matches_reference_model_randomized() {
    let sequences: u64 = asterune_env::ECS_SEQUENCES.parse().unwrap_or(2_500);
    let seeds: Vec<u64> = match asterune_env::ECS_SEED.parse() {
        Some(seed) => vec![seed],
        None => (0..sequences).collect(),
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
    std::thread::scope(|scope| {
        for _ in 0..threads.min(seeds.len()) {
            scope.spawn(|| {
                let template = part_template();
                while let Some(&seed) =
                    seeds.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let mut harness = Harness::new(seed, template.clone());
                    let steps = 12 + harness.rng.below(28);
                    for step in 0..steps {
                        harness.step();
                        harness.check(&format!("seed {seed}, step {step}"));
                    }
                }
            });
        }
    });
}
