use anyhow::{Context, Result};
use asterune_text::{FontId, GuiFontFace};
use swash::FontRef;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Vector};

use crate::assets::icons::VECTOR_SOURCES;
use crate::render::glyph::vector::{
    MAX_VECTOR_SIZE, VectorKey, parse_vector_sources, rasterize_vector,
};

pub const GLYPH_ATLAS_SIZE: u32 = 2048;
pub const WHITE_UV_RECT: [f32; 4] = [
    0.5 / GLYPH_ATLAS_SIZE as f32,
    0.5 / GLYPH_ATLAS_SIZE as f32,
    1.0 / GLYPH_ATLAS_SIZE as f32,
    1.0 / GLYPH_ATLAS_SIZE as f32,
];
const GLYPH_PADDING: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct GlyphKey {
    pub font: FontId,
    pub glyph_id: u16,
    pub font_size: u16,
    pub phase: u8,
}

pub fn phase_count(font_size: u16) -> u8 {
    match font_size {
        0..=24 => 4,
        25..=64 => 2,
        _ => 1,
    }
}

pub fn quantize_position(x: f32, font_size: u16) -> (f32, u8) {
    let phases = f32::from(phase_count(font_size));
    let rounded = (x * phases).round() / phases;
    let origin = rounded.floor();
    let phase = ((rounded - origin) * phases).round() as u8;
    (origin, phase % phase_count(font_size).max(1))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphEntry {
    pub uv_rect: [f32; 4],
    pub size: [f32; 2],
    pub left: f32,
    pub top: f32,
}

fn atlas_uv_rect(x: u32, y: u32, width: usize, height: usize) -> [f32; 4] {
    [
        x as f32 / GLYPH_ATLAS_SIZE as f32,
        y as f32 / GLYPH_ATLAS_SIZE as f32,
        width as f32 / GLYPH_ATLAS_SIZE as f32,
        height as f32 / GLYPH_ATLAS_SIZE as f32,
    ]
}

pub struct GlyphAtlas {
    fonts: Fonts,
    scale: ScaleContext,
    pub(super) texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    glyph_cache: rustc_hash::FxHashMap<GlyphKey, CachedGlyph>,
    glyph_usage: Vec<u64>,
    vector_trees: Vec<resvg::usvg::Tree>,
    vector_cache: rustc_hash::FxHashMap<VectorKey, [f32; 4]>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_height: u32,
    use_counter: u64,
    generation: u64,
}

#[derive(Clone, Copy)]
struct CachedGlyph {
    entry: GlyphEntry,
    usage: usize,
}

#[derive(Default)]
struct Fonts {
    opened: Vec<Option<FontRef<'static>>>,
}

impl Fonts {
    fn get(&mut self, font: FontId) -> Option<FontRef<'static>> {
        let wanted = FontId::COUNT.max(font.index() + 1);
        if self.opened.len() < wanted {
            self.opened.resize(wanted, None);
        }
        let slot = self.opened.get_mut(font.index())?;
        if slot.is_none() {
            *slot = FontRef::from_index(font.bytes(), 0);
        }
        *slot
    }
}

