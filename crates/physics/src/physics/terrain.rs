use std::collections::HashMap;

use glam::{IVec3, Quat, Vec3};
use rapier3d::prelude::*;

use crate::enums::material_physical_properties;
use crate::instance::terrain::TerrainMaterial;
use crate::physics::buoyancy::rotated_box_bounds;
use crate::physics::contacts::encode_contact_properties;
use crate::physics::types::PhysicsWorld;
use crate::world::ground::Ground;
use crate::world::{Aabb, PrimitiveCollider};

const MARGIN: f32 = 0.5;
const AHEAD: f32 = 0.4;
const SWEEP_EVERY: u32 = 240;

struct Placed {
    mesh: usize,
    handle: ColliderHandle,
}

#[derive(Default)]
pub(crate) struct TerrainBodies {
    ground: Option<Ground>,
    body: Option<RigidBodyHandle>,
    placed: HashMap<IVec3, Placed>,
    version: Option<(u64, u64)>,
    substeps: u32,
}

impl TerrainBodies {
    pub(super) fn set_ground(&mut self, ground: Option<Ground>) {
        self.ground = ground;
    }
}

fn mesh_of(collider: &PrimitiveCollider) -> usize {
    collider.mesh.as_ref().map_or(0, |shape| {
        std::sync::Arc::as_ptr(&shape.0).cast::<()>() as usize
    })
}

impl PhysicsWorld {
    pub(super) fn ground_changed(&self) -> bool {
        self.terrain.version != self.terrain.ground.as_ref().map(Ground::version)
    }

    pub(super) fn place_ground(&mut self, dt: f32) {
        let Some(ground) = self.terrain.ground.clone() else {
            if !self.terrain.placed.is_empty() {
                self.remove_ground(|_| true);
            }
            self.terrain.version = None;
            return;
        };
        let changed = self.terrain.version != Some(ground.version());
        self.terrain.version = Some(ground.version());
        self.terrain.substeps += 1;
        let sweep = self.terrain.substeps >= SWEEP_EVERY;
        if sweep {
            self.terrain.substeps = 0;
        }
        let mut wanted: HashMap<IVec3, PrimitiveCollider> = HashMap::new();
        for index in 0..self.dynamic_entries.len() {
            let (id, handle) = self.dynamic_entries[index];
            let (Some(entry), Some(body)) = (self.entries.get(&id), self.bodies.get(handle)) else {
                continue;
            };
            if body.is_sleeping() && !changed && !sweep {
                continue;
            }
            let (at, turn, speed) = (body.translation(), body.rotation(), body.linvel());
            let turn = Quat::from_xyzw(turn.i, turn.j, turn.k, turn.w);
            let center = Vec3::new(at.x, at.y, at.z) + turn * entry.synced.size_offset;
            let (min, max) = rotated_box_bounds(center, turn, entry.synced.size.abs() * 0.5);
            let speed = Vec3::new(speed.x, speed.y, speed.z);
            let reached = |seconds: f32| {
                let way = speed * seconds;
                Aabb {
                    min: min + way.min(Vec3::ZERO) - MARGIN,
                    max: max + way.max(Vec3::ZERO) + MARGIN,
                }
            };
            ground.visit(&reached(dt), |cube, collider| {
                wanted.entry(cube).or_insert_with(|| collider.clone());
            });
            if speed.length_squared() > 25.0 {
                ground.prepare(&reached(AHEAD));
            }
        }
        if changed || sweep {
            self.remove_ground(|(cube, placed)| {
                wanted
                    .get(cube)
                    .is_none_or(|collider| mesh_of(collider) != placed.mesh)
            });
        }
        if wanted
            .keys()
            .all(|cube| self.terrain.placed.contains_key(cube))
        {
            return;
        }
        let body = *self
            .terrain
            .body
            .get_or_insert_with(|| self.bodies.insert(RigidBodyBuilder::fixed().build()));
        let look = material_physical_properties(TerrainMaterial::GRASS.wire().expect("a material"));
        for (cube, collider) in wanted {
            if self.terrain.placed.contains_key(&cube) {
                continue;
            }
            let (shape, transform) = collider.rapier_shape_and_transform();
            let built = ColliderBuilder::new(shape)
                .position(transform)
                .friction(look.friction)
                .restitution(look.elasticity)
                .user_data(encode_contact_properties(look))
                .build();
            let handle = self
                .colliders
                .insert_with_parent(built, body, &mut self.bodies);
            let mesh = mesh_of(&collider);
            self.terrain.placed.insert(cube, Placed { mesh, handle });
        }
    }

    fn remove_ground(&mut self, gone: impl Fn((&IVec3, &Placed)) -> bool) {
        let cubes: Vec<IVec3> = self
            .terrain
            .placed
            .iter()
            .filter(|placed| gone(*placed))
            .map(|(cube, _)| *cube)
            .collect();
        for cube in cubes {
            if let Some(placed) = self.terrain.placed.remove(&cube) {
                self.colliders
                    .remove(placed.handle, &mut self.islands, &mut self.bodies, true);
            }
        }
    }

    pub(crate) fn terrain_collider_count(&self) -> usize {
        self.terrain.placed.len()
    }
}
