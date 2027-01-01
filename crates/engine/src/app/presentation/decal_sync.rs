use std::rc::Rc;

use asterune_game_core::instance::object::Shape;
use glam::{Mat4, Quat, Vec3};

use crate::app::presentation::parts::decal_face_dimensions;
use crate::app::state::EngineState;
use crate::mesh::decal_face;
use crate::render::{Geometry, GpuMesh};

impl EngineState {
    pub(super) fn sync_decal_meshes(&mut self) {
        #[derive(Clone)]
        struct DecalState {
            id: u64,
            source: String,
            face: u8,
            transparency: f32,
            tiled: bool,
            metres_per_tile: [f32; 2],
            position: Vec3,
            rotation: Quat,
            size: Vec3,
            shape: Shape,
        }
        let states: Vec<_> = {
            let world = self.world.borrow();
            world
                .face_appearances()
                .filter_map(|(id, parent, value)| {
                    let object = world.object(parent)?;
                    let pose = world.world_pose(parent)?;
                    (!value.texture.is_empty() && value.transparency < 0.999).then(|| DecalState {
                        id,
                        source: value.texture.clone(),
                        face: value.face,
                        transparency: value.transparency,
                        tiled: value.tiled,
                        metres_per_tile: [value.metres_per_tile_u, value.metres_per_tile_v],
                        position: pose.position,
                        rotation: pose.rotation,
                        size: object.size(),
                        shape: object
                            .geometry
                            .as_ref()
                            .and_then(|geometry| geometry.shape())
                            .unwrap_or(Shape::Block),
                    })
                })
                .collect()
        };
        let live: std::collections::HashSet<_> = states.iter().map(|state| state.id).collect();
        self.decals.meshes.retain(|id, _| live.contains(id));
        self.decals.sources.retain(|id, _| live.contains(id));
        for state in states {
            let shape_id = match state.shape {
                Shape::Ball => 0,
                Shape::Block => 1,
                Shape::Cylinder => 2,
                Shape::Wedge => 3,
                Shape::CornerWedge => 4,
                Shape::Truss => 5,
                Shape::Prism => 6,
                Shape::Pyramid => 7,
                Shape::Ramp => 8,
                Shape::InvertedRamp => 9,
            };
            let geometry = Rc::clone(
                self.decals
                    .geometries
                    .entry((shape_id, state.face))
                    .or_insert_with(|| {
                        let (vertices, indices) = decal_face(state.shape, state.face);
                        Geometry::new(&self.gfx, &vertices, &indices)
                    }),
            );
            let reload = self.decals.sources.get(&state.id) != Some(&state.source);
            if reload {
                self.decals.meshes.remove(&state.id);
                match self.decal_texture(&state.source) {
                    (Some(view), _) => {
                        let mut mesh = GpuMesh::with_texture(
                            &self.gfx,
                            Rc::clone(&geometry),
                            Some(&view),
                            [1.0, 1.0, 1.0, 1.0 - state.transparency],
                            [1.0; 2],
                            state.tiled,
                            3,
                        );
                        mesh.set_decal();
                        self.decals.meshes.insert(state.id, mesh);
                        self.decals.sources.insert(state.id, state.source.clone());
                    }
                    _ => continue,
                }
            }
            let Some(mesh) = self.decals.meshes.get_mut(&state.id) else {
                continue;
            };
            mesh.geometry = geometry;
            mesh.set_color([1.0, 1.0, 1.0, 1.0 - state.transparency]);
            let dimensions = decal_face_dimensions(state.face, state.size);
            let uv = if state.tiled {
                [
                    dimensions.x / state.metres_per_tile[0].max(0.001),
                    dimensions.y / state.metres_per_tile[1].max(0.001),
                ]
            } else {
                [1.0, 1.0]
            };
            mesh.set_uv_scale(uv);
            mesh.write_model(
                &self.gfx,
                Mat4::from_scale_rotation_translation(state.size, state.rotation, state.position),
            );
        }
    }
}
