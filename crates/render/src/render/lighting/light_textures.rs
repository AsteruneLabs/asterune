use std::cell::{Cell, RefCell};

use crate::assets::textures::lighting::LTC;
use crate::render::gfx::Gfx;
use crate::render::mip_chain::{MipContent, mip_chain};
use crate::render::post::tonemap::decode_ktx2_volume;

const LIGHT_TEXTURE_SIZE: u32 = 256;
const LIGHT_TEXTURE_LAYERS: u32 = 16;
const LIGHT_TEXTURE_MIPS: u32 = LIGHT_TEXTURE_SIZE.ilog2() + 1;

pub(crate) fn create_ltc_table(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let table = decode_ktx2_volume(LTC).expect("the bundled LTC table decodes");
    let format = table
        .texture_format()
        .expect("the LTC table is Rgba16Float");
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ltc_tables"),
        size: wgpu::Extent3d {
            width: table.width,
            height: table.height,
            depth_or_array_layers: 2,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &table.bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(table.width * 8),
            rows_per_image: Some(table.height),
        },
        wgpu::Extent3d {
            width: table.width,
            height: table.height,
            depth_or_array_layers: 2,
        },
    );
    texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("ltc_tables_view"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

pub(crate) struct LightTextures {
    texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    layers: RefCell<Vec<Option<(String, u64)>>>,
    frame: Cell<u64>,
}

impl LightTextures {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("light_textures"),
            size: wgpu::Extent3d {
                width: LIGHT_TEXTURE_SIZE,
                height: LIGHT_TEXTURE_SIZE,
                depth_or_array_layers: LIGHT_TEXTURE_LAYERS,
            },
            mip_level_count: LIGHT_TEXTURE_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("light_textures_view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Self {
            texture,
            view,
            layers: RefCell::new(vec![None; LIGHT_TEXTURE_LAYERS as usize]),
            frame: Cell::new(0),
        }
    }
}

impl Gfx {
    pub fn light_texture_layer(&self, source: &str) -> Option<u32> {
        let frame = self.light_textures.frame.get();
        let mut layers = self.light_textures.layers.borrow_mut();
        let (index, slot) = layers
            .iter_mut()
            .enumerate()
            .find(|(_, slot)| slot.as_ref().is_some_and(|(held, _)| held == source))?;
        if let Some((_, used)) = slot {
            *used = frame;
        }
        Some(index as u32)
    }

    pub fn upload_light_texture(&self, source: &str, image: &image::RgbaImage) -> u32 {
        if let Some(layer) = self.light_texture_layer(source) {
            return layer;
        }
        let frame = self.light_textures.frame.get();
        let layer = {
            let mut layers = self.light_textures.layers.borrow_mut();
            let index = layers
                .iter()
                .position(Option::is_none)
                .or_else(|| {
                    layers
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, slot)| slot.as_ref().map_or(0, |(_, used)| *used))
                        .map(|(index, _)| index)
                })
                .expect("the array has layers");
            layers[index] = Some((source.to_owned(), frame));
            index as u32
        };
        let mut base = image::imageops::resize(
            image,
            LIGHT_TEXTURE_SIZE,
            LIGHT_TEXTURE_SIZE,
            image::imageops::FilterType::Triangle,
        );
        for pixel in base.pixels_mut() {
            pixel[3] = 255;
        }
        let levels = mip_chain(&base, MipContent::Color);
        for (mip, level) in std::iter::once(&base).chain(&levels).enumerate() {
            let size = level.width();
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.light_textures.texture,
                    mip_level: mip as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                level.as_raw(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * size),
                    rows_per_image: Some(size),
                },
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
            );
        }
        layer
    }

    pub fn begin_light_textures(&self) {
        self.light_textures
            .frame
            .set(self.light_textures.frame.get() + 1);
    }
}

pub use asterune_project_assets::{IesProfile, builtin_cookie, builtin_ies};
