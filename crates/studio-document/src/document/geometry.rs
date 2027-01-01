use anyhow::{Result, anyhow};
use asterune_game_core::World;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::geometry::{self, combine, record_operand};
use asterune_game_core::instance::object::{ComponentKind, GeometrySource, ObjectComponent, Pose};
use asterune_game_core::instance::{
    BooleanOp, ClassId, EditableMesh, GeometryComponent, InstanceArena, InstanceComponent,
    InstanceId,
};

use super::Document;
use crate::text::{Policy, tr};

pub fn mesh_of(arena: &InstanceArena, id: InstanceId) -> Option<&EditableMesh> {
    geometry_of(arena, id).map(GeometryComponent::mesh)
}

pub fn geometry_of(arena: &InstanceArena, id: InstanceId) -> Option<&GeometryComponent> {
    arena.object(id)?.geometry.as_ref()?.source.mesh()
}

pub fn object_of(arena: &InstanceArena, id: InstanceId) -> Option<&ObjectComponent> {
    arena.object(id).filter(|object| object.geometry.is_some())
}

pub(super) fn place_object(
    arena: &mut InstanceArena,
    object: &ObjectComponent,
    world: Pose,
    parent: Option<InstanceId>,
    name: &str,
) -> Result<InstanceId> {
    let id = arena.allocate(
        ClassId::Object,
        name,
        InstanceComponent::Object(ObjectComponent::default()),
    );
    for kind in ComponentKind::ALL {
        if let Some(builtin) = object.get(kind) {
            arena
                .add_builtin(id, builtin)
                .map_err(|error| anyhow!("{error}"))?;
        }
    }
    arena
        .set_parent(id, parent)
        .map_err(|error| anyhow!("{error:?}"))?;
    arena.set_world_frame(id, world);
    Ok(id)
}

pub(super) fn in_world<T>(
    arena: &mut InstanceArena,
    edit: impl FnOnce(&mut World) -> Result<T>,
) -> Result<T> {
    let instances = std::mem::take(arena);
    let mut world = World::from_instance_arena(RuntimeContext::Studio, instances)
        .map_err(|error| anyhow!("{error:?}"))?;
    let result = edit(&mut world);
    *arena = world.data_model.instances;
    result
}

impl<P: Policy> Document<P> {
    pub fn combine_selection(&mut self, op: BooleanOp) -> Result<InstanceId> {
        let prepared = self.prepare_combine(op)?;
        let combined = prepared.compute()?;
        self.apply_combine(prepared, combined)
    }

