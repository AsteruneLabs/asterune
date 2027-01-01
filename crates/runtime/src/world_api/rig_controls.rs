use glam::Vec3;

use super::component_view::component_view;
use super::finite;
use super::{EngineEnum, Handle, WorldError};
use crate::instance::{InstanceId, RigControlComponent, RigControlKind};

super::engine_enum::engine_enum! {
    IkSolver = "IKSolver", crate::enums::IK_SOLVERS {
        Auto = 0,
        TwoBone = 1,
        FABRIK = 2,
        CCD = 3,
    }
}

component_view!(
    RigControlRef,
    RigControlMut,
    RigControlComponent,
    "RigControl",
    rig_control,
    rig_control_mut
);

impl RigControlRef<'_> {
    fn handle<C: super::Class>(&self, id: Option<InstanceId>) -> Option<Handle<C>> {
        id.map(|id| Handle::new(self.world.scene_id(), id))
    }
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn weight(&self) -> f32 {
        self.component.weight
    }
    pub fn priority(&self) -> i64 {
        i64::from(self.component.priority)
    }
    pub fn smooth_time(&self) -> f32 {
        self.component.smooth_time
    }
    pub fn chain_root(&self) -> Option<Handle<super::Object>> {
        self.handle(self.component.chain_root)
    }
    pub fn end_effector(&self) -> Option<Handle<super::Object>> {
        self.handle(self.component.end_effector)
    }
    pub fn chain_length(&self) -> i64 {
        i64::from(self.component.chain_length)
    }
    pub fn target(&self) -> Option<Handle<super::Instance>> {
        self.handle(self.component.target)
    }
    pub fn target_position(&self) -> Vec3 {
        self.component.target_position
    }
    pub fn end_effector_offset(&self) -> Vec3 {
        self.component.end_effector_offset
    }
    pub fn pole(&self) -> Option<Handle<super::Instance>> {
        self.handle(self.component.pole)
    }
    pub fn align_rotation(&self) -> bool {
        self.component.align_rotation
    }
    pub fn solver(&self) -> IkSolver {
        IkSolver::from_value(u32::from(self.component.solver)).unwrap_or(IkSolver::Auto)
    }
    pub fn axis(&self) -> Vec3 {
        self.component.axis
    }
    pub fn max_yaw(&self) -> f32 {
        self.component.max_yaw
    }
    pub fn max_pitch(&self) -> f32 {
        self.component.max_pitch
    }
    pub fn left_foot(&self) -> Option<Handle<super::Object>> {
        self.handle(self.component.left_foot)
    }
    pub fn right_foot(&self) -> Option<Handle<super::Object>> {
        self.handle(self.component.right_foot)
    }
    pub fn step_height(&self) -> f32 {
        self.component.step_height
    }
    pub fn align_to_ground(&self) -> bool {
        self.component.align_to_ground
    }
    pub fn adjust_pelvis(&self) -> bool {
        self.component.adjust_pelvis
    }
    pub fn stiffness(&self) -> f32 {
        self.component.stiffness
    }
    pub fn damping(&self) -> f32 {
        self.component.damping
    }
    pub fn gravity(&self) -> Vec3 {
        self.component.gravity
    }
}

impl RigControlMut<'_> {
    fn edit(
        &mut self,
        member: &'static str,
        (kinds, classes): Kinds,
        change: impl FnOnce(&mut RigControlComponent),
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(control) = self
            .world
            .instances_mut()
            .component_mut::<RigControlComponent>(id)
        else {
            return Err(super::component_view::wrong(self.world, id, "RigControl"));
        };
        if !kinds.is_empty() && !kinds.contains(&control.kind) {
            return Err(super::component_view::wrong(self.world, id, classes));
        }
        let before = control.clone();
        change(control);
        *control = control.clone().sanitized();
        if *control != before {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }

    fn part(
        &self,
        member: &'static str,
        part: Option<Handle<super::Object>>,
    ) -> Result<Option<InstanceId>, WorldError> {
        let Some(part) = part else {
            return Ok(None);
        };
        let id = super::handle::resolve(self.world, part)?;
        if self.world.object(id).is_none() {
            return Err(WorldError::Invalid {
                property: member,
                reason: "takes an Object or nil".into(),
            });
        }
        Ok(Some(id))
    }

    fn placed(
        &self,
        member: &'static str,
        target: Option<Handle<super::Instance>>,
    ) -> Result<Option<InstanceId>, WorldError> {
        let Some(target) = target else {
            return Ok(None);
        };
        let id = super::handle::resolve(self.world, target)?;
        let placed = self.world.object(id).is_some();
        if !placed {
            return Err(WorldError::Invalid {
                property: member,
                reason: "takes an Object or nil".into(),
            });
        }
        Ok(Some(id))
    }
}

