use glam::Vec3;

use super::component_view::component_view;
use super::finite;
use super::{EngineEnum, Handle, WorldError};
use crate::instance::{InstanceId, MovementComponent};
use crate::world::CharacterStateType;
use crate::world::motor::Mover;

super::engine_enum::engine_enum! {
    CharacterCollisionType = "CharacterCollisionType", crate::enums::CHARACTER_COLLISION_TYPES {
        OuterBox = 0,
        InnerBox = 1,
    }
}

component_view!(
    ControllerRef,
    ControllerMut,
    MovementComponent,
    "Movement",
    movement,
    movement_mut
);

struct Motion {
    velocity: Vec3,
    move_direction: Vec3,
    grounded: bool,
    state: CharacterStateType,
}

impl ControllerRef<'_> {
    fn motion(&self) -> Option<Motion> {
        self.world.controller_motion(self.id).map(|motor| Motion {
            velocity: motor.velocity,
            move_direction: motor.move_direction,
            grounded: motor.grounded,
            state: motor.state,
        })
    }

    fn handle<C: super::Class>(&self, id: Option<InstanceId>) -> Option<Handle<C>> {
        id.map(|id| Handle::new(self.world.scene_id(), id))
    }

    pub fn root(&self) -> Option<Handle<super::Object>> {
        self.handle(self.world.controller_root(self.id))
    }
    pub fn hitbox_size(&self) -> Vec3 {
        self.component.tuning.hitbox
    }
    pub fn up_direction(&self) -> Vec3 {
        Vec3::from_array(self.component.up_direction)
    }
    pub fn collision_type(&self) -> CharacterCollisionType {
        CharacterCollisionType::from_value(u32::from(self.component.tuning.collision_type))
            .unwrap_or(CharacterCollisionType::OuterBox)
    }
    pub fn jump(&self) -> bool {
        self.component.input.jump
    }
    pub fn face_camera(&self) -> bool {
        self.component.input.face_camera
    }
    pub fn intent(&self) -> MovementIntent {
        let input = self.component.input;
        MovementIntent {
            direction: input.direction,
            jump: input.jump,
            relative: input.camera_relative,
        }
    }
    pub fn velocity(&self) -> Vec3 {
        self.motion()
            .map(|motion| motion.velocity)
            .unwrap_or_default()
    }
    pub fn move_direction(&self) -> Vec3 {
        self.motion()
            .map(|motion| motion.move_direction)
            .unwrap_or_default()
    }
    pub fn grounded(&self) -> bool {
        self.motion().is_some_and(|motion| motion.grounded)
    }
    pub fn state(&self) -> CharacterStateType {
        self.motion()
            .map_or(CharacterStateType::Freefall, |motion| motion.state)
    }
}

impl ControllerMut<'_> {
    fn edit(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut MovementComponent),
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(controller) = self
            .world
            .instances_mut()
            .component_mut::<MovementComponent>(id)
        else {
            return Err(super::component_view::wrong(self.world, id, "Movement"));
        };
        let before = controller.clone();
        change(controller);
        controller.tuning = controller.tuning.sanitized();
        if *controller != before {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }

    fn push(&mut self, delta: Vec3) {
        self.world.push_controller(self.id, delta);
    }
}

macro_rules! tuning {
    (
        numbers { $( $name:literal $doc:literal $get:ident / $set:ident :
            |$c:ident| $read:expr, |$w:ident, $x:ident| $write:expr; )* }
        flags { $( $flag:literal $flag_doc:literal $flag_get:ident / $flag_set:ident:
            |$fc:ident| $flag_read:expr, |$fw:ident, $fx:ident| $flag_write:expr; )* }
    ) => {
        impl ControllerRef<'_> {
            $(
                #[doc = $doc]
                pub fn $get(&self) -> f32 {
                    let $c = self.component;
                    $read
                }
            )*
            $(
                #[doc = $flag_doc]
                pub fn $flag_get(&self) -> bool {
                    let $fc = self.component;
                    $flag_read
                }
            )*
        }

        #[asterune_macros::api(class = "Movement", family = "movement.tuning", read = ControllerRef)]
        impl ControllerMut<'_> {
            $(
                #[doc = $flag_doc]
                #[api(
                    property = $flag, get = $flag_get, replicate, changed,
                    reflect = property($flag, Variant::Bool({
                        let $fc = &crate::instance::MovementComponent::default();
                        $flag_read
                    }))
                    .in_category(PropertyCategory::Behavior)
                )]
                pub fn $flag_set(&mut self, value: bool) -> Result<(), WorldError> {
                    self.edit($flag, |$fw| {
                        let $fx = value;
                        $flag_write;
                    })
                }
            )*
            $(
                #[doc = $doc]
                #[api(
                    property = $name, get = $get, replicate, changed,
                    reflect = property($name, Variant::Float(f64::from({
                        let $c = &crate::instance::MovementComponent::default();
                        $read
                    })))
                    .in_category(PropertyCategory::Behavior)
                )]
                pub fn $set(&mut self, value: f32) -> Result<(), WorldError> {
                    let value = finite($name, value)?;
                    self.edit($name, |$w| {
                        let $x = value;
                        $write;
                    })
                }
            )*
        }
    };
}

