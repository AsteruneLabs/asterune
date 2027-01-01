use glam::{IVec2, IVec3, Quat, Vec3};

use super::*;
use crate::terrain::features::{FeatureKind, Ribbon, RibbonMode, RibbonPoint};
use crate::terrain::shapes::Shape;
use crate::terrain::tiles::{
    BRICK_SAMPLES, GroundTraits, HeightSample, KEEP_MATERIAL, OffsetSample, TILE_SAMPLES,
};
use crate::terrain::{MaterialRule, PaletteEntry, TerrainMaterial};

fn heights(phase: i32) -> Tile {
    let mut tile = HeightTile::empty();
    for index in 0..TILE_SAMPLES {
        let (x, z) = (index as i32 % TILE_SIDE, index as i32 / TILE_SIDE);
        if (20..24).contains(&x) && (30..35).contains(&z) {
            continue;
        }
        tile.set(
            index,
            HeightSample {
                height: ((x + phase) * (z - 20)) as f32 * 0.37 - 900.0,
                surface: (x / 9) as u8,
                under: 3,
                traits: GroundTraits {
                    flow: (z * 3) as u8,
                    sediment: (x * 2) as u8,
                },
            },
        );
    }
    tile.settle();
    Tile::Height(Arc::new(tile))
}

fn offsets() -> Tile {
    let mut tile = OffsetTile::empty();
    for index in 900..1300 {
        tile.set(
            index,
            OffsetSample {
                offset: index as f32 * -0.013,
                paint: 7,
            },
        );
    }
    tile.settle();
    Tile::Offset(Arc::new(tile))
}

fn brick(seed: i16) -> Tile {
    let mut brick = Brick::empty();
    for index in 100..BRICK_SAMPLES - 50 {
        brick.offset[index] = if index % 7 < 4 {
            seed
        } else {
            (index as i16).wrapping_mul(37)
        };
        brick.material[index] = 4;
    }
    Tile::Brick(brick.shared())
}

fn sample_field() -> TerrainField {
    let mut field = TerrainField::new();
    field.put(TileKey::Height { z: -2, x: 1 }, Some(heights(0)), None);
    field.put(TileKey::Offset { z: -4, x: 3 }, Some(offsets()), None);
    for (layer, level, at) in [
        (Layer::Under, 0, IVec3::new(-1, 0, 0)),
        (Layer::Over, 0, IVec3::new(-1, 0, 0)),
        (Layer::Under, 2, IVec3::new(5, -9, 40)),
    ] {
        field.put(
            TileKey::brick(layer, level, at),
            Some(brick(level as i16 + 50)),
            None,
        );
    }
    field
}

#[test]
fn field_bytes_round_trip() {
    let field = sample_field();
    let read = TerrainField::from_bytes(&field.to_bytes()).unwrap();
    assert_eq!(read, field);
    assert_eq!(read.tile_count(), 5);
    let Some(Tile::Height(tile)) = read.tile(&TileKey::Height { z: -2, x: 1 }) else {
        panic!("the height tile is there");
    };
    assert!(!tile.get((32 * TILE_SIDE + 21) as usize).is_ground());
    let index = (5 * TILE_SIDE + 40) as usize;
    let expected = (40.0 * -15.0 * 0.37 - 900.0) * 256.0;
    assert_eq!(tile.get(index).height * 256.0, f32::round(expected));
    assert_eq!(tile.get(index).traits.flow, 15);
}

#[test]
fn smooth_heights_average_one_byte_per_sample() {
    let mut tile = HeightTile::empty();
    for index in 0..TILE_SAMPLES {
        let (x, z) = (index as f32 % 64.0, (index / 64) as f32);
        tile.set(
            index,
            HeightSample {
                height: (x * 0.11).sin() * 9.0 + (z * 0.07).cos() * 14.0 + 300.0,
                surface: 2,
                under: 8,
                traits: GroundTraits::default(),
            },
        );
    }
    tile.settle();
    let bytes = Tile::Height(Arc::new(tile)).encode().len();
    assert!(bytes < TILE_SAMPLES * 5 / 4, "{bytes} bytes");
}

