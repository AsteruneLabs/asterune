use anyhow::{Context, Result};
use glam::{Vec2, Vec3};
use openxr::{Action, Binding, Haptic, Path, Posef, Vector2f};

use super::session::{XrPose, XrSession};

#[derive(Clone, Debug, Default)]
pub struct XrHandState {
    pub connected: bool,
    pub profile: XrProfile,
    pub grip: Option<XrPose>,
    pub aim: Option<XrPose>,
    pub velocity: Vec3,
    pub angular_velocity: Vec3,
    pub trigger: f32,
    pub trigger_click: bool,
    pub trigger_touch: bool,
    pub squeeze: f32,
    pub squeeze_click: bool,
    pub squeeze_force: f32,
    pub thumbstick: Vec2,
    pub thumbstick_click: bool,
    pub thumbstick_touch: bool,
    pub trackpad: Vec2,
    pub trackpad_click: bool,
    pub trackpad_touch: bool,
    pub trackpad_force: f32,
    pub primary: bool,
    pub primary_touch: bool,
    pub secondary: bool,
    pub secondary_touch: bool,
    pub menu: bool,
    pub thumbrest_touch: bool,
    pub joints: Option<Vec<(XrPose, f32)>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum XrProfile {
    #[default]
    None,
    ValveIndex,
    OculusTouch,
    ViveWand,
    WindowsMixedReality,
    HpReverbG2,
    ViveCosmos,
    ViveFocus3,
    Simple,
    Generic,
}

impl XrProfile {
    const PATHS: [(&'static str, Self); 9] = [
        (
            "/interaction_profiles/valve/index_controller",
            Self::ValveIndex,
        ),
        (
            "/interaction_profiles/oculus/touch_controller",
            Self::OculusTouch,
        ),
        ("/interaction_profiles/htc/vive_controller", Self::ViveWand),
        (
            "/interaction_profiles/microsoft/motion_controller",
            Self::WindowsMixedReality,
        ),
        (
            "/interaction_profiles/hp/mixed_reality_controller",
            Self::HpReverbG2,
        ),
        (
            "/interaction_profiles/htc/vive_cosmos_controller",
            Self::ViveCosmos,
        ),
        (
            "/interaction_profiles/htc/vive_focus3_controller",
            Self::ViveFocus3,
        ),
        ("/interaction_profiles/khr/simple_controller", Self::Simple),
        (
            "/interaction_profiles/khr/generic_controller",
            Self::Generic,
        ),
    ];

    fn from_path(path: &str) -> Self {
        Self::PATHS
            .iter()
            .find(|(candidate, _)| *candidate == path)
            .map_or(Self::Generic, |(_, profile)| *profile)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "",
            Self::ValveIndex => "ValveIndex",
            Self::OculusTouch => "OculusTouch",
            Self::ViveWand => "ViveWand",
            Self::WindowsMixedReality => "WindowsMixedReality",
            Self::HpReverbG2 => "HPReverbG2",
            Self::ViveCosmos => "ViveCosmos",
            Self::ViveFocus3 => "ViveFocus3",
            Self::Simple => "Simple",
            Self::Generic => "Generic",
        }
    }

    pub fn has_thumbstick(self) -> bool {
        !matches!(self, Self::ViveWand | Self::Simple | Self::None)
    }

