use std::sync::Arc;

use anyhow::Result;
use glam::{Mat4, Quat, Vec3};
use winit::window::Window;

use super::{AVATAR_EYE_HEIGHT, PANEL_GUI_SCALE, PANEL_PIXELS};
use crate::app::state::EngineState;
use crate::gui_host::WheelDelta;
use crate::render::effects::PostProcess;
use crate::render::gpu_lease::GpuLease;
use crate::render::gui_input::GuiPointerEvent;
use crate::render::{
    CameraUniforms, Gfx, GpuMesh, GuiRenderData, ParticleBatcher, SkyUniforms, TerrainScene,
    WorldRenderBundle, buffers,
};
use crate::xr::collision::{HeadCollision, RoomScale};
use crate::xr::input::{XrHandState, XrInput, finger_curls};
use crate::xr::mirror::Mirror;
use crate::xr::panel::{GuiPanel, PanelHit};
use crate::xr::panel_draw::{PanelDraw, PanelPlacement};
use crate::xr::session::{XrEye, XrFrame, XrLifecycle, XrPose, XrSession, XrSessionState};
use crate::xr::vignette::Vignette;
use crate::xr::{DEFAULT_EYE_HEIGHT_METRES, EyeFov, PlaySpace, mirror, vignette};
use crate::{render, xr};

const TELEPORT_DISTANCE: f32 = 2.24;
const NEAR: f32 = 0.014;

pub(crate) struct VrRuntime {
    pub(crate) input: Option<XrInput>,
    pub(crate) session: XrSession,
    pub(crate) mirror: Mirror,
    pub(crate) space: PlaySpace,
    yaw: f32,
    origin: (Vec3, Quat),
    neutral: Option<XrPose>,
    last_feet: Option<Vec3>,
    room_scale: RoomScale,
    head_collision: HeadCollision,
    fade_on_collision: bool,
    eye_height: Option<f32>,
    eye_height_samples: Vec<f32>,
    frame: Option<XrFrame>,
    eyes: Option<[XrEye; 2]>,
    head: Option<(XrPose, Vec3, Vec3)>,
    hands: [XrHandState; 2],
    pub(crate) scale_override: Option<f32>,
    pub(crate) panel: GuiPanel,
    panel_draw: PanelDraw,
    vignette: Vignette,
    pub(crate) vignette_setting: f32,
    moved: f32,
    turned: f32,
    vignette_strength: f32,
    pub(crate) panel_visible: bool,
    pointer: super::pointer::Pointer,
    pub(crate) pointer_hits: [Option<PanelHit>; 2],
    pub(crate) seated: bool,
    running: bool,
    pub(crate) device_name: String,
    pub(crate) frames: u64,
    stats: RenderStats,
    pub(crate) submit_ms: f64,
    pub(crate) wait_ms: f64,
    capture: Option<(std::path::PathBuf, asterune_platform::time::Instant)>,
}

pub(crate) struct VrStart {
    pub(crate) runtime: VrRuntime,
    pub(crate) gfx: Gfx,
}

impl VrRuntime {
    pub(crate) fn start(window: &Arc<Window>, application_name: &str) -> Result<VrStart> {
        xr::set_active(true);
        let result = Self::start_inner(window, application_name);
        if result.is_err() {
            xr::set_active(false);
        }
        result
    }

