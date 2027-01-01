use asterune_game_core::instance::InstanceComponent;
use glam::{Mat4, Vec3};

use crate::app::performance::{FrameStages, Stage, StageClock};
use crate::render::CustomEffectSpec;

use super::EngineState;

pub(super) struct FrameView {
    pub(super) focus_feet: Vec3,
    pub(super) view_proj: Mat4,
}

impl EngineState {
    pub(super) fn camera_feet(&self) -> Vec3 {
        let world = self.world.borrow();
        world
            .live_rig_subject()
            .and_then(|subject| {
                let position = subject.position?;
                let above = subject.target.and_then(|target| world.above_feet(target));
                Some(position - above.unwrap_or(Vec3::ZERO))
            })
            .or_else(|| {
                let body = world.player_body(self.local_player_id)?;
                Some(world.object_position(body)? - world.above_feet(body).unwrap_or(Vec3::ZERO))
            })
            .unwrap_or_else(|| self.camera.focus_position())
    }

    pub(super) fn sync_view_camera(&mut self) {
        let world = self.world.borrow();
        let camera = world
            .current_camera()
            .and_then(|id| world.node(id))
            .and_then(|node| match &node.component {
                InstanceComponent::Camera(camera) => Some(camera),
                _ => None,
            });
        let subject = world
            .live_rig_subject()
            .filter(|_| world.capture_view().is_none())
            .and_then(|subject| subject.position);
        let looks_at = world.capture_view().map(|(_, target)| target);
        self.camera.sync(camera, subject, looks_at);
    }

    fn apply_bench_camera(&mut self) {
        let Some(path) = self.automation.bench_camera else {
            return;
        };
        let bounds = *self.automation.bench_bounds.get_or_insert_with(|| {
            let world = self.world.borrow();
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = Vec3::splat(f32::NEG_INFINITY);
            for part in world.drawables() {
                let aabb = part.bounds();
                min = min.min(aabb.min);
                max = max.max(aabb.max);
            }
            if min.cmpgt(max).any() {
                (Vec3::ZERO, Vec3::splat(64.0))
            } else {
                ((min + max) * 0.5, (max - min) * 0.5)
            }
        });
        let (eye, target) = path.view(bounds.0, bounds.1, self.clock.elapsed_time);
        self.world
            .borrow_mut()
            .set_capture_view(Some((eye, target)));
    }

    pub(super) fn prepare_frame_camera(
        &mut self,
        #[cfg_attr(not(openxr), allow(unused_variables))] dt: f32,
        stages: &mut FrameStages,
        clock: &mut StageClock,
    ) -> FrameView {
        let focus_feet = self.camera_feet();

        stages[Stage::Colliders] = clock.lap();
        self.apply_bench_camera();
        self.sync_view_camera();
        if let Some(walk) = self.automation.lod_walk {
            let offset = walk.offset(self.clock.elapsed_time);
            self.camera.set_lod_offset(offset);
            self.gfx.set_lod_offset(offset);
        }
        #[cfg(openxr)]
        if self.xr.headset.is_some() {
            let colliders = self.world.borrow().primitive_colliders();
            self.place_vr_room(focus_feet, &colliders, dt);
        }
        let view_proj = self.camera.view_proj(self.gfx.aspect());
        #[cfg(feature = "xr")]
        if let Some(panel) = self.xr.sim_panel.as_mut() {
            panel.eye = self.camera.eye_position();
            panel.inverse_view_projection = view_proj.inverse();
        }
        self.gfx.set_view_distance(self.camera.view_distance());
        self.gfx.set_culling_mask(self.camera.culling_mask());
        {
            let world = self.world.borrow();
            let specs: Vec<CustomEffectSpec> = world
                .shader_effects(world.current_camera())
                .into_iter()
                .map(|effect| CustomEffectSpec {
                    source: effect.source,
                    params: effect.params,
                })
                .collect();
            drop(world);
            self.gfx.set_custom_effects(&specs, self.camera.near());
        }
        FrameView {
            focus_feet,
            view_proj,
        }
    }
}
