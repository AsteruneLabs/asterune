use std::sync::Arc;

use asterune_game_core::assets::SCHEME;
use glam::Vec3;

use crate::assets::branding::LOGO_PNG;
use crate::assets::textures::{decals, particles};
use crate::mesh::Vertex;
use crate::render::compressed::{CompressedTexture, Effort};
use crate::render::mip_chain::{self, MipContent};
use crate::render::{ColorLut, IesProfile, SKYBOX_MAX_SIZE};
use crate::{http, project_assets, render};

fn read_location(source: &str) -> anyhow::Result<Vec<u8>> {
    if let Some(path) = asterune_fs::path::from_file_url(source) {
        Ok(asterune_platform::fs::read(path)?)
    } else if let Some(url) = web_url(source) {
        Ok(http::fetch_bytes(url)?)
    } else {
        Ok(asterune_platform::fs::read(source)?)
    }
}

pub(super) fn arriving(source: &str) -> bool {
    #[cfg(target_family = "wasm")]
    return web_url(source.trim()).is_some_and(http::arriving);
    #[cfg(not(target_family = "wasm"))]
    {
        let _ = source;
        false
    }
}

fn web_url(source: &str) -> Option<&str> {
    (source.starts_with("http://") || source.starts_with("https://")).then_some(source)
}

fn project_image_bytes(source: &str) -> Option<anyhow::Result<Vec<u8>>> {
    use asterune_game_core::assets::{self, AssetError, AssetKind};
    match assets::read_content(source, AssetKind::Image) {
        Err(AssetError::NotAnAsset) => None,
        result => Some(result.map_err(anyhow::Error::from)),
    }
}

fn project_bytes(
    source: &str,
    kinds: &[asterune_game_core::assets::AssetKind],
    refusal: &str,
) -> anyhow::Result<Vec<u8>> {
    use asterune_game_core::assets::{self, AssetError};
    let (path, _) = match assets::locate_content(source) {
        Err(AssetError::NotAnAsset) => anyhow::bail!("{refusal}; {source:?} is neither"),
        result => result?,
    };
    let kind = path.kind();
    anyhow::ensure!(
        kinds.contains(&kind),
        "{refusal}; {} is {}",
        path.content_id(),
        kind.label().to_lowercase()
    );
    Ok(assets::read_content(source, kind)?)
}

pub(super) fn read_image(source: &str) -> anyhow::Result<Vec<u8>> {
    project_image_bytes(source).unwrap_or_else(|| read_location(source))
}

pub(crate) fn decode_square_rgba(bytes: &[u8]) -> (Vec<u8>, u32) {
    let image = image::load_from_memory(bytes)
        .expect("bundled particle texture must decode")
        .to_rgba8();
    square_rgba(image)
}

fn decode_foreign_square_rgba(bytes: &[u8]) -> anyhow::Result<(Vec<u8>, u32)> {
    Ok(square_rgba(project_assets::decode_image(bytes)?.to_rgba8()))
}

fn square_rgba(image: image::RgbaImage) -> (Vec<u8>, u32) {
    let (width, height) = (image.width(), image.height());
    let side = width.max(height);
    if width == height {
        return (image.into_raw(), side);
    }
    let mut square = image::RgbaImage::from_pixel(side, side, image::Rgba([0, 0, 0, 0]));
    let ox = ((side - width) / 2) as i64;
    let oy = ((side - height) / 2) as i64;
    image::imageops::overlay(&mut square, &image, ox, oy);
    (square.into_raw(), side)
}