type Kinds = (&'static [RigControlKind], &'static str);

const EVERY: Kinds = (&[], "RigControl");
const CHAINED: Kinds = (
    &[
        RigControlKind::Ik,
        RigControlKind::LookAt,
        RigControlKind::Spring,
    ],
    "IKControl, LookAtControl or SpringControl",
);
const AIMED: Kinds = (
    &[RigControlKind::Ik, RigControlKind::LookAt],
    "IKControl or LookAtControl",
);
const IK: Kinds = (&[RigControlKind::Ik], "IKControl");
const LOOK_AT: Kinds = (&[RigControlKind::LookAt], "LookAtControl");
const FEET: Kinds = (&[RigControlKind::FootPlacement], "FootPlacementControl");
const SPRING: Kinds = (&[RigControlKind::Spring], "SpringControl");

macro_rules! rig_view {
    ($read:ident, $write:ident, $kind:ident, $class:literal, { $($get:ident -> $ty:ty;)* }) => {
        #[doc = concat!("Read-only access to ", $class, ".")]
        #[derive(Clone, Copy)]
        pub struct $read<'w> {
            control: RigControlRef<'w>,
        }

        impl<'w> $read<'w> {
            #[doc = concat!("Returns a view if `id` identifies a ", $class, ".")]
            #[doc(hidden)]
            pub fn of(
                world: &'w crate::world::World,
                id: InstanceId,
            ) -> Result<Self, WorldError> {
                let control = RigControlRef::of(world, id)?;
                if control.component.kind != RigControlKind::$kind {
                    return Err(super::component_view::wrong(world, id, $class));
                }
                Ok(Self { control })
            }

            $(
                #[doc = concat!("See [`RigControlRef::", stringify!($get), "`].")]
                pub fn $get(&self) -> $ty {
                    self.control.$get()
                }
            )*
        }

        #[doc = concat!("Mutable access to ", $class, ". Setters record changes in the journal.")]
        pub struct $write<'w> {
            world: &'w mut crate::world::World,
            id: InstanceId,
        }

        impl<'w> $write<'w> {
            #[doc = concat!("Each operation verifies that `id` still identifies a ", $class, ".")]
            #[doc(hidden)]
            pub fn unchecked(world: &'w mut crate::world::World, id: InstanceId) -> Self {
                Self { world, id }
            }

            fn control(&mut self) -> RigControlMut<'_> {
                RigControlMut::unchecked(self.world, self.id)
            }
        }
    };
}

rig_view!(IkControlRef, IkControlMut, Ik, "IKControl", {
    end_effector_offset -> Vec3;
    pole -> Option<Handle<super::Instance>>;
    align_rotation -> bool;
    solver -> IkSolver;
});
rig_view!(LookAtControlRef, LookAtControlMut, LookAt, "LookAtControl", {
    axis -> Vec3;
    max_yaw -> f32;
    max_pitch -> f32;
});
rig_view!(FootPlacementControlRef, FootPlacementControlMut, FootPlacement, "FootPlacementControl", {
    left_foot -> Option<Handle<super::Object>>;
    right_foot -> Option<Handle<super::Object>>;
    step_height -> f32;
    align_to_ground -> bool;
    adjust_pelvis -> bool;
});
rig_view!(SpringControlRef, SpringControlMut, Spring, "SpringControl", {
    stiffness -> f32;
    damping -> f32;
    gravity -> Vec3;
});

