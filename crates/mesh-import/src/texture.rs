//! Portable, content-addressed images. Keep compressed bytes shared across every
//! material/instance; importing a large scene must not decode all its images.
use std::io::Cursor;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use asterune_texture::Dds;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub struct ImportedTexture {
    pub name: String,
    pub content_id: String,
    pub sha256: String,
    pub bytes: Arc<[u8]>,
    pub dimensions: (u32, u32),
}

const MAX_SIDE: u32 = 16384;

impl ImportedTexture {
    pub fn read(bytes: Vec<u8>, name: impl Into<String>) -> Result<Self> {
        let name = name.into();
        if asterune_texture::is_dds(&bytes) {
            let dds = Dds::parse(&bytes).with_context(|| format!("reading texture '{name}'"))?;
            let dimensions = (dds.width, dds.height);
            check_dimensions(&name, dimensions)?;
            return Ok(Self::keep(bytes, name, "dds", dimensions));
        }
        let format = image::guess_format(&bytes)
            .ok()
            .or_else(|| looks_like_tga(&bytes).then_some(image::ImageFormat::Tga))
            .with_context(|| format!("texture '{name}' has an unsupported image format"))?;
        let extension = match format {
            image::ImageFormat::Png => "png",
            image::ImageFormat::Jpeg => "jpg",
            image::ImageFormat::Hdr => "hdr",
            image::ImageFormat::Tga | image::ImageFormat::Bmp => {
                let dimensions = image::ImageReader::with_format(Cursor::new(&bytes), format)
                    .into_dimensions()
                    .with_context(|| format!("reading texture '{name}'"))?;
                check_dimensions(&name, dimensions)?;
                let image = image::load_from_memory_with_format(&bytes, format)
                    .with_context(|| format!("reading texture '{name}'"))?;
                let mut png = Vec::new();
                image
                    .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                    .with_context(|| format!("rewriting texture '{name}' as PNG"))?;
                return Ok(Self::keep(png, name, "png", dimensions));
            }
            _ => bail!("texture '{name}' must be PNG, JPEG, DDS, TGA, BMP or Radiance HDR"),
        };
        let dimensions = image::ImageReader::with_format(Cursor::new(&bytes), format)
            .into_dimensions()
            .with_context(|| format!("reading texture '{name}'"))?;
        check_dimensions(&name, dimensions)?;
        Ok(Self::keep(bytes, name, extension, dimensions))
    }

    fn keep(bytes: Vec<u8>, name: String, extension: &str, dimensions: (u32, u32)) -> Self {
        let sha256 = hex::encode(Sha256::digest(&bytes));
        Self {
            content_id: format!("asset://Images/imported/{}.{extension}", &sha256[..56]),
            sha256,
            name,
            dimensions,
            bytes: bytes.into(),
        }
    }

    pub fn is_dds(&self) -> bool {
        asterune_texture::is_dds(&self.bytes)
    }

    pub fn sample(&self, side: u32) -> Option<image::RgbaImage> {
        if self.is_dds() {
            let dds = Dds::parse(&self.bytes).ok()?;
            let level = dds.level_at_most(side);
            let (width, height) = dds.level_size(level);
            let image = image::RgbaImage::from_raw(width, height, dds.decode(level)?)?;
            return Some(if width.max(height) > side {
                image::DynamicImage::ImageRgba8(image)
                    .thumbnail(side.max(1), side.max(1))
                    .to_rgba8()
            } else {
                image
            });
        }
        let image = image::load_from_memory(&self.bytes).ok()?;
        Some(if image.width().max(image.height()) > side {
            image.thumbnail(side, side).to_rgba8()
        } else {
            image.to_rgba8()
        })
    }

    pub fn with_green_flipped(&self) -> Result<Self> {
        let mut bytes = self.bytes.to_vec();
        if self.is_dds() && asterune_texture::flip_dds_green(&mut bytes)? {
            return Ok(Self::keep(bytes, self.name.clone(), "dds", self.dimensions));
        }
        let mut image = if self.is_dds() {
            let dds = Dds::parse(&bytes)?;
            image::RgbaImage::from_raw(
                dds.width,
                dds.height,
                dds.decode(0).with_context(|| {
                    format!("the green channel of '{}' cannot be flipped", self.name)
                })?,
            )
            .context("the DDS is short")?
        } else {
            image::load_from_memory(&bytes)
                .with_context(|| format!("reading texture '{}'", self.name))?
                .to_rgba8()
        };
        for pixel in image.pixels_mut() {
            pixel[1] = 255 - pixel[1];
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
        Ok(Self::keep(png, self.name.clone(), "png", self.dimensions))
    }
}

fn check_dimensions(name: &str, dimensions: (u32, u32)) -> Result<()> {
    if dimensions.0 == 0 || dimensions.1 == 0 || dimensions.0 > MAX_SIDE || dimensions.1 > MAX_SIDE
    {
        bail!("texture '{name}' has unsupported dimensions {dimensions:?}");
    }
    Ok(())
}

pub(crate) fn resolve_emissive_averages(materials: &mut [crate::scene::ImportedMaterial]) {
    let mut averages = std::collections::HashMap::new();
    for material in materials {
        if material.emissive_average.is_some() || !material.emissive.iter().any(|c| *c > 0.0) {
            continue;
        }
        let average = material
            .emissive_texture
            .as_ref()
            .map_or([1.0; 3], |texture| {
                *averages
                    .entry(texture.content_id.clone())
                    .or_insert_with(|| {
                        let Some(pixels) = texture.sample(128) else {
                            return [1.0; 3];
                        };
                        let mut sum = [0.0f64; 3];
                        for pixel in pixels.pixels() {
                            for channel in 0..3 {
                                let value = f64::from(pixel[channel]) / 255.0;
                                sum[channel] += if value <= 0.04045 {
                                    value / 12.92
                                } else {
                                    ((value + 0.055) / 1.055).powf(2.4)
                                };
                            }
                        }
                        let count = f64::from(pixels.width()) * f64::from(pixels.height());
                        sum.map(|value| (value / count.max(1.0)) as f32)
                    })
            });
        material.emissive_average = Some(std::array::from_fn(|channel| {
            material.emissive[channel] * average[channel]
        }));
    }
}

fn looks_like_tga(bytes: &[u8]) -> bool {
    bytes.len() > 18
        && matches!(bytes[1], 0 | 1)
        && matches!(bytes[2], 1 | 2 | 3 | 9 | 10 | 11)
        && matches!(bytes[16], 8 | 15 | 16 | 24 | 32)
}
