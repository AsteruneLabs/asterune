use glam::{Quat, Vec3};

use super::finite;
use super::math::{Color, Transform};
use super::{Class, Handle, Object, WorldEdit, WorldError, WorldRead};
use crate::instance::InstanceId;
use crate::instance::object::{
    Animator, BodyMode, BuiltinComponent, Clickable, Climbable, Collider, ColliderShape,
    ColliderSource, ComponentKind, Fidelity, Geometry, GeometrySource, GravityField, Highlight,
    KinematicTarget, LodGroup, NavArea, NetworkOwner, NetworkOwnershipRule, ObjectComponent, Pose,
    Renderable, RigidBody, Shape, Trigger,
};
use crate::world::{ObjectEditError, World};

#[derive(Clone, Copy)]
pub enum Drawing<'w> {
    Known(bool),
    Ask(&'w (dyn Fn() -> bool + 'w)),
}

#[derive(Clone, Copy)]
pub struct ObjectRef<'w> {
    world: &'w World,
    id: InstanceId,
    object: &'w ObjectComponent,
    drawing: Drawing<'w>,
}

pub struct ObjectMut<'w> {
    world: &'w mut World,
    id: InstanceId,
    drawing: bool,
}

pub(crate) fn gone(id: InstanceId) -> WorldError {
    WorldError::Gone {
        class: "Object",
        id,
    }
}

pub(crate) fn refused(id: InstanceId) -> impl Fn(ObjectEditError) -> WorldError {
    move |error| match error {
        ObjectEditError::Destroyed => gone(id),
        ObjectEditError::NotFinite(property) => WorldError::Invalid {
            property,
            reason: "must be finite".into(),
        },
        ObjectEditError::Missing(kind) => WorldError::Refused {
            operation: "change the Object",
            reason: format!("it has no {}", kind.name()),
        },
        ObjectEditError::Refused(reason) => WorldError::Refused {
            operation: "change the Object",
            reason,
        },
    }
}

pub(crate) fn degrees_of(rotation: Quat) -> Vec3 {
    let (x, y, z) = rotation.to_euler(glam::EulerRot::XYZ);
    Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI)
}

pub(crate) fn rotation_of(degrees: Vec3) -> Quat {
    let radians = degrees * (std::f32::consts::PI / 180.0);
    Quat::from_euler(glam::EulerRot::XYZ, radians.x, radians.y, radians.z)
}

impl<'w> ObjectRef<'w> {
    pub(crate) fn of(world: &'w World, id: InstanceId, drawing: bool) -> Result<Self, WorldError> {
        Self::found(world, id, Drawing::Known(drawing)).ok_or_else(|| gone(id))
    }

    #[inline]
    #[doc(hidden)]
    pub fn found(world: &'w World, id: InstanceId, drawing: Drawing<'w>) -> Option<Self> {
        Some(Self {
            world,
            id,
            object: world.object(id)?,
            drawing,
        })
    }

    fn pose(&self) -> Pose {
        let drawing = match self.drawing {
            Drawing::Known(drawing) => drawing,
            Drawing::Ask(ask) => ask(),
        };
        if drawing && let Some(pose) = self.world.render_pose(self.id) {
            return Pose::from(pose);
        }
        if self.object.world_authoritative() {
            return self.object.frame;
        }
        self.world.world_pose(self.id).unwrap_or(self.object.frame)
    }

    pub fn handle(&self) -> Handle<Object> {
        Handle::new(self.world.scene_id(), self.id)
    }

    pub fn id(&self) -> InstanceId {
        self.id
    }

    pub fn name(&self) -> &'w str {
        self.world
            .node(self.id)
            .map_or("", |node| node.name.as_str())
    }

    pub fn data(&self) -> &'w ObjectComponent {
        self.object
    }

    pub fn position(&self) -> Vec3 {
        self.pose().position
    }

    pub fn transform(&self) -> Transform {
        let pose = self.pose();
        Transform::new(pose.position, pose.rotation)
    }

    pub fn rotation(&self) -> Vec3 {
        degrees_of(self.pose().rotation)
    }

    pub fn local_transform(&self) -> Transform {
        let local = self
            .world
            .instances()
            .local_frame(self.id)
            .unwrap_or(self.object.frame);
        Transform::new(local.position, local.rotation)
    }

    pub fn local_position(&self) -> Vec3 {
        self.local_transform().position
    }

    pub fn locked(&self) -> bool {
        self.world
            .node(self.id)
            .is_some_and(|node| node.editor_locked)
    }

    pub fn scale(&self) -> f32 {
        self.object.scale
    }

    pub fn has_component<C: Builtin>(&self) -> bool {
        self.object.has(C::KIND)
    }

    pub fn component<C: Builtin>(&self) -> Result<ComponentRef<'w, C>, WorldError> {
        let data = C::of(self.object).ok_or_else(|| missing(C::KIND))?;
        Ok(ComponentRef {
            world: self.world,
            id: self.id,
            data,
        })
    }

    pub fn geometry(&self) -> Option<&'w Geometry> {
        self.object.geometry.as_ref()
    }

    pub fn renderable(&self) -> Option<&'w Renderable> {
        self.object.renderable.as_ref()
    }

    pub fn collider(&self) -> Option<&'w Collider> {
        self.object.collider.as_ref()
    }

    pub fn body(&self) -> Option<&'w RigidBody> {
        self.object.body.as_deref()
    }
}

fn missing(kind: ComponentKind) -> WorldError {
    WorldError::Refused {
        operation: "read the component",
        reason: format!("the Object has no {}", kind.name()),
    }
}

impl<'w> ObjectMut<'w> {
    pub(crate) fn of(
        world: &'w mut World,
        id: InstanceId,
        drawing: bool,
    ) -> Result<Self, WorldError> {
        if world.object(id).is_none() {
            return Err(gone(id));
        }
        Ok(Self { world, id, drawing })
    }

    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self {
            world,
            id,
            drawing: false,
        }
    }

    pub fn get(&self) -> ObjectRef<'_> {
        ObjectRef::of(self.world, self.id, self.drawing).expect("an ObjectMut's Object is alive")
    }

    pub fn handle(&self) -> Handle<Object> {
        Handle::new(self.world.scene_id(), self.id)
    }

    pub fn id(&self) -> InstanceId {
        self.id
    }

    pub fn position(&self) -> Vec3 {
        self.get().position()
    }

    pub fn transform(&self) -> Transform {
        self.get().transform()
    }

    pub fn has_component<C: Builtin>(&self) -> bool {
        self.get().has_component::<C>()
    }

    pub fn add_component<C: Builtin>(&mut self) -> Result<ComponentMut<'_, C>, WorldError> {
        let builtin = BuiltinComponent::default_on(C::KIND, self.get().data());
        self.add_builtin(builtin)?;
        self.component_mut::<C>()
    }

    pub fn add_builtin(&mut self, builtin: BuiltinComponent) -> Result<(), WorldError> {
        self.world
            .add_builtin(self.id, builtin)
            .map(|_| ())
            .map_err(refused(self.id))
    }

    pub fn remove_component<C: Builtin>(&mut self) -> Result<(), WorldError> {
        self.world
            .remove_builtin(self.id, C::KIND)
            .map(|_| ())
            .map_err(refused(self.id))
    }

    pub fn component_mut<C: Builtin>(&mut self) -> Result<ComponentMut<'_, C>, WorldError> {
        let object = self.world.object(self.id).ok_or_else(|| gone(self.id))?;
        if !object.has(C::KIND) {
            return Err(missing(C::KIND));
        }
        Ok(ComponentMut {
            world: self.world,
            id: self.id,
            kind: std::marker::PhantomData,
        })
    }

    fn local_transform(&self) -> Transform {
        self.get().local_transform()
    }
}

