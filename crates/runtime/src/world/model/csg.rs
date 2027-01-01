use crate::instance::geometry::{self, BooleanOp};
use crate::instance::object::{
    BuiltinComponent, ComponentKind, GeometrySource, ObjectComponent, Pose, Shape,
};
use crate::instance::{ClassId, GeometryComponent, InstanceComponent, InstanceId};
use crate::world::World;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CsgError {
    Destroyed(InstanceId),
    Refused(String),
}

pub(crate) const NO_MESH: &str = "Geometry has no editable mesh; call MakeEditable() first";

impl World {
    fn name_of(&self, id: InstanceId) -> String {
        self.node(id)
            .map(|node| node.name.clone())
            .unwrap_or_default()
    }

    pub fn combine_objects(
        &mut self,
        id: InstanceId,
        op: BooleanOp,
        others: &[InstanceId],
    ) -> Result<InstanceId, CsgError> {
        if others.is_empty() {
            return Err(CsgError::Refused(
                "give it at least one other Object to combine with".into(),
            ));
        }
        let with_geometry =
            |world: &World, id: InstanceId| -> Result<(ObjectComponent, Pose), CsgError> {
                let object = world.object(id).ok_or(CsgError::Destroyed(id))?.clone();
                if object.geometry.is_none() {
                    return Err(CsgError::Refused(format!(
                        "{} has no Geometry to combine",
                        world.name_of(id)
                    )));
                }
                let pose = world.world_pose(id).ok_or(CsgError::Destroyed(id))?;
                Ok((object, pose))
            };
        let (subject, subject_world) = with_geometry(self, id)?;
        let mut operands = Vec::with_capacity(others.len());
        for other in others {
            operands.push(with_geometry(self, *other)?);
        }
        let borrowed: Vec<_> = operands
            .iter()
            .map(|(object, pose)| (object.geometry.as_ref().expect("checked"), *pose))
            .collect();
        let combined = geometry::combine(
            (subject.geometry.as_ref().expect("checked"), subject_world),
            &borrowed,
            op,
            None,
        )
        .map_err(|error| CsgError::Refused(error.to_string()))?;

        let solid_world = Pose::new(
            subject_world.position + subject_world.rotation * combined.offset,
            subject_world.rotation,
        );
        let mut records = vec![geometry::record_operand(
            &subject,
            subject_world,
            solid_world,
            &self.name_of(id),
        )];
        for ((object, pose), other) in operands.iter().zip(others) {
            records.push(geometry::record_operand(
                object,
                *pose,
                solid_world,
                &self.name_of(*other),
            ));
        }

        let parent = self.node(id).and_then(|node| node.parent);
        let name = self.name_of(id);
        let created = self.create_object(&name);
        let mut solid = subject.clone();
        solid.in_world = false;
        let geometry = solid.geometry.as_mut().expect("checked");
        geometry.size = combined.size;
        let mut mesh = GeometryComponent::from_mesh(combined.mesh);
        mesh.operands = records;
        geometry.source = GeometrySource::Mesh(Box::new(mesh));
        self.place_fresh_object(created, solid, solid_world);
        if let Some(parent) = parent {
            let _ = self.instances_mut().set_parent(created, Some(parent));
        }
        for gone in std::iter::once(id).chain(others.iter().copied()) {
            let _ = self.instances_mut().destroy(gone);
        }
        Ok(created)
    }

    fn place_fresh_object(&mut self, id: InstanceId, object: ObjectComponent, world: Pose) {
        for kind in ComponentKind::ALL {
            if let Some(builtin) = object.get(kind) {
                let _ = self.instances_mut().add_builtin(id, builtin);
            }
        }
        let _ = self.instances_mut().set_world_frame(id, world);
    }

    pub fn separate_object(&mut self, id: InstanceId) -> Result<Vec<InstanceId>, CsgError> {
        let records = {
            let object = self.object(id).ok_or(CsgError::Destroyed(id))?;
            match object.geometry.as_ref().and_then(|g| g.source.mesh()) {
                Some(mesh) if mesh.can_separate() => mesh.operands.clone(),
                _ => {
                    return Err(CsgError::Refused(
                        "cannot separate: Object has no CSG history from Union, Subtract, or \
                         Intersect"
                            .into(),
                    ));
                }
            }
        };
        let solid_world = self.world_pose(id).ok_or(CsgError::Destroyed(id))?;
        let parent = self.node(id).and_then(|node| node.parent);
        let mut restored = Vec::with_capacity(records.len());
        for record in &records {
            let Some(object) = record.restore_object() else {
                continue;
            };
            let created = self.create_object(&record.name);
            let world = solid_world.mul(object.frame);
            self.place_fresh_object(created, object, world);
            if let Some(parent) = parent {
                let _ = self.instances_mut().set_parent(created, Some(parent));
            }
            restored.push(created);
        }
        let _ = self.instances_mut().destroy(id);
        Ok(restored)
    }

