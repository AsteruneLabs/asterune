use std::sync::Arc;

use asterune_core_types::materials::mips::{self, MipLevel};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MipContent {
    Color,
    Linear,
    Normal,
}

pub fn mip_chain(image: &image::RgbaImage, content: MipContent) -> Vec<image::RgbaImage> {
    let shared = match content {
        MipContent::Color => mips::MipContent::Color,
        MipContent::Linear => mips::MipContent::Linear,
        MipContent::Normal => mips::MipContent::Normal,
    };
    mips::mip_levels(image.width(), image.height(), image.as_raw(), shared, None)
        .into_iter()
        .map(
            |MipLevel {
                 width,
                 height,
                 pixels,
             }| {
                image::RgbaImage::from_raw(width, height, pixels).expect("sized to fit")
            },
        )
        .collect()
}

pub fn fresh_chain(
    image: Arc<image::RgbaImage>,
    content: MipContent,
) -> Vec<Arc<image::RgbaImage>> {
    let chain = mip_chain(&image, content);
    std::iter::once(image)
        .chain(chain.into_iter().map(Arc::new))
        .collect()
}

pub fn full_chain(image: Arc<image::RgbaImage>, content: MipContent) -> Vec<Arc<image::RgbaImage>> {
    let cache = super::mip_cache::MipCache::for_image(&image, content);
    let cached = cache.as_ref().and_then(|cache| cache.read());
    if let Some(cache) = &cache {
        cache.note(cached.is_some());
    }
    let chain = cached.unwrap_or_else(|| {
        let chain = mip_chain(&image, content);
        if let Some(cache) = cache {
            cache.write(&chain);
        }
        chain
    });
    std::iter::once(image)
        .chain(chain.into_iter().map(Arc::new))
        .collect()
}

const STAND_IN_SIDE: u32 = 64;

pub fn stand_in<E>(
    encoded: &[u8],
    decode: impl FnOnce() -> Result<image::RgbaImage, E>,
) -> Result<Vec<Arc<image::RgbaImage>>, E> {
    let cache = super::mip_cache::StandInCache::of(encoded);
    if let Some(kept) = cache.as_ref().and_then(|cache| cache.read()) {
        return Ok(chain_of(kept));
    }
    let small = shrink(&decode()?);
    if let Some(cache) = cache {
        cache.write(&small);
    }
    Ok(chain_of(small))
}

fn chain_of(image: image::RgbaImage) -> Vec<Arc<image::RgbaImage>> {
    let chain = mip_chain(&image, MipContent::Color);
    std::iter::once(image).chain(chain).map(Arc::new).collect()
}

fn shrink(image: &image::RgbaImage) -> image::RgbaImage {
    let (width, height) = image.dimensions();
    let step = (width.max(height) / (STAND_IN_SIDE * 8)).max(1);
    let sampled =
        image::RgbaImage::from_fn((width / step).max(1), (height / step).max(1), |x, y| {
            *image.get_pixel(x * step, y * step)
        });
    if sampled.width().max(sampled.height()) <= STAND_IN_SIDE {
        return sampled;
    }
    mip_chain(&sampled, MipContent::Color)
        .into_iter()
        .find(|level| level.width().max(level.height()) <= STAND_IN_SIDE)
        .expect("a chain ends at 1×1")
}

pub fn cache_stats() -> (u64, u64) {
    super::mip_cache::statistics()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_chain_preserves_sizes_and_averages_linear_color() {
        let checker = image::RgbaImage::from_fn(8, 4, |x, y| {
            image::Rgba(if (x + y) % 2 == 0 {
                [0, 0, 0, 255]
            } else {
                [255; 4]
            })
        });
        for content in [MipContent::Color, MipContent::Linear, MipContent::Normal] {
            let sizes: Vec<_> = mip_chain(&checker, content)
                .iter()
                .map(|l| l.dimensions())
                .collect();
            assert_eq!(sizes, [(4, 2), (2, 1), (1, 1)], "{content:?}");
        }
        let full = full_chain(Arc::new(checker.clone()), MipContent::Color);
        assert_eq!(*full[0], checker);
        assert!((185..=191).contains(&full.last().unwrap().get_pixel(0, 0).0[0]));
    }
}

#[cfg(test)]
mod stand_in_tests {
    use super::*;

    #[test]
    fn placeholder_preserves_luminance_and_aspect_ratio() {
        let picture = image::RgbaImage::from_fn(2048, 1024, |x, y| {
            image::Rgba(if x < 1024 {
                let light = if (x / 4 + y / 4) % 2 == 0 { 0 } else { 255 };
                [light, light, light, 255]
            } else {
                let (x, y) = (x % 128, y % 128);
                let disc = x.abs_diff(64).pow(2) + y.abs_diff(64).pow(2) < 40 * 40;
                [40, 160, 40, if disc { 255 } else { 0 }]
            })
        });
        let levels = stand_in(b"squares", || Ok::<_, ()>(picture)).unwrap();
        assert_eq!(levels[0].dimensions(), (64, 32));
        assert_eq!(levels.last().unwrap().dimensions(), (1, 1));
        let left = levels[0].get_pixel(16, 16).0;
        assert!((180..=196).contains(&left[0]), "half the light: {left:?}");
        let covered = levels[0]
            .enumerate_pixels()
            .filter(|(x, _, texel)| *x >= 34 && texel.0[3] >= 128)
            .count();
        assert!((190..=400).contains(&covered), "{covered} of 960 are solid");

        let tiny = image::RgbaImage::from_pixel(3, 200, image::Rgba([9, 8, 7, 255]));
        let levels = stand_in(b"tiny", || Ok::<_, ()>(tiny)).unwrap();
        assert_eq!(levels[0].get_pixel(0, 0).0, [9, 8, 7, 255]);
        assert!(levels[0].height() <= 64);
        assert_eq!(
            stand_in(b"unreadable", || Err("unreadable")),
            Err("unreadable")
        );
    }
}

#[cfg(test)]
mod timing {
    #[test]
    #[ignore]
    fn mip_chain_timing() {
        let image = image::RgbaImage::from_fn(2048, 1536, |x, y| {
            image::Rgba([(x % 251) as u8, (y % 241) as u8, ((x ^ y) % 239) as u8, 255])
        });
        for content in [super::MipContent::Color, super::MipContent::Normal] {
            let start = asterune_platform::time::Instant::now();
            let chain = super::mip_chain(&image, content);
            println!(
                "{content:?}: {} levels in {:?}",
                chain.len(),
                start.elapsed()
            );
        }
    }
}