#[asterune_macros::api(class = "Object", family = "object.frame", read = ObjectRef)]
impl ObjectMut<'_> {
    /// World position and orientation. Descendants follow except for independent bodies. The
    /// character body moves with its character.
    #[api(
        property = "Transform", get = transform, replicate, changed,
        reflect = property("Transform", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_transform(&mut self, transform: Transform) -> Result<(), WorldError> {
        self.world
            .set_object_world_frame(
                self.id,
                "Transform",
                Pose::new(transform.position, transform.rotation),
            )
            .map_err(refused(self.id))
    }

    /// World position in metres. Preserves rotation.
    #[api(
        property = "Position", get = position, changed,
        reflect = property("Position", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_position(&mut self, position: Vec3) -> Result<(), WorldError> {
        let rotation = self.transform().rotation;
        self.world
            .set_object_world_frame(self.id, "Position", Pose::new(position, rotation))
            .map_err(refused(self.id))
    }

    /// World rotation in XYZ Euler angles, in degrees. Preserves position.
    #[api(
        property = "Rotation", get = rotation, changed,
        reflect = property("Rotation", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_rotation(&mut self, degrees: Vec3) -> Result<(), WorldError> {
        finite("Rotation", degrees)?;
        let position = self.position();
        self.world
            .set_object_world_frame(
                self.id,
                "Rotation",
                Pose::new(position, rotation_of(degrees)),
            )
            .map_err(refused(self.id))
    }

    /// Transform relative to the parent object or world space if unparented. This is the transform
    /// stored on disk.
    #[api(
        property = "LocalTransform", get = local_transform, replicate, changed,
        reflect = property("LocalTransform", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_local_transform(&mut self, transform: Transform) -> Result<(), WorldError> {
        self.world
            .set_object_local_frame(
                self.id,
                "LocalTransform",
                Pose::new(transform.position, transform.rotation),
            )
            .map_err(refused(self.id))
    }

    /// Position relative to the parent object. Preserves rotation.
    #[api(
        property = "LocalPosition", get = local_position, changed,
        reflect = property("LocalPosition", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_local_position(&mut self, position: Vec3) -> Result<(), WorldError> {
        let rotation = self.local_transform().rotation;
        self.world
            .set_object_local_frame(self.id, "LocalPosition", Pose::new(position, rotation))
            .map_err(refused(self.id))
    }

    /// Prevents viewport selection in Studio. Saved with the place and ignored at runtime.
    #[api(property = "Locked", get = locked, changed)]
    pub fn set_locked(&mut self, locked: bool) -> Result<(), WorldError> {
        let id = self.id;
        let instances = self.world.instances_mut();
        match instances.get(id).map(|node| node.editor_locked) {
            None => Err(gone(id)),
            Some(current) if current == locked => Ok(()),
            Some(_) => {
                let _ = instances.set_editor_locked(id, locked);
                instances.notify_changed(id, "Locked");
                Ok(())
            }
        }
    }
}

#[asterune_macros::api(class = "Object", family = "object.group", read = ObjectRef)]
impl ObjectMut<'_> {
    /// Moves the group to `transform`, applying the same rigid transformation to all descendant
    /// bodies.
    #[api(method = "PivotTo", args = "targetTransform", parallel = "SerialOnly", reflect = method("PivotTo"))]
    pub fn pivot_to(&mut self, transform: Transform) -> Result<(), WorldError> {
        self.world
            .pivot_object(self.id, Pose::new(transform.position, transform.rotation))
            .map_err(refused(self.id))
    }

    /// Moves the group to `position` without rotating it, then raises it until its parts clear any
    /// overlaps.
    #[api(method = "MoveTo", args = "position", parallel = "SerialOnly", reflect = method("MoveTo"))]
    pub fn move_to(&mut self, position: Vec3) -> Result<(), WorldError> {
        finite("MoveTo", position)?;
        if self.world.move_object_to(self.id, position) {
            Ok(())
        } else {
            Err(WorldError::Invalid {
                property: "MoveTo",
                reason: "the Object is not in the world".into(),
            })
        }
    }

    /// Translates the group by `offset` in world space.
    #[api(method = "TranslateBy", args = "delta", parallel = "SerialOnly", reflect = method("TranslateBy"))]
    pub fn translate_by(&mut self, offset: Vec3) -> Result<(), WorldError> {
        finite("TranslateBy", offset)?;
        let frame = self.transform();
        self.world
            .pivot_object(self.id, Pose::new(frame.position + offset, frame.rotation))
            .map_err(refused(self.id))
    }

    /// Sets the scale relative to the original group size. Updates descendant geometry, collider
    /// dimensions, offsets and joint frames.
    #[api(method = "ScaleTo", args = "newScaleFactor", parallel = "SerialOnly", reflect = method("ScaleTo"))]
    pub fn scale_to(&mut self, scale: f32) -> Result<(), WorldError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(WorldError::Invalid {
                property: "ScaleTo",
                reason: "the scale must be a positive number".into(),
            });
        }
        if self.world.instances_mut().scale_object_to(self.id, scale) {
            self.world.instances_mut().notify_changed(self.id, "Scale");
            Ok(())
        } else {
            Err(gone(self.id))
        }
    }
}

#[asterune_macros::api(class = "Object", family = "object.extent", read = ObjectRef)]
impl ObjectRef<'_> {
    /// Returns the oriented bounding box of this object and its shaped descendants, as a transform
    /// and full dimensions.
    #[api(method = "GetBoundingBox", returns = "(Transform, Vector3)", parallel = "ReadParallel", reflect = method("GetBoundingBox"))]
    pub fn bounding_box(&self) -> Result<(Transform, Vec3), WorldError> {
        let (pose, size) = self
            .world
            .instances()
            .object_bounding_box(self.id)
            .ok_or_else(|| gone(self.id))?;
        Ok((Transform::new(pose.position, pose.rotation), size))
    }

    /// Returns the dimensions of the oriented bounding box.
    #[api(method = "GetExtentsSize", parallel = "ReadParallel", reflect = method("GetExtentsSize"))]
    pub fn extents_size(&self) -> Result<Vec3, WorldError> {
        Ok(self.bounding_box()?.1)
    }

    /// Returns a forward-facing pose for standing on the object or the terrain covering it.
    #[api(method = "GetStandTransform", returns = "Transform", parallel = "ReadParallel", reflect = method("GetStandTransform"))]
    pub fn stand_transform(&self) -> Result<Transform, WorldError> {
        let (feet, yaw) = self.world.stand_on(self.id).ok_or_else(|| gone(self.id))?;
        Ok(Transform::new(feet, crate::world::facing(yaw)))
    }

    /// Returns the group scale relative to its original size. Defaults to 1.
    #[api(method = "GetScale", returns = "number", parallel = "ReadParallel", reflect = method("GetScale"))]
    pub fn get_scale(&self) -> Result<f32, WorldError> {
        Ok(self.object.scale)
    }
}