    pub fn has_trackpad(self) -> bool {
        matches!(
            self,
            Self::ValveIndex | Self::ViveWand | Self::WindowsMixedReality
        )
    }
}

struct Actions {
    grip_pose: Action<Posef>,
    aim_pose: Action<Posef>,
    trigger: Action<f32>,
    trigger_click: Action<bool>,
    trigger_touch: Action<bool>,
    squeeze: Action<f32>,
    squeeze_click: Action<bool>,
    squeeze_force: Action<f32>,
    thumbstick: Action<Vector2f>,
    thumbstick_click: Action<bool>,
    thumbstick_touch: Action<bool>,
    trackpad: Action<Vector2f>,
    trackpad_click: Action<bool>,
    trackpad_touch: Action<bool>,
    trackpad_force: Action<f32>,
    primary: Action<bool>,
    primary_touch: Action<bool>,
    secondary: Action<bool>,
    secondary_touch: Action<bool>,
    menu: Action<bool>,
    thumbrest_touch: Action<bool>,
    haptic: Action<Haptic>,
}

pub struct XrInput {
    grip_spaces: [openxr::Space; 2],
    aim_spaces: [openxr::Space; 2],
    hand_trackers: Option<[openxr::HandTracker; 2]>,
    actions: Actions,
    set: openxr::ActionSet,
    hands: [Path; 2],
    profiles: [XrProfile; 2],
    profiles_dirty: bool,
}

type Suggest<'a> = (&'a str, &'a str);

impl XrInput {
    pub fn new(session: &XrSession) -> Result<Self> {
        let instance = &session.instance;
        let set = instance
            .create_action_set("gameplay", "Gameplay", 0)
            .context("could not create the VR action set")?;
        let left = instance.string_to_path("/user/hand/left")?;
        let right = instance.string_to_path("/user/hand/right")?;
        let hands = [left, right];
        macro_rules! action {
            ($name:literal, $label:literal) => {
                set.create_action($name, $label, &hands)
                    .with_context(|| format!("could not create the {} action", $name))?
            };
        }
        let actions = Actions {
            grip_pose: action!("grip_pose", "Hand pose"),
            aim_pose: action!("aim_pose", "Pointer pose"),
            trigger: action!("trigger", "Trigger"),
            trigger_click: action!("trigger_click", "Trigger press"),
            trigger_touch: action!("trigger_touch", "Trigger touch"),
            squeeze: action!("squeeze", "Grip"),
            squeeze_click: action!("squeeze_click", "Grip press"),
            squeeze_force: action!("squeeze_force", "Grip force"),
            thumbstick: action!("thumbstick", "Thumbstick"),
            thumbstick_click: action!("thumbstick_click", "Thumbstick press"),
            thumbstick_touch: action!("thumbstick_touch", "Thumbstick touch"),
            trackpad: action!("trackpad", "Trackpad"),
            trackpad_click: action!("trackpad_click", "Trackpad press"),
            trackpad_touch: action!("trackpad_touch", "Trackpad touch"),
            trackpad_force: action!("trackpad_force", "Trackpad force"),
            primary: action!("primary", "Primary button (A/X)"),
            primary_touch: action!("primary_touch", "Primary button touch"),
            secondary: action!("secondary", "Secondary button (B/Y)"),
            secondary_touch: action!("secondary_touch", "Secondary button touch"),
            menu: action!("menu", "Menu"),
            thumbrest_touch: action!("thumbrest_touch", "Thumb rest touch"),
            haptic: action!("haptic", "Vibration"),
        };
        for (profile, bindings) in suggested_bindings(session) {
            let path = instance.string_to_path(profile)?;
            let mut built = Vec::new();
            for (action, input) in &bindings {
                for hand in ["left", "right"] {
                    let full = format!("/user/hand/{hand}/{input}");
                    let Some(full) = hand_specific(profile, hand, &full) else {
                        continue;
                    };
                    let input_path = instance.string_to_path(&full)?;
                    built.push((*action, input_path));
                }
            }
            let bindings: Vec<Binding> = built
                .iter()
                .map(|(action, input)| actions.binding(action, *input))
                .collect();
            if let Err(error) = instance.suggest_interaction_profile_bindings(path, &bindings) {
                tracing::warn!("VR bindings for {profile} rejected: {error}");
            }
        }
        session
            .session()
            .attach_action_sets(&[&set])
            .context("could not attach the VR action set")?;
        let space = |action: &Action<Posef>, hand: Path| {
            action.create_space(session.session(), hand, Posef::IDENTITY)
        };
        let grip_spaces = [
            space(&actions.grip_pose, left)?,
            space(&actions.grip_pose, right)?,
        ];
        let aim_spaces = [
            space(&actions.aim_pose, left)?,
            space(&actions.aim_pose, right)?,
        ];
        let hand_trackers = if session.extensions.ext_hand_tracking {
            match (
                session.session().create_hand_tracker(openxr::Hand::LEFT),
                session.session().create_hand_tracker(openxr::Hand::RIGHT),
            ) {
                (Ok(left), Ok(right)) => Some([left, right]),
                (Err(error), _) | (_, Err(error)) => {
                    tracing::info!("VR hand tracking unavailable: {error}");
                    None
                }
            }
        } else {
            None
        };
        Ok(Self {
            grip_spaces,
            aim_spaces,
            hand_trackers,
            actions,
            set,
            hands,
            profiles: [XrProfile::None; 2],
            profiles_dirty: true,
        })
    }

