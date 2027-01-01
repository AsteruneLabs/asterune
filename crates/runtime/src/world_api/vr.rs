use glam::{Quat, Vec3};

use super::{WorldEdit, WorldError, WorldRead, finite};
use crate::vr::{VrComfort, VrNavigation, VrRequest, VrState};

impl WorldRead<'_> {
    pub fn vr(&self) -> &VrState {
        self.world.vr()
    }
}

impl WorldEdit<'_> {
    pub fn vr(&self) -> &VrState {
        self.world.vr()
    }

    pub fn vr_turn(&mut self, radians: f32) {
        let vr = self.world.vr_mut();
        if vr.enabled && radians.is_finite() {
            vr.request(VrRequest::Turn { radians });
        }
    }

    pub fn vr_vibrate(&mut self, hand: usize, amplitude: f32, seconds: f32) {
        let vr = self.world.vr_mut();
        if vr.enabled && hand < 2 && amplitude.is_finite() && seconds.is_finite() {
            vr.request(VrRequest::Vibrate {
                hand,
                amplitude: amplitude.clamp(0.0, 1.0),
                seconds: seconds.clamp(0.0, 10.0),
                frequency: 0.0,
            });
        }
    }

    pub fn request_vr_navigation(&mut self, position: Vec3, rotation: Quat, part: usize) {
        if position.is_finite() && rotation.is_finite() {
            self.world.vr_mut().navigation.push(VrNavigation {
                position,
                rotation,
                part,
            });
        }
    }

    pub fn vr_recenter(&mut self) {
        let vr = self.world.vr_mut();
        if vr.enabled {
            vr.request(VrRequest::Recenter);
        }
    }

    pub fn vr_recenter_gui_panel(&mut self) {
        let vr = self.world.vr_mut();
        if vr.enabled {
            vr.request(VrRequest::RecenterGuiPanel);
        }
    }

    pub fn set_vr_comfort(&mut self, comfort: VrComfort) {
        let finite_or =
            |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        let now = self.world.vr().comfort;
        let comfort = VrComfort {
            locomotion: comfort.locomotion.min(1),
            turn_mode: comfort.turn_mode.min(2),
            snap_turn_degrees: finite_or(comfort.snap_turn_degrees, now.snap_turn_degrees)
                .clamp(1.0, 180.0),
            smooth_turn_degrees_per_second: finite_or(
                comfort.smooth_turn_degrees_per_second,
                now.smooth_turn_degrees_per_second,
            )
            .clamp(1.0, 720.0),
            vignette: finite_or(comfort.vignette, now.vignette).clamp(0.0, 1.0),
            dominant_hand: if comfort.dominant_hand == 1 { 1 } else { 2 },
            laser_pointer: comfort.laser_pointer.min(2),
            hand_color: comfort
                .hand_color
                .map(|channel| finite_or(channel, 0.8).clamp(0.0, 1.0)),
            movement_direction: comfort.movement_direction.min(1),
            ..comfort
        };
        self.world.vr_mut().comfort = comfort;
    }
}

use super::EngineEnum;

super::engine_enum::engine_enum! {
    UserTransform = "UserTransform", crate::enums::USER_TRANSFORMS {
        Head = 0,
        LeftHand = 1,
        RightHand = 2,
    }
}

super::engine_enum::engine_enum! {
    VrSessionState = "VRSessionState", crate::enums::VR_SESSION_STATES {
        Idle = 0,
        Ready = 1,
        Visible = 2,
        Focused = 3,
        Stopping = 4,
        Lost = 5,
    }
}

super::engine_enum::engine_enum! {
    ControllerButton = "VRButton", crate::enums::VR_BUTTONS {
        Trigger = 0,
        Grip = 1,
        Primary = 2,
        Secondary = 3,
        Thumbstick = 4,
        Trackpad = 5,
        Menu = 6,
        ThumbRest = 7,
    }
}

super::engine_enum::engine_enum! {
    VrTouchpad = "VRTouchpad", crate::enums::VR_TOUCHPADS {
        Left = 0,
        Right = 1,
    }
}

super::engine_enum::engine_enum! {
    VrTouchpadMode = "VRTouchpadMode", crate::enums::VR_TOUCHPAD_MODES {
        Touch = 0,
        VirtualThumbstick = 1,
        ABXY = 2,
    }
}

super::engine_enum::engine_enum! {
    VrScaling = "VRScaling", crate::enums::VR_SCALINGS {
        World = 0,
        Off = 1,
    }
}

super::engine_enum::engine_enum! {
    VrLocomotion = "VRLocomotion", crate::enums::VR_LOCOMOTIONS {
        Smooth = 0,
        Teleport = 1,
    }
}