#[asterune_macros::api(class = "Object", family = "object.contact", read = ObjectRef)]
impl ObjectRef<'_> {
    /// Returns objects currently touching any collider on this object.
    #[api(
        method = "GetTouching", returns = "{ Object }", parallel = "ReadParallel",
        reflect = method("GetTouching")
    )]
    pub fn touching(&self) -> Result<Vec<Handle<Object>>, WorldError> {
        let scene = self.world.scene_id();
        Ok(self
            .world
            .touching_objects(self.id)
            .into_iter()
            .map(|id| Handle::new(scene, id))
            .collect())
    }

    /// Returns contact positions and strengths. Each normal points toward the other object.
    #[api(
        method = "GetContacts",
        returns = "{ ContactPoint }",
        parallel = "ReadParallel"
    )]
    pub fn contacts(&self) -> Result<Vec<Contact>, WorldError> {
        let scene = self.world.scene_id();
        Ok(self
            .world
            .object_contacts(self.id)
            .into_iter()
            .map(|(own, contact)| Contact {
                collider: Handle::new(scene, own),
                other: Handle::new(scene, contact.object1),
                position: contact.position,
                normal: contact.normal,
                impulse: contact.impulse,
            })
            .collect())
    }

    /// Fires on first contact with another object and reports the contact from this object's
    /// perspective.
    #[api(
        event = "Touched",
        args = "otherPart, contact",
        arg_types = "Object, ContactPoint"
    )]
    pub fn touched(
        touch: &crate::world_api::TouchSide,
    ) -> Option<(Handle<crate::world_api::Object>, Contact)> {
        touch.began.then_some((touch.other, touch.contact))
    }

    /// Fires when the last contact with another object ends.
    #[api(
        event = "TouchEnded",
        args = "otherPart, contact",
        arg_types = "Object, ContactPoint"
    )]
    pub fn touch_ended(
        touch: &crate::world_api::TouchSide,
    ) -> Option<(Handle<crate::world_api::Object>, Contact)> {
        (!touch.began).then_some((touch.other, touch.contact))
    }
}

fn csg_refused(operation: &'static str) -> impl Fn(crate::world::CsgError) -> WorldError {
    move |error| match error {
        crate::world::CsgError::Destroyed(id) => gone(id),
        crate::world::CsgError::Refused(reason) => WorldError::Refused { operation, reason },
    }
}

#[asterune_macros::api(class = "Object", family = "object.solid", read = ObjectRef)]
impl ObjectMut<'_> {
    /// Replaces the input objects with a new solid containing their union. The result retains the
    /// original shapes for `Separate`.
    #[api(
        method = "Union",
        args = "others",
        arg_types = "{ Object }",
        returns = "Object",
        parallel = "SerialOnly"
    )]
    pub fn union(&mut self, others: Vec<Handle<Object>>) -> Result<Handle<Object>, WorldError> {
        self.combine(
            crate::instance::geometry::BooleanOp::Union,
            &others,
            "Union",
        )
    }

    /// Returns a new object with the shapes in `others` cut out of this object.
    #[api(
        method = "Subtract",
        args = "others",
        arg_types = "{ Object }",
        returns = "Object",
        parallel = "SerialOnly"
    )]
    pub fn subtract(&mut self, others: Vec<Handle<Object>>) -> Result<Handle<Object>, WorldError> {
        self.combine(
            crate::instance::geometry::BooleanOp::Difference,
            &others,
            "Subtract",
        )
    }

    /// Returns a new object containing only the volume shared with `others`.
    #[api(
        method = "Intersect",
        args = "others",
        arg_types = "{ Object }",
        returns = "Object",
        parallel = "SerialOnly"
    )]
    pub fn intersect(&mut self, others: Vec<Handle<Object>>) -> Result<Handle<Object>, WorldError> {
        self.combine(
            crate::instance::geometry::BooleanOp::Intersection,
            &others,
            "Intersect",
        )
    }

    /// Replaces a combined solid with its original objects and components.
    #[api(method = "Separate", returns = "{ Object }", parallel = "SerialOnly")]
    pub fn separate(&mut self) -> Result<Vec<Handle<Object>>, WorldError> {
        let scene = self.world.scene_id();
        let parts = self
            .world
            .separate_object(self.id)
            .map_err(csg_refused("Separate"))?;
        Ok(parts.into_iter().map(|id| Handle::new(scene, id)).collect())
    }
}

impl ObjectMut<'_> {
    fn combine(
        &mut self,
        op: crate::instance::geometry::BooleanOp,
        others: &[Handle<Object>],
        operation: &'static str,
    ) -> Result<Handle<Object>, WorldError> {
        let others: Vec<InstanceId> = others.iter().map(|handle| handle.id()).collect();
        let scene = self.world.scene_id();
        self.world
            .combine_objects(self.id, op, &others)
            .map(|id| Handle::new(scene, id))
            .map_err(csg_refused(operation))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub collider: Handle<Object>,
    pub other: Handle<Object>,
    pub position: Vec3,
    pub normal: Vec3,
    pub impulse: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigJointInfo {
    pub key: String,
    pub motor: Handle<crate::world_api::Instance>,
}

#[asterune_macros::api(class = "Object", family = "object.rig", read = ObjectRef)]
impl ObjectRef<'_> {
    /// Searches descendants breadth first for a name mapped to `bone`. For example,
    /// `mixamorig:RightHand` matches `RightHand`. Returns nil if no bone matches.
    #[api(
        method = "FindHumanBone", args = "bone", returns = "Object?",
        parallel = "ReadParallel", reflect = method("FindHumanBone")
    )]
    pub fn find_human_bone(&self, bone: String) -> Result<Option<Handle<Object>>, WorldError> {
        let wanted =
            crate::animation::HumanBone::from_name(&bone).ok_or_else(|| WorldError::Invalid {
                property: "FindHumanBone",
                reason: format!("{bone:?} is no bone's name (RightHand, Head, LeftUpperArm…)"),
            })?;
        Ok(self
            .world
            .human_bone(self.id, wanted)
            .map(|id| Handle::new(self.world.scene_id(), id)))
    }

    /// Returns Motor6D joints and their keys in network order. Reports an error if the rig cannot
    /// replicate.
    #[api(
        method = "GetRigJoints",
        returns = "{ RigJointInfo }",
        parallel = "ReadParallel",
        reflect = method("GetRigJoints")
    )]
    pub fn get_rig_joints(&self) -> Result<Vec<RigJointInfo>, WorldError> {
        let rig = self
            .world
            .rig_definition(self.id)
            .map_err(|error| WorldError::Refused {
                operation: "GetRigJoints",
                reason: error.to_string(),
            })?;
        let scene = self.world.scene_id();
        Ok(rig
            .joints
            .into_iter()
            .map(|joint| RigJointInfo {
                key: joint.key,
                motor: Handle::new(scene, joint.motor),
            })
            .collect())
    }
}

#[asterune_macros::api(class = "Object", family = "object.curve", read = ObjectRef)]
impl ObjectRef<'_> {
    /// Returns the curve length in metres.
    #[api(method = "GetCurveLength", returns = "number", parallel = "ReadParallel", reflect = method("GetCurveLength"))]
    pub fn curve_length(&self) -> Result<f32, WorldError> {
        Ok(self.curve_component("GetCurveLength")?.table().length())
    }

    /// Samples the curve at `distance` metres and returns the tangent-aligned frame, scale and
    /// data. Distances wrap on closed curves and clamp to the endpoints on open curves.
    #[api(
        method = "SampleCurve", args = "distance", returns = "(Transform, number, number)",
        parallel = "ReadParallel", reflect = method("SampleCurve")
    )]
    pub fn sample_curve(&self, distance: f32) -> Result<(Transform, f32, f32), WorldError> {
        let distance = finite("SampleCurve", distance)?;
        let sample = self
            .curve_component("SampleCurve")?
            .table()
            .sample(distance)
            .ok_or_else(|| curve_refused("SampleCurve", "its Curve has fewer than two points"))?;
        let frame = self.transform();
        let rotation = frame.rotation * sample.rotation();
        Ok((
            Transform::new(frame.point_to_world(sample.position), rotation),
            sample.scale,
            sample.data,
        ))
    }

    /// Returns the distance along the curve and the corresponding point nearest to `position`.
    #[api(
        method = "GetNearestOnCurve", args = "position", returns = "(number, Vector3)",
        parallel = "ReadParallel", reflect = method("GetNearestOnCurve")
    )]
    pub fn nearest_on_curve(&self, position: Vec3) -> Result<(f32, Vec3), WorldError> {
        let frame = self.transform();
        let (distance, point) = self
            .curve_component("GetNearestOnCurve")?
            .table()
            .nearest(frame.point_to_object(position))
            .ok_or_else(|| curve_refused("GetNearestOnCurve", "its Curve has no points"))?;
        Ok((distance, frame.point_to_world(point)))
    }

    /// Returns local curve points with `Position`, `HandleIn`, `HandleOut`, `Roll`, `Scale` and
    /// `Data`.
    #[api(
        method = "GetCurvePoints", returns = "{ CurvePoint }",
        parallel = "ReadParallel", reflect = method("GetCurvePoints")
    )]
    pub fn curve_points(&self) -> Result<Vec<asterune_geometry::CurvePoint>, WorldError> {
        Ok(self
            .curve_component("GetCurvePoints")?
            .shape()
            .points
            .clone())
    }
}