tuning! {
    numbers {
        "HipHeight" "How far its body is held above the ground, in metres." hip_height / set_hip_height:
            |c| c.tuning.hip_height, |c, x| c.tuning.hip_height = x;
        "TurnSpeed" "How fast it turns to face its way, in radians a second." turn_speed / set_turn_speed:
            |c| c.tuning.turn_speed, |c, x| c.tuning.turn_speed = x;
        "Mass" "Its mass in kilograms, against which its pushes are shared (0: from its size)." mass / set_mass:
            |c| c.tuning.mass, |c, x| c.tuning.mass = x.max(0.0);
        "PushStrength" "A multiple of the push it gives what it walks into (0: none)." push_strength / set_push_strength:
            |c| c.tuning.push_strength, |c, x| c.tuning.push_strength = x.max(0.0);
    }
    flags {
        "Enabled" "Whether it moves its character." enabled / set_enabled:
            |c| c.enabled, |c, x| c.enabled = x;
        "AutoRotate" "Whether it turns its character to face the way it moves." auto_rotate / set_auto_rotate:
            |c| c.auto_rotate, |c, x| c.auto_rotate = x;
    }
}

#[asterune_macros::api(class = "Movement", family = "movement.body", read = ControllerRef)]
impl ControllerMut<'_> {
    /// Part to move. Defaults to the model's PrimaryPart, then RootPart, then the containing part.
    #[api(
        property = "Root", get = root, replicate, changed,
        reflect = property("Root", Variant::Instance(None))
    )]
    pub fn set_root_part(
        &mut self,
        part: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let part = part
            .map(|part| super::handle::resolve(self.world, part))
            .transpose()?;
        self.edit("Root", |controller| controller.root = part)
    }

    /// Collision box dimensions in metres.
    #[api(
        property = "HitboxSize", get = hitbox_size, replicate, changed,
        reflect = property("HitboxSize", Variant::Vector3(crate::instance::MovementComponent::default().tuning.hitbox.to_array()))
    )]
    pub fn set_hitbox_size(&mut self, size: glam::Vec3) -> Result<(), WorldError> {
        let size = finite("HitboxSize", size)?;
        self.edit("HitboxSize", |controller| controller.tuning.hitbox = size)
    }

    /// Normalized up direction. A zero vector uses the direction opposite gravity.
    #[api(
        property = "UpDirection", get = up_direction, replicate, changed,
        reflect = property("UpDirection", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_up_direction(&mut self, up: glam::Vec3) -> Result<(), WorldError> {
        let up = if up.is_finite() {
            up.normalize_or_zero()
        } else {
            Vec3::ZERO
        };
        self.edit("UpDirection", |controller| {
            controller.up_direction = up.to_array();
        })
    }

    /// Collision mode for the character body.
    #[api(
        property = "CollisionType", get = collision_type, ty = "Enum.CharacterCollisionType", replicate, changed,
        reflect = property("CollisionType", Variant::Enum(EnumValue { enum_name: "CharacterCollisionType", value: 0 }))
    )]
    pub fn set_collision_type(
        &mut self,
        collision: crate::world_api::CharacterCollisionType,
    ) -> Result<(), WorldError> {
        self.edit("CollisionType", |controller| {
            controller.tuning.collision_type = collision.value() as u8;
        })
    }
}