    pub fn make_object_editable(&mut self, id: InstanceId) -> Result<(), CsgError> {
        let geometry = self
            .object(id)
            .ok_or(CsgError::Destroyed(id))?
            .geometry
            .clone()
            .ok_or_else(|| CsgError::Refused("the Object has no Geometry".into()))?;
        let shape = match geometry.source {
            GeometrySource::Mesh(_) => return Ok(()),
            GeometrySource::Primitive(shape) => shape,
            GeometrySource::Asset(_) => {
                return Err(CsgError::Refused(
                    "a mesh named by asset is drawn, not held: it cannot be edited".into(),
                ));
            }
        };
        let mesh = GeometryComponent::from_shape(shape, geometry.size);
        self.edit_builtin(id, ComponentKind::Geometry, "Geometry.Mesh", |object| {
            if let Some(geometry) = object.geometry.as_mut() {
                geometry.source = GeometrySource::Mesh(Box::new(mesh));
            }
        })
        .map_err(|_| CsgError::Destroyed(id))
    }

    pub fn set_object_mesh(
        &mut self,
        id: InstanceId,
        mesh: geometry::EditableMesh,
    ) -> Result<(), CsgError> {
        if mesh.face_count() == 0 {
            return Err(CsgError::Refused(
                geometry::GeometryError::Empty.to_string(),
            ));
        }
        if mesh.triangle_count() > geometry::TRIANGLE_BUDGET {
            return Err(CsgError::Refused(
                geometry::GeometryError::TooLarge {
                    triangles: mesh.triangle_count(),
                    budget: geometry::TRIANGLE_BUDGET,
                }
                .to_string(),
            ));
        }
        let object = self.object(id).ok_or(CsgError::Destroyed(id))?;
        if object.geometry.is_none() {
            return Err(CsgError::Refused("the Object has no Geometry".into()));
        }
        let world = self.world_pose(id).ok_or(CsgError::Destroyed(id))?;
        let offset = self
            .edit_builtin(id, ComponentKind::Geometry, "Geometry.Mesh", |object| {
                let geometry = object.geometry.as_mut().expect("checked");
                if geometry.source.mesh().is_none() {
                    geometry.source = GeometrySource::Mesh(Box::new(
                        GeometryComponent::from_shape(Shape::Block, geometry.size),
                    ));
                }
                geometry::fit_geometry_to_mesh(geometry, mesh)
            })
            .map_err(|_| CsgError::Destroyed(id))?
            .map_err(|error| CsgError::Refused(error.to_string()))?;
        if offset != glam::Vec3::ZERO {
            let moved = Pose::new(world.position + world.rotation * offset, world.rotation);
            let _ = self.set_object_world_frame(id, "Transform", moved);
        }
        self.instances_mut().notify_changed(id, "Geometry.Size");
        Ok(())
    }

    pub fn edit_object_mesh<T>(
        &mut self,
        id: InstanceId,
        edit: impl FnOnce(&mut geometry::EditableMesh) -> T,
    ) -> Result<T, CsgError> {
        let object = self.object(id).ok_or(CsgError::Destroyed(id))?;
        if object
            .geometry
            .as_ref()
            .and_then(|g| g.source.mesh())
            .is_none()
        {
            return Err(CsgError::Refused(NO_MESH.into()));
        }
        self.edit_builtin(id, ComponentKind::Geometry, "Geometry.Mesh", |object| {
            let mesh = object
                .geometry
                .as_mut()
                .and_then(|geometry| geometry.source.mesh_mut())
                .expect("checked");
            mesh.edit(edit)
        })
        .map_err(|_| CsgError::Destroyed(id))
    }

    pub fn set_object_geometry_size(
        &mut self,
        id: InstanceId,
        size: glam::Vec3,
    ) -> Result<(), crate::world::ObjectEditError> {
        self.edit_builtin(id, ComponentKind::Geometry, "Geometry.Size", |object| {
            if let Some(geometry) = object.geometry.as_mut() {
                geometry.size = if geometry.shape() == Some(crate::instance::object::Shape::Ball) {
                    glam::Vec3::splat(size.max_element())
                } else {
                    size
                };
            }
        })
    }

    pub fn create_object_with(
        &mut self,
        name: &str,
        components: Vec<BuiltinComponent>,
    ) -> InstanceId {
        let id = self.create_object(name);
        for builtin in components {
            let _ = self.instances_mut().add_builtin(id, builtin);
        }
        debug_assert!(matches!(
            self.node(id).map(|node| (&node.class, &node.component)),
            Some((ClassId::Object, InstanceComponent::Object(_)))
        ));
        id
    }
}