impl ObjectRef<'_> {
    fn curve_component(
        &self,
        operation: &'static str,
    ) -> Result<&crate::instance::object::Curve, WorldError> {
        self.object
            .curve()
            .ok_or_else(|| curve_refused(operation, "it has no Curve"))
    }
}

fn curve_refused(operation: &'static str, reason: &str) -> WorldError {
    WorldError::Refused {
        operation,
        reason: reason.to_owned(),
    }
}

#[asterune_macros::api(class = "Object", family = "object.curve_edit", read = ObjectRef)]
impl ObjectMut<'_> {
    /// Replaces the local curve points using the format returned by `GetCurvePoints`. Missing
    /// values default to zero except `Scale`, which defaults to 1.
    #[api(
        method = "SetCurvePoints", args = "points", arg_types = "{ CurvePoint }",
        parallel = "SerialOnly", reflect = method("SetCurvePoints")
    )]
    pub fn set_curve_points(
        &mut self,
        points: Vec<asterune_geometry::CurvePoint>,
    ) -> Result<(), WorldError> {
        if points.len() > crate::instance::object::Curve::MAX_POINTS {
            return Err(curve_refused(
                "SetCurvePoints",
                "a curve holds at most 4096 points",
            ));
        }
        let id = self.id;
        if self
            .world
            .object(id)
            .and_then(|object| object.curve())
            .is_none()
        {
            return Err(curve_refused("SetCurvePoints", "it has no Curve"));
        }
        self.world
            .edit_builtin(id, ComponentKind::Curve, "Curve.Points", |object| {
                if let Some(curve) = object.curve_mut() {
                    curve.edit(|shape| shape.points = points);
                }
            })
            .map_err(refused(id))
    }
}

#[asterune_macros::api(class = "Object", family = "object.destructible", read = ObjectRef)]
impl ObjectMut<'_> {
    /// Applies `amount` of damage at `position`, decreasing to zero at `radius` (default
    /// `DamageRadius`). Pieces detach at `Strength`. Returns the total detached, including pieces
    /// that lost support.
    #[api(
        method = "ApplyDamage", args = "position, amount, radius", arg_types = "Vector3, number, number?",
        returns = "number", parallel = "SerialOnly", reflect = method("ApplyDamage")
    )]
    pub fn apply_damage(
        &mut self,
        position: Vec3,
        amount: f32,
        radius: Option<f32>,
    ) -> Result<u32, WorldError> {
        let position = Vec3::new(
            finite("ApplyDamage", position.x)?,
            finite("ApplyDamage", position.y)?,
            finite("ApplyDamage", position.z)?,
        );
        let amount = finite("ApplyDamage", amount)?;
        if let Some(radius) = radius {
            finite("ApplyDamage", radius)?;
        }
        self.destructible("ApplyDamage")?;
        Ok(self
            .world
            .damage_destructible(self.id, position, amount, radius, None))
    }

    /// Detaches all remaining pieces and returns their count.
    #[api(method = "Shatter", returns = "number", parallel = "SerialOnly", reflect = method("Shatter"))]
    pub fn shatter(&mut self) -> Result<u32, WorldError> {
        self.destructible("Shatter")?;
        Ok(self.world.shatter_destructible(self.id))
    }

    /// Returns pieces still attached to the object.
    #[api(method = "GetPieces", returns = "{ Object }", parallel = "SerialOnly", reflect = method("GetPieces"))]
    pub fn pieces(&mut self) -> Result<Vec<Handle<Object>>, WorldError> {
        self.destructible("GetPieces")?;
        let scene = self.world.scene_id();
        Ok(self
            .world
            .destructible_pieces(self.id)
            .into_iter()
            .map(|id| Handle::new(scene, id))
            .collect())
    }
}

impl ObjectMut<'_> {
    fn destructible(&self, operation: &'static str) -> Result<(), WorldError> {
        match self.world.object(self.id) {
            None => Err(gone(self.id)),
            Some(object) if object.destructible().is_none() => Err(WorldError::Refused {
                operation,
                reason: "it has no Destructible".to_owned(),
            }),
            Some(_) => Ok(()),
        }
    }
}

pub trait Builtin: Sized + 'static {
    const KIND: ComponentKind;
    fn of(object: &ObjectComponent) -> Option<&Self>;
    fn of_mut(object: &mut ObjectComponent) -> Option<&mut Self>;
}

macro_rules! builtin {
    ($($ty:ty => $kind:ident, |$o:ident| $get:expr, |$m:ident| $get_mut:expr;)*) => {$(
        impl Builtin for $ty {
            const KIND: ComponentKind = ComponentKind::$kind;
            fn of($o: &ObjectComponent) -> Option<&Self> {
                $get
            }
            fn of_mut($m: &mut ObjectComponent) -> Option<&mut Self> {
                $get_mut
            }
        }
    )*};
}

