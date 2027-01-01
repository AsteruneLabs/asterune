use asterune_geometry::mesh::{Corner, Face};
use glam::Vec3;
use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::geometry::{BooleanOp, EdgeKey, EditableMesh, GeometryShape, deform};
use crate::instance::{GeometryComponent, GeometryError, InstanceComponent};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree;
use crate::scripting::objects::object::LuaObject;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::spatial::LuaVec3;
use crate::scripting::values::transform::LuaTransform;
use crate::shared_state::Shared;

#[derive(Clone)]
enum MeshTarget {
    Bound { ctx: Ctx, id: u64 },
    Loose(Shared<EditableMesh>),
}

#[derive(Clone)]
pub(crate) struct LuaMesh {
    target: MeshTarget,
}

impl LuaMesh {
    fn loose(mesh: EditableMesh) -> Self {
        Self {
            target: MeshTarget::Loose(Shared::new(mesh)),
        }
    }

    fn read<T>(&self, read: impl FnOnce(&EditableMesh) -> T) -> mlua::Result<T> {
        match &self.target {
            MeshTarget::Loose(mesh) => Ok(read(&mesh.borrow())),
            MeshTarget::Bound { ctx, id } => {
                let world = ctx.world.borrow();
                Ok(read(held(&world, *id)?.mesh()))
            }
        }
    }

    fn edit<T>(&self, edit: impl FnOnce(&mut EditableMesh) -> T) -> mlua::Result<T> {
        match &self.target {
            MeshTarget::Loose(mesh) => Ok(edit(&mut mesh.borrow_mut())),
            MeshTarget::Bound { ctx, id } => {
                let mut world = ctx.world.borrow_mut();
                held(&world, *id)?;
                world.edit_object_mesh(*id, edit).map_err(csg_error)
            }
        }
    }

    fn snapshot(&self) -> mlua::Result<EditableMesh> {
        self.read(EditableMesh::clone)
    }

    fn commit(&self, mesh: EditableMesh) -> mlua::Result<()> {
        if let MeshTarget::Bound { .. } = &self.target
            && mesh.triangle_count() > crate::instance::geometry::TRIANGLE_BUDGET
        {
            return Err(mlua::Error::runtime(GeometryError::TooLarge {
                triangles: mesh.triangle_count(),
                budget: crate::instance::geometry::TRIANGLE_BUDGET,
            }));
        }
        self.edit(|current| *current = mesh)
    }

    fn bound_target(&self, name: &str) -> mlua::Result<(&Ctx, u64)> {
        match &self.target {
            MeshTarget::Bound { ctx, id } => Ok((ctx, *id)),
            MeshTarget::Loose(_) => Err(mlua::Error::runtime(format!(
                "{name} is only for the mesh of an Object (object:GetComponent(Geometry):GetMesh())"
            ))),
        }
    }

    fn read_geometry<T>(
        &self,
        name: &str,
        read: impl FnOnce(&GeometryComponent) -> T,
    ) -> mlua::Result<T> {
        let (ctx, id) = self.bound_target(name)?;
        let world = ctx.world.borrow();
        Ok(read(held(&world, id)?))
    }

    fn edit_geometry<T>(
        &self,
        name: &str,
        edit: impl FnOnce(&mut GeometryComponent) -> T,
    ) -> mlua::Result<T> {
        let (ctx, id) = self.bound_target(name)?;
        let mut world = ctx.world.borrow_mut();
        held(&world, id)?;
        world
            .edit_builtin(
                id,
                crate::instance::object::ComponentKind::Geometry,
                "Geometry.Mesh",
                |object| {
                    let geometry = object
                        .geometry
                        .as_mut()
                        .and_then(|geometry| geometry.source.mesh_mut())
                        .expect("checked");
                    edit(geometry)
                },
            )
            .map_err(|error| mlua::Error::runtime(error.to_string()))
    }
}

fn vertex_range(
    mesh: &EditableMesh,
    first: Option<i64>,
    count: Option<i64>,
) -> mlua::Result<std::ops::Range<usize>> {
    let slots = mesh.vertex_slots();
    let first = first.unwrap_or(0);
    let start = usize::try_from(first)
        .ok()
        .filter(|start| *start <= slots)
        .ok_or_else(|| {
            mlua::Error::runtime(format!(
                "there is no vertex {first} in this mesh (ids run from 0 to {})",
                slots.saturating_sub(1)
            ))
        })?;
    let end = match count {
        None => slots,
        Some(count) => usize::try_from(count)
            .ok()
            .and_then(|count| start.checked_add(count))
            .filter(|end| *end <= slots)
            .ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "the mesh has {slots} vertices, ids 0 to {}; {count} from {first} runs past the last",
                    slots.saturating_sub(1)
                ))
            })?,
    };
    Ok(start..end)
}

fn named_weights(table: &mlua::Table) -> mlua::Result<Vec<(String, f32)>> {
    let mut weights = Vec::new();
    for pair in table.clone().pairs::<String, f32>() {
        let (name, weight) =
            pair.map_err(|_| mlua::Error::runtime("weights are a table of bone name = number"))?;
        if !weight.is_finite() || weight < 0.0 {
            return Err(mlua::Error::runtime(
                "a weight is a finite number of at least 0",
            ));
        }
        weights.push((name, weight));
    }
    Ok(weights)
}

fn bone_weights(
    deformation: &deform::MeshDeformation,
    named: &[(String, f32)],
) -> mlua::Result<Vec<(u8, f32)>> {
    named
        .iter()
        .map(|(name, weight)| {
            deformation
                .bone_index(name)
                .map(|bone| (bone as u8, *weight))
                .ok_or_else(|| {
                    mlua::Error::runtime(format!(
                        "there is no bone {name:?}; bind it with BindSkin first"
                    ))
                })
        })
        .collect()
}

