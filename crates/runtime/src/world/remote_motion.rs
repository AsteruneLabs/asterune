use asterune_game_protocol::{MotionInterpolation, SimulationSettings};
use glam::{Quat, Vec3};

use crate::world::model::World;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RemoteMotionSample {
    pub at: f64,
    pub tick: u64,
    pub position: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub rot_velocity: Vec3,
}

pub const REMOTE_MOTION_NOMINAL_INTERVAL: f32 = 1.0 / 20.0;
const DELAY_INTERVALS: f32 = 1.2;
const DELAY_JITTER: f32 = 3.0;
const MIN_DELAY: f32 = 0.03;
const MAX_DELAY: f32 = 0.4;
const MAX_RATE_TRIM: f64 = 0.15;
const RATE_GAIN: f64 = 2.0;
const RESYNC_ERROR: f64 = 0.5;
const REMOTE_MOTION_TELEPORT_DISTANCE: f32 = 5.6;
const TRACK_CAPACITY: usize = 26;
const REMOTE_MOTION_QUIET_GAP: f64 = 0.15;
const REMOTE_MOTION_RESUME_BLEND: f64 = 0.1;
const ERROR_HALF_LIFE: f32 = 0.07;
const ERROR_SETTLED: f32 = 1e-4;
const TANGENT_TRUST_SHARE: f32 = 0.25;
const TANGENT_TRUST_SLACK: f32 = 0.02;

#[derive(Clone, Copy, Debug, Default)]
pub struct PeerClock {
    offset: f64,
    started: bool,
}

