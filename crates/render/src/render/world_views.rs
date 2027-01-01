use anyhow::Result;
use glam::{Mat4, Vec3};

use crate::render::effects::PostProcess;
use crate::render::gfx::RenderTarget;
use crate::render::{
    CameraUniforms, Gfx, GpuMesh, GuiRenderData, ParticleBatcher, SkyUniforms, TerrainScene,
    WorldRenderBundle, sky_ray_matrix,
};

pub struct WorldView {
    pub id: u64,
    pub eye: Vec3,
    pub view_proj: Mat4,
    pub culling_mask: u32,
    pub pixels: (u32, u32),
}

const MIN_WORLD_VIEW_SCALE: f32 = 0.125;

impl WorldView {
    fn render_scale(&self, screen: (u32, u32)) -> f32 {
        let wide = self.pixels.0 as f32 / screen.0.max(1) as f32;
        let tall = self.pixels.1 as f32 / screen.1.max(1) as f32;
        wide.max(tall).clamp(MIN_WORLD_VIEW_SCALE, 1.0)
    }
}

pub struct WorldViewFrame<'a> {
    pub camera: CameraUniforms,
    pub sky: SkyUniforms,
    pub post: PostProcess,
    pub meshes: &'a [&'a GpuMesh],
    pub part_bundle: Option<&'a WorldRenderBundle>,
    pub terrain: Option<&'a TerrainScene>,
    pub particles: &'a ParticleBatcher,
}

pub(super) struct WorldViewPicture {
    texture: wgpu::Texture,
    revision: u64,
}

impl Gfx {
    fn world_view_target(&self, id: u64) -> wgpu::Texture {
        let mut textures = self.world_views.borrow_mut();
        let size = (self.config.width.max(1), self.config.height.max(1));
        if let Some(picture) = textures.get(&id)
            && (picture.texture.width(), picture.texture.height()) == size
        {
            return picture.texture.clone();
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("world_view"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: self.config.usage | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &self.config.view_formats,
            texture_binding_view_dimension: None,
        });
        textures.insert(
            id,
            WorldViewPicture {
                texture: texture.clone(),
                revision: 0,
            },
        );
        texture
    }

    pub fn world_view_texture(&self, id: u64) -> Option<wgpu::Texture> {
        self.world_views
            .borrow()
            .get(&id)
            .map(|picture| picture.texture.clone())
    }

    pub(crate) fn world_view_version(&self, id: u64) -> Option<(wgpu::Texture, u64)> {
        self.world_views
            .borrow()
            .get(&id)
            .map(|picture| (picture.texture.clone(), picture.revision))
    }

    pub fn retain_world_views(&self, live: &std::collections::HashSet<u64>) {
        self.world_views
            .borrow_mut()
            .retain(|id, _| live.contains(id));
    }