fn positions_of(value: &Value) -> mlua::Result<Vec<Vec3>> {
    let positions = match value {
        Value::Buffer(buffer) => {
            let bytes = buffer.to_vec();
            if bytes.len() % 12 != 0 {
                return Err(mlua::Error::runtime(
                    "a position buffer holds 12 bytes (three f32) per vertex",
                ));
            }
            bytes
                .as_chunks::<12>()
                .0
                .iter()
                .map(|chunk| {
                    let float = |at: usize| {
                        f32::from_le_bytes([chunk[at], chunk[at + 1], chunk[at + 2], chunk[at + 3]])
                    };
                    Vec3::new(float(0), float(4), float(8))
                })
                .collect::<Vec<_>>()
        }
        Value::Table(table) => {
            let mut positions = Vec::with_capacity(table.raw_len());
            for value in table.clone().sequence_values::<Value>() {
                positions.push(match value? {
                    Value::Vector(vector) => Vec3::new(vector.x(), vector.y(), vector.z()),
                    Value::UserData(data) => data
                        .borrow::<LuaVec3>()
                        .map(|vector| vector.0)
                        .map_err(|_| mlua::Error::runtime("positions are Vector3s"))?,
                    _ => {
                        return Err(mlua::Error::runtime("positions are Vector3s"));
                    }
                });
            }
            positions
        }
        _ => {
            return Err(mlua::Error::runtime(
                "positions are a table of Vector3s or a buffer",
            ));
        }
    };
    if positions.iter().any(|position| !position.is_finite()) {
        return Err(mlua::Error::runtime("positions must be finite"));
    }
    Ok(positions)
}

fn missing_geometry() -> mlua::Error {
    mlua::Error::runtime("Geometry has no editable mesh; call MakeEditable() first")
}

fn held(world: &crate::world::World, id: u64) -> mlua::Result<&GeometryComponent> {
    world
        .object(id)
        .ok_or_else(|| mlua::Error::runtime("Object is destroyed"))?
        .geometry
        .as_ref()
        .and_then(|geometry| geometry.source.mesh())
        .ok_or_else(missing_geometry)
}

fn csg_error(error: crate::world::CsgError) -> mlua::Error {
    match error {
        crate::world::CsgError::Destroyed(_) => mlua::Error::runtime("Object is destroyed"),
        crate::world::CsgError::Refused(reason) => mlua::Error::runtime(reason),
    }
}

fn object_mesh(
    object: &crate::scripting::objects::object::LuaObject,
) -> mlua::Result<EditableMesh> {
    object
        .read_object(|object| {
            object
                .geometry
                .as_ref()
                .map(crate::instance::geometry::mesh_of)
        })?
        .ok_or_else(|| mlua::Error::runtime("that Object has no Geometry"))
}

fn face_id(mesh: &EditableMesh, face: i64) -> mlua::Result<usize> {
    let index = usize::try_from(face)
        .ok()
        .filter(|face| mesh.is_face(*face));
    index.ok_or_else(|| mlua::Error::runtime(format!("there is no face {face} in this mesh")))
}

fn uv_channel(name: Option<String>) -> mlua::Result<asterune_geometry::UvChannel> {
    match name.as_deref() {
        None => Ok(asterune_geometry::UvChannel::Texture),
        Some(name) => asterune_geometry::UvChannel::named(name).ok_or_else(|| {
            mlua::Error::runtime(format!(
                "there is no UV channel {name:?} (Texture or Lightmap)"
            ))
        }),
    }
}

fn vertex_id(mesh: &EditableMesh, vertex: i64) -> mlua::Result<u32> {
    u32::try_from(vertex)
        .ok()
        .filter(|vertex| (*vertex as usize) < mesh.vertex_slots())
        .ok_or_else(|| {
            mlua::Error::runtime(format!(
                "there is no vertex {vertex} in this mesh (ids start at 0)"
            ))
        })
}

fn face_list(mesh: &EditableMesh, faces: Vec<i64>) -> mlua::Result<Vec<usize>> {
    faces.into_iter().map(|face| face_id(mesh, face)).collect()
}

fn edge_of(value: &Vec<i64>) -> mlua::Result<EdgeKey> {
    match value.as_slice() {
        [first, second] => Ok(EdgeKey::new(
            u32::try_from(*first).unwrap_or(u32::MAX),
            u32::try_from(*second).unwrap_or(u32::MAX),
        )),
        _ => Err(mlua::Error::runtime(
            "an edge is a table of exactly two vertex ids, like {4, 9}",
        )),
    }
}

fn edge_list(edges: Vec<Vec<i64>>) -> mlua::Result<Vec<EdgeKey>> {
    edges.iter().map(edge_of).collect()
}

fn number_table(lua: &Lua, values: impl IntoIterator<Item = i64>) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    for value in values {
        table.push(value)?;
    }
    Ok(table)
}

fn edge_table(lua: &Lua, edges: impl IntoIterator<Item = EdgeKey>) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    for edge in edges {
        table.push(number_table(lua, [i64::from(edge.0), i64::from(edge.1)])?)?;
    }
    Ok(table)
}

fn other_mesh(value: &Value) -> mlua::Result<EditableMesh> {
    if let Value::UserData(data) = value {
        if let Ok(mesh) = data.borrow::<LuaMesh>() {
            return mesh.snapshot();
        }
        if let Ok(object) = data.borrow::<LuaObject>() {
            return object_mesh(&object);
        }
    }
    Err(mlua::Error::runtime("expected a Mesh or an Object"))
}

