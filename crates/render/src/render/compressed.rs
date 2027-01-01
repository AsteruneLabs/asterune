use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use anyhow::{Context, Result};
pub use asterune_texture::Effort;
use asterune_texture::{Bc7Encoder, Dds, Format};
use rayon::prelude::*;

pub(super) static BLOCK_COMPRESSION: AtomicBool = AtomicBool::new(false);
static MAX_SIDE: AtomicU32 = AtomicU32::new(8192);

pub(crate) fn note_device(device: &wgpu::Device) {
    BLOCK_COMPRESSION.store(
        device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
        Ordering::Relaxed,
    );
    MAX_SIDE.store(device.limits().max_texture_dimension_2d, Ordering::Relaxed);
}

pub(crate) fn block_compression() -> bool {
    BLOCK_COMPRESSION.load(Ordering::Relaxed)
}

static ENCODER: RwLock<Option<Bc7Encoder>> = RwLock::new(None);

pub fn set_encoder(encoder: Bc7Encoder) {
    *ENCODER.write().unwrap_or_else(PoisonError::into_inner) = Some(encoder);
}

fn encoder() -> Option<Bc7Encoder> {
    *ENCODER.read().unwrap_or_else(PoisonError::into_inner)
}

pub fn has_encoder() -> bool {
    encoder().is_some()
}

#[cfg(any(test, feature = "test-support"))]
pub struct EncoderScope {
    _turn: std::sync::MutexGuard<'static, ()>,
}