    fn start_inner(window: &Arc<Window>, application_name: &str) -> Result<VrStart> {
        let start = XrSession::start(application_name)?;
        let gpu = start.gpu;
        let _device_lifetime = gpu.device.clone();
        let mut session = start.session;
        let scale = asterune_env::VR_RESOLUTION
            .parse::<f32>()
            .filter(|scale| scale.is_finite())
            .unwrap_or(1.0)
            .clamp(0.25, 2.0);
        let width = ((start.eye_size.0 as f32 * scale).round() as u32).max(64);
        let height = ((start.eye_size.1 as f32 * scale).round() as u32).max(64);
        let mirror = Mirror::new(&gpu.instance, &gpu.adapter, &gpu.device, Arc::clone(window))?;
        let vignette = Vignette::new(&gpu.device, session.color_format());
        session.create_eye_chains(&gpu.device, width, height)?;
        let gfx = Gfx::new_on_device(
            GpuLease::acquire_if_enforced(),
            gpu.instance,
            gpu.adapter,
            gpu.device,
            gpu.queue,
            None,
            width,
            height,
            session.color_format(),
        )?;
        gfx.set_offscreen_readback(false);
        gfx.set_gui_target_size(Some(PANEL_PIXELS));
        let panel_draw = PanelDraw::new(
            &gfx.device,
            session.color_format(),
            render::scene_sample_count(),
            PANEL_PIXELS,
        );
        tracing::info!("VR render target {width}x{height} per eye");
        let wanted = asterune_env::VR_REFRESH.parse::<f32>().unwrap_or(90.0);
        let rates = session.refresh_rates();
        tracing::info!(
            "VR refresh rate {:?} Hz (available: {rates:?})",
            session.refresh_rate()
        );
        if let Some(rate) = rates
            .iter()
            .copied()
            .filter(|rate| *rate <= wanted + 0.5)
            .max_by(f32::total_cmp)
            .or_else(|| rates.iter().copied().min_by(f32::total_cmp))
            && session
                .refresh_rate()
                .is_some_and(|current| (current - rate).abs() > 0.5)
        {
            match session.set_refresh_rate(rate) {
                Ok(()) => {
                    tracing::info!("VR refresh rate set to {rate:.0} Hz (available: {rates:?})")
                }
                Err(error) => tracing::warn!("Cannot set VR refresh rate {rate:.0} Hz: {error:#}"),
            }
        }
        let device_name = session.system_name.clone();
        let input = match XrInput::new(&session) {
            Ok(input) => Some(input),
            Err(error) => {
                tracing::warn!("VR controllers unavailable: {error:#}");
                None
            }
        };
        Ok(VrStart {
            runtime: Self {
                input,
                hands: Default::default(),
                scale_override: None,
                panel: GuiPanel::new(PANEL_PIXELS.0 as f32 / PANEL_PIXELS.1 as f32),
                panel_draw,
                vignette,
                vignette_setting: 0.5,
                moved: 0.0,
                turned: 0.0,
                vignette_strength: 0.0,
                panel_visible: true,
                pointer: Default::default(),
                pointer_hits: [None, None],
                seated: false,
                session,
                mirror,
                space: PlaySpace::default(),
                yaw: 0.0,
                origin: (Vec3::ZERO, Quat::IDENTITY),
                neutral: None,
                last_feet: None,
                room_scale: Default::default(),
                head_collision: Default::default(),
                fade_on_collision: true,
                eye_height: None,
                eye_height_samples: Vec::new(),
                frame: None,
                eyes: None,
                head: None,
                running: false,
                device_name,
                frames: 0,
                stats: RenderStats::default(),
                submit_ms: 0.0,
                wait_ms: 0.0,
                capture: asterune_env::VR_CAPTURE.os().map(|dir| {
                    (
                        std::path::PathBuf::from(dir),
                        asterune_platform::time::Instant::now(),
                    )
                }),
            },
            gfx,
        })
    }

    fn capture_due(&mut self, eye: usize) -> Option<std::path::PathBuf> {
        let (dir, next) = self.capture.as_mut()?;
        if asterune_platform::time::Instant::now() < *next {
            return None;
        }
        if eye == 1 {
            *next = asterune_platform::time::Instant::now()
                + asterune_platform::time::Duration::from_secs(3);
        }
        let _ = asterune_platform::fs::create_dir_all(&*dir);
        Some(dir.clone())
    }

