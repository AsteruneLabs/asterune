mod builtin;
#[doc(hidden)]
pub mod foliage;
mod host;
mod inspect;
mod meshes;
pub mod net;
mod projectiles;
mod promotion;
pub mod script;
mod spawner;
#[cfg(test)]
mod tests;

pub use asterune_entities as storage;
pub use builtin::{
    AttachedTo, BUILTIN_NAMES, BuiltinIds, COLLIDER_SHAPES, Collider, Gravity, Lifetime, LodRange,
    Mesh, NonUniformScale, Projectile, Promotable, Renderable, Replicated, SavedRow, Transform,
    Velocity, Wind,
};
pub(crate) use host::EntitiesSnapshot;
#[doc(hidden)]
pub use host::in_tree;
pub use host::{
    ArchetypeRow, BuiltinFields, CELL_SIZE, ComponentRow, EngineSystem, Entities, EntitySystemRow,
    EntityWorldReport, OwnerRow, PhaseRow,
};
pub use inspect::{
    EntityBounds, EntityInspection, FoliagePlacementRef, InspectedComponent, InspectedField,
};
pub use meshes::{
    MeshAsset, MeshGeometry, MeshPart, MeshSource, MeshTable, WornSurface, picture_tint,
};
pub use projectiles::ProjectileHit;
pub use promotion::{PromotionEvent, PromotionTemplate};

use crate::instance::{InstanceArena, InstanceComponent, InstanceId};
use crate::system_phase::SystemPhase;
use crate::world::World;

const TOPPLE_RAD_PER_S: f32 = 0.6;

pub fn pool() -> &'static rayon::ThreadPool {
    #[cfg(target_family = "wasm")]
    return asterune_platform::pool::shared();
    #[cfg(not(target_family = "wasm"))]
    machine_pool()
}

#[cfg(not(target_family = "wasm"))]
fn machine_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let machine = asterune_platform::thread::available_parallelism().map_or(4, |n| n.get());
        let threads = machine.saturating_sub(2).clamp(1, 8);
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("entities-{i}"))
            .build()
            .expect("the entity thread pool")
    })
}

pub fn authored_count(arena: &InstanceArena, id: InstanceId) -> Option<usize> {
    let spawner = arena.object(id)?.entity_spawner()?;
    Some(if spawner.enabled {
        spawner.count as usize
    } else {
        0
    })
}

impl World {
    pub fn entities(&self) -> &Entities {
        &self.entities
    }

    pub fn entities_mut(&mut self) -> &mut Entities {
        &mut self.entities
    }

    #[doc(hidden)]
    pub fn entities_with_instances(&mut self) -> (&mut Entities, &InstanceArena) {
        (&mut self.entities, &self.data_model.instances)
    }

    pub fn run_entity_phase(&mut self, phase: SystemPhase, dt: f32) {
        let bridges = (phase == SystemPhase::BeforeSimulation).then(|| {
            let started = asterune_platform::time::Instant::now();
            self.promote_by_distance();
            self.sweep_projectiles(dt);
            started.elapsed().as_secs_f32() * 1000.0
        });
        let gravity = self.world_gravity();
        let focus = self.streaming_focus();
        let World {
            entities,
            data_model,
            ..
        } = self;
        entities.run_phase(&data_model.instances, phase, dt, gravity, focus);
        if let Some(ms) = bridges {
            entities.add_phase_ms(phase, ms);
        }
        if let Some(stage) = crate::native::stage_of(phase) {
            self.run_native_stage(stage);
        }
    }

    pub fn streaming_focus(&self) -> Option<asterune_entities::glam::Vec3> {
        use crate::datamodel::{RuntimeContext, SimulationState};
        match (self.data_model.context(), self.data_model.simulation()) {
            (RuntimeContext::Server, _) | (RuntimeContext::Studio, SimulationState::Editing) => {
                return None;
            }
            _ => {}
        }
        let camera = self.current_camera()?;
        match &self.node(camera)?.component {
            InstanceComponent::Camera(camera) => Some(camera.position),
            _ => None,
        }
    }

