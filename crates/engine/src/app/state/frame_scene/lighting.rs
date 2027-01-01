use asterune_game_core::World;
use asterune_game_core::baked_lighting::{BakeOwner, ScenarioWeights};
use asterune_game_core::instance::object::ComponentKind;
use glam::Vec3;

use crate::app::asset_loader::AssetLoader;
use crate::app::performance::{FrameCounters, FrameStages, Stage, StageClock};
use crate::render::effects::{
    LegacyLightGridScheduler, LightOccluderCache, MAX_PROJECTED_SHADOW_LAYERS,
};
use crate::render::{self, Gfx, MAX_LOCAL_LIGHTS, SceneLight};
use crate::settings::QualityProfile;

#[derive(Default)]
pub(in crate::app) struct SceneLighting {
    occluders: LightOccluderCache,
    grid: LegacyLightGridScheduler,
    scenarios: render::ScenarioFader,
}

pub(super) struct LightGrid {
    pub(super) meta: [f32; 4],
    pub(super) shadow_matrices: [[[f32; 4]; 4]; MAX_PROJECTED_SHADOW_LAYERS],
    pub(super) origin: Vec3,
    pub(super) size: [usize; 3],
    pub(super) border: glam::Vec4,
}

fn needs_legacy_light_grid(
    realistic_lighting: bool,
    global_shadows: bool,
    local_light_count: usize,
) -> bool {
    realistic_lighting || global_shadows || local_light_count != 0
}

impl SceneLighting {
    pub(in crate::app) fn forget_place(&mut self) {
        self.occluders = LightOccluderCache::default();
        self.grid.forget_place();
        self.scenarios = render::ScenarioFader::default();
    }

    pub(super) fn advance_scenarios(&mut self, world: &World, dt: f32) -> ScenarioWeights {
        self.scenarios.advance(&world.lighting_scenarios(), dt)
    }