pub(crate) fn load_decal_pixels(source: &str) -> anyhow::Result<(Vec<u8>, u32)> {
    let bytes = match decals::builtin(source) {
        Some(bytes) => bytes.to_vec(),
        None if source == "asterune://logo" => LOGO_PNG.to_vec(),
        None => read_image(source)?,
    };
    let image = project_assets::decode_image(&bytes)?
        .resize_exact(512, 512, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Ok((image.into_raw(), 512))
}

const ENVIRONMENT_MAX_WIDTH: u32 = 8192;

pub(crate) fn load_environment(source: &str) -> anyhow::Result<image::Rgb32FImage> {
    let bytes = read_image(source)?;
    let map = project_assets::decode_environment(&bytes).map_err(|error| {
        anyhow::anyhow!("{source} is not a Radiance HDR environment map: {error}")
    })?;
    let map = if map.width() > ENVIRONMENT_MAX_WIDTH {
        map.resize(
            ENVIRONMENT_MAX_WIDTH,
            ENVIRONMENT_MAX_WIDTH / 2,
            image::imageops::FilterType::Triangle,
        )
    } else {
        map
    };
    Ok(map.to_rgb32f())
}

pub(crate) fn load_high_clouds(source: &str) -> anyhow::Result<image::Rgb32FImage> {
    let picture = project_assets::decode_image(&read_image(source)?)?;
    let picture = if picture.width() > ENVIRONMENT_MAX_WIDTH {
        picture.resize(
            ENVIRONMENT_MAX_WIDTH,
            ENVIRONMENT_MAX_WIDTH / 2,
            image::imageops::FilterType::Triangle,
        )
    } else {
        picture
    };
    Ok(picture.to_rgb32f())
}

pub(crate) fn load_worn_texture(
    source: &str,
    content: MipContent,
) -> anyhow::Result<super::Decoded> {
    use super::Decoded;
    let bytes = mesh_texture_bytes(source)?;
    if asterune_texture::is_dds(&bytes) {
        return decode_mesh_texture(source, &bytes);
    }
    let cache = render::BlockCache::of(&bytes, content);
    if let Some(texture) = cache.as_ref().and_then(render::BlockCache::read) {
        return Ok(Decoded::Compressed(Arc::new(texture)));
    }
    let image = Arc::new(project_assets::decode_image(&bytes)?.to_rgba8());
    if !render::compressed::encodable(image.dimensions()) {
        return Ok(Decoded::Image(image));
    }
    let levels = mip_chain::fresh_chain(Arc::clone(&image), content);
    let Some(texture) = CompressedTexture::encode(&levels, Effort::Quick) else {
        return Ok(Decoded::Image(image));
    };
    if cache.is_some() && is_project_image(source) {
        super::refine::later(source, content);
    }
    Ok(Decoded::Compressed(Arc::new(texture)))
}

fn is_project_image(source: &str) -> bool {
    use asterune_game_core::assets::{AssetKind, AssetPath};
    AssetPath::parse(source).is_ok_and(|path| path.kind() == AssetKind::Image)
}

pub(crate) fn load_mesh_texture(source: &str) -> anyhow::Result<super::Decoded> {
    decode_mesh_texture(source, &mesh_texture_bytes(source)?)
}

fn mesh_texture_bytes(source: &str) -> anyhow::Result<Vec<u8>> {
    match decals::builtin(source) {
        Some(bytes) => Ok(bytes.to_vec()),
        None => read_image(source),
    }
}

fn decode_mesh_texture(source: &str, bytes: &[u8]) -> anyhow::Result<super::Decoded> {
    if asterune_texture::is_dds(bytes) {
        let texture = CompressedTexture::from_dds(bytes)?;
        if texture.uploadable() {
            return Ok(super::Decoded::Compressed(Arc::new(texture)));
        }
        let image = texture.decode().ok_or_else(|| {
            anyhow::anyhow!(
                "{source}: this GPU cannot read {:?} textures",
                texture.format
            )
        })?;
        return Ok(super::Decoded::Image(Arc::new(image)));
    }
    Ok(super::Decoded::Image(Arc::new(
        project_assets::decode_image(bytes)?.to_rgba8(),
    )))
}

pub(crate) fn load_stand_in(source: &str) -> anyhow::Result<super::Decoded> {
    let bytes = read_image(source)?;
    if asterune_texture::is_dds(&bytes) {
        let small = CompressedTexture::from_dds(&bytes)?
            .small_levels(64)
            .filter(CompressedTexture::uploadable)
            .ok_or_else(|| anyhow::anyhow!("{source} has no small levels to draw"))?;
        return Ok(super::Decoded::Compressed(std::sync::Arc::new(small)));
    }
    let levels = render::mip_chain::stand_in(&bytes, || {
        anyhow::Ok(project_assets::decode_image(&bytes)?.to_rgba8())
    })?;
    Ok(super::Decoded::Mips(levels))
}

fn builtin_particle_bytes(source: &str) -> Option<&'static [u8]> {
    let path = source.strip_prefix("astasset://")?;
    particles::sheet(path)
}

