use super::passes::FrameContext;
use crate::render::gfx::Gfx;
use crate::render::multisample::scene_multisampled;
use crate::render::post::bloom::{BloomExposure, BloomSun};
use crate::render::post::fog_diffusion::DiffusionFrame;
use crate::render::post::lens_flare::{FlareSun, LensFlareFrame};
use crate::render::post::motion_blur::MotionBlurFrame;
use crate::render::post::sun_rays::SunRaysFrame;

impl Gfx {
    pub(super) fn fog_diffusion_pass(&self, frame: &mut FrameContext<'_>) {
        let Some(fog) = self.place_fog.get() else {
            return;
        };
        if fog.diffusion <= 0.0 || !frame.quality.glow || !self.world_variants.fog_in_view() {
            return;
        }
        #[cfg(feature = "render-atmosphere")]
        let froxels = &self.volumetric_fog.integrated_view;
        #[cfg(not(feature = "render-atmosphere"))]
        let froxels = &self.fog_diffusion.no_froxels;
        self.fog_diffusion.render(
            &self.device,
            &self.queue,
            &mut frame.encoder,
            &frame.lens_output,
            &DiffusionFrame {
                strength: fog.diffusion,
                size: fog.diffusion_size,
                inv_view_proj: frame.view_projection.inverse(),
                camera: frame.camera,
                display: self.rect_uv(self.display_rect()),
                world: self.world_uv_mapping(),
                depth: &self.targets.depth_view,
                froxels,
                atmosphere: &self.atmosphere.uniform_buf,
            },
        );
        frame.lens_output = self.fog_diffusion.output_view().clone();
    }

    pub(super) fn motion_blur_pass(&self, frame: &mut FrameContext<'_>) {
        let samples = frame.quality.motion_blur_samples;
        if samples == 0 || frame.post.motion_blur <= 0.0 || scene_multisampled() {
            return;
        }
        let temporal = &self.temporal;
        let current = temporal.view_proj.get();
        let previous = temporal.previous_view_proj.get().unwrap_or(current);
        let viewport = self.rect_uv(self.display_rect());
        let world = self.world_uv_mapping();
        self.motion_blur.render(
            &self.device,
            &self.queue,
            &mut frame.encoder,
            &frame.lens_output,
            &temporal.motion,
            &self.targets.depth_view,
            &MotionBlurFrame {
                shutter: frame.post.motion_blur,
                samples,
                sky_reprojection: previous * current.inverse(),
                viewport,
                world,
                frame: temporal.frame.get(),
            },
        );
        frame.lens_output = self.motion_blur.output_view().clone();
    }

    pub(super) fn depth_of_field_pass(&mut self, frame: &mut FrameContext<'_>) {
        let Some(settings) = self.dof_settings.get().filter(|_| frame.quality.glow) else {
            return;
        };
        self.dof.prepare(
            &self.device,
            &frame.lens_output,
            &self.targets.depth_view,
            &self.temporal.translucent_distance,
            self.config.width,
            self.config.height,
        );
        self.dof.render(
            &self.queue,
            &mut frame.encoder,
            frame.view_projection.inverse(),
            frame.camera,
            settings,
            frame.quality.bokeh_step,
            self.world_uv_mapping(),
            self.temporal.translucent_distance_written.get(),
        );
        if let Some(view) = self.dof.resolved_view() {
            frame.lens_output = view.clone();
        }
    }

    pub(super) fn hdr_effects_pass(&self, frame: &mut FrameContext<'_>) {
        if !frame.quality.glow {
            return;
        }
        let automatic = self.auto_exposure_settings.get().0 && self.auto_exposure.is_primed();
        let exposure = || BloomExposure {
            manual: self.exposure.get(),
            automatic,
            adapted: self.auto_exposure.adapted_views(),
            index: self.auto_exposure.adapted_index(),
        };
        if frame.post.wants_rays() {
            let [_, _, width, height] = self.display_rect();
            self.sun_rays.render(
                &self.device,
                &self.queue,
                &mut frame.encoder,
                &frame.lens_output,
                &self.targets.depth_view,
                &SunRaysFrame {
                    intensity: frame.post.rays_intensity,
                    spread: frame.post.rays_spread,
                    sun: frame.post.sun_uv,
                    light: self.sun_light.get(),
                    display: self.rect_uv(self.display_rect()),
                    world: self.world_uv_mapping(),
                    aspect: width / height.max(1.0),
                    exposure: exposure(),
                },
            );
            frame.lens_output = self.sun_rays.output_view().clone();
        }
        if frame.post.wants_bloom() {
            self.bloom.render(
                &self.device,
                &self.queue,
                &mut frame.encoder,
                &frame.lens_output,
                &frame.post,
                exposure(),
                (frame.post.sun_visible > 0.5).then(|| {
                    let [x, y, width, height] = self.rect_uv(self.display_rect());
                    let size = frame.lens_output.texture().size();
                    BloomSun {
                        uv: glam::Vec2::new(
                            x + frame.post.sun_uv.x * width,
                            y + frame.post.sun_uv.y * height,
                        ),
                        light: self.sun_light.get(),
                        per_uv: 2.0
                            / frame.view_projection.row(1).truncate().length().max(1e-3)
                            / height.max(1e-6),
                        aspect: size.width as f32 / size.height.max(1) as f32,
                    }
                }),
            );
            frame.lens_output = self.bloom.output_view().clone();
        }
        if frame.post.wants_lens_flare() {
            let [_, _, width, height] = self.display_rect();
            self.lens_flare.render(
                &self.device,
                &self.queue,
                &mut frame.encoder,
                &frame.lens_output,
                &LensFlareFrame {
                    settings: frame.post.lens_flare,
                    color: frame.post.lens_flare_color,
                    display: self.rect_uv(self.display_rect()),
                    aspect: width / height.max(1.0),
                    exposure: exposure(),
                    sun: (frame.post.sun_visible > 0.5).then(|| FlareSun {
                        uv: frame.post.sun_uv,
                        light: self.sun_light.get(),
                        focal: frame.view_projection.row(1).truncate().length(),
                    }),
                },
            );
            frame.lens_output = self.lens_flare.output_view().clone();
        }
    }
}
