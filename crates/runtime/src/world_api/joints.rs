use glam::Quat;

use super::component_view::component_view;
use super::math::Transform;
use super::{Handle, WorldError, finite};
use crate::instance::{InstanceId, JointComponent, JointKind};

component_view!(
    MotorRef,
    MotorMut,
    JointComponent,
    "Motor6D",
    motor,
    motor_mut
);

impl MotorRef<'_> {
    fn part(&self, id: Option<InstanceId>) -> Option<Handle<super::Object>> {
        id.map(|id| Handle::new(self.world.scene_id(), id))
    }
    pub fn object0(&self) -> Option<Handle<super::Object>> {
        self.part(self.component.object0)
    }
    pub fn object1(&self) -> Option<Handle<super::Object>> {
        self.part(self.component.object1)
    }
    pub fn c0(&self) -> Transform {
        Transform::new(self.component.c0_position, self.component.c0_rotation)
    }
    pub fn c1(&self) -> Transform {
        Transform::new(self.component.c1_position, self.component.c1_rotation)
    }
    pub fn desired_angle(&self) -> f32 {
        self.component.desired_angle
    }
    pub fn max_velocity(&self) -> f32 {
        self.component.max_velocity
    }
    pub fn transform(&self) -> Transform {
        Transform::new(
            self.component.transform_position,
            self.component.transform_rotation,
        )
    }
}

impl MotorMut<'_> {
    fn edit(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut JointComponent),
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(joint) = self
            .world
            .instances_mut()
            .component_mut::<JointComponent>(id)
            .filter(|joint| joint.kind == JointKind::Motor6D)
        else {
            return Err(super::component_view::wrong(self.world, id, "Motor6D"));
        };
        let before = joint.clone();
        change(joint);
        if *joint != before {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }

    fn part(&self, part: Option<Handle<super::Object>>) -> Result<Option<InstanceId>, WorldError> {
        part.map(|part| super::handle::resolve(self.world, part))
            .transpose()
    }
}

#[asterune_macros::api(class = "Motor6D", family = "motor6d.joint", read = MotorRef)]
impl MotorMut<'_> {
    /// The part it hangs from: a BasePart or nil.
    #[api(
        property = "Object0", get = object0, replicate, changed,
        reflect = property("Object0", Variant::Instance(None))
    )]
    pub fn set_object0(
        &mut self,
        part: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let part = self.part(part)?;
        self.edit("Object0", |joint| joint.object0 = part)
    }

    /// The part it moves: a BasePart or nil.
    #[api(
        property = "Object1", get = object1, replicate, changed,
        reflect = property("Object1", Variant::Instance(None))
    )]
    pub fn set_object1(
        &mut self,
        part: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let part = self.part(part)?;
        self.edit("Object1", |joint| joint.object1 = part)
    }

    /// Where the joint is, in its first part's frame.
    #[api(
        property = "C0", get = c0, replicate, changed,
        reflect = property("C0", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_c0(&mut self, frame: crate::world_api::Transform) -> Result<(), WorldError> {
        let frame = finite("C0", frame)?;
        self.edit("C0", |joint| {
            joint.c0_position = frame.position;
            joint.c0_rotation = frame.rotation;
        })
    }

    /// Where the joint is, in its second part's frame.
    #[api(
        property = "C1", get = c1, replicate, changed,
        reflect = property("C1", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_c1(&mut self, frame: crate::world_api::Transform) -> Result<(), WorldError> {
        let frame = finite("C1", frame)?;
        self.edit("C1", |joint| {
            joint.c1_position = frame.position;
            joint.c1_rotation = frame.rotation;
        })
    }

    /// The angle it turns to about its X, in radians: a Motor6D has no
    /// physical motor, so its pose turns there at once.
    #[api(
        property = "DesiredAngle", get = desired_angle, replicate, changed,
        reflect = property("DesiredAngle", Variant::Float(0.0))
    )]
    pub fn set_desired_angle(&mut self, angle: f32) -> Result<(), WorldError> {
        self.set_desired_angle_now(angle)
    }

    /// How fast it turns, in radians a frame (at least 0).
    #[api(
        property = "MaxVelocity", get = max_velocity, replicate, changed,
        reflect = property("MaxVelocity", Variant::Float(0.0))
    )]
    pub fn set_max_velocity(&mut self, velocity: f32) -> Result<(), WorldError> {
        if !velocity.is_finite() {
            return Err(WorldError::Invalid {
                property: "MaxVelocity",
                reason: "must be finite".into(),
            });
        }
        self.edit("MaxVelocity", |joint| {
            joint.max_velocity = velocity.max(0.0)
        })
    }

    /// The pose an animation (or a script, each frame) lays between C0 and
    /// C1 (its rotation made unit length).
    #[api(
        property = "Transform", get = transform, replicate, changed,
        reflect = property("Transform", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_transform(&mut self, frame: crate::world_api::Transform) -> Result<(), WorldError> {
        let frame = finite("Transform", frame)?;
        self.edit("Transform", |joint| {
            joint.transform_position = frame.position;
            joint.transform_rotation = frame.rotation.normalize();
        })
    }

    /// Turns it to `value` radians about its X at once.
    #[api(
        method = "SetDesiredAngle", args = "value", returns = "", parallel = "SerialOnly",
        reflect = method("SetDesiredAngle")
    )]
    pub fn set_desired_angle_now(&mut self, value: f32) -> Result<(), WorldError> {
        if !value.is_finite() {
            return Err(WorldError::Invalid {
                property: "DesiredAngle",
                reason: "must be finite".into(),
            });
        }
        self.edit("DesiredAngle", |joint| {
            joint.desired_angle = value;
            joint.transform_rotation = Quat::from_rotation_x(value);
        })
    }
}