    pub fn note_profiles_changed(&mut self) {
        self.profiles_dirty = true;
    }

    pub fn sync(&mut self, session: &XrSession, time: openxr::Time) -> Result<[XrHandState; 2]> {
        let xr = session.session();
        if session.state() != super::session::XrSessionState::Focused {
            self.profiles_dirty = true;
            return Ok(Default::default());
        }
        xr.sync_actions(&[openxr::ActiveActionSet::new(&self.set)])
            .context("xrSyncActions failed")?;
        if self.profiles_dirty {
            self.profiles_dirty = false;
            for (index, hand) in self.hands.iter().enumerate() {
                self.profiles[index] = xr
                    .current_interaction_profile(*hand)
                    .ok()
                    .filter(|path| *path != Path::NULL)
                    .and_then(|path| session.instance.path_to_string(path).ok())
                    .map_or(XrProfile::None, |name| XrProfile::from_path(&name));
                if self.profiles[index] != XrProfile::None {
                    tracing::info!(
                        "VR {} hand controller: {}",
                        if index == 0 { "left" } else { "right" },
                        self.profiles[index].name()
                    );
                }
            }
        }
        let mut hands: [XrHandState; 2] = Default::default();
        for (index, hand) in hands.iter_mut().enumerate() {
            let path = self.hands[index];
            let a = &self.actions;
            let float = |action: &Action<f32>| {
                action
                    .state(xr, path)
                    .ok()
                    .filter(|state| state.is_active)
                    .map_or(0.0, |state| state.current_state)
            };
            let boolean = |action: &Action<bool>| {
                action
                    .state(xr, path)
                    .ok()
                    .is_some_and(|state| state.is_active && state.current_state)
            };
            let vector = |action: &Action<Vector2f>| {
                action
                    .state(xr, path)
                    .ok()
                    .filter(|state| state.is_active)
                    .map_or(Vec2::ZERO, |state| {
                        Vec2::new(state.current_state.x, state.current_state.y)
                    })
            };
            hand.profile = self.profiles[index];
            hand.connected = a.grip_pose.is_active(xr, path).unwrap_or(false);
            if let Ok((location, velocity)) = self.grip_spaces[index].relate(session.space(), time)
                && location.location_flags.contains(
                    openxr::SpaceLocationFlags::ORIENTATION_VALID
                        | openxr::SpaceLocationFlags::POSITION_VALID,
                )
            {
                hand.grip = Some(XrPose::from_xr(location.pose));
                if velocity
                    .velocity_flags
                    .contains(openxr::SpaceVelocityFlags::LINEAR_VALID)
                {
                    let v = velocity.linear_velocity;
                    hand.velocity = Vec3::new(v.x, v.y, v.z);
                }
                if velocity
                    .velocity_flags
                    .contains(openxr::SpaceVelocityFlags::ANGULAR_VALID)
                {
                    let v = velocity.angular_velocity;
                    hand.angular_velocity = Vec3::new(v.x, v.y, v.z);
                }
            }
            if let Ok(location) = self.aim_spaces[index].locate(session.space(), time)
                && location.location_flags.contains(
                    openxr::SpaceLocationFlags::ORIENTATION_VALID
                        | openxr::SpaceLocationFlags::POSITION_VALID,
                )
            {
                hand.aim = Some(XrPose::from_xr(location.pose));
            }
            hand.trigger = float(&a.trigger).clamp(0.0, 1.0);
            hand.trigger_click = boolean(&a.trigger_click) || hand.trigger > 0.9;
            hand.trigger_touch = boolean(&a.trigger_touch) || hand.trigger > 0.05;
            hand.squeeze = float(&a.squeeze).clamp(0.0, 1.0);
            hand.squeeze_click = boolean(&a.squeeze_click) || hand.squeeze > 0.75;
            hand.squeeze_force = float(&a.squeeze_force).clamp(0.0, 1.0);
            hand.thumbstick = vector(&a.thumbstick);
            hand.thumbstick_click = boolean(&a.thumbstick_click);
            hand.thumbstick_touch =
                boolean(&a.thumbstick_touch) || hand.thumbstick.length_squared() > 0.01;
            hand.trackpad = vector(&a.trackpad);
            hand.trackpad_force = float(&a.trackpad_force).clamp(0.0, 1.0);
            hand.trackpad_click = boolean(&a.trackpad_click);
            hand.trackpad_touch = boolean(&a.trackpad_touch);
            hand.primary = boolean(&a.primary);
            hand.primary_touch = boolean(&a.primary_touch) || hand.primary;
            hand.secondary = boolean(&a.secondary);
            hand.secondary_touch = boolean(&a.secondary_touch) || hand.secondary;
            hand.menu = boolean(&a.menu);
            hand.thumbrest_touch = boolean(&a.thumbrest_touch);
            if let Some(trackers) = &self.hand_trackers
                && let Ok(Some(joints)) = session.space().locate_hand_joints(&trackers[index], time)
            {
                let valid = joints.iter().all(|joint| {
                    joint.location_flags.contains(
                        openxr::SpaceLocationFlags::POSITION_VALID
                            | openxr::SpaceLocationFlags::ORIENTATION_VALID,
                    )
                });
                if valid {
                    hand.connected = true;
                    hand.grip.get_or_insert(XrPose::from_xr(joints[0].pose));
                    hand.joints = Some(
                        joints
                            .iter()
                            .map(|joint| (XrPose::from_xr(joint.pose), joint.radius))
                            .collect(),
                    );
                }
            }
        }
        Ok(hands)
    }