#[asterune_macros::api(class = "RigControl", family = "rig_control.base", read = RigControlRef)]
impl RigControlMut<'_> {
    /// Whether it bends the rig.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true))
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.edit("Enabled", EVERY, |control| control.enabled = enabled)
    }

    /// How much of its pose it blends in (0 to 1).
    #[api(
        property = "Weight", get = weight, replicate, changed,
        reflect = property("Weight", Variant::Float(1.0))
    )]
    pub fn set_weight(&mut self, weight: f32) -> Result<(), WorldError> {
        let weight = finite("Weight", weight)?;
        self.edit("Weight", EVERY, |control| control.weight = weight)
    }

    /// Its place among the rig's controls (lower runs first; rounded).
    #[api(
        property = "Priority", get = priority, replicate, changed,
        reflect = property("Priority", Variant::Int(0))
    )]
    pub fn set_priority(&mut self, priority: f64) -> Result<(), WorldError> {
        if !priority.is_finite() {
            return Err(WorldError::Invalid {
                property: "Priority",
                reason: "must be a finite number".into(),
            });
        }
        let priority = priority
            .round()
            .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        self.edit("Priority", EVERY, |control| control.priority = priority)
    }

    /// Seconds its target takes to catch up (0 at once, at most 10).
    #[api(
        property = "SmoothTime", get = smooth_time, replicate, changed,
        reflect = property("SmoothTime", Variant::Float(0.0))
    )]
    pub fn set_smooth_time(&mut self, time: f32) -> Result<(), WorldError> {
        let time = finite("SmoothTime", time)?;
        self.edit("SmoothTime", EVERY, |control| control.smooth_time = time)
    }
}

#[asterune_macros::api(class = "RigControl", family = "rig_control.chain", read = RigControlRef)]
impl RigControlMut<'_> {
    /// The part its chain starts at: a BasePart or nil.
    #[api(
        property = "ChainRoot", get = chain_root, replicate, changed,
        reflect = property("ChainRoot", Variant::Instance(None))
    )]
    pub fn set_chain_root(
        &mut self,
        part: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let part = self.part("ChainRoot", part)?;
        self.edit("ChainRoot", CHAINED, |control| control.chain_root = part)
    }

    /// The part its chain ends at: a BasePart or nil.
    #[api(
        property = "EndEffector", get = end_effector, replicate, changed,
        reflect = property("EndEffector", Variant::Instance(None))
    )]
    pub fn set_end_effector(
        &mut self,
        part: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let part = self.part("EndEffector", part)?;
        self.edit("EndEffector", CHAINED, |control| {
            control.end_effector = part
        })
    }

    /// How many joints its chain bends (1 to 32; rounded).
    #[api(
        property = "ChainLength", get = chain_length, replicate, changed,
        reflect = property(
            "ChainLength",
            Variant::Int(if id == crate::instance::ClassId::IKControl { 2 } else { 1 }),
        )
    )]
    pub fn set_chain_length(&mut self, length: f64) -> Result<(), WorldError> {
        if !length.is_finite() {
            return Err(WorldError::Invalid {
                property: "ChainLength",
                reason: "must be a finite number".into(),
            });
        }
        let length = length.round().clamp(1.0, 32.0) as u32;
        self.edit("ChainLength", CHAINED, |control| {
            control.chain_length = length
        })
    }
}

