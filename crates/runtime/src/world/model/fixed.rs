//! Exactly one physics tick separates PhysicsStep and AfterPhysicsStep, regardless of frame rate.

use glam::{Quat, Vec3};

use crate::instance::InstanceId;
use crate::instance::object::Pose;
use crate::world::model::World;

pub const MAX_FIXED_TICK_RATE: u32 = 240;
const MAX_TICKS_PER_FRAME: u32 = 32;

#[derive(Clone, Copy, Debug)]
pub struct FixedClock {
    pub rate: u32,
    accumulator: f32,
    tick: u64,
    lag: f32,
    ticking: bool,
}

impl Default for FixedClock {
    fn default() -> Self {
        Self {
            rate: MAX_FIXED_TICK_RATE,
            accumulator: 0.0,
            tick: 0,
            lag: 0.0,
            ticking: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PredictedDraw {
    controller: InstanceId,
    root: InstanceId,
    from: Pose,
    alpha: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct WalkedDraw {
    root: InstanceId,
    from: Pose,
    to: Pose,
    span: f32,
}

const PREDICTED_DRAW_JUMP: f32 = 4.0;

impl World {
    pub fn set_predicted_draw(&mut self, controller: InstanceId, from: Pose, alpha: f32) {
        self.predicted_draw = self.controller_root(controller).map(|root| PredictedDraw {
            controller,
            root,
            from,
            alpha: if alpha.is_finite() {
                alpha.clamp(0.0, 1.0)
            } else {
                1.0
            },
        });
    }

    pub fn clear_predicted_draw(&mut self) {
        self.predicted_draw = None;
    }

    pub fn predicted_part_ids(&self) -> Vec<InstanceId> {
        let Some(draw) = self.predicted_draw else {
            return Vec::new();
        };
        let mut ids = self.instances().descendants(draw.controller);
        ids.push(draw.controller);
        ids
    }

    fn predicted_shift(&self, id: InstanceId) -> Option<Pose> {
        let draw = self.predicted_draw?;
        let mut cursor = Some(id);
        loop {
            let current = cursor?;
            if current == draw.controller {
                break;
            }
            cursor = self.node(current).and_then(|node| node.parent);
        }
        let now = self.instances().world_pose(draw.root)?;
        if draw.from.position.distance(now.position) > PREDICTED_DRAW_JUMP {
            return None;
        }
        let drawn = Pose::new(
            draw.from.position.lerp(now.position, draw.alpha),
            draw.from
                .rotation
                .slerp(now.rotation, draw.alpha)
                .normalize(),
        );
        Some(drawn.mul(now.inverse()))
    }

    pub(crate) fn note_walked(
        &mut self,
        controller: InstanceId,
        root: InstanceId,
        from: Pose,
        dt: f32,
    ) {
        let Some(to) = self.instances().world_pose(root) else {
            return;
        };
        if to != from && from.position.distance(to.position) <= PREDICTED_DRAW_JUMP {
            let draw = WalkedDraw {
                root,
                from,
                to,
                span: dt,
            };
            self.walked_draws.insert(controller, draw);
        }
    }

    fn walked_shift(&self, id: InstanceId) -> Option<Pose> {
        if self.walked_draws.is_empty() {
            return None;
        }
        let mut cursor = Some(id);
        let draw = loop {
            let current = cursor?;
            if let Some(draw) = self.walked_draws.get(&current) {
                break draw;
            }
            cursor = self.node(current).and_then(|node| node.parent);
        };
        let now = self.instances().world_pose(draw.root)?;
        if now.position != draw.to.position {
            return None;
        }
        let blend = self.draw_blend(draw.span, 0.0);
        let drawn = Pose::new(
            draw.from.position.lerp(now.position, blend),
            draw.from.rotation.slerp(now.rotation, blend).normalize(),
        );
        Some(drawn.mul(now.inverse()))
    }

    pub(crate) fn walked_render_pose(&self, id: InstanceId) -> Option<Pose> {
        let shift = self.walked_shift(id)?;
        Some(shift.mul(self.instances().world_pose(id)?))
    }

    fn draw_blend(&self, span: f32, unstepped: f32) -> f32 {
        use crate::physics::constants::PHYSICS_DT;
        let (behind, since) = if self.fixed_clock.ticking {
            (self.fixed_delta_time(), self.fixed_clock.accumulator)
        } else {
            (PHYSICS_DT, 0.0)
        };
        let since = unstepped + self.fixed_clock.lag + since;
        ((span - behind + since) / span.max(1e-6)).clamp(0.0, 1.0)
    }

    pub(crate) fn predicted_render_pose(&self, id: InstanceId) -> Option<Pose> {
        let shift = self.predicted_shift(id)?;
        Some(shift.mul(self.instances().world_pose(id)?))
    }

    pub fn fixed_delta_time(&self) -> f32 {
        1.0 / self.fixed_clock.rate.clamp(1, MAX_FIXED_TICK_RATE) as f32
    }

    pub fn fixed_tick_rate(&self) -> u32 {
        self.fixed_clock.rate
    }

    pub fn set_fixed_tick_rate(&mut self, rate: u32) {
        self.fixed_clock.rate = rate.clamp(1, MAX_FIXED_TICK_RATE);
    }

    pub fn fixed_tick(&self) -> u64 {
        self.fixed_clock.tick
    }

    pub fn fixed_alpha(&self) -> f32 {
        ((self.fixed_clock.accumulator + self.fixed_clock.lag) / self.fixed_delta_time())
            .clamp(0.0, 1.0)
    }

    pub fn set_fixed_lag(&mut self, seconds: f32) {
        self.fixed_clock.lag = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        };
    }

    pub(crate) fn note_fixed_ticking(&mut self, ticking: bool) {
        self.fixed_clock.ticking = ticking;
    }

    pub fn moving_part_ids(&self) -> impl Iterator<Item = InstanceId> + '_ {
        let walked = self.walked_draws.keys().flat_map(|&controller| {
            let under = self.instances().descendants(controller);
            std::iter::once(controller).chain(under)
        });
        self.physics
            .motion()
            .into_iter()
            .flat_map(|motion| motion.from.keys().copied())
            .chain(walked)
    }

    pub fn render_pose(&self, id: InstanceId) -> Option<(Vec3, Quat)> {
        if let Some(pose) = self.predicted_render_pose(id) {
            return Some(pose.into());
        }
        self.stepped_render_pose(id)
            .or_else(|| self.walked_render_pose(id).map(Into::into))
    }

    fn stepped_render_pose(&self, id: InstanceId) -> Option<(Vec3, Quat)> {
        let instances = self.instances();
        let body = instances.owning_body(id)?;
        let sample = self.body_render_pose(body)?;
        if body == id {
            return Some(sample.into());
        }
        let body_world = instances.world_pose(body)?;
        let world = instances.world_pose(id)?;
        Some(sample.mul(body_world.relative(world)).into())
    }

    fn body_render_pose(&self, body: InstanceId) -> Option<crate::instance::object::Pose> {
        let motion = self.physics.motion()?;
        motion.from.get(&body)?;
        self.body_render_pose_from(body, self.instances().world_pose(body)?)
    }

    pub(crate) fn body_render_pose_from(
        &self,
        body: InstanceId,
        now: crate::instance::object::Pose,
    ) -> Option<crate::instance::object::Pose> {
        use crate::physics::constants::PHYSICS_DT;
        let motion = self.physics.motion()?;
        let &(from_position, from_rotation) = motion.from.get(&body)?;
        if from_position.distance_squared(now.position) > 64.0 * 64.0 {
            return None;
        }
        let span = motion.substeps.max(1) as f32 * PHYSICS_DT;
        let blend = self.draw_blend(span, self.physics.accumulator());
        Some(crate::instance::object::Pose::new(
            from_position.lerp(now.position, blend),
            from_rotation.slerp(now.rotation, blend).normalize(),
        ))
    }

    pub(crate) fn advance_fixed_clock(&mut self, dt: f32) -> u32 {
        let step = self.fixed_delta_time();
        let clock = &mut self.fixed_clock;
        clock.accumulator += dt.max(0.0);
        let mut ticks = 0;
        while clock.accumulator + 1e-6 >= step && ticks < MAX_TICKS_PER_FRAME {
            clock.accumulator -= step;
            ticks += 1;
        }
        if ticks == MAX_TICKS_PER_FRAME {
            clock.accumulator = clock.accumulator.min(step);
        }
        ticks
    }

    pub(crate) fn begin_fixed_tick(&mut self) {
        self.fixed_clock.tick += 1;
    }
}