impl GlyphAtlas {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self> {
        let mut fonts = Fonts::default();
        for face in GuiFontFace::ALL {
            fonts
                .get(face.into())
                .with_context(|| format!("failed to parse bundled GUI font {face:?}"))?;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gui_glyph_atlas"),
            size: wgpu::Extent3d {
                width: GLYPH_ATLAS_SIZE,
                height: GLYPH_ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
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
            &[255; 4],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(2),
                rows_per_image: Some(2),
            },
            wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gui_glyph_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            fonts,
            scale: ScaleContext::new(),
            texture,
            view,
            sampler,
            glyph_cache: Default::default(),
            glyph_usage: Vec::new(),
            vector_trees: parse_vector_sources()?,
            vector_cache: Default::default(),
            shelf_x: 1,
            shelf_y: 3,
            shelf_height: 0,
            use_counter: 0,
            generation: 0,
        })
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    #[cfg(test)]
    pub fn cached_glyph_count(&self) -> usize {
        self.glyph_cache.len()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn touch_glyph_usage(&mut self, usage: &[usize]) {
        for &used in usage {
            self.use_counter = self.use_counter.wrapping_add(1);
            self.glyph_usage[used] = self.use_counter;
        }
    }

    #[cfg(test)]
    pub(crate) fn test_evict_lru(&mut self, queue: &wgpu::Queue) -> Result<()> {
        self.evict_lru(queue, (0, 0))
    }

    #[cfg(test)]
    pub(crate) fn test_contains_glyph(&self, key: &GlyphKey) -> bool {
        self.glyph_cache.contains_key(key)
    }

    #[cfg(test)]
    pub fn get_glyph(
        &mut self,
        queue: &wgpu::Queue,
        font: impl Into<FontId>,
        glyph_id: u16,
        font_size: u16,
        phase: u8,
    ) -> Result<GlyphEntry> {
        self.get_glyph_with_usage(queue, font.into(), glyph_id, font_size, phase)
            .map(|(entry, _)| entry)
    }

    pub(crate) fn get_glyph_with_usage(
        &mut self,
        queue: &wgpu::Queue,
        font: FontId,
        glyph_id: u16,
        font_size: u16,
        phase: u8,
    ) -> Result<(GlyphEntry, usize)> {
        let font_size = font_size.max(1);
        let key = GlyphKey {
            font,
            glyph_id,
            font_size,
            phase: phase % phase_count(font_size).max(1),
        };
        self.use_counter = self.use_counter.wrapping_add(1);
        if let Some(cached) = self.glyph_cache.get_mut(&key) {
            self.glyph_usage[cached.usage] = self.use_counter;
            return Ok((cached.entry, cached.usage));
        }

        let Some((mut entry, coverage)) = Self::rasterize(&mut self.fonts, &mut self.scale, key)
        else {
            let entry = GlyphEntry {
                uv_rect: WHITE_UV_RECT,
                size: [0.0, 0.0],
                left: 0.0,
                top: 0.0,
            };
            let usage = self.glyph_usage.len();
            self.glyph_usage.push(self.use_counter);
            self.glyph_cache.insert(key, CachedGlyph { entry, usage });
            return Ok((entry, usage));
        };
        let dimensions = (entry.size[0] as u32, entry.size[1] as u32);
        let (x, y) = match self.allocate(dimensions.0, dimensions.1) {
            Some(position) => position,
            None => {
                self.evict_lru(queue, dimensions)?;
                match self.allocate(dimensions.0, dimensions.1) {
                    Some(position) => position,
                    None => {
                        self.reset_cache();
                        self.allocate(dimensions.0, dimensions.1).with_context(|| {
                            format!("GUI glyph atlas cannot fit glyph {glyph_id} at {font_size}px",)
                        })?
                    }
                }
            }
        };
        self.upload_mask(queue, x, y, dimensions.0, dimensions.1, &coverage);
        entry.uv_rect = atlas_uv_rect(x, y, dimensions.0 as usize, dimensions.1 as usize);
        let usage = self.glyph_usage.len();
        self.glyph_usage.push(self.use_counter);
        self.glyph_cache.insert(key, CachedGlyph { entry, usage });
        Ok((entry, usage))
    }

    fn rasterize(
        fonts: &mut Fonts,
        scale: &mut ScaleContext,
        key: GlyphKey,
    ) -> Option<(GlyphEntry, Vec<u8>)> {
        let phases = f32::from(phase_count(key.font_size));
        let offset = f32::from(key.phase) / phases;
        let mut scaler = scale
            .builder(fonts.get(key.font)?)
            .size(f32::from(key.font_size))
            .hint(true)
            .build();
        let image = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .offset(Vector::new(offset, 0.0))
            .render(&mut scaler, key.glyph_id)?;
        let placement = image.placement;
        if placement.width == 0 || placement.height == 0 {
            return None;
        }
        Some((
            GlyphEntry {
                uv_rect: WHITE_UV_RECT,
                size: [placement.width as f32, placement.height as f32],
                left: placement.left as f32,
                top: placement.top as f32,
            },
            image.data,
        ))
    }

    pub fn get_vector(&mut self, queue: &wgpu::Queue, key: VectorKey) -> Result<Option<[f32; 4]>> {
        if key.width == 0
            || key.height == 0
            || key.width > MAX_VECTOR_SIZE
            || key.height > MAX_VECTOR_SIZE
        {
            return Ok(None);
        }
        if let Some(uv_rect) = self.vector_cache.get(&key) {
            return Ok(Some(*uv_rect));
        }
        let Some(tree) = self.vector_trees.get(key.icon as usize) else {
            return Ok(None);
        };
        let Some(mask) = rasterize_vector(tree, key.width, key.height) else {
            return Ok(None);
        };
        let (width, height) = (key.width as u32, key.height as u32);
        let (x, y) = match self.allocate(width, height) {
            Some(position) => position,
            None => {
                self.evict_lru(queue, (width, height))?;
                match self.allocate(width, height) {
                    Some(position) => position,
                    None => {
                        self.reset_cache();
                        self.allocate(width, height).with_context(|| {
                            let name = VECTOR_SOURCES
                                .get(key.icon as usize)
                                .map_or("?", |(name, _)| *name);
                            format!("GUI atlas cannot fit icon '{name}' at {width}x{height}")
                        })?
                    }
                }
            }
        };
        self.upload_mask(queue, x, y, width, height, &mask);
        let uv_rect = atlas_uv_rect(x, y, width as usize, height as usize);
        self.vector_cache.insert(key, uv_rect);
        Ok(Some(uv_rect))
    }

    fn evict_lru(&mut self, queue: &wgpu::Queue, required: (u32, u32)) -> Result<()> {
        let mut recent: Vec<_> = self
            .glyph_cache
            .iter()
            .map(|(key, cached)| (*key, self.glyph_usage[cached.usage]))
            .collect();
        recent.sort_unstable_by_key(|(_, used)| std::cmp::Reverse(*used));
        recent.truncate(recent.len() / 2);

        self.glyph_cache.clear();
        self.glyph_usage.clear();
        self.vector_cache.clear();
        self.shelf_x = 1;
        self.shelf_y = 3;
        self.shelf_height = 0;
        self.generation = self.generation.wrapping_add(1);

        for (key, last_used) in recent {
            let Some((mut entry, coverage)) =
                Self::rasterize(&mut self.fonts, &mut self.scale, key)
            else {
                continue;
            };
            let (width, height) = (entry.size[0] as u32, entry.size[1] as u32);
            let Some((x, y)) = self.allocate(width, height) else {
                break;
            };
            self.upload_mask(queue, x, y, width, height, &coverage);
            entry.uv_rect = atlas_uv_rect(x, y, width as usize, height as usize);
            let usage = self.glyph_usage.len();
            self.glyph_usage.push(last_used);
            self.glyph_cache.insert(key, CachedGlyph { entry, usage });
        }

        if required.0 + GLYPH_PADDING * 2 > GLYPH_ATLAS_SIZE
            || required.1 + GLYPH_PADDING * 2 > GLYPH_ATLAS_SIZE
        {
            anyhow::bail!("glyph dimensions exceed the GUI atlas");
        }
        Ok(())
    }

    fn reset_cache(&mut self) {
        self.glyph_cache.clear();
        self.glyph_usage.clear();
        self.vector_cache.clear();
        self.shelf_x = 1;
        self.shelf_y = 3;
        self.shelf_height = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    fn upload_mask(
        &self,
        queue: &wgpu::Queue,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        mask: &[u8],
    ) {
        let padded_width = width + GLYPH_PADDING * 2;
        let padded_height = height + GLYPH_PADDING * 2;
        let mut padded = vec![0; (padded_width * padded_height) as usize];
        for row in 0..height as usize {
            let source = &mask[row * width as usize..(row + 1) * width as usize];
            let start = (row as u32 + GLYPH_PADDING) * padded_width + GLYPH_PADDING;
            padded[start as usize..start as usize + width as usize].copy_from_slice(source);
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: x - GLYPH_PADDING,
                    y: y - GLYPH_PADDING,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &padded,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_width),
                rows_per_image: Some(padded_height),
            },
            wgpu::Extent3d {
                width: padded_width,
                height: padded_height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn allocate(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let padded_width = width.checked_add(GLYPH_PADDING * 2)?;
        let padded_height = height.checked_add(GLYPH_PADDING * 2)?;
        if padded_width > GLYPH_ATLAS_SIZE || padded_height > GLYPH_ATLAS_SIZE {
            return None;
        }
        if self.shelf_x + padded_width > GLYPH_ATLAS_SIZE {
            self.shelf_x = 0;
            self.shelf_y += self.shelf_height;
            self.shelf_height = 0;
        }
        if self.shelf_y + padded_height > GLYPH_ATLAS_SIZE {
            return None;
        }
        let position = (self.shelf_x + GLYPH_PADDING, self.shelf_y + GLYPH_PADDING);
        self.shelf_x += padded_width;
        self.shelf_height = self.shelf_height.max(padded_height);
        Some(position)
    }
}