#[asterune_macros::api(class = "RigControl", family = "rig_control.target", read = RigControlRef)]
impl RigControlMut<'_> {
    /// What it reaches for: a BasePart, an Attachment or nil.
    #[api(
        property = "Target", get = target, replicate, changed,
        reflect = property("Target", Variant::Instance(None))
    )]
    pub fn set_target(
        &mut self,
        target: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<(), WorldError> {
        let target = self.placed("Target", target)?;
        self.edit("Target", AIMED, |control| control.target = target)
    }

    /// Where it reaches when it has no target.
    #[api(
        property = "TargetPosition", get = target_position, replicate, changed,
        reflect = property("TargetPosition", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_target_position(&mut self, position: glam::Vec3) -> Result<(), WorldError> {
        let position = finite("TargetPosition", position)?;
        self.edit("TargetPosition", AIMED, |control| {
            control.target_position = position;
        })
    }
}

#[asterune_macros::api(class = "IKControl", family = "ik_control.reach", read = IkControlRef)]
impl IkControlMut<'_> {
    /// Where on its end effector it reaches from.
    #[api(
        property = "EndEffectorOffset", get = end_effector_offset, replicate, changed,
        reflect = property("EndEffectorOffset", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_end_effector_offset(&mut self, offset: glam::Vec3) -> Result<(), WorldError> {
        let offset = finite("EndEffectorOffset", offset)?;
        self.control().edit("EndEffectorOffset", IK, |control| {
            control.end_effector_offset = offset;
        })
    }

    /// What its chain's middle bends toward: a BasePart, an Attachment or
    /// nil.
    #[api(
        property = "Pole", get = pole, replicate, changed,
        reflect = property("Pole", Variant::Instance(None))
    )]
    pub fn set_pole(
        &mut self,
        pole: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<(), WorldError> {
        let pole = self.control().placed("Pole", pole)?;
        self.control()
            .edit("Pole", IK, |control| control.pole = pole)
    }

    /// Whether its end effector turns to its target too.
    #[api(
        property = "AlignRotation", get = align_rotation, replicate, changed,
        reflect = property("AlignRotation", Variant::Bool(false))
    )]
    pub fn set_align_rotation(&mut self, align: bool) -> Result<(), WorldError> {
        self.control().edit("AlignRotation", IK, |control| {
            control.align_rotation = align
        })
    }

    /// How it solves its chain.
    #[api(
        property = "Solver", get = solver, ty = "Enum.IKSolver", replicate, changed,
        reflect = property("Solver", Variant::Enum(EnumValue { enum_name: "IKSolver", value: 0 }))
    )]
    pub fn set_solver(&mut self, solver: crate::world_api::IkSolver) -> Result<(), WorldError> {
        self.control().edit("Solver", IK, |control| {
            control.solver = solver.value() as u8
        })
    }
}

#[asterune_macros::api(class = "LookAtControl", family = "look_at_control.aim", read = LookAtControlRef)]
impl LookAtControlMut<'_> {
    /// The way its end effector looks, in its own frame (made unit length;
    /// a zero or non-finite one is refused).
    #[api(
        property = "Axis", get = axis, replicate, changed,
        reflect = property("Axis", Variant::Vector3([0.0, 0.0, -1.0]))
    )]
    pub fn set_axis(&mut self, axis: glam::Vec3) -> Result<(), WorldError> {
        let axis = finite("Axis", axis)?;
        if axis.length_squared() <= 1.0e-8 {
            return Err(WorldError::Invalid {
                property: "Axis",
                reason: "cannot be zero".into(),
            });
        }
        self.control()
            .edit("Axis", LOOK_AT, |control| control.axis = axis.normalize())
    }

    /// How far it turns left or right, in degrees (0 to 180).
    #[api(
        property = "MaxYaw", get = max_yaw, replicate, changed,
        reflect = property("MaxYaw", Variant::Float(75.0))
    )]
    pub fn set_max_yaw(&mut self, degrees: f32) -> Result<(), WorldError> {
        let degrees = finite("MaxYaw", degrees)?;
        self.control()
            .edit("MaxYaw", LOOK_AT, |control| control.max_yaw = degrees)
    }

    /// How far it turns up or down, in degrees (0 to 90).
    #[api(
        property = "MaxPitch", get = max_pitch, replicate, changed,
        reflect = property("MaxPitch", Variant::Float(45.0))
    )]
    pub fn set_max_pitch(&mut self, degrees: f32) -> Result<(), WorldError> {
        let degrees = finite("MaxPitch", degrees)?;
        self.control()
            .edit("MaxPitch", LOOK_AT, |control| control.max_pitch = degrees)
    }
}