#[test]
fn height_residuals_use_neighbor_plane() {
    let mut tile = HeightTile::empty();
    for z in 0..TILE_SIDE {
        for x in 0..TILE_SIDE {
            tile.height[(z * TILE_SIDE + x) as usize] = (3 * x + 5 * z) as f32 / 256.0;
        }
    }
    tile.height[2] = f32::NAN;
    tile.settle();
    let key = TileKey::Height { z: 0, x: 0 };
    let tile = Tile::Height(Arc::new(tile));
    let bytes = tile.encode();
    let row = |z: usize| &bytes[z * TILE_SIDE as usize..][..6];
    assert_eq!(row(0), [1, 7, 0, 19, 7, 7]);
    assert_eq!(row(1), [11, 1, 7, 7, 1, 1]);
    assert_eq!(row(2), [11, 1, 1, 1, 1, 1]);
    assert!(Tile::decode(&key, &bytes).unwrap() == tile);
}

#[test]
fn settled_ranges_detect_and_skip_gaps() {
    let mut tile = HeightTile::empty();
    let side = TILE_SIDE as usize;
    tile.height.fill(4.0);
    tile.height[3 * side + 3] = f32::NAN;
    tile.height[7 * side] = -9.0;
    for z in 8..16 {
        tile.height[z * side + 56..][..8].fill(f32::NAN);
    }
    tile.settle();
    let squares = [IVec2::new(0, 0), IVec2::new(7, 1), IVec2::new(7, 7)];
    assert_eq!(
        squares.map(|square| (tile.range(square), tile.has_gap(square))),
        [
            (Some((-9.0, 4.0)), true),
            (None, true),
            (Some((4.0, 4.0)), false)
        ]
    );
    assert_eq!(tile.whole_range(), Some((-9.0, 4.0)));
}