#[asterune_macros::api(class = "Movement", family = "movement.drive", read = ControllerRef)]
impl ControllerMut<'_> {
    /// Requests a jump.
    #[api(
        property = "Jump", get = jump, changed,
        reflect = property("Jump", Variant::Bool(false)).read_only()
    )]
    pub fn set_jump(&mut self, jump: bool) -> Result<(), WorldError> {
        self.edit("Jump", |controller| controller.input.jump = jump)
    }

    /// Faces the camera direction while strafing or moving backwards. The character package
    /// enables this in first person.
    #[api(
        property = "FaceCamera", get = face_camera, changed,
        reflect = property("FaceCamera", Variant::Bool(false)).read_only()
    )]
    pub fn set_face_camera(&mut self, face: bool) -> Result<(), WorldError> {
        self.edit("FaceCamera", |controller| {
            controller.input.face_camera = face
        })
    }

    /// Movement request from player input, AI or navigation. `Move` has a maximum length of 1.
    /// Swimming and flying use its vertical component, while walking ignores it.
    #[api(property = "Intent", get = intent, ty = "MovementIntent", changed)]
    pub fn set_intent(
        &mut self,
        intent: crate::world_api::MovementIntent,
    ) -> Result<(), WorldError> {
        let direction = finite("Move", intent.direction)?.clamp_length_max(1.0);
        self.world.end_movement_goal(self.id, false, "Intent");
        self.edit("Intent", |controller| {
            controller.input.direction = direction;
            controller.input.jump = intent.jump;
            controller.input.camera_relative = intent.relative;
        })
    }

    /// Velocity in metres per second. The simulating peer applies the difference as an impulse.
    #[api(
        property = "Velocity", get = velocity, changed,
        reflect = property("Velocity", Variant::Vector3([0.0; 3])).read_only()
    )]
    pub fn set_velocity(&mut self, velocity: glam::Vec3) -> Result<(), WorldError> {
        let velocity = finite("Velocity", velocity)?;
        let current = ControllerRef::of(self.world, self.id)?.velocity();
        self.push(velocity - current);
        Ok(())
    }

    /// Moves along the horizontal component of `direction`, capped at unit length. Set `relative`
    /// for camera-relative movement.
    #[api(
        method = "Move", args = "direction, relativeToCamera", returns = "", parallel = "SerialOnly",
        reflect = method("Move")
    )]
    pub fn move_along(
        &mut self,
        direction: glam::Vec3,
        relative: Option<bool>,
    ) -> Result<(), WorldError> {
        let direction = finite("direction", direction)?;
        let direction = Vec3::new(direction.x, 0.0, direction.z).clamp_length_max(1.0);
        self.world.end_movement_goal(self.id, false, "Intent");
        self.edit("MoveDirection", |controller| {
            controller.input.direction = direction;
            controller.input.camera_relative = relative.unwrap_or(false);
        })
    }

    /// Immediately sets the character's position and orientation to `transform`.
    #[api(
        method = "Teleport", args = "transform", returns = "", parallel = "SerialOnly",
        reflect = method("Teleport")
    )]
    pub fn teleport(&mut self, transform: crate::world_api::Transform) -> Result<(), WorldError> {
        if !transform.position.is_finite() {
            return Err(WorldError::Invalid {
                property: "transform",
                reason: "must be finite".into(),
            });
        }
        let tuning = ControllerRef::of(self.world, self.id)?.component.tuning;
        let mut probe = Mover::new(Vec3::ZERO);
        probe.tuning = tuning;
        let feet = transform.position - probe.body_center(Vec3::ZERO);
        self.world
            .teleport_controller(self.id, feet, crate::world::yaw_facing(transform.rotation));
        Ok(())
    }

    /// Places the character's feet at `transform` with the specified orientation. Use
    /// `Object:GetStandTransform` to find a standing pose.
    #[api(
        method = "StandAt", args = "transform", returns = "", parallel = "SerialOnly",
        reflect = method("StandAt")
    )]
    pub fn stand_at(&mut self, transform: crate::world_api::Transform) -> Result<(), WorldError> {
        let feet = finite("transform", transform.position)?;
        ControllerRef::of(self.world, self.id)?;
        self.world
            .teleport_controller(self.id, feet, crate::world::yaw_facing(transform.rotation));
        Ok(())
    }

    /// Adds `velocity` on the peer simulating the character.
    #[api(
        method = "AddImpulse", args = "velocity", returns = "", parallel = "SerialOnly",
        reflect = method("AddImpulse")
    )]
    pub fn add_impulse(&mut self, velocity: glam::Vec3) -> Result<(), WorldError> {
        let velocity = finite("velocity", velocity)?;
        ControllerRef::of(self.world, self.id)?;
        self.push(velocity);
        Ok(())
    }

    /// Applies `velocity` on the next step. The horizontal and vertical override flags replace the
    /// corresponding components instead of adding to them. An upward launch leaves the ground.
    #[api(
        method = "Launch",
        args = "velocity, overrideHorizontal, overrideVertical",
        arg_types = "Vector3, boolean?, boolean?",
        returns = "",
        parallel = "SerialOnly"
    )]
    pub fn launch(
        &mut self,
        velocity: glam::Vec3,
        horizontal: Option<bool>,
        vertical: Option<bool>,
    ) -> Result<(), WorldError> {
        let velocity = finite("velocity", velocity)?;
        let launch = crate::world::motor::MoveLaunch {
            velocity,
            horizontal: horizontal.unwrap_or(false),
            vertical: vertical.unwrap_or(false),
        };
        if !self.world.launch_movement(self.id, launch) {
            return Err(gone(self.id));
        }
        Ok(())
    }

    /// Moves at `velocity` without gravity or steering for `duration` seconds. Retains that
    /// velocity afterward. Returns the move ID.
    #[api(
        method = "Dash",
        args = "velocity, duration",
        arg_types = "Vector3, number",
        returns = "number",
        parallel = "SerialOnly"
    )]
    pub fn dash(&mut self, velocity: glam::Vec3, duration: f32) -> Result<u32, WorldError> {
        self.add_move(LayeredMoveOptions {
            name: Some("Dash".into()),
            velocity,
            duration: Some(duration),
            mix: Some(crate::instance::MoveMix::Override),
            gravity: Some(false),
            control: Some(0.0),
        })
    }

    /// Applies `velocity` and disables steering for `duration` seconds. Gravity remains active.
    /// Returns the move ID.
    #[api(
        method = "Knockback",
        args = "velocity, duration",
        arg_types = "Vector3, number",
        returns = "number",
        parallel = "SerialOnly"
    )]
    pub fn knockback(&mut self, velocity: glam::Vec3, duration: f32) -> Result<u32, WorldError> {
        self.launch(velocity, None, None)?;
        self.add_move(LayeredMoveOptions {
            name: Some("Knockback".into()),
            velocity: Vec3::ZERO,
            duration: Some(duration),
            mix: Some(crate::instance::MoveMix::Add),
            gravity: Some(true),
            control: Some(0.0),
        })
    }

    /// Adds a move for `Duration` seconds or until canceled. `Mix` defaults to `Override` and also
    /// accepts `Add`. Configure gravity and set `Control` from 0 to 1 for steering. Returns the ID
    /// reported by `MoveEnded`.
    #[api(
        method = "AddMove",
        args = "options",
        arg_types = "LayeredMoveOptions",
        returns = "number",
        parallel = "SerialOnly"
    )]
    pub fn add_move(
        &mut self,
        options: crate::world_api::LayeredMoveOptions,
    ) -> Result<u32, WorldError> {
        let velocity = finite("Velocity", options.velocity)?;
        let duration = options.duration.unwrap_or(f32::INFINITY);
        if duration.is_nan() || duration < 0.0 {
            return Err(WorldError::Refused {
                operation: "AddMove",
                reason: "Duration is a number of seconds, 0 or more".into(),
            });
        }
        let mix = options.mix.unwrap_or(crate::instance::MoveMix::Override);
        self.world
            .add_layered_move(
                self.id,
                options.name.unwrap_or_else(|| "Move".into()),
                velocity,
                mix,
                duration,
                options
                    .gravity
                    .unwrap_or(mix == crate::instance::MoveMix::Add),
                options
                    .control
                    .unwrap_or(if mix == crate::instance::MoveMix::Add {
                        1.0
                    } else {
                        0.0
                    }),
            )
            .ok_or_else(|| gone(self.id))
    }

    /// Replaces the current goal with a point or moving object. Pathfinding uses the character's
    /// dimensions unless `Pathfind` is false. The horizontal arrival tolerance defaults to 0.5 m.
    /// Manual input cancels the goal.
    #[api(
        method = "MoveTo",
        args = "target, options",
        arg_types = "Vector3 | Object, MoveToOptions?",
        returns = "MovementGoal",
        parallel = "SerialOnly"
    )]
    pub fn move_to(
        &mut self,
        target: crate::world_api::MoveTarget,
        options: Option<crate::world_api::MoveToOptions>,
    ) -> Result<crate::world_api::MovementGoal, WorldError> {
        let options = options.unwrap_or_default();
        let target = match target {
            crate::world_api::MoveTarget::Point(point) => {
                crate::world::GoalTarget::Point(finite("target", point)?)
            }
            crate::world_api::MoveTarget::Object(id) => crate::world::GoalTarget::Object(id),
        };
        let id = self
            .world
            .start_movement_goal(
                self.id,
                target,
                None,
                options.tolerance.unwrap_or(0.5),
                options.pathfind.unwrap_or(true),
            )
            .ok_or_else(|| gone(self.id))?;
        Ok(crate::world_api::MovementGoal {
            movement: self.id,
            id,
        })
    }

    /// Follows a previously computed navigation path to its endpoint.
    #[api(
        method = "Follow",
        args = "path, options",
        arg_types = "Path, MoveToOptions?",
        returns = "MovementGoal",
        parallel = "SerialOnly"
    )]
    pub fn follow(
        &mut self,
        path: crate::world::paths::PathId,
        options: Option<crate::world_api::MoveToOptions>,
    ) -> Result<crate::world_api::MovementGoal, WorldError> {
        let options = options.unwrap_or_default();
        let id = self
            .world
            .start_movement_goal(
                self.id,
                crate::world::GoalTarget::Path,
                Some(path),
                options.tolerance.unwrap_or(0.5),
                true,
            )
            .ok_or_else(|| gone(self.id))?;
        Ok(crate::world_api::MovementGoal {
            movement: self.id,
            id,
        })
    }

    /// Cancels move `id` and returns true if the move existed.
    #[api(
        method = "CancelMove",
        args = "id",
        arg_types = "number",
        returns = "boolean",
        parallel = "SerialOnly"
    )]
    pub fn cancel_move(&mut self, id: u32) -> Result<bool, WorldError> {
        Ok(self.world.cancel_layered_move(self.id, id))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MoveTarget {
    Point(Vec3),
    Object(InstanceId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveToOptions {
    pub tolerance: Option<f32>,
    pub pathfind: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MovementGoal {
    pub movement: InstanceId,
    pub id: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayeredMoveOptions {
    pub name: Option<String>,
    pub velocity: Vec3,
    pub duration: Option<f32>,
    pub mix: Option<crate::instance::MoveMix>,
    pub gravity: Option<bool>,
    pub control: Option<f32>,
}

fn gone(id: InstanceId) -> WorldError {
    WorldError::Refused {
        operation: "Movement",
        reason: format!("{id:?} has no Movement"),
    }
}

#[asterune_macros::api(class = "Movement", family = "movement.motion", read = ControllerRef)]
impl ControllerRef<'_> {
    /// Requested movement direction.
    #[api(
        property = "MoveDirection", read_only,
        reflect = property("MoveDirection", Variant::Vector3([0.0; 3])).read_only()
    )]
    pub fn move_direction_now(&self) -> glam::Vec3 {
        self.move_direction()
    }

    /// True while the character is supported by a surface.
    #[api(
        property = "Grounded", read_only,
        reflect = property("Grounded", Variant::Bool(false)).read_only()
    )]
    pub fn grounded_now(&self) -> bool {
        self.grounded()
    }

    /// Current movement mode (`Walk`, `Fall`, `Swim`, `Climb`, `Fly` or `Seated`). Returns `None`
    /// under external control.
    #[api(
        property = "Mode", read_only,
        reflect = property("Mode", Variant::String("Fall".into())).read_only()
    )]
    pub fn mode(&self) -> String {
        self.world.movement_mode(self.id).into_owned()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MovementIntent {
    pub direction: Vec3,
    pub jump: bool,
    pub relative: bool,
}

#[asterune_macros::api(class = "Movement", family = "movement.simulation", read = ControllerRef)]
impl ControllerMut<'_> {
    /// Sets simulation input `name`. Pass nil to clear it.
    #[api(
        method = "SetInput",
        args = "name, value",
        arg_types = "string, ControllerValue?",
        parallel = "SerialOnly"
    )]
    pub fn set_input(
        &mut self,
        name: String,
        value: Option<asterune_game_protocol::RemoteValue>,
    ) -> Result<(), WorldError> {
        let id = self.id;
        self.world.set_controller_input(id, name, value);
        self.world.instances_mut().notify_changed(id, "Input");
        Ok(())
    }

    /// Stores simulation state under `name`. Pass nil to clear it.
    #[api(
        method = "SetState",
        args = "name, value",
        arg_types = "string, ControllerValue?",
        parallel = "SerialOnly"
    )]
    pub fn set_state(
        &mut self,
        name: String,
        value: Option<asterune_game_protocol::RemoteValue>,
    ) -> Result<(), WorldError> {
        let id = self.id;
        let mut state = self.world.controller_custom_state(id);
        state.retain(|(existing, _)| *existing != name);
        if let Some(value) = value {
            state.push((name, value));
            state.sort_by(|a, b| a.0.cmp(&b.0));
        }
        self.world.set_controller_custom_state(id, state);
        Ok(())
    }

    /// Reports the new and previous movement modes.
    #[api(
        event = "ModeChanged",
        args = "mode, previous",
        arg_types = "string, string"
    )]
    pub fn mode_changed(event: &crate::world::ControllerEvent) -> Option<(String, String)> {
        match &event.kind {
            crate::world::ControllerEventKind::ModeChanged { from, to } => {
                Some((to.clone(), from.clone()))
            }
            _ => None,
        }
    }

    /// Reports the goal ID, whether the character arrived, and the reason (`Reached`, `NoPath`,
    /// `Stuck`, `TargetGone`, `Cancelled`, `Replaced` or `Intent`).
    #[api(
        event = "GoalEnded",
        args = "id, reached, reason",
        arg_types = "number, boolean, string"
    )]
    pub fn goal_ended(event: &crate::world::ControllerEvent) -> Option<(u32, bool, String)> {
        match &event.kind {
            crate::world::ControllerEventKind::GoalEnded {
                id,
                reached,
                reason,
            } => Some((*id, *reached, reason.clone())),
            _ => None,
        }
    }

    /// Reports the ID, name and cancellation status of a completed layered move.
    #[api(
        event = "MoveEnded",
        args = "id, name, cancelled",
        arg_types = "number, string, boolean"
    )]
    pub fn move_ended(event: &crate::world::ControllerEvent) -> Option<(u32, String, bool)> {
        match &event.kind {
            crate::world::ControllerEventKind::MoveEnded {
                id,
                name,
                cancelled,
            } => Some((*id, name.clone(), *cancelled)),
            _ => None,
        }
    }

    /// Reports the reason and magnitude of a server position correction.
    #[api(
        event = "Corrected",
        args = "reason, offset",
        arg_types = "string, Vector3"
    )]
    pub fn corrected(event: &crate::world::ControllerEvent) -> Option<(String, glam::Vec3)> {
        match &event.kind {
            crate::world::ControllerEventKind::Corrected { reason, offset } => {
                Some((reason.clone(), *offset))
            }
            _ => None,
        }
    }
}

#[asterune_macros::api(class = "Movement", family = "movement.simulation_queries", read = ControllerRef)]
impl ControllerRef<'_> {
    /// Returns the named simulation input.
    #[api(
        method = "GetInput",
        args = "name",
        returns = "ControllerValue?",
        parallel = "ReadParallel"
    )]
    pub fn get_input(
        &self,
        name: String,
    ) -> Result<Option<asterune_game_protocol::RemoteValue>, WorldError> {
        Ok(self
            .component
            .runtime
            .custom_input
            .iter()
            .find(|(existing, _)| *existing == name)
            .map(|(_, value)| value.clone()))
    }

    /// Returns the named simulation state.
    #[api(
        method = "GetState",
        args = "name",
        returns = "ControllerValue?",
        parallel = "ReadParallel"
    )]
    pub fn get_state(
        &self,
        name: String,
    ) -> Result<Option<asterune_game_protocol::RemoteValue>, WorldError> {
        Ok(self
            .world
            .controller_custom_state(self.id)
            .into_iter()
            .find(|(existing, _)| *existing == name)
            .map(|(_, value)| value))
    }
}