    pub(super) fn prepare(
        &mut self,
        world: &World,
        gfx: &mut Gfx,
        asset_loader: &mut AssetLoader,
        focus: Vec3,
        view: render::LightView,
        light_focus: Vec3,
        light: &SceneLight,
        lighting: &asterune_game_core::Lighting,
        quality: &QualityProfile,
        scenarios: &ScenarioWeights,
        shadow_distance: f32,
        (stages, clock): (&mut FrameStages, &mut StageClock),
        counters: &mut FrameCounters,
    ) -> LightGrid {
        gfx.begin_light_textures();
        let collected = render::collect_local_lights(
            world,
            light.realistic,
            view,
            quality.local_lights.min(MAX_LOCAL_LIGHTS),
            scenarios,
            |kind, source| asset_loader.light_texture_for(gfx, kind, source),
        );
        let active: Vec<_> = collected.iter().map(|(light, _)| *light).collect();
        let legacy_grid_required =
            needs_legacy_light_grid(light.realistic, lighting.global_shadows, active.len());
        counters.local_lights = active.len();
        stages[Stage::LightCollect] = clock.lap();
        let grid_rebuilt = legacy_grid_required.then(|| self.grid.collect()).flatten();
        let occluders = if !legacy_grid_required {
            counters.occluders = 0;
            None
        } else if self.grid.ready(light_focus) {
            let colliders = world.primitive_colliders();
            let occluders =
                self.occluders
                    .update(world, &colliders, lighting.prioritize_lighting_quality);
            counters.occluders = occluders.len();
            Some(occluders)
        } else {
            self.occluders.note(world);
            counters.occluders = self.occluders.count();
            None
        };
        stages[Stage::Occluders] = clock.lap();
        let mut packed = render::pack_local_lights(
            if light.realistic { &collected } else { &[] },
            focus,
            quality.shadows,
        );
        gfx.hold_shadow_views(&mut packed);
        counters.submitted_lights = packed.uniforms.len();
        counters.shadowed_lights = packed.shadowed;
        let (grid_origin, grid_size, grid_border, grid_upload) = if !legacy_grid_required {
            (Vec3::ZERO, [0usize; 3], Vec3::ZERO.extend(1.0), None)
        } else {
            self.grid.stage_for(&gfx.device);
            let grid_started = occluders.and_then(|occluders| {
                self.grid.update(
                    light_focus,
                    &occluders,
                    if light.realistic { &[] } else { &active },
                    lighting.global_shadows,
                    if light.realistic {
                        Vec3::ZERO
                    } else {
                        light.sun
                    },
                    if light.realistic {
                        Vec3::ZERO
                    } else {
                        light.legacy_sky_ambient
                    },
                    light.realistic,
                )
            });
            let grid_upload = grid_started.or(grid_rebuilt);
            counters.light_grid_jobs = usize::from(self.grid.took_job());
            counters.light_grid_uploads = usize::from(grid_upload.is_some());
            counters.light_grid_rebuild_ms = self.grid.last_rebuild_ms();
            let border_rgb = if light.realistic || !lighting.global_shadows {
                Vec3::ZERO
            } else {
                light.legacy_sky_ambient
            };
            (
                self.grid.origin(),
                self.grid.size(),
                border_rgb.extend(1.0),
                grid_upload,
            )
        };
        stages[Stage::LightGrid] = clock.lap();
        gfx.write_local_lights(if light.realistic {
            &packed.uniforms
        } else {
            &[]
        });
        gfx.write_point_shadow_casters(if quality.shadows {
            &packed.point_shadow_casters
        } else {
            &[]
        });
        gfx.write_projected_shadow_casters(if quality.shadows {
            &packed.projected_shadow_casters
        } else {
            &[]
        });
        if let Some(upload) = grid_upload {
            gfx.write_legacy_light_grid(upload);
        }
        LightGrid {
            meta: [
                counters.submitted_lights as f32,
                shadow_distance,
                0.0,
                render::debug_shader_mode() as f32,
            ],
            shadow_matrices: packed.shadow_matrices,
            origin: grid_origin,
            size: grid_size,
            border: grid_border,
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct RuntimeBakes {
    frames: u32,
    requests: std::collections::HashMap<BakeOwner, u32>,
    failed: std::collections::HashSet<BakeOwner>,
    running: Option<Vec<BakeOwner>>,
}

const FIRST_BAKE_DELAY: u32 = 90;

impl RuntimeBakes {
    pub(in crate::app) fn step(
        &mut self,
        gfx: &mut Gfx,
        world: &mut World,
        volumes: &[render::ProbeVolumeDescription],
        reflection: &[render::ReflectionProbeDescription],
    ) {
        use asterune_game_core::baked_lighting::{
            BAKE_STATE_BAKED, BAKE_STATE_BAKING, BAKE_STATE_NOT_BAKED, BakeQuality,
        };
        self.frames = self.frames.saturating_add(1);
        if self.running.is_some()
            && let Some(outcome) = gfx.take_bake_outcome()
        {
            let owners = self.running.take().unwrap_or_default();
            match outcome {
                render::BakeOutcome::Finished(outputs) => {
                    for output in outputs {
                        let owner = (output.id, output.bake.component());
                        world.set_runtime_bake(output.id, output.bake);
                        world.set_bake_state(owner, BAKE_STATE_BAKED);
                        world.note_bake_completed(owner);
                    }
                }
                render::BakeOutcome::Cancelled => {}
                render::BakeOutcome::Failed(error) => {
                    tracing::error!("Baking the place's probe volumes failed: {error}");
                    self.failed.extend(owners);
                }
            }
        }
        for probe in reflection {
            let owner = (probe.id, ComponentKind::ReflectionProbe);
            let seen = self.requests.entry(owner).or_insert(probe.bake_request);
            if *seen != probe.bake_request {
                *seen = probe.bake_request;
                world.note_bake_completed(owner);
            }
        }
        if self.running.is_none() && gfx.bake_progress().is_none() {
            let mut asked = Vec::new();
            let mut missing = Vec::new();
            for volume in volumes {
                let owner = (volume.id, ComponentKind::LightProbeVolume);
                let seen = *self.requests.entry(owner).or_insert(volume.bake_request);
                if seen != volume.bake_request {
                    asked.push(owner);
                } else if volume.grid().is_none()
                    && world.runtime_bake(owner).is_none()
                    && !self.failed.contains(&owner)
                    && self.frames >= FIRST_BAKE_DELAY
                {
                    missing.push(owner);
                }
            }
            let (owners, quality) = if !asked.is_empty() {
                (asked, BakeQuality::Production)
            } else {
                (missing, BakeQuality::Preview)
            };
            if !owners.is_empty() {
                for volume in volumes {
                    let owner = (volume.id, ComponentKind::LightProbeVolume);
                    if owners.contains(&owner) {
                        self.requests.insert(owner, volume.bake_request);
                    }
                }
                let request = render::bake_request(world, Some(&owners), quality);
                if !request.targets.is_empty() {
                    gfx.start_bake(request);
                    gfx.set_bake_frame_budget(asterune_platform::time::Duration::from_millis(20));
                    self.running = Some(owners);
                }
            }
        }
        let baking = gfx.baking();
        for volume in volumes {
            let owner = (volume.id, ComponentKind::LightProbeVolume);
            let state = if baking == Some(owner) {
                BAKE_STATE_BAKING
            } else if volume.grid().is_some() {
                BAKE_STATE_BAKED
            } else {
                BAKE_STATE_NOT_BAKED
            };
            world.set_bake_state(owner, state);
        }
        for probe in reflection {
            world.set_bake_state(
                (probe.id, ComponentKind::ReflectionProbe),
                if probe.cube().is_some() || probe.update_mode != render::REFLECTION_UPDATE_BAKED {
                    BAKE_STATE_BAKED
                } else {
                    BAKE_STATE_NOT_BAKED
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_unshadowed_legacy_scene_skips_light_grid() {
        assert!(!needs_legacy_light_grid(false, false, 0));
        assert!(needs_legacy_light_grid(false, true, 0));
        assert!(needs_legacy_light_grid(false, false, 1));
        assert!(needs_legacy_light_grid(true, true, 1));
        assert!(needs_legacy_light_grid(true, false, 0));
    }

    #[test]
    fn place_reset_discards_occluders_with_reused_ids() {
        let make_world = |position| {
            let mut world = World::new();
            let id = world.spawn(
                asterune_game_core::world_api::Object::block()
                    .anchored()
                    .at(position),
            );
            (world, id)
        };
        let (world, id) = make_world(Vec3::X * 5.0);
        let mut lighting = SceneLighting::default();
        let before = lighting
            .occluders
            .update(&world, &world.primitive_colliders(), false);
        lighting.forget_place();
        let (replacement, same_id) = make_world(Vec3::X * 20.0);
        assert_eq!(same_id, id);
        assert_eq!(
            world.instances().topology_revision(),
            replacement.instances().topology_revision()
        );
        assert_eq!(
            world.instances().global_mutation_revision(),
            replacement.instances().global_mutation_revision()
        );
        let after =
            lighting
                .occluders
                .update(&replacement, &replacement.primitive_colliders(), false);
        assert!(!std::sync::Arc::ptr_eq(&before, &after));
        let moved = after
            .iter()
            .find(|entry| entry.collider.object == Some(id))
            .unwrap();
        assert_eq!(moved.collider.position, Vec3::X * 20.0);
    }
}
