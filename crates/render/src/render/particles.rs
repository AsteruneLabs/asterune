#[cfg(feature = "particles")]
pub(super) mod gpu_particles;
#[cfg(feature = "particles")]
pub(super) mod operators;
pub(super) mod particle_batch;
pub(super) mod ribbons;

#[cfg(any(feature = "particles", feature = "render-atmosphere"))]
pub(crate) const PARTICLE_EMISSION_GRID: [u32; 3] = [40, 23, 16];

#[cfg(all(feature = "particles", feature = "render-shadows"))]
pub(crate) struct MeshParticleCasters<'a> {
    pub(crate) batcher: &'a particle_batch::ParticleBatcher,
    pub(crate) gpu: Option<&'a gpu_particles::GpuParticles>,
}

#[cfg(all(feature = "particles", feature = "render-shadows"))]
impl crate::render::lighting::shadow::MovingShadowCasters for MeshParticleCasters<'_> {
    fn near(&self, light: crate::render::lighting::shadow::ShadowLight) -> bool {
        let (position, range, frustum) = light;
        self.batcher.mesh_shadows_near(position, range, frustum)
            || self.gpu.is_some_and(|gpu| gpu.mesh_shadows_near(light))
    }

    fn draw<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        pipeline: &'a wgpu::RenderPipeline,
        light: crate::render::lighting::shadow::ShadowLight,
    ) {
        let batcher = self.batcher;
        crate::render::gfx::Gfx::draw_mesh_particle_shadows(pass, batcher, pipeline, Some(light));
        if let Some(gpu) = self.gpu {
            gpu.draw_mesh_shadows(pass, self.batcher, pipeline, Some(light));
        }
    }
}