    fn note_render(
        &mut self,
        cpu_ms: f32,
        gpu_ms: f32,
        costliest: Vec<(&'static str, f32)>,
        instanced: (usize, usize),
    ) {
        let stats = &mut self.stats;
        stats.frames += 1;
        stats.cpu_ms += cpu_ms;
        stats.gpu_ms += gpu_ms;
        stats.worst_cpu_ms = stats.worst_cpu_ms.max(cpu_ms);
        if stats.started.elapsed().as_secs_f32() < 3.0 {
            return;
        }
        if tracing::enabled!(tracing::Level::DEBUG) {
            let frames = stats.frames.max(1) as f32;
            let budget = self
                .frame
                .map_or(0.0, |frame| frame.period.as_secs_f32() * 1000.0);
            let top: Vec<String> = costliest
                .iter()
                .take(5)
                .map(|(name, ms)| format!("{name} {ms:.2}"))
                .collect();
            let intervals = stats.intervals.max(1) as f32;
            tracing::debug!(
                "VR {:.0} fps (frame {:.2} ms: begin {:.2} [wait {:.2}, input {:.2}], game {:.2}, eyes cpu {:.2} [worst {:.2}], mirror {:.2}, submit {:.2}), gpu {:.2} ms, budget {budget:.2} ms; stereo: {}; instanced {} parts in {} draws",
                frames / stats.started.elapsed().as_secs_f32(),
                stats.interval_ms / intervals,
                stats.poll_ms / intervals,
                stats.wait_ms / intervals,
                stats.input_ms / intervals,
                stats.prepare_ms / frames,
                stats.cpu_ms / frames,
                stats.worst_cpu_ms,
                stats.mirror_ms / frames,
                stats.submit_ms / frames,
                stats.gpu_ms / frames,
                top.join(", "),
                instanced.0,
                instanced.1
            );
        }
        let last_frame = stats.last_frame;
        *stats = RenderStats {
            last_frame,
            ..RenderStats::default()
        };
    }

    pub(crate) fn running(&self) -> bool {
        self.running
    }

    pub(crate) fn eye_gui_scale(&self) -> f32 {
        const DESKTOP_PIXELS_PER_DEGREE: f32 = 720.0 / 70.0;
        let Some(([eye, _], (_, height))) = self.eyes.zip(self.session.eye_size()) else {
            return 2.4;
        };
        let degrees = (eye.fov.angle_up - eye.fov.angle_down)
            .to_degrees()
            .max(1.0);
        (height as f32 / degrees / DESKTOP_PIXELS_PER_DEGREE).clamp(1.0, 4.0)
    }

    fn take_vignette_strength(&mut self, period: f32) -> f32 {
        let period = period.max(1.0 / 240.0);
        let target = vignette::motion_strength(
            self.vignette_setting,
            self.moved / period,
            self.turned / period,
        );
        self.moved = 0.0;
        self.turned = 0.0;
        let rate = if target > self.vignette_strength {
            14.0
        } else {
            4.0
        };
        let blend = 1.0 - (-rate * period).exp();
        self.vignette_strength += (target - self.vignette_strength) * blend;
        self.vignette_strength
    }

    pub(crate) fn panel_hits(&self) -> [Option<PanelHit>; 2] {
        if !self.panel_visible || !self.panel.is_placed() {
            return [None, None];
        }
        std::array::from_fn(|index| {
            let aim = self.hands[index].aim?;
            self.panel.hit(aim.position, aim.orientation * -Vec3::Z)
        })
    }

    pub(crate) fn recenter_panel(&mut self) {
        if let Some((head, _, _)) = self.head {
            self.panel.snap_to(head);
        }
    }

    pub(crate) fn frame(&self) -> Option<XrFrame> {
        self.frame
    }

    pub(crate) fn eyes(&self) -> Option<[XrEye; 2]> {
        self.eyes
    }

    pub(crate) fn begin_frame(&mut self) -> Result<XrLifecycle> {
        let polled = asterune_platform::time::Instant::now();
        let lifecycle = self.session.poll()?;
        self.running = lifecycle == XrLifecycle::Running;
        self.frame = None;
        self.wait_ms = 0.0;
        if !self.running {
            self.eyes = None;
            self.head = None;
            self.hands = Default::default();
            self.pointer_hits = [None, None];
            return Ok(lifecycle);
        }
        let waited = asterune_platform::time::Instant::now();
        let frame = self.session.wait_frame()?;
        self.wait_ms = waited.elapsed().as_secs_f64() * 1000.0;
        self.stats.wait_ms += self.wait_ms as f32;
        let now = asterune_platform::time::Instant::now();
        if let Some(last) = self.stats.last_frame.replace(now) {
            self.stats.interval_ms += (now - last).as_secs_f32() * 1000.0;
            self.stats.intervals += 1;
        }
        self.frame = Some(frame);
        self.frames += 1;
        if self.frames.is_power_of_two() {
            tracing::debug!(
                "VR frame {} (render {}, period {:?})",
                self.frames,
                frame.should_render,
                frame.period
            );
        }
        self.eyes = self.session.locate_eyes(frame.display_time)?;
        self.head = self.session.locate_head(frame.display_time)?;
        let synced = asterune_platform::time::Instant::now();
        if let Some(input) = self.input.as_mut() {
            if self.session.take_profiles_changed() {
                input.note_profiles_changed();
            }
            self.hands = input.sync(&self.session, frame.display_time)?;
        }
        self.stats.input_ms += synced.elapsed().as_secs_f32() * 1000.0;
        self.stats.poll_ms += (synced - polled).as_secs_f32() * 1000.0;
        let worn = self.session.user_present() != Some(false)
            && self.session.state() == XrSessionState::Focused;
        if let Some((head, _, _)) = self.head
            && worn
        {
            self.measure_eye_height(head.position.y);
        }
        if let Some((head, _, _)) = self.head {
            self.panel
                .follow(head, frame.period.as_secs_f32().clamp(0.0, 0.1));
        }
        Ok(lifecycle)
    }

    fn measure_eye_height(&mut self, height: f32) {
        if self.eye_height.is_some() || !self.session.floor_level() {
            return;
        }
        if (0.5..2.5).contains(&height) {
            self.eye_height_samples.push(height);
        }
        if self.eye_height_samples.len() >= 45 {
            let mut samples = std::mem::take(&mut self.eye_height_samples);
            samples.sort_by(f32::total_cmp);
            self.eye_height = Some(samples[samples.len() / 2]);
            tracing::info!("VR eye height {:.2} m", self.eye_height.unwrap_or_default());
        }
    }

    pub(crate) fn world_scale(&self) -> f32 {
        if let Some(scale) = self.scale_override {
            return scale;
        }
        let height = if self.seated {
            DEFAULT_EYE_HEIGHT_METRES
        } else {
            self.eye_height()
        };
        xr::automatic_scale(AVATAR_EYE_HEIGHT, height)
    }

    pub(crate) fn eye_height(&self) -> f32 {
        self.eye_height.unwrap_or(DEFAULT_EYE_HEIGHT_METRES)
    }

    pub(crate) fn neutral(&self) -> XrPose {
        let mut neutral = self.neutral.unwrap_or(XrPose::IDENTITY);
        neutral.position.y = if self.session.floor_level() {
            self.eye_height()
        } else {
            0.0
        };
        neutral
    }

    pub(crate) fn recenter(&mut self) {
        if self.neutral.is_some() {
            self.eye_height = None;
            self.eye_height_samples.clear();
        }
        if let Some((head, _, _)) = self.head {
            let heading = xr::heading(head.orientation);
            self.neutral = Some(XrPose {
                position: Vec3::new(head.position.x, 0.0, head.position.z),
                orientation: Quat::from_rotation_y(heading),
            });
        }
    }

    fn place(&mut self, origin: (Vec3, Quat)) {
        let world_scale = self.world_scale();
        let neutral = self.neutral();
        let rotation = (origin.1 * neutral.orientation.inverse()).normalize();
        self.origin = origin;
        self.space = PlaySpace {
            position: origin.0 - rotation * (neutral.position * world_scale),
            rotation,
            world_scale,
        };
    }

    pub(crate) fn origin(&self) -> (Vec3, Quat) {
        self.origin
    }

    pub(crate) fn follow_character(&mut self, feet: Vec3) {
        if self.neutral.is_none() && self.head.is_some() {
            self.recenter();
        }
        let eyes = feet + Vec3::Y * AVATAR_EYE_HEIGHT;
        let rotation = Quat::from_rotation_y(self.yaw);
        let teleported = self
            .last_feet
            .is_none_or(|last| last.distance(feet) > TELEPORT_DISTANCE);
        let position = if teleported {
            self.room_scale.reset();
            self.head_collision.reset();
            let drift = self.head_drift();
            eyes - rotation * drift
        } else {
            let last = self.last_feet.expect("not a teleport");
            let (mut position, artificial) = self.room_scale.follow(self.origin.0, feet - last);
            self.moved += artificial;
            position.y = eyes.y;
            position
        };
        self.last_feet = Some(feet);
        self.place((position, rotation));
    }

    fn head_drift(&self) -> Vec3 {
        let Some((head, _, _)) = self.head else {
            return Vec3::ZERO;
        };
        let neutral = self.neutral();
        let local = neutral.orientation.inverse() * (head.position - neutral.position);
        Vec3::new(local.x, 0.0, local.z) * self.world_scale()
    }

    pub(crate) fn follow_camera(&mut self, position: Vec3, rotation: Quat) {
        if self.neutral.is_none() && self.head.is_some() {
            self.recenter();
        }
        self.last_feet = None;
        self.room_scale.reset();
        self.head_collision.reset();
        self.place((position, rotation));
    }

    pub(crate) fn turn(&mut self, radians: f32) {
        let pivot = self
            .head_world()
            .map(|(position, _)| position)
            .unwrap_or(self.origin.0);
        self.yaw += radians;
        self.turned += radians.abs();
        let turn = Quat::from_rotation_y(radians);
        let position = pivot + turn * (self.origin.0 - pivot);
        self.place((position, Quat::from_rotation_y(self.yaw)));
    }

    pub(crate) fn user_direction(&self, metres: Vec3) -> Vec3 {
        self.neutral().orientation.inverse() * metres * self.world_scale()
    }

    pub(crate) fn user_rotation_rate(&self, radians: Vec3) -> Vec3 {
        self.neutral().orientation.inverse() * radians
    }

    pub(crate) fn script_frame(&self) -> asterune_game_core::VrFrameInput {
        use asterune_game_core::{VrButton, VrHandInput, VrJoint};
        let hands = std::array::from_fn(|index| {
            let hand = &self.hands[index];
            let mut pressed = 0u16;
            let mut touched = 0u16;
            for (down, button) in [
                (hand.trigger_click, VrButton::Trigger),
                (hand.squeeze_click, VrButton::Grip),
                (hand.primary, VrButton::Primary),
                (hand.secondary, VrButton::Secondary),
                (hand.thumbstick_click, VrButton::Thumbstick),
                (hand.trackpad_click, VrButton::Trackpad),
                (hand.menu, VrButton::Menu),
            ] {
                if down {
                    pressed |= button.bit();
                }
            }
            for (touch, button) in [
                (hand.trigger_touch, VrButton::Trigger),
                (hand.squeeze > 0.05, VrButton::Grip),
                (hand.primary_touch, VrButton::Primary),
                (hand.secondary_touch, VrButton::Secondary),
                (hand.thumbstick_touch, VrButton::Thumbstick),
                (hand.trackpad_touch, VrButton::Trackpad),
                (hand.thumbrest_touch, VrButton::ThumbRest),
            ] {
                if touch {
                    touched |= button.bit();
                }
            }
            let pointer = self.pointer_hits[index];
            VrHandInput {
                pointer_on_gui: pointer.is_some(),
                pointer_distance: pointer.map(|hit| hit.distance * self.world_scale()),
                connected: hand.connected,
                profile: hand.profile.name().to_owned(),
                grip: hand.grip.map(|pose| self.user_transform(pose)),
                aim: hand.aim.map(|pose| self.user_transform(pose)),
                velocity: self.user_direction(hand.velocity),
                angular_velocity: self.user_rotation_rate(hand.angular_velocity),
                trigger: hand.trigger,
                grip_value: hand.squeeze,
                grip_force: hand.squeeze_force,
                thumbstick: hand.thumbstick,
                trackpad: hand.trackpad,
                trackpad_force: hand.trackpad_force,
                pressed,
                touched,
                has_thumbstick: hand.profile.has_thumbstick(),
                has_trackpad: hand.profile.has_trackpad(),
                fingers: hand.joints.as_deref().and_then(finger_curls),
                joints: hand.joints.as_ref().map(|joints| {
                    joints
                        .iter()
                        .map(|(pose, radius)| {
                            let (position, rotation) = self.user_transform(*pose);
                            VrJoint {
                                position,
                                rotation,
                                radius: *radius,
                            }
                        })
                        .collect()
                }),
            }
        });
        let (head, head_velocity, head_angular_velocity) = match self.head {
            Some((pose, velocity, angular)) => (
                Some(self.user_transform(pose)),
                self.user_direction(velocity),
                self.user_rotation_rate(angular),
            ),
            None => (None, Vec3::ZERO, Vec3::ZERO),
        };
        let scale = self.world_scale();
        asterune_game_core::VrFrameInput {
            head,
            head_velocity,
            head_angular_velocity,
            hands,
            origin: self.origin,
            world_scale: scale,
            session_state: u32::from(self.session.state().wire()),
            user_present: self.session.user_present().unwrap_or(true),
            refresh_rate: self.session.refresh_rate().unwrap_or(0.0),
            refresh_rates: self.session.refresh_rates(),
            play_area: self.session.play_area().unwrap_or_default() * scale,
            eye_height: self.eye_height(),
            gui_panel: (self.panel_visible && self.panel.is_placed()).then(|| {
                (
                    self.space
                        .pose(self.panel.pose.position, self.panel.pose.orientation),
                    self.panel.size * scale,
                )
            }),
        }
    }

    pub(crate) fn apply_requests(&mut self, requests: Vec<asterune_game_core::VrRequest>) {
        use asterune_game_core::VrRequest;
        for request in requests {
            let result = match request {
                VrRequest::Vibrate {
                    hand,
                    amplitude,
                    seconds,
                    frequency,
                } => self.input.as_ref().map_or(Ok(()), |input| {
                    input.vibrate(&self.session, hand, amplitude, seconds, frequency)
                }),
                VrRequest::StopVibration { hand } => self
                    .input
                    .as_ref()
                    .map_or(Ok(()), |input| input.stop_vibration(&self.session, hand)),
                VrRequest::Recenter => {
                    self.recenter();
                    self.recenter_panel();
                    self.last_feet = None;
                    Ok(())
                }
                VrRequest::Turn { radians } => {
                    self.turn(radians);
                    Ok(())
                }
                VrRequest::RefreshRate(hertz) => self.session.set_refresh_rate(hertz),
                VrRequest::RecenterGuiPanel => {
                    self.recenter_panel();
                    Ok(())
                }
            };
            if let Err(error) = result {
                tracing::warn!("VR request {request:?} failed: {error:#}");
            }
        }
    }

    pub(crate) fn user_transform(&self, pose: XrPose) -> (Vec3, Quat) {
        let neutral = self.neutral();
        let inverse = neutral.orientation.inverse();
        (
            inverse * (pose.position - neutral.position) * self.world_scale(),
            (inverse * pose.orientation).normalize(),
        )
    }

    pub(crate) fn head_world(&self) -> Option<(Vec3, Quat)> {
        self.head
            .map(|(pose, _, _)| self.space.pose(pose.position, pose.orientation))
    }

    pub(crate) fn eye_view_projection(&self, eye: &XrEye) -> (Mat4, Vec3) {
        let fov = EyeFov::from_angles(
            eye.fov.angle_left,
            eye.fov.angle_right,
            eye.fov.angle_up,
            eye.fov.angle_down,
        );
        let projection = xr::off_center_infinite_reverse_z(fov, NEAR);
        let view = self.space.view(eye.pose.position, eye.pose.orientation);
        let position = self.space.point(eye.pose.position);
        (projection * view, position)
    }

    pub(crate) fn head_view(&self) -> Option<(Vec3, Quat, Mat4)> {
        let eyes = self.eyes?;
        let (position, rotation) = self.head_world()?;
        let left = eyes[0].fov;
        let right = eyes[1].fov;
        let fov = EyeFov::from_angles(
            left.angle_left.min(right.angle_left),
            left.angle_right.max(right.angle_right),
            left.angle_up.max(right.angle_up),
            left.angle_down.min(right.angle_down),
        );
        Some((
            position,
            rotation,
            xr::off_center_infinite_reverse_z(fov, NEAR),
        ))
    }

    pub(crate) fn eye_sky_view_projection(&self, eye: &XrEye) -> Mat4 {
        let fov = EyeFov::from_angles(
            eye.fov.angle_left,
            eye.fov.angle_right,
            eye.fov.angle_up,
            eye.fov.angle_down,
        );
        let projection = xr::off_center_infinite_reverse_z(fov, NEAR);
        let rotation = self.space.orientation(eye.pose.orientation);
        projection * Mat4::from_quat(rotation).inverse()
    }

    pub(crate) fn shutdown(&mut self, gfx: &mut Gfx) {
        let _ = self.skip_frame();
        self.session.request_exit();
        gfx.release_frame_texture();
        self.mirror.forget_eyes();
        self.session.forget_eye_images();
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    }

    pub(crate) fn skip_frame(&mut self) -> Result<()> {
        if self.frame.take().is_some() {
            self.stats = RenderStats::default();
            self.submit_ms = 0.0;
            self.session.end_frame(None)?;
        }
        Ok(())
    }

    pub(crate) fn submit_frame(&mut self, eyes: &[XrEye; 2]) -> Result<()> {
        self.session.end_frame(Some(eyes))
    }
}

impl Drop for VrRuntime {
    fn drop(&mut self) {
        self.mirror.forget_eyes();
        xr::set_active(false);
    }
}

pub(crate) struct EyeScene<'a> {
    pub draws: &'a [&'a GpuMesh],
    pub gui: &'a GuiRenderData,
    pub eye_guis: Option<&'a [GuiRenderData; 2]>,
    pub part_bundle: Option<&'a WorldRenderBundle>,
    pub terrain: Option<&'a TerrainScene>,
    pub particles: &'a ParticleBatcher,
    pub camera: CameraUniforms,
    pub sky: SkyUniforms,
    pub post: PostProcess,
    pub underwater: Option<[f32; 3]>,
}

