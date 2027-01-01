use anyhow::{Result, anyhow};
use asterune_game_core::instance::{BooleanOp, EdgeKey, EditableMesh, InstanceId};
use asterune_game_core::{HostFailure, Payload};
use asterune_luau_contract::{AstraType, Domain, operation};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::document::StudioDocument;
use crate::document::geometry::{geometry_of, mesh_of, object_of as part_of};
use crate::host::StudioHost;
use crate::host::selection::InstanceRef;
use crate::i18n::tr;
use crate::tasks::{Commit, TaskContext, TaskError};

/// Mesh information for the primary selection.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(tag = "state", rename_all = "lowercase")]
pub(crate) enum Description {
    None {
        objects: usize,
    },
    Convertible {
        id: InstanceRef,
        name: String,
        objects: usize,
        size: Vec<f32>,
    },
    Mesh {
        id: InstanceRef,
        name: String,
        objects: usize,
        vertices: usize,
        faces: usize,
        triangles: usize,
        #[serde(rename = "smoothingAngle")]
        smoothing_angle: f32,
        #[serde(rename = "canSeparate")]
        can_separate: bool,
        operands: usize,
        size: Vec<f32>,
        extent: Vec<f32>,
        closed: bool,
    },
}

/// An editable mesh's vertices, edges and faces in world space, for picking
/// them in the viewport (`id` none: no mesh).
#[derive(Clone, Debug, Default, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Elements {
    id: Option<InstanceRef>,
    vertex_ids: Vec<u32>,
    vertices: Vec<f32>,
    edges: Vec<u32>,
    sharp_edges: Vec<u32>,
    open_edges: Vec<u32>,
    faces: Vec<u32>,
    face_centres: Vec<f32>,
}

#[derive(Deserialize, AstraType)]
struct Of {
    id: Option<InstanceRef>,
}

pub(super) fn describe(document: &StudioDocument) -> Description {
    let selection: Vec<InstanceId> = document.selection().collect();
    let objects = selection
        .iter()
        .filter(|id| part_of(document.arena(), **id).is_some())
        .count();
    let Some(id) = document.primary() else {
        return Description::None { objects: 0 };
    };
    let Some(part) = part_of(document.arena(), id) else {
        return Description::None { objects };
    };
    let name = document
        .arena()
        .get(id)
        .map(|node| node.name.clone())
        .unwrap_or_default();
    let Some(geometry) = geometry_of(document.arena(), id) else {
        return Description::Convertible {
            id: InstanceRef(id),
            name,
            objects,
            size: part.size().to_array().to_vec(),
        };
    };
    let mesh = geometry.mesh();
    Description::Mesh {
        id: InstanceRef(id),
        name,
        objects,
        vertices: mesh.vertex_count(),
        faces: mesh.face_count(),
        triangles: geometry.triangle_count(),
        smoothing_angle: mesh.smooth_angle,
        can_separate: geometry.can_separate(),
        operands: geometry.operands.len(),
        size: part.size().to_array().to_vec(),
        extent: geometry.extent().to_array().to_vec(),
        closed: is_closed(mesh),
    }
}

pub(super) fn elements(document: &StudioDocument, of: Option<InstanceId>) -> Elements {
    let Some(id) = of.or_else(|| document.primary()) else {
        return Elements::default();
    };
    let (Some(part), Some(geometry)) = (
        part_of(document.arena(), id),
        geometry_of(document.arena(), id),
    ) else {
        return Elements::default();
    };
    let mesh = geometry.mesh();
    let scale = geometry.scale_for(part.size());
    let Some(at) = document.arena().world_pose(id) else {
        return Elements::default();
    };
    let to_world = |point: glam::Vec3| at.position + at.rotation * (point * scale);

    let mut elements = Elements {
        id: Some(InstanceRef(id)),
        ..Elements::default()
    };
    for vertex in mesh.used_vertices() {
        elements.vertex_ids.push(vertex);
        elements
            .vertices
            .extend(to_world(mesh.positions[vertex as usize]).to_array());
    }
    for edge in mesh.edges() {
        elements.edges.extend([edge.0, edge.1]);
    }
    for edge in mesh.sharp_edges(20.0) {
        elements.sharp_edges.extend([edge.0, edge.1]);
    }
    for edge in asterune_geometry::EdgeMap::build(mesh).boundary_edges() {
        elements.open_edges.extend([edge.0, edge.1]);
    }
    for (index, _) in mesh.live_faces() {
        elements.faces.push(index as u32);
        elements
            .face_centres
            .extend(to_world(mesh.face_centroid(index)).to_array());
    }
    elements
}