    pub fn vibrate(
        &self,
        session: &XrSession,
        hand: usize,
        amplitude: f32,
        seconds: f32,
        frequency: f32,
    ) -> Result<()> {
        let duration = if seconds <= 0.0 {
            openxr::Duration::MIN_HAPTIC
        } else {
            openxr::Duration::from_nanos((f64::from(seconds) * 1e9) as i64)
        };
        let event = openxr::HapticVibration::new()
            .amplitude(amplitude.clamp(0.0, 1.0))
            .duration(duration)
            .frequency(frequency.max(0.0));
        self.actions
            .haptic
            .apply_feedback(session.session(), self.hands[hand.min(1)], &event)?;
        Ok(())
    }

    pub fn stop_vibration(&self, session: &XrSession, hand: usize) -> Result<()> {
        self.actions
            .haptic
            .stop_feedback(session.session(), self.hands[hand.min(1)])?;
        Ok(())
    }
}

impl Actions {
    fn binding(&self, name: &str, path: Path) -> Binding<'_> {
        match name {
            "grip_pose" => Binding::new(&self.grip_pose, path),
            "aim_pose" => Binding::new(&self.aim_pose, path),
            "trigger" => Binding::new(&self.trigger, path),
            "trigger_click" => Binding::new(&self.trigger_click, path),
            "trigger_touch" => Binding::new(&self.trigger_touch, path),
            "squeeze" => Binding::new(&self.squeeze, path),
            "squeeze_click" => Binding::new(&self.squeeze_click, path),
            "squeeze_force" => Binding::new(&self.squeeze_force, path),
            "thumbstick" => Binding::new(&self.thumbstick, path),
            "thumbstick_click" => Binding::new(&self.thumbstick_click, path),
            "thumbstick_touch" => Binding::new(&self.thumbstick_touch, path),
            "trackpad" => Binding::new(&self.trackpad, path),
            "trackpad_click" => Binding::new(&self.trackpad_click, path),
            "trackpad_touch" => Binding::new(&self.trackpad_touch, path),
            "trackpad_force" => Binding::new(&self.trackpad_force, path),
            "primary" => Binding::new(&self.primary, path),
            "primary_touch" => Binding::new(&self.primary_touch, path),
            "secondary" => Binding::new(&self.secondary, path),
            "secondary_touch" => Binding::new(&self.secondary_touch, path),
            "menu" => Binding::new(&self.menu, path),
            "thumbrest_touch" => Binding::new(&self.thumbrest_touch, path),
            "haptic" => Binding::new(&self.haptic, path),
            other => unreachable!("no action named {other}"),
        }
    }
}

