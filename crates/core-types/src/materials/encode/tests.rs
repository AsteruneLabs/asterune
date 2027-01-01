use super::*;
use crate::enums::MATERIALS;

fn decode_color(block: &[u8]) -> [[f32; 3]; 16] {
    let first = u16::from_le_bytes([block[0], block[1]]);
    let second = u16::from_le_bytes([block[2], block[3]]);
    let selectors = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    let (a, b) = (from_565(first), from_565(second));
    let palette = if first > second {
        [
            a,
            b,
            [
                (2.0 * a[0] + b[0]) / 3.0,
                (2.0 * a[1] + b[1]) / 3.0,
                (2.0 * a[2] + b[2]) / 3.0,
            ],
            [
                (a[0] + 2.0 * b[0]) / 3.0,
                (a[1] + 2.0 * b[1]) / 3.0,
                (a[2] + 2.0 * b[2]) / 3.0,
            ],
        ]
    } else {
        [
            a,
            b,
            [
                (a[0] + b[0]) / 2.0,
                (a[1] + b[1]) / 2.0,
                (a[2] + b[2]) / 2.0,
            ],
            [0.0; 3],
        ]
    };
    let mut out = [[0.0; 3]; 16];
    for (index, texel) in out.iter_mut().enumerate() {
        *texel = palette[((selectors >> (index * 2)) & 3) as usize];
    }
    out
}

fn gradient(size: u32) -> Rgba {
    let mut pixels = Vec::new();
    for y in 0..size {
        for x in 0..size {
            pixels.extend_from_slice(&[
                (x * 255 / (size - 1)) as u8,
                (y * 255 / (size - 1)) as u8,
                128,
                ((x + y) * 255 / (2 * (size - 1))) as u8,
            ]);
        }
    }
    Rgba::new(size, size, pixels).unwrap()
}

#[test]
fn bc1_flat_block_is_exact() {
    let image = Rgba::new(4, 4, [200, 40, 90, 255].repeat(16)).unwrap();
    let bytes = encode_level(&image, BlockFormat::Bc1);
    assert_eq!(bytes.len(), 8);
    let decoded = decode_color(&bytes);
    for texel in decoded {
        assert_eq!(texel, [197.0, 40.0, 90.0]);
    }
}

#[test]
fn bc1_gradient_error_bounded() {
    let image = gradient(64);
    let bytes = encode_level(&image, BlockFormat::Bc1);
    assert_eq!(bytes.len(), 2_048);
    let mut worst = 0.0f32;
    for (block_index, block) in bytes.as_chunks::<8>().0.iter().enumerate() {
        let first = u16::from_le_bytes([block[0], block[1]]);
        let second = u16::from_le_bytes([block[2], block[3]]);
        let selectors = u32::from_le_bytes(block[4..8].try_into().unwrap());
        if first <= second {
            assert!(
                (0..16).all(|index| (selectors >> (index * 2)) & 3 != 3),
                "BC1 block {block_index} introduces transparent texels"
            );
        }
        let (bx, by) = ((block_index % 16) as u32, (block_index / 16) as u32);
        let decoded = decode_color(block);
        for y in 0..4 {
            for x in 0..4 {
                let source = image.texel(bx * 4 + x, by * 4 + y);
                let got = decoded[(y * 4 + x) as usize];
                for channel in 0..3 {
                    worst = worst.max((f32::from(source[channel]) - got[channel]).abs());
                }
            }
        }
    }
    assert!(worst <= 12.0, "worst channel error {worst}");
}

#[test]
fn colour_chains_keep_light_and_split_at_top_level() {
    use super::super::mips::MipContent;
    let checker: Vec<u8> = (0..64 * 64)
        .flat_map(|index| {
            let value = if (index % 64 + index / 64) % 2 == 0 {
                0
            } else {
                255
            };
            [value, value, value, 255]
        })
        .collect();
    let image = Rgba::new(64, 64, checker).unwrap();
    let chain = encode_mip_chain(&image, BlockFormat::Bc1, 7, MipContent::Color);
    let top = BlockFormat::Bc1.mip_chain_bytes(64, 1);
    assert_eq!(
        chain[top..],
        encode_lower_levels(&image, BlockFormat::Bc1, 7, MipContent::Color)[..],
    );
    let fourth = decode_level(
        &chain[BlockFormat::Bc1.mip_chain_bytes(64, 4)..],
        4,
        BlockFormat::Bc1,
    );
    let red = fourth.iter().map(|t| u32::from(t[0])).sum::<u32>() / fourth.len() as u32;
    assert!((180..=196).contains(&red), "{red}");
}