    pub fn keep_main_scene(&self) {
        let size = self.targets.hdr_texture.size();
        let mut kept = self.world_view_scene.borrow_mut();
        if kept.as_ref().is_none_or(|texture| texture.size() != size) {
            *kept = Some(self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("world_view_main_scene"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.targets.hdr_texture.format(),
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }));
        }
        self.keep_scene_first.set(true);
    }

    pub(super) fn encode_keep_main_scene(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(kept) = self
            .world_view_scene
            .borrow()
            .as_ref()
            .filter(|kept| kept.size() == self.targets.hdr_texture.size())
        {
            encoder.copy_texture_to_texture(
                self.targets.hdr_texture.as_image_copy(),
                kept.as_image_copy(),
                kept.size(),
            );
        }
    }

    pub(crate) fn restore_main_scene(&self) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("world_view_restore_scene"),
            });
        self.encode_restore_main_scene(&mut encoder);
        self.queue.submit(std::iter::once(encoder.finish()));
    }

    fn encode_restore_main_scene(&self, encoder: &mut wgpu::CommandEncoder) {
        let kept = self.world_view_scene.borrow();
        if let Some(kept) = kept
            .as_ref()
            .filter(|kept| kept.size() == self.targets.hdr_texture.size())
        {
            encoder.copy_texture_to_texture(
                kept.as_image_copy(),
                self.targets.hdr_texture.as_image_copy(),
                kept.size(),
            );
        }
    }

    pub fn render_world_view(
        &mut self,
        view: &WorldView,
        frame: &WorldViewFrame<'_>,
        restore: bool,
    ) -> Result<()> {
        let texture = self.world_view_target(view.id);
        let previous = std::mem::replace(&mut self.target, RenderTarget::Offscreen(texture));
        let readback = self.offscreen_readback.replace(false);
        let capture_path = self.capture.path.take();
        let temporal = self.pause_temporal();
        let mask = self.culling_mask.get();
        let scale = self.render_scale.get();
        let upscale = self.temporal.upscale.get();
        let view_scale = view.render_scale((self.config.width, self.config.height));
        self.render_scale.current.set(view_scale);
        self.temporal.upscale.set(view_scale);
        self.set_secondary_view(true);
        self.set_culling_mask(view.culling_mask);
        let mut camera = frame.camera;
        camera.view_proj = view.view_proj.to_cols_array_2d();
        camera.camera_pos[..3].copy_from_slice(&view.eye.to_array());
        let mut sky = frame.sky;
        sky.ndc_to_ray = sky_ray_matrix(view.view_proj * Mat4::from_translation(view.eye));
        self.write_frame_uniforms(&camera, &sky);
        let empty = GuiRenderData::default();
        self.drawing_world_view.set(true);
        let drawn = self.render_with_terrain_and_overlay(
            frame.meshes.iter().copied(),
            frame.part_bundle,
            frame.terrain,
            frame.particles,
            &empty,
            view.eye,
            view.view_proj,
            frame.post,
            None,
            |gfx, encoder, _| {
                if restore {
                    gfx.encode_restore_main_scene(encoder);
                }
            },
        );
        self.drawing_world_view.set(false);
        self.keep_scene_first.set(false);
        if restore && drawn.is_err() {
            self.restore_main_scene();
        }
        self.target = previous;
        self.render_scale.current.set(scale);
        self.temporal.upscale.set(upscale);
        self.resume_temporal(temporal);
        self.capture.path = capture_path;
        self.offscreen_readback.set(readback);
        self.set_secondary_view(false);
        self.set_culling_mask(mask);
        if drawn.is_ok()
            && let Some(picture) = self.world_views.borrow_mut().get_mut(&view.id)
        {
            picture.revision = picture.revision.wrapping_add(1);
        }
        drawn.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use bytemuck::Zeroable;

    use super::*;

    #[test]
    fn world_picture_versions_track_redraws_and_replacement() {
        let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
            eprintln!("skipping world picture regression: no compatible GPU adapter");
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(Vec3::ONE);
        let particles =
            ParticleBatcher::new(crate::render::Geometry::new(&gfx, &vertices, &indices));
        let projection = crate::render::perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
        let frame = WorldViewFrame {
            camera: CameraUniforms {
                view_proj: projection.to_cols_array_2d(),
                ..CameraUniforms::zeroed()
            },
            sky: SkyUniforms::default(),
            post: PostProcess::default(),
            meshes: &[],
            part_bundle: None,
            terrain: None,
            particles: &particles,
        };
        let view = WorldView {
            id: 7,
            eye: Vec3::ZERO,
            view_proj: projection,
            culling_mask: u32::MAX,
            pixels: (64, 64),
        };
        assert!(gfx.world_view_version(view.id).is_none());
        gfx.render_world_view(&view, &frame, true).unwrap();
        let first = gfx.world_view_version(view.id).unwrap();
        assert_eq!(first, gfx.world_view_version(view.id).unwrap());
        gfx.render_world_view(&view, &frame, true).unwrap();
        let second = gfx.world_view_version(view.id).unwrap();
        assert_eq!(first.0, second.0, "redraw reuses the texture");
        assert_ne!(
            first.1, second.1,
            "a redraw invalidates cached canvas pixels"
        );
        gfx.resize(128, 64);
        gfx.render_world_view(&view, &frame, true).unwrap();
        assert_ne!(second.0, gfx.world_view_version(view.id).unwrap().0);
        gfx.retain_world_views(&Default::default());
        assert!(gfx.world_view_version(view.id).is_none());
    }
}
