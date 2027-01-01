use std::sync::Arc;

use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::features::{Feature, FeatureKind, Stamp, StampMode};
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::picture::Picture;
use asterune_core_types::terrain::shapes::Shape;
use asterune_core_types::terrain::water::{LiveWater, WaterOrder, WaterPoint, WaterSurface};
use glam::{Quat, Vec3};

use super::tests::{channel, land};
use super::{enliven, settle};
use crate::edit::fill;

const TICK: f32 = 1.0 / 30.0;

fn basin_and_pit() -> (TerrainField, WaterOrder) {
    let field = land(72, |x, z| {
        let square = |at: f32, half: f32| (x - at).abs().max(z.abs()) < half;
        if square(-20.0, 15.0) || square(24.0, 9.0) {
            -6.0
        } else {
            0.0
        }
    });
    let order = WaterOrder::Lake {
        seed: Vec3::new(-20.0, -1.0, 0.0),
        reach: 60.0,
    };
    (field, order)
}

const LEVEL: f32 = (900.0 * 5.0 - 900.0 * 6.0 - 324.0 * 6.0 - 120.0 * 4.0) / 1344.0;

fn live(field: &TerrainField, order: &WaterOrder) -> Box<dyn LiveWater> {
    enliven(field, order, &Arc::new(settle(field, order)))
}

fn dig(field: &mut TerrainField, water: &mut dyn LiveWater, min: Vec3, max: Vec3) {
    let hole = Shape::Block {
        position: (min + max) * 0.5,
        rotation: Quat::IDENTITY,
        size: max - min,
    };
    fill(field, &hole, None);
    water.disturb(field, &[(min - 1.0, max + 1.0)], None);
}

fn run(field: &TerrainField, water: &mut dyn LiveWater, seconds: f32) {
    for _ in 0..(seconds / TICK) as usize {
        water.step(field, TICK);
    }
}

fn at(water: &dyn LiveWater, x: f32, z: f32) -> Option<WaterPoint> {
    let still = water.still().and_then(|still| still.at(x, z));
    still.or_else(|| water.running().at(x, z))
}

fn volume(water: &dyn LiveWater) -> f32 {
    (-70..70)
        .flat_map(|z| (-70..70).map(move |x| (x as f32 + 0.5, z as f32 + 0.5)))
        .filter_map(|(x, z)| at(water, x, z))
        .map(|water| water.surface - water.bed)
        .sum()
}

fn level(water: &dyn LiveWater) -> f32 {
    water.still().unwrap().level
}

