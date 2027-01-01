use std::rc::Rc;

use crate::app::CachedGeometry;
use crate::app::asset_loader::{AssetKind, Decoded, Fetch};
use crate::app::mesh_override::part_model_matrix;
use crate::app::presentation::parts::apply_part_render_state;
use crate::app::state::EngineState;
use crate::app::static_batch::PartRenderState;
use crate::render::{Geometry, GpuMesh, MeshLods};

impl EngineState {
    pub(super) fn sync_custom_meshes(
        &mut self,
        snapshots: &[PartRenderState],
        indices: &[usize],
        lightmaps: Option<&std::sync::Arc<asterune_game_core::baked_lighting::ProbeGridOrCube>>,
    ) {
        let snapshots: Vec<&PartRenderState> =
            indices.iter().map(|&index| &snapshots[index]).collect();
        let live: std::collections::HashSet<u64> =
            snapshots.iter().map(|snapshot| snapshot.id).collect();
        self.custom_meshes.meshes.retain(|id, _| live.contains(id));
        self.custom_meshes.sources.retain(|id, _| live.contains(id));
        self.evict_idle_custom_mesh_geometries();
        self.evict_idle_textures();

        for snapshot in snapshots {
            let request = snapshot.custom.clone().expect("filtered to custom parts");
            let Some(lods) = self.custom_mesh_geometry(&request.mesh_id) else {
                self.custom_meshes.meshes.remove(&snapshot.id);
                self.custom_meshes.sources.remove(&snapshot.id);
                continue;
            };

            let lit = snapshot
                .lightmap
                .zip(lightmaps)
                .and_then(|(index, bake)| self.lightmap_geometry(bake, index));
            let geometry = lit.clone().unwrap_or_else(|| Rc::clone(lods.level(0)));
            let (texture, settled) = self.part_textures().mesh_texture(&request.texture_id);
            let key = (request.mesh_id.clone(), request.texture_id.clone(), settled);
            if self.custom_meshes.sources.get(&snapshot.id) != Some(&key) {
                let mesh = GpuMesh::with_texture(
                    &self.gfx,
                    Rc::clone(&geometry),
                    texture.as_deref(),
                    [1.0; 4],
                    [1.0, 1.0],
                    texture.is_some(),
                    1,
                );
                self.custom_meshes.meshes.insert(snapshot.id, mesh);
                self.parts_view.surfaces_worn.clear();
                self.custom_meshes.sources.insert(snapshot.id, key);
            }

            let Some(mesh) = self.custom_meshes.meshes.get_mut(&snapshot.id) else {
                continue;
            };
            mesh.geometry = Rc::clone(&geometry);
            let vertex_color = snapshot.mesh.map_or([1.0; 3], |mesh| mesh.vertex_color);
            let tint = if request.use_part_color {
                [snapshot.color[0], snapshot.color[1], snapshot.color[2]]
            } else if request.texture_id.is_empty() {
                [1.0; 3]
            } else {
                vertex_color
            };
            apply_part_render_state(mesh, snapshot, tint, [crate::render::FACE_OUTLINED; 6]);
            mesh.write_model(&self.gfx, part_model_matrix(snapshot));
            let lods = lit.is_none().then_some(&lods);
            let fade = mesh.lod_fade();
            self.parts_view
                .lods
                .apply(snapshot.id, mesh, lods, snapshot.lod);
            if fade != mesh.lod_fade() {
                mesh.rewrite(&self.gfx);
            }
        }
    }

    fn custom_mesh_geometry(&mut self, mesh_id: &str) -> Option<Rc<MeshLods>> {
        let frame = self.asset_loader.frame();
        if let Some(cached) = self.custom_meshes.geometries.get_mut(mesh_id) {
            cached.last_used = frame;
            return Some(Rc::clone(&cached.lods));
        }
        match self.asset_loader.request(AssetKind::Mesh, mesh_id) {
            Fetch::Ready(Decoded::Mesh {
                vertices,
                indices,
                lods,
            }) => {
                let geometry = Geometry::in_pieces(&self.gfx, vertices, indices);
                let lods = MeshLods::upload(&self.gfx, geometry, vertices, lods);
                self.custom_meshes.geometries.insert(
                    mesh_id.to_owned(),
                    CachedGeometry {
                        lods: Rc::clone(&lods),
                        last_used: frame,
                    },
                );
                Some(lods)
            }
            _ => None,
        }
    }

    fn evict_idle_custom_mesh_geometries(&mut self) {
        let loader = &self.asset_loader;
        self.custom_meshes
            .geometries
            .retain(|_, cached| !loader.is_idle(cached.last_used));
    }
}