super::engine_enum::engine_enum! {
    VrTurnMode = "VRTurnMode", crate::enums::VR_TURN_MODES {
        Snap = 0,
        Smooth = 1,
        Off = 2,
    }
}

super::engine_enum::engine_enum! {
    VrLaserPointerMode = "VRLaserPointerMode", crate::enums::VR_LASER_POINTER_MODES {
        Disabled = 0,
        Pointer = 1,
        DualPointer = 2,
    }
}

super::engine_enum::engine_enum! {
    VrMovementDirection = "VRMovementDirection", crate::enums::VR_MOVEMENT_DIRECTIONS {
        Head = 0,
        Hand = 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VrController(pub usize);

fn hand_of(part: UserTransform, operation: &'static str) -> Result<usize, WorldError> {
    match part {
        UserTransform::LeftHand => Ok(0),
        UserTransform::RightHand => Ok(1),
        UserTransform::Head => Err(WorldError::Refused {
            operation,
            reason: "expects a hand: Enum.UserTransform.LeftHand or RightHand".into(),
        }),
    }
}

fn user_transform(index: usize) -> UserTransform {
    UserTransform::from_value(index as u32).unwrap_or(UserTransform::Head)
}

fn transform((position, rotation): (Vec3, Quat)) -> super::Transform {
    super::Transform { position, rotation }
}

#[derive(Clone, Copy)]
pub struct VrRef<'w> {
    vr: &'w VrState,
}

impl<'w> VrRef<'w> {
    #[doc(hidden)]
    pub fn of(
        world: &'w crate::world::World,
        id: crate::instance::InstanceId,
    ) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == crate::instance::ClassId::VR => Ok(Self { vr: world.vr() }),
            _ => Err(super::component_view::wrong(world, id, "VR")),
        }
    }

    pub fn vr_enabled(&self) -> bool {
        self.vr.enabled
    }
    pub fn vr_device_name(&self) -> String {
        self.vr.device_name.clone()
    }
    pub fn session_state(&self) -> VrSessionState {
        VrSessionState::from_value(self.vr.frame.session_state).unwrap_or(VrSessionState::Idle)
    }
    pub fn user_present(&self) -> bool {
        self.vr.enabled && self.vr.frame.user_present
    }
    pub fn refresh_rate(&self) -> f32 {
        self.vr.frame.refresh_rate
    }
    pub fn play_area_size(&self) -> glam::Vec2 {
        self.vr.frame.play_area
    }
    pub fn eye_height(&self) -> f32 {
        self.vr.frame.eye_height
    }
    pub fn head_transform(&self) -> super::Transform {
        transform(self.vr.to_world(self.vr.frame.user_transform(0)))
    }
    pub fn head_velocity(&self) -> Vec3 {
        self.vr.direction_to_world(self.vr.frame.head_velocity)
    }
    pub fn head_angular_velocity(&self) -> Vec3 {
        self.vr
            .direction_to_world(self.vr.frame.head_angular_velocity)
    }
    pub fn origin_transform(&self) -> super::Transform {
        transform(self.vr.frame.origin)
    }
    pub fn gui_panel_transform(&self) -> super::Transform {
        transform(
            self.vr
                .frame
                .gui_panel
                .map_or((Vec3::ZERO, Quat::IDENTITY), |(pose, _)| pose),
        )
    }
    pub fn gui_panel_size(&self) -> glam::Vec2 {
        self.vr
            .frame
            .gui_panel
            .map_or(glam::Vec2::ZERO, |(_, size)| size)
    }
    pub fn left_hand(&self) -> VrController {
        VrController(0)
    }
    pub fn right_hand(&self) -> VrController {
        VrController(1)
    }
    pub fn gui_panel_visible(&self) -> bool {
        self.vr.gui_panel_visible
    }
    pub fn world_scale(&self) -> f32 {
        self.vr.frame.world_scale
    }
    pub fn automatic_scaling(&self) -> VrScaling {
        if self.vr.automatic_scaling {
            VrScaling::World
        } else {
            VrScaling::Off
        }
    }
    pub fn avatar_gestures(&self) -> bool {
        self.vr.avatar_gestures
    }
    pub fn third_person_follow_cam_enabled(&self) -> bool {
        self.vr.third_person_follow_cam_enabled
    }
    pub fn fade_out_view_on_collision(&self) -> bool {
        self.vr.fade_out_view_on_collision
    }
    pub fn seated(&self) -> bool {
        self.vr.comfort.seated
    }
    pub fn controller_models_visible(&self) -> bool {
        self.vr.comfort.controller_models
    }
    pub fn hand_color(&self) -> super::Color {
        super::Color::from_array(self.vr.comfort.hand_color)
    }
    pub fn snap_turn_angle(&self) -> f32 {
        self.vr.comfort.snap_turn_degrees
    }
    pub fn smooth_turn_speed(&self) -> f32 {
        self.vr.comfort.smooth_turn_degrees_per_second
    }
    pub fn comfort_vignette(&self) -> f32 {
        self.vr.comfort.vignette
    }
    pub fn locomotion_mode(&self) -> VrLocomotion {
        VrLocomotion::from_value(self.vr.comfort.locomotion).unwrap_or(VrLocomotion::Smooth)
    }
    pub fn turn_mode(&self) -> VrTurnMode {
        VrTurnMode::from_value(self.vr.comfort.turn_mode).unwrap_or(VrTurnMode::Snap)
    }
    pub fn laser_pointer(&self) -> VrLaserPointerMode {
        VrLaserPointerMode::from_value(self.vr.comfort.laser_pointer)
            .unwrap_or(VrLaserPointerMode::Disabled)
    }
    pub fn movement_direction(&self) -> VrMovementDirection {
        VrMovementDirection::from_value(self.vr.comfort.movement_direction)
            .unwrap_or(VrMovementDirection::Head)
    }
    pub fn dominant_hand(&self) -> UserTransform {
        user_transform(self.vr.comfort.dominant_hand as usize)
    }
}

