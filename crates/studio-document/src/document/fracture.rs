use std::sync::Arc;

use anyhow::{Result, anyhow};
use asterune_game_core::instance::geometry::sized_mesh;
use asterune_game_core::instance::object::{
    BuiltinComponent, Collider, ColliderSource, ComponentKind, Destructible, Fidelity,
    GeometrySource, ObjectComponent, Pose, Renderable,
};
use asterune_game_core::instance::{EditableMesh, GeometryComponent, InstanceId, InstanceNode};
use asterune_geometry::fracture::{self, Pattern, Piece, Settings};
use glam::Vec3;

use super::Document;
use super::geometry::{in_world, place_object};
use crate::text::Policy;

pub struct PreparedFracture {
    id: InstanceId,
    name: String,
    handle: Arc<InstanceNode>,
    pose: Pose,
    mesh: EditableMesh,
    settings: Settings,
    destructible: Destructible,
    look: Renderable,
    collider: Collider,
}

impl PreparedFracture {
    pub fn id(&self) -> InstanceId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn compute(&self, stop: &(dyn Fn(f32) -> bool + Sync)) -> Result<Vec<Piece>> {
        let pieces =
            fracture::fracture(&self.mesh, &self.settings, stop).map_err(|error| anyhow!(error))?;
        if pieces.is_empty() {
            return Err(anyhow!("fracture produced no pieces"));
        }
        Ok(pieces)
    }
}

pub fn pattern_of(value: u8) -> Pattern {
    Pattern::ALL
        .get(usize::from(value))
        .copied()
        .unwrap_or_default()
}

pub fn pieces_of<P: Policy>(document: &Document<P>, id: InstanceId) -> Vec<InstanceId> {
    let arena = document.arena();
    arena
        .children(id)
        .into_iter()
        .filter(|&child| {
            arena
                .object(child)
                .is_some_and(|object| object.geometry.is_some())
        })
        .collect()
}

pub fn points_of<P: Policy>(document: &Document<P>, id: InstanceId) -> Vec<InstanceId> {
    let arena = document.arena();
    arena
        .children(id)
        .into_iter()
        .filter(|&child| {
            arena
                .object(child)
                .is_some_and(|object| object.geometry.is_none())
        })
        .collect()
}

impl<P: Policy> Document<P> {
    pub fn fracture(
        &mut self,
        id: InstanceId,
        settings: Option<Destructible>,
    ) -> Result<Vec<InstanceId>> {
        let prepared = self.prepare_fracture(id, settings)?;
        let pieces = prepared.compute(&|_| false)?;
        self.apply_fracture(prepared, pieces)
    }

    pub fn prepare_fracture(
        &self,
        id: InstanceId,
        settings: Option<Destructible>,
    ) -> Result<PreparedFracture> {
        let arena = self.arena();
        let object = arena
            .object(id)
            .ok_or_else(|| anyhow!("select an Object to fracture"))?;
        let geometry = object
            .geometry
            .as_ref()
            .ok_or_else(|| anyhow!("selected Object has no geometry to fracture"))?;
        let mesh = match &geometry.source {
            GeometrySource::Mesh(_) => {
                sized_mesh(geometry).ok_or_else(|| anyhow!("target mesh is empty"))?
            }
            GeometrySource::Primitive(shape) => {
                GeometryComponent::from_shape(*shape, geometry.size)
                    .mesh()
                    .clone()
            }
            GeometrySource::Asset(_) => {
                return Err(anyhow!(
                    "imported model mesh is read-only; run Make Editable first"
                ));
            }
        };
        let destructible = settings
            .or_else(|| object.destructible().cloned())
            .unwrap_or_default();
        let pose = arena
            .world_pose(id)
            .ok_or_else(|| anyhow!("target Object is not in World"))?;
        let to_local = pose.inverse();
        let points: Vec<Vec3> = points_of(self, id)
            .into_iter()
            .filter_map(|point| arena.world_pose(point))
            .map(|point| to_local.transform_point(point.position))
            .collect();
        let pattern = pattern_of(destructible.pattern);
        if pattern == Pattern::Points && points.is_empty() {
            return Err(anyhow!(
                "Points fracture pattern requires at least one guide point"
            ));
        }
        let inside = mesh
            .faces
            .iter()
            .map(|face| face.material)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let settings = Settings {
            pattern,
            pieces: destructible.pieces.clamp(1, Destructible::MAX_PIECES),
            seed: u64::from(destructible.seed),
            points,
            inside,
            inside_uv_scale: 1.0,
        };
        let mut look = object.renderable.clone().unwrap_or_default();
        look.visible = true;
        let mut collider = object.collider.clone().unwrap_or_default();
        collider.enabled = true;
        collider.source = ColliderSource::FromGeometry {
            fidelity: Fidelity::Hull,
        };
        Ok(PreparedFracture {
            id,
            name: arena
                .get(id)
                .map(|node| node.name.clone())
                .unwrap_or_default(),
            handle: arena
                .node_handle(id)
                .ok_or_else(|| anyhow!("target Object no longer exists"))?,
            pose,
            mesh,
            settings,
            destructible,
            look,
            collider,
        })
    }