    pub fn promote_foliage(
        &mut self,
        foliage: InstanceId,
        near: asterune_entities::glam::Vec3,
        radius: f32,
    ) -> Option<InstanceId> {
        let types = match &self.node(foliage)?.component {
            InstanceComponent::Foliage(f) => f.types.clone(),
            _ => return None,
        };
        let root = self.data_model.root;
        let templates: Vec<Option<InstanceId>> = types
            .iter()
            .map(|t| crate::instance::paths::resolve_path(self.instances(), root, &t.template))
            .collect();
        if templates.iter().all(Option::is_none) {
            return None;
        }
        let choppable: Vec<bool> = templates.iter().map(Option::is_some).collect();
        let chopped = self
            .entities
            .chop_foliage(foliage, near, radius, &choppable)?;
        let source = templates[chopped.kind]?;
        let world_root = self.world_root_id();
        let arena = self.instances_mut();
        let model = arena.clone_subtree(source).ok()?;
        arena.set_parent(model, Some(world_root)).ok()?;
        stand_template(
            arena,
            model,
            chopped.position,
            chopped.rotation,
            chopped.scale,
        );
        use asterune_entities::glam::Vec3;
        let away = Vec3::new(
            chopped.position.x - near.x,
            0.0,
            chopped.position.z - near.z,
        );
        let away = away.try_normalize().unwrap_or(Vec3::X);
        let spin = Vec3::Y.cross(away) * TOPPLE_RAD_PER_S;
        let has_body = std::iter::once(model)
            .chain(arena.descendants(model))
            .any(|id| arena.object(id).is_some_and(|object| object.body.is_some()));
        if !has_body {
            let _ = arena.add_builtin(
                model,
                crate::instance::object::BuiltinComponent::RigidBody(Box::default()),
            );
        }
        let bodies: Vec<InstanceId> = std::iter::once(model)
            .chain(arena.descendants(model))
            .filter(|id| {
                arena
                    .object(*id)
                    .is_some_and(|object| object.body.is_some())
            })
            .collect();
        for id in bodies {
            let Some(pose) = arena.world_pose(id) else {
                continue;
            };
            let _ = arena.edit_builtin(
                id,
                crate::instance::object::ComponentKind::RigidBody,
                |object| {
                    if let Some(body) = object.body.as_deref_mut() {
                        body.mode = crate::instance::object::BodyMode::Dynamic;
                        body.angular_velocity = spin;
                        body.linear_velocity = spin.cross(pose.position - chopped.position);
                    }
                },
            );
        }
        Some(model)
    }
}

#[doc(hidden)]
pub fn template_base(
    arena: &crate::instance::InstanceArena,
    id: InstanceId,
) -> Option<(asterune_entities::glam::Vec3, asterune_entities::glam::Quat)> {
    use asterune_entities::glam::{Quat, Vec3};
    let (mut low, mut high) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for each in std::iter::once(id).chain(arena.descendants(id)) {
        let (Some(object), Some(pose)) = (arena.object(each), arena.world_pose(each)) else {
            continue;
        };
        let Some(geometry) = object.geometry.as_ref() else {
            continue;
        };
        let bounds = crate::world::collision_bounds(
            pose.position,
            pose.rotation,
            geometry.size,
            crate::instance::object::Shape::Block,
        );
        low = low.min(bounds.min);
        high = high.max(bounds.max);
    }
    let facing = arena
        .world_pose(id)
        .map_or(Quat::IDENTITY, |pose| pose.rotation);
    low.cmple(high).all().then(|| {
        (
            Vec3::new((low.x + high.x) * 0.5, low.y, (low.z + high.z) * 0.5),
            facing,
        )
    })
}

fn stand_template(
    arena: &mut crate::instance::InstanceArena,
    model: InstanceId,
    position: asterune_entities::glam::Vec3,
    rotation: asterune_entities::glam::Quat,
    scale: f32,
) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let grown = arena.object(model).map_or(1.0, |object| object.scale) * scale;
    arena.scale_object_to(model, grown);
    let Some((base_position, base_rotation)) = template_base(arena, model) else {
        return;
    };
    let Some(frame) = arena.world_pose(model) else {
        return;
    };
    let base = crate::instance::object::Pose::new(base_position, base_rotation);
    let target = crate::instance::object::Pose::new(position, rotation);
    arena.pivot_to(model, target.mul(base.relative(frame)));
}