fn boolean_op(payload: &Value) -> Result<BooleanOp> {
    Ok(match payload.text("operation") {
        Some("Union") => BooleanOp::Union,
        Some("Subtract") | Some("Difference") => BooleanOp::Difference,
        Some("Intersect") | Some("Intersection") => BooleanOp::Intersection,
        other => {
            return Err(anyhow!(
                "{}",
                tr!(
                    "modeling.errors.invalid_geometry_operation_other_expected_union_subtract",
                    other = format!("{:?}", other)
                )
            ));
        }
    })
}

pub(super) fn command(
    document: &mut StudioDocument,
    action: &str,
    payload: &Value,
) -> Result<Value> {
    match action {
        "combine" => {
            let op = boolean_op(payload)?;
            let id = document.combine_selection(op)?;
            Ok(json!({ "id": id }))
        }
        "separate" => {
            let id = target(document, payload)?;
            let parts = document.separate(id)?;
            Ok(json!({ "ids": parts }))
        }
        "makeEditable" => {
            let ids: Vec<InstanceId> = document.selection().collect();
            let mut made = Vec::with_capacity(ids.len());
            for id in ids {
                if part_of(document.arena(), id).is_some() {
                    made.push(document.make_editable(id)?);
                }
            }
            if made.is_empty() {
                return Err(anyhow!("{}", tr!("modeling.actions.select_object_first")));
            }
            document.set_selection(made.clone());
            Ok(json!({ "ids": made }))
        }

        "extrude" => {
            let id = target(document, payload)?;
            let faces = faces_of(payload);
            let distance = payload.float("distance").unwrap_or(1.0);
            if faces.is_empty() {
                return Err(anyhow!("{}", tr!("modeling.actions.select_face_extrude")));
            }
            document.edit_mesh(id, label("Extrude", faces.len(), "face"), |mesh| {
                mesh.extrude_faces(&faces, distance);
            })?;
            Ok(Value::Null)
        }
        "inset" => {
            let id = target(document, payload)?;
            let faces = faces_of(payload);
            let amount = payload.float("amount").unwrap_or(0.25);
            if faces.is_empty() {
                return Err(anyhow!("{}", tr!("modeling.actions.select_face_inset")));
            }
            document.edit_mesh(id, label("Inset", faces.len(), "face"), |mesh| {
                mesh.inset_faces(&faces, amount);
            })?;
            Ok(Value::Null)
        }
        "bevel" => {
            let id = target(document, payload)?;
            let width = payload.float("width").unwrap_or(0.1);
            let segments = payload.float("segments").unwrap_or(1.0).max(1.0) as u32;
            let edges = edges_of(payload);
            let angle = payload.float("angle").unwrap_or(20.0);
            let count = edges.len();
            document.edit_mesh(id, label("Bevel", count.max(1), "edge"), move |mesh| {
                let edges = if edges.is_empty() {
                    mesh.sharp_edges(angle)
                } else {
                    edges
                };
                mesh.bevel_edges(&edges, width, segments);
            })?;
            Ok(Value::Null)
        }
        "merge" => {
            let id = target(document, payload)?;
            let vertices = vertices_of(payload);
            if vertices.len() < 2 {
                return Err(anyhow!(
                    "{}",
                    tr!("modeling.actions.select_least_two_vertices_merge")
                ));
            }
            document.edit_mesh(id, label("Merge", vertices.len(), "vertex"), |mesh| {
                mesh.merge_vertices(&vertices);
            })?;
            Ok(Value::Null)
        }
        "mergeByDistance" => {
            let id = target(document, payload)?;
            let distance = payload.float("distance").unwrap_or(0.01);
            document.edit_mesh(id, "Merge by distance", |mesh| {
                mesh.merge_by_distance(distance);
            })?;
            Ok(Value::Null)
        }
        "cut" => {
            let id = target(document, payload)?;
            let vertices = vertices_of(payload);
            let edges = edges_of(payload);
            match (vertices.as_slice(), edges.as_slice()) {
                ([from, to], _) => {
                    let (from, to) = (*from, *to);
                    let mut cut = false;
                    document.edit_mesh(id, "Cut face", |mesh| {
                        let face = mesh
                            .vertex_faces(from)
                            .into_iter()
                            .find(|face| mesh.vertex_faces(to).contains(face));
                        if let Some(face) = face {
                            cut = mesh.cut_face(face, from, to).is_some();
                        }
                    })?;
                    if !cut {
                        return Err(anyhow!(
                            "face cut requires two non-adjacent vertices on the same face"
                        ));
                    }
                    Ok(Value::Null)
                }
                (_, [edge]) => {
                    let edge = *edge;
                    let along = payload.float("along").unwrap_or(0.5);
                    document.edit_mesh(id, "Split edge", move |mesh| {
                        mesh.split_edge(edge, along);
                    })?;
                    Ok(Value::Null)
                }
                _ => Err(anyhow!(
                    "{}",
                    tr!("modeling.messages.select_one_edge_split_two_face_vertices")
                )),
            }
        }
        "move" => {
            let id = target(document, payload)?;
            let offset = glam::Vec3::new(
                payload.float("x").unwrap_or(0.0),
                payload.float("y").unwrap_or(0.0),
                payload.float("z").unwrap_or(0.0),
            );
            if offset.length_squared() <= 0.0 {
                return Ok(Value::Null);
            }
            let vertices = selected_vertices(document, id, payload);
            if vertices.is_empty() {
                return Err(anyhow!("{}", tr!("modeling.actions.select_object_move")));
            }
            let count = vertices.len();
            document.edit_mesh(id, label("Move", count, "vertex"), move |mesh| {
                for vertex in vertices {
                    let position = mesh.positions[vertex as usize] + offset;
                    mesh.set_vertex_position(vertex, position);
                }
            })?;
            Ok(Value::Null)
        }
        "scale" => {
            let id = target(document, payload)?;
            let factor = payload.float("factor").unwrap_or(1.0);
            if !factor.is_finite() || factor < 0.0 {
                return Err(anyhow!(
                    "{}",
                    tr!("modeling.errors.scale_factor_must_non_negative_number")
                ));
            }
            if (factor - 1.0).abs() <= f32::EPSILON {
                return Ok(Value::Null);
            }
            let vertices = selected_vertices(document, id, payload);
            if vertices.is_empty() {
                return Err(anyhow!("{}", tr!("modeling.actions.select_object_scale")));
            }
            let count = vertices.len();
            document.edit_mesh(id, label("Scale", count, "vertex"), move |mesh| {
                let centre = vertices
                    .iter()
                    .map(|vertex| mesh.positions[*vertex as usize])
                    .sum::<glam::Vec3>()
                    / vertices.len() as f32;
                for vertex in vertices {
                    let position = centre + (mesh.positions[vertex as usize] - centre) * factor;
                    mesh.set_vertex_position(vertex, position);
                }
            })?;
            Ok(Value::Null)
        }
        "flipFaces" => {
            let id = target(document, payload)?;
            let faces = faces_of(payload);
            let name = if faces.is_empty() {
                "Flip every face".to_string()
            } else {
                label("Flip", faces.len(), "face")
            };
            document.edit_mesh(id, name, move |mesh| {
                if faces.is_empty() {
                    mesh.flip();
                } else {
                    for face in faces {
                        if let Some(entry) = mesh.faces.get_mut(face) {
                            entry.corners.reverse();
                        }
                    }
                }
            })?;
            Ok(Value::Null)
        }
        "deleteFaces" => {
            let id = target(document, payload)?;
            let faces = faces_of(payload);
            if faces.is_empty() {
                return Err(anyhow!("{}", tr!("modeling.actions.select_face_delete")));
            }
            document.edit_mesh(id, label("Delete", faces.len(), "face"), |mesh| {
                mesh.delete_faces(&faces);
            })?;
            Ok(Value::Null)
        }
        "fillHoles" => {
            let id = target(document, payload)?;
            document.edit_mesh(id, "Fill holes", |mesh| {
                mesh.fill_holes(0);
            })?;
            Ok(Value::Null)
        }
        "setSmooth" => {
            let id = target(document, payload)?;
            let smooth = payload.boolean("smooth").unwrap_or(true);
            let faces = faces_of(payload);
            document.edit_mesh(id, "Shade", move |mesh| {
                if faces.is_empty() {
                    mesh.set_smooth(smooth);
                } else {
                    for face in faces {
                        if let Some(entry) = mesh.faces.get_mut(face) {
                            entry.smooth = smooth;
                        }
                    }
                }
            })?;
            Ok(Value::Null)
        }
        "setSmoothingAngle" => {
            let id = target(document, payload)?;
            let angle = payload.float("angle").unwrap_or(30.0).clamp(0.0, 180.0);
            document.edit_mesh(id, "Smoothing angle", move |mesh| {
                mesh.smooth_angle = angle;
            })?;
            Ok(Value::Null)
        }
        "projectUVs" => {
            let id = target(document, payload)?;
            let scale = payload.float("scale").unwrap_or(asterune_geometry::UV_TILE);
            document.edit_mesh(id, "Project texture", move |mesh| {
                mesh.project_box_uvs(scale);
            })?;
            Ok(Value::Null)
        }
        "compact" => {
            let id = target(document, payload)?;
            document.edit_mesh(id, "Clean up mesh", EditableMesh::compact)?;
            Ok(Value::Null)
        }
        other => Err(anyhow!(
            "{}",
            tr!(
                "modeling.errors.unknown_modeling_command_other",
                other = other
            )
        )),
    }
}

