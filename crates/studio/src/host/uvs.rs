use anyhow::{Result, anyhow};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::{HostFailure, Payload};
use asterune_geometry::{Align, EdgeKey, EditableMesh, UvChannel};
use asterune_luau_contract::{AstraType, Domain, operation};
use glam::Vec2;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::document::StudioDocument;
use crate::host::StudioHost;

pub(crate) const DENSITY_TEXTURE: u32 = 1024;

#[derive(Clone, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UvDescription {
    /// UV islands among the faces asked about.
    pub islands: u32,
    /// Texels a metre over them, for a `texture`-pixel texture.
    pub density: Option<f64>,
    pub texture: u32,
    /// True if the mesh has lightmap UVs.
    pub lightmap: bool,
    /// Number of seam edges.
    pub seams: u32,
    /// The chosen UVs' box (least u, least v, most u, most v), where the 2D
    /// view's handles go; nothing when none are chosen.
    pub bounds: Option<[f64; 4]>,
}

#[derive(Deserialize, AstraType)]
struct DescribeRequest {
    id: u64,
    channel: Option<String>,
    faces: Option<Vec<u64>>,
    edges: Option<Vec<[u64; 2]>>,
    vertices: Option<Vec<u64>>,
    texture: Option<u32>,
}

/// UV hit test result.
#[derive(Serialize, AstraType, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum UvPick {
    Vertex { vertex: u32 },
    Edge { edge: [u32; 2] },
    Face { face: u32 },
}

#[derive(Deserialize, AstraType)]
struct PickRequest {
    id: u64,
    channel: Option<String>,
    material: Option<u16>,
    u: f64,
    v: f64,
    mode: String,
    reach: f64,
}

fn channel_of(name: Option<&str>) -> Result<UvChannel> {
    match name {
        None => Ok(UvChannel::Texture),
        Some(name) => UvChannel::named(name)
            .ok_or_else(|| anyhow!("no UV channel {name:?} (Texture or Lightmap)")),
    }
}

fn sized(document: &StudioDocument, id: InstanceId) -> Option<EditableMesh> {
    let geometry = document.arena().object(id)?.geometry.as_ref()?;
    asterune_game_core::instance::geometry::sized_mesh(geometry)
}

#[derive(Default)]
pub(crate) struct Described {
    last: std::cell::RefCell<Option<(DescribedKey, UvDescription)>>,
    mesh: std::cell::RefCell<Option<MeshFacts>>,
}

#[derive(Clone, PartialEq)]
struct DescribedKey {
    mesh: MeshKey,
    channel: UvChannel,
    faces: Option<Vec<u64>>,
    edges: Option<Vec<[u64; 2]>>,
    vertices: Option<Vec<u64>>,
}

#[derive(Clone)]
struct MeshKey(std::sync::Arc<EditableMesh>, [u32; 3]);

impl PartialEq for MeshKey {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0) && self.1 == other.1
    }
}

struct MeshFacts {
    key: MeshKey,
    scaled: Option<EditableMesh>,
    edges: asterune_geometry::EdgeMap,
    seams: u32,
    whole: Vec<(UvChannel, u32, Option<f64>)>,
}