#[asterune_macros::api(class = "FootPlacementControl", family = "foot_placement_control.feet", read = FootPlacementControlRef)]
impl FootPlacementControlMut<'_> {
    /// The left foot it plants: a BasePart or nil.
    #[api(
        property = "LeftFoot", get = left_foot, replicate, changed,
        reflect = property("LeftFoot", Variant::Instance(None))
    )]
    pub fn set_left_foot(
        &mut self,
        foot: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let foot = self.control().part("LeftFoot", foot)?;
        self.control()
            .edit("LeftFoot", FEET, |control| control.left_foot = foot)
    }

    /// The right foot it plants: a BasePart or nil.
    #[api(
        property = "RightFoot", get = right_foot, replicate, changed,
        reflect = property("RightFoot", Variant::Instance(None))
    )]
    pub fn set_right_foot(
        &mut self,
        foot: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let foot = self.control().part("RightFoot", foot)?;
        self.control()
            .edit("RightFoot", FEET, |control| control.right_foot = foot)
    }

    /// How high a foot lifts over a step, in metres (0 to 5).
    #[api(
        property = "StepHeight", get = step_height, replicate, changed,
        reflect = property("StepHeight", Variant::Float(f64::from(0.42_f32)))
    )]
    pub fn set_step_height(&mut self, height: f32) -> Result<(), WorldError> {
        let height = finite("StepHeight", height)?;
        self.control()
            .edit("StepHeight", FEET, |control| control.step_height = height)
    }

    /// Whether a planted foot turns to the ground's slope.
    #[api(
        property = "AlignToGround", get = align_to_ground, replicate, changed,
        reflect = property("AlignToGround", Variant::Bool(true))
    )]
    pub fn set_align_to_ground(&mut self, align: bool) -> Result<(), WorldError> {
        self.control().edit("AlignToGround", FEET, |control| {
            control.align_to_ground = align
        })
    }

    /// Whether the pelvis drops so both feet reach.
    #[api(
        property = "AdjustPelvis", get = adjust_pelvis, replicate, changed,
        reflect = property("AdjustPelvis", Variant::Bool(true))
    )]
    pub fn set_adjust_pelvis(&mut self, adjust: bool) -> Result<(), WorldError> {
        self.control().edit("AdjustPelvis", FEET, |control| {
            control.adjust_pelvis = adjust
        })
    }
}

#[asterune_macros::api(class = "SpringControl", family = "spring_control.spring", read = SpringControlRef)]
impl SpringControlMut<'_> {
    /// How hard its chain springs back to its pose (0 to 10,000).
    #[api(
        property = "Stiffness", get = stiffness, replicate, changed,
        reflect = property("Stiffness", Variant::Float(120.0))
    )]
    pub fn set_stiffness(&mut self, stiffness: f32) -> Result<(), WorldError> {
        let stiffness = finite("Stiffness", stiffness)?;
        self.control()
            .edit("Stiffness", SPRING, |control| control.stiffness = stiffness)
    }

    /// How fast its chain's swing dies away (0 to 1,000).
    #[api(
        property = "Damping", get = damping, replicate, changed,
        reflect = property("Damping", Variant::Float(8.0))
    )]
    pub fn set_damping(&mut self, damping: f32) -> Result<(), WorldError> {
        let damping = finite("Damping", damping)?;
        self.control()
            .edit("Damping", SPRING, |control| control.damping = damping)
    }

    /// What pulls on its chain, in m/s².
    #[api(
        property = "Gravity", get = gravity, replicate, changed,
        reflect = property("Gravity", Variant::Vector3([0.0, -5.0, 0.0]))
    )]
    pub fn set_gravity(&mut self, gravity: glam::Vec3) -> Result<(), WorldError> {
        let gravity = finite("Gravity", gravity)?;
        self.control()
            .edit("Gravity", SPRING, |control| control.gravity = gravity)
    }
}