fn selected_vertices(document: &StudioDocument, id: InstanceId, payload: &Value) -> Vec<u32> {
    let Some(mesh) = mesh_of(document.arena(), id) else {
        return Vec::new();
    };
    let mut vertices = vertices_of(payload);
    for edge in edges_of(payload) {
        vertices.push(edge.0);
        vertices.push(edge.1);
    }
    for face in faces_of(payload) {
        if let Some(entry) = mesh.faces.get(face) {
            vertices.extend(entry.vertices());
        }
    }
    vertices.sort_unstable();
    vertices.dedup();
    vertices.retain(|vertex| (*vertex as usize) < mesh.vertex_slots());
    vertices
}

fn target(document: &StudioDocument, payload: &Value) -> Result<InstanceId> {
    let id = payload
        .uint("id")
        .or_else(|| document.primary())
        .ok_or_else(|| anyhow!("{}", tr!("modeling.actions.select_object_first")))?;
    if mesh_of(document.arena(), id).is_none() {
        return Err(anyhow!(
            "{}",
            tr!("modeling.messages.object_no_mesh_press_make_editable_first")
        ));
    }
    Ok(id)
}

fn faces_of(payload: &Value) -> Vec<usize> {
    payload
        .array("faces")
        .map(|faces| {
            faces
                .iter()
                .filter_map(Value::as_u64)
                .map(|face| face as usize)
                .collect()
        })
        .unwrap_or_default()
}

