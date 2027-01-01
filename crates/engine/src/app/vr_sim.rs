use std::collections::HashSet;

use asterune_game_core::{VrButton, VrFrameInput, VrHandInput, VrJoint};
use glam::{Quat, Vec2, Vec3};
use winit::keyboard::KeyCode;

use crate::app::vr::PANEL_PIXELS;
use crate::render;
use crate::render::Gfx;
use crate::xr::DEFAULT_EYE_HEIGHT_METRES;
use crate::xr::panel::GuiPanel;
use crate::xr::panel_draw::PanelDraw;

const KEYS: [KeyCode; 12] = [
    KeyCode::KeyW,
    KeyCode::KeyA,
    KeyCode::KeyS,
    KeyCode::KeyD,
    KeyCode::KeyQ,
    KeyCode::KeyE,
    KeyCode::Space,
    KeyCode::KeyR,
    KeyCode::KeyF,
    KeyCode::KeyG,
    KeyCode::KeyT,
    KeyCode::Tab,
];

const RIGHT_HAND: Vec3 = Vec3::new(0.17, -0.2, -0.4);
const GRIP_TILT: f32 = 1.25;

pub(crate) struct VrSimulator {
    keys: HashSet<KeyCode>,
    mouse: [bool; 2],
    pub(crate) device_name: &'static str,
}

impl VrSimulator {
    pub(crate) fn new() -> Self {
        tracing::info!(
            "VR simulator controls: mouse look; left/right click = right trigger/grip; WASD walk; Q/E turn; Space jump; F/G/T = left X/grip/trigger; R = right B; Tab = menu"
        );
        Self {
            keys: HashSet::new(),
            mouse: [false; 2],
            device_name: "Asterune VR Simulator",
        }
    }

    pub(crate) fn key(&mut self, code: KeyCode, pressed: bool) -> bool {
        if !KEYS.contains(&code) {
            return false;
        }
        if pressed {
            self.keys.insert(code);
        } else {
            self.keys.remove(&code);
        }
        true
    }

    pub(crate) fn mouse(&mut self, right_button: bool, pressed: bool) {
        self.mouse[usize::from(right_button)] = pressed;
    }

    pub(crate) fn release(&mut self) {
        self.keys.clear();
        self.mouse = [false; 2];
    }

    fn held(&self, code: KeyCode) -> bool {
        self.keys.contains(&code)
    }

    pub(crate) fn frame(&self, origin: (Vec3, Quat), world_scale: f32) -> VrFrameInput {
        let axis = |positive: KeyCode, negative: KeyCode| {
            f32::from(u8::from(self.held(positive))) - f32::from(u8::from(self.held(negative)))
        };
        let walk = Vec2::new(
            axis(KeyCode::KeyD, KeyCode::KeyA),
            axis(KeyCode::KeyW, KeyCode::KeyS),
        );
        let walk = if walk.length_squared() > 1.0 {
            walk.normalize()
        } else {
            walk
        };
        let turn = Vec2::new(axis(KeyCode::KeyE, KeyCode::KeyQ), 0.0);
        let hand = |index: usize| {
            let side = if index == 0 { -1.0 } else { 1.0 };
            let at = Vec3::new(RIGHT_HAND.x * side, RIGHT_HAND.y, RIGHT_HAND.z) * world_scale;
            let mut pressed = 0u16;
            let mut set = |button: VrButton, down: bool| {
                if down {
                    pressed |= button.bit();
                }
            };
            let trigger = if index == 1 {
                self.mouse[0]
            } else {
                self.held(KeyCode::KeyT)
            };
            let grip = if index == 1 {
                self.mouse[1]
            } else {
                self.held(KeyCode::KeyG)
            };
            set(VrButton::Trigger, trigger);
            set(VrButton::Grip, grip);
            if index == 1 {
                set(VrButton::Primary, self.held(KeyCode::Space));
                set(VrButton::Secondary, self.held(KeyCode::KeyR));
            } else {
                set(VrButton::Primary, self.held(KeyCode::KeyF));
                set(VrButton::Menu, self.held(KeyCode::Tab));
            }
            let curls = [
                if pressed & (VrButton::Primary.bit() | VrButton::Secondary.bit()) != 0 {
                    0.8
                } else {
                    0.2
                },
                if trigger { 1.0 } else { 0.1 },
                if grip { 1.0 } else { 0.15 },
                if grip { 1.0 } else { 0.2 },
                if grip { 1.0 } else { 0.25 },
            ];
            let held = (at, Quat::from_rotation_x(GRIP_TILT));
            let joints = simulated_hand(index == 0, held, world_scale, curls);
            VrHandInput {
                connected: true,
                profile: "Simulator".into(),
                fingers: Some(curls),
                joints: Some(joints),
                grip: Some(held),
                aim: Some((at, Quat::IDENTITY)),
                trigger: f32::from(u8::from(trigger)),
                grip_value: f32::from(u8::from(grip)),
                thumbstick: if index == 0 { walk } else { turn },
                pressed,
                touched: pressed,
                has_thumbstick: true,
                ..VrHandInput::default()
            }
        };
        VrFrameInput {
            head: Some((Vec3::ZERO, Quat::IDENTITY)),
            hands: [hand(0), hand(1)],
            origin,
            world_scale,
            session_state: 3,
            user_present: true,
            refresh_rate: 90.0,
            refresh_rates: vec![90.0],
            play_area: Vec2::new(2.0, 2.0) * world_scale,
            eye_height: DEFAULT_EYE_HEIGHT_METRES,
            gui_panel: None,
            ..VrFrameInput::default()
        }
    }
}