builtin! {
    Geometry => Geometry, |o| o.geometry.as_ref(), |o| o.geometry.as_mut();
    Renderable => Renderable, |o| o.renderable.as_ref(), |o| o.renderable.as_mut();
    Collider => Collider, |o| o.collider.as_ref(), |o| o.collider.as_mut();
    RigidBody => RigidBody, |o| o.body.as_deref(), |o| o.body.as_deref_mut();
    Climbable => Climbable, |o| o.climbable(), |o| o.extras.as_deref_mut()?.climbable.as_mut();
    LodGroup => LodGroup, |o| o.lod_group(), |o| o.lod_group_mut();
    crate::instance::MovementComponent => Movement, |o| o.movement(), |o| o.movement_mut();
    crate::world_api::WalkMode => WalkMode, |o| o.walk_mode(), |o| o.walk_mode_mut();
    crate::world_api::FallMode => FallMode, |o| o.fall_mode(), |o| o.fall_mode_mut();
    crate::world_api::SwimMode => SwimMode, |o| o.swim_mode(), |o| o.swim_mode_mut();
    crate::world_api::ClimbMode => ClimbMode, |o| o.climb_mode(), |o| o.climb_mode_mut();
    crate::world_api::FlyMode => FlyMode, |o| o.fly_mode(), |o| o.fly_mode_mut();
    Animator => Animator, |o| o.animator(), |o| o.animator_mut();
    Highlight => Highlight, |o| o.highlight(), |o| o.highlight_mut();
    GravityField => GravityField, |o| o.gravity_field(), |o| o.gravity_field_mut();
    Clickable => Clickable, |o| o.clickable(), |o| o.clickable_mut();
    crate::instance::object::ParticleAttractor => ParticleAttractor, |o| o.particle_attractor(), |o| o.particle_attractor_mut();
    crate::instance::object::EntitySpawner => EntitySpawner, |o| o.entity_spawner(), |o| o.entity_spawner_mut();
    crate::instance::object::FogVolume => FogVolume, |o| o.fog_volume(), |o| o.fog_volume_mut();
    crate::instance::object::ReflectionProbe => ReflectionProbe, |o| o.reflection_probe(), |o| o.reflection_probe_mut();
    crate::instance::object::LightProbeVolume => LightProbeVolume, |o| o.light_probe_volume(), |o| o.light_probe_volume_mut();
    crate::instance::object::DecalProjector => DecalProjector, |o| o.decal_projector(), |o| o.decal_projector_mut();
    crate::instance::object::Volume => Volume, |o| o.volume(), |o| o.volume_mut();
    crate::instance::object::ProximityPrompt => ProximityPrompt, |o| o.proximity_prompt(), |o| o.proximity_prompt_mut();
    Trigger => Trigger, |o| o.trigger(), |o| o.trigger_mut();
    NavArea => NavArea, |o| o.nav_area(), |o| o.nav_area_mut();
    crate::instance::object::CameraRig => CameraRig, |o| o.camera_rig(), |o| o.camera_rig_mut();
    crate::instance::object::Follow => Follow, |o| o.follow(), |o| o.follow_mut();
    crate::instance::object::Orbit => Orbit, |o| o.orbit(), |o| o.orbit_mut();
    crate::instance::object::ThirdPerson => ThirdPerson, |o| o.third_person(), |o| o.third_person_mut();
    crate::instance::object::FirstPerson => FirstPerson, |o| o.first_person(), |o| o.first_person_mut();
    crate::instance::object::Dolly => Dolly, |o| o.dolly(), |o| o.dolly_mut();
    crate::instance::object::LookAt => LookAt, |o| o.look_at(), |o| o.look_at_mut();
    crate::instance::object::Composer => Composer, |o| o.composer(), |o| o.composer_mut();
    crate::instance::object::PanTilt => PanTilt, |o| o.pan_tilt(), |o| o.pan_tilt_mut();
    crate::instance::object::CameraCollision => CameraCollision, |o| o.camera_collision(), |o| o.camera_collision_mut();
    crate::instance::object::Confiner => Confiner, |o| o.confiner(), |o| o.confiner_mut();
    crate::instance::object::CameraNoise => CameraNoise, |o| o.camera_noise(), |o| o.camera_noise_mut();
    crate::instance::object::ImpulseSource => ImpulseSource, |o| o.impulse_source(), |o| o.impulse_source_mut();
    crate::instance::object::ImpulseListener => ImpulseListener, |o| o.impulse_listener(), |o| o.impulse_listener_mut();
    crate::instance::object::TrackedPose => TrackedPose, |o| o.tracked_pose(), |o| o.tracked_pose_mut();
    crate::instance::object::Curve => Curve, |o| o.curve(), |o| o.curve_mut();
    crate::instance::object::FollowCurve => FollowCurve, |o| o.follow_curve(), |o| o.follow_curve_mut();
    crate::instance::object::CurveMesh => CurveMesh, |o| o.curve_mesh(), |o| o.curve_mesh_mut();
    crate::instance::object::CurveScatter => CurveScatter, |o| o.curve_scatter(), |o| o.curve_scatter_mut();
    crate::instance::object::CurveTerrain => CurveTerrain, |o| o.curve_terrain(), |o| o.curve_terrain_mut();
    crate::instance::object::TerrainStamp => TerrainStamp, |o| o.terrain_stamp(), |o| o.terrain_stamp_mut();
    crate::instance::object::Water => Water, |o| o.water(), |o| o.water_mut();
    crate::instance::object::Destructible => Destructible, |o| o.destructible(), |o| o.destructible_mut();
    crate::instance::object::TargetGroup => TargetGroup, |o| o.target_group(), |o| o.target_group_mut();
    crate::instance::object::GroupComposer => GroupComposer, |o| o.group_composer(), |o| o.group_composer_mut();
    crate::instance::object::StateDrivenRig => StateDrivenRig, |o| o.state_driven_rig(), |o| o.state_driven_rig_mut();
}

pub struct ComponentRef<'w, C: Builtin> {
    world: &'w World,
    id: InstanceId,
    data: &'w C,
}

impl<C: Builtin> Clone for ComponentRef<'_, C> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<C: Builtin> Copy for ComponentRef<'_, C> {}

impl<'w, C: Builtin> std::ops::Deref for ComponentRef<'w, C> {
    type Target = C;
    fn deref(&self) -> &C {
        self.data
    }
}

impl<'w, C: Builtin> ComponentRef<'w, C> {
    #[doc(hidden)]
    pub fn found(world: &'w World, id: InstanceId) -> Option<Self> {
        Some(Self {
            world,
            id,
            data: C::of(world.object(id)?)?,
        })
    }

    pub fn object(&self) -> Handle<Object> {
        Handle::new(self.world.scene_id(), self.id)
    }

    pub fn id(&self) -> InstanceId {
        self.id
    }

    pub fn data(&self) -> &'w C {
        self.data
    }

    pub(crate) fn world(&self) -> &'w World {
        self.world
    }
}

pub struct ComponentMut<'w, C: Builtin> {
    world: &'w mut World,
    id: InstanceId,
    kind: std::marker::PhantomData<C>,
}

impl<'w, C: Builtin> ComponentMut<'w, C> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self {
            world,
            id,
            kind: std::marker::PhantomData,
        }
    }

    pub fn get(&self) -> ComponentRef<'_, C> {
        ComponentRef::found(self.world, self.id).expect("a ComponentMut's component is there")
    }

    pub(crate) fn world_mut(&mut self) -> &mut World {
        self.world
    }

    pub fn id(&self) -> InstanceId {
        self.id
    }

    pub fn edit<R>(
        &mut self,
        member: &'static str,
        edit: impl FnOnce(&mut C) -> R,
    ) -> Result<R, WorldError> {
        let id = self.id;
        self.world
            .edit_builtin(id, C::KIND, member, |object| {
                edit(C::of_mut(object).expect("the component is there"))
            })
            .map_err(refused(id))
    }
}

pub type GeometryRef<'w> = ComponentRef<'w, Geometry>;
pub type GeometryMut<'w> = ComponentMut<'w, Geometry>;
pub type RenderableRef<'w> = ComponentRef<'w, Renderable>;
pub type RenderableMut<'w> = ComponentMut<'w, Renderable>;
pub type ColliderRef<'w> = ComponentRef<'w, Collider>;
pub type ColliderMut<'w> = ComponentMut<'w, Collider>;
pub type RigidBodyRef<'w> = ComponentRef<'w, RigidBody>;
pub type RigidBodyMut<'w> = ComponentMut<'w, RigidBody>;
pub type LodGroupRef<'w> = ComponentRef<'w, LodGroup>;
pub type LodGroupMut<'w> = ComponentMut<'w, LodGroup>;
pub type AnimatorRef<'w> = ComponentRef<'w, Animator>;
pub type AnimatorMut<'w> = ComponentMut<'w, Animator>;
pub type HighlightRef<'w> = ComponentRef<'w, Highlight>;
pub type HighlightMut<'w> = ComponentMut<'w, Highlight>;
pub type GravityFieldRef<'w> = ComponentRef<'w, GravityField>;
pub type GravityFieldMut<'w> = ComponentMut<'w, GravityField>;
pub type ClickableRef<'w> = ComponentRef<'w, Clickable>;
pub type ClickableMut<'w> = ComponentMut<'w, Clickable>;
pub type TriggerRef<'w> = ComponentRef<'w, Trigger>;
pub type TriggerMut<'w> = ComponentMut<'w, Trigger>;
pub type NavAreaRef<'w> = ComponentRef<'w, NavArea>;
pub type NavAreaMut<'w> = ComponentMut<'w, NavArea>;