pub(crate) fn render_eyes(vr: &mut VrRuntime, gfx: &mut Gfx, scene: EyeScene<'_>) -> Result<()> {
    if let Some(waited) = vr.stats.last_frame {
        vr.stats.prepare_ms += waited.elapsed().as_secs_f32() * 1000.0;
    }
    let frame = vr.frame().expect("render_eyes needs a frame");
    let Some(eyes) = vr.eyes().filter(|_| frame.should_render) else {
        return vr.skip_frame();
    };
    vr.session.begin_render_frame()?;
    if let Some(masks) = vr.session.take_visibility_masks() {
        for (eye, mask) in masks.iter().enumerate() {
            let vertices: Vec<_> = mask.vertices.iter().map(|v| [v.x, v.y]).collect();
            gfx.set_hidden_area_mesh(eye, &vertices, &mask.indices);
            tracing::debug!(
                "VR eye {eye} hidden area mesh: {} triangles",
                mask.indices.len() / 3
            );
        }
    }
    let empty = GuiRenderData::default();
    let started = asterune_platform::time::Instant::now();
    let vignette = vr.take_vignette_strength(frame.period.as_secs_f32());
    let panel =
        (vr.panel_visible && vr.panel.is_placed() && !scene.gui.quads.is_empty()).then(|| {
            let (position, rotation) = vr
                .space
                .pose(vr.panel.pose.position, vr.panel.pose.orientation);
            PanelPlacement {
                position,
                rotation,
                size: vr.panel.size * vr.space.world_scale,
                radius: vr.panel.radius * vr.space.world_scale,
            }
        });
    if panel.is_some() {
        gfx.render_gui_panel(&vr.panel_draw.texture, scene.gui)?;
    }
    gfx.set_gui_target_size(None);
    gfx.set_gui_scale(vr.eye_gui_scale());

    let mut left_timings = None;
    for (index, eye) in eyes.iter().enumerate() {
        let (view_projection, position) = vr.eye_view_projection(eye);
        let mut camera = scene.camera;
        camera.view_proj = view_projection.to_cols_array_2d();
        camera.camera_pos[..3].copy_from_slice(&position.to_array());
        let mut sky = scene.sky;
        sky.ndc_to_ray = render::sky_ray_matrix(vr.eye_sky_view_projection(eye));
        gfx.set_secondary_view(index > 0);
        let fov = EyeFov::from_angles(
            eye.fov.angle_left,
            eye.fov.angle_right,
            eye.fov.angle_up,
            eye.fov.angle_down,
        );
        gfx.set_hidden_area_projection(index, xr::off_center_infinite_reverse_z(fov, NEAR));
        gfx.write_frame_uniforms(&camera, &sky);
        let target = vr.session.eye_target(index)?;
        gfx.set_frame_texture(target.clone());
        let drawn = gfx.render_with_terrain_and_overlay(
            scene.draws.iter().copied(),
            scene.part_bundle,
            scene.terrain,
            scene.particles,
            scene.eye_guis.map_or(&empty, |guis| &guis[index]),
            position,
            view_projection,
            scene.post,
            scene.underwater,
            |gfx, encoder, target| {
                if let Some(placement) = panel {
                    vr.panel_draw.encode(
                        &gfx.device,
                        &gfx.queue,
                        encoder,
                        target,
                        gfx.scene_depth_view(),
                        index,
                        view_projection,
                        placement,
                    );
                }
                vr.vignette.encode(
                    &gfx.queue,
                    encoder,
                    target,
                    index,
                    vignette::optical_centre(fov),
                    vignette,
                    vr.head_collision.fade,
                );
                if index == 0 {
                    vr.mirror.copy_eye(&gfx.device, &gfx.queue, encoder, target);
                }
                mirror::restore_color_target(encoder, target);
            },
        );
        if drawn.is_ok()
            && let Some(dir) = vr.capture_due(index)
        {
            capture_eye(gfx, &target, index, vr.frames, &dir);
        }
        vr.session.release_eye(index)?;
        drawn?;
        if index == 0 {
            left_timings = Some(gfx.render_timings());
        }
    }
    gfx.set_gui_target_size(Some(PANEL_PIXELS));
    gfx.set_gui_scale(PANEL_GUI_SCALE);
    gfx.set_secondary_view(false);
    if let Some(left) = left_timings {
        gfx.finish_stereo_timings(left);
    }
    let cpu_ms = started.elapsed().as_secs_f32() * 1000.0;
    let submitted = asterune_platform::time::Instant::now();
    vr.submit_frame(&eyes)?;
    vr.submit_ms = submitted.elapsed().as_secs_f64() * 1000.0;
    vr.stats.submit_ms += vr.submit_ms as f32;
    let mirrored = asterune_platform::time::Instant::now();
    vr.mirror.present(&gfx.device, &gfx.queue);
    vr.stats.mirror_ms += mirrored.elapsed().as_secs_f32() * 1000.0;
    let gpu = gfx.gpu_pass_timings();
    let costliest = if vr.stats.started.elapsed().as_secs_f32() >= 3.0 {
        gpu.map_or_else(Vec::new, |gpu| gpu.costliest())
    } else {
        Vec::new()
    };
    vr.note_render(
        cpu_ms,
        gpu.map_or(0.0, |gpu| gpu.total_ms()),
        costliest,
        gfx.dynamic_instance_counts(),
    );
    vr.frame = None;
    Ok(())
}

