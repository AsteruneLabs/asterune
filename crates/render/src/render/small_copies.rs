use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::gfx::Gfx;

const SIDE: u32 = 256;

pub struct SmallCopies {
    encoder: wgpu::CommandEncoder,
    made: FxHashMap<wgpu::TextureView, Rc<wgpu::TextureView>>,
}

impl SmallCopies {
    pub fn new(gfx: &Gfx) -> Self {
        Self {
            encoder: gfx
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("small_copies"),
                }),
            made: FxHashMap::default(),
        }
    }

    pub fn of(&mut self, gfx: &Gfx, view: &wgpu::TextureView) -> Rc<wgpu::TextureView> {
        if let Some(copy) = self.made.get(view) {
            return Rc::clone(copy);
        }
        let copy = Rc::new(self.copy(gfx, view).unwrap_or_else(|| view.clone()));
        self.made.insert(view.clone(), Rc::clone(&copy));
        copy
    }

    fn copy(&mut self, gfx: &Gfx, view: &wgpu::TextureView) -> Option<wgpu::TextureView> {
        let source = view.texture();
        let (block, _) = source.format().block_dimensions();
        let level_size = |level: u32| source.size().mip_level_size(level, source.dimension());
        let small = (0..source.mip_level_count()).find(|level| {
            let size = level_size(*level);
            size.width.max(size.height) <= SIDE
        })?;
        let first = (0..=small).rev().find(|level| {
            let size = level_size(*level);
            size.width.is_multiple_of(block) && size.height.is_multiple_of(block)
        })?;
        if first == 0 || !source.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return None;
        }
        let copy = gfx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("small_copy"),
            size: level_size(first),
            mip_level_count: source.mip_level_count() - first,
            sample_count: 1,
            dimension: source.dimension(),
            format: source.format(),
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for level in first..source.mip_level_count() {
            let size = level_size(level);
            self.encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level,
                    ..source.as_image_copy()
                },
                wgpu::TexelCopyTextureInfo {
                    mip_level: level - first,
                    ..copy.as_image_copy()
                },
                size.physical_size(source.format()),
            );
        }
        Some(copy.create_view(&wgpu::TextureViewDescriptor::default()))
    }

    pub fn submit(self, gfx: &Gfx) {
        gfx.queue.submit([self.encoder.finish()]);
    }
}
