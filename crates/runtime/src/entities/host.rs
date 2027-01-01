use asterune_platform::time::Instant;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{
    EntityWorld, Field, OwnerId, Phase, QueryState, Schedule, ScheduleConflict, SystemId,
    SystemReport,
};
use rustc_hash::FxHashMap;

use super::builtin::{self, AttachedTo, BuiltinIds, Gravity, Lifetime, Transform, Velocity};
use super::meshes::MeshTable;
use crate::instance::{ClassId, InstanceArena, InstanceId};
use crate::system_phase::SystemPhase;

pub const CELL_SIZE: f32 = 64.0;

#[derive(Default)]
pub(crate) struct FrameParams {
    gravity: [AtomicU32; 3],
}

impl FrameParams {
    fn set_gravity(&self, gravity: Vec3) {
        for (slot, value) in self.gravity.iter().zip(gravity.to_array()) {
            slot.store(value.to_bits(), Ordering::Relaxed);
        }
    }

    fn gravity(&self) -> Vec3 {
        Vec3::from_array(
            self.gravity
                .each_ref()
                .map(|v| f32::from_bits(v.load(Ordering::Relaxed))),
        )
    }
}

#[derive(Clone, Copy)]
pub struct BuiltinFields {
    pub position: Field<Vec3>,
    pub rotation: Field<Quat>,
    pub scale: Field<f32>,
    pub linear: Field<Vec3>,
    pub angular: Field<Vec3>,
    pub gravity: Field<f32>,
    pub remaining: Field<f32>,
    pub attached_instance: Field<u32>,
    pub attached_position: Field<Vec3>,
    pub attached_rotation: Field<Quat>,
    pub attached_scale: Field<f32>,
    pub mesh_asset: Field<u32>,
    pub tint: Field<asterune_entities::Color>,
    pub cull_distance: Field<f32>,
    pub wind_stiffness: Field<f32>,
    pub wind_phase: Field<f32>,
    pub saved_cell: Field<u32>,
    pub saved_row: Field<u32>,
    pub promotable_template: Field<u32>,
    pub collider_shape: Field<asterune_entities::EnumValue>,
    pub collider_size: Field<Vec3>,
    pub projectile_radius: Field<f32>,
    pub projectile_ignore_owner: Field<bool>,
    pub replicated: Field<u32>,
}

#[derive(Default)]
struct Owners {
    by_instance: FxHashMap<InstanceId, OwnerId>,
    by_part: FxHashMap<(InstanceId, u64), OwnerId>,
    of_instance: FxHashMap<InstanceId, Vec<OwnerId>>,
    instances: Vec<InstanceId>,
}

