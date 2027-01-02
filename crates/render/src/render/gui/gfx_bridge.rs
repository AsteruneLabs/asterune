use crate::panel_draw::PanelMips;
use crate::render::Gfx;
use crate::render::gui::GuiSceneView;
use crate::render::gui::types::GuiRenderData;
use crate::render::gui_images::{self, GuiImages};
use crate::render::scene_view::SceneViews;

check_on_demand!(|gfx| drop(PanelMips::new(&gfx.device, gfx.gui_surface_format)));

impl Gfx {
    pub fn viewport_size(&self) -> (u32, u32) {
        self.gui_target
            .get()
            .unwrap_or((self.config.width, self.config.height))
    }

    pub fn set_gui_target_size(&self, size: Option<(u32, u32)>) {
        self.gui_target.set(size);
    }

    pub fn render_gui_panel(
        &mut self,
        target: &wgpu::Texture,
        data: &GuiRenderData,
    ) -> anyhow::Result<()> {
        let view = target.create_view(&wgpu::TextureViewDescriptor {
            label: Some("gui_panel_view"),
            format: Some(self.gui_surface_format),
            mip_level_count: Some(1),
            ..Default::default()
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("gui_panel"),
            });
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            multiview_mask: None,
            label: Some("gui_panel_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("gui_panel_clear"),
            occlusion_query_set: None,
        }));
        let scene_uvs = self.render_gui_scene_views(&mut encoder, &data.scene_views);
        self.draw_gui(&mut encoder, &view, Some(target), data, &scene_uvs)?;
        if target.mip_level_count() > 1 {
            let mut mips = self.panel_mips.borrow_mut();
            let format = target.format().remove_srgb_suffix();
            if mips.as_ref().is_none_or(|mips| mips.format() != format) {
                *mips = Some(PanelMips::new(&self.device, format));
            }
            mips.as_ref()
                .expect("made above")
                .encode(&self.device, &mut encoder, target);
        }
        self.flush_model_updates();
        self.queue.submit(std::iter::once(encoder.finish()));
        self.submitted_model_updates();
        Ok(())
    }

    pub(crate) fn render_gui_scene_views(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        views: &[GuiSceneView],
    ) -> Vec<[f32; 4]> {
        if views.is_empty() && self.scene_views.is_none() {
            return Vec::new();
        }
        let mut scenes = self.scene_views.take();
        let (uvs, replaced) = {
            let scenes = scenes.get_or_insert_with(|| SceneViews::new(self));
            let uvs = scenes.render(self, encoder, views);
            (uvs, scenes.take_atlas_replaced())
        };
        self.scene_views = scenes;
        if replaced {
            let atlas = self
                .scene_views
                .as_ref()
                .expect("scene views were just stored");
            self.gui.set_scene_atlas(&self.device, atlas.atlas_view());
        }
        uvs
    }

    pub fn gui_viewport(&self) -> (u32, u32) {
        let (width, height) = self.viewport_size();
        if self.gui_scale == 1.0 {
            return (width, height);
        }
        (
            ((width as f32) / self.gui_scale).round().max(1.0) as u32,
            ((height as f32) / self.gui_scale).round().max(1.0) as u32,
        )
    }

    pub fn gui_scale(&self) -> f32 {
        self.gui_scale
    }

    pub fn set_gui_pointer(&mut self, pointer: Option<[f32; 2]>) {
        let scale = self.gui_scale;
        self.gui
            .set_pointer(pointer.map(|[x, y]| [x * scale, y * scale]));
    }

    pub fn gui_animating(&self) -> bool {
        self.gui.animating()
    }

    pub fn gui_follows_pointer(&self) -> bool {
        self.gui.follows_pointer()
    }

    pub fn finish_gui_effects(&mut self) {
        self.gui.finish_effects();
    }

    pub fn set_gui_scale(&mut self, scale: f32) {
        self.gui_scale = if scale.is_finite() {
            scale.clamp(0.25, 8.0)
        } else {
            1.0
        };
    }

    pub(crate) fn draw_gui(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        texture: Option<&wgpu::Texture>,
        data: &GuiRenderData,
        scene_uvs: &[[f32; 4]],
    ) -> anyhow::Result<()> {
        let viewport = self.viewport_size();
        let scaled;
        let data = if self.gui_scale == 1.0 {
            data
        } else {
            scaled = data.scaled(self.gui_scale);
            &scaled
        };
        let image_slots = if data.images.is_empty() && self.gui_images.is_none() {
            Vec::new()
        } else {
            let images = self
                .gui_images
                .get_or_insert_with(|| GuiImages::new(&self.device));
            let boxes = image_boxes(data);
            let slots = images.resolve(&self.device, &self.queue, encoder, &data.images, &boxes);
            if images.take_replaced() || self.gui_image_atlas_unbound {
                self.gui.set_image_atlas(&self.device, images.view());
                self.gui_image_atlas_unbound = false;
            }
            self.gui.note_image_rewrites(images.rewrites());
            slots
        };
        self.gui.prepare(
            &self.device,
            &self.queue,
            viewport,
            data,
            scene_uvs,
            &image_slots,
        )?;
        match texture {
            Some(texture) => {
                self.gui
                    .draw_over(&self.device, &self.queue, encoder, target, texture)
            }
            None => self.gui.draw(encoder, target),
        }
        Ok(())
    }
}

pub(crate) fn image_boxes(data: &GuiRenderData) -> Vec<gui_images::ImageBox> {
    use crate::render::gui::types::{GuiImageFit, GuiSurface};
    let mut boxes = vec![[0.0_f32; 2]; data.images.len()];
    for quad in &data.quads {
        let GuiSurface::Image {
            image,
            slice,
            pixelated,
            fit,
        } = &quad.surface
        else {
            continue;
        };
        let Some(held) = boxes.get_mut(*image as usize) else {
            continue;
        };
        let partial = quad.uv_rect[2] > 0.0 && quad.uv_rect[3] > 0.0;
        if slice.is_some() || *pixelated || partial || matches!(fit, GuiImageFit::Tile(_)) {
            *held = gui_images::FULL;
        } else {
            held[0] = held[0].max(quad.rect[2].abs());
            held[1] = held[1].max(quad.rect[3].abs());
        }
    }
    for run in data.text_runs.iter() {
        let Some(rich) = &run.rich else {
            continue;
        };
        for (image, inline) in rich.text.images.iter().zip(&rich.images) {
            let crate::render::gui::types::GuiInlineImage::Raster(index) = inline else {
                continue;
            };
            let Some(held) = boxes.get_mut(*index as usize) else {
                continue;
            };
            if image.rect.is_some() {
                *held = gui_images::FULL;
            } else {
                let [width, height] = image.size(run.style.size());
                held[0] = held[0].max(width);
                held[1] = held[1].max(height);
            }
        }
    }
    boxes
}
