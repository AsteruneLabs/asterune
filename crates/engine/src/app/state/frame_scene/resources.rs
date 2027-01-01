use asterune_game_core::World;
use asterune_game_core::enums::MATERIAL_WATER;
use asterune_game_core::instance::object::{ComponentKind, ObjectComponent};
use asterune_game_core::instance::{ComponentClass, InstanceComponent, missing_material_variants};
use asterune_game_protocol::WaterLook;
use asterune_platform::time::{Duration, Instant};
use glam::{Quat, Vec3};

use crate::app::asset_loader::AssetLoader;
use crate::render::{self, Gfx};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(in crate::app) struct SceneResources {
    material_scene_revision: Option<(u64, u64, u64, u64)>,
    material_library: u64,
    material_shader_revisions: Vec<(u64, u64)>,
    decals_cleared: bool,
    fog_textures_synced_empty: bool,
    water_parts: Option<Vec<Submerging>>,
    water_watch: PartWatch,
    surface_watch: PartWatch,
    missing_variants: MissingVariants,
}

#[derive(Default)]
struct MissingVariants {
    waiting: Option<(Vec<String>, Instant)>,
    told: std::collections::HashSet<String>,
}

impl MissingVariants {
    const PATIENCE: Duration = Duration::from_secs(2);

    fn due(&mut self, world: &World, mut unresolved: Vec<String>, now: Instant) -> Vec<String> {
        unresolved.retain(|name| !self.told.contains(name));
        if unresolved.is_empty() {
            self.waiting = None;
            return Vec::new();
        }
        match &self.waiting {
            Some((names, since)) if *names == unresolved => {
                if now.duration_since(*since) < Self::PATIENCE {
                    return Vec::new();
                }
            }
            _ => {
                self.waiting = Some((unresolved, now));
                return Vec::new();
            }
        }
        self.waiting = None;
        self.told.extend(unresolved.iter().cloned());
        missing_material_variants(world)
            .into_iter()
            .filter(|missing| unresolved.contains(&missing.name))
            .map(|missing| missing.to_string())
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Submerging {
    pub(super) position: Vec3,
    pub(super) rotation: Quat,
    pub(super) size: Vec3,
    pub(super) look: WaterLook,
}

impl Submerging {
    fn wave_margin(look: &WaterLook) -> f32 {
        2.0 * look.wave_size.max(0.0)
    }

    pub(super) fn hides_sky(&self, eye: Vec3) -> f32 {
        let deep = render::surface_height(self.position, self.rotation, self.size) - eye.y;
        let waves = Self::wave_margin(&self.look) + 0.05;
        ((deep - waves) / waves).clamp(0.0, 1.0)
    }
}

#[derive(Default)]
struct PartWatch {
    arena_identity: u64,
    log_revision: u64,
    pose_revision: u64,
    watched: std::collections::HashSet<u64>,
    primed: bool,
}

impl PartWatch {
    fn changed(
        &mut self,
        world: &World,
        kind: Option<ComponentKind>,
        pose_sensitive: bool,
        relevant: impl Fn(&ObjectComponent) -> bool,
    ) -> bool {
        let instances = world.instances();
        let arena_identity = instances.identity();
        let touches =
            |id: u64| self.watched.contains(&id) || world.world_object(id).is_some_and(&relevant);
        let pose_changed = pose_sensitive
            && match instances.poses_changed_since(self.pose_revision) {
                None => true,
                Some(mut moved) => moved.any(|id| self.watched.contains(&id)),
            };
        let written_changed = match kind {
            Some(kind) => match instances.builtin_written_since(kind, self.log_revision) {
                None => true,
                Some(mut written) => written.any(touches),
            },
            None => match instances.objects_written_since(self.log_revision) {
                None => true,
                Some(mut written) => written.any(touches),
            },
        };
        let changed = !self.primed
            || self.arena_identity != arena_identity
            || written_changed
            || pose_changed;
        self.primed = true;
        self.arena_identity = arena_identity;
        self.log_revision = instances.global_mutation_revision();
        self.pose_revision = instances.pose_revision();
        changed
    }

    fn watch(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.watched.clear();
        self.watched.extend(ids);
    }
}

fn submerged_in_body(world: &World, eye: Vec3) -> Option<Submerging> {
    const SEEN: f32 = 250.0;
    let waters = world.waters();
    let margin = waters
        .bodies()
        .map(|body| Submerging::wave_margin(&body.look))
        .reduce(f32::max)?;
    let water = waters.at(eye, margin)?;
    let body = waters.body(water.object)?;
    if eye.y > water.height + Submerging::wave_margin(&body.look) {
        return None;
    }
    let low = (eye - SEEN).max(body.surface.min).min(eye);
    let high = (eye + SEEN).min(body.surface.max).max(eye);
    let top = Vec3::new(high.x, water.height, high.z);
    let bottom = Vec3::new(low.x, water.height - SEEN, low.z);
    Some(Submerging {
        position: (top + bottom) * 0.5,
        rotation: Quat::IDENTITY,
        size: top - bottom,
        look: body.look,
    })
}

impl SceneResources {
    pub(super) fn should_sync_fog_textures(&mut self, world: &World) -> bool {
        if !world
            .instances()
            .builtin_ids(ComponentKind::FogVolume)
            .is_empty()
        {
            self.fog_textures_synced_empty = false;
            true
        } else if !self.fog_textures_synced_empty {
            self.fog_textures_synced_empty = true;
            true
        } else {
            false
        }
    }

    pub(super) fn submerged_water(&mut self, world: &World, eye: Vec3) -> Option<Submerging> {
        self.submerged_in_pool(world, eye)
            .or_else(|| submerged_in_body(world, eye))
    }

    fn submerged_in_pool(&mut self, world: &World, eye: Vec3) -> Option<Submerging> {
        let floats = |object: &ObjectComponent| {
            object
                .collider
                .as_ref()
                .is_some_and(|collider| collider.enabled && collider.is_water())
        };
        let is_water = |object: &ObjectComponent| {
            floats(object)
                || object
                    .renderable
                    .as_ref()
                    .is_some_and(|look| look.material == MATERIAL_WATER)
        };
        let extent = |object: &ObjectComponent| {
            if floats(object) {
                object.collider_size().unwrap_or_else(|| object.size())
            } else {
                object.size()
            }
        };
        if self.water_watch.changed(world, None, true, is_water) || self.water_parts.is_none() {
            let (ids, water): (Vec<u64>, Vec<_>) = world
                .objects()
                .filter(|(_, object)| is_water(object))
                .filter_map(|(id, object)| {
                    let pose = world.world_pose(id)?;
                    let pool = Submerging {
                        position: pose.position,
                        rotation: pose.rotation,
                        size: extent(object),
                        look: object.water().map(|water| water.look).unwrap_or_default(),
                    };
                    Some((id, pool))
                })
                .unzip();
            self.water_watch.watch(ids);
            self.water_parts = Some(water);
        }
        let water = self
            .water_parts
            .as_ref()
            .expect("water parts were just cached");
        water.iter().copied().find(|water| {
            render::point_submerged(
                eye,
                water.position,
                water.rotation,
                water.size,
                Submerging::wave_margin(&water.look),
            )
        })
    }

    pub(super) fn sync(&mut self, world: &World, gfx: &mut Gfx, asset_loader: &mut AssetLoader) {
        let library = asterune_game_core::materials::library::generation();
        if std::mem::replace(&mut self.material_library, library) != library {
            gfx.reload_materials();
            self.material_scene_revision = None;
        }
        let instances = world.instances();
        let revision = (
            instances.identity(),
            instances.scene_effect_revision(),
            instances.class_topology_revision(ComponentClass::ShaderEffect),
            world.entities().meshes().revision(),
        );
        let shader_changed = self
            .material_shader_revisions
            .iter()
            .any(|(id, revision)| instances.mutation_revision(*id) != Some(*revision));
        let has_surface = |object: &ObjectComponent| {
            object
                .renderable
                .as_ref()
                .is_some_and(|look| look.surface.is_some())
        };
        let surfaces_changed =
            self.surface_watch
                .changed(world, Some(ComponentKind::Renderable), false, has_surface);
        if surfaces_changed {
            self.surface_watch.watch(
                world
                    .objects()
                    .filter(|(_, object)| has_surface(object))
                    .map(|(id, _)| id),
            );
        }
        if self.material_scene_revision != Some(revision) || shader_changed || surfaces_changed {
            gfx.set_material_variants(
                render::material_variants(world),
                render::surface_appearances(world),
            );
            self.material_scene_revision = Some(revision);
            self.material_shader_revisions = instances
                .component_ids(ComponentClass::ShaderEffect)
                .iter()
                .filter_map(|id| instances.get(*id))
                .filter(|node| matches!(node.component, InstanceComponent::ShaderSource(_)))
                .map(|node| (node.id, node.mutation_revision()))
                .collect();
        } else {
            gfx.refresh_material_variants();
        }
        let unresolved = gfx.unresolved_material_variants();
        for missing in self.missing_variants.due(world, unresolved, Instant::now()) {
            tracing::warn!("{missing}");
        }
        let wind = glam::Vec3::from_array(world.data_model.world_record().global_wind);
        gfx.set_water_flow(wind);
        if !instances
            .builtin_ids(ComponentKind::DecalProjector)
            .is_empty()
        {
            let decals = render::decal_projectors(world)
                .into_iter()
                .map(|decal| {
                    let layers = render::decal_layers_for(gfx, asset_loader, &decal);
                    (decal, layers)
                })
                .collect();
            gfx.set_decals(decals);
            self.decals_cleared = false;
        } else if !self.decals_cleared {
            gfx.set_decals(Vec::new());
            self.decals_cleared = true;
        }
    }
}
