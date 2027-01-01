pub use asterune_core_types::vr::*;

use glam::{Quat, Vec2, Vec3};

use crate::input::InputEvent;
use crate::world::World;

impl World {
    pub fn vr(&self) -> &VrState {
        &self.vr
    }

    pub fn vr_mut(&mut self) -> &mut VrState {
        &mut self.vr
    }

    pub fn set_vr_device(&mut self, device: Option<&str>) -> Vec<(InputEvent, bool)> {
        let (enabled, name) = match device {
            Some(name) => (true, name.to_owned()),
            None => (false, String::new()),
        };
        let vr = &mut self.vr;
        let was_enabled = vr.enabled;
        let name_changed = vr.device_name != name;
        vr.enabled = enabled;
        vr.device_name = name;
        if !enabled {
            vr.clear_requests();
        }
        let scale = vr.frame.world_scale;
        self.input_mut().set_vr_enabled(enabled);
        let input = if enabled {
            Vec::new()
        } else {
            self.set_vr_frame(VrFrameInput {
                world_scale: scale,
                ..VrFrameInput::default()
            })
        };
        if was_enabled != enabled {
            self.notify_vr_changed(&["VREnabled", "VRDeviceAvailable"]);
        }
        if name_changed {
            self.notify_vr_changed(&["VRDeviceName"]);
        }
        input
    }

    pub fn set_vr_pose(&mut self, part: VrPart, pose: Option<(Vec3, Quat)>) {
        let index = part.index();
        let target = match index {
            0 => &mut self.vr.frame.head,
            _ => &mut self.vr.frame.hands[index - 1].grip,
        };
        let previous = std::mem::replace(target, pose);
        self.record_vr_pose(index, previous, pose);
    }

    fn record_vr_pose(
        &mut self,
        index: usize,
        previous: Option<(Vec3, Quat)>,
        pose: Option<(Vec3, Quat)>,
    ) {
        if previous.is_some() != pose.is_some() {
            self.vr.events.push(VrEvent::UserTransformEnabled {
                part: index,
                enabled: pose.is_some(),
            });
        }
        if previous != pose {
            let transform = self.vr.frame.user_transform(index);
            self.vr.events.push(VrEvent::UserTransformChanged {
                part: index,
                transform,
            });
        }
    }

    pub fn set_vr_frame(&mut self, frame: VrFrameInput) -> Vec<(InputEvent, bool)> {
        let previous = std::mem::replace(&mut self.vr.frame, frame.clone());
        for index in 0..3 {
            self.record_vr_pose(index, previous.pose(index), frame.pose(index));
        }
        let mut changed: Vec<&'static str> = Vec::new();
        if previous.session_state != frame.session_state {
            changed.push("SessionState");
            self.vr.events.push(VrEvent::SessionStateChanged {
                state: frame.session_state,
            });
        }
        if previous.user_present != frame.user_present {
            changed.push("UserPresent");
            self.vr.events.push(VrEvent::UserPresenceChanged {
                present: frame.user_present,
            });
        }
        if previous.refresh_rate != frame.refresh_rate {
            changed.push("RefreshRate");
        }
        if previous.play_area != frame.play_area {
            changed.push("PlayAreaSize");
        }
        if previous.eye_height != frame.eye_height {
            changed.push("EyeHeight");
        }
        if previous.world_scale != frame.world_scale {
            changed.push("WorldScale");
        }
        if !changed.is_empty() {
            self.notify_vr_changed(&changed);
        }
        let mut input = vr_button_input(&previous, &frame);
        for hand in 0..2 {
            self.record_vr_hand(hand, &previous.hands[hand], &frame.hands[hand], &mut input);
        }
        input
    }

