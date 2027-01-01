use std::collections::HashSet;

use glam::{Mat4, Vec3};

use super::EditorScene;
use crate::app::ParticleTextureIds;
use crate::app::asset_loader::{AssetKind, AssetLoader, Decoded, Fetch};
use crate::particle_sim::ParticleSim;
use crate::render::{Gfx, ParticleBatcher};

const MAX_STEP: f32 = 1.0 / 15.0;

#[derive(Default)]
pub(crate) struct EditorParticles {
    sim: ParticleSim,
    texture_ids: ParticleTextureIds,
    loaded: HashSet<u32>,
    loader: Option<AssetLoader>,
}

impl EditorScene {
    pub(crate) fn sync_particles(
        &self,
        gfx: &mut Gfx,
        batcher: &mut ParticleBatcher,
        dt: f32,
        eye: Vec3,
        view_projection: Mat4,
    ) -> bool {
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        let mut particles = self.particles.borrow_mut();
        let EditorParticles {
            sim,
            texture_ids,
            loaded,
            loader,
        } = &mut *particles;
        let dt = dt.clamp(0.0, MAX_STEP);
        let step = sim.simulate(world, gfx, dt, eye, texture_ids, loaded, batcher);
        if !step.textures.is_empty() || !step.meshes.is_empty() {
            let loader = loader.get_or_insert_with(AssetLoader::new);
            loader.poll();
            for (key, source) in step.meshes {
                if key == 0 || batcher.has_mesh(key) {
                    continue;
                }
                if let Fetch::Ready(Decoded::Mesh {
                    vertices, indices, ..
                }) = loader.request(AssetKind::Mesh, &source)
                {
                    let geometry = crate::render::Geometry::new(gfx, vertices, indices);
                    batcher.insert_mesh(key, geometry);
                    let white = crate::particle_sim::MESH_PARTICLE_WHITE;
                    if !batcher.has_texture(white) {
                        batcher.insert_texture(gfx, white, &[255; 4], 1);
                    }
                }
            }
            for (key, source) in step.textures {
                if key == 0 || batcher.has_texture(key) {
                    continue;
                }
                if let Fetch::Ready(Decoded::Pixels { rgba, size }) =
                    loader.request(AssetKind::Particle, &source)
                {
                    batcher.insert_texture(gfx, key, rgba, *size);
                    loaded.insert(key);
                }
            }
        }
        sim.draw(batcher, gfx, eye, view_projection, dt, loaded);
        sim.busy()
    }
}