impl Owners {
    fn make(&mut self, instance: InstanceId) -> OwnerId {
        self.instances.push(instance);
        let owner = OwnerId(self.instances.len() as u32);
        self.of_instance.entry(instance).or_default().push(owner);
        owner
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct EntityWorldReport {
    pub entities: u64,
    pub archetypes: Vec<ArchetypeRow>,
    pub chunks: u64,
    pub chunk_bytes: u64,
    pub spare_chunks: u64,
    pub cells: u64,
    pub cell_size: f32,
    pub components: Vec<ComponentRow>,
    pub owners: Vec<OwnerRow>,
    pub meshes: u64,
    pub phases: Vec<PhaseRow>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ArchetypeRow {
    pub components: Vec<String>,
    pub entities: u64,
    pub chunks: u64,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ComponentRow {
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct OwnerRow {
    pub name: String,
    pub class: String,
    pub entities: u64,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PhaseRow {
    pub phase: String,
    pub ms: f32,
}

#[derive(Clone, Debug)]
pub struct EntitySystemRow {
    pub name: String,
    pub phase: SystemPhase,
    pub ms: f32,
    pub rows: u64,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub batch: u32,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineSystem {
    Projectiles,
    Gravity,
    Motion,
    Lifetime,
    Attach,
}

impl EngineSystem {
    pub const ALL: [EngineSystem; 5] = [
        EngineSystem::Projectiles,
        EngineSystem::Gravity,
        EngineSystem::Motion,
        EngineSystem::Lifetime,
        EngineSystem::Attach,
    ];

    pub fn name(self) -> &'static str {
        match self {
            EngineSystem::Projectiles => "projectiles",
            EngineSystem::Gravity => "gravity",
            EngineSystem::Motion => "motion",
            EngineSystem::Lifetime => "lifetime",
            EngineSystem::Attach => "attach",
        }
    }

    pub fn from_name(name: &str) -> Option<EngineSystem> {
        EngineSystem::ALL.into_iter().find(|s| s.name() == name)
    }

    pub fn phase(self) -> SystemPhase {
        match self {
            EngineSystem::Attach => SystemPhase::Render,
            _ => SystemPhase::BeforeSimulation,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Default)]
struct Overrides {
    holders: [Vec<InstanceId>; EngineSystem::ALL.len()],
    ids: [Option<SystemId>; EngineSystem::ALL.len()],
}

pub struct Entities {
    world: EntityWorld,
    schedule: Schedule,
    ids: BuiltinIds,
    fields: BuiltinFields,
    meshes: MeshTable,
    owners: Owners,
    settled: FxHashMap<InstanceId, bool>,
    attach_targets: Vec<InstanceId>,
    attach_index: FxHashMap<InstanceId, u32>,
    attach_poses: Vec<Option<(Vec3, Quat)>>,
    attached: QueryState,
    params: Arc<FrameParams>,
    settled_topology: u64,
    pub(crate) spawners: super::spawner::Spawners,
    pub(crate) foliages: Option<Box<dyn super::foliage::FoliageBackend>>,
    pub(crate) scripts: super::script::ScriptComponents,
    pub(crate) projectiles: QueryState,
    pub(crate) projectile_hits: Vec<super::projectiles::ProjectileHit>,
    pub(crate) sweep: super::projectiles::SweepScratch,
    pub(crate) publisher: super::net::EntityPublisher,
    pub(crate) mirror: super::net::EntityMirror,
    pub(crate) promotions: super::promotion::Promotions,
    script_rows: Vec<EntitySystemRow>,
    overrides: Overrides,
    phase_ms: [f32; SystemPhase::ALL.len()],
}

impl Default for Entities {
    fn default() -> Self {
        Self::new()
    }
}

fn phase(phase: SystemPhase) -> Phase {
    Phase(phase.index() as u8)
}

fn system_phase(phase: Phase) -> SystemPhase {
    SystemPhase::ALL
        .into_iter()
        .find(|p| p.index() == phase.0 as usize)
        .expect("a SystemPhase")
}

impl Entities {
    pub fn new() -> Self {
        let mut world = EntityWorld::new();
        let ids = builtin::register(&mut world);
        let fields = BuiltinFields {
            position: world.field(Transform::position),
            rotation: world.field(Transform::rotation),
            scale: world.field(Transform::scale),
            linear: world.field(Velocity::linear),
            angular: world.field(Velocity::angular),
            gravity: world.field(Gravity::scale),
            remaining: world.field(Lifetime::remaining),
            attached_instance: world.field(AttachedTo::instance),
            attached_position: world.field(AttachedTo::offset_position),
            attached_rotation: world.field(AttachedTo::offset_rotation),
            attached_scale: world.field(AttachedTo::offset_scale),
            mesh_asset: world.field(builtin::Mesh::asset),
            tint: world.field(builtin::Renderable::color),
            cull_distance: world.field(builtin::LodRange::cull_distance),
            wind_stiffness: world.field(builtin::Wind::stiffness),
            wind_phase: world.field(builtin::Wind::phase),
            saved_cell: world.field(builtin::SavedRow::cell),
            saved_row: world.field(builtin::SavedRow::row),
            promotable_template: world.field(builtin::Promotable::template),
            collider_shape: world.field(builtin::Collider::shape),
            collider_size: world.field(builtin::Collider::size),
            projectile_radius: world.field(builtin::Projectile::radius),
            projectile_ignore_owner: world.field(builtin::Projectile::ignore_owner),
            replicated: world.field(builtin::Replicated::id),
        };
        world.set_spatial(fields.position, CELL_SIZE);
        let attached = world
            .query()
            .write::<Transform>()
            .read::<AttachedTo>()
            .build();
        let projectiles = world
            .query()
            .read::<Transform>()
            .read::<Velocity>()
            .read::<builtin::Projectile>()
            .build();
        let params = Arc::new(FrameParams::default());
        params.set_gravity(Vec3::new(0.0, -crate::world::DEFAULT_GRAVITY, 0.0));
        let mut entities = Entities {
            world,
            schedule: Schedule::new(),
            ids,
            fields,
            meshes: MeshTable::default(),
            owners: Owners::default(),
            settled: FxHashMap::default(),
            attach_targets: Vec::new(),
            attach_index: FxHashMap::default(),
            attach_poses: Vec::new(),
            attached,
            params,
            settled_topology: u64::MAX,
            spawners: Default::default(),
            foliages: None,
            scripts: Default::default(),
            projectiles,
            projectile_hits: Vec::new(),
            sweep: Default::default(),
            publisher: Default::default(),
            mirror: Default::default(),
            promotions: Default::default(),
            script_rows: Vec::new(),
            overrides: Overrides::default(),
            phase_ms: [0.0; SystemPhase::ALL.len()],
        };
        entities.add_builtin_systems();
        entities
    }

    fn add_builtin_systems(&mut self) {
        let f = self.fields;
        let params = Arc::clone(&self.params);
        let gravity = self
            .world
            .query()
            .write::<Velocity>()
            .read::<Gravity>()
            .build();
        self.overrides.ids[EngineSystem::Gravity.index()] = Some(self.schedule.add(
            "gravity",
            phase(SystemPhase::BeforeSimulation),
            vec![gravity],
            move |ctx| {
                let pull = params.gravity() * ctx.dt;
                ctx.par_for_each_chunk(0, |chunk, _| {
                    let velocity = chunk.write(f.linear);
                    for (velocity, scale) in velocity.iter_mut().zip(chunk.read(f.gravity)) {
                        *velocity += pull * *scale;
                    }
                });
            },
        ));
        let motion = self
            .world
            .query()
            .write::<Transform>()
            .read::<Velocity>()
            .build();
        self.overrides.ids[EngineSystem::Motion.index()] = Some(self.schedule.add(
            "motion",
            phase(SystemPhase::BeforeSimulation),
            vec![motion],
            move |ctx| {
                let dt = ctx.dt;
                ctx.par_for_each_chunk(0, |chunk, _| {
                    let linear = chunk.read(f.linear);
                    if linear.iter().any(|v| *v != Vec3::ZERO) {
                        let position = chunk.write(f.position);
                        for (position, linear) in position.iter_mut().zip(linear) {
                            *position += *linear * dt;
                        }
                    }
                    let angular = chunk.read(f.angular);
                    let half_dt = 0.5 * dt;
                    let max_spin_sq = 0.01 / (half_dt * half_dt).max(1e-12);
                    let mut any_spin = false;
                    let mut fast_step = true;
                    for spin in angular {
                        let sq = spin.length_squared();
                        if sq > 0.0 {
                            any_spin = true;
                            if sq > max_spin_sq {
                                fast_step = false;
                                break;
                            }
                        }
                    }
                    if !any_spin {
                        return;
                    }
                    let rotation = chunk.write(f.rotation);
                    if fast_step {
                        for (rotation, spin) in rotation.iter_mut().zip(angular) {
                            let s = *spin * half_dt;
                            let r = *rotation;
                            let qx = r.x + s.x * r.w + s.y * r.z - s.z * r.y;
                            let qy = r.y + s.y * r.w + s.z * r.x - s.x * r.z;
                            let qz = r.z + s.z * r.w + s.x * r.y - s.y * r.x;
                            let qw = r.w - s.x * r.x - s.y * r.y - s.z * r.z;
                            let inv = 1.5 - 0.5 * (qx * qx + qy * qy + qz * qz + qw * qw);
                            *rotation = Quat::from_xyzw(qx * inv, qy * inv, qz * inv, qw * inv);
                        }
                    } else {
                        for (rotation, spin) in rotation.iter_mut().zip(angular) {
                            if *spin != Vec3::ZERO {
                                let s = *spin * half_dt;
                                let dq = Quat::from_xyzw(s.x, s.y, s.z, 0.0) * *rotation;
                                *rotation = (*rotation + dq).normalize();
                            }
                        }
                    }
                });
            },
        ));
        let lifetime = self.world.query().write::<Lifetime>().build();
        self.overrides.ids[EngineSystem::Lifetime.index()] = Some(self.schedule.add(
            "lifetime",
            phase(SystemPhase::BeforeSimulation),
            vec![lifetime],
            move |ctx| {
                let dt = ctx.dt;
                ctx.par_for_each_chunk(0, |chunk, commands| {
                    let entities = chunk.entities();
                    for (i, remaining) in chunk.write(f.remaining).iter_mut().enumerate() {
                        *remaining -= dt;
                        if *remaining <= 0.0 {
                            commands.despawn(entities[i]);
                        }
                    }
                });
            },
        ));
    }

    pub fn world(&self) -> &EntityWorld {
        &self.world
    }

    pub fn projectile_hits(&self) -> &[super::ProjectileHit] {
        &self.projectile_hits
    }

    pub fn publisher_mut(&mut self) -> &mut super::net::EntityPublisher {
        &mut self.publisher
    }

    pub fn mirrored(&self) -> usize {
        self.mirror.len()
    }

    pub(crate) fn projectiles_and_world(&mut self) -> (&mut QueryState, &EntityWorld) {
        (&mut self.projectiles, &self.world)
    }

    pub fn override_engine_system(&mut self, system: EngineSystem, holder: InstanceId) {
        let holders = &mut self.overrides.holders[system.index()];
        if !holders.contains(&holder) {
            holders.push(holder);
        }
        self.apply_override(system);
    }

    pub fn restore_engine_system(&mut self, system: EngineSystem, holder: InstanceId) -> bool {
        let holders = &mut self.overrides.holders[system.index()];
        let before = holders.len();
        holders.retain(|&h| h != holder);
        let held = holders.len() != before;
        self.apply_override(system);
        held
    }

    pub fn engine_system_enabled(&self, system: EngineSystem) -> bool {
        self.overrides.holders[system.index()].is_empty()
    }

    fn apply_override(&mut self, system: EngineSystem) {
        if let Some(id) = self.overrides.ids[system.index()] {
            let enabled = self.engine_system_enabled(system);
            self.schedule.set_enabled(id, enabled);
        }
    }

    fn settle_overrides(&mut self, arena: &InstanceArena) {
        for system in EngineSystem::ALL {
            let holders = &mut self.overrides.holders[system.index()];
            if holders.is_empty() {
                continue;
            }
            let before = holders.len();
            holders.retain(|&h| in_tree(arena, h));
            if holders.len() != before {
                self.apply_override(system);
            }
        }
    }

    pub fn world_mut(&mut self) -> &mut EntityWorld {
        &mut self.world
    }

    pub(crate) fn add_native_system(
        &mut self,
        name: &str,
        which: SystemPhase,
        queries: Vec<QueryState>,
        run: impl FnMut(&mut asterune_entities::SystemContext<'_>) + Send + Sync + 'static,
    ) -> SystemId {
        self.schedule.add(name, phase(which), queries, run)
    }

    pub fn schedule_mut(&mut self) -> &mut Schedule {
        &mut self.schedule
    }

    pub fn ids(&self) -> BuiltinIds {
        self.ids
    }

    pub fn fields(&self) -> BuiltinFields {
        self.fields
    }

    pub fn meshes(&self) -> &MeshTable {
        &self.meshes
    }

    pub fn meshes_mut(&mut self) -> &mut MeshTable {
        &mut self.meshes
    }

    pub fn len(&self) -> usize {
        self.world.len()
    }

    pub fn is_empty(&self) -> bool {
        self.world.is_empty()
    }

    pub(crate) fn capture(&self) -> EntitiesSnapshot {
        let mut by_instance: Vec<(InstanceId, u32)> = self
            .owners
            .by_instance
            .iter()
            .map(|(instance, owner)| (*instance, owner.0))
            .collect();
        by_instance.sort_unstable();
        let mut by_part: Vec<(InstanceId, u64, u32)> = self
            .owners
            .by_part
            .iter()
            .map(|((instance, key), owner)| (*instance, *key, owner.0))
            .collect();
        by_part.sort_unstable();
        EntitiesSnapshot {
            world: self.world.save_world(),
            owners: self.owners.instances.clone(),
            by_instance,
            by_part,
            meshes: self.meshes.save(),
        }
    }

    pub(crate) fn restore(
        &mut self,
        snapshot: &EntitiesSnapshot,
    ) -> Result<(usize, asterune_entities::Migration, Vec<u32>), String> {
        let owners: Vec<OwnerId> = self.world.owners().map(|(owner, _)| owner).collect();
        for owner in owners {
            self.world.despawn_owner(owner);
        }
        self.world.despawn_owner(OwnerId::NONE);
        let mut restored = Owners::default();
        for instance in &snapshot.owners {
            restored.make(*instance);
        }
        restored.by_instance = snapshot
            .by_instance
            .iter()
            .map(|(instance, owner)| (*instance, OwnerId(*owner)))
            .collect();
        restored.by_part = snapshot
            .by_part
            .iter()
            .map(|(instance, key, owner)| ((*instance, *key), OwnerId(*owner)))
            .collect();
        self.owners = restored;
        self.settled.clear();
        let boxes = self.meshes.load(&snapshot.meshes);
        let (count, migration) = self
            .world
            .load_world(&snapshot.world)
            .map_err(|error| error.to_string())?;
        Ok((count, migration, boxes))
    }

    pub fn owner_for(&mut self, instance: InstanceId) -> OwnerId {
        if let Some(&owner) = self.owners.by_instance.get(&instance) {
            return owner;
        }
        let owner = self.owners.make(instance);
        self.owners.by_instance.insert(instance, owner);
        owner
    }

    pub fn owner_for_part(&mut self, instance: InstanceId, key: u64) -> OwnerId {
        if let Some(&owner) = self.owners.by_part.get(&(instance, key)) {
            return owner;
        }
        let owner = self.owners.make(instance);
        self.owners.by_part.insert((instance, key), owner);
        owner
    }

    pub(super) fn owner_of_part(&self, instance: InstanceId, key: u64) -> Option<OwnerId> {
        self.owners.by_part.get(&(instance, key)).copied()
    }

    pub fn owners_of_instance(&self, instance: InstanceId) -> &[OwnerId] {
        self.owners
            .of_instance
            .get(&instance)
            .map_or(&[], Vec::as_slice)
    }

    pub fn instance_of(&self, owner: OwnerId) -> Option<InstanceId> {
        owner
            .0
            .checked_sub(1)
            .and_then(|i| self.owners.instances.get(i as usize))
            .copied()
    }

    pub fn count_for(&self, instance: InstanceId) -> usize {
        self.owners_of_instance(instance)
            .iter()
            .map(|&owner| self.world.owner_len(owner))
            .sum()
    }

    pub fn owner_counts(&self) -> Vec<(InstanceId, usize)> {
        let mut by_instance: FxHashMap<InstanceId, usize> = FxHashMap::default();
        for (owner, n) in self.world.owners() {
            if let Some(instance) = self.instance_of(owner) {
                *by_instance.entry(instance).or_default() += n;
            }
        }
        by_instance.into_iter().collect()
    }

    pub fn adopt_tree(&mut self) {
        self.settled_topology = u64::MAX;
    }

    pub fn settle_owners(&mut self, arena: &InstanceArena) {
        let topology = arena.topology_revision();
        if topology == self.settled_topology {
            return;
        }
        self.settled_topology = topology;
        let mut checked = std::mem::take(&mut self.settled);
        checked.clear();
        for (index, &instance) in self.owners.instances.iter().enumerate() {
            let owner = OwnerId(index as u32 + 1);
            if self.world.owner_len(owner) > 0
                && !*checked
                    .entry(instance)
                    .or_insert_with(|| in_tree(arena, instance))
            {
                self.world.despawn_owner(owner);
            }
        }
        self.settled = checked;
    }

    pub fn attach_target(&mut self, instance: InstanceId) -> u32 {
        if let Some(&handle) = self.attach_index.get(&instance) {
            return handle;
        }
        self.attach_targets.push(instance);
        let handle = self.attach_targets.len() as u32 - 1;
        self.attach_index.insert(instance, handle);
        handle
    }

    fn sync_attached(&mut self, arena: &InstanceArena) {
        if self.attach_targets.is_empty() || !self.engine_system_enabled(EngineSystem::Attach) {
            return;
        }
        let mut poses = std::mem::take(&mut self.attach_poses);
        poses.clear();
        poses.extend(
            self.attach_targets
                .iter()
                .map(|&id| arena.world_pose(id).map(Into::into)),
        );
        let f = self.fields;
        self.attached.for_each_chunk(&mut self.world, |chunk| {
            let position = chunk.write(f.position);
            let rotation = chunk.write(f.rotation);
            let scale = chunk.write(f.scale);
            let target = chunk.read(f.attached_instance);
            let (offset, turn, size) = (
                chunk.read(f.attached_position),
                chunk.read(f.attached_rotation),
                chunk.read(f.attached_scale),
            );
            for i in 0..chunk.len() {
                if let Some(Some((at, facing))) = poses.get(target[i] as usize) {
                    position[i] = *at + *facing * offset[i];
                    rotation[i] = *facing * turn[i];
                    scale[i] = size[i];
                }
            }
        });
        self.attach_poses = poses;
    }

    pub fn run_phase(
        &mut self,
        arena: &InstanceArena,
        which: SystemPhase,
        dt: f32,
        gravity: Vec3,
        focus: Option<Vec3>,
    ) {
        let started = Instant::now();
        match which {
            SystemPhase::BeforeAnimation => self.settle_owners(arena),
            SystemPhase::BeforeSimulation => {
                self.params.set_gravity(gravity);
                self.settle_owners(arena);
                self.settle_overrides(arena);
                super::foliage::step(self, arena, focus);
            }
            SystemPhase::Render => self.sync_attached(arena),
            _ => {}
        }
        if self.schedule.has_phase(phase(which)) && !self.world.is_empty() {
            let (schedule, world) = (&mut self.schedule, &mut self.world);
            super::pool().install(|| schedule.run_phase(world, phase(which), dt));
        }
        if which == SystemPhase::BeforeSimulation {
            super::spawner::step(self, arena, dt);
        }
        self.phase_ms[which.index()] = started.elapsed().as_secs_f32() * 1000.0;
    }

    pub fn add_phase_ms(&mut self, phase: SystemPhase, ms: f32) {
        self.phase_ms[phase.index()] += ms;
    }

    pub fn phase_ms(&self) -> [f32; SystemPhase::ALL.len()] {
        self.phase_ms
    }

    pub fn report(&self, arena: &InstanceArena) -> EntityWorldReport {
        let memory = self.world.memory();
        let mut owners: Vec<OwnerRow> = self
            .owner_counts()
            .into_iter()
            .filter_map(|(id, n)| {
                let node = arena.get(id)?;
                Some(OwnerRow {
                    name: arena.full_name(id).unwrap_or_else(|| node.name.clone()),
                    class: node.class.name().to_owned(),
                    entities: n as u64,
                })
            })
            .collect();
        owners.sort_by(|a, b| {
            b.entities
                .cmp(&a.entities)
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut archetypes: Vec<ArchetypeRow> = memory
            .per_archetype
            .into_iter()
            .map(|(components, entities, chunks)| ArchetypeRow {
                components,
                entities: entities as u64,
                chunks: chunks as u64,
            })
            .collect();
        archetypes.sort_by_key(|a| std::cmp::Reverse(a.entities));
        let mut components: Vec<ComponentRow> = memory
            .per_component
            .into_iter()
            .map(|(name, bytes)| ComponentRow {
                name,
                bytes: bytes as u64,
            })
            .collect();
        components.sort_by_key(|c| std::cmp::Reverse(c.bytes));
        EntityWorldReport {
            entities: memory.entities as u64,
            archetypes,
            chunks: memory.chunks as u64,
            chunk_bytes: memory.chunk_bytes as u64,
            spare_chunks: memory.spare_chunks as u64,
            cells: memory.cells as u64,
            cell_size: CELL_SIZE,
            components,
            owners,
            meshes: self.meshes.len() as u64,
            phases: SystemPhase::ALL
                .into_iter()
                .filter(|p| self.phase_ms[p.index()] > 0.0)
                .map(|p| PhaseRow {
                    phase: p.name().to_owned(),
                    ms: self.phase_ms[p.index()],
                })
                .collect(),
        }
    }

    pub fn script_rows_mut(&mut self) -> &mut Vec<EntitySystemRow> {
        &mut self.script_rows
    }

    pub fn schedule_rows(&self) -> Vec<EntitySystemRow> {
        let mut rows = self.engine_schedule_rows();
        rows.extend(self.script_rows.iter().cloned());
        rows
    }

    fn engine_schedule_rows(&self) -> Vec<EntitySystemRow> {
        self.schedule
            .reports(&self.world)
            .into_iter()
            .map(
                |SystemReport {
                     name,
                     phase,
                     ms,
                     rows,
                     reads,
                     writes,
                     batch,
                     enabled,
                     ..
                 }| EntitySystemRow {
                    name,
                    phase: system_phase(phase),
                    ms,
                    rows,
                    reads,
                    writes,
                    batch,
                    enabled,
                },
            )
            .collect()
    }

    pub fn schedule_conflicts(&self) -> Vec<(SystemPhase, ScheduleConflict)> {
        self.schedule
            .conflicts(&self.world)
            .into_iter()
            .map(|c| (system_phase(c.phase), c))
            .collect()
    }
}

pub fn in_tree(arena: &InstanceArena, instance: InstanceId) -> bool {
    let mut cursor = Some(instance);
    let mut last = None;
    while let Some(id) = cursor {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if node.destroyed {
            return false;
        }
        last = Some(node.class);
        cursor = node.parent;
    }
    last == Some(ClassId::DataModel)
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct EntitiesSnapshot {
    world: Vec<u8>,
    owners: Vec<InstanceId>,
    by_instance: Vec<(InstanceId, u32)>,
    by_part: Vec<(InstanceId, u64, u32)>,
    meshes: Vec<super::meshes::SavedMesh>,
}