fn hand_specific(profile: &str, hand: &str, path: &str) -> Option<String> {
    let lettered_left = [
        "/interaction_profiles/oculus/touch_controller",
        "/interaction_profiles/hp/mixed_reality_controller",
        "/interaction_profiles/htc/vive_cosmos_controller",
        "/interaction_profiles/htc/vive_focus3_controller",
    ]
    .contains(&profile);
    let mut path = path.to_owned();
    if lettered_left && hand == "left" {
        path = path
            .replace("/input/a/", "/input/x/")
            .replace("/input/b/", "/input/y/");
    }
    if lettered_left && hand == "right" && path.ends_with("/input/menu/click") {
        return None;
    }
    Some(path)
}

fn suggested_bindings(session: &XrSession) -> Vec<(&'static str, Vec<Suggest<'static>>)> {
    let poses: [Suggest; 3] = [
        ("grip_pose", "input/grip/pose"),
        ("aim_pose", "input/aim/pose"),
        ("haptic", "output/haptic"),
    ];
    let with_poses = |rest: &[Suggest<'static>]| {
        let mut all = poses.to_vec();
        all.extend_from_slice(rest);
        all
    };
    let mut profiles = vec![
        (
            "/interaction_profiles/valve/index_controller",
            with_poses(&[
                ("trigger", "input/trigger/value"),
                ("trigger_click", "input/trigger/click"),
                ("trigger_touch", "input/trigger/touch"),
                ("squeeze", "input/squeeze/value"),
                ("squeeze_click", "input/squeeze/value"),
                ("squeeze_force", "input/squeeze/force"),
                ("thumbstick", "input/thumbstick"),
                ("thumbstick_click", "input/thumbstick/click"),
                ("thumbstick_touch", "input/thumbstick/touch"),
                ("trackpad", "input/trackpad"),
                ("trackpad_click", "input/trackpad/force"),
                ("trackpad_touch", "input/trackpad/touch"),
                ("trackpad_force", "input/trackpad/force"),
                ("primary", "input/a/click"),
                ("primary_touch", "input/a/touch"),
                ("secondary", "input/b/click"),
                ("secondary_touch", "input/b/touch"),
            ]),
        ),
        (
            "/interaction_profiles/oculus/touch_controller",
            with_poses(&[
                ("trigger", "input/trigger/value"),
                ("trigger_click", "input/trigger/value"),
                ("trigger_touch", "input/trigger/touch"),
                ("squeeze", "input/squeeze/value"),
                ("squeeze_click", "input/squeeze/value"),
                ("thumbstick", "input/thumbstick"),
                ("thumbstick_click", "input/thumbstick/click"),
                ("thumbstick_touch", "input/thumbstick/touch"),
                ("primary", "input/a/click"),
                ("primary_touch", "input/a/touch"),
                ("secondary", "input/b/click"),
                ("secondary_touch", "input/b/touch"),
                ("menu", "input/menu/click"),
                ("thumbrest_touch", "input/thumbrest/touch"),
            ]),
        ),
        (
            "/interaction_profiles/htc/vive_controller",
            with_poses(&[
                ("trigger", "input/trigger/value"),
                ("trigger_click", "input/trigger/click"),
                ("squeeze", "input/squeeze/click"),
                ("squeeze_click", "input/squeeze/click"),
                ("trackpad", "input/trackpad"),
                ("trackpad_click", "input/trackpad/click"),
                ("trackpad_touch", "input/trackpad/touch"),
                ("menu", "input/menu/click"),
            ]),
        ),
        (
            "/interaction_profiles/microsoft/motion_controller",
            with_poses(&[
                ("trigger", "input/trigger/value"),
                ("trigger_click", "input/trigger/value"),
                ("squeeze", "input/squeeze/click"),
                ("squeeze_click", "input/squeeze/click"),
                ("thumbstick", "input/thumbstick"),
                ("thumbstick_click", "input/thumbstick/click"),
                ("trackpad", "input/trackpad"),
                ("trackpad_click", "input/trackpad/click"),
                ("trackpad_touch", "input/trackpad/touch"),
                ("menu", "input/menu/click"),
            ]),
        ),
        (
            "/interaction_profiles/khr/simple_controller",
            with_poses(&[
                ("trigger", "input/select/click"),
                ("trigger_click", "input/select/click"),
                ("menu", "input/menu/click"),
            ]),
        ),
    ];
    if session.extensions.ext_hp_mixed_reality_controller {
        profiles.push((
            "/interaction_profiles/hp/mixed_reality_controller",
            with_poses(&[
                ("trigger", "input/trigger/value"),
                ("trigger_click", "input/trigger/value"),
                ("squeeze", "input/squeeze/value"),
                ("squeeze_click", "input/squeeze/value"),
                ("thumbstick", "input/thumbstick"),
                ("thumbstick_click", "input/thumbstick/click"),
                ("primary", "input/a/click"),
                ("secondary", "input/b/click"),
                ("menu", "input/menu/click"),
            ]),
        ));
    }
    if session.extensions.htc_vive_cosmos_controller_interaction {
        profiles.push((
            "/interaction_profiles/htc/vive_cosmos_controller",
            with_poses(&[
                ("trigger", "input/trigger/value"),
                ("trigger_click", "input/trigger/click"),
                ("squeeze", "input/squeeze/click"),
                ("squeeze_click", "input/squeeze/click"),
                ("thumbstick", "input/thumbstick"),
                ("thumbstick_click", "input/thumbstick/click"),
                ("thumbstick_touch", "input/thumbstick/touch"),
                ("primary", "input/a/click"),
                ("secondary", "input/b/click"),
                ("menu", "input/menu/click"),
            ]),
        ));
    }
    if session.extensions.htc_vive_focus3_controller_interaction {
        profiles.push((
            "/interaction_profiles/htc/vive_focus3_controller",
            with_poses(&[
                ("trigger", "input/trigger/value"),
                ("trigger_click", "input/trigger/click"),
                ("trigger_touch", "input/trigger/touch"),
                ("squeeze", "input/squeeze/value"),
                ("squeeze_click", "input/squeeze/click"),
                ("thumbstick", "input/thumbstick"),
                ("thumbstick_click", "input/thumbstick/click"),
                ("thumbstick_touch", "input/thumbstick/touch"),
                ("primary", "input/a/click"),
                ("secondary", "input/b/click"),
                ("menu", "input/menu/click"),
                ("thumbrest_touch", "input/thumbrest/touch"),
            ]),
        ));
    }
    profiles
}

pub fn finger_curls(joints: &[(XrPose, f32)]) -> Option<[f32; 5]> {
    if joints.len() < 26 {
        return None;
    }
    let position = |index: usize| joints[index].0.position;
    const CHAINS: [(usize, usize, f32); 5] = [
        (2, 4, 1.6),
        (6, 5, 3.2),
        (11, 5, 3.4),
        (16, 5, 3.4),
        (21, 5, 3.3),
    ];
    let mut curls = [0.0; 5];
    for (finger, (start, count, full)) in CHAINS.iter().enumerate() {
        let mut bend = 0.0;
        for joint in *start + 1..*start + count - 1 {
            let before = (position(joint) - position(joint - 1)).normalize_or_zero();
            let after = (position(joint + 1) - position(joint)).normalize_or_zero();
            bend += before.dot(after).clamp(-1.0, 1.0).acos();
        }
        curls[finger] = (bend / full).clamp(0.0, 1.0);
    }
    Some(curls)
}
