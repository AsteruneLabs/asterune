use asterune_entities::Cell;
use rapier3d::na::{Quaternion, UnitQuaternion};
use rapier3d::prelude::*;
use rustc_hash::FxHashMap;

use crate::entities::{Collider, Entities};
use crate::physics::contacts::encode_contact_properties;
use crate::physics::types::PhysicsWorld;

#[derive(Default)]
pub(crate) struct EntityBodies {
    body: Option<RigidBodyHandle>,
    world: u64,
    cells: FxHashMap<Cell, (ColliderHandle, (u64, u64))>,
    seen: FxHashMap<Cell, (u64, u64)>,
}

impl PhysicsWorld {
    pub(crate) fn sync_entity_colliders(&mut self, entities: &Entities) {
        let world = entities.world();
        let mut state = std::mem::take(&mut self.entity_bodies);
        if state.world != world.id() {
            self.disturb();
            for (_, (handle, _)) in state.cells.drain() {
                self.colliders
                    .remove(handle, &mut self.islands, &mut self.bodies, true);
            }
            state.world = world.id();
        }
        let ids = entities.ids();
        let has_colliders = world.registry().len() > ids.collider.0 as usize;
        if !has_colliders || (world.is_empty() && state.cells.is_empty()) {
            self.entity_bodies = state;
            return;
        }
        state.seen.clear();
        let mut query = world.read_query_without(&[ids.transform, ids.collider], &[ids.velocity]);
        query.for_each_chunk_ref(world, |chunk| {
            let tick = chunk
                .changed_tick(ids.transform)
                .unwrap_or(0)
                .max(chunk.changed_tick(ids.collider).unwrap_or(0));
            let entry = state.seen.entry(chunk.cell()).or_insert((0, 0));
            entry.0 += chunk.len() as u64;
            entry.1 = entry.1.max(tick);
        });
        let gone: Vec<Cell> = state
            .cells
            .iter()
            .filter(|(cell, (_, built))| state.seen.get(cell) != Some(built))
            .map(|(cell, _)| *cell)
            .collect();
        if !gone.is_empty() {
            self.disturb();
        }
        for cell in gone {
            if let Some((handle, _)) = state.cells.remove(&cell) {
                self.colliders
                    .remove(handle, &mut self.islands, &mut self.bodies, true);
            }
        }
        let wanted: Vec<(Cell, (u64, u64))> = state
            .seen
            .iter()
            .filter(|(cell, _)| !state.cells.contains_key(cell))
            .map(|(c, s)| (*c, *s))
            .collect();
        if wanted.is_empty() {
            self.entity_bodies = state;
            return;
        }
        self.disturb();
        let body = *state.body.get_or_insert_with(|| {
            self.bodies
                .insert(RigidBodyBuilder::fixed().user_data(0).build())
        });
        let fields = entities.fields();
        let (shape_of, size_of) = (fields.collider_shape, fields.collider_size);
        let wood_id = crate::enums::MATERIALS
            .iter()
            .position(|(name, _)| *name == "Wood")
            .unwrap_or(0) as u8;
        let wood = crate::enums::material_physical_properties(wood_id);
        for (cell, signature) in wanted {
            let mut shapes: Vec<(Isometry<Real>, SharedShape)> = Vec::new();
            let mut cell_query =
                world.read_query_without(&[ids.transform, ids.collider], &[ids.velocity]);
            cell_query.set_region(asterune_entities::Region::Cells(vec![cell]));
            cell_query.for_each_chunk_ref(world, |chunk| {
                let (position, rotation, scale) = (
                    chunk.read(fields.position),
                    chunk.read(fields.rotation),
                    chunk.read(fields.scale),
                );
                let (shape, size) = (chunk.read(shape_of), chunk.read(size_of));
                for i in 0..chunk.len() {
                    let (p, q) = (position[i], rotation[i]);
                    let s = size[i] * scale[i].abs().max(1e-3);
                    let (local, collider) = match shape[i] {
                        Collider::BALL => (glam::Vec3::ZERO, SharedShape::ball(s.x * 0.5)),
                        Collider::CAPSULE => {
                            let radius = (s.x * 0.5).max(0.01);
                            let half = (s.y * 0.5 - radius).max(0.0);
                            (
                                glam::Vec3::new(0.0, s.y * 0.5, 0.0),
                                SharedShape::capsule_y(half, radius),
                            )
                        }
                        _ => (
                            glam::Vec3::ZERO,
                            SharedShape::cuboid(s.x * 0.5, s.y * 0.5, s.z * 0.5),
                        ),
                    };
                    let centre = p + q * local;
                    let isometry = Isometry::from_parts(
                        Translation::new(centre.x, centre.y, centre.z),
                        UnitQuaternion::from_quaternion(Quaternion::new(q.w, q.x, q.y, q.z)),
                    );
                    shapes.push((isometry, collider));
                }
            });
            if shapes.is_empty() {
                continue;
            }
            let built = ColliderBuilder::compound(shapes)
                .friction(wood.friction)
                .restitution(wood.elasticity)
                .user_data(encode_contact_properties(wood))
                .build();
            let handle = self
                .colliders
                .insert_with_parent(built, body, &mut self.bodies);
            state.cells.insert(cell, (handle, signature));
        }
        self.entity_bodies = state;
    }

    pub(crate) fn entity_collider_cells(&self) -> usize {
        self.entity_bodies.cells.len()
    }
}
