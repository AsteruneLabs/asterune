use std::cell::RefCell;
use std::sync::Arc;

use asterune_runtime::baked_lighting::{LightmapBake, ProbeGridOrCube};

pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub(crate) struct Lightmaps {
    pub(crate) view: wgpu::TextureView,
    shown: Option<Arc<ProbeGridOrCube>>,
    pub(crate) pending: RefCell<Option<Option<Arc<ProbeGridOrCube>>>>,
}

impl Lightmaps {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            view: empty(device),
            shown: None,
            pending: RefCell::new(None),
        }
    }

    pub(crate) fn page_count(&self) -> usize {
        self.shown
            .as_deref()
            .and_then(ProbeGridOrCube::as_lightmaps)
            .map_or(0, |bake| bake.pages.len())
    }
}

fn empty(device: &wgpu::Device) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("lightmaps_empty"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
}

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, bake: &LightmapBake) -> wgpu::TextureView {
    let size = bake
        .page_size
        .clamp(1, device.limits().max_texture_dimension_2d);
    let layers = (bake.pages.len() as u32).clamp(1, device.limits().max_texture_array_layers);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lightmaps"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    for (layer, page) in bake.pages.iter().take(layers as usize).enumerate() {
        if size != bake.page_size {
            break;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer as u32,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(page),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 8),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

impl crate::render::Gfx {
    pub fn set_lightmaps(&self, bake: Option<Arc<ProbeGridOrCube>>) {
        let same = match (&self.lightmaps.shown, &bake) {
            (Some(shown), Some(bake)) => Arc::ptr_eq(shown, bake),
            (None, None) => true,
            _ => false,
        };
        *self.lightmaps.pending.borrow_mut() = (!same).then_some(bake);
    }

    pub fn lightmap_pages(&self) -> usize {
        self.lightmaps.page_count()
    }

    pub(crate) fn take_lightmaps(&mut self) {
        let Some(bake) = self.lightmaps.pending.borrow_mut().take() else {
            return;
        };
        self.lightmaps.view = match bake.as_deref().and_then(ProbeGridOrCube::as_lightmaps) {
            Some(lightmaps) if !lightmaps.pages.is_empty() => {
                upload(&self.device, &self.queue, lightmaps)
            }
            _ => empty(&self.device),
        };
        self.lightmaps.shown = bake;
        self.camera_resources.lightmaps = self.lightmaps.view.clone();
        self.rebuild_world_bind_groups();
    }
}