macro_rules! setters {
    ($cap:ty { $($(#[$doc:meta])* $name:ident($field:ident: $ty:ty) => $member:literal $(, check $check:expr)?;)* }) => {
        impl ComponentMut<'_, $cap> {$(
            $(#[$doc])*
            pub fn $name(&mut self, value: $ty) -> Result<(), WorldError> {
                $( let value = ($check)(value)?; )?
                self.edit($member, |data| data.$field = value)
            }
        )*}
    };
}

pub(super) use setters;

pub(crate) fn linear(color: Color) -> [f32; 3] {
    color
        .to_array()
        .map(|channel| crate::color::srgb_channel_to_linear(channel.clamp(0.0, 1.0)))
}

fn unit(value: f32) -> Result<f32, WorldError> {
    if value.is_nan() {
        return Err(WorldError::Invalid {
            property: "Transparency",
            reason: "must be a number".into(),
        });
    }
    Ok(value.clamp(0.0, 1.0))
}

pub(super) fn finite_in(
    property: &'static str,
    min: f32,
    max: f32,
) -> impl Fn(f32) -> Result<f32, WorldError> {
    move |value| Ok(finite(property, value)?.clamp(min, max))
}

pub(super) fn finite_size(
    property: &'static str,
    min: f32,
) -> impl Fn(Vec3) -> Result<Vec3, WorldError> {
    move |value| Ok(finite(property, value)?.max(Vec3::splat(min)))
}

pub(super) fn finite_box(
    property: &'static str,
    min: f32,
) -> impl Fn(Vec3) -> Result<[f32; 3], WorldError> {
    move |value| Ok(finite_size(property, min)(value)?.to_array())
}

fn finite_vec(property: &'static str) -> impl Fn(Vec3) -> Result<Vec3, WorldError> {
    move |value| finite(property, value).map(|_| value)
}

fn size_of(property: &'static str) -> impl Fn(Vec3) -> Result<Vec3, WorldError> {
    move |value: Vec3| {
        finite(property, value)?;
        Ok(value.abs().max(Vec3::splat(crate::world::MIN_SIZE)))
    }
}

setters!(Renderable {
    set_transparency(transparency: f32) => "Renderable.Transparency", check unit;
    set_reflectance(reflectance: f32) => "Renderable.Reflectance", check unit;
    set_cast_shadow(cast_shadow: bool) => "Renderable.CastShadow";
    set_visibility_mask(visibility_mask: u32) => "Renderable.VisibilityMask";
});

impl ComponentMut<'_, Renderable> {
    pub fn set_color(&mut self, color: Color) -> Result<(), WorldError> {
        let [r, g, b] = linear(color);
        self.edit("Renderable.Color", |data| data.color = [r, g, b, 1.0])
    }

    pub fn set_material(&mut self, material: Material) -> Result<(), WorldError> {
        self.edit("Renderable.Material", |data| {
            data.material = material.index()
        })
    }

    pub fn set_material_asset(&mut self, set: &str) -> Result<(), WorldError> {
        let set = crate::instance::object::optional_text(set);
        self.edit("Renderable.MaterialAsset", |data| data.material_asset = set)
    }

    pub fn set_material_variant(&mut self, variant: &str) -> Result<(), WorldError> {
        let variant = crate::instance::object::optional_text(variant);
        self.edit("Renderable.MaterialVariant", |data| {
            data.material_variant = variant
        })
    }

    pub fn set_hidden_bones<'a>(
        &mut self,
        bones: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), WorldError> {
        let bones: Vec<&str> = bones.into_iter().collect();
        let bones = crate::instance::object::optional_text(&bones.join(", "));
        self.edit("Renderable.HiddenBones", |data| data.hidden_bones = bones)
    }

    pub fn set_texture(&mut self, texture: &str) -> Result<(), WorldError> {
        let texture = crate::instance::object::optional_text(texture);
        self.edit("Renderable.TextureId", |data| data.texture = texture)
    }

    pub fn set_render_layer(&mut self, layer: RenderLayer) -> Result<(), WorldError> {
        use super::EngineEnum;
        let layer = layer.value() as u8;
        self.edit("Renderable.RenderLayer", |data| data.render_layer = layer)
    }
}

impl ComponentRef<'_, Renderable> {
    pub fn color3(&self) -> Color {
        Color::from_linear(self.color)
    }

    pub fn material_kind(&self) -> Material {
        Material::from_index(self.material)
    }
}

impl ComponentMut<'_, Geometry> {
    pub fn set_size(&mut self, size: Vec3) -> Result<(), WorldError> {
        let size = size_of("Geometry.Size")(size)?;
        let id = self.id;
        self.world
            .set_object_geometry_size(id, size)
            .map_err(refused(id))
    }

    pub fn set_shape(&mut self, shape: Shape) -> Result<(), WorldError> {
        if self.get().data().source.mesh().is_some() {
            return Err(WorldError::Invalid {
                property: "Geometry.Shape",
                reason: crate::instance::object::MESH_SHAPE_REFUSAL.into(),
            });
        }
        self.edit("Geometry.Shape", |data| {
            data.source = GeometrySource::Primitive(shape);
        })
    }

    pub fn set_mesh(&mut self, mesh: crate::world_api::Mesh) -> Result<(), WorldError> {
        let id = self.id;
        self.world
            .set_object_mesh(id, mesh)
            .map_err(csg_refused("SetMesh"))
    }

    pub fn make_editable(&mut self) -> Result<(), WorldError> {
        let id = self.id;
        self.world
            .make_object_editable(id)
            .map_err(csg_refused("MakeEditable"))
    }

    pub fn edit_mesh<T>(
        &mut self,
        edit: impl FnOnce(&mut crate::world_api::Mesh) -> T,
    ) -> Result<T, WorldError> {
        let id = self.id;
        self.world
            .edit_object_mesh(id, edit)
            .map_err(csg_refused("edit the mesh"))
    }
}

impl ComponentRef<'_, Geometry> {
    pub fn mesh(&self) -> Option<&crate::world_api::Mesh> {
        self.source.mesh().map(|geometry| geometry.mesh())
    }

    pub fn vertex_count(&self) -> u32 {
        self.source
            .mesh()
            .map_or(0, |g| g.mesh().vertex_count() as u32)
    }

    pub fn face_count(&self) -> u32 {
        self.source
            .mesh()
            .map_or(0, |g| g.mesh().face_count() as u32)
    }

    pub fn triangle_count(&self) -> u32 {
        self.source.mesh().map_or(0, |g| g.triangle_count() as u32)
    }

    pub fn can_separate(&self) -> bool {
        self.source.mesh().is_some_and(|g| g.can_separate())
    }
}

setters!(Collider {
    set_enabled(enabled: bool) => "Collider.Enabled";
    set_sensor(sensor: bool) => "Collider.Sensor";
    set_can_query(can_query: bool) => "Collider.CanQuery";
    set_can_touch(can_touch: bool) => "Collider.CanTouch";
    set_massless(massless: bool) => "Collider.Massless";
    set_custom_physical_properties(custom_physical_properties: Option<crate::PhysicalProperties>) => "Collider.CustomPhysicalProperties";
    set_surface_velocity(surface_velocity: Vec3) => "Collider.SurfaceVelocity", check finite_vec("SurfaceVelocity");
});