#[test]
fn damaged_bytes_are_rejected() {
    let bytes = sample_field().to_bytes();
    for cut in [1, 4, 9, 40, bytes.len() - 1] {
        assert!(
            TerrainField::from_bytes(&bytes[..cut]).is_err(),
            "cut {cut}"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(TerrainField::from_bytes(&longer).is_err());
    let mut version = bytes.clone();
    version[0] = 200;
    assert_eq!(
        TerrainField::from_bytes(&version).err(),
        Some(TerrainDecodeError::UnsupportedVersion(200))
    );
    use rayon::prelude::*;
    let offsets: Vec<usize> = (0..bytes.len()).step_by(3).collect();
    offsets.par_iter().for_each(|&at| {
        let mut changed = bytes.clone();
        changed[at] ^= 0x91;
        let _ = TerrainField::from_bytes(&changed);
    });
}

#[test]
fn joined_tile_parts_decode_to_original_field() {
    let field = sample_field();
    let keys: Vec<TileKey> = field.keys().collect();
    let (left, right) = keys.split_at(2);
    let parts = [field.encode_tiles(left), field.encode_tiles(right)];
    let joined = TerrainField::join_parts(&[&parts[0], &parts[1]]);
    assert_eq!(TerrainField::from_bytes(&joined).unwrap(), field);
}

#[test]
fn changes_since_lists_only_later_writes() {
    let mut field = sample_field();
    let (generation, revision) = (field.generation(), field.revision());
    assert!(field.changes_since(generation, revision).is_empty());
    let key = TileKey::brick(Layer::Over, 0, IVec3::new(-1, 0, 0));
    let touched = (Vec3::new(-3.0, 1.0, 1.0), Vec3::new(-2.0, 2.0, 90.0));
    assert!(field.put(key, Some(brick(9)), Some(touched)));
    assert!(!field.put(key, Some(brick(9)), None), "the same samples");
    let changes = field.changes_since(generation, revision);
    assert!(!changes.full);
    assert_eq!(changes.edits.len(), 1);
    assert_eq!(changes.edits[0].key, Some(key));
    assert_eq!(changes.edits[0].min, touched.0);
    assert_eq!(changes.edits[0].max.z, 4.0, "held to the brick");
    assert!(field.clone().changes_since(generation, revision).full);
}

#[test]
fn expired_edit_cursor_restarts_reader() {
    let mut field = TerrainField::new();
    let key = TileKey::brick(Layer::Under, 0, IVec3::ZERO);
    let start = field.revision();
    for write in 0..EDIT_LOG as i16 + 2 {
        field.put(key, Some(brick(1 + write % 2)), None);
    }
    assert!(field.changes_since(field.generation(), start).full);
    let recent = field.changes_since(field.generation(), field.revision() - 3);
    assert_eq!((recent.full, recent.edits.len()), (false, 3));
}

#[test]
fn empty_tiles_are_removed() {
    let mut field = sample_field();
    let key = TileKey::brick(Layer::Under, 2, IVec3::new(5, -9, 40));
    assert!(field.put(key, Some(Tile::Brick(Brick::empty().shared())), None));
    assert!(field.tile(&key).is_none());
    assert_eq!(field.tile_count(), 4);
    field.clear();
    assert!(field.is_empty() && !field.has_bricks());
}

#[test]
fn adopt_writes_only_differing_tiles() {
    let mut field = sample_field();
    let mut other = field.clone();
    other.put(TileKey::Height { z: 0, x: 0 }, Some(heights(3)), None);
    other.put(TileKey::Offset { z: -4, x: 3 }, None, None);
    let revision = field.revision();
    assert_eq!(field.adopt(&other), 2);
    assert_eq!(field, other);
    let changes = field.changes_since(field.generation(), revision);
    assert_eq!(
        changes.tiles().into_iter().collect::<Vec<_>>(),
        [
            TileKey::Height { z: 0, x: 0 },
            TileKey::Offset { z: -4, x: 3 }
        ]
    );
}

#[test]
fn adopt_imports_object_features() {
    let mut field = sample_field();
    let mut other = field.clone();
    let hall = Feature::new(
        7,
        FeatureKind::Solid {
            shape: Shape::Block {
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                size: Vec3::splat(8.0),
            },
            cut: true,
            blend: 0.0,
        },
    );
    other.set_features(vec![hall]);
    let revision = field.revision();
    assert_eq!(field.adopt(&other), 0, "no tile differs");
    assert_eq!(field.features(), other.features());
    let changes = field.changes_since(field.generation(), revision);
    assert!(changes.boxes().any(|(min, max)| {
        min.cmple(Vec3::splat(-4.0)).all() && max.cmpge(Vec3::splat(4.0)).all()
    }));
}

#[test]
fn uniform_bricks_share_samples() {
    let fill = |offset| {
        let mut brick = Brick::empty();
        brick.offset.fill(offset);
        brick.material.fill(6);
        Tile::Brick(brick.shared())
    };
    let mut field = TerrainField::new();
    for x in 0..500 {
        field.put(
            TileKey::brick(Layer::Under, 2, IVec3::new(x, 0, 0)),
            Some(fill(-2048)),
            None,
        );
    }
    assert_eq!(field.bytes(), BRICK_SAMPLES * 3);
    assert!(!fill(-2048).shares(&fill(-2047)));
}

#[test]
fn bricks_in_finds_every_level_coarsest_first() {
    let mut field = TerrainField::new();
    for (level, at) in [
        (0, IVec3::new(-17, 0, 0)),
        (0, IVec3::new(-1, 0, 0)),
        (2, IVec3::new(-1, 0, 0)),
        (1, IVec3::new(9, 0, 0)),
    ] {
        field.put(
            TileKey::brick(Layer::Under, level, at),
            Some(brick(3)),
            None,
        );
    }
    let found: Vec<(usize, i32)> = field
        .bricks_in(Vec3::new(-2.0, 0.0, 0.0), Vec3::new(20.0, 1.0, 1.0))
        .into_iter()
        .map(|(_, level, at, _)| (level, at.x))
        .collect();
    assert_eq!(found, [(2, -1), (0, -1)]);
}

#[test]
fn bricks_in_accepts_unbounded_height() {
    let mut field = TerrainField::new();
    for y in [-900, 4] {
        field.put(
            TileKey::brick(Layer::Under, 1, IVec3::new(2, y, 0)),
            Some(brick(3)),
            None,
        );
    }
    let every = |x: f32| {
        let (min, max) = (Vec3::new(x, f32::NEG_INFINITY, 0.0), f32::INFINITY);
        field.bricks_in(min, Vec3::new(x + 1.0, max, 1.0)).len()
    };
    assert_eq!((every(17.0), every(40.0)), (2, 0));
}

#[test]
fn bounds_reach_highest_sculpted_ground() {
    let mut field = TerrainField::new();
    let mut tile = HeightTile::empty();
    for index in 0..TILE_SAMPLES {
        tile.set(
            index,
            HeightSample {
                height: if index == 5 { 12.0 } else { 2.0 },
                ..HeightSample::NONE
            },
        );
    }
    tile.settle();
    field.put(
        TileKey::Height { z: 0, x: -1 },
        Some(Tile::Height(Arc::new(tile))),
        None,
    );
    let (min, max) = field.bounds().unwrap();
    assert_eq!((min.y, max.y), (2.0, 12.0));
    assert_eq!((min.x, max.x, min.z, max.z), (-64.0, 0.0, 0.0, 64.0));
}

#[test]
fn terrain_bounds_track_source_edits() {
    let mut field = TerrainField::new();
    let height = |height: f32| {
        let mut tile = HeightTile::empty();
        for index in 0..TILE_SAMPLES {
            let none = HeightSample::NONE;
            tile.set(index, HeightSample { height, ..none });
        }
        tile.settle();
        Some(Tile::Height(Arc::new(tile)))
    };
    let top = |field: &TerrainField| field.bounds().unwrap().1.y;
    field.put(TileKey::Height { z: 0, x: 0 }, height(2.0), None);
    field.put(TileKey::Height { z: 0, x: 9 }, height(8.0), None);
    assert_eq!(top(&field), 8.0);
    let old = field.clone();
    field.put(TileKey::Height { z: 0, x: 9 }, None, None);
    assert_eq!((top(&field), top(&old)), (2.0, 8.0));
    let mut lifted = OffsetTile::empty();
    for index in 0..TILE_SAMPLES {
        let offset = 3.0;
        lifted.set(index, OffsetSample { offset, paint: 7 });
    }
    lifted.settle();
    let key = TileKey::Offset { z: 1, x: 1 };
    field.put(key, Some(Tile::Offset(Arc::new(lifted))), None);
    assert_eq!(top(&field), 5.0);
}

#[test]
fn stored_bounds_hold_every_tile() {
    let mut field = TerrainField::new();
    field.put(TileKey::Height { z: -9, x: 2 }, Some(heights(0)), None);
    field.put(TileKey::Height { z: 3, x: 30 }, Some(heights(1)), None);
    let across = |field: &TerrainField| {
        let (min, max) = field.stored_bounds().unwrap();
        ((min.x, min.z), (max.x, max.z))
    };
    assert_eq!(across(&field), ((127.0, -577.0), (1984.0, 256.0)));
    let key = TileKey::brick(Layer::Under, 2, IVec3::new(-20, 0, 40));
    field.put(key, Some(brick(3)), None);
    let (min, max) = field.stored_bounds().unwrap();
    for key in field.keys() {
        let (low, high) = key.bounds();
        assert!(min.cmple(low).all() && max.cmpge(high).all(), "{key:?}");
    }
}

#[test]
fn feature_edits_invalidate_old_and_new_bounds() {
    let road = |z: f32| {
        Feature::new(
            1,
            FeatureKind::Ribbon(Ribbon::new(
                RibbonMode::Flatten,
                [0.0, 50.0]
                    .map(|x| RibbonPoint {
                        position: Vec3::new(x, 3.0, z),
                        half_width: 4.0,
                        depth: 0.0,
                    })
                    .into(),
                2.0,
            )),
        )
    };
    let hill = Feature::new(
        2,
        FeatureKind::Solid {
            shape: Shape::Block {
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                size: Vec3::ONE,
            },
            cut: false,
            blend: 0.0,
        },
    );
    let mut field = TerrainField::new();
    field.set_features(vec![hill.clone(), road(0.0)]);
    let revision = field.revision();
    assert!(!field.set_features(vec![road(0.0), hill.clone()]));
    assert!(field.set_features(vec![road(100.0), hill]));
    let edits = field.changes_since(field.generation(), revision).edits;
    let spans: Vec<(f32, f32)> = edits.iter().map(|e| (e.min.z, e.max.z)).collect();
    assert_eq!(spans, [(-6.0, 6.0), (94.0, 106.0)]);
    assert!(edits.iter().all(|edit| edit.key.is_none()));
}

#[test]
fn empty_paint_preserves_keep_material() {
    let mut tile = OffsetTile::empty();
    assert!(!tile.set(3, OffsetSample::NONE));
    assert!(tile.set(
        3,
        OffsetSample {
            offset: 0.0,
            paint: 0
        }
    ));
    assert!(!tile.is_empty(), "paint alone is kept");
    assert_eq!(tile.get(4).paint, KEEP_MATERIAL);
}

#[test]
fn terrain_round_trip_preserves_palette() {
    let mut field = sample_field();
    let sent = field.clone();
    let layer = PaletteEntry {
        name: Some("Wet rock".to_owned()),
        material: Some(TerrainMaterial::ROCK),
        ..PaletteEntry::default()
    };
    assert!(field.edit_palette(|palette| {
        palette.set_layer(layer);
    }));
    assert_eq!(field.differing_tiles(&sent), [TileKey::Palette]);
    let mut received = sent.clone();
    received
        .apply_tiles(&field.encode_tiles(&[TileKey::Palette]))
        .unwrap();
    assert!(received.palette().find("Wet rock").is_some());
    assert_eq!(TerrainField::from_bytes(&field.to_bytes()).unwrap(), field);
    received.adopt(&sent);
    assert!(received.palette().is_plain());
}

#[test]
fn rule_changes_update_ground() {
    let mut field = sample_field();
    let (generation, revision) = (field.generation(), field.revision());
    field.edit_palette(|palette| {
        palette.change(TerrainMaterial::ROCK, |entry| entry.color = Some([1.0; 3]));
    });
    let changes = field.changes_since(generation, revision);
    assert_eq!((changes.edits.len(), changes.boxes().count()), (1, 0));
    let revision = field.revision();
    field.edit_palette(|palette| palette.rules.push(MaterialRule::default()));
    let changes = field.changes_since(generation, revision);
    let (low, high) = changes.boxes().next().expect("the ground");
    let (min, max) = field.bounds().unwrap();
    assert!(low.cmple(min).all() && high.cmpge(max).all());
}

#[test]
fn distant_tiles_skip_storage_and_reads() {
    for x in [i32::MIN, i32::MAX, (1 << 20) + 1] {
        let key = TileKey::Height { z: 0, x };
        let mut field = sample_field();
        assert!(!field.put(key, Some(heights(0)), None), "{x}");
        assert!(TerrainField::from_bytes(&field.to_bytes()).is_ok());
        let mut bytes = Vec::new();
        key.write(&mut bytes);
        assert!(TileKey::read(&bytes, &mut 0).is_err(), "{x}");
    }
}

#[test]
fn ground_survives_open_ended_rule() {
    let mut field = sample_field();
    field.edit_palette(|palette| {
        palette.rules.push(MaterialRule {
            height: Some([90.0, f32::INFINITY]),
            ..MaterialRule::default()
        });
    });
    let read = TerrainField::from_bytes(&field.to_bytes()).unwrap();
    assert_eq!(read, field);
}

#[test]
fn built_in_materials_follow_tiles_paint_and_layers() {
    let mut field = TerrainField::new();
    let ground = |surface: TerrainMaterial| {
        let mut tile = HeightTile::empty();
        for index in 0..TILE_SAMPLES {
            let sample = HeightSample {
                height: 1.0,
                surface: surface.index(),
                under: TerrainMaterial::ROCK.index(),
                traits: GroundTraits::default(),
            };
            tile.set(index, sample);
        }
        tile.settle();
        Some(Tile::Height(Arc::new(tile)))
    };
    let mut layer = TerrainMaterial::AIR;
    field.edit_palette(|palette| {
        let of_snow = PaletteEntry {
            material: Some(TerrainMaterial::SNOW),
            ..PaletteEntry::default()
        };
        layer = palette.set_layer(of_snow).unwrap();
    });
    field.put(
        TileKey::Height { z: 0, x: 0 },
        ground(TerrainMaterial::GRASS),
        None,
    );
    field.put(TileKey::Height { z: 0, x: 1 }, ground(layer), None);
    let mut paint = OffsetTile::empty();
    paint.set(
        0,
        OffsetSample {
            offset: 0.0,
            paint: TerrainMaterial::MUD.index(),
        },
    );
    paint.settle();
    field.put(
        TileKey::Offset { z: 0, x: 0 },
        Some(Tile::Offset(Arc::new(paint))),
        None,
    );
    assert_eq!(
        field.built_in_materials(),
        BTreeSet::from([
            TerrainMaterial::GRASS,
            TerrainMaterial::ROCK,
            TerrainMaterial::SNOW,
            TerrainMaterial::MUD,
        ])
    );
}