pub struct VrMut<'w> {
    world: &'w mut crate::world::World,
    id: crate::instance::InstanceId,
}

impl<'w> VrMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut crate::world::World, id: crate::instance::InstanceId) -> Self {
        Self { world, id }
    }

    fn edit(
        &mut self,
        names: &[&'static str],
        edit: impl FnOnce(&mut VrState),
    ) -> Result<(), WorldError> {
        VrRef::of(self.world, self.id)?;
        edit(self.world.vr_mut());
        self.world.notify_vr_changed(names);
        Ok(())
    }

    fn request(&mut self, request: VrRequest) -> Result<(), WorldError> {
        VrRef::of(self.world, self.id)?;
        let vr = self.world.vr_mut();
        if vr.enabled {
            vr.request(request);
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "VR", family = "vr_service.state", read = VrRef)]
impl VrRef<'_> {
    /// Whether a headset is present.
    #[api(property = "VREnabled", read_only)]
    pub fn vr_enabled_property(&self) -> bool {
        self.vr_enabled()
    }

    /// The headset's name ("" without one).
    #[api(property = "VRDeviceName", read_only)]
    pub fn vr_device_name_property(&self) -> String {
        self.vr_device_name()
    }

    /// Whether a headset is present.
    #[api(property = "VRDeviceAvailable", read_only)]
    pub fn vr_device_available(&self) -> bool {
        self.vr_enabled()
    }

    /// Where the headset's session is.
    #[api(property = "SessionState", read_only, ty = "EnumItem")]
    pub fn session_state_property(&self) -> crate::world_api::VrSessionState {
        self.session_state()
    }

    /// Whether someone wears the headset.
    #[api(property = "UserPresent", read_only)]
    pub fn user_present_property(&self) -> bool {
        self.user_present()
    }

    /// The headset's refresh rate, in hertz.
    #[api(property = "RefreshRate", read_only)]
    pub fn refresh_rate_property(&self) -> f32 {
        self.refresh_rate()
    }

    /// The play area's floor, in world metres.
    #[api(property = "PlayAreaSize", read_only)]
    pub fn play_area_size_property(&self) -> glam::Vec2 {
        self.play_area_size()
    }

    /// The player's eye height, in metres.
    #[api(property = "EyeHeight", read_only)]
    pub fn eye_height_property(&self) -> f32 {
        self.eye_height()
    }

    /// The head in the world.
    #[api(property = "HeadTransform", read_only)]
    pub fn head_transform_property(&self) -> crate::world_api::Transform {
        self.head_transform()
    }

    /// How fast the head moves, in the world.
    #[api(property = "HeadVelocity", read_only)]
    pub fn head_velocity_property(&self) -> glam::Vec3 {
        self.head_velocity()
    }

    /// How fast the head turns, in the world.
    #[api(property = "HeadAngularVelocity", read_only)]
    pub fn head_angular_velocity_property(&self) -> glam::Vec3 {
        self.head_angular_velocity()
    }

    /// The room's origin in the world.
    #[api(property = "OriginTransform", read_only)]
    pub fn origin_transform_property(&self) -> crate::world_api::Transform {
        self.origin_transform()
    }

    /// The GUI panel's centre in the world.
    #[api(property = "GuiPanelTransform", read_only)]
    pub fn gui_panel_transform_property(&self) -> crate::world_api::Transform {
        self.gui_panel_transform()
    }

    /// The GUI panel's size, in world metres.
    #[api(property = "GuiPanelSize", read_only)]
    pub fn gui_panel_size_property(&self) -> glam::Vec2 {
        self.gui_panel_size()
    }

    /// The left hand's controller.
    #[api(property = "LeftHand", read_only, ty = "VRController")]
    pub fn left_hand_property(&self) -> crate::world_api::VrController {
        self.left_hand()
    }

    /// The right hand's controller.
    #[api(property = "RightHand", read_only, ty = "VRController")]
    pub fn right_hand_property(&self) -> crate::world_api::VrController {
        self.right_hand()
    }
}