#[test]
fn channel_equalizes_lake_and_pit_levels() {
    let (mut field, order) = basin_and_pit();
    let mut water = live(&field, &order);
    let full = volume(&*water);
    assert!(!water.step(&field, TICK), "it rests until something is dug");

    let (min, max) = (Vec3::new(-7.0, -4.0, -3.0), Vec3::new(17.0, 2.0, 3.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 3.0);
    let through = water.running().at(5.0, 0.0).expect("it is in the channel");
    assert!(through.velocity.x > 1.0, "{through:?}");
    assert!(at(&*water, 24.0, 6.0).is_none_or(|pit| pit.surface < -5.0));

    run(&field, &mut *water, 200.0);
    let pit = at(&*water, 24.0, 0.0).expect("the pit has filled");
    assert!((level(&*water) - LEVEL).abs() < 0.12, "{}", level(&*water));
    assert!((pit.surface - LEVEL).abs() < 0.12, "{pit:?}");
    let left = volume(&*water) / full;
    assert!((left - 1.0).abs() < 0.04, "{left} of it is left");
    assert!(!water.step(&field, TICK), "it has come to rest");
}

#[test]
fn waterfall_reaches_stamped_pit_floor() {
    let mut field = land(72, |x, z| {
        let basin = (x + 20.0).abs().max(z.abs()) < 15.0;
        if basin { -3.0 } else { 0.0 }
    });
    field.set_features(vec![Feature::new(
        1,
        FeatureKind::Stamp(Stamp {
            mode: StampMode::Add,
            position: Vec3::new(24.0, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            size: Vec3::new(18.0, 12.0, 18.0),
            picture: Picture::new(2, 2, vec![-1.0; 4]),
            falloff: 0.0,
            bare_from: 0.0,
        }),
    )]);
    let order = WaterOrder::Lake {
        seed: Vec3::new(-20.0, -1.0, 0.0),
        reach: 60.0,
    };
    let mut water = live(&field, &order);
    let (min, max) = (Vec3::new(-7.0, -2.8, -3.0), Vec3::new(17.0, 2.0, 3.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 30.0);
    let pit = at(&*water, 24.0, 0.0).expect("water in the pit");
    assert!((pit.bed + 12.0).abs() < 0.5, "{pit:?}");
}

#[test]
fn water_flows_through_submerged_tunnel() {
    let (mut field, order) = basin_and_pit();
    let mut water = live(&field, &order);
    let (min, max) = (Vec3::new(-7.0, -5.5, -2.0), Vec3::new(17.0, -3.0, 2.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 60.0);
    let pit = at(&*water, 24.0, 0.0).expect("the pit fills");
    assert!(pit.surface > -5.0, "{pit:?}");
    assert!(level(&*water) < -1.2);
}

#[test]
fn sealed_cave_remains_dry() {
    let (mut field, order) = basin_and_pit();
    let mut water = live(&field, &order);
    let (min, max) = (Vec3::new(-3.0, -12.0, -6.0), Vec3::new(9.0, -8.0, 6.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 10.0);
    assert_eq!(level(&*water), -1.0);
    assert!(at(&*water, 3.0, 0.0).is_none());
}

#[test]
fn shoreline_excavation_expands_lake() {
    let (mut field, order) = basin_and_pit();
    let mut water = live(&field, &order);
    let (min, max) = (Vec3::new(-7.0, -4.0, -5.0), Vec3::new(3.0, 2.0, 5.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 90.0);
    let bay = water.still().unwrap().at(-1.0, 0.0);
    assert!(
        bay.is_some_and(|bay| (bay.bed + 4.0).abs() < 0.3),
        "{bay:?}"
    );
    let expected = -1.0 - 80.0 * 3.0 / 980.0;
    assert!((level(&*water) - expected).abs() < 0.06);
    assert!(water.running().is_empty());
}

#[test]
fn live_water_replication_matches_source() {
    let (mut field, order) = basin_and_pit();
    let mut water = live(&field, &order);
    let mut remote_field = field.clone();
    let mut remote = live(&field, &order);
    let (min, max) = (Vec3::new(-7.0, -4.0, -3.0), Vec3::new(17.0, 2.0, 3.0));
    dig(&mut field, &mut *water, min, max);
    for tick in 0..900 {
        water.step(&field, TICK);
        if tick == 20 {
            dig(&mut remote_field, &mut *remote, min, max);
        }
        remote.step(&remote_field, TICK);
        if tick % 3 == 0
            && let Some(news) = water.news(2048)
        {
            assert!(news.len() < 4096, "{} bytes", news.len());
            remote.take(&remote_field, &news).unwrap();
        }
    }
    let same = |remote: &dyn LiveWater| {
        let off = (level(&*water) - level(remote)).abs();
        assert!(off < 0.03, "the levels are {off} m apart");
        for (x, z) in [(5.0, 0.0), (20.0, 4.0), (28.0, -5.0)] {
            let there = at(&*water, x, z).map(|water| water.surface);
            let here = at(remote, x, z).map(|water| water.surface);
            let off = there.zip(here).map(|(there, here)| (there - here).abs());
            assert!(off.is_some_and(|off| off < 0.1), "{there:?} and {here:?}");
        }
    };
    same(&*remote);
    let mut late = live(&field, &order);
    for part in water.all(8192) {
        late.take(&field, &part).unwrap();
    }
    late.step(&field, TICK);
    same(&*late);
}

#[test]
fn water_replication_rejects_truncated_or_corrupt_data() {
    let (mut field, order) = basin_and_pit();
    let mut water = live(&field, &order);
    let (min, max) = (Vec3::new(-7.0, -4.0, -3.0), Vec3::new(17.0, 2.0, 3.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 2.0);
    let news = water.news(4096).unwrap();
    for cut in [0, 3, 9, news.len() / 2, news.len() - 1] {
        assert!(water.take(&field, &news[..cut]).is_err(), "{cut} bytes");
    }
    for place in [i32::MAX, i32::MIN, (1 << 20) + 1] {
        let mut far = news.clone();
        far[12..16].copy_from_slice(&place.to_le_bytes());
        assert!(water.take(&field, &far).is_err(), "{place}");
    }
}

#[test]
fn replicated_lake_replaces_local_inflow() {
    let (mut field, order) = basin_and_pit();
    let mut water = live(&field, &order);
    let mut remote = live(&field, &order);
    let (min, max) = (Vec3::new(-7.0, -4.0, -5.0), Vec3::new(3.0, 2.0, 5.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 2.0);
    while let Some(news) = water.news(8192) {
        remote.take(&field, &news).unwrap();
    }
    remote.step(&field, TICK);
    assert!(!remote.running().is_empty());
    for _ in 0..60 {
        run(&field, &mut *water, 2.0);
        if water.running().is_empty() {
            break;
        }
    }
    assert!(water.running().is_empty(), "it never joined");
    while let Some(news) = water.news(8192) {
        remote.take(&field, &news).unwrap();
    }
    assert!(remote.running().is_empty());
    assert!(at(&*remote, -1.0, 0.0).is_some());
}

#[test]
fn water_update_removes_dried_regions() {
    let mut field = land(120, |x, z| {
        if x.abs().max(z.abs()) < 16.0 {
            3.0
        } else if x.abs().max(z.abs()) < 19.0 {
            8.0
        } else {
            0.0
        }
    });
    let order = WaterOrder::Lake {
        seed: Vec3::new(0.0, 6.0, 0.0),
        reach: 60.0,
    };
    let mut water = live(&field, &order);
    let mut remote = live(&field, &order);
    let (min, max) = (Vec3::new(14.0, 2.5, -14.0), Vec3::new(21.0, 9.0, 14.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 25.0);
    while let Some(news) = water.news(8192) {
        remote.take(&field, &news).unwrap();
    }
    remote.step(&field, TICK);
    let wet = |water: &dyn LiveWater| water.running().blocks.len();
    assert!(wet(&*remote) >= 32, "{} blocks", wet(&*remote));
    let plain = (
        Vec3::new(-120.0, -1.0, -120.0),
        Vec3::new(120.0, 2.0, 120.0),
    );
    for (min, max) in [(min, max), plain] {
        let shape = Shape::Block {
            position: (min + max) * 0.5,
            rotation: Quat::IDENTITY,
            size: max - min,
        };
        fill(&mut field, &shape, Some(TerrainMaterial::ROCK));
        water.disturb(&field, &[(min - 1.0, max + 1.0)], None);
    }
    run(&field, &mut *water, 10.0);
    let left = wet(&*water);
    assert!(left < 8, "{left} blocks never dried");
    while let Some(news) = water.news(8192) {
        remote.take(&field, &news).unwrap();
    }
    remote.step(&field, TICK);
    assert!(wet(&*remote) <= left + 2, "{} of {left}", wet(&*remote));
}

#[test]
fn bank_excavation_diverts_river() {
    let (mut field, order) = channel(0.01, 2.0);
    let WaterOrder::River { points, .. } = &order else {
        unreachable!()
    };
    let (middle, wide) = (points[points.len() / 2].position, points[0].half_width);
    let mut water = live(&field, &order);
    let before = Arc::clone(&water.running());
    let (min, max) = (
        Vec3::new(middle.x - 4.0, middle.y - 2.0, middle.z + wide - 2.0),
        Vec3::new(middle.x + 4.0, middle.y + 8.0, middle.z + wide + 30.0),
    );
    let beside = middle + Vec3::Z * (wide + 24.0);
    assert!(before.at(beside.x, beside.z).is_none());
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 30.0);
    let after = water.running();
    assert!(
        after.at(beside.x, beside.z).is_some(),
        "it runs into the cut"
    );
    let source = points[0].position;
    let height = |water: &WaterSurface| water.at(source.x + 4.0, source.z).unwrap().surface;
    assert!((height(&after) - height(&before)).abs() < 0.05);
}

#[test]
fn overflow_respects_new_ground_height() {
    let mut field = TerrainField::new();
    let mut build = |min: Vec3, max: Vec3, material| {
        let block = Shape::Block {
            position: (min + max) * 0.5,
            rotation: Quat::IDENTITY,
            size: max - min,
        };
        fill(&mut field, &block, material);
    };
    let rock = Some(asterune_core_types::terrain::TerrainMaterial::ROCK);
    build(
        Vec3::new(-60.0, -8.0, -60.0),
        Vec3::new(60.0, 0.0, 60.0),
        rock,
    );
    build(
        Vec3::new(-40.0, 0.0, -20.0),
        Vec3::new(0.0, 8.0, 20.0),
        rock,
    );
    build(
        Vec3::new(-30.0, 2.0, -10.0),
        Vec3::new(-10.0, 9.0, 10.0),
        None,
    );
    let order = WaterOrder::Lake {
        seed: Vec3::new(-20.0, 6.3, 0.0),
        reach: 60.0,
    };
    let mut water = live(&field, &order);
    let (min, max) = (Vec3::new(-14.0, 3.0, -4.0), Vec3::new(2.0, 9.0, 4.0));
    dig(&mut field, &mut *water, min, max);
    run(&field, &mut *water, 6.0);
    for x in [3.0, 6.0, 9.0] {
        let bed = at(&*water, x, 0.0).expect("it got there").bed;
        assert!(bed.abs() < 0.05, "{bed} at {x}");
    }
}
