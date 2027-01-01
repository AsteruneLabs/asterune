use crate::instance::object::{BuiltinComponent, ComponentKind, ObjectComponent, Pose};
use crate::instance::{BuiltinError, ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::world::model::World;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectEditError {
    Destroyed,
    NotFinite(&'static str),
    Missing(ComponentKind),
    Refused(String),
}

impl std::fmt::Display for ObjectEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Destroyed => f.write_str("Object is destroyed"),
            Self::NotFinite(property) => write!(f, "{property} must be finite"),
            Self::Missing(kind) => write!(f, "the Object has no {}", kind.name()),
            Self::Refused(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ObjectEditError {}

impl From<BuiltinError> for ObjectEditError {
    fn from(error: BuiltinError) -> Self {
        match error {
            BuiltinError::Missing => Self::Destroyed,
            BuiltinError::Absent(kind) => Self::Missing(kind),
            other => Self::Refused(other.to_string()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderMotion {
    pub pose: Pose,
    pub linear: glam::Vec3,
    pub angular: glam::Vec3,
    pub pushable: Option<f32>,
}

pub const MIN_SIZE: f32 = 0.001;

impl World {
    pub fn physics_scene(&self) -> parking_lot::RwLockReadGuard<'_, crate::physics::PhysicsScene> {
        {
            let scene = self.physics_scene.read_recursive();
            if scene.is_current(self.instances()) {
                return scene;
            }
        }
        self.physics_scene.write().sync(self.instances());
        self.physics_scene.read_recursive()
    }

    pub fn body_of(&self, id: InstanceId) -> Option<crate::physics::BodyDesc> {
        self.physics_scene().body_of(self.instances(), id).cloned()
    }

    pub fn is_loose(&self, id: InstanceId) -> bool {
        self.body_of(id).is_some_and(|body| body.dynamic())
    }

    pub fn collider_motion(&self, id: InstanceId) -> Option<ColliderMotion> {
        let pose = self.world_pose(id)?;
        let scene = self.physics_scene();
        let collider = scene.collider(id);
        let body = scene.body_of(self.instances(), id);
        let (linear, angular) = body.map_or((glam::Vec3::ZERO, glam::Vec3::ZERO), |body| {
            let center = body.world.transform_point(body.center_of_mass);
            (
                body.linear_velocity + body.angular_velocity.cross(pose.position - center),
                body.angular_velocity,
            )
        });
        let pushable = body.filter(|body| body.dynamic()).and_then(|body| {
            collider
                .filter(|collider| collider.solid && !collider.massless)
                .map(|_| body.mass)
        });
        Some(ColliderMotion {
            pose,
            linear,
            angular,
            pushable,
        })
    }

    pub fn create_object(&mut self, name: &str) -> InstanceId {
        self.instances_mut().allocate(
            ClassId::Object,
            name,
            InstanceComponent::Object(ObjectComponent::default()),
        )
    }

    pub fn object(&self, id: InstanceId) -> Option<&ObjectComponent> {
        self.instances().object(id)
    }

    pub fn object_mut(&mut self, id: InstanceId) -> Option<&mut ObjectComponent> {
        self.instances_mut().object_mut(id)
    }

    pub fn spawn(&mut self, spec: crate::world_api::ObjectSpec) -> InstanceId {
        let root = self.world_root_id();
        self.spawn_under(spec, root)
    }

    pub fn spawn_under(
        &mut self,
        spec: crate::world_api::ObjectSpec,
        parent: InstanceId,
    ) -> InstanceId {
        let mut scene = crate::world_api::WorldEdit::new(self);
        let parent: crate::world_api::Handle<crate::world_api::Instance> =
            crate::world_api::Handle::new(scene.id(), parent);
        scene
            .spawn(spec, parent)
            .expect("an Object can be made under any Instance that holds one")
            .id()
    }

    pub fn world_object(&self, id: InstanceId) -> Option<&ObjectComponent> {
        self.object(id).filter(|object| object.in_world)
    }

    pub fn objects(&self) -> impl Iterator<Item = (InstanceId, &ObjectComponent)> {
        self.instances().world_objects()
    }

    pub fn world_pose(&self, id: InstanceId) -> Option<Pose> {
        self.instances().world_pose(id)
    }

    pub fn delete_objects(&mut self, ids: &[InstanceId]) {
        for id in ids {
            let _ = self.instances_mut().destroy(*id);
        }
    }

    fn journaled(
        &mut self,
        id: InstanceId,
        key: &'static str,
        edit: impl FnOnce(&mut World) -> Result<(), ObjectEditError>,
    ) -> Result<(), ObjectEditError> {
        let before = self.instances().event_count();
        edit(self)?;
        let instances = self.instances_mut();
        if !instances.changed_since(before, id, key) {
            instances.notify_changed(id, key);
        }
        Ok(())
    }

    pub fn set_object_world_frame(
        &mut self,
        id: InstanceId,
        key: &'static str,
        world: Pose,
    ) -> Result<(), ObjectEditError> {
        if !world.is_finite() {
            return Err(ObjectEditError::NotFinite(key));
        }
        self.journaled(id, key, |this| {
            this.place(id, |arena| arena.set_world_frame(id, world.settled()))
                .then_some(())
                .ok_or(ObjectEditError::Destroyed)
        })
    }

    pub fn set_object_local_frame(
        &mut self,
        id: InstanceId,
        key: &'static str,
        local: Pose,
    ) -> Result<(), ObjectEditError> {
        if !local.is_finite() {
            return Err(ObjectEditError::NotFinite(key));
        }
        self.journaled(id, key, |this| {
            this.place(id, |arena| arena.set_local_frame(id, local.settled()))
                .then_some(())
                .ok_or(ObjectEditError::Destroyed)
        })
    }

    pub(super) fn place(
        &mut self,
        id: InstanceId,
        write: impl FnOnce(&mut InstanceArena) -> bool,
    ) -> bool {
        let before = self
            .controller_root(id)
            .filter(|root| *root != id)
            .and_then(|_| self.world_pose(id));
        if !write(self.instances_mut()) {
            return false;
        }
        if let (Some(before), Some(after)) = (before, self.world_pose(id))
            && before != after
        {
            self.instances_mut()
                .move_bodies_below(id, after.mul(before.inverse()));
        }
        self.teleport_movement_from(id);
        true
    }

    pub fn move_object_to(&mut self, id: InstanceId, position: glam::Vec3) -> bool {
        let moved = self.instances_mut().move_object_to(id, position);
        if moved {
            self.teleport_movement_from(id);
        }
        moved
    }

    pub fn pivot_object(&mut self, id: InstanceId, world: Pose) -> Result<(), ObjectEditError> {
        if !world.is_finite() {
            return Err(ObjectEditError::NotFinite("Transform"));
        }
        self.journaled(id, "Transform", |this| {
            if !this.instances_mut().pivot_to(id, world.settled()) {
                return Err(ObjectEditError::Destroyed);
            }
            this.teleport_movement_from(id);
            Ok(())
        })
    }

    pub fn edit_builtin<R>(
        &mut self,
        id: InstanceId,
        kind: ComponentKind,
        key: &'static str,
        edit: impl FnOnce(&mut ObjectComponent) -> R,
    ) -> Result<R, ObjectEditError> {
        let object = self.object(id).ok_or(ObjectEditError::Destroyed)?;
        if !object.has(kind) {
            return Err(ObjectEditError::Missing(kind));
        }
        let mut result = None;
        self.journaled(id, key, |this| {
            result = this.instances_mut().edit_builtin(id, kind, edit);
            result
                .is_some()
                .then_some(())
                .ok_or(ObjectEditError::Destroyed)
        })?;
        result.ok_or(ObjectEditError::Destroyed)
    }

    pub fn add_builtin(
        &mut self,
        id: InstanceId,
        builtin: BuiltinComponent,
    ) -> Result<u64, ObjectEditError> {
        let kind = builtin.kind();
        let stamp = self.instances_mut().add_builtin(id, builtin)?;
        if kind == ComponentKind::Movement {
            for mode in [
                ComponentKind::WalkMode,
                ComponentKind::FallMode,
                ComponentKind::SwimMode,
                ComponentKind::ClimbMode,
            ] {
                if !self.instances().builtin_kinds(id).contains(&mode) {
                    let _ = self
                        .instances_mut()
                        .add_builtin(id, BuiltinComponent::default_of(mode));
                }
            }
        }
        Ok(stamp)
    }

    pub fn remove_builtin(
        &mut self,
        id: InstanceId,
        kind: ComponentKind,
    ) -> Result<BuiltinComponent, ObjectEditError> {
        if kind == ComponentKind::Movement && self.instances().builtin_kinds(id).contains(&kind) {
            for mode in [
                ComponentKind::WalkMode,
                ComponentKind::FallMode,
                ComponentKind::SwimMode,
                ComponentKind::ClimbMode,
                ComponentKind::FlyMode,
            ] {
                let _ = self.instances_mut().remove_builtin(id, mode);
            }
        }
        Ok(self.instances_mut().remove_builtin(id, kind)?)
    }

    fn teleport_movement_from(&mut self, id: InstanceId) {
        let movement = if self.controller(id).is_some() {
            id
        } else {
            match self.instances().parent_object(id) {
                Some(parent)
                    if self.controller(parent).is_some()
                        && self.controller_root(parent) == Some(id) =>
                {
                    parent
                }
                _ => return,
            }
        };
        if let Some(component) = self.controller_mut(movement) {
            component.runtime.teleport = None;
            component.runtime.placed = true;
        }
    }

    pub fn set_mechanism_ownership(
        &mut self,
        id: InstanceId,
        owner: crate::world::NetworkOwner,
        rule: crate::world::NetworkOwnershipRule,
    ) -> Result<(), ObjectEditError> {
        let body = self
            .instances()
            .owning_body(id)
            .ok_or(ObjectEditError::Missing(ComponentKind::RigidBody))?;
        let members = self.mechanism_bodies(body);
        for member in members {
            let _ = self
                .instances_mut()
                .edit_builtin(member, ComponentKind::RigidBody, |object| {
                    if let Some(body) = object.body.as_mut() {
                        body.network_owner = owner;
                        body.ownership_rule = rule;
                        body.owner_cooldown = 0.0;
                    }
                });
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Drawable<'a> {
    pub id: InstanceId,
    pub object: &'a ObjectComponent,
    pub world: Pose,
    pub geometry: &'a crate::instance::object::Geometry,
    pub renderable: &'a crate::instance::object::Renderable,
}

impl<'a> Drawable<'a> {
    pub fn size(&self) -> glam::Vec3 {
        self.geometry.size * self.object.pose_scale
    }

    pub fn shape(&self) -> crate::instance::object::Shape {
        self.geometry
            .shape()
            .unwrap_or(crate::instance::object::Shape::Block)
    }

    pub fn mesh(&self) -> Option<&'a crate::instance::GeometryComponent> {
        self.geometry.source.mesh()
    }

    pub fn bounds(&self) -> crate::world::Aabb {
        crate::world::collision::collision_bounds_of(self.world, self.geometry.size)
    }
}

impl World {
    pub fn drawable(&self, id: InstanceId) -> Option<Drawable<'_>> {
        let object = self.world_object(id)?;
        drawable_of(self, id, object)
    }

    pub fn drawables(&self) -> impl Iterator<Item = Drawable<'_>> {
        self.objects()
            .filter_map(move |(id, object)| drawable_of(self, id, object))
    }

    pub fn object_box(&self, id: InstanceId) -> Option<(Pose, glam::Vec3)> {
        let object = self.world_object(id)?;
        if object.geometry.is_none() && object.collider.is_none() {
            return None;
        }
        Some((self.world_pose(id)?, object.size()))
    }

    pub fn object_aabb(&self, id: InstanceId) -> Option<crate::world::Aabb> {
        let Some((pose, size)) = self.object_box(id) else {
            return self
                .curve_aabb(id)
                .or_else(|| self.stamp_aabb(id))
                .or_else(|| self.lake_aabb(id));
        };
        let shape = self
            .object(id)
            .and_then(|object| object.geometry.as_ref())
            .and_then(|geometry| geometry.shape())
            .unwrap_or(crate::instance::object::Shape::Block);
        Some(crate::world::collision::collision_bounds(
            pose.position,
            pose.rotation,
            size,
            shape,
        ))
    }

    pub fn curve_samples(
        &self,
        id: InstanceId,
        pieces: usize,
    ) -> Option<Vec<asterune_geometry::CurveSample>> {
        let curve = self.object(id)?.curve()?;
        let pose = self.world_pose(id)?;
        let table = curve.table();
        let pieces = pieces.max(1);
        (0..=pieces)
            .map(|piece| {
                let mut sample = table.sample(table.length() * piece as f32 / pieces as f32)?;
                sample.position = pose.position + pose.rotation * sample.position;
                sample.tangent = pose.rotation * sample.tangent;
                sample.normal = pose.rotation * sample.normal;
                Some(sample)
            })
            .collect()
    }

    fn stamp_aabb(&self, id: InstanceId) -> Option<crate::world::Aabb> {
        let size = self.object(id)?.terrain_stamp()?.size;
        let pose = self.world_pose(id)?;
        let forward = pose.rotation * glam::Vec3::Z;
        Some(crate::world::collision::collision_bounds(
            pose.position + glam::Vec3::Y * size.y * 0.5,
            glam::Quat::from_rotation_y(forward.x.atan2(forward.z)),
            size,
            crate::instance::object::Shape::Block,
        ))
    }

    fn lake_aabb(&self, id: InstanceId) -> Option<crate::world::Aabb> {
        let surface = &self.waters().body(id)?.surface;
        (!surface.endless && surface.min.is_finite() && surface.min.cmplt(surface.max).any())
            .then_some(crate::world::Aabb {
                min: surface.min,
                max: surface.max,
            })
    }

    fn curve_aabb(&self, id: InstanceId) -> Option<crate::world::Aabb> {
        let curve = self.object(id)?.curve()?;
        let pose = self.world_pose(id)?;
        let table = curve.table();
        let points = table.polyline((table.length() / 256.0).max(0.05));
        let mut bounds = crate::world::Aabb {
            min: glam::Vec3::splat(f32::INFINITY),
            max: glam::Vec3::splat(f32::NEG_INFINITY),
        };
        for local in points {
            let at = pose.position + pose.rotation * local;
            bounds.min = bounds.min.min(at);
            bounds.max = bounds.max.max(at);
        }
        bounds.min.is_finite().then_some(bounds)
    }

    pub fn carrier(&self, id: InstanceId) -> Option<&crate::instance::object::RigidBody> {
        let instances = self.instances();
        let body = instances.owning_body(id)?;
        instances.object(body)?.body.as_deref()
    }

    pub fn is_fixed(&self, id: InstanceId) -> bool {
        use crate::instance::object::{BodyMode, KinematicTarget};
        self.carrier(id).is_none_or(|body| {
            body.mode == BodyMode::Kinematic && body.target != KinematicTarget::Rig
        })
    }

    pub fn is_rig_driven(&self, id: InstanceId) -> bool {
        self.carrier(id).is_some_and(|body| {
            body.mode == crate::instance::object::BodyMode::Kinematic
                && body.target == crate::instance::object::KinematicTarget::Rig
        })
    }
}

fn drawable_of<'a>(
    world: &'a World,
    id: InstanceId,
    object: &'a ObjectComponent,
) -> Option<Drawable<'a>> {
    if !object.renderable.as_ref()?.visible {
        return None;
    }
    Some(Drawable {
        id,
        object,
        world: world.world_pose(id)?,
        geometry: object.geometry.as_ref()?,
        renderable: object.renderable.as_ref()?,
    })
}