#[asterune_macros::api(class = "VR", family = "vr_service.settings", read = VrRef)]
impl VrMut<'_> {
    /// Whether ScreenGuis show on the headset's GUI panel.
    #[api(property = "GuiPanelVisible", get = gui_panel_visible, changed)]
    pub fn set_gui_panel_visible(&mut self, visible: bool) -> Result<(), WorldError> {
        self.edit(&["GuiPanelVisible"], |vr| vr.gui_panel_visible = visible)
    }

    /// World metres per room metre (0.05 to 1000); setting it turns
    /// automatic scaling off.
    #[api(property = "WorldScale", get = world_scale, changed)]
    pub fn set_world_scale(&mut self, scale: f32) -> Result<(), WorldError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(WorldError::Invalid {
                property: "WorldScale",
                reason: "must be a positive number of world metres per room metre".into(),
            });
        }
        self.edit(&["AutomaticScaling", "WorldScale"], |vr| {
            vr.world_scale = scale.clamp(0.05, 1000.0);
            vr.automatic_scaling = false;
        })
    }

    /// Whether the room is fitted to the avatar.
    #[api(property = "AutomaticScaling", get = automatic_scaling, ty = "EnumItem", changed)]
    pub fn set_automatic_scaling(
        &mut self,
        scaling: crate::world_api::VrScaling,
    ) -> Result<(), WorldError> {
        self.edit(&["AutomaticScaling"], |vr| {
            vr.automatic_scaling = scaling == crate::world_api::VrScaling::World
        })
    }

    /// Whether others see the player's head and hands move.
    #[api(property = "AvatarGestures", get = avatar_gestures, changed)]
    pub fn set_avatar_gestures(&mut self, on: bool) -> Result<(), WorldError> {
        self.edit(&["AvatarGestures"], |vr| vr.avatar_gestures = on)
    }

    /// Whether the camera may follow from behind.
    #[api(property = "ThirdPersonFollowCamEnabled", get = third_person_follow_cam_enabled, changed)]
    pub fn set_third_person_follow_cam_enabled(&mut self, on: bool) -> Result<(), WorldError> {
        self.edit(&["ThirdPersonFollowCamEnabled"], |vr| {
            vr.third_person_follow_cam_enabled = on
        })
    }

    /// Whether the view fades when the head goes into a wall.
    #[api(property = "FadeOutViewOnCollision", get = fade_out_view_on_collision, changed)]
    pub fn set_fade_out_view_on_collision(&mut self, on: bool) -> Result<(), WorldError> {
        self.edit(&["FadeOutViewOnCollision"], |vr| {
            vr.fade_out_view_on_collision = on
        })
    }

    /// Whether the player sits.
    #[api(property = "Seated", get = seated, changed)]
    pub fn set_seated(&mut self, seated: bool) -> Result<(), WorldError> {
        self.edit(&["Seated"], |vr| vr.comfort.seated = seated)
    }

    /// Whether the player's hands are drawn.
    #[api(property = "ControllerModelsVisible", get = controller_models_visible, changed)]
    pub fn set_controller_models_visible(&mut self, visible: bool) -> Result<(), WorldError> {
        self.edit(&["ControllerModelsVisible"], |vr| {
            vr.comfort.controller_models = visible
        })
    }

    /// The hands' colour (each channel 0 to 1).
    #[api(property = "HandColor", get = hand_color, changed)]
    pub fn set_hand_color(&mut self, color: crate::world_api::Color) -> Result<(), WorldError> {
        let color = color.to_array();
        if !color.iter().all(|channel| channel.is_finite()) {
            return Err(WorldError::Invalid {
                property: "HandColor",
                reason: "must have finite channels".into(),
            });
        }
        self.edit(&["HandColor"], |vr| {
            vr.comfort.hand_color = color.map(|channel| channel.clamp(0.0, 1.0))
        })
    }

    /// Degrees a snap turn turns (1 to 180).
    #[api(property = "SnapTurnAngle", get = snap_turn_angle, changed)]
    pub fn set_snap_turn_angle(&mut self, degrees: f32) -> Result<(), WorldError> {
        let degrees = finite("SnapTurnAngle", degrees)?.clamp(1.0, 180.0);
        self.edit(&["SnapTurnAngle"], |vr| {
            vr.comfort.snap_turn_degrees = degrees
        })
    }

    /// Degrees a second a smooth turn turns (1 to 720).
    #[api(property = "SmoothTurnSpeed", get = smooth_turn_speed, changed)]
    pub fn set_smooth_turn_speed(&mut self, speed: f32) -> Result<(), WorldError> {
        let speed = finite("SmoothTurnSpeed", speed)?.clamp(1.0, 720.0);
        self.edit(&["SmoothTurnSpeed"], |vr| {
            vr.comfort.smooth_turn_degrees_per_second = speed
        })
    }

    /// How much the view narrows while moving artificially (0 to 1).
    #[api(property = "ComfortVignette", get = comfort_vignette, changed)]
    pub fn set_comfort_vignette(&mut self, vignette: f32) -> Result<(), WorldError> {
        let vignette = finite("ComfortVignette", vignette)?.clamp(0.0, 1.0);
        self.edit(&["ComfortVignette"], |vr| vr.comfort.vignette = vignette)
    }

    /// How the player moves.
    #[api(property = "LocomotionMode", get = locomotion_mode, ty = "EnumItem", changed)]
    pub fn set_locomotion_mode(
        &mut self,
        mode: crate::world_api::VrLocomotion,
    ) -> Result<(), WorldError> {
        self.edit(&["LocomotionMode"], |vr| {
            vr.comfort.locomotion = mode.value()
        })
    }

    /// How the player turns.
    #[api(property = "TurnMode", get = turn_mode, ty = "EnumItem", changed)]
    pub fn set_turn_mode(&mut self, mode: crate::world_api::VrTurnMode) -> Result<(), WorldError> {
        self.edit(&["TurnMode"], |vr| vr.comfort.turn_mode = mode.value())
    }

    /// Which hands point.
    #[api(property = "LaserPointer", get = laser_pointer, ty = "EnumItem", changed)]
    pub fn set_laser_pointer(
        &mut self,
        mode: crate::world_api::VrLaserPointerMode,
    ) -> Result<(), WorldError> {
        self.edit(&["LaserPointer"], |vr| {
            vr.comfort.laser_pointer = mode.value()
        })
    }

    /// Which way "forward" is for smooth movement.
    #[api(property = "MovementDirection", get = movement_direction, ty = "EnumItem", changed)]
    pub fn set_movement_direction(
        &mut self,
        direction: crate::world_api::VrMovementDirection,
    ) -> Result<(), WorldError> {
        self.edit(&["MovementDirection"], |vr| {
            vr.comfort.movement_direction = direction.value()
        })
    }

    /// The hand the player favours (a hand, not the head).
    #[api(property = "DominantHand", get = dominant_hand, ty = "EnumItem", changed)]
    pub fn set_dominant_hand(
        &mut self,
        hand: crate::world_api::UserTransform,
    ) -> Result<(), WorldError> {
        if hand == crate::world_api::UserTransform::Head {
            return Err(WorldError::Invalid {
                property: "DominantHand",
                reason: "is a hand: Enum.UserTransform.LeftHand or RightHand".into(),
            });
        }
        self.edit(&["DominantHand"], |vr| {
            vr.comfort.dominant_hand = hand.value()
        })
    }
}