impl EngineState {
    pub(crate) fn vr_begin_frame(&mut self) -> Result<()> {
        if self.xr.sim.is_some() {
            return Ok(());
        }
        let Some(vr) = self.xr.headset.as_mut() else {
            return Ok(());
        };
        self.clock.next_frame_at = None;
        let previous_state = vr.session.state();
        if vr.begin_frame()? == crate::xr::session::XrLifecycle::Exit {
            self.session.leave_requested = true;
        }
        let focus_changed = previous_state != vr.session.state();
        if !vr.running() {
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(20));
        }
        {
            let world = self.world.borrow();
            let state = world.vr();
            vr.scale_override = world.vr_world_scale_override();
            vr.seated = state.comfort.seated;
            vr.panel_visible = state.gui_panel_visible;
            vr.vignette_setting = state.comfort.vignette;
            vr.fade_on_collision = state.fade_out_view_on_collision;
        }
        self.drive_vr_pointer();
        if focus_changed {
            self.apply_output_volume();
        }
        let Some(vr) = self.xr.headset.as_mut() else {
            return Ok(());
        };
        let (name, frame) = (vr.device_name.clone(), vr.script_frame());
        if !self.world.borrow().vr().enabled {
            self.gameplay().set_vr_device(Some(&name));
        }
        self.gameplay().set_vr_frame(frame);
        Ok(())
    }

    fn drive_vr_pointer(&mut self) {
        let comfort = self.world.borrow().vr().comfort;
        let viewport = self.gfx.gui_viewport();
        let raw = match self.xr.headset.as_ref() {
            Some(vr) if comfort.laser_pointer != 0 => vr.panel_hits(),
            Some(_) => [None, None],
            None => return,
        };
        let dominant = if comfort.dominant_hand == 1 { 0 } else { 1 };
        let hits = std::array::from_fn(|index| {
            raw[index].filter(|hit| {
                (comfort.laser_pointer == 2 || index == dominant)
                    && self.gui_catches_pointer_at((
                        hit.uv.x * viewport.0 as f32,
                        hit.uv.y * viewport.1 as f32,
                    ))
            })
        });
        let Some(vr) = self.xr.headset.as_mut() else {
            return;
        };
        vr.pointer_hits = hits;
        let change = vr.pointer.update(
            vr.hands.each_ref().map(|hand| hand.trigger_click),
            hits.map(|hit| hit.is_some()),
            dominant,
            comfort.laser_pointer == 2,
            comfort.laser_pointer != 0 && vr.panel_visible,
        );
        let hand = change.hand;
        let state = &vr.hands[hand];
        let stick = if state.profile.has_thumbstick() || !state.trackpad_touch {
            state.thumbstick.y
        } else {
            state.trackpad.y
        };
        let period = vr
            .frame()
            .map_or(1.0 / 90.0, |frame| frame.period.as_secs_f32());
        let scroll = if stick.abs() > 0.2 {
            stick.signum() * ((stick.abs() - 0.2) / 0.8).powf(1.5) * 15.0 * period
        } else {
            0.0
        };
        if change.cancel_capture {
            self.process_gui_pointer(GuiPointerEvent::LeftViewport);
            self.process_gui_pointer(GuiPointerEvent::Button1Released);
            self.xr.pointer_on_gui = false;
        }
        match hits[hand] {
            Some(hit) => {
                let at = (hit.uv.x * viewport.0 as f32, hit.uv.y * viewport.1 as f32);
                self.note_pointer_moved(at);
                self.xr.pointer_on_gui = true;
                if scroll != 0.0 {
                    self.flush_pending_pointer();
                    self.process_gui_scroll(WheelDelta::lines(0.0, scroll));
                }
                if change.release && !change.cancel_capture {
                    self.flush_pending_pointer();
                    self.process_gui_pointer(GuiPointerEvent::Button1Released);
                }
                if change.press {
                    self.flush_pending_pointer();
                    self.process_gui_pointer(GuiPointerEvent::Button1Pressed);
                }
            }
            None => {
                if std::mem::replace(&mut self.xr.pointer_on_gui, false) {
                    self.process_gui_pointer(GuiPointerEvent::LeftViewport);
                }
                if change.release && !change.cancel_capture {
                    self.process_gui_pointer(GuiPointerEvent::Button1Released);
                }
            }
        }
    }

    pub(crate) fn place_vr_room(
        &mut self,
        feet: Vec3,
        colliders: &[asterune_game_core::PrimitiveCollider],
        dt: f32,
    ) {
        let Some(vr) = self.xr.headset.as_mut() else {
            return;
        };
        vr.apply_requests(self.world.borrow_mut().take_vr_requests());
        let first_person = self
            .world
            .borrow()
            .live_rig_subject()
            .is_some_and(|subject| subject.first_person);
        let controller = self.world.borrow().movement_of(self.local_player_id);
        let taken = controller.map_or(Vec3::ZERO, |controller| {
            self.world.borrow_mut().take_room_step_taken(controller)
        });
        let mut room_step = Vec3::ZERO;
        match first_person {
            false => {
                let (position, rotation) = self.camera.frame();
                let forward = rotation * -Vec3::Z;
                let heading = Quat::from_rotation_y((-forward.x).atan2(-forward.z));
                vr.follow_camera(position, heading);
            }
            true => {
                vr.room_scale.absorb(taken);
                vr.follow_character(feet);
                let worn = vr.session.user_present() != Some(false)
                    && vr.session.state() == XrSessionState::Focused;
                if worn && let Some((head, _)) = vr.head_world() {
                    room_step = RoomScale::offset(head, feet);
                }
                if vr.fade_on_collision {
                    if let Some((head, _)) = vr.head_world() {
                        vr.head_collision
                            .update(head, vr.world_scale(), colliders, dt);
                    }
                } else {
                    vr.head_collision.reset();
                }
            }
        }
        if let Some(controller) = controller {
            self.world.borrow_mut().set_room_step(controller, room_step);
        }
        let head = vr.head_view();
        if first_person {
            let (origin, rotation) = vr.origin();
            let mut world = self.world.borrow_mut();
            if let Some(id) = world.current_camera()
                && let Some(node) = world.node_mut(id)
                && let asterune_game_core::instance::InstanceComponent::Camera(camera) =
                    &mut node.component
            {
                camera.position = origin;
                camera.rotation = rotation;
                if let Some((eye, _, _)) = head {
                    camera.focus_position = eye;
                }
            }
        }
        self.camera.set_vr_view(head);
        let frame = vr.script_frame();
        self.gameplay().set_vr_frame(frame);
    }
}

