use glam::{IVec2, Vec2};

use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::edit::Edited;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{GroundTraits, HeightSample};

pub use asterune_core_types::terrain::heightmap::{Colormap, Heightmap, ImportOptions};

pub const MAX_SIDE: u32 = 8192;

fn open(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    if asterune_texture::is_dds(bytes) {
        let dds = asterune_texture::Dds::parse(bytes)
            .map_err(|error| format!("the picture could not be read: {error}"))?;
        check_size(dds.width, dds.height)?;
        return dds
            .decode(0)
            .and_then(|pixels| image::RgbaImage::from_raw(dds.width, dds.height, pixels))
            .map(image::DynamicImage::ImageRgba8)
            .ok_or_else(|| format!("{:?} DDS pictures cannot be decoded", dds.format));
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| format!("the picture could not be read: {error}"))?;
    let image = reader
        .decode()
        .map_err(|error| format!("the picture could not be decoded: {error}"))?;
    check_size(image.width(), image.height())?;
    Ok(image)
}

fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("the picture is empty".to_owned());
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!(
            "the picture is {width}×{height}; the largest a heightmap can be is {MAX_SIDE}×{MAX_SIDE}"
        ));
    }
    Ok(())
}

pub fn measure(path: &std::path::Path) -> Result<(u32, u32), String> {
    let (width, height) = image::ImageReader::open(path)
        .map_err(|error| format!("the picture could not be read: {error}"))?
        .with_guessed_format()
        .map_err(|error| format!("the picture could not be read: {error}"))?
        .into_dimensions()
        .map_err(|error| format!("the picture could not be decoded: {error}"))?;
    check_size(width, height)?;
    Ok((width, height))
}

pub(super) fn decode_heightmap(bytes: &[u8]) -> Result<Heightmap, String> {
    let image = open(bytes)?;
    let (width, depth) = (image.width(), image.height());
    let luma = image.into_luma16();
    Ok(Heightmap {
        width,
        depth,
        heights: luma
            .pixels()
            .map(|pixel| f32::from(pixel.0[0]) / f32::from(u16::MAX))
            .collect(),
    })
}

pub(super) fn decode_colormap(bytes: &[u8]) -> Result<Colormap, String> {
    let image = open(bytes)?;
    let (width, depth) = (image.width(), image.height());
    Ok(Colormap {
        width,
        depth,
        pixels: image.into_rgb8().pixels().map(|pixel| pixel.0).collect(),
    })
}

pub fn colormap_color(material: TerrainMaterial) -> [u8; 3] {
    material
        .swatch_color()
        .unwrap_or([0.5; 3])
        .map(|channel| (channel * 255.0).round() as u8)
}

pub fn material_for_color(rgb: [u8; 3]) -> TerrainMaterial {
    let mut best = (u32::MAX, TerrainMaterial::GRASS);
    for material in TerrainMaterial::NATURAL.iter().copied() {
        let known = colormap_color(material);
        let distance: u32 = (0..3)
            .map(|channel| {
                let d = i32::from(known[channel]) - i32::from(rgb[channel]);
                (d * d) as u32
            })
            .sum();
        if distance < best.0 {
            best = (distance, material);
        }
    }
    best.1
}

pub fn import(
    field: &mut TerrainField,
    heightmap: &Heightmap,
    colormap: Option<&Colormap>,
    options: &ImportOptions,
) -> Edited {
    let low = options.min.min(options.max);
    let high = options.min.max(options.max);
    let (min, max) = (
        Vec2::new(low.x, low.z).ceil().as_ivec2(),
        Vec2::new(high.x, high.z).floor().as_ivec2(),
    );
    let across = Vec2::new(high.x - low.x, high.z - low.z).max(Vec2::ONE);
    let material = if options.material.is_solid() {
        options.material
    } else {
        TerrainMaterial::GRASS
    };
    crate::landscape::lay(field, min, max, |column: IVec2| {
        let at = (column.as_vec2() - Vec2::new(low.x, low.z)) / across;
        let chosen = colormap.map_or(material, |map| material_for_color(map.sample(at.x, at.y)));
        HeightSample {
            height: low.y + heightmap.sample(at.x, at.y) * (high.y - low.y),
            surface: chosen.index(),
            under: chosen.index(),
            traits: GroundTraits::default(),
        }
    })
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn encode_png(width: u32, height: u32, pixels: &[u8], color: image::ColorType) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut bytes),
            pixels,
            width,
            height,
            color,
            image::ImageFormat::Png,
        )
        .unwrap();
        bytes
    }

    #[test]
    fn texture_graph_samples_height_and_color() {
        let pixels = [
            [0, 0, 0, 255],
            [51, 51, 51, 255],
            [255, 255, 255, 255],
            [51, 51, 51, 255],
        ];
        let picture = asterune_texture::dds_with_mips(
            asterune_texture::Format::Rgba8,
            2,
            2,
            pixels.as_flattened(),
        )
        .unwrap();
        let heights = decode_heightmap(&picture).unwrap();
        assert_eq!((heights.width, heights.depth), (2, 2));
        for (height, expected) in heights.heights.iter().zip([0.0, 0.2, 1.0, 0.2]) {
            assert!((height - expected).abs() < 1e-3, "{height}");
        }
        let colours = decode_colormap(&picture).unwrap();
        assert_eq!(colours.pixels[1..3], [[51; 3], [255; 3]]);
    }

    #[test]
    fn ramp_image_produces_sloped_terrain() {
        let pixels: Vec<u8> = (0..16 * 16).map(|i| ((i % 16) * 17) as u8).collect();
        let png = encode_png(16, 16, &pixels, image::ColorType::L8);
        let heightmap = Heightmap::decode(&png).unwrap();
        assert_eq!((heightmap.width, heightmap.depth), (16, 16));
        let mut field = TerrainField::new();
        import(
            &mut field,
            &heightmap,
            None,
            &ImportOptions {
                min: Vec3::new(0.0, 10.0, 0.0),
                max: Vec3::new(60.0, 40.0, 60.0),
                material: TerrainMaterial::ROCK,
            },
        );
        for x in [0.0, 30.0, 60.0] {
            let height = crate::query::surface_height(&field, x, 20.0, 90.0, -90.0).unwrap();
            let expected = 10.0 + x / 60.0 * 30.0;
            assert!((height - expected).abs() < 0.02, "{height} at {x}");
        }
        assert_eq!(
            crate::query::sample(&field, Vec3::new(20.0, 20.0, 20.0)).material,
            TerrainMaterial::ROCK
        );
    }

    #[test]
    fn colormaps_choose_materials_by_nearest_swatch() {
        assert_eq!(
            material_for_color(colormap_color(TerrainMaterial::SAND)),
            TerrainMaterial::SAND
        );
        assert_eq!(
            material_for_color(colormap_color(TerrainMaterial::SNOW)),
            TerrainMaterial::SNOW
        );
        let red = encode_png(2, 2, &[200, 30, 30].repeat(4), image::ColorType::Rgb8);
        let map = Colormap::decode(&red).unwrap();
        assert_eq!(map.sample(0.5, 0.5), [200, 30, 30]);
    }

    #[test]
    fn heightmap_rejects_invalid_image() {
        assert!(Heightmap::decode(b"not a picture").is_err());
    }
}