    pub fn apply_fracture(
        &mut self,
        prepared: PreparedFracture,
        pieces: Vec<Piece>,
    ) -> Result<Vec<InstanceId>> {
        let id = prepared.id;
        let unchanged = self
            .arena()
            .node_handle(id)
            .is_some_and(|now| Arc::ptr_eq(&now, &prepared.handle))
            && self.arena().world_pose(id) == Some(prepared.pose);
        if !unchanged {
            return Err(anyhow!(
                "{} changed during fracture. Run Fracture again",
                prepared.name
            ));
        }
        let old = pieces_of(self, id);
        let label = format!("Fracture {}", prepared.name);
        let made = self.edit(label, |arena| {
            for piece in old {
                arena.destroy(piece).map_err(|error| anyhow!("{error:?}"))?;
            }
            if arena
                .object(id)
                .is_some_and(|object| object.destructible().is_some())
            {
                arena
                    .remove_builtin(id, ComponentKind::Destructible)
                    .map_err(|error| anyhow!("{error:?}"))?;
            }
            arena
                .add_builtin(
                    id,
                    BuiltinComponent::Destructible(prepared.destructible.clone()),
                )
                .map_err(|error| anyhow!("{error:?}"))?;
            arena.edit_builtin(id, ComponentKind::Renderable, |object| {
                if let Some(look) = object.renderable.as_mut() {
                    look.visible = false;
                }
            });
            arena.edit_builtin(id, ComponentKind::Collider, |object| {
                if let Some(collider) = object.collider.as_mut() {
                    collider.enabled = false;
                }
            });
            let inside_look = inside_look(&prepared.look, &prepared.destructible);
            in_world(arena, |world| {
                let mut made = Vec::with_capacity(pieces.len());
                for (index, piece) in pieces.iter().enumerate() {
                    let (outer, cut) =
                        fracture::split_inside(&piece.mesh, prepared.settings.inside);
                    let shape = ObjectComponent {
                        geometry: Some(Default::default()),
                        renderable: Some(prepared.look.clone()),
                        collider: Some(prepared.collider.clone()),
                        ..ObjectComponent::default()
                    };
                    let name = format!("Piece{}", index + 1);
                    let piece_id = place_object(
                        world.instances_mut(),
                        &shape,
                        prepared.pose,
                        Some(id),
                        &name,
                    )?;
                    let body = if outer.face_count() > 0 {
                        outer
                    } else {
                        piece.mesh.clone()
                    };
                    world
                        .set_object_mesh(piece_id, body)
                        .map_err(|error| anyhow!("{error:?}"))?;
                    if cut.face_count() > 0 && cut.face_count() < piece.mesh.face_count() {
                        let faces = ObjectComponent {
                            geometry: Some(Default::default()),
                            renderable: Some(inside_look.clone()),
                            ..ObjectComponent::default()
                        };
                        let inside = place_object(
                            world.instances_mut(),
                            &faces,
                            prepared.pose,
                            Some(piece_id),
                            "Inside",
                        )?;
                        world
                            .set_object_mesh(inside, cut)
                            .map_err(|error| anyhow!("{error:?}"))?;
                    }
                    made.push(piece_id);
                }
                Ok(made)
            })
        })?;
        Ok(made)
    }

    pub fn remove_fracture(&mut self, id: InstanceId) -> Result<()> {
        if self
            .arena()
            .object(id)
            .and_then(|object| object.destructible())
            .is_none()
        {
            return Err(anyhow!("Object is not fractured"));
        }
        let pieces = pieces_of(self, id);
        let name = self
            .arena()
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_default();
        self.edit(format!("Remove fracture of {name}"), |arena| {
            for piece in pieces {
                arena.destroy(piece).map_err(|error| anyhow!("{error:?}"))?;
            }
            arena
                .remove_builtin(id, ComponentKind::Destructible)
                .map_err(|error| anyhow!("{error:?}"))?;
            arena.edit_builtin(id, ComponentKind::Renderable, |object| {
                if let Some(look) = object.renderable.as_mut() {
                    look.visible = true;
                }
            });
            arena.edit_builtin(id, ComponentKind::Collider, |object| {
                if let Some(collider) = object.collider.as_mut() {
                    collider.enabled = true;
                }
            });
            Ok(())
        })
    }

    pub fn add_fracture_point(
        &mut self,
        id: InstanceId,
        position: Option<Vec3>,
        select: bool,
    ) -> Result<InstanceId> {
        let pose = self
            .arena()
            .world_pose(id)
            .ok_or_else(|| anyhow!("Select an Object before adding a fracture point"))?;
        if self
            .arena()
            .object(id)
            .and_then(|object| object.geometry.as_ref())
            .is_none()
        {
            return Err(anyhow!("selected Object has no geometry to fracture"));
        }
        let at = Pose::at(position.unwrap_or(pose.position));
        let count = points_of(self, id).len();
        let (label, key) = match &self.transform_gesture {
            Some((key, label)) => (label.clone(), Some(key.clone())),
            None => ("Add fracture point".to_owned(), None),
        };
        let point = self.edit_internal(label, key, |arena| {
            place_object(
                arena,
                &ObjectComponent::default(),
                at,
                Some(id),
                &format!("FracturePoint{}", count + 1),
            )
        })?;
        if select {
            self.set_selection([point]);
        }
        Ok(point)
    }
}

fn inside_look(outside: &Renderable, settings: &Destructible) -> Renderable {
    let [r, g, b] = settings.inside_color;
    Renderable {
        color: [r, g, b, 1.0],
        material: settings.inside_material,
        texture: settings.inside_texture.clone(),
        material_asset: None,
        material_variant: None,
        surface: None,
        ..outside.clone()
    }
}