    fn record_vr_hand(
        &mut self,
        hand: usize,
        before: &VrHandInput,
        now: &VrHandInput,
        input: &mut Vec<(InputEvent, bool)>,
    ) {
        if before.connected != now.connected {
            self.vr.events.push(if now.connected {
                VrEvent::ControllerConnected {
                    hand,
                    profile: now.profile.clone(),
                }
            } else {
                VrEvent::ControllerDisconnected { hand }
            });
        }
        if before.grip.is_some() != now.grip.is_some() {
            self.vr.events.push(VrEvent::HandTracking {
                hand,
                tracked: now.grip.is_some(),
            });
        }
        for button in VrButton::ALL {
            let was = before.pressed & button.bit() != 0;
            let is = now.pressed & button.bit() != 0;
            if was == is {
                continue;
            }
            let button = button as u32;
            self.vr.events.push(if is {
                VrEvent::ButtonDown { hand, button }
            } else {
                VrEvent::ButtonUp { hand, button }
            });
        }
        let stick = |input: &VrHandInput| {
            if input.has_thumbstick || !input.has_trackpad {
                input.thumbstick
            } else if input.touched & VrButton::Trackpad.bit() != 0 {
                input.trackpad
            } else {
                Vec2::ZERO
            }
        };
        let (stick_before, stick_now) = (stick(before), stick(now));
        if stick_before != stick_now {
            input.push((
                InputEvent {
                    input_type: crate::enums::USER_INPUT_TYPE_GAMEPAD1,
                    state: 1,
                    key_code: if hand == 0 { 1016 } else { 1017 },
                    position: stick_now.extend(0.0),
                    delta: (stick_now - stick_before).extend(0.0),
                },
                false,
            ));
        }
        let trigger_key = if hand == 0 { 1007 } else { 1006 };
        for (key_code, before_value, now_value) in [
            (trigger_key, before.trigger, now.trigger),
            (
                if hand == 0 { 1005 } else { 1004 },
                before.grip_value,
                now.grip_value,
            ),
        ] {
            if (before_value - now_value).abs() > 1e-4 {
                input.push((
                    InputEvent {
                        input_type: crate::enums::USER_INPUT_TYPE_GAMEPAD1,
                        state: 1,
                        key_code,
                        position: Vec3::new(0.0, 0.0, now_value),
                        delta: Vec3::new(0.0, 0.0, now_value - before_value),
                    },
                    key_code == trigger_key && now.pointer_on_gui,
                ));
            }
        }
    }

    pub fn take_vr_requests(&mut self) -> Vec<VrRequest> {
        self.vr.take_requests()
    }

    pub fn vr_world_scale_override(&self) -> Option<f32> {
        (!self.vr.automatic_scaling).then_some(self.vr.world_scale)
    }

    pub fn vr_gesture_targets(&self) -> Option<(Quat, [Option<Vec3>; 2])> {
        let vr = &self.vr;
        if !vr.enabled || !vr.avatar_gestures {
            return None;
        }
        let (_, head) = vr.to_world(vr.frame.head?);
        let hands =
            std::array::from_fn(|index| vr.frame.hands[index].grip.map(|grip| vr.to_world(grip).0));
        Some((head, hands))
    }

    pub(crate) fn notify_vr_changed(&mut self, names: &[&'static str]) {
        let Some(id) = self.data_model.get_service(crate::instance::ClassId::VR) else {
            return;
        };
        for name in names {
            self.instances_mut().notify_changed(id, (*name).to_owned());
        }
    }
}

fn vr_button_input(before: &VrFrameInput, now: &VrFrameInput) -> Vec<(InputEvent, bool)> {
    let before = before.gamepad_buttons();
    let now = now.gamepad_buttons();
    let keys: std::collections::BTreeSet<_> = before.keys().chain(now.keys()).copied().collect();
    let mut input = Vec::new();
    for key_code in keys {
        let was = before.get(&key_code);
        let is = now.get(&key_code);
        if was.is_some() == is.is_some() {
            continue;
        }
        let processed = is.or(was).is_some_and(|button| button.1);
        input.push((
            InputEvent {
                input_type: crate::enums::USER_INPUT_TYPE_GAMEPAD1,
                state: if is.is_some() { 0 } else { 2 },
                key_code,
                position: Vec3::new(0.0, 0.0, is.map_or(0.0, |button| button.0)),
                delta: Vec3::ZERO,
            },
            processed,
        ));
    }
    input
}