#[asterune_macros::api(class = "VR", family = "vr_service.queries", read = VrRef)]
impl VrRef<'_> {
    /// Where `type` is relative to the origin (the origin while untracked).
    #[api(
        method = "GetUserTransform",
        args = "type",
        arg_types = "EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn get_user_transform(
        &self,
        part: crate::world_api::UserTransform,
    ) -> Result<crate::world_api::Transform, WorldError> {
        Ok(transform(
            self.vr.frame.user_transform(part.value() as usize),
        ))
    }

    /// Whether `type` is tracked now.
    #[api(
        method = "GetUserTransformEnabled",
        args = "type",
        arg_types = "EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn get_user_transform_enabled(
        &self,
        part: crate::world_api::UserTransform,
    ) -> Result<bool, WorldError> {
        Ok(self.vr.frame.pose(part.value() as usize).is_some())
    }

    /// Where `type` is in the world.
    #[api(
        method = "GetWorldTransform",
        args = "type",
        arg_types = "EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn get_world_transform(
        &self,
        part: crate::world_api::UserTransform,
    ) -> Result<crate::world_api::Transform, WorldError> {
        Ok(transform(self.vr.to_world(
            self.vr.frame.user_transform(part.value() as usize),
        )))
    }

    /// The refresh rates the headset can run at, in hertz.
    #[api(
        method = "GetRefreshRates",
        returns = "{ number }",
        parallel = "ReadParallel"
    )]
    pub fn get_refresh_rates(&self) -> Result<Vec<f32>, WorldError> {
        Ok(self.vr.frame.refresh_rates.clone())
    }

    /// What touchpad `pad` stands for.
    #[api(
        method = "GetTouchpadMode",
        args = "pad",
        arg_types = "EnumItem",
        returns = "EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn get_touchpad_mode(
        &self,
        pad: crate::world_api::VrTouchpad,
    ) -> Result<crate::world_api::VrTouchpadMode, WorldError> {
        Ok(crate::world_api::VrTouchpadMode::from_value(u32::from(
            self.vr.touchpad_modes[pad.value() as usize],
        ))
        .unwrap_or(crate::world_api::VrTouchpadMode::Touch))
    }
}

