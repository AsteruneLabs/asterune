use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{EntityWorld, OwnerId};
use rustc_hash::FxHashMap;

use super::builtin::{Gravity, Lifetime, Mesh, Transform, Velocity};
use super::host::Entities;
use super::meshes::MeshAsset;
use crate::instance::object::{ComponentKind, EntitySpawner, Shape};
use crate::instance::{InstanceArena, InstanceId, Region};

struct Filled {
    settings: EntitySpawner,
    region: Region,
    asset: u32,
}

#[derive(Default)]
pub(crate) struct Spawners {
    seen: FxHashMap<InstanceId, Filled>,
    live: Vec<InstanceId>,
    rng: u64,
}

impl Spawners {
    fn next(&mut self) -> f32 {
        if self.rng == 0 {
            self.rng = 0x9E37_79B9_7F4A_7C15;
        }
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        ((self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / (1u64 << 24) as f32
    }

    fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }

    fn direction(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(self.signed(), self.signed(), self.signed());
            let length = v.length_squared();
            if length > 1e-4 && length <= 1.0 {
                return v / length.sqrt();
            }
        }
    }
}

const PART: u64 = 0;

impl Entities {
    pub fn spawned_by(&self, instance: InstanceId) -> usize {
        self.owner_of_part(instance, PART)
            .map_or(0, |owner| self.world().owner_len(owner))
    }
}

pub(super) fn step(entities: &mut Entities, arena: &InstanceArena, _dt: f32) {
    let ids = arena.builtin_ids(ComponentKind::EntitySpawner);
    if ids.is_empty() && entities.spawners.seen.is_empty() {
        return;
    }
    let mut live = std::mem::take(&mut entities.spawners.live);
    live.clear();
    for &id in ids.iter() {
        let Some(settings) = arena.object(id).and_then(|object| object.entity_spawner()) else {
            continue;
        };
        if !super::host::in_tree(arena, id) {
            continue;
        }
        let Some(region) = arena.region(id) else {
            continue;
        };
        live.push(id);
        let owner = entities.owner_for_part(id, PART);
        let (same, moved_from) = match entities.spawners.seen.get(&id) {
            Some(before) => (
                before.settings == *settings && before.region.size == region.size,
                (before.region != region).then_some(before.region),
            ),
            None => (false, None),
        };
        if !same {
            let asset = entities.meshes_mut().intern(MeshAsset::shape(
                Shape::from_wire_id(settings.shape),
                settings.entity_size,
                settings.color,
            ));
            let filled = Filled {
                settings: settings.clone(),
                region,
                asset,
            };
            if entities.spawners.seen.insert(id, filled).is_some() {
                entities.world_mut().despawn_owner(owner);
            }
        } else if let Some(from) = moved_from {
            carry(entities, owner, from, region);
            if let Some(filled) = entities.spawners.seen.get_mut(&id) {
                filled.region = region;
            }
        }
        if !settings.enabled {
            entities.world_mut().despawn_owner(owner);
            continue;
        }
        let have = entities.world().owner_len(owner);
        let wanted = settings.count as usize;
        if have > wanted {
            entities.world_mut().despawn_owner(owner);
            fill(entities, id, owner, wanted);
        } else if have < wanted {
            fill(entities, id, owner, wanted - have);
        }
    }
    if entities.spawners.seen.len() != live.len() {
        let gone: Vec<InstanceId> = entities
            .spawners
            .seen
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in gone {
            entities.spawners.seen.remove(&id);
            let owner = entities.owner_for_part(id, PART);
            entities.world_mut().despawn_owner(owner);
        }
    }
    entities.spawners.live = live;
}

fn carry(entities: &mut Entities, owner: OwnerId, from: Region, to: Region) {
    let turn = to.rotation * from.rotation.inverse();
    let fields = entities.fields();
    let mut query = entities
        .world_mut()
        .query()
        .write::<Transform>()
        .maybe_write::<Velocity>()
        .build();
    query.for_each_chunk(entities.world_mut(), |chunk| {
        if chunk.owner() != owner {
            return;
        }
        for position in chunk.write(fields.position) {
            *position = to.position + turn * (*position - from.position);
        }
        if turn.angle_between(Quat::IDENTITY) < 1e-6 {
            return;
        }
        for rotation in chunk.write(fields.rotation) {
            *rotation = (turn * *rotation).normalize();
        }
        for field in [fields.linear, fields.angular] {
            if let Some(velocities) = chunk.try_write(field) {
                for velocity in velocities {
                    *velocity = turn * *velocity;
                }
            }
        }
    });
}

fn fill(entities: &mut Entities, id: InstanceId, owner: OwnerId, count: usize) {
    if count == 0 {
        return;
    }
    let mut rng = std::mem::take(&mut entities.spawners);
    let Some(filled) = rng.seen.get(&id) else {
        entities.spawners = rng;
        return;
    };
    let (s, region, asset) = (filled.settings.clone(), filled.region, filled.asset);
    let (speed, spin, lifetime) = (s.speed, s.spin, s.lifetime);
    let place = move |rng: &mut Spawners| {
        let offset = Vec3::new(rng.signed(), rng.signed(), rng.signed()) * region.size * 0.5;
        let transform = Transform {
            position: region.position + region.rotation * offset,
            rotation: Quat::from_axis_angle(rng.direction(), rng.next() * std::f32::consts::TAU),
            scale: 1.0,
        };
        let velocity = Velocity {
            linear: rng.direction() * speed,
            angular: rng.direction() * spin,
        };
        let lifetime = Lifetime {
            remaining: lifetime * (0.25 + 0.75 * rng.next()),
        };
        (transform, velocity, lifetime)
    };
    let mesh = Mesh { asset, variant: 0 };
    let gravity = Gravity {
        scale: s.gravity_scale,
    };
    let moving = s.speed > 0.0 || s.spin > 0.0 || s.gravity_scale != 0.0;
    let mortal = s.lifetime > 0.0;
    let world: &mut EntityWorld = entities.world_mut();
    match (moving, mortal, s.gravity_scale != 0.0) {
        (false, false, _) => {
            world.spawn_batch(owner, (0..count).map(|_| (place(&mut rng).0, mesh)), None);
        }
        (false, true, _) => {
            world.spawn_batch(
                owner,
                (0..count).map(|_| {
                    let (t, _, l) = place(&mut rng);
                    (t, mesh, l)
                }),
                None,
            );
        }
        (true, false, false) => {
            world.spawn_batch(
                owner,
                (0..count).map(|_| {
                    let (t, v, _) = place(&mut rng);
                    (t, mesh, v)
                }),
                None,
            );
        }
        (true, true, false) => {
            world.spawn_batch(
                owner,
                (0..count).map(|_| {
                    let (t, v, l) = place(&mut rng);
                    (t, mesh, v, l)
                }),
                None,
            );
        }
        (true, false, true) => {
            world.spawn_batch(
                owner,
                (0..count).map(|_| {
                    let (t, v, _) = place(&mut rng);
                    (t, mesh, v, gravity)
                }),
                None,
            );
        }
        (true, true, true) => {
            world.spawn_batch(
                owner,
                (0..count).map(|_| {
                    let (t, v, l) = place(&mut rng);
                    (t, mesh, v, l, gravity)
                }),
                None,
            );
        }
    }
    entities.spawners = rng;
}