impl PeerClock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, peer_time: f64, now: f64) -> f64 {
        let transit = now - peer_time;
        if !self.started {
            self.started = true;
            self.offset = transit;
        } else if transit < self.offset {
            self.offset = transit;
        } else {
            self.offset += (transit - self.offset) * 0.002;
        }
        peer_time + self.offset
    }

    pub fn local_time(&self, peer_time: f64) -> f64 {
        peer_time + self.offset
    }

    pub fn started(&self) -> bool {
        self.started
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RemoteTimeline {
    local: f64,
    playback: f64,
    newest: f64,
    last_spacing: f64,
    transit_floor: f64,
    jitter: f32,
    interval: f32,
    fixed_delay_ms: u16,
    started: bool,
}

impl Default for RemoteTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteTimeline {
    pub fn new() -> Self {
        Self {
            local: 0.0,
            playback: 0.0,
            newest: 0.0,
            last_spacing: f64::from(REMOTE_MOTION_NOMINAL_INTERVAL),
            transit_floor: 0.0,
            jitter: 0.0,
            interval: REMOTE_MOTION_NOMINAL_INTERVAL,
            fixed_delay_ms: 0,
            started: false,
        }
    }

    pub fn playback(&self) -> f64 {
        self.playback
    }

    pub fn server_now(&self) -> f64 {
        if self.started {
            self.local - self.transit_floor
        } else {
            self.playback
        }
    }

    pub(crate) fn set_delay_ms(&mut self, delay_ms: u16) {
        self.fixed_delay_ms = delay_ms;
    }

    pub fn delay(&self) -> f32 {
        if self.fixed_delay_ms != 0 {
            return f32::from(self.fixed_delay_ms) / 1000.0;
        }
        (self.interval * DELAY_INTERVALS + self.jitter * DELAY_JITTER)
            .clamp(self.interval.max(MIN_DELAY), MAX_DELAY)
    }

    pub fn interval(&self) -> f32 {
        self.interval
    }

    pub fn jitter(&self) -> f32 {
        self.jitter
    }

    pub fn observe(&mut self, server_time: f64) {
        if !server_time.is_finite() {
            return;
        }
        if self.started && server_time <= self.newest {
            return;
        }
        let transit = self.local - server_time;
        if !self.started {
            self.started = true;
            self.transit_floor = transit;
            self.newest = server_time;
            self.playback = server_time - f64::from(self.delay());
            return;
        }
        self.last_spacing = server_time - self.newest;
        let gap = self.last_spacing as f32;
        if gap <= 0.25 {
            self.interval = (self.interval * 0.9 + gap * 0.1).clamp(1.0 / 240.0, 0.25);
        }
        self.newest = server_time;
        if transit < self.transit_floor {
            self.transit_floor = transit;
        } else {
            self.transit_floor += (transit - self.transit_floor) * 0.002;
        }
        let deviation = (transit - self.transit_floor) as f32;
        self.jitter = (self.jitter * 0.9 + deviation.abs() * 0.1).clamp(0.0, MAX_DELAY);
    }

    pub fn advance(&mut self, dt: f32) -> f64 {
        let dt = f64::from(dt.max(0.0));
        self.local += dt;
        if !self.started {
            self.playback += dt;
            return self.playback;
        }
        let target = self.server_now() - f64::from(self.delay());
        let projected = self.playback + dt;
        let error = target - projected;
        if error.abs() > RESYNC_ERROR {
            self.playback = target;
            return self.playback;
        }
        let trim = (error * RATE_GAIN).clamp(-MAX_RATE_TRIM, MAX_RATE_TRIM);
        self.playback = projected + dt * trim;
        self.playback
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    at: f64,
    position: Vec3,
    rotation: Quat,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteMotionTrack {
    samples: std::collections::VecDeque<RemoteMotionSample>,
    interpolation: MotionInterpolation,
    quiet_gap: f64,
    max_extrapolation: f32,
    extrapolating: bool,
    shown: Option<Shown>,
    error_position: Vec3,
    error_rotation: Quat,
}

impl RemoteMotionTrack {
    pub fn new(sample: RemoteMotionSample) -> Self {
        let mut samples = std::collections::VecDeque::with_capacity(4);
        samples.push_back(sample);
        Self {
            samples,
            interpolation: MotionInterpolation::default(),
            quiet_gap: REMOTE_MOTION_QUIET_GAP,
            max_extrapolation: f32::from(SimulationSettings::default().max_extrapolation_ms)
                / 1000.0,
            extrapolating: false,
            shown: None,
            error_position: Vec3::ZERO,
            error_rotation: Quat::IDENTITY,
        }
    }

    pub(crate) fn configure(&mut self, settings: SimulationSettings) {
        let limit = f32::from(settings.max_extrapolation_ms) / 1000.0;
        if self.interpolation != settings.motion_interpolation || self.max_extrapolation != limit {
            self.interpolation = settings.motion_interpolation;
            self.max_extrapolation = limit;
            self.forget_error();
        }
    }

    pub fn blended_error(&self) -> Vec3 {
        self.error_position
    }

    pub fn latest(&self) -> &RemoteMotionSample {
        self.samples.back().expect("a track always holds a sample")
    }

    fn oldest(&self) -> &RemoteMotionSample {
        self.samples.front().expect("a track always holds a sample")
    }

    pub fn push(&mut self, sample: RemoteMotionSample) -> bool {
        let latest = *self.latest();
        if sample.tick < latest.tick {
            return false;
        }
        if sample.position.distance_squared(latest.position)
            > REMOTE_MOTION_TELEPORT_DISTANCE * REMOTE_MOTION_TELEPORT_DISTANCE
        {
            self.samples.clear();
            self.samples.push_back(sample);
            self.forget_error();
            return true;
        }
        let guessed = self.extrapolating.then_some(self.shown).flatten();
        if sample.tick == latest.tick {
            *self
                .samples
                .back_mut()
                .expect("a track always holds a sample") = sample;
            return true;
        }
        if self.samples.len() == TRACK_CAPACITY {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
        if let Some(shown) = guessed {
            let (position, rotation, ..) = self.sample_at(shown.at);
            self.error_position = shown.position - position;
            self.error_rotation = (shown.rotation * rotation.inverse()).normalize();
            if self.error_position.length() > REMOTE_MOTION_TELEPORT_DISTANCE {
                self.forget_error();
            }
        }
        true
    }

    fn forget_error(&mut self) {
        self.error_position = Vec3::ZERO;
        self.error_rotation = Quat::IDENTITY;
        self.shown = None;
        self.extrapolating = false;
    }

    pub fn evaluate(&mut self, now: f64) -> (Vec3, Quat, Vec3, Vec3) {
        self.retain_from(now);
        let (position, rotation, velocity, rot_velocity, extrapolating) = self.sample_at(now);
        self.extrapolating = extrapolating;
        if let Some(shown) = self.shown {
            let elapsed = (now - shown.at).max(0.0) as f32;
            let keep = 0.5f32.powf(elapsed / ERROR_HALF_LIFE);
            self.error_position *= keep;
            self.error_rotation = Quat::IDENTITY.slerp(self.error_rotation, keep).normalize();
            if self.error_position.length_squared() < ERROR_SETTLED * ERROR_SETTLED
                && self.error_rotation.angle_between(Quat::IDENTITY) < ERROR_SETTLED
            {
                self.error_position = Vec3::ZERO;
                self.error_rotation = Quat::IDENTITY;
            }
        }
        let position = position + self.error_position;
        let rotation = (self.error_rotation * rotation).normalize();
        self.shown = Some(Shown {
            at: now,
            position,
            rotation,
        });
        (position, rotation, velocity, rot_velocity)
    }

    fn sample_at(&self, now: f64) -> (Vec3, Quat, Vec3, Vec3, bool) {
        let latest = *self.latest();
        if self.interpolation == MotionInterpolation::Snap {
            return (
                latest.position,
                latest.rotation,
                latest.velocity,
                latest.rot_velocity,
                false,
            );
        }
        if now >= latest.at {
            let ahead = (now - latest.at) as f32;
            if ahead > self.max_extrapolation {
                let held = latest.position + latest.velocity * self.max_extrapolation;
                let rotation = integrate_rotation(
                    latest.rotation,
                    latest.rot_velocity,
                    self.max_extrapolation,
                );
                return (held, rotation, Vec3::ZERO, Vec3::ZERO, true);
            }
            return (
                latest.position + latest.velocity * ahead,
                integrate_rotation(latest.rotation, latest.rot_velocity, ahead),
                latest.velocity,
                latest.rot_velocity,
                ahead > 0.0,
            );
        }
        let oldest = *self.oldest();
        if now <= oldest.at {
            return (
                oldest.position,
                oldest.rotation,
                oldest.velocity,
                oldest.rot_velocity,
                false,
            );
        }
        let (mut prev, curr) = self.bracket(now);
        if curr.at - prev.at > self.quiet_gap {
            prev.at = curr.at - REMOTE_MOTION_RESUME_BLEND;
        }
        let span = (curr.at - prev.at) as f32;
        let alpha = if span <= 1e-6 {
            1.0
        } else {
            (((now - prev.at) as f32) / span).clamp(0.0, 1.0)
        };
        let rotation = if prev.rotation.dot(curr.rotation).abs() > 0.999_999 {
            curr.rotation
        } else {
            prev.rotation.slerp(curr.rotation, alpha).normalize()
        };
        (
            if self.interpolation == MotionInterpolation::Linear {
                prev.position.lerp(curr.position, alpha)
            } else {
                curve_between(&prev, &curr, span, alpha)
            },
            rotation,
            prev.velocity.lerp(curr.velocity, alpha),
            prev.rot_velocity.lerp(curr.rot_velocity, alpha),
            false,
        )
    }

    fn bracket(&self, now: f64) -> (RemoteMotionSample, RemoteMotionSample) {
        let mut previous = *self.oldest();
        for sample in self.samples.iter().skip(1) {
            if sample.at >= now {
                return (previous, *sample);
            }
            previous = *sample;
        }
        (previous, *self.latest())
    }

    fn retain_from(&mut self, now: f64) {
        while self.samples.len() > 1 && self.samples[1].at <= now {
            self.samples.pop_front();
        }
    }

    pub fn predict_now(&self, now: f64) -> (Vec3, Quat, Vec3, Vec3) {
        let latest = self.latest();
        let ahead = ((now - latest.at) as f32).clamp(0.0, self.max_extrapolation);
        (
            latest.position + latest.velocity * ahead,
            integrate_rotation(latest.rotation, latest.rot_velocity, ahead),
            latest.velocity,
            latest.rot_velocity,
        )
    }

    pub fn buffered(&self) -> usize {
        self.samples.len()
    }
}

fn curve_between(
    prev: &RemoteMotionSample,
    curr: &RemoteMotionSample,
    span: f32,
    alpha: f32,
) -> Vec3 {
    let straight = prev.position.lerp(curr.position, alpha);
    if span <= 1e-6 {
        return straight;
    }
    let chord = curr.position - prev.position;
    let implied = (prev.velocity + curr.velocity) * 0.5 * span;
    let allowed = chord.length() * TANGENT_TRUST_SHARE + TANGENT_TRUST_SLACK;
    let stray = (implied - chord).length();
    let trust = (2.0 - stray / allowed).clamp(0.0, 1.0);
    if trust <= 0.0 {
        return straight;
    }
    let t = alpha;
    let t2 = t * t;
    let t3 = t2 * t;
    let curve = prev.position * (2.0 * t3 - 3.0 * t2 + 1.0)
        + prev.velocity * span * (t3 - 2.0 * t2 + t)
        + curr.position * (-2.0 * t3 + 3.0 * t2)
        + curr.velocity * span * (t3 - t2);
    straight.lerp(curve, trust)
}

fn integrate_rotation(rotation: Quat, rot_velocity: Vec3, dt: f32) -> Quat {
    let angle = rot_velocity.length() * dt;
    if angle <= 1e-6 {
        return rotation;
    }
    (Quat::from_axis_angle(rot_velocity.normalize(), angle) * rotation).normalize()
}

impl World {
    pub fn remote_timeline(&self) -> &RemoteTimeline {
        &self.remote_timeline
    }

    pub fn remote_playback(&self) -> f64 {
        self.remote_timeline.playback()
    }

    pub fn push_remote_motion(
        &mut self,
        part_id: u64,
        tick: u64,
        position: Vec3,
        rotation: Quat,
        velocity: Vec3,
        rot_velocity: Vec3,
    ) -> bool {
        if !position.is_finite() || !rotation.is_finite() || rotation.length_squared() <= 1e-12 {
            return false;
        }
        let at = asterune_game_protocol::server_tick_seconds(tick);
        self.remote_timeline.observe(at);
        let sample = RemoteMotionSample {
            at,
            tick,
            position,
            rotation: rotation.normalize(),
            velocity: if velocity.is_finite() {
                velocity
            } else {
                Vec3::ZERO
            },
            rot_velocity: if rot_velocity.is_finite() {
                rot_velocity
            } else {
                Vec3::ZERO
            },
        };
        let settings = self.simulation_settings();
        match self.remote_motion.get_mut(&part_id) {
            Some(track) => {
                let interval = match settings.motion_rate {
                    0 => self.remote_timeline.last_spacing,
                    hz => 1.0 / f64::from(hz),
                };
                track.quiet_gap = REMOTE_MOTION_QUIET_GAP.max(2.0 * interval);
                track.push(sample)
            }
            None => {
                let mut track = RemoteMotionTrack::new(sample);
                track.configure(settings);
                self.remote_motion.insert(part_id, track);
                true
            }
        }
    }

    pub fn remote_motion_track(&self, part_id: u64) -> Option<&RemoteMotionTrack> {
        self.remote_motion.get(&part_id)
    }

    pub fn clear_remote_motion(&mut self, part_id: u64) -> Option<RemoteMotionTrack> {
        self.remote_motion.remove(&part_id)
    }

    pub fn remote_server_tick(&self) -> u64 {
        let seconds = self.remote_timeline.server_now();
        if seconds <= 0.0 {
            return 0;
        }
        (seconds * f64::from(asterune_game_protocol::SERVER_TICK_RATE)) as u64
    }

    pub fn observe_remote_tick(&mut self, tick: u64) {
        self.remote_timeline
            .observe(asterune_game_protocol::server_tick_seconds(tick));
    }

    pub fn remote_motion_tick(&self, part_id: u64) -> Option<u64> {
        self.remote_motion
            .get(&part_id)
            .map(|track| track.latest().tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: f64, tick: u64, position: Vec3, velocity: Vec3) -> RemoteMotionSample {
        RemoteMotionSample {
            at,
            tick,
            position,
            rotation: Quat::IDENTITY,
            velocity,
            rot_velocity: Vec3::ZERO,
        }
    }

    #[test]
    fn circling_body_drawn_on_circle() {
        let (radius, spin) = (5.0f32, 2.0f32);
        let on_circle = |at: f64| {
            let angle = spin * at as f32;
            Vec3::new(radius * angle.cos(), 0.0, radius * angle.sin())
        };
        let velocity = |at: f64| {
            let angle = spin * at as f32;
            Vec3::new(
                -radius * spin * angle.sin(),
                0.0,
                radius * spin * angle.cos(),
            )
        };
        let mut track = RemoteMotionTrack::new(sample(0.0, 0, on_circle(0.0), velocity(0.0)));
        for index in 1..8u64 {
            let at = index as f64 * 0.05;
            track.push(sample(at, index * 3, on_circle(at), velocity(at)));
        }
        let mut worst = 0.0f32;
        for step in 0..30 {
            let at = 0.05 + step as f64 * 0.01;
            let (position, ..) = track.evaluate(at);
            worst = worst.max(position.distance(on_circle(at)));
        }
        assert!(worst < 5e-4, "strayed {worst} from the circle");
    }

    #[test]
    fn velocityless_motion_drawn_straight() {
        let mut track = RemoteMotionTrack::new(sample(0.0, 0, Vec3::ZERO, Vec3::ZERO));
        track.push(sample(0.05, 3, Vec3::X, Vec3::ZERO));
        let (position, ..) = track.evaluate(0.0125);
        assert!((position.x - 0.25).abs() < 1e-5, "{position}");
    }

    #[test]
    fn late_sample_blends_instead_of_snapping() {
        let mut track = RemoteMotionTrack::new(sample(0.0, 0, Vec3::ZERO, Vec3::X * 20.0));
        track.push(sample(0.05, 3, Vec3::X, Vec3::X * 20.0));
        let frame = 1.0 / 120.0;
        let mut now = 0.05;
        let mut shown = track.evaluate(now).0;
        while now < 0.1 {
            now += frame;
            shown = track.evaluate(now).0;
        }
        assert!(shown.x > 1.9, "extrapolated to {shown}");
        track.push(sample(0.1, 6, Vec3::X * 1.5, Vec3::X * 2.0));
        let mut worst_jump = 0.0f32;
        let mut previous = shown;
        for _ in 0..120 {
            now += frame;
            let position = track.evaluate(now).0;
            worst_jump = worst_jump.max(position.distance(previous));
            previous = position;
        }
        assert!(worst_jump < 0.1, "jumped {worst_jump} in a frame");
        assert_eq!(track.blended_error(), Vec3::ZERO, "the error settles");
        let held = 1.7;
        assert!(
            (previous.x - held).abs() < 1e-3,
            "ends on the samples: {previous}"
        );
    }

    #[test]
    fn interpolation_modes_and_extrapolation_limit() {
        let mut track = RemoteMotionTrack::new(sample(0.0, 0, Vec3::ZERO, Vec3::ZERO));
        track.push(sample(0.1, 6, Vec3::X, Vec3::X * 20.0));
        assert!((track.evaluate(0.05).0.x - 0.25).abs() < 1e-5);
        let mut settings = SimulationSettings {
            motion_interpolation: MotionInterpolation::Linear,
            max_extrapolation_ms: 25,
            ..Default::default()
        };
        track.configure(settings);
        assert!((track.evaluate(0.05).0.x - 0.5).abs() < 1e-5);
        settings.motion_interpolation = MotionInterpolation::Snap;
        track.configure(settings);
        assert_eq!(track.evaluate(0.05).0, Vec3::X);
        settings.motion_interpolation = MotionInterpolation::Linear;
        track.configure(settings);
        let (position, _, speed, _) = track.evaluate(0.3);
        assert!((position.x - 1.5).abs() < 1e-5);
        assert_eq!(speed, Vec3::ZERO);
        settings.max_extrapolation_ms = 0;
        track.configure(settings);
        assert_eq!(track.evaluate(0.4).0, Vec3::X);
    }

    #[test]
    fn fixed_delay_interpolates_five_hz_motion() {
        for rate in [0, 5] {
            check_five_hz_playback(rate);
        }
    }

    fn check_five_hz_playback(motion_rate: u16) {
        let mut world = World::new();
        world
            .set_simulation_settings(SimulationSettings {
                motion_rate,
                motion_interpolation: MotionInterpolation::Linear,
                interpolation_delay_ms: 400,
                ..Default::default()
            })
            .unwrap();
        let id = world.spawn(crate::world_api::Object::block());
        for tick in 0..=66 {
            if tick % 12 == 0 {
                let position = Vec3::X * (tick as f32 / 60.0);
                world.push_remote_motion(id, tick, position, Quat::IDENTITY, Vec3::X, Vec3::ZERO);
            }
            world.interpolate(if tick == 66 { 0.0 } else { 1.0 / 60.0 });
        }
        assert!((world.object_position(id).unwrap().x - 0.7).abs() < 0.002);
    }

    #[test]
    fn fixed_delay_buffers_sixty_hz_motion() {
        let mut world = World::new();
        let settings = SimulationSettings {
            interpolation_delay_ms: 400,
            ..Default::default()
        };
        world.set_simulation_settings(settings).unwrap();
        let id = world.spawn(crate::world_api::Object::block());
        for tick in 0..=60 {
            let x = tick as f32 / 60.0;
            world.push_remote_motion(id, tick, Vec3::X * x, Quat::IDENTITY, Vec3::X, Vec3::ZERO);
            if tick != 60 {
                world.interpolate(1.0 / 60.0);
            }
        }
        world.interpolate(0.0);
        assert!((world.object_position(id).unwrap().x - 0.6).abs() < 0.002);
        world
            .set_simulation_settings(SimulationSettings::default())
            .unwrap();
        assert!(world.remote_timeline().delay() < 0.05);
    }

    #[test]
    fn reordered_batches_do_not_bias_jitter() {
        let mut clock = RemoteTimeline::new();
        clock.observe(1.0);
        clock.advance(0.07);
        clock.observe(1.05);
        let jitter = clock.jitter();
        assert!(jitter > 0.0);
        for _ in 0..50 {
            clock.observe(1.05);
            clock.observe(0.9);
        }
        assert_eq!(clock.jitter(), jitter);
    }

    #[test]
    fn teleport_not_blended() {
        let mut track = RemoteMotionTrack::new(sample(0.0, 0, Vec3::ZERO, Vec3::X));
        track.evaluate(0.02);
        track.push(sample(0.05, 3, Vec3::X * 50.0, Vec3::ZERO));
        assert_eq!(track.evaluate(0.06).0, Vec3::X * 50.0);
        assert_eq!(track.blended_error(), Vec3::ZERO);
    }
}