#[test]
fn project_material_packs_and_resolves() {
    let flat = |value: [u8; 4]| {
        Rgba::new(
            LAYER_SIZE,
            LAYER_SIZE,
            value.repeat((LAYER_SIZE * LAYER_SIZE) as usize),
        )
        .unwrap()
    };
    let maps = ProjectMaps {
        color: Some(flat([180, 60, 40, 255])),
        normal: Some(flat([128, 128, 255, 255])),
        roughness: Some(flat([200, 200, 200, 255])),
        ..Default::default()
    };
    let id = "asset://materials/walls/MossyBrick";
    let pack = compile_project_material(id, "MossyBrick", "Brick", Default::default(), &maps)
        .expect("it packs");
    assert_eq!(pack.manifest.id, id);
    let entry = &pack.manifest.materials[0];
    assert_eq!(
        entry.maps,
        vec![
            MapKind::Color,
            MapKind::Normal,
            MapKind::Height,
            MapKind::Surface
        ]
    );
    assert_eq!(
        pack.map_bytes(0, MapKind::Height).unwrap().len(),
        BlockFormat::Bc4.mip_chain_bytes(HEIGHT_SIZE, HEIGHT_SIZE.ilog2() + 1)
    );
    assert_eq!(
        pack.map_bytes(0, MapKind::Color).unwrap().len(),
        BlockFormat::Bc1.mip_chain_bytes(LAYER_SIZE, MIP_LEVELS)
    );
    assert_eq!(
        pack.map_bytes(0, MapKind::Normal).unwrap().len(),
        BlockFormat::Bc3.mip_chain_bytes(LAYER_SIZE, MIP_LEVELS)
    );

    let library = super::super::MaterialLibrary::new(None, vec![pack.manifest.clone()]);
    let brick = MATERIALS
        .iter()
        .position(|(name, _)| *name == "Brick")
        .unwrap() as u8;
    let resolved = library
        .resolve(id, brick)
        .expect("the part's material resolves");
    assert_eq!(resolved.pack.id, id);
}

fn layer(texel: impl Fn(usize) -> [u8; 4]) -> Option<Rgba> {
    let texels = (LAYER_SIZE * LAYER_SIZE) as usize;
    Rgba::new(
        LAYER_SIZE,
        LAYER_SIZE,
        (0..texels).flat_map(texel).collect(),
    )
}

#[test]
fn project_material_bumps_exceed_base_roughness() {
    let ridges = |index: usize| {
        let lean = if index.is_multiple_of(2) { 37 } else { 218 };
        [lean, 128, 218, 255]
    };
    let tuning = MaterialTuning {
        roughness: 0.25,
        ..Default::default()
    };
    for occlusion in [None, layer(|_| [255; 4])] {
        let maps = ProjectMaps {
            color: layer(|_| [90, 120, 40, 255]),
            normal: layer(ridges),
            occlusion,
            ..Default::default()
        };
        let pack =
            compile_project_material("asset://Turf", "Turf", "Grass", tuning, &maps).unwrap();
        let factor = pack.manifest.materials[0].params.roughness;
        let bytes = pack.map_bytes(0, MapKind::Surface).unwrap();
        let roughness = |level: u32| {
            let start = BlockFormat::Bc1.mip_chain_bytes(LAYER_SIZE, level);
            let texels = decode_level(&bytes[start..], LAYER_SIZE >> level, BlockFormat::Bc1);
            f32::from(texels[0][1]) / 255.0 * factor
        };
        assert!((roughness(0) - 0.25).abs() < 0.01, "{}", roughness(0));
        for level in [1, 5] {
            let got = roughness(level);
            assert!((got - 0.955).abs() < 0.015, "{got}");
        }
    }
}

#[test]
fn project_material_requires_map_for_metalness() {
    let metalness = |maps: ProjectMaps| {
        let pack = compile_project_material(
            "asset://Paint",
            "Paint",
            "Plastic",
            Default::default(),
            &maps,
        )
        .unwrap();
        let factor = pack.manifest.materials[0].params.metallic;
        let map = pack.map_bytes(0, MapKind::Surface).map_or(1.0, |bytes| {
            f32::from(decode_level(bytes, LAYER_SIZE, BlockFormat::Bc1)[0][2]) / 255.0
        });
        factor * map
    };
    let color = || layer(|_| [90, 120, 40, 255]);
    let bare = ProjectMaps {
        color: color(),
        ..Default::default()
    };
    assert_eq!(metalness(bare), 0.0);
    let bumpy = ProjectMaps {
        color: color(),
        normal: layer(|_| [128, 128, 255, 255]),
        ..Default::default()
    };
    assert_eq!(metalness(bumpy), 0.0);
    let metal = ProjectMaps {
        color: color(),
        metalness: layer(|_| [255; 4]),
        ..Default::default()
    };
    assert_eq!(metalness(metal), 1.0);
}