fn capture_eye(gfx: &Gfx, texture: &wgpu::Texture, eye: usize, frame: u64, dir: &std::path::Path) {
    let (width, height) = (texture.width(), texture.height());
    let row = width * 4;
    let padded = (row + 255) & !255;
    let buffer = buffers::readback(
        &gfx.device,
        "vr_eye_capture",
        u64::from(padded) * u64::from(height),
    );
    let mut encoder = gfx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vr_eye_capture"),
        });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    mirror::restore_color_target(&mut encoder, texture);
    gfx.queue.submit(std::iter::once(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    if !receiver.recv().is_ok_and(|result| result.is_ok()) {
        return;
    }
    let mapped = slice
        .get_mapped_range()
        .expect("buffer readback must be mapped");
    let mut pixels = Vec::with_capacity((row * height) as usize);
    for line in mapped.chunks(padded as usize) {
        pixels.extend_from_slice(&line[..row as usize]);
    }
    drop(mapped);
    buffer.unmap();
    if texture.format().remove_srgb_suffix() == wgpu::TextureFormat::Bgra8Unorm {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    let name = format!(
        "eye-{}-{frame:06}.png",
        if eye == 0 { "left" } else { "right" }
    );
    if let Some(image) = image::RgbaImage::from_raw(width, height, pixels) {
        let path = dir.join(name);
        match image.save(&path) {
            Ok(()) => tracing::info!("Saved VR capture {}", path.display()),
            Err(error) => tracing::warn!("Cannot save VR capture {}: {error}", path.display()),
        }
    }
}

struct RenderStats {
    started: asterune_platform::time::Instant,
    frames: u32,
    cpu_ms: f32,
    gpu_ms: f32,
    worst_cpu_ms: f32,
    wait_ms: f32,
    mirror_ms: f32,
    poll_ms: f32,
    input_ms: f32,
    prepare_ms: f32,
    submit_ms: f32,
    interval_ms: f32,
    intervals: u32,
    last_frame: Option<asterune_platform::time::Instant>,
}

impl Default for RenderStats {
    fn default() -> Self {
        Self {
            started: asterune_platform::time::Instant::now(),
            frames: 0,
            cpu_ms: 0.0,
            gpu_ms: 0.0,
            worst_cpu_ms: 0.0,
            wait_ms: 0.0,
            mirror_ms: 0.0,
            poll_ms: 0.0,
            input_ms: 0.0,
            prepare_ms: 0.0,
            submit_ms: 0.0,
            interval_ms: 0.0,
            intervals: 0,
            last_frame: None,
        }
    }
}