pub(crate) fn load_particle_pixels(source: &str) -> anyhow::Result<(Vec<u8>, u32)> {
    match builtin_particle_bytes(source) {
        Some(bytes) => Ok(decode_square_rgba(bytes)),
        None => decode_foreign_square_rgba(&read_image(source)?),
    }
}

pub(crate) fn load_custom_mesh_data(source: &str) -> anyhow::Result<(Vec<Vertex>, Vec<u32>)> {
    anyhow::ensure!(
        !source.trim().starts_with(SCHEME),
        "{source} is a project asset; models are imported into the place, not referenced"
    );
    let bytes = read_location(source)?;
    let (document, buffers, _) = gltf::import_slice(&bytes)?;
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for node in document.nodes() {
        let Some(mesh) = node.mesh() else { continue };
        let transform = glam::Mat4::from_cols_array_2d(&node.transform().matrix());
        let normal_matrix = glam::Mat3::from_mat4(transform).inverse().transpose();
        for primitive in mesh.primitives() {
            let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
            let Some(positions) = reader.read_positions() else {
                continue;
            };
            let positions: Vec<[f32; 3]> = positions.collect();
            let normals: Vec<[f32; 3]> = reader
                .read_normals()
                .map(Iterator::collect)
                .unwrap_or_else(|| vec![[0.0, 1.0, 0.0]; positions.len()]);
            let uvs: Vec<[f32; 2]> = reader
                .read_tex_coords(0)
                .map(|coords| coords.into_f32().collect())
                .unwrap_or_else(|| vec![[0.0, 0.0]; positions.len()]);
            let base = vertices.len() as u32;
            for ((position, normal), uv) in positions.iter().zip(&normals).zip(&uvs) {
                vertices.push(Vertex {
                    position: transform.transform_point3(Vec3::from(*position)).to_array(),
                    normal: (normal_matrix * Vec3::from(*normal))
                        .normalize_or_zero()
                        .to_array(),
                    uv: *uv,
                    ..Vertex::PLAIN
                });
            }
            match reader.read_indices() {
                Some(read) => indices.extend(read.into_u32().map(|index| base + index)),
                None => indices.extend(base..base + positions.len() as u32),
            }
        }
    }
    anyhow::ensure!(!vertices.is_empty(), "custom mesh '{source}' is empty");
    Ok((vertices, indices))
}

pub(crate) fn load_color_lut(source: &str) -> anyhow::Result<ColorLut> {
    use asterune_game_core::assets::AssetKind;
    let bytes = match render::builtin_lut(source) {
        Some(bytes) => bytes.to_vec(),
        None => project_bytes(
            source,
            &[AssetKind::ColorGrade, AssetKind::Image],
            "ColorGradingEffect.LookupTable takes an engine LUT (astasset://luts/…) or a \
             project color grade (.cube) or LUT strip image",
        )?,
    };
    ColorLut::decode(&bytes)
}

pub(crate) fn load_light_cookie(source: &str) -> anyhow::Result<image::RgbaImage> {
    let bytes = match render::builtin_cookie(source) {
        Some(bytes) => bytes.to_vec(),
        None => read_image(source)?,
    };
    Ok(project_assets::decode_image(&bytes)?.to_rgba8())
}

pub(crate) fn load_light_profile(source: &str) -> anyhow::Result<image::RgbaImage> {
    use asterune_game_core::assets::AssetKind;
    let bytes = match render::builtin_ies(source) {
        Some(bytes) => bytes.to_vec(),
        None => project_bytes(
            source,
            &[AssetKind::LightProfile],
            "Light.IesProfile takes an engine profile (astasset://ies/…) or a project light \
             profile (.ies)",
        )?,
    };
    let text = String::from_utf8_lossy(&bytes);
    Ok(IesProfile::parse(&text)?.rasterise(256))
}