fn describe(
    document: &StudioDocument,
    request: &DescribeRequest,
    kept: &Described,
) -> Result<Option<UvDescription>> {
    let channel = channel_of(request.channel.as_deref())?;
    let Some(geometry) = document
        .arena()
        .object(request.id)
        .and_then(|object| object.geometry.as_ref())
    else {
        return Ok(None);
    };
    let Some(held) = geometry.source.mesh() else {
        return Ok(None);
    };
    let texture = request.texture.unwrap_or(DENSITY_TEXTURE).clamp(1, 16384);
    let mesh_key = MeshKey(
        std::sync::Arc::clone(held.shared_mesh()),
        geometry.size.to_array().map(f32::to_bits),
    );
    let key = DescribedKey {
        mesh: mesh_key.clone(),
        channel,
        faces: request.faces.clone(),
        edges: request.edges.clone(),
        vertices: request.vertices.clone(),
    };
    let at = |described: &UvDescription| UvDescription {
        density: described
            .density
            .map(|density| density * f64::from(texture)),
        texture,
        ..described.clone()
    };
    if let Some((was, described)) = &*kept.last.borrow()
        && *was == key
    {
        return Ok(Some(at(described)));
    }
    let mut facts = kept.mesh.borrow_mut();
    if facts.as_ref().is_none_or(|facts| facts.key != mesh_key) {
        let scale = held.scale_for(geometry.size);
        let scaled = ((scale - glam::Vec3::ONE).abs().max_element() > 1.0e-4).then(|| {
            let mut copy = held.mesh().clone();
            copy.scale(scale);
            copy
        });
        let whole = held.mesh();
        *facts = Some(MeshFacts {
            key: mesh_key,
            scaled,
            edges: asterune_geometry::EdgeMap::build(whole),
            seams: whole.seams().len() as u32,
            whole: Vec::new(),
        });
    }
    let facts = facts.as_mut().expect("made above");
    let mesh = facts.scaled.as_ref().unwrap_or(held.mesh());
    let faces: Vec<usize> = request
        .faces
        .iter()
        .flatten()
        .map(|face| *face as usize)
        .collect();
    let edges: Vec<EdgeKey> = request
        .edges
        .iter()
        .flatten()
        .map(|[a, b]| EdgeKey::new(*a as u32, *b as u32))
        .collect();
    let vertices: Vec<u32> = request
        .vertices
        .iter()
        .flatten()
        .map(|vertex| *vertex as u32)
        .collect();
    let bounds = (!faces.is_empty() || !edges.is_empty() || !vertices.is_empty())
        .then(|| mesh.uv_corners(&faces, &edges, &vertices))
        .filter(|corners| !corners.is_empty())
        .map(|corners| {
            let (low, high) = mesh.uv_bounds(&corners, channel);
            [low.x, low.y, high.x, high.y].map(f64::from)
        });
    let (islands, density) = if faces.is_empty() {
        match facts.whole.iter().find(|(kind, _, _)| *kind == channel) {
            Some((_, islands, density)) => (*islands, *density),
            None => {
                let islands = mesh.uv_islands_in(&[], channel, &facts.edges).len() as u32;
                let density = mesh.texel_density(&[], channel, 1).map(f64::from);
                facts.whole.push((channel, islands, density));
                (islands, density)
            }
        }
    } else {
        (
            mesh.uv_islands_in(&faces, channel, &facts.edges).len() as u32,
            mesh.texel_density(&faces, channel, 1).map(f64::from),
        )
    };
    let described = UvDescription {
        islands,
        density,
        texture: 1,
        lightmap: mesh.has_lightmap_uvs(),
        seams: facts.seams,
        bounds,
    };
    let answer = at(&described);
    *kept.last.borrow_mut() = Some((key, described));
    Ok(Some(answer))
}

pub(crate) fn pick(
    mesh: &EditableMesh,
    channel: UvChannel,
    material: Option<u16>,
    uv: Vec2,
    mode: &str,
    reach: f32,
) -> Option<UvPick> {
    let faces = || {
        mesh.live_faces()
            .filter(move |(_, face)| material.is_none_or(|material| face.material == material))
    };
    match mode {
        "Vertex" => faces()
            .flat_map(|(_, face)| face.corners.iter())
            .map(|corner| (corner.uv_in(channel).distance(uv), corner.vertex))
            .filter(|(distance, _)| *distance <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, vertex)| UvPick::Vertex { vertex }),
        "Edge" => faces()
            .flat_map(|(_, face)| {
                let count = face.corners.len();
                (0..count)
                    .map(move |index| (&face.corners[index], &face.corners[(index + 1) % count]))
            })
            .map(|(a, b)| {
                (
                    segment_distance(uv, a.uv_in(channel), b.uv_in(channel)),
                    EdgeKey::new(a.vertex, b.vertex),
                )
            })
            .filter(|(distance, _)| *distance <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, edge)| UvPick::Edge {
                edge: [edge.0, edge.1],
            }),
        "Face" => faces()
            .find(|(_, face)| {
                let corners: Vec<Vec2> = face
                    .corners
                    .iter()
                    .map(|corner| corner.uv_in(channel))
                    .collect();
                crate::host::image_view::inside(&corners, uv)
            })
            .map(|(face, _)| UvPick::Face { face: face as u32 }),
        _ => None,
    }
}