#[test]
fn material_without_color_map_rejected() {
    assert!(
        compile_project_material(
            "asset://materials/Nothing",
            "Nothing",
            "Brick",
            Default::default(),
            &ProjectMaps::default()
        )
        .is_err()
    );
}

#[test]
fn height_picture_replaces_heights_from_normals() {
    let flat = |value: [u8; 4]| {
        let texels = (LAYER_SIZE * LAYER_SIZE) as usize;
        Rgba::new(LAYER_SIZE, LAYER_SIZE, value.repeat(texels)).unwrap()
    };
    let ramp = (0..LAYER_SIZE * LAYER_SIZE)
        .flat_map(|index| {
            let value = 96 + (index % LAYER_SIZE * 64 / LAYER_SIZE) as u8;
            [value, value, value, 255]
        })
        .collect();
    let maps = ProjectMaps {
        color: Some(flat([90, 90, 90, 255])),
        normal: Some(flat([128, 128, 255, 255])),
        height: Some(Rgba::new(LAYER_SIZE, LAYER_SIZE, ramp).unwrap()),
        ..Default::default()
    };
    let id = "asset://materials/Shingle";
    let pack = compile_project_material(id, "Shingle", "Gravel", Default::default(), &maps)
        .expect("it packs");
    let bytes = pack.map_bytes(0, MapKind::Height).unwrap();
    let level = decode_level(bytes, HEIGHT_SIZE, BlockFormat::Bc4);
    let middle = (HEIGHT_SIZE / 2 * HEIGHT_SIZE) as usize;
    let at = |part: f32| f32::from(level[middle + (part * (HEIGHT_SIZE - 1) as f32) as usize][0]);
    for (part, expected) in [(0.0, 0.0), (0.25, 64.0), (0.5, 128.0), (1.0, 255.0)] {
        let height = at(part);
        assert!((height - expected).abs() < 10.0, "{height} at {part}");
    }
}

#[test]
fn height_chain_round_trips() {
    let size = 16u32;
    let height: Vec<f32> = (0..size * size)
        .map(|index| (index % size) as f32 / (size - 1) as f32)
        .collect();
    let chain = encode_height_chain(&height, size);
    assert_eq!(chain.len(), BlockFormat::Bc4.mip_chain_bytes(size, 5));
    let level = decode_level(&chain, size, BlockFormat::Bc4);
    for (texel, value) in level.iter().zip(&height) {
        let expected = value * 255.0;
        assert!(
            (f32::from(texel[0]) - expected).abs() <= 6.0,
            "{} vs {expected}",
            texel[0]
        );
    }
}

#[test]
fn bc3_round_trips() {
    let image = Rgba::new(
        8,
        8,
        (0..64)
            .flat_map(|i| [i as u8 * 4, 128, 255 - i as u8 * 4, i as u8 * 3])
            .collect(),
    )
    .unwrap();
    let bytes = encode_level(&image, BlockFormat::Bc3);
    let decoded = decode_level(&bytes, 8, BlockFormat::Bc3);
    for (index, texel) in decoded.iter().enumerate() {
        let source = &image.pixels[index * 4..index * 4 + 4];
        assert!((i32::from(texel[3]) - i32::from(source[3])).abs() <= 8);
        assert!((i32::from(texel[1]) - i32::from(source[1])).abs() <= 12);
    }
}

#[test]
fn packed_normals_keep_green() {
    for noise in [0u8, 1, 2] {
        let pixels: Vec<u8> = (0..64u32 * 64)
            .flat_map(|index| {
                let wobble =
                    ((index.wrapping_mul(2_654_435_761) >> 13) % (u32::from(noise) * 2 + 1)) as u8;
                let y = 128 - noise + wobble;
                [y, y, y, 128]
            })
            .collect();
        let image = Rgba::new(64, 64, pixels.clone()).unwrap();
        let bytes = encode_level_of(
            &image,
            BlockFormat::Bc3,
            super::super::mips::MipContent::PackedNormal,
        );
        let decoded = decode_level(&bytes, 64, BlockFormat::Bc3);
        let worst = decoded
            .iter()
            .enumerate()
            .map(|(index, texel)| (i32::from(texel[1]) - i32::from(pixels[index * 4 + 1])).abs())
            .max()
            .unwrap();
        assert!(worst <= 1, "y off by {worst} with noise {noise}");
    }
}