impl ComponentMut<'_, Collider> {
    pub fn set_primitive(&mut self, shape: ColliderShape, size: Vec3) -> Result<(), WorldError> {
        let size = size_of("Collider.Size")(size)?;
        self.edit("Collider.Shape", |data| {
            data.source = ColliderSource::Primitive { shape, size }
        })
    }

    pub fn set_from_geometry(&mut self, fidelity: Fidelity) -> Result<(), WorldError> {
        let has_geometry = self
            .world
            .object(self.id)
            .is_some_and(|object| object.geometry.is_some());
        if !has_geometry {
            return Err(WorldError::Invalid {
                property: "Collider.Source",
                reason: "FromGeometry needs a Geometry on the Object first".to_owned(),
            });
        }
        self.edit("Collider.Fidelity", |data| {
            data.source = ColliderSource::FromGeometry { fidelity }
        })
    }

    pub fn set_material(&mut self, material: Material) -> Result<(), WorldError> {
        self.edit("Collider.Material", |data| data.material = material.index())
    }

    pub fn set_collision_group(&mut self, group: &str) -> Result<(), WorldError> {
        let group = (!group.is_empty() && group != "Default").then(|| std::sync::Arc::from(group));
        self.edit("Collider.CollisionGroup", |data| {
            data.collision_group = group
        })
    }

    pub fn set_friction(&mut self, friction: f32) -> Result<(), WorldError> {
        self.edit("Collider.CustomPhysicalProperties", |data| {
            let current = data.physical_properties();
            data.custom_physical_properties = Some(crate::PhysicalProperties::custom(
                current.density,
                friction,
                current.elasticity,
                current.friction_weight,
                current.elasticity_weight,
            ));
        })
    }

    pub fn set_elasticity(&mut self, elasticity: f32) -> Result<(), WorldError> {
        self.edit("Collider.CustomPhysicalProperties", |data| {
            let current = data.physical_properties();
            data.custom_physical_properties = Some(crate::PhysicalProperties::custom(
                current.density,
                current.friction,
                elasticity,
                current.friction_weight,
                current.elasticity_weight,
            ));
        })
    }
}

setters!(RigidBody {
    set_linear_velocity(linear_velocity: Vec3) => "RigidBody.LinearVelocity", check finite_vec("LinearVelocity");
    set_angular_velocity(angular_velocity: Vec3) => "RigidBody.AngularVelocity", check finite_vec("AngularVelocity");
    set_massless(massless: bool) => "RigidBody.Massless";
    set_mode(mode: BodyMode) => "RigidBody.Mode";
    set_target(target: KinematicTarget) => "RigidBody.Target";
});

impl ComponentMut<'_, RigidBody> {
    pub fn set_gravity_scale(&mut self, scale: f32) -> Result<(), WorldError> {
        if !scale.is_finite() {
            return Err(WorldError::Invalid {
                property: "GravityScale",
                reason: "must be finite".into(),
            });
        }
        let scale = crate::instance::object::finite_gravity_scale(scale);
        self.edit("RigidBody.GravityScale", |data| data.gravity_scale = scale)
    }

    pub fn set_mass(&mut self, mass: Option<f32>) -> Result<(), WorldError> {
        if mass.is_some_and(|mass| !mass.is_finite() || mass <= 0.0) {
            return Err(WorldError::Invalid {
                property: "Mass",
                reason: "must be a positive number".into(),
            });
        }
        self.edit("RigidBody.Mass", |data| data.mass = mass)
    }

    pub fn apply_impulse(&mut self, impulse: Vec3) -> Result<(), WorldError> {
        finite("ApplyImpulse", impulse)?;
        self.world
            .queue_part_impulse(self.id, impulse, None, Vec3::ZERO);
        Ok(())
    }

    pub fn apply_impulse_at_position(
        &mut self,
        impulse: Vec3,
        position: Vec3,
    ) -> Result<(), WorldError> {
        finite("ApplyImpulseAtPosition", impulse)?;
        finite("ApplyImpulseAtPosition", position)?;
        self.world
            .queue_part_impulse(self.id, impulse, Some(position), Vec3::ZERO);
        Ok(())
    }

    pub fn apply_angular_impulse(&mut self, impulse: Vec3) -> Result<(), WorldError> {
        finite("ApplyAngularImpulse", impulse)?;
        self.world
            .queue_part_impulse(self.id, Vec3::ZERO, None, impulse);
        Ok(())
    }

    pub fn set_network_owner(
        &mut self,
        player: Option<crate::world_api::PlayerId>,
    ) -> Result<(), WorldError> {
        server_only(self.world, "SetNetworkOwner")?;
        let owner = match player {
            None => NetworkOwner::Server,
            Some(player) => {
                if self
                    .world
                    .data_model
                    .player_instance(player.get())
                    .is_none()
                {
                    return Err(WorldError::Refused {
                        operation: "SetNetworkOwner",
                        reason: "the player is not in this session".into(),
                    });
                }
                NetworkOwner::Player(player.get())
            }
        };
        self.world
            .set_mechanism_ownership(self.id, owner, NetworkOwnershipRule::Manual)
            .map_err(refused(self.id))
    }

    pub fn set_network_ownership_auto(&mut self) -> Result<(), WorldError> {
        server_only(self.world, "SetNetworkOwnershipAuto")?;
        let owner = self.get().network_owner;
        self.world
            .set_mechanism_ownership(self.id, owner, NetworkOwnershipRule::Automatic)
            .map_err(refused(self.id))
    }
}

impl ComponentRef<'_, RigidBody> {
    pub fn resolved_mass(&self) -> f32 {
        self.world.body_of(self.id).map_or(0.0, |body| body.mass)
    }

    pub fn center_of_mass(&self) -> Vec3 {
        self.world.body_of(self.id).map_or(Vec3::ZERO, |body| {
            body.world.transform_point(body.center_of_mass)
        })
    }

    pub fn velocity_at(&self, position: Vec3) -> Result<Vec3, WorldError> {
        finite("GetVelocityAtPosition", position)?;
        self.world
            .part_velocity_at(self.id, position)
            .ok_or_else(|| gone(self.id))
    }

    pub fn network_owner_player(&self) -> Option<crate::world_api::PlayerId> {
        match self.network_owner {
            NetworkOwner::Server => None,
            NetworkOwner::Player(id) => Some(crate::world_api::PlayerId(id)),
        }
    }

    pub fn network_ownership_auto(&self) -> bool {
        self.ownership_rule == NetworkOwnershipRule::Automatic
    }
}

fn server_only(world: &World, operation: &'static str) -> Result<(), WorldError> {
    if matches!(
        world.data_model.context(),
        crate::datamodel::RuntimeContext::Client
    ) {
        return Err(WorldError::Refused {
            operation,
            reason: "server-only: who is believed about where a body is is the server's decision"
                .into(),
        });
    }
    Ok(())
}

fn range(value: f32) -> Result<f32, WorldError> {
    if value.is_nan() {
        return Err(WorldError::Invalid {
            property: "VisibilityRange",
            reason: "must be a number".into(),
        });
    }
    Ok(value.max(0.0))
}

setters!(LodGroup {
    set_visibility_range(visibility_range: f32) => "LodGroup.VisibilityRange", check range;
    set_mode(mode: u8) => "LodGroup.Mode";
});

setters!(NavArea {
    set_label(label: String) => "NavArea.Label";
    set_pass_through(pass_through: bool) => "NavArea.PassThrough";
});

setters!(Clickable {
    set_max_activation_distance(max_activation_distance: f32) => "Clickable.MaxActivationDistance";
});

setters!(Trigger {
    set_enabled(enabled: bool) => "Trigger.Enabled";
    set_below(below: bool) => "Trigger.Below";
});

impl TriggerRef<'_> {
    pub fn inside(&self) -> Vec<Handle<Object>> {
        self.world
            .inside_trigger(self.id)
            .map(|id| Handle::new(self.world.scene_id(), id))
            .collect()
    }

    pub fn holds(&self, object: Handle<Object>) -> bool {
        self.inside().contains(&object)
    }
}