pub(crate) struct SimPanel {
    pub(crate) panel: GuiPanel,
    pub(crate) draw: PanelDraw,
    pub(crate) cursor: Option<(f32, f32)>,
    pub(crate) eye: Vec3,
    pub(crate) inverse_view_projection: glam::Mat4,
    pub(crate) on_gui: bool,
}

impl SimPanel {
    pub(crate) fn new(gfx: &Gfx) -> Self {
        let (width, height) = PANEL_PIXELS;
        Self {
            panel: GuiPanel::new(width as f32 / height as f32),
            draw: PanelDraw::new(
                &gfx.device,
                gfx.frame_format(),
                render::scene_sample_count(),
                (width, height),
            ),
            cursor: None,
            eye: Vec3::ZERO,
            inverse_view_projection: glam::Mat4::IDENTITY,
            on_gui: false,
        }
    }

    pub(crate) fn ray(&self, at: (f32, f32), window: (f32, f32)) -> Vec3 {
        let ndc = glam::Vec2::new(
            at.0 / window.0.max(1.0) * 2.0 - 1.0,
            1.0 - at.1 / window.1.max(1.0) * 2.0,
        );
        let near = self.inverse_view_projection.project_point3(ndc.extend(1.0));
        let far = self.inverse_view_projection.project_point3(ndc.extend(0.5));
        (far - near).normalize_or(-Vec3::Z)
    }
}

fn simulated_hand(
    left: bool,
    grip: (Vec3, Quat),
    world_scale: f32,
    curls: [f32; 5],
) -> Vec<VrJoint> {
    let radii = model_radii();
    asterune_game_core::tracked_pose::simulated_hand(left, grip, world_scale, curls)
        .iter()
        .enumerate()
        .map(|(joint, pose)| VrJoint {
            position: pose.position,
            rotation: pose.rotation,
            radius: radii[joint],
        })
        .collect()
}

fn model_radii() -> [f32; 26] {
    std::array::from_fn(|joint| match joint {
        0 | 1 => 0.02,
        5 | 10 | 15 | 20 | 25 => 0.007,
        _ => 0.009,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_drive_sticks_and_buttons() {
        let mut sim = VrSimulator::new();
        assert!(sim.key(KeyCode::KeyW, true));
        assert!(sim.key(KeyCode::KeyD, true));
        assert!(sim.key(KeyCode::Space, true));
        assert!(!sim.key(KeyCode::KeyZ, true), "other keys are the game's");
        sim.mouse(false, true);
        let frame = sim.frame((Vec3::ZERO, Quat::IDENTITY), 3.5);
        let [left, right] = &frame.hands;
        assert!(
            (left.thumbstick.length() - 1.0).abs() < 1e-5,
            "diagonal is unit length"
        );
        assert!(left.thumbstick.x > 0.0 && left.thumbstick.y > 0.0);
        assert!(right.pressed & VrButton::Primary.bit() != 0, "space is A");
        assert_eq!(
            left.fingers.unwrap()[0],
            0.2,
            "the left thumb is independent"
        );
        assert_eq!(right.fingers.unwrap()[0], 0.8);
        assert!(right.pressed & VrButton::Trigger.bit() != 0 && right.trigger == 1.0);
        assert!(right.grip.unwrap().0.x > 0.0 && left.grip.unwrap().0.x < 0.0);
        assert_eq!(
            right.joints.as_ref().map(Vec::len),
            Some(26),
            "a whole hand"
        );
        assert!(
            right.fingers.unwrap()[1] > 0.9,
            "the trigger curls the index finger"
        );
        sim.release();
        let frame = sim.frame((Vec3::ZERO, Quat::IDENTITY), 3.5);
        assert_eq!(frame.hands[1].pressed, 0);
    }
}