#[asterune_macros::api(class = "VR", family = "vr_service.actions", read = VrRef)]
impl VrMut<'_> {
    /// `hand`'s controller (a hand, not the head).
    #[api(
        method = "GetController",
        args = "hand",
        arg_types = "EnumItem",
        returns = "VRController",
        parallel = "SerialOnly"
    )]
    pub fn get_controller(
        &mut self,
        hand: crate::world_api::UserTransform,
    ) -> Result<crate::world_api::VrController, WorldError> {
        VrRef::of(self.world, self.id)?;
        Ok(crate::world_api::VrController(hand_of(
            hand,
            "GetController",
        )?))
    }

    /// A pulse on `hand`'s controller: `amplitude` 0 to 1 (0 stops it) for
    /// `duration` seconds (0.1 by default, at most 10) at `frequency` hertz
    /// (0, the default, is the controller's own).
    #[api(
        method = "Vibrate",
        args = "hand, amplitude, duration, frequency",
        arg_types = "EnumItem, number, number?, number?",
        parallel = "SerialOnly"
    )]
    pub fn vibrate(
        &mut self,
        hand: crate::world_api::UserTransform,
        amplitude: f32,
        duration: Option<f32>,
        frequency: Option<f32>,
    ) -> Result<(), WorldError> {
        let hand = hand_of(hand, "Vibrate")?;
        let refuse = |reason: &str| WorldError::Refused {
            operation: "Vibrate",
            reason: reason.into(),
        };
        if !amplitude.is_finite() {
            return Err(refuse("amplitude must be a number from 0 to 1"));
        }
        let seconds = duration.unwrap_or(0.1);
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(refuse("duration must be a number of seconds, 0 or more"));
        }
        let frequency = frequency.unwrap_or(0.0);
        if !frequency.is_finite() || frequency < 0.0 {
            return Err(refuse(
                "frequency must be a number of hertz, 0 or more (0 = the controller's own)",
            ));
        }
        let amplitude = amplitude.clamp(0.0, 1.0);
        self.request(if amplitude <= 0.0 {
            VrRequest::StopVibration { hand }
        } else {
            VrRequest::Vibrate {
                hand,
                amplitude,
                seconds: seconds.min(10.0),
                frequency,
            }
        })
    }

    /// Stops `hand`'s controller pulsing (both without one).
    #[api(
        method = "StopVibration",
        args = "hand",
        arg_types = "EnumItem?",
        parallel = "SerialOnly"
    )]
    pub fn stop_vibration(
        &mut self,
        hand: Option<crate::world_api::UserTransform>,
    ) -> Result<(), WorldError> {
        let hands = match hand {
            Some(hand) => vec![hand_of(hand, "StopVibration")?],
            None => vec![0, 1],
        };
        for hand in hands {
            self.request(VrRequest::StopVibration { hand })?;
        }
        Ok(())
    }

    /// Asks the headset to run at `hertz` (one of its rates).
    #[api(method = "RequestRefreshRate", args = "hertz", parallel = "SerialOnly")]
    pub fn request_refresh_rate(&mut self, hertz: f32) -> Result<(), WorldError> {
        VrRef::of(self.world, self.id)?;
        if !hertz.is_finite() || hertz <= 0.0 {
            return Err(WorldError::Refused {
                operation: "RequestRefreshRate",
                reason: "expects a positive, finite number of hertz".into(),
            });
        }
        let rates = &self.world.vr().frame.refresh_rates;
        if !rates.is_empty() && !rates.iter().any(|rate| (rate - hertz).abs() < 0.5) {
            return Err(WorldError::Refused {
                operation: "RequestRefreshRate",
                reason: format!(
                    "the headset runs at {}; {hertz} Hz is not one of them",
                    rates
                        .iter()
                        .map(|rate| format!("{rate:.0}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
        self.request(VrRequest::RefreshRate(hertz))
    }

    /// Turns the player about their head, `degrees` counter-clockwise from
    /// above.
    #[api(method = "Turn", args = "degrees", parallel = "SerialOnly")]
    pub fn turn(&mut self, degrees: f32) -> Result<(), WorldError> {
        if !degrees.is_finite() {
            return Err(WorldError::Refused {
                operation: "Turn",
                reason: "expects a number of degrees".into(),
            });
        }
        self.request(VrRequest::Turn {
            radians: degrees.to_radians(),
        })
    }

    /// Puts the GUI panel back in front of the player.
    #[api(method = "RecenterGuiPanel", parallel = "SerialOnly")]
    pub fn recenter_gui_panel(&mut self) -> Result<(), WorldError> {
        self.request(VrRequest::RecenterGuiPanel)
    }

    /// Makes touchpad `pad` stand for `mode` (`TouchpadModeChanged`).
    #[api(
        method = "SetTouchpadMode",
        args = "pad, mode",
        arg_types = "EnumItem, EnumItem",
        parallel = "SerialOnly"
    )]
    pub fn set_touchpad_mode(
        &mut self,
        pad: crate::world_api::VrTouchpad,
        mode: crate::world_api::VrTouchpadMode,
    ) -> Result<(), WorldError> {
        VrRef::of(self.world, self.id)?;
        let vr = self.world.vr_mut();
        vr.touchpad_modes[pad.value() as usize] = mode.value() as u8;
        vr.events.push(crate::vr::VrEvent::TouchpadModeChanged {
            pad: pad.value() as usize,
            mode: mode.value(),
        });
        Ok(())
    }

    /// Makes where the player stands and faces the room's middle
    /// (`Recentered`, while a headset is present).
    #[api(method = "RecenterUserHead", parallel = "SerialOnly")]
    pub fn recenter_user_head(&mut self) -> Result<(), WorldError> {
        VrRef::of(self.world, self.id)?;
        let vr = self.world.vr_mut();
        if vr.enabled {
            vr.request(VrRequest::Recenter);
            vr.events.push(crate::vr::VrEvent::Recentered);
        }
        Ok(())
    }

    /// Asks to move the player to `transform`, from `inputUserTransform`
    /// (`NavigationRequested`; the default VR controls teleport).
    #[api(
        method = "RequestNavigation",
        args = "transform, inputUserTransform",
        arg_types = "Transform, EnumItem",
        parallel = "SerialOnly"
    )]
    pub fn request_navigation(
        &mut self,
        transform: crate::world_api::Transform,
        input_user_transform: crate::world_api::UserTransform,
    ) -> Result<(), WorldError> {
        VrRef::of(self.world, self.id)?;
        self.world.vr_mut().navigation.push(VrNavigation {
            position: transform.position,
            rotation: transform.rotation,
            part: input_user_transform.value() as usize,
        });
        Ok(())
    }
}

#[asterune_macros::api(class = "VR", family = "vr_service.signals", read = VrRef)]
impl VrRef<'_> {
    /// A tracked part moved: which, and its user-space pose.
    #[api(
        event = "UserTransformChanged",
        args = "type, value",
        arg_types = "EnumItem, Transform"
    )]
    pub fn user_transform_changed(
        event: &crate::vr::VrEvent,
    ) -> Option<(crate::world_api::UserTransform, crate::world_api::Transform)> {
        match event {
            crate::vr::VrEvent::UserTransformChanged {
                part,
                transform: pose,
            } => Some((user_transform(*part), transform(*pose))),
            _ => None,
        }
    }

    /// A part started or stopped being tracked.
    #[api(
        event = "UserTransformEnabled",
        args = "type, enabled",
        arg_types = "EnumItem, boolean"
    )]
    pub fn user_transform_enabled(
        event: &crate::vr::VrEvent,
    ) -> Option<(crate::world_api::UserTransform, bool)> {
        match event {
            crate::vr::VrEvent::UserTransformEnabled { part, enabled } => {
                Some((user_transform(*part), *enabled))
            }
            _ => None,
        }
    }

    /// The player asked to go to `transform`, from `inputUserTransform`.
    #[api(
        event = "NavigationRequested",
        args = "transform, inputUserTransform",
        arg_types = "Transform, EnumItem"
    )]
    pub fn navigation_requested(
        event: &crate::vr::VrNavigation,
    ) -> Option<(crate::world_api::Transform, crate::world_api::UserTransform)> {
        Some((
            transform((event.position, event.rotation)),
            user_transform(event.part),
        ))
    }

    /// A touchpad came to stand for something else.
    #[api(
        event = "TouchpadModeChanged",
        args = "pad, mode",
        arg_types = "EnumItem, EnumItem"
    )]
    pub fn touchpad_mode_changed(
        event: &crate::vr::VrEvent,
    ) -> Option<(
        crate::world_api::VrTouchpad,
        crate::world_api::VrTouchpadMode,
    )> {
        match event {
            crate::vr::VrEvent::TouchpadModeChanged { pad, mode } => Some((
                crate::world_api::VrTouchpad::from_value(*pad as u32)?,
                crate::world_api::VrTouchpadMode::from_value(*mode)?,
            )),
            _ => None,
        }
    }

    /// The headset's session moved on.
    #[api(event = "SessionStateChanged", args = "state", arg_types = "EnumItem")]
    pub fn session_state_changed(
        event: &crate::vr::VrEvent,
    ) -> Option<(crate::world_api::VrSessionState,)> {
        match event {
            crate::vr::VrEvent::SessionStateChanged { state } => {
                Some((crate::world_api::VrSessionState::from_value(*state)?,))
            }
            _ => None,
        }
    }

    /// Someone put the headset on or took it off.
    #[api(event = "UserPresenceChanged", args = "present")]
    pub fn user_presence_changed(event: &crate::vr::VrEvent) -> Option<(bool,)> {
        match event {
            crate::vr::VrEvent::UserPresenceChanged { present } => Some((*present,)),
            _ => None,
        }
    }

    /// A controller button went down: whose, and which.
    #[api(
        event = "ButtonDown",
        args = "hand, button",
        arg_types = "EnumItem, EnumItem"
    )]
    pub fn button_down(
        event: &crate::vr::VrEvent,
    ) -> Option<(
        crate::world_api::UserTransform,
        crate::world_api::ControllerButton,
    )> {
        match event {
            crate::vr::VrEvent::ButtonDown { hand, button } => Some((
                user_transform(hand + 1),
                crate::world_api::ControllerButton::from_value(*button)?,
            )),
            _ => None,
        }
    }

    /// A controller button came up: whose, and which.
    #[api(
        event = "ButtonUp",
        args = "hand, button",
        arg_types = "EnumItem, EnumItem"
    )]
    pub fn button_up(
        event: &crate::vr::VrEvent,
    ) -> Option<(
        crate::world_api::UserTransform,
        crate::world_api::ControllerButton,
    )> {
        match event {
            crate::vr::VrEvent::ButtonUp { hand, button } => Some((
                user_transform(hand + 1),
                crate::world_api::ControllerButton::from_value(*button)?,
            )),
            _ => None,
        }
    }

    /// A controller was bound to a hand: which, and its kind.
    #[api(
        event = "ControllerConnected",
        args = "hand, profile",
        arg_types = "EnumItem, string"
    )]
    pub fn controller_connected(
        event: &crate::vr::VrEvent,
    ) -> Option<(crate::world_api::UserTransform, String)> {
        match event {
            crate::vr::VrEvent::ControllerConnected { hand, profile } => {
                Some((user_transform(hand + 1), profile.clone()))
            }
            _ => None,
        }
    }

    /// A hand's controller went away.
    #[api(
        event = "ControllerDisconnected",
        args = "hand",
        arg_types = "EnumItem"
    )]
    pub fn controller_disconnected(
        event: &crate::vr::VrEvent,
    ) -> Option<(crate::world_api::UserTransform,)> {
        match event {
            crate::vr::VrEvent::ControllerDisconnected { hand } => {
                Some((user_transform(hand + 1),))
            }
            _ => None,
        }
    }

    /// The player's place was made the room's middle.
    #[api(event = "Recentered")]
    pub fn recentered(event: &crate::vr::VrEvent) -> Option<()> {
        matches!(event, crate::vr::VrEvent::Recentered).then_some(())
    }
}

fn vr_service_id(world: &crate::world::World) -> Result<crate::instance::InstanceId, WorldError> {
    world
        .data_model
        .get_service(crate::instance::ClassId::VR)
        .ok_or(WorldError::Refused {
            operation: "VR",
            reason: "this place has no VR".into(),
        })
}

impl WorldRead<'_> {
    pub fn vr_events_since(&self, cursor: u64) -> (Vec<crate::vr::VrEvent>, u64) {
        let log = &self.world.vr().events;
        (log.since(cursor).cloned().collect(), log.end())
    }

    pub fn vr_service(&self) -> Result<VrRef<'_>, WorldError> {
        let id = vr_service_id(self.world)?;
        VrRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn vr_service_mut(&mut self) -> Result<VrMut<'_>, WorldError> {
        let id = vr_service_id(self.world)?;
        VrRef::of(self.world, id)?;
        Ok(VrMut::unchecked(self.world, id))
    }
}