pub(crate) fn load_density_volume(
    source: &str,
) -> anyhow::Result<asterune_texture::volume::DensityVolume> {
    use asterune_game_core::assets::{self, AssetKind};
    use asterune_texture::volume;
    let bytes = match assets::locate_content(source) {
        Ok((path, _)) if path.kind() == AssetKind::VolumeTexture => {
            assets::read_content(source, AssetKind::VolumeTexture)?
        }
        _ => read_image(source)?,
    };
    if volume::is_ktx2(&bytes) {
        return Ok(volume::read_ktx2_volume(&bytes)?);
    }
    let image = project_assets::decode_image(&bytes)?.to_rgba8();
    Ok(volume::volume_from_atlas(
        image.as_raw(),
        image.width(),
        image.height(),
        volume::atlas_layout_from_name(source),
    )?)
}

pub(crate) fn load_sky_face_pixels(source: &str) -> anyhow::Result<(Vec<u8>, u32)> {
    let image = project_assets::decode_image(&read_image(source)?)?;
    let side = image.width().max(image.height()).clamp(1, SKYBOX_MAX_SIZE);
    let image = if image.width() == side && image.height() == side {
        image
    } else {
        image.resize_exact(side, side, image::imageops::FilterType::Triangle)
    };
    Ok((image.to_rgba8().into_raw(), side))
}

#[cfg(test)]
mod tests {
    use super::web_url;

    #[test]
    fn bundled_particle_sprites_load() {
        for source in [
            "astasset://textures/particles/sparkles_main.dds",
            "astasset://textures/particles/smoke_main.dds",
            "astasset://textures/particles/fire_main.dds",
            "astasset://textures/particles/explosion_main.dds",
            "astasset://textures/particles/glow_main.dds",
            "astasset://textures/particles/spray_main.dds",
            "astasset://textures/particles/drops_main.dds",
        ] {
            let (pixels, size) = super::load_particle_pixels(source)
                .unwrap_or_else(|error| panic!("{source} failed to load: {error:#}"));
            assert!(size > 0);
            assert_eq!(pixels.len(), (size as usize) * (size as usize) * 4);
        }
        assert!(super::builtin_particle_bytes("astasset://other/head.mesh").is_none());
        assert!(super::builtin_particle_bytes("https://example.test/a.png").is_none());
    }

    #[test]
    fn grades_and_profiles_come_from_engine_or_project_only() {
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = asterune_testkit::scratch_path("lighting-assets");
        asterune_platform::fs::create_dir_all(root.join("lighting")).unwrap();
        asterune_platform::fs::write(
            root.join("lighting/Down.ies"),
            crate::assets::textures::lighting::IES_DOWNLIGHT,
        )
        .unwrap();
        asterune_platform::fs::write(
            root.join("lighting/Flat.cube"),
            "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
        )
        .unwrap();
        let strip = image::RgbaImage::from_fn(16, 4, |x, y| {
            image::Rgba([(x % 4 * 85) as u8, (y * 85) as u8, (x / 4 * 85) as u8, 255])
        });
        asterune_platform::fs::create_dir_all(root.join("images")).unwrap();
        strip.save(root.join("images/Strip.png")).unwrap();
        image::RgbaImage::new(8, 8)
            .save(root.join("images/Square.png"))
            .unwrap();
        let outside = root.join("outside.ies");
        asterune_platform::fs::write(&outside, crate::assets::textures::lighting::IES_DOWNLIGHT)
            .unwrap();
        asterune_game_core::assets::set_project_root(Some(root.clone()));

        assert!(super::load_light_profile("astasset://ies/downlight").is_ok());
        assert!(super::load_light_profile("asset://lighting/Down.ies").is_ok());
        assert_eq!(
            super::load_color_lut("asset://lighting/Flat.cube")
                .unwrap()
                .size,
            2
        );
        assert_eq!(
            super::load_color_lut("asset://images/Strip.png")
                .unwrap()
                .size,
            4
        );
        assert!(super::load_color_lut("asset://images/Square.png").is_err());
        assert!(super::load_color_lut("asset://lighting/Down.ies").is_err());
        let path = outside.display().to_string();
        for refused in [
            path.clone(),
            format!("file://{path}"),
            "https://example.test/grade.cube".to_owned(),
            "asset://lighting/Missing.ies".to_owned(),
        ] {
            assert!(
                super::load_light_profile(&refused).is_err(),
                "{refused} must not be read"
            );
            assert!(
                super::load_color_lut(&refused).is_err(),
                "{refused} must not be read"
            );
        }
        asterune_game_core::assets::set_project_root(None);
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }

    fn ktx2_volume() -> Vec<u8> {
        let mut bytes = vec![
            0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
        ];
        for word in [9u32, 1, 2, 2, 2, 0, 1, 1, 0] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0u8; 32]);
        for word in [104u64, 8, 8] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend((0..8u8).map(|value| value * 30));
        bytes
    }

    #[test]
    fn density_textures_load_from_volumes_and_flipbooks() {
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = asterune_testkit::scratch_path("fog-density-assets");
        asterune_platform::fs::create_dir_all(root.join("volumes")).unwrap();
        asterune_platform::fs::create_dir_all(root.join("images")).unwrap();
        asterune_platform::fs::write(root.join("volumes/Smoke.ktx2"), ktx2_volume()).unwrap();
        let flipbook = image::RgbaImage::from_fn(4, 2, |x, _| {
            image::Rgba([if x < 2 { 0 } else { 255 }, 0, 0, 255])
        });
        flipbook.save(root.join("images/Puff_2x1.png")).unwrap();
        image::RgbaImage::new(5, 3)
            .save(root.join("images/Odd.png"))
            .unwrap();
        asterune_game_core::assets::set_project_root(Some(root.clone()));

        let volume = super::load_density_volume("asset://volumes/Smoke.ktx2").unwrap();
        assert_eq!(volume.size, [2, 2, 2]);
        assert_eq!(volume.density, [0, 30, 60, 90, 120, 150, 180, 210]);
        let puff = super::load_density_volume("asset://images/Puff_2x1.png").unwrap();
        assert_eq!(puff.size, [2, 2, 2]);
        assert_eq!(puff.density, [0, 0, 0, 0, 255, 255, 255, 255]);
        assert!(super::load_density_volume("asset://images/Odd.png").is_err());
        assert!(super::load_density_volume("asset://volumes/Missing.ktx2").is_err());

        asterune_game_core::assets::set_project_root(None);
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }

    #[test]
    fn compressed_texture_upgrades_to_finer_copy() {
        use super::MipContent;
        use crate::app::asset_loader::Decoded;
        use crate::render::compressed::{EncoderScope, test_encoder};
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _gfx = crate::render::Gfx::new_offscreen(32, 32).expect("GPU");
        let root = asterune_testkit::scratch("worn-pictures");
        *crate::render::TEST_TEXTURE_DIRECTORY.lock().unwrap() = Some(root.join("kept"));
        asterune_platform::fs::create_dir_all(root.join("images")).unwrap();
        for (name, side) in [("Large", 512), ("Small", 64)] {
            image::RgbaImage::from_pixel(side, side, image::Rgba([200, 100, 50, 255]))
                .save(root.join(format!("images/{name}.png")))
                .unwrap();
        }
        asterune_game_core::assets::set_project_root(Some(root));
        let load = |name: &str| {
            super::load_worn_texture(&format!("asset://images/{name}.png"), MipContent::Color)
                .unwrap()
        };
        assert!(matches!(load("Large"), Decoded::Image(_)), "no encoder");

        let _encoder = EncoderScope::new(test_encoder);
        let texel = || match load("Large") {
            Decoded::Compressed(texture) => texture.decode().unwrap()[(300, 300)].0,
            _ => panic!("not compressed"),
        };
        assert_eq!(texel(), [200, 100, 50, 254]);
        let until = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(20);
        while texel() != [200, 100, 50, 128] {
            assert!(
                asterune_platform::time::Instant::now() < until,
                "the finer copy is never read"
            );
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(20));
        }
        assert!(matches!(load("Small"), Decoded::Image(_)));
        *crate::render::TEST_TEXTURE_DIRECTORY.lock().unwrap() = None;
        asterune_game_core::assets::set_project_root(None);
    }

    #[test]
    fn remote_source_requires_http() {
        assert_eq!(
            web_url("https://example.test/hat.png"),
            Some("https://example.test/hat.png")
        );
        assert_eq!(
            web_url("http://example.test/hat.png"),
            Some("http://example.test/hat.png")
        );
        assert!(web_url("astassetid://decal-123").is_none());
        assert!(web_url("asset://images/logo.png").is_none());
        assert!(web_url("example://1818").is_none());
    }
}