    pub fn prepare_combine(&self, op: BooleanOp) -> Result<PreparedCombine> {
        let ids: Vec<InstanceId> = self.selection().collect();
        let parts: Vec<InstanceId> = ids
            .iter()
            .copied()
            .filter(|id| object_of(self.arena(), *id).is_some())
            .collect();
        if parts.len() < 2 {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "modeling.messages.select_target_object_then_least_one_subtracting"
                )
            ));
        }
        let with_pose = |id: InstanceId| -> Option<(ObjectComponent, Pose)> {
            Some((
                object_of(self.arena(), id)?.clone(),
                self.arena().world_pose(id)?,
            ))
        };
        let subject = with_pose(parts[0]).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(P, "modeling.errors.first_selected_instance_must_object")
            )
        })?;
        let operands: Vec<(ObjectComponent, Pose)> =
            parts[1..].iter().filter_map(|id| with_pose(*id)).collect();
        let handles = parts
            .iter()
            .filter_map(|id| self.arena().node_handle(*id))
            .collect();
        Ok(PreparedCombine {
            op,
            parts,
            handles,
            subject,
            operands,
        })
    }

    pub fn apply_combine(
        &mut self,
        prepared: PreparedCombine,
        combined: geometry::Combined,
    ) -> Result<InstanceId> {
        let PreparedCombine {
            op,
            parts,
            handles,
            subject,
            operands,
        } = prepared;
        let unchanged = handles.len() == parts.len()
            && parts.iter().zip(&handles).all(|(id, handle)| {
                self.arena()
                    .node_handle(*id)
                    .is_some_and(|now| std::sync::Arc::ptr_eq(&now, handle))
            })
            && std::iter::once(&subject.1)
                .chain(operands.iter().map(|(_, pose)| pose))
                .zip(&parts)
                .all(|(then, id)| self.arena().world_pose(*id) == Some(*then));
        if !unchanged {
            return Err(anyhow!(
                "{}",
                tr!(P, "modeling.errors.objects_changed_while_combining")
            ));
        }
        let (subject_object, subject_world) = subject;
        let solid_world = Pose::new(
            subject_world.position + subject_world.rotation * combined.offset,
            subject_world.rotation,
        );
        let name_of = |id: InstanceId| {
            self.arena()
                .get(id)
                .map(|node| node.name.clone())
                .unwrap_or_default()
        };
        let mut records = vec![record_operand(
            &subject_object,
            subject_world,
            solid_world,
            &name_of(parts[0]),
        )];
        for ((object, world), id) in operands.iter().zip(&parts[1..]) {
            records.push(record_operand(object, *world, solid_world, &name_of(*id)));
        }
        let name = self
            .arena()
            .get(parts[0])
            .map(|node| node.name.clone())
            .unwrap_or_else(|| op_name(op).to_owned());
        let parent = self.arena().get(parts[0]).and_then(|node| node.parent);
        let label = format!("{} {name}", op_verb(op));
        let mut solid = subject_object;
        {
            let geometry = solid.geometry.as_mut().expect("an operand has Geometry");
            geometry.size = combined.size;
            let mut mesh = GeometryComponent::from_mesh(combined.mesh);
            mesh.operands = records;
            geometry.source = GeometrySource::Mesh(Box::new(mesh));
        }

        self.batched(label.clone(), |document| {
            let id = document.edit(label.clone(), |arena| {
                place_object(arena, &solid, solid_world, parent, &name)
            })?;
            document.delete(parts.clone())?;
            document.set_selection([id]);
            Ok(id)
        })
    }

    pub fn separate(&mut self, id: InstanceId) -> Result<Vec<InstanceId>> {
        let records = match geometry_of(self.arena(), id) {
            Some(geometry) if geometry.can_separate() => geometry.operands.clone(),
            Some(_) => {
                return Err(anyhow!(
                    "Object has no CSG history; only results of Union, Subtract, or Intersect \
                     can be separated"
                ));
            }
            None => {
                return Err(anyhow!(
                    "{}",
                    tr!(P, "modeling.labels.expected_object_mesh")
                ));
            }
        };
        let parent = self.arena().get(id).and_then(|node| node.parent);
        let solid_world = self
            .arena()
            .world_pose(id)
            .ok_or_else(|| anyhow!("{}", tr!(P, "modeling.labels.expected_object_mesh")))?;

        self.batched("Separate", |document| {
            let restored = document.edit("Separate", |arena| {
                let mut restored = Vec::with_capacity(records.len());
                for record in &records {
                    let Some(object) = record.restore_object() else {
                        continue;
                    };
                    let world = solid_world.mul(object.frame);
                    restored.push(place_object(arena, &object, world, parent, &record.name)?);
                }
                Ok(restored)
            })?;
            document.delete([id])?;
            document.set_selection(restored.clone());
            Ok(restored)
        })
    }

    pub fn make_editable(&mut self, id: InstanceId) -> Result<InstanceId> {
        let Some(object) = object_of(self.arena(), id) else {
            return Err(anyhow!("{}", tr!(P, "modeling.labels.expected_object")));
        };
        if object
            .geometry
            .as_ref()
            .is_some_and(|geometry| geometry.source.mesh().is_some())
        {
            return Ok(id);
        }
        let name = self
            .arena()
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_default();
        self.edit(format!("Make {name} editable"), |arena| {
            in_world(arena, |world| {
                world
                    .make_object_editable(id)
                    .map_err(|error| anyhow!("{error:?}"))
            })
        })?;
        Ok(id)
    }

    pub fn edit_mesh(
        &mut self,
        id: InstanceId,
        label: impl Into<String>,
        edit: impl FnOnce(&mut EditableMesh),
    ) -> Result<()> {
        let Some(object) = object_of(self.arena(), id) else {
            return Err(anyhow!("{}", tr!(P, "modeling.labels.expected_object")));
        };
        let Some(mut mesh) = object.geometry.as_ref().and_then(geometry::sized_mesh) else {
            return Err(anyhow!(
                "{}",
                tr!(P, "modeling.messages.object_no_mesh_make_editable_first")
            ));
        };
        edit(&mut mesh);

        let (label, key) = match &self.transform_gesture {
            Some((key, label)) => (label.clone(), Some(key.clone())),
            None => (label.into(), None),
        };
        self.edit_internal(label, key, move |arena| {
            in_world(arena, |world| {
                world
                    .set_object_mesh(id, mesh)
                    .map_err(|error| anyhow!("{error:?}"))
            })
        })
    }
}

fn op_name(op: BooleanOp) -> &'static str {
    match op {
        BooleanOp::Union => "Union",
        BooleanOp::Difference => "Subtract",
        BooleanOp::Intersection => "Intersect",
    }
}

fn op_verb(op: BooleanOp) -> &'static str {
    match op {
        BooleanOp::Union => "Union",
        BooleanOp::Difference => "Subtract from",
        BooleanOp::Intersection => "Intersect",
    }
}

pub struct PreparedCombine {
    op: BooleanOp,
    parts: Vec<InstanceId>,
    handles: Vec<std::sync::Arc<asterune_game_core::instance::InstanceNode>>,
    subject: (ObjectComponent, Pose),
    operands: Vec<(ObjectComponent, Pose)>,
}

impl PreparedCombine {
    pub fn compute(&self) -> Result<geometry::Combined> {
        let subject = (
            self.subject
                .0
                .geometry
                .as_ref()
                .expect("an operand has Geometry"),
            self.subject.1,
        );
        let borrowed: Vec<_> = self
            .operands
            .iter()
            .map(|(object, world)| {
                (
                    object.geometry.as_ref().expect("an operand has Geometry"),
                    *world,
                )
            })
            .collect();
        Ok(combine(subject, &borrowed, self.op, None)?)
    }

    pub fn op(&self) -> BooleanOp {
        self.op
    }

    pub fn count(&self) -> usize {
        self.parts.len()
    }
}