fn segment_distance(point: Vec2, a: Vec2, b: Vec2) -> f32 {
    let along = b - a;
    let t = if along.length_squared() > 0.0 {
        ((point - a).dot(along) / along.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    point.distance(a + along * t)
}

pub(crate) static UVS: Domain<StudioHost, HostFailure> = Domain {
    name: "Uvs",
    doc: "Queries UV islands, texel density, seams and hit tests. Use `uv.*` document commands for edits.",
    source: "crates/studio/src/host/uvs.rs",
    codes: &["malformed"],
    operations: &[
        operation!("uvs.describe" => "describe", "A mesh's UV islands, texel density, lightmap channel and seams; nothing for an Object without a mesh.", DescribeRequest => Option<UvDescription>,
            |host: &StudioHost, request: DescribeRequest| describe(host.project.borrow().document(), &request, &host.uvs_described).map_err(|error| HostFailure::new("malformed", error.to_string())), HostFailure::malformed),
        operation!("uvs.pick" => "pick", "The vertex, edge or face of a mesh at a point in UV space.", PickRequest => Option<UvPick>,
            |host: &StudioHost, request: PickRequest| {
                let channel = channel_of(request.channel.as_deref()).map_err(|error| HostFailure::new("malformed", error.to_string()))?;
                let project = host.project.borrow();
                let Some(geometry) = crate::document::geometry::geometry_of(project.document().arena(), request.id) else {
                    return Ok(None);
                };
                Ok::<_, HostFailure>(pick(geometry.mesh(), channel, request.material, Vec2::new(request.u as f32, request.v as f32), &request.mode, request.reach as f32))
            }, HostFailure::malformed),
    ],
    events: &[],
};

fn target(document: &StudioDocument, payload: &Value) -> Result<InstanceId> {
    let id = payload
        .uint("id")
        .or_else(|| document.primary())
        .ok_or_else(|| anyhow!("select a mesh first"))?;
    crate::document::geometry::geometry_of(document.arena(), id)
        .map(|_| id)
        .ok_or_else(|| anyhow!("{id} has no editable mesh: make it editable first"))
}

fn ids(payload: &Value, name: &str) -> Vec<u64> {
    payload
        .array(name)
        .map(|values| values.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default()
}

fn edges(payload: &Value) -> Vec<EdgeKey> {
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

fn pair(payload: &Value, name: &str) -> Option<Vec2> {
    let values = payload.get(name)?.as_array()?;
    let value = Vec2::new(
        values.first()?.as_f64()? as f32,
        values.get(1)?.as_f64()? as f32,
    );
    value.is_finite().then_some(value)
}

struct Chosen {
    faces: Vec<usize>,
    edges: Vec<EdgeKey>,
    vertices: Vec<u32>,
}

impl Chosen {
    fn of(payload: &Value) -> Self {
        Self {
            faces: ids(payload, "faces")
                .into_iter()
                .map(|face| face as usize)
                .collect(),
            edges: edges(payload),
            vertices: ids(payload, "vertices")
                .into_iter()
                .map(|vertex| vertex as u32)
                .collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.faces.is_empty() && self.edges.is_empty() && self.vertices.is_empty()
    }

    fn faces_in(&self, mesh: &EditableMesh) -> Vec<usize> {
        if self.is_empty() {
            return Vec::new();
        }
        let corners = mesh.uv_corners(&self.faces, &self.edges, &self.vertices);
        let mut faces: Vec<usize> = corners.into_iter().map(|(face, _)| face).collect();
        faces.sort_unstable();
        faces.dedup();
        faces
    }
}

pub(super) fn command(
    document: &mut StudioDocument,
    action: &str,
    payload: &Value,
) -> Result<Value> {
    let id = target(document, payload)?;
    let channel = channel_of(payload.text("channel"))?;
    let chosen = Chosen::of(payload);
    let margin = payload.float("margin").unwrap_or(0.01);
    match action {
        "markSeams" => {
            let seam = payload.get("seam").and_then(Value::as_bool).unwrap_or(true);
            if chosen.edges.is_empty() {
                return Err(anyhow!("select edges to mark as seams"));
            }
            let label = if seam { "Mark seams" } else { "Clear seams" };
            let mut found = 0;
            document.edit_mesh(id, label, |mesh| {
                found = mesh.set_seams(&chosen.edges, seam)
            })?;
            Ok(json!(found))
        }
        "unwrap" => {
            let mut charts = 0;
            document.edit_mesh(id, "Unwrap UVs", |mesh| {
                let faces = chosen.faces_in(mesh);
                charts = mesh.unwrap_uvs(&faces, channel, margin);
            })?;
            Ok(json!(charts))
        }
        "pack" => {
            let rotate = payload
                .get("rotate")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut islands = 0;
            document.edit_mesh(id, "Pack UVs", |mesh| {
                let faces = chosen.faces_in(mesh);
                islands = mesh.pack_uvs(&faces, channel, margin, rotate);
            })?;
            Ok(json!(islands))
        }
        "transform" => {
            let offset = pair(payload, "offset").unwrap_or(Vec2::ZERO);
            let angle = payload.float("angle").unwrap_or(0.0).to_radians();
            let scale = pair(payload, "scale").unwrap_or(Vec2::ONE);
            if chosen.is_empty() {
                return Err(anyhow!("select UVs to move"));
            }
            document.edit_mesh(id, "Move UVs", |mesh| {
                let corners = mesh.uv_corners(&chosen.faces, &chosen.edges, &chosen.vertices);
                let pivot =
                    pair(payload, "pivot").unwrap_or_else(|| mesh.uv_middle(&corners, channel));
                let (sin, cos) = angle.sin_cos();
                mesh.map_uvs(&corners, channel, |uv| {
                    let d = (uv - pivot) * scale;
                    pivot + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos) + offset
                });
            })?;
            Ok(Value::Null)
        }
        "align" => {
            let axis = match payload.text("axis") {
                Some("U") => 0,
                Some("V") => 1,
                other => return Err(anyhow!("invalid UV axis {other:?}: expected U or V")),
            };
            let to = match payload.text("to").unwrap_or("Middle") {
                "Least" => Align::Least,
                "Most" => Align::Most,
                "Middle" => Align::Middle,
                other => {
                    return Err(anyhow!(
                        "invalid UV alignment {other:?}: expected Least, Most, or Middle"
                    ));
                }
            };
            document.edit_mesh(id, "Align UVs", |mesh| {
                let corners = mesh.uv_corners(&chosen.faces, &chosen.edges, &chosen.vertices);
                mesh.align_uvs(&corners, channel, axis, to);
            })?;
            Ok(Value::Null)
        }
        "straighten" => {
            let mut done = false;
            document.edit_mesh(id, "Straighten UVs", |mesh| {
                let corners = mesh.uv_corners(&chosen.faces, &chosen.edges, &chosen.vertices);
                done = mesh.straighten_uvs(&corners, channel);
            })?;
            Ok(json!(done))
        }
        "stitch" => {
            if chosen.edges.is_empty() {
                return Err(anyhow!("select the split edges to stitch"));
            }
            let mut stitched = 0;
            document.edit_mesh(id, "Stitch UVs", |mesh| {
                stitched = mesh.stitch_uvs(&chosen.edges, channel)
            })?;
            Ok(json!(stitched))
        }
        "setDensity" => {
            let texture = payload
                .uint("texture")
                .map_or(DENSITY_TEXTURE, |size| size.clamp(1, 16384) as u32);
            let listed = ids(payload, "ids");
            let meshes: Vec<InstanceId> = if listed.is_empty() {
                vec![id]
            } else {
                listed
                    .into_iter()
                    .filter(|id| {
                        crate::document::geometry::geometry_of(document.arena(), *id).is_some()
                    })
                    .collect()
            };
            let faces_of = |mesh: &EditableMesh| {
                if meshes.len() > 1 {
                    Vec::new()
                } else {
                    chosen.faces_in(mesh)
                }
            };
            let density = match payload.float("density") {
                Some(density) if density > 0.0 && density.is_finite() => density,
                Some(_) => return Err(anyhow!("Texel density must be greater than 0")),
                None => {
                    let (mut uv, mut surface) = (0.0, 0.0);
                    for id in &meshes {
                        let Some(mesh) = sized(document, *id) else {
                            continue;
                        };
                        let faces = faces_of(&mesh);
                        let faces = if faces.is_empty() {
                            mesh.face_ids()
                        } else {
                            faces
                        };
                        uv += mesh.uv_area(&faces, channel);
                        surface += faces.iter().map(|face| mesh.face_area(*face)).sum::<f32>();
                    }
                    if uv <= 1.0e-12 || surface <= 1.0e-9 {
                        return Err(anyhow!("no UVs to measure"));
                    }
                    (uv / surface).sqrt() * texture as f32
                }
            };
            let mut islands = 0;
            let several = meshes.len() > 1;
            if several {
                document.begin_transform("Set texel density");
            }
            let mut result = Ok(());
            for id in &meshes {
                result = document.edit_mesh(*id, "Set texel density", |mesh| {
                    let faces = faces_of(mesh);
                    islands += mesh.set_texel_density(&faces, channel, texture, density);
                });
                if result.is_err() {
                    break;
                }
            }
            if several {
                document.end_transform();
            }
            result?;
            Ok(json!(islands))
        }
        "copyChannel" => {
            let from = match channel {
                UvChannel::Texture => UvChannel::Lightmap,
                UvChannel::Lightmap => UvChannel::Texture,
            };
            document.edit_mesh(id, "Copy UVs", |mesh| mesh.copy_uvs(from, channel))?;
            Ok(Value::Null)
        }
        "clearLightmap" => {
            document.edit_mesh(id, "Clear lightmap UVs", EditableMesh::clear_lightmap_uvs)?;
            Ok(Value::Null)
        }
        other => Err(anyhow!("unknown UV command {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::HostBridge;
    use asterune_game_core::instance::object::Recipe;
    use serde_json::{Value, json};

    use crate::host::StudioHost;

    fn run(host: &StudioHost, command: Value) -> Value {
        host.invoke("document.command", &json!({ "command": command }))
            .unwrap_or_else(|error| panic!("{command}: {error:?}"))
    }

    fn lightmap(host: &StudioHost, id: u64) -> Value {
        host.invoke("uvs.describe", &json!({ "id": id, "channel": "Lightmap" }))
            .expect("describe")
    }

    #[test]
    fn selected_uv_bounds_track_transform() {
        let mut project = crate::test_support::scratch_project("studio-uvs-bounds", "Uvs");
        let block = project
            .document_mut()
            .insert_object(Recipe::Block, None)
            .expect("a block");
        let host = StudioHost::new(project);
        host.invoke("document.select", &json!({ "ids": [block] }))
            .expect("select");
        run(&host, json!({ "command": "geometry.makeEditable" }));
        let bounds = |host: &StudioHost, chosen: Value| -> Vec<f64> {
            let mut request = json!({ "id": block });
            request
                .as_object_mut()
                .unwrap()
                .extend(chosen.as_object().unwrap().clone());
            serde_json::from_value(host.invoke("uvs.describe", &request).unwrap()["bounds"].clone())
                .unwrap_or_default()
        };
        assert!(
            bounds(&host, json!({})).is_empty(),
            "nothing chosen, no box"
        );
        let face = bounds(&host, json!({ "faces": [0] }));
        assert_eq!(face.len(), 4);
        let (width, height) = (face[2] - face[0], face[3] - face[1]);
        assert!(width > 0.0 && height > 0.0, "{face:?}");

        run(
            &host,
            json!({ "command": "uv.transform", "id": block, "faces": [0], "offset": [0.25, -0.125] }),
        );
        let moved = bounds(&host, json!({ "faces": [0] }));
        for (at, by) in [(0, 0.25), (1, -0.125), (2, 0.25), (3, -0.125)] {
            assert!(
                (moved[at] - face[at] - by).abs() < 1e-5,
                "{face:?} -> {moved:?}"
            );
        }
        run(
            &host,
            json!({ "command": "uv.transform", "id": block, "faces": [0], "scale": [2.0, 0.5] }),
        );
        let scaled = bounds(&host, json!({ "faces": [0] }));
        assert!(
            ((scaled[2] - scaled[0]) - width * 2.0).abs() < 1e-5,
            "{scaled:?}"
        );
        assert!(
            ((scaled[3] - scaled[1]) - height * 0.5).abs() < 1e-5,
            "{scaled:?}"
        );

        let vertex = {
            let project = host.project.borrow();
            let geometry =
                crate::document::geometry::geometry_of(project.document().arena(), block)
                    .expect("editable");
            geometry.mesh().live_faces().next().unwrap().1.corners[0].vertex
        };
        let one = bounds(&host, json!({ "vertices": [vertex] }));
        assert_eq!(one.len(), 4, "a vertex's corners have a box too");
    }

    #[test]
    fn uv_commands_unwrap_seamed_block_and_undo_in_one_step() {
        let mut project = crate::test_support::scratch_project("studio-uvs", "Uvs");
        let block = project
            .document_mut()
            .insert_object(Recipe::Block, None)
            .expect("a block");
        let host = StudioHost::new(project);
        host.invoke("document.select", &json!({ "ids": [block] }))
            .expect("select");
        run(&host, json!({ "command": "geometry.makeEditable" }));
        let edges: Vec<[u32; 2]> = {
            let project = host.project.borrow();
            let geometry =
                crate::document::geometry::geometry_of(project.document().arena(), block)
                    .expect("editable");
            geometry
                .mesh()
                .edges()
                .into_iter()
                .map(|edge| [edge.0, edge.1])
                .collect()
        };
        assert_eq!(edges.len(), 12);

        assert_eq!(
            run(
                &host,
                json!({ "command": "uv.markSeams", "id": block, "edges": edges })
            )["count"],
            json!(12)
        );
        assert_eq!(lightmap(&host, block)["seams"].as_u64(), Some(12));
        assert_eq!(
            run(
                &host,
                json!({ "command": "uv.unwrap", "id": block, "channel": "Lightmap" })
            )["count"],
            json!(6),
            "a chart a side"
        );
        let described = lightmap(&host, block);
        assert_eq!(described["lightmap"], json!(true));
        assert_eq!(described["islands"], json!(6));
        let islands = |faces: Value| {
            host.invoke(
                "uvs.describe",
                &json!({ "id": block, "channel": "Lightmap", "faces": faces }),
            )
            .expect("describe")["islands"]
                .as_u64()
        };
        assert_eq!(islands(json!([0])), Some(1), "one side, one chart");
        assert_eq!(islands(json!([0, 1, 2])), Some(3));
        assert_eq!(islands(json!([])), Some(6), "the whole mesh again");

        run(&host, json!({ "command": "undo" }));
        assert_eq!(
            lightmap(&host, block)["lightmap"],
            json!(false),
            "the unwrap was one step"
        );
        assert_eq!(
            lightmap(&host, block)["seams"].as_u64(),
            Some(12),
            "the seams were another"
        );

        let texture = |host: &StudioHost| {
            let project = host.project.borrow();
            let geometry =
                crate::document::geometry::geometry_of(project.document().arena(), block).unwrap();
            geometry.mesh().faces[0]
                .corners
                .iter()
                .map(|corner| corner.uv)
                .collect::<Vec<_>>()
        };
        let before = texture(&host);
        host.invoke("document.beginTransform", &json!({ "label": "Move UVs" }))
            .expect("begin");
        for _ in 0..3 {
            run(
                &host,
                json!({ "command": "uv.transform", "id": block, "faces": [0], "offset": [0.1, 0.0] }),
            );
        }
        host.invoke("document.endTransform", &Value::Null)
            .expect("end");
        let moved = texture(&host);
        for (now, was) in moved.iter().zip(&before) {
            assert!(
                (now.x - was.x - 0.3).abs() < 1e-5 && now.y == was.y,
                "moved 0.3 in U: {now} from {was}"
            );
        }
        run(&host, json!({ "command": "undo" }));
        assert_eq!(texture(&host), before, "the whole drag undoes at once");
        assert_eq!(
            lightmap(&host, block)["seams"].as_u64(),
            Some(12),
            "and nothing before it"
        );

        let refused = host.invoke(
            "document.command",
            &json!({ "command": { "command": "uv.stitch", "id": block } }),
        );
        assert!(refused.is_err(), "stitch needs edges");
    }

    #[test]
    fn even_density_matches_several_meshes_in_one_step() {
        let mut project = crate::test_support::scratch_project("studio-uv-density", "Uvs");
        let document = project.document_mut();
        let small = document
            .insert_object(Recipe::Block, None)
            .expect("a block");
        let large = document
            .insert_object(Recipe::Block, None)
            .expect("a block");
        document
            .set_reflected_property(
                large,
                "Geometry.Size",
                asterune_game_core::reflection::Variant::Vector3([4.0, 4.0, 4.0]),
            )
            .expect("a larger block");
        let host = StudioHost::new(project);
        for id in [small, large] {
            host.invoke("document.select", &json!({ "ids": [id] }))
                .expect("select");
            run(&host, json!({ "command": "geometry.makeEditable" }));
        }
        let density = |id: u64| {
            host.invoke("uvs.describe", &json!({ "id": id, "texture": 256 }))
                .expect("describe")["density"]
                .as_f64()
                .expect("a density")
        };
        run(
            &host,
            json!({ "command": "uv.transform", "id": large, "faces": [0, 1, 2, 3, 4, 5], "scale": [0.5, 0.5] }),
        );
        let (a, b) = (density(small), density(large));
        assert!((b * 2.0 - a).abs() < 0.01, "half the density: {a} {b}");
        let doubled = host
            .invoke("uvs.describe", &json!({ "id": small, "texture": 512 }))
            .expect("describe")["density"]
            .as_f64()
            .expect("a density");
        assert!(
            (doubled - a * 2.0).abs() < 1e-6,
            "twice the texture, twice the texels: {doubled} {a}"
        );

        run(
            &host,
            json!({ "command": "uv.setDensity", "ids": [small, large], "texture": 256 }),
        );
        let (a2, b2) = (density(small), density(large));
        assert!((a2 - b2).abs() < 0.01, "evened out: {a2} {b2}");
        assert!(
            a2 < a.max(b) && a2 > a.min(b),
            "between where they were: {a2}"
        );

        run(&host, json!({ "command": "undo" }));
        assert!(
            (density(small) - a).abs() < 1e-6 && (density(large) - b).abs() < 1e-6,
            "one undo puts both back"
        );
    }
}
