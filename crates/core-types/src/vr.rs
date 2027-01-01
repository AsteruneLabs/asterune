use glam::{Quat, Vec2, Vec3};

use crate::event_log::EventLog;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VrNavigation {
    pub position: Vec3,
    pub rotation: Quat,
    pub part: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VrButton {
    Trigger = 0,
    Grip = 1,
    Primary = 2,
    Secondary = 3,
    Thumbstick = 4,
    Trackpad = 5,
    Menu = 6,
    ThumbRest = 7,
}

impl VrButton {
    pub const ALL: [Self; 8] = [
        Self::Trigger,
        Self::Grip,
        Self::Primary,
        Self::Secondary,
        Self::Thumbstick,
        Self::Trackpad,
        Self::Menu,
        Self::ThumbRest,
    ];

    pub fn bit(self) -> u16 {
        1 << self as u16
    }

    pub fn from_value(value: u32) -> Option<Self> {
        Self::ALL.get(value as usize).copied()
    }

    fn key_code(self, hand: usize, has_thumbstick: bool) -> Option<u32> {
        let left = hand == 0;
        Some(match self {
            Self::Trigger => {
                if left {
                    1007
                } else {
                    1006
                }
            }
            Self::Grip => {
                if left {
                    1005
                } else {
                    1004
                }
            }
            Self::Primary => {
                if left {
                    1000
                } else {
                    1002
                }
            }
            Self::Secondary => {
                if left {
                    1001
                } else {
                    1003
                }
            }
            Self::Thumbstick => {
                if left {
                    1009
                } else {
                    1008
                }
            }
            Self::Trackpad if !has_thumbstick => {
                if left {
                    1009
                } else {
                    1008
                }
            }
            Self::Menu => 1010,
            _ => return None,
        })
    }
}

pub const FINGER_COUNT: usize = 5;
pub const HAND_JOINT_COUNT: usize = 26;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VrJoint {
    pub position: Vec3,
    pub rotation: Quat,
    pub radius: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VrHandInput {
    pub connected: bool,
    pub profile: String,
    pub grip: Option<(Vec3, Quat)>,
    pub aim: Option<(Vec3, Quat)>,
    pub velocity: Vec3,
    pub angular_velocity: Vec3,
    pub trigger: f32,
    pub grip_value: f32,
    pub grip_force: f32,
    pub thumbstick: Vec2,
    pub trackpad: Vec2,
    pub trackpad_force: f32,
    pub pressed: u16,
    pub touched: u16,
    pub has_thumbstick: bool,
    pub has_trackpad: bool,
    pub fingers: Option<[f32; FINGER_COUNT]>,
    pub joints: Option<Vec<VrJoint>>,
    pub pointer_on_gui: bool,
    pub pointer_distance: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VrFrameInput {
    pub head: Option<(Vec3, Quat)>,
    pub head_velocity: Vec3,
    pub head_angular_velocity: Vec3,
    pub hands: [VrHandInput; 2],
    pub origin: (Vec3, Quat),
    pub world_scale: f32,
    pub session_state: u32,
    pub user_present: bool,
    pub refresh_rate: f32,
    pub refresh_rates: Vec<f32>,
    pub play_area: Vec2,
    pub eye_height: f32,
    pub gui_panel: Option<((Vec3, Quat), Vec2)>,
}

impl VrFrameInput {
    pub fn pose(&self, index: usize) -> Option<(Vec3, Quat)> {
        match index {
            0 => self.head,
            1 | 2 => self.hands[index - 1].grip,
            _ => None,
        }
    }

    pub fn user_transform(&self, index: usize) -> (Vec3, Quat) {
        self.pose(index).unwrap_or((Vec3::ZERO, Quat::IDENTITY))
    }

    pub fn gamepad_buttons(&self) -> std::collections::BTreeMap<u32, (f32, bool)> {
        let mut keys = std::collections::BTreeMap::new();
        for (index, hand) in self.hands.iter().enumerate() {
            for button in VrButton::ALL {
                if hand.pressed & button.bit() == 0 {
                    continue;
                }
                let Some(key) = button.key_code(index, hand.has_thumbstick) else {
                    continue;
                };
                let value = match button {
                    VrButton::Trigger => hand.trigger,
                    VrButton::Grip => hand.grip_value,
                    _ => 1.0,
                };
                let processed = button == VrButton::Trigger && hand.pointer_on_gui;
                let entry = keys.entry(key).or_insert((0.0_f32, false));
                entry.0 = entry.0.max(value);
                entry.1 |= processed;
            }
        }
        keys
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VrRequest {
    Vibrate {
        hand: usize,
        amplitude: f32,
        seconds: f32,
        frequency: f32,
    },
    StopVibration {
        hand: usize,
    },
    Recenter,
    Turn {
        radians: f32,
    },
    RefreshRate(f32),
    RecenterGuiPanel,
}

pub const DEFAULT_HAND_COLOR: [f32; 3] = [0.80, 0.82, 0.88];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VrComfort {
    pub locomotion: u32,
    pub turn_mode: u32,
    pub snap_turn_degrees: f32,
    pub smooth_turn_degrees_per_second: f32,
    pub vignette: f32,
    pub seated: bool,
    pub dominant_hand: u32,
    pub laser_pointer: u32,
    pub controller_models: bool,
    pub hand_color: [f32; 3],
    pub movement_direction: u32,
}

impl Default for VrComfort {
    fn default() -> Self {
        Self {
            locomotion: 0,
            turn_mode: 0,
            snap_turn_degrees: 30.0,
            smooth_turn_degrees_per_second: 120.0,
            vignette: 0.5,
            seated: false,
            dominant_hand: 2,
            laser_pointer: 1,
            controller_models: true,
            hand_color: DEFAULT_HAND_COLOR,
            movement_direction: 0,
        }
    }
}

pub struct VrState {
    pub enabled: bool,
    pub device_name: String,
    pub touchpad_modes: [u8; 2],
    pub avatar_gestures: bool,
    pub third_person_follow_cam_enabled: bool,
    pub fade_out_view_on_collision: bool,
    pub frame: VrFrameInput,
    pub automatic_scaling: bool,
    pub world_scale: f32,
    pub comfort: VrComfort,
    pub gui_panel_visible: bool,
    requests: Vec<VrRequest>,
    pub navigation: EventLog<VrNavigation>,
    pub events: EventLog<VrEvent>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VrEvent {
    UserTransformChanged {
        part: usize,
        transform: (Vec3, Quat),
    },
    UserTransformEnabled {
        part: usize,
        enabled: bool,
    },
    SessionStateChanged {
        state: u32,
    },
    UserPresenceChanged {
        present: bool,
    },
    ButtonDown {
        hand: usize,
        button: u32,
    },
    ButtonUp {
        hand: usize,
        button: u32,
    },
    ControllerConnected {
        hand: usize,
        profile: String,
    },
    ControllerDisconnected {
        hand: usize,
    },
    HandTracking {
        hand: usize,
        tracked: bool,
    },
    TouchpadModeChanged {
        pad: usize,
        mode: u32,
    },
    Recentered,
}

impl Default for VrState {
    fn default() -> Self {
        Self {
            enabled: false,
            device_name: String::new(),
            touchpad_modes: [1, 0],
            avatar_gestures: true,
            third_person_follow_cam_enabled: true,
            fade_out_view_on_collision: true,
            frame: VrFrameInput {
                world_scale: 1.0 / 0.28,
                ..VrFrameInput::default()
            },
            automatic_scaling: true,
            world_scale: 1.0 / 0.28,
            comfort: VrComfort::default(),
            gui_panel_visible: true,
            requests: Vec::new(),
            navigation: EventLog::default(),
            events: EventLog::default(),
        }
    }
}

impl VrState {
    pub fn request(&mut self, request: VrRequest) {
        self.requests.push(request);
    }

    pub fn clear_requests(&mut self) {
        self.requests.clear();
    }

    pub fn take_requests(&mut self) -> Vec<VrRequest> {
        std::mem::take(&mut self.requests)
    }

    pub fn to_world(&self, (position, rotation): (Vec3, Quat)) -> (Vec3, Quat) {
        let (origin, turn) = self.frame.origin;
        (origin + turn * position, (turn * rotation).normalize())
    }

    pub fn direction_to_world(&self, direction: Vec3) -> Vec3 {
        self.frame.origin.1 * direction
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VrPart {
    Head,
    LeftHand,
    RightHand,
}

impl VrPart {
    pub fn index(self) -> usize {
        match self {
            Self::Head => 0,
            Self::LeftHand => 1,
            Self::RightHand => 2,
        }
    }
}

pub fn estimated_fingers(input: &VrHandInput) -> [f32; FINGER_COUNT] {
    let touched = |button: VrButton| input.touched & button.bit() != 0;
    let thumb_buttons = [
        VrButton::Primary,
        VrButton::Secondary,
        VrButton::Thumbstick,
        VrButton::Trackpad,
        VrButton::ThumbRest,
    ];
    let thumb = if thumb_buttons.iter().any(|button| touched(*button)) {
        0.75
    } else {
        0.15
    };
    let index = if touched(VrButton::Trigger) {
        (0.4 + input.trigger * 0.6).min(1.0)
    } else {
        input.trigger
    };
    let grip = input.grip_value;
    [thumb, index, grip, grip, grip]
}