fn vertices_of(payload: &Value) -> Vec<u32> {
    payload
        .array("vertices")
        .map(|vertices| {
            vertices
                .iter()
                .filter_map(Value::as_u64)
                .map(|vertex| vertex as u32)
                .collect()
        })
        .unwrap_or_default()
}

fn edges_of(payload: &Value) -> Vec<EdgeKey> {
    payload
        .array("edges")
        .map(|edges| {
            edges
                .iter()
                .filter_map(|edge| {
                    let pair = edge.as_array()?;
                    Some(EdgeKey::new(
                        pair.first()?.as_u64()? as u32,
                        pair.get(1)?.as_u64()? as u32,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn label(verb: &str, count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{verb} 1 {noun}")
    } else if noun == "vertex" {
        format!("{verb} {count} vertices")
    } else {
        format!("{verb} {count} {noun}s")
    }
}

fn is_closed(mesh: &EditableMesh) -> bool {
    let edges = asterune_geometry::EdgeMap::build(mesh);
    edges.is_closed() && edges.is_consistent()
}

impl StudioHost {
    pub(super) fn combine_in_background(&self, payload: &Value) -> Result<Value, String> {
        let op = boolean_op(payload).map_err(|error| self.refuse(&format!("{error:#}")))?;
        let prepared = self
            .project
            .borrow()
            .document()
            .prepare_combine(op)
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        let title = match op {
            BooleanOp::Union => tr!("tasks.titles.union_objects", count = prepared.count()),
            BooleanOp::Difference => tr!("tasks.titles.subtract_objects", count = prepared.count()),
            BooleanOp::Intersection => {
                tr!("tasks.titles.intersect_objects", count = prepared.count())
            }
        };
        let spec = self
            .task("geometry.combine", title)
            .icon("combine")
            .claim("geometry")
            .retry("document.command", &{
                let mut command = payload.as_object().cloned().unwrap_or_default();
                command.insert("command".to_owned(), json!("geometry.combine"));
                json!({ "command": command })
            });
        let id = self.run_document_task(
            spec,
            move |_: &StudioHost| {
                Ok(move |ctx: &TaskContext| {
                    ctx.stage(tr!("tasks.stages.computing_boolean"));
                    ctx.checkpoint()?;
                    let combined = prepared.compute()?;
                    Ok((prepared, combined))
                })
            },
            |host: &StudioHost, (prepared, combined)| {
                host.project
                    .borrow_mut()
                    .document_mut()
                    .apply_combine(prepared, combined)
                    .map_err(|error| {
                        host.refuse(&format!("{error:#}"));
                        TaskError::from(error)
                    })?;
                host.announce_document();
                Ok(Commit::done())
            },
        );
        Ok(json!({ "pending": true, "task": id }))
    }
}

pub(crate) static GEOMETRY: Domain<StudioHost, HostFailure> = Domain {
    name: "Geometry",
    doc: "Reads mesh counts and world-space elements for picking. Use document commands to edit the mesh.",
    source: "crates/studio/src/host/geometry.rs",
    codes: &["malformed"],
    operations: &[
        operation!("geometry.describe" => "describe", "Mesh information for the primary selection.", () => Description,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(describe(host.project.borrow().document())), HostFailure::malformed),
        operation!("geometry.elements" => "elements", "A mesh's vertices, edges and faces in world space.", Of => Elements,
            |host: &StudioHost, request: Of| Ok::<_, HostFailure>(elements(host.project.borrow().document(), request.id.map(|id| id.0))), HostFailure::malformed),
    ],
    events: &[],
};