setters!(GravityField {
    set_enabled(enabled: bool) => "GravityField.Enabled";
    set_strength(strength: f32) => "GravityField.Strength";
    set_radius(radius: f32) => "GravityField.Radius";
    set_direction(direction: [f32; 3]) => "GravityField.Direction";
    set_priority(priority: i32) => "GravityField.Priority";
    set_additive(additive: bool) => "GravityField.Additive";
});

setters!(Highlight {
    set_enabled(enabled: bool) => "Highlight.Enabled";
    set_color(color: [f32; 3]) => "Highlight.Color";
    set_transparency(transparency: f32) => "Highlight.Transparency";
    set_line_thickness(line_thickness: f32) => "Highlight.LineThickness";
    set_fill_color(fill_color: [f32; 3]) => "Highlight.FillColor";
    set_fill_transparency(fill_transparency: f32) => "Highlight.FillTransparency";
    set_always_on_top(always_on_top: bool) => "Highlight.AlwaysOnTop";
});

fn children_with<C: Builtin>(
    world: &World,
    parent: crate::instance::InstanceId,
) -> Vec<Handle<Object>> {
    let scene = world.scene_id();
    world
        .instances()
        .child_ids(parent)
        .iter()
        .copied()
        .filter(|&id| {
            world
                .object(id)
                .is_some_and(|object| C::of(object).is_some())
        })
        .map(|id| Handle::new(scene, id))
        .collect()
}

impl WorldRead<'_> {
    pub fn children_with<C: Builtin, P: Class>(&self, parent: Handle<P>) -> Vec<Handle<Object>> {
        match super::handle::resolve(self.world, parent) {
            Ok(id) => children_with::<C>(self.world, id),
            Err(_) => Vec::new(),
        }
    }
}

impl WorldEdit<'_> {
    pub fn children_with<C: Builtin, P: Class>(&self, parent: Handle<P>) -> Vec<Handle<Object>> {
        match super::handle::resolve(self.world, parent) {
            Ok(id) => children_with::<C>(self.world, id),
            Err(_) => Vec::new(),
        }
    }
}

setters!(Animator {
    set_skeleton_root(skeleton_root: Option<InstanceId>) => "Animator.SkeletonRoot";
});

super::engine_enum::engine_enum! {
    RenderLayer = "RenderLayer", crate::enums::RENDER_LAYERS {
        Default = 0,
        Viewmodel = 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Material(u8);

impl Material {
    pub const PLASTIC: Self = Self(crate::enums::MATERIAL_PLASTIC);
    pub const GLOSSY_PLASTIC: Self = Self::of("GlossyPlastic");
    pub const GLOW: Self = Self(crate::enums::MATERIAL_GLOW);
    pub const RUBBER: Self = Self::of("Rubber");
    pub const GLASS: Self = Self::of("Glass");
    pub const CERAMIC: Self = Self::of("Ceramic");
    pub const PAPER: Self = Self::of("Paper");
    pub const CARDBOARD: Self = Self::of("Cardboard");
    pub const WOOD: Self = Self::of("Wood");
    pub const WOOD_PLANKS: Self = Self::of("WoodPlanks");
    pub const PARQUET: Self = Self::of("Parquet");
    pub const PLYWOOD: Self = Self::of("Plywood");
    pub const BARK: Self = Self::of("Bark");
    pub const CORK: Self = Self::of("Cork");
    pub const WICKER: Self = Self::of("Wicker");
    pub const CONCRETE: Self = Self::of("Concrete");
    pub const BRICK: Self = Self::of("Brick");
    pub const PLASTER: Self = Self::of("Plaster");
    pub const STUCCO: Self = Self::of("Stucco");
    pub const TILES: Self = Self::of("Tiles");
    pub const TERRACOTTA: Self = Self::of("Terracotta");
    pub const ROOF_SHINGLES: Self = Self::of("RoofShingles");
    pub const ASPHALT: Self = Self::of("Asphalt");
    pub const PAVERS: Self = Self::of("Pavers");
    pub const COBBLESTONE: Self = Self::of("Cobblestone");
    pub const MARBLE: Self = Self::of("Marble");
    pub const GRANITE: Self = Self::of("Granite");
    pub const SLATE: Self = Self::of("Slate");
    pub const LIMESTONE: Self = Self::of("Limestone");
    pub const SANDSTONE: Self = Self::of("Sandstone");
    pub const BASALT: Self = Self::of("Basalt");
    pub const ROCK: Self = Self::of("Rock");
    pub const OBSIDIAN: Self = Self::of("Obsidian");
    pub const CRYSTAL: Self = Self::of("Crystal");
    pub const METAL: Self = Self::of("Metal");
    pub const BRUSHED_METAL: Self = Self::of("BrushedMetal");
    pub const CHROME: Self = Self::of("Chrome");
    pub const PAINTED_METAL: Self = Self::of("PaintedMetal");
    pub const CORRUGATED_METAL: Self = Self::of("CorrugatedMetal");
    pub const TREAD_PLATE: Self = Self::of("TreadPlate");
    pub const RUST: Self = Self::of("Rust");
    pub const COPPER: Self = Self::of("Copper");
    pub const GOLD: Self = Self::of("Gold");
    pub const CHAINLINK: Self = Self::of("Chainlink");
    pub const GRASS: Self = Self::of("Grass");
    pub const GROUND: Self = Self::of("Ground");
    pub const MUD: Self = Self::of("Mud");
    pub const SAND: Self = Self::of("Sand");
    pub const GRAVEL: Self = Self::of("Gravel");
    pub const MOSS: Self = Self::of("Moss");
    pub const FOLIAGE: Self = Self::of("Foliage");
    pub const SNOW: Self = Self::of("Snow");
    pub const ICE: Self = Self::of("Ice");
    pub const LAVA: Self = Self::of("Lava");
    pub const HAY: Self = Self::of("Hay");
    pub const THATCH: Self = Self::of("Thatch");
    pub const FABRIC: Self = Self::of("Fabric");
    pub const DENIM: Self = Self::of("Denim");
    pub const WOOL: Self = Self::of("Wool");
    pub const CARPET: Self = Self::of("Carpet");
    pub const LEATHER: Self = Self::of("Leather");
    pub const WATER: Self = Self(crate::enums::MATERIAL_WATER);
    pub const AIR: Self = Self(crate::enums::MATERIAL_AIR);

    const fn of(name: &str) -> Self {
        let table = crate::enums::MATERIALS;
        let mut index = 0;
        while index < table.len() {
            let candidate = table[index].0.as_bytes();
            let wanted = name.as_bytes();
            if candidate.len() == wanted.len() {
                let mut at = 0;
                while at < wanted.len() && candidate[at] == wanted[at] {
                    at += 1;
                }
                if at == wanted.len() {
                    return Self(index as u8);
                }
            }
            index += 1;
        }
        panic!("not a material")
    }

    pub fn named(name: &str) -> Option<Self> {
        crate::enums::MATERIALS
            .iter()
            .position(|(candidate, _)| *candidate == name)
            .map(|index| Self(index as u8))
    }

    pub fn name(self) -> &'static str {
        crate::enums::MATERIALS
            .get(usize::from(self.0))
            .map_or("Plastic", |(name, _)| name)
    }

    pub fn value(self) -> u32 {
        crate::enums::MATERIALS
            .get(usize::from(self.0))
            .map_or(256, |(_, value)| *value)
    }

    pub fn index(self) -> u8 {
        self.0
    }

    #[doc(hidden)]
    pub fn from_index(index: u8) -> Self {
        Self(index)
    }
}