#[cfg(any(test, feature = "test-support"))]
impl EncoderScope {
    pub fn new(encoder: Bc7Encoder) -> Self {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        set_encoder(encoder);
        Self { _turn: turn }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for EncoderScope {
    fn drop(&mut self) {
        *ENCODER.write().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

const LEAST_TEXELS: u32 = 256 * 256;

pub fn encodable((width, height): (u32, u32)) -> bool {
    has_encoder()
        && block_compression()
        && width * height >= LEAST_TEXELS
        && width.is_multiple_of(4)
        && height.is_multiple_of(4)
}

const STRIP: usize = 64;

#[derive(Debug)]
pub struct CompressedTexture {
    pub format: Format,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) levels: Vec<Vec<u8>>,
}

impl CompressedTexture {
    pub fn from_dds(bytes: &[u8]) -> Result<Self> {
        let dds = Dds::parse(bytes).map_err(|error| anyhow::anyhow!("{error}"))?;
        let max_side = MAX_SIDE.load(Ordering::Relaxed).max(1);
        let first = (0..dds.level_count())
            .find(|&level| {
                let (w, h) = dds.level_size(level);
                w.max(h) <= max_side
            })
            .context("the DDS is larger than this GPU's textures")?;
        let (width, height) = dds.level_size(first);
        Ok(Self {
            format: dds.format,
            width,
            height,
            levels: (first..dds.level_count())
                .map(|level| dds.level(level).to_vec())
                .collect(),
        })
    }

    pub fn encode(levels: &[Arc<image::RgbaImage>], effort: Effort) -> Option<Self> {
        let (width, height) = levels.first()?.dimensions();
        let encoder = encoder().filter(|_| encodable((width, height)))?;
        let opaque = levels[0]
            .as_raw()
            .iter()
            .skip(3)
            .step_by(4)
            .all(|a| *a == 255);
        let blocks = |level: &Arc<image::RgbaImage>| {
            let strips = level
                .as_raw()
                .par_chunks(level.width() as usize * 4 * STRIP);
            strips
                .map(|strip| {
                    let rows = strip.len() as u32 / (level.width() * 4);
                    encoder(level.width(), rows, strip, opaque, effort)
                })
                .collect::<Vec<_>>()
                .concat()
        };
        Some(Self {
            format: Format::Bc7,
            width,
            height,
            levels: levels.iter().map(blocks).collect(),
        })
    }

    pub(crate) fn to_dds(&self) -> Option<Vec<u8>> {
        asterune_texture::write_dds(self.format, self.width, self.height, &self.levels)
    }

    pub fn small_levels(mut self, side: u32) -> Option<Self> {
        let first = (0..self.levels.len()).find(|&level| {
            let (width, height) =
                asterune_texture::level_size(self.width, self.height, level as u32);
            width.max(height) <= side
        })?;
        (self.width, self.height) =
            asterune_texture::level_size(self.width, self.height, first as u32);
        self.levels.drain(..first);
        Some(self)
    }

    pub fn bytes(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }

    pub fn uploadable(&self) -> bool {
        self.format.is_compressed()
            && self.format != Format::Bc4
            && block_compression()
            && self.width.is_multiple_of(4)
            && self.height.is_multiple_of(4)
    }

    pub fn two_channel(&self) -> bool {
        self.format.channels() == 2
    }

    pub fn decode(&self) -> Option<image::RgbaImage> {
        let pixels =
            asterune_texture::decode_level(self.format, self.width, self.height, &self.levels[0])?;
        image::RgbaImage::from_raw(self.width, self.height, pixels)
    }

    fn wgpu_format(&self, srgb: bool) -> Option<wgpu::TextureFormat> {
        use wgpu::TextureFormat as T;
        Some(match (self.format, srgb) {
            (Format::Bc1, false) => T::Bc1RgbaUnorm,
            (Format::Bc1, true) => T::Bc1RgbaUnormSrgb,
            (Format::Bc2, false) => T::Bc2RgbaUnorm,
            (Format::Bc2, true) => T::Bc2RgbaUnormSrgb,
            (Format::Bc3, false) => T::Bc3RgbaUnorm,
            (Format::Bc3, true) => T::Bc3RgbaUnormSrgb,
            (Format::Bc4, _) => T::Bc4RUnorm,
            (Format::Bc5, _) => T::Bc5RgUnorm,
            (Format::Bc6hUfloat, _) => T::Bc6hRgbUfloat,
            (Format::Bc7, false) => T::Bc7RgbaUnorm,
            (Format::Bc7, true) => T::Bc7RgbaUnormSrgb,
            (Format::Rgba8 | Format::Bgra8 | Format::Rgbx8 | Format::Bgrx8, _) => return None,
        })
    }

    pub fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        srgb: bool,
        label: &str,
    ) -> Option<wgpu::TextureView> {
        if !self.uploadable()
            || !device
                .features()
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
            || self.width.max(self.height) > device.limits().max_texture_dimension_2d
        {
            return None;
        }
        let format = self.wgpu_format(srgb)?;
        let block = self.format.block_bytes()? as u32;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: self.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for (level, data) in self.levels.iter().enumerate() {
            let (width, height) =
                asterune_texture::level_size(self.width, self.height, level as u32);
            let (blocks_x, blocks_y) = (width.div_ceil(4), height.div_ceil(4));
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(blocks_x * block),
                    rows_per_image: Some(blocks_y),
                },
                wgpu::Extent3d {
                    width: blocks_x * 4,
                    height: blocks_y * 4,
                    depth_or_array_layers: 1,
                },
            );
        }
        Some(texture.create_view(&wgpu::TextureViewDescriptor::default()))
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_encoder(width: u32, height: u32, rgba: &[u8], _: bool, effort: Effort) -> Vec<u8> {
    let mut blocks = Vec::new();
    for y in (0..height).step_by(4) {
        for x in (0..width).step_by(4) {
            let at = (y * width + x) as usize * 4;
            let mut texel = [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]];
            if effort == Effort::Fine {
                texel[3] = 128;
            }
            let mut block = 1u128 << 6;
            for (channel, value) in texel.into_iter().enumerate() {
                let end = u128::from(value >> 1);
                block |= (end | end << 7) << (7 + channel * 14);
            }
            blocks.extend(block.to_le_bytes());
        }
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_image_preserves_texels_and_mip_levels() {
        BLOCK_COMPRESSION.store(true, Ordering::Relaxed);
        let _encoder = EncoderScope::new(test_encoder);
        let picture = image::RgbaImage::from_fn(256, 260, |x, y| {
            image::Rgba([(x / 4 * 2) as u8, (y / 4 * 2) as u8, 40, 254])
        });
        let half = image::RgbaImage::from_pixel(128, 130, image::Rgba([90, 80, 70, 254]));
        let texture =
            CompressedTexture::encode(&[Arc::new(picture.clone()), Arc::new(half)], Effort::Quick)
                .unwrap();
        assert_eq!(texture.decode().unwrap(), picture);
        assert_eq!(texture.levels[1].len(), 32 * 33 * 16);
    }

    #[test]
    fn small_and_uneven_pictures_are_not_encoded() {
        BLOCK_COMPRESSION.store(true, Ordering::Relaxed);
        let _encoder = EncoderScope::new(test_encoder);
        let encodes = |width, height| {
            let picture = Arc::new(image::RgbaImage::new(width, height));
            CompressedTexture::encode(&[picture], Effort::Quick).is_some()
        };
        assert!(encodes(256, 256));
        assert!(!encodes(128, 256));
        assert!(!encodes(510, 512));
        assert!(!encodes(512, 510));
    }

    #[test]
    fn smallest_levels_end_mip_chain() {
        let rgba: Vec<u8> = (0..32 * 16).flat_map(|at| [at as u8, 90, 0, 255]).collect();
        let file = asterune_texture::dds_with_mips(Format::Bc1, 32, 16, &rgba).unwrap();
        let whole = CompressedTexture::from_dds(&file).unwrap();
        let small = CompressedTexture::from_dds(&file)
            .unwrap()
            .small_levels(8)
            .unwrap();
        assert_eq!((small.width, small.height), (8, 4));
        assert_eq!(small.levels, whole.levels[2..]);
        assert_eq!(small.decode().unwrap().dimensions(), (8, 4));
        let one = Dds::parse(&file).unwrap().level(0).to_vec();
        let unmipped = CompressedTexture {
            levels: vec![one],
            ..whole
        };
        assert!(unmipped.small_levels(8).is_none());
    }
}