impl UserData for LuaMesh {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Mesh");
        fields.add_field_method_get("VertexCount", |_, this| {
            this.read(|mesh| mesh.vertex_count() as i64)
        });
        fields.add_field_method_get("FaceCount", |_, this| {
            this.read(|mesh| mesh.face_count() as i64)
        });
        fields.add_field_method_get("TriangleCount", |_, this| {
            this.read(|mesh| mesh.triangle_count() as i64)
        });
        fields.add_field_method_get("CollisionUpdates", |_, this| {
            this.read_geometry("CollisionUpdates", |geometry| {
                geometry.collision_follows_mesh()
            })
        });
        fields.add_field_method_set("CollisionUpdates", |_, this, follows: bool| {
            this.edit_geometry("CollisionUpdates", |geometry| {
                geometry.set_collision_follows_mesh(follows)
            })
        });
        fields.add_field_method_get("SmoothingAngle", |_, this| {
            this.read(|mesh| mesh.smooth_angle)
        });
        fields.add_field_method_set("SmoothingAngle", |_, this, value: f32| {
            this.edit(|mesh| mesh.smooth_angle = value.clamp(0.0, 180.0))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("GetVertices", |lua, this, ()| {
            let vertices = this.read(EditableMesh::used_vertices)?;
            number_table(lua, vertices.into_iter().map(i64::from))
        });
        methods.add_method("GetFaces", |lua, this, ()| {
            let faces = this.read(EditableMesh::face_ids)?;
            number_table(lua, faces.into_iter().map(|face| face as i64))
        });
        methods.add_method("GetEdges", |lua, this, ()| {
            let edges = this.read(EditableMesh::edges)?;
            edge_table(lua, edges)
        });
        methods.add_method("GetVertexPosition", |_, this, vertex: i64| {
            this.read(|mesh| {
                let vertex = vertex_id(mesh, vertex)?;
                Ok(LuaVec3(mesh.positions[vertex as usize]))
            })?
        });
        methods.add_method(
            "SetVertexPosition",
            |_, this, (vertex, position): (i64, LuaVec3)| {
                this.edit(|mesh| {
                    let vertex = vertex_id(mesh, vertex)?;
                    mesh.set_vertex_position(vertex, position.0);
                    Ok(())
                })?
            },
        );
        methods.add_method("GetFaceVertices", |lua, this, face: i64| {
            let vertices = this.read(|mesh| {
                let face = face_id(mesh, face)?;
                Ok::<_, mlua::Error>(
                    mesh.faces[face]
                        .vertices()
                        .map(i64::from)
                        .collect::<Vec<_>>(),
                )
            })??;
            number_table(lua, vertices)
        });
        methods.add_method(
            "SetFaceVertices",
            |_, this, (face, vertices): (i64, Vec<i64>)| {
                this.edit(|mesh| {
                    let face = face_id(mesh, face)?;
                    if vertices.len() < 3 {
                        return Err(mlua::Error::runtime("a face needs at least three vertices"));
                    }
                    let mut corners = Vec::with_capacity(vertices.len());
                    for vertex in vertices {
                        corners.push(Corner::bare(vertex_id(mesh, vertex)?));
                    }
                    let material = mesh.faces[face].material;
                    let smooth = mesh.faces[face].smooth;
                    mesh.faces[face] = Face {
                        corners,
                        material,
                        smooth,
                    };
                    Ok(())
                })?
            },
        );
        methods.add_method("GetFaceNormal", |_, this, face: i64| {
            this.read(|mesh| {
                let face = face_id(mesh, face)?;
                Ok(LuaVec3(mesh.face_normal(face)))
            })?
        });
        methods.add_method("GetFaceCenter", |_, this, face: i64| {
            this.read(|mesh| {
                let face = face_id(mesh, face)?;
                Ok(LuaVec3(mesh.face_centroid(face)))
            })?
        });
        methods.add_method("GetFaceArea", |_, this, face: i64| {
            this.read(|mesh| {
                let face = face_id(mesh, face)?;
                Ok(mesh.face_area(face))
            })?
        });
        methods.add_method("GetFaceEdges", |lua, this, face: i64| {
            let edges = this.read(|mesh| {
                let face = face_id(mesh, face)?;
                Ok::<_, mlua::Error>(mesh.face_edges(face))
            })??;
            edge_table(lua, edges)
        });
        methods.add_method(
            "GetFaceUVs",
            |lua, this, (face, channel): (i64, Option<String>)| {
                let channel = uv_channel(channel)?;
                let uvs = this.read(|mesh| {
                    let face = face_id(mesh, face)?;
                    Ok::<_, mlua::Error>(
                        mesh.faces[face]
                            .corners
                            .iter()
                            .map(|corner| corner.uv_in(channel))
                            .collect::<Vec<_>>(),
                    )
                })??;
                let table = lua.create_table()?;
                for uv in uvs {
                    table.push(LuaVec2(uv))?;
                }
                Ok(table)
            },
        );
        methods.add_method(
            "SetFaceUVs",
            |_, this, (face, uvs, channel): (i64, Vec<LuaVec2>, Option<String>)| {
                let channel = uv_channel(channel)?;
                this.edit(|mesh| {
                    let face = face_id(mesh, face)?;
                    if uvs.len() != mesh.faces[face].corners.len() {
                        return Err(mlua::Error::runtime(
                            "a face needs exactly one UV per corner",
                        ));
                    }
                    for (corner, uv) in mesh.faces[face].corners.iter_mut().zip(uvs) {
                        corner.set_uv_in(channel, uv.0);
                    }
                    Ok(())
                })?
            },
        );
        methods.add_method(
            "Unwrap",
            |_, this, (faces, channel, margin): (Option<Vec<i64>>, Option<String>, Option<f32>)| {
                let channel = uv_channel(channel)?;
                this.edit(|mesh| {
                    let faces = face_list(mesh, faces.unwrap_or_default())?;
                    Ok::<_, mlua::Error>(
                        mesh.unwrap_uvs(&faces, channel, margin.unwrap_or(0.01)) as i64
                    )
                })?
            },
        );
        methods.add_method(
            "PackUVs",
            |_,
             this,
             (faces, channel, margin, rotate): (
                Option<Vec<i64>>,
                Option<String>,
                Option<f32>,
                Option<bool>,
            )| {
                let channel = uv_channel(channel)?;
                this.edit(|mesh| {
                    let faces = face_list(mesh, faces.unwrap_or_default())?;
                    Ok::<_, mlua::Error>(mesh.pack_uvs(
                        &faces,
                        channel,
                        margin.unwrap_or(0.01),
                        rotate.unwrap_or(true),
                    ) as i64)
                })?
            },
        );
        methods.add_method("GetUVIslands", |lua, this, channel: Option<String>| {
            let channel = uv_channel(channel)?;
            let islands = this.read(|mesh| mesh.uv_islands(&[], channel))?;
            let table = lua.create_table()?;
            for island in islands {
                table.push(number_table(
                    lua,
                    island.into_iter().map(|face| face as i64),
                )?)?;
            }
            Ok(table)
        });
        methods.add_method("GetSeams", |lua, this, ()| {
            let mut seams: Vec<EdgeKey> = this.read(|mesh| mesh.seams().into_iter().collect())?;
            seams.sort_unstable_by_key(|edge| (edge.0, edge.1));
            edge_table(lua, seams)
        });
        methods.add_method(
            "SetSeams",
            |_, this, (edges, seam): (Vec<Vec<i64>>, Option<bool>)| {
                let edges = edge_list(edges)?;
                this.edit(|mesh| mesh.set_seams(&edges, seam.unwrap_or(true)) as i64)
            },
        );
        methods.add_method(
            "GetTexelDensity",
            |_, this, (faces, channel, texture): (Option<Vec<i64>>, Option<String>, Option<u32>)| {
                let channel = uv_channel(channel)?;
                this.read(|mesh| {
                    let faces = face_list(mesh, faces.unwrap_or_default())?;
                    Ok::<_, mlua::Error>(mesh.texel_density(&faces, channel, texture.unwrap_or(1024).max(1)))
                })?
            },
        );
        methods.add_method(
            "SetTexelDensity",
            |_,
             this,
             (density, faces, channel, texture): (
                f32,
                Option<Vec<i64>>,
                Option<String>,
                Option<u32>,
            )| {
                if !(density > 0.0 && density.is_finite()) {
                    return Err(mlua::Error::runtime("a texel density is above 0"));
                }
                let channel = uv_channel(channel)?;
                this.edit(|mesh| {
                    let faces = face_list(mesh, faces.unwrap_or_default())?;
                    Ok::<_, mlua::Error>(mesh.set_texel_density(
                        &faces,
                        channel,
                        texture.unwrap_or(1024).max(1),
                        density,
                    ) as i64)
                })?
            },
        );
        methods.add_method("HasLightmapUVs", |_, this, ()| {
            this.read(EditableMesh::has_lightmap_uvs)
        });
        methods.add_method("ClearLightmapUVs", |_, this, ()| {
            this.edit(EditableMesh::clear_lightmap_uvs)
        });
        methods.add_method("GetFaceNormals", |lua, this, face: i64| {
            let normals = this.read(|mesh| {
                let face = face_id(mesh, face)?;
                Ok::<_, mlua::Error>(mesh.face_normals(face))
            })??;
            let table = lua.create_table()?;
            for normal in normals {
                table.push(LuaVec3(normal))?;
            }
            Ok(table)
        });
        methods.add_method(
            "SetFaceNormals",
            |_, this, (face, normals): (i64, Option<Vec<LuaVec3>>)| {
                this.edit(|mesh| {
                    let face = face_id(mesh, face)?;
                    let normals: Option<Vec<glam::Vec3>> =
                        normals.map(|normals| normals.into_iter().map(|normal| normal.0).collect());
                    if !mesh.set_face_normals(face, normals.as_deref()) {
                        return Err(mlua::Error::runtime(
                            "a face needs exactly one normal per corner",
                        ));
                    }
                    Ok(())
                })?
            },
        );
        methods.add_method("IsFaceSmooth", |_, this, face: i64| {
            this.read(|mesh| {
                let face = face_id(mesh, face)?;
                Ok(mesh.faces[face].smooth)
            })?
        });
        methods.add_method("SetFaceSmooth", |_, this, (face, smooth): (i64, bool)| {
            this.edit(|mesh| {
                let face = face_id(mesh, face)?;
                mesh.faces[face].smooth = smooth;
                Ok(())
            })?
        });
        methods.add_method("SetSmooth", |_, this, smooth: bool| {
            this.edit(|mesh| mesh.set_smooth(smooth))
        });
        methods.add_method("GetFacesTouching", |lua, this, vertex: i64| {
            let faces = this.read(|mesh| {
                let vertex = vertex_id(mesh, vertex)?;
                Ok::<_, mlua::Error>(mesh.vertex_faces(vertex))
            })??;
            number_table(lua, faces.into_iter().map(|face| face as i64))
        });
        methods.add_method("GetFacesAlongEdge", |lua, this, edge: Vec<i64>| {
            let edge = edge_of(&edge)?;
            let faces = this.read(|mesh| mesh.edge_faces(edge))?;
            number_table(lua, faces.into_iter().map(|face| face as i64))
        });

        methods.add_method(
            "GetFacesFacing",
            |lua, this, (direction, tolerance): (LuaVec3, Option<f32>)| {
                let faces =
                    this.read(|mesh| mesh.faces_facing(direction.0, tolerance.unwrap_or(1.0)))?;
                number_table(lua, faces.into_iter().map(|face| face as i64))
            },
        );
        methods.add_method("GetSharpEdges", |lua, this, angle: Option<f32>| {
            let edges = this.read(|mesh| mesh.sharp_edges(angle.unwrap_or(20.0)))?;
            edge_table(lua, edges)
        });

        methods.add_method("AddVertex", |_, this, position: LuaVec3| {
            this.edit(|mesh| i64::from(mesh.add_vertex(position.0)))
        });
        methods.add_method("AddFace", |_, this, vertices: Vec<i64>| {
            this.edit(|mesh| {
                if vertices.len() < 3 {
                    return Err(mlua::Error::runtime("a face needs at least three vertices"));
                }
                let mut corners = Vec::with_capacity(vertices.len());
                for vertex in vertices {
                    corners.push(vertex_id(mesh, vertex)?);
                }
                let face = mesh.add_face(&corners);
                if face == usize::MAX {
                    return Err(mlua::Error::runtime(
                        "that face repeats a vertex, so it has no surface",
                    ));
                }
                Ok(face as i64)
            })?
        });
        methods.add_method(
            "AddTriangle",
            |_, this, (first, second, third): (i64, i64, i64)| {
                this.edit(|mesh| {
                    let corners = [
                        vertex_id(mesh, first)?,
                        vertex_id(mesh, second)?,
                        vertex_id(mesh, third)?,
                    ];
                    let face = mesh.add_face(&corners);
                    if face == usize::MAX {
                        return Err(mlua::Error::runtime("that triangle repeats a vertex"));
                    }
                    Ok(face as i64)
                })?
            },
        );
        methods.add_method("RemoveFace", |_, this, face: i64| {
            this.edit(|mesh| {
                let face = face_id(mesh, face)?;
                Ok(mesh.remove_face(face))
            })?
        });
        methods.add_method("RemoveFaces", |_, this, faces: Vec<i64>| {
            this.edit(|mesh| {
                let faces = face_list(mesh, faces)?;
                Ok(mesh.delete_faces(&faces) as i64)
            })?
        });
        methods.add_method("RemoveVertex", |_, this, vertex: i64| {
            this.edit(|mesh| {
                let vertex = vertex_id(mesh, vertex)?;
                Ok(mesh.remove_vertex(vertex) as i64)
            })?
        });

        methods.add_method(
            "ExtrudeFaces",
            |lua, this, (faces, distance): (Vec<i64>, f32)| {
                let lifted = this.edit(|mesh| {
                    let faces = face_list(mesh, faces)?;
                    Ok::<_, mlua::Error>(mesh.extrude_faces(&faces, distance))
                })??;
                number_table(lua, lifted.into_iter().map(|face| face as i64))
            },
        );
        methods.add_method(
            "InsetFaces",
            |lua, this, (faces, amount): (Vec<i64>, f32)| {
                let inner = this.edit(|mesh| {
                    let faces = face_list(mesh, faces)?;
                    Ok::<_, mlua::Error>(mesh.inset_faces(&faces, amount))
                })??;
                number_table(lua, inner.into_iter().map(|face| face as i64))
            },
        );
        methods.add_method(
            "BevelEdges",
            |_, this, (edges, width, segments): (Vec<Vec<i64>>, f32, Option<u32>)| {
                this.edit(|mesh| {
                    let edges = edge_list(edges)?;
                    mesh.bevel_edges(&edges, width, segments.unwrap_or(1));
                    Ok(())
                })?
            },
        );
        methods.add_method(
            "SplitEdge",
            |_, this, (edge, along): (Vec<i64>, Option<f32>)| {
                this.edit(|mesh| {
                    let edge = edge_of(&edge)?;
                    mesh.split_edge(edge, along.unwrap_or(0.5))
                        .map(i64::from)
                        .ok_or_else(|| mlua::Error::runtime("no face in this mesh has that edge"))
                })?
            },
        );
        methods.add_method("CutFace", |_, this, (face, from, to): (i64, i64, i64)| {
            this.edit(|mesh| {
                let face = face_id(mesh, face)?;
                let from = vertex_id(mesh, from)?;
                let to = vertex_id(mesh, to)?;
                mesh.cut_face(face, from, to)
                    .map(|face| face as i64)
                    .ok_or_else(|| {
                        mlua::Error::runtime(
                            "a cut runs between two corners of one face that are not already \
                             next to each other",
                        )
                    })
            })?
        });
        methods.add_method("MergeVertices", |_, this, vertices: Vec<i64>| {
            this.edit(|mesh| {
                let mut ids = Vec::with_capacity(vertices.len());
                for vertex in vertices {
                    ids.push(vertex_id(mesh, vertex)?);
                }
                mesh.merge_vertices(&ids)
                    .map(i64::from)
                    .ok_or_else(|| mlua::Error::runtime("nothing to merge"))
            })?
        });
        methods.add_method("MergeByDistance", |_, this, distance: Option<f32>| {
            this.edit(|mesh| mesh.merge_by_distance(distance.unwrap_or(asterune_geometry::EPSILON)))
        });
        methods.add_method("FillHoles", |_, this, ()| {
            this.edit(|mesh| mesh.fill_holes(0) as i64)
        });
        methods.add_method("Triangulate", |_, this, ()| {
            this.edit(EditableMesh::triangulate)
        });
        methods.add_method("Compact", |_, this, ()| this.edit(EditableMesh::compact));
        methods.add_method("ProjectUVs", |_, this, scale: Option<f32>| {
            this.edit(|mesh| mesh.project_box_uvs(scale.unwrap_or(asterune_geometry::UV_TILE)))
        });

        methods.add_method("Union", |_, this, other: Value| {
            let other = other_mesh(&other)?;
            this.edit(|mesh| combine_into(mesh, &other, BooleanOp::Union))?
        });
        methods.add_method("Subtract", |_, this, other: Value| {
            let other = other_mesh(&other)?;
            this.edit(|mesh| combine_into(mesh, &other, BooleanOp::Difference))?
        });
        methods.add_method("Intersect", |_, this, other: Value| {
            let other = other_mesh(&other)?;
            this.edit(|mesh| combine_into(mesh, &other, BooleanOp::Intersection))?
        });
        methods.add_method("Slice", |_, this, (point, normal): (LuaVec3, LuaVec3)| {
            let (front, back) =
                this.read(|mesh| asterune_geometry::slice(mesh, point.0, normal.0))?;
            this.edit(|mesh| *mesh = front)?;
            Ok(LuaMesh::loose(back))
        });

        methods.add_method("Translate", |_, this, offset: LuaVec3| {
            this.edit(|mesh| mesh.translate(offset.0))
        });
        methods.add_method("Scale", |_, this, factor: LuaVec3| {
            this.edit(|mesh| mesh.scale(factor.0))
        });
        methods.add_method("Transform", |_, this, frame: LuaTransform| {
            this.edit(|mesh| {
                mesh.transform(glam::Affine3A::from_rotation_translation(
                    frame.rotation,
                    frame.position,
                ))
            })
        });
        methods.add_method("Flip", |_, this, ()| this.edit(EditableMesh::flip));

        methods.add_method("GetVolume", |_, this, ()| this.read(EditableMesh::volume));
        methods.add_method("GetSurfaceArea", |_, this, ()| {
            this.read(EditableMesh::surface_area)
        });
        methods.add_method("GetExtent", |_, this, ()| {
            this.read(|mesh| {
                let (minimum, maximum) = mesh.bounds().unwrap_or_default();
                LuaVec3(maximum - minimum)
            })
        });
        methods.add_method("IsClosed", |_, this, ()| {
            this.read(|mesh| {
                let edges = asterune_geometry::EdgeMap::build(mesh);
                edges.is_closed() && edges.is_consistent()
            })
        });

        methods.add_method("Clone", |_, this, ()| Ok(LuaMesh::loose(this.snapshot()?)));
        methods.add_method("Edit", |_, this, edit: mlua::Function| {
            let working = LuaMesh::loose(this.snapshot()?);
            edit.call::<()>(working.clone())?;
            let MeshTarget::Loose(mesh) = &working.target else {
                unreachable!("a working copy is loose");
            };
            let mesh = mesh.borrow().clone();
            this.commit(mesh)
        });
        methods.add_method(
            "GetVertexPositions",
            |lua, this, (first, count): (Option<i64>, Option<i64>)| {
                let positions = this.read(|mesh| {
                    vertex_range(mesh, first, count).map(|range| mesh.positions[range].to_vec())
                })??;
                let table = lua.create_table_with_capacity(positions.len(), 0)?;
                for position in positions {
                    table.push(LuaVec3(position))?;
                }
                Ok(table)
            },
        );
        methods.add_method(
            "GetVertexBuffer",
            |lua, this, (first, count): (Option<i64>, Option<i64>)| {
                let bytes = this.read(|mesh| {
                    vertex_range(mesh, first, count).map(|range| {
                        mesh.positions[range]
                            .iter()
                            .flat_map(|position| position.to_array())
                            .flat_map(f32::to_le_bytes)
                            .collect::<Vec<u8>>()
                    })
                })??;
                lua.create_buffer(bytes)
            },
        );
        methods.add_method(
            "SetVertexPositions",
            |_, this, (first, positions): (i64, Value)| {
                let positions = positions_of(&positions)?;
                this.edit(|mesh| {
                    let range = vertex_range(mesh, Some(first), Some(positions.len() as i64))?;
                    mesh.positions[range].copy_from_slice(&positions);
                    Ok(())
                })?
            },
        );
        methods.add_method("BindSkin", |_, this, bones: Vec<Value>| {
            let MeshTarget::Bound { ctx, id } = &this.target else {
                return Err(mlua::Error::runtime(
                    "BindSkin is only for the mesh of an Object (object:GetComponent(Geometry):GetMesh())",
                ));
            };
            if bones.len() > deform::MAX_BONES {
                return Err(mlua::Error::runtime(format!(
                    "a skin has at most {} bones",
                    deform::MAX_BONES
                )));
            }
            let mut rest = Vec::with_capacity(bones.len());
            {
                let world = ctx.world.borrow();
                let mesh = world.world_pose(*id).map(|pose| (pose.position, pose.rotation));
                let rig = world.skin_rig(*id);
                for bone in bones {
                    let node = tree::tree_instance_reference(bone)?
                        .and_then(|bone| world.node(bone));
                    let pose = node.and_then(|node| match &node.component {
                        InstanceComponent::Object(child) if node.parent == Some(*id) => {
                            Some((child.frame.position, child.frame.rotation))
                        }
                        InstanceComponent::Object(_)
                            if node.id != *id
                                && rig.is_some_and(|rig| {
                                    world.instances().is_descendant_of(node.id, rig)
                                }) =>
                        {
                            let (position, rotation) = mesh?;
                            let part = world.world_pose(node.id)?;
                            let inverse = rotation.inverse();
                            Some((
                                inverse * (part.position - position),
                                (inverse * part.rotation).normalize(),
                            ))
                        }
                        _ => None,
                    });
                    let (Some(node), Some((rest_position, rest_rotation))) = (node, pose) else {
                        return Err(mlua::Error::runtime(
                            "each bone is an Object: a child of the skinned Object, or one under the same Animator",
                        ));
                    };
                    if rest
                        .iter()
                        .any(|bone: &deform::SkinBone| bone.name == node.name)
                    {
                        return Err(mlua::Error::runtime(format!(
                            "two bones are named {:?}; a skin finds its bones by name",
                            node.name
                        )));
                    }
                    rest.push(deform::SkinBone {
                        name: node.name.clone(),
                        rest_position,
                        rest_rotation,
                    });
                }
            }
            this.edit_geometry("BindSkin", |geometry| {
                let deformation = geometry.deformation_mut();
                let old: Vec<String> = deformation
                    .bones
                    .iter()
                    .map(|bone| bone.name.clone())
                    .collect();
                let remap: Vec<u8> = old
                    .iter()
                    .map(|name| {
                        rest.iter()
                            .position(|bone| bone.name == *name)
                            .map_or(deform::NO_BONE, |index| index as u8)
                    })
                    .collect();
                deformation.bones = rest;
                for slot in 0..deformation.weights.len() {
                    let weights: Vec<(u8, f32)> = deformation
                        .vertex_weights(slot)
                        .into_iter()
                        .filter_map(|(bone, weight)| {
                            let bone = *remap.get(usize::from(bone))?;
                            (bone != deform::NO_BONE).then_some((bone, weight))
                        })
                        .collect();
                    deformation.set_vertex_weights(slot, &weights);
                }
            })
        });
        methods.add_method("ClearSkin", |_, this, ()| {
            this.edit_geometry("ClearSkin", |geometry| {
                let deformation = geometry.deformation_mut();
                deformation.bones.clear();
                deformation.weights.clear();
            })
        });
        methods.add_method("GetSkinBones", |lua, this, ()| {
            let names = this.read_geometry("GetSkinBones", |geometry| {
                geometry
                    .deformation()
                    .map(|deformation| {
                        deformation
                            .bones
                            .iter()
                            .map(|bone| bone.name.clone())
                            .collect()
                    })
                    .unwrap_or_else(Vec::<String>::new)
            })?;
            lua.create_sequence_from(names)
        });
        methods.add_method(
            "SetVertexWeights",
            |_, this, (vertex, weights): (i64, mlua::Table)| {
                let slot = this.read(|mesh| vertex_id(mesh, vertex))?? as usize;
                let named = named_weights(&weights)?;
                this.edit_geometry("SetVertexWeights", |geometry| {
                    let deformation = geometry.deformation_mut();
                    let weights = bone_weights(deformation, &named)?;
                    deformation.set_vertex_weights(slot, &weights);
                    Ok(())
                })?
            },
        );
        methods.add_method(
            "SetSkinWeights",
            |_, this, (first, rows): (i64, mlua::Table)| {
                let range = this
                    .read(|mesh| vertex_range(mesh, Some(first), Some(rows.raw_len() as i64)))??;
                let named = rows
                    .sequence_values::<mlua::Table>()
                    .map(|row| named_weights(&row?))
                    .collect::<mlua::Result<Vec<_>>>()?;
                this.edit_geometry("SetSkinWeights", |geometry| {
                    let deformation = geometry.deformation_mut();
                    let weights = named
                        .iter()
                        .map(|row| bone_weights(deformation, row))
                        .collect::<mlua::Result<Vec<_>>>()?;
                    for (slot, weights) in range.zip(weights) {
                        deformation.set_vertex_weights(slot, &weights);
                    }
                    Ok(())
                })?
            },
        );
        methods.add_method("GetVertexWeights", |lua, this, vertex: i64| {
            let slot = this.read(|mesh| vertex_id(mesh, vertex))?? as usize;
            let weights = this.read_geometry("GetVertexWeights", |geometry| {
                geometry
                    .deformation()
                    .map(|deformation| {
                        deformation
                            .vertex_weights(slot)
                            .into_iter()
                            .filter_map(|(bone, weight)| {
                                Some((
                                    deformation.bones.get(usize::from(bone))?.name.clone(),
                                    weight,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_else(Vec::new)
            })?;
            let table = lua.create_table()?;
            for (name, weight) in weights {
                table.set(name, f64::from(weight))?;
            }
            Ok(table)
        });
        methods.add_method("AutoSkin", |_, this, ()| {
            let positions = this.read(|mesh| mesh.positions.clone())?;
            let size = match &this.target {
                MeshTarget::Bound { ctx, id } => ctx
                    .world
                    .borrow()
                    .object(*id)
                    .and_then(|object| object.geometry.as_ref())
                    .map(|geometry| geometry.size),
                MeshTarget::Loose(_) => None,
            };
            this.edit_geometry("AutoSkin", |geometry| {
                let scale = geometry.scale_for(size.unwrap_or(geometry.extent()));
                let deformation = geometry.deformation_mut();
                if deformation.bones.is_empty() {
                    return Err(mlua::Error::runtime("bind bones with BindSkin first"));
                }
                deformation.auto_weight(&positions, scale);
                Ok(())
            })?
        });
        methods.add_method(
            "AddMorphTarget",
            |_, this, (name, deltas): (String, Value)| {
                let deltas = positions_of(&deltas)?;
                let slots = this.read(EditableMesh::vertex_slots)?;
                if deltas.len() > slots {
                    return Err(mlua::Error::runtime(format!(
                        "the mesh has {slots} vertices; a morph target gives at most one offset each"
                    )));
                }
                this.edit_geometry("AddMorphTarget", |geometry| {
                    let deformation = geometry.deformation_mut();
                    if let Some(morph) = deformation.morph_mut(&name) {
                        morph.deltas = deltas;
                        return Ok(());
                    }
                    if deformation.morphs.len() >= deform::MAX_MORPHS {
                        return Err(mlua::Error::runtime(format!(
                            "a mesh has at most {} morph targets",
                            deform::MAX_MORPHS
                        )));
                    }
                    deformation.morphs.push(deform::MorphTarget {
                        name,
                        deltas,
                        weight: 0.0,
                    });
                    Ok(())
                })?
            },
        );
        methods.add_method("RemoveMorphTarget", |_, this, name: String| {
            this.edit_geometry("RemoveMorphTarget", |geometry| {
                geometry
                    .deformation_mut()
                    .morphs
                    .retain(|morph| morph.name != name)
            })
        });
        methods.add_method("GetMorphTargets", |lua, this, ()| {
            let names = this.read_geometry("GetMorphTargets", |geometry| {
                geometry
                    .deformation()
                    .map(|deformation| {
                        deformation
                            .morphs
                            .iter()
                            .map(|morph| morph.name.clone())
                            .collect()
                    })
                    .unwrap_or_else(Vec::<String>::new)
            })?;
            lua.create_sequence_from(names)
        });
        methods.add_method(
            "SetMorphWeight",
            |_, this, (name, weight): (String, f32)| {
                if !weight.is_finite() {
                    return Err(mlua::Error::runtime("a morph weight must be finite"));
                }
                this.edit_geometry("SetMorphWeight", |geometry| {
                    match geometry.deformation_mut().morph_mut(&name) {
                        Some(morph) => {
                            morph.weight = weight;
                            Ok(())
                        }
                        None => Err(mlua::Error::runtime(format!(
                            "there is no morph target {name:?} in this mesh"
                        ))),
                    }
                })?
            },
        );
        methods.add_method("GetMorphWeight", |_, this, name: String| {
            this.read_geometry("GetMorphWeight", |geometry| {
                geometry
                    .deformation()
                    .and_then(|deformation| {
                        deformation.morphs.iter().find(|morph| morph.name == name)
                    })
                    .map(|morph| f64::from(morph.weight))
                    .ok_or_else(|| {
                        mlua::Error::runtime(format!(
                            "there is no morph target {name:?} in this mesh"
                        ))
                    })
            })?
        });
        methods.add_method("GetPosedVertexPosition", |_, this, vertex: i64| {
            let MeshTarget::Bound { ctx, id } = &this.target else {
                return Err(mlua::Error::runtime(
                    "GetPosedVertexPosition is only for the mesh of an Object (object:GetComponent(Geometry):GetMesh())",
                ));
            };
            let slot = this.read(|mesh| vertex_id(mesh, vertex))?? as usize;
            ctx.world
                .borrow()
                .posed_vertex(*id, slot)
                .map(LuaVec3)
                .ok_or_else(missing_geometry)
        });
        methods.add_method("UpdateCollision", |_, this, ()| {
            this.edit_geometry("UpdateCollision", |geometry| {
                if !geometry.collision_follows_mesh() {
                    geometry.refresh_collision();
                }
            })
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            this.read(|mesh| {
                format!(
                    "Mesh({} vertices, {} faces)",
                    mesh.vertex_count(),
                    mesh.face_count()
                )
            })
        });
    }
}

fn combine_into(mesh: &mut EditableMesh, other: &EditableMesh, op: BooleanOp) -> mlua::Result<()> {
    let result = asterune_geometry::boolean(mesh, other, op, None);
    if result.is_empty() {
        return Err(mlua::Error::runtime(GeometryError::Empty));
    }
    if result.triangle_count() > crate::instance::geometry::TRIANGLE_BUDGET {
        return Err(mlua::Error::runtime(GeometryError::TooLarge {
            triangles: result.triangle_count(),
            budget: crate::instance::geometry::TRIANGLE_BUDGET,
        }));
    }
    *mesh = result;
    Ok(())
}

pub(crate) fn install_mesh_type(lua: &Lua, globals: &mlua::Table) -> mlua::Result<()> {
    let mesh = lua.create_table()?;
    mesh.set(
        "new",
        lua.create_function(|_, ()| Ok(LuaMesh::loose(EditableMesh::new())))?,
    )?;
    for (name, shape) in [
        ("box", GeometryShape::Block),
        ("ball", GeometryShape::Ball),
        ("cylinder", GeometryShape::Cylinder),
        ("wedge", GeometryShape::Wedge),
        ("cornerWedge", GeometryShape::CornerWedge),
        ("prism", GeometryShape::Prism),
        ("pyramid", GeometryShape::Pyramid),
    ] {
        mesh.set(
            name,
            lua.create_function(move |_, size: Option<LuaVec3>| {
                let size = size.map_or(Vec3::splat(4.0), |size| size.0);
                Ok(LuaMesh::loose(asterune_geometry::part_mesh(shape, size)))
            })?,
        )?;
    }
    mesh.set(
        "fromObject",
        lua.create_function(|_, object: Value| {
            let Value::UserData(data) = &object else {
                return Err(mlua::Error::runtime("expected an Object"));
            };
            let object = data
                .borrow::<LuaObject>()
                .map_err(|_| mlua::Error::runtime("expected an Object"))?;
            let mesh = object_mesh(&object)?;
            Ok(LuaMesh::loose(mesh))
        })?,
    )?;
    globals.set("Mesh", mesh)?;
    Ok(())
}

impl LuaMesh {
    pub(crate) fn bound(ctx: &Ctx, id: u64) -> Self {
        Self {
            target: MeshTarget::Bound {
                ctx: ctx.clone(),
                id,
            },
        }
    }

    pub(crate) fn copy(&self) -> mlua::Result<EditableMesh> {
        self.snapshot()
    }
}
