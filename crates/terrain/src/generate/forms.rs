use asterune_core_types::terrain::features::Landform;
use asterune_core_types::terrain::heightmap::Heightmap;
use glam::{IVec2, Vec2};

use super::erosion::{self, Ages, Rain};
use super::grid::Grid;
use super::landform::smooth;
use crate::noise::Noise;

const SIDE: i32 = 257;
const CELL: f32 = 2.0;
const HALF: f32 = (SIDE - 1) as f32 * CELL * 0.5;

struct Weather {
    rivers: f32,
    drops: f32,
    steepest: f32,
}

pub fn landform_picture(form: Landform, seed: u32) -> Heightmap {
    let noise = Noise::new(seed ^ 0x51a3);
    let warped = |at: Vec2, by: f32, across: f32| {
        at + Vec2::new(
            noise.layer(1).fbm2(at / across, 3),
            noise.layer(2).fbm2(at / across, 3),
        ) * by
    };
    let (weather, tall): (_, Box<dyn Fn(Vec2) -> f32 + Sync>) = match form {
        Landform::Hill => (
            Weather {
                rivers: 0.12,
                drops: 0.25,
                steepest: 0.9,
            },
            Box::new(|at| {
                let out = warped(at, 80.0, 190.0).length() / HALF;
                let round = 1.0 - smooth(out / 0.97);
                80.0 * round * (0.85 + 0.25 * noise.layer(3).fbm2(at / 110.0, 4))
            }),
        ),
        Landform::Mountain => (
            Weather {
                rivers: 0.85,
                drops: 0.8,
                steepest: 1.5,
            },
            Box::new(|at| {
                let out = warped(at, 120.0, 230.0).length() / HALF;
                let up = (1.0 - out / 0.98).max(0.0);
                let crests = noise.layer(4).ridged2(at / 260.0, 5);
                270.0 * up.powf(0.95) * (0.2 + 0.85 * crests + 0.2 * up)
            }),
        ),
        Landform::Ridge => (
            Weather {
                rivers: 0.8,
                drops: 0.8,
                steepest: 1.4,
            },
            Box::new(|at| {
                let at = warped(at, 54.0, 160.0);
                let across = (1.0 - at.y.abs() / (HALF * 0.86)).max(0.0);
                let along = 1.0 - smooth((at.x.abs() / HALF - 0.45) / 0.5);
                let crests = noise.layer(5).ridged2(at / 170.0, 4);
                210.0 * across.powf(1.2) * along * (0.55 + 0.45 * crests + 0.2 * across)
            }),
        ),
        Landform::Mesa => (
            Weather {
                rivers: 0.0,
                drops: 0.35,
                steepest: 2.6,
            },
            Box::new(|at| {
                let out = warped(at, 96.0, 210.0).length() / HALF
                    + 0.1 * noise.layer(9).ridged2(at / 120.0, 3);
                let cliff = 1.0 - smooth((out - 0.54) / 0.06);
                let bench = 1.0 - smooth((out - 0.62) / 0.05);
                let scree = 1.0 - smooth((out - 0.56) / 0.38);
                let top = 1.0 + 0.09 * noise.layer(6).fbm2(at / 110.0, 4);
                130.0 * (0.46 * cliff + 0.18 * bench + 0.36 * scree) * top
            }),
        ),
        Landform::Crater => (
            Weather {
                rivers: 0.0,
                drops: 0.3,
                steepest: 1.3,
            },
            Box::new(|at| {
                let out = warped(at, 44.0, 150.0).length() / HALF;
                let rim = 0.62;
                let rough = 1.0 + 0.3 * noise.layer(7).fbm2(at / 60.0, 4);
                if out < rim {
                    let up = (out / rim).powi(2);
                    100.0 * (up * up * (3.0 - 2.0 * up) - 0.7) * (0.93 + 0.07 * rough)
                } else {
                    30.0 * (1.0 - smooth((out - rim) / 0.34)) * rough
                }
            }),
        ),
    };
    let mut heights = Grid::new(Vec2::splat(-HALF), CELL, IVec2::splat(SIDE), tall);
    let sea = -1e4;
    if weather.rivers > 0.0 {
        let aim = heights.values.clone();
        let count = aim.len();
        erosion::cut(
            &mut heights,
            &Ages {
                aim: &aim,
                soft: &vec![weather.rivers; count],
                steepest: &vec![weather.steepest; count],
                sea,
            },
            &mut |_| true,
        );
    }
    let count = heights.values.len();
    let soft = heights.alike(vec![0.8; count]);
    let rain = Rain {
        noise: noise.layer(8),
        soft: &soft,
        sea,
        drops: weather.drops,
    };
    erosion::wash(&mut heights, &rain, &mut |_| true);
    let steepest = heights.alike(vec![weather.steepest; count]);
    erosion::settle(&mut heights, &steepest, 6);

    let faded = heights.each(|at, index| {
        let out = heights
            .place(at)
            .abs()
            .max_element()
            .max(heights.place(at).length())
            / HALF;
        heights.values[index] * (1.0 - smooth((out - 0.8) / 0.19))
    });
    let (low, high) = faded.iter().fold((0.0f32, 0.0f32), |(low, high), at| {
        (low.min(*at), high.max(*at))
    });
    let whole = (high - low).max(1e-3);
    Heightmap {
        width: SIDE as u32,
        depth: SIDE as u32,
        heights: faded.into_iter().map(|height| height / whole).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Landform; 5] = [
        Landform::Hill,
        Landform::Mountain,
        Landform::Ridge,
        Landform::Mesa,
        Landform::Crater,
    ];

    fn at(map: &Heightmap, x: f32, z: f32) -> f32 {
        let place = |v: f32| ((v * 0.5 + 0.5) * (SIDE - 1) as f32).round() as usize;
        map.heights[place(z) * SIDE as usize + place(x)]
    }

    #[test]
    fn landforms_span_height_and_end_level_with_ground() {
        for form in ALL {
            let map = landform_picture(form, 3);
            let (low, high) = map
                .heights
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
            assert!((high - low - 1.0).abs() < 1e-3, "{form:?}: {low} to {high}");
            for step in 0..=20 {
                let v = step as f32 / 10.0 - 1.0;
                for edge in [
                    at(&map, v, -1.0),
                    at(&map, v, 1.0),
                    at(&map, -1.0, v),
                    at(&map, 1.0, v),
                ] {
                    assert!(edge.abs() < 1e-4, "{form:?} ends at {edge}");
                }
            }
        }
    }

    #[test]
    fn landforms_match_expected_profiles() {
        let round = |map: &Heightmap, out: f32| {
            (0..32)
                .map(|step| {
                    let turn = step as f32 / 32.0 * std::f32::consts::TAU;
                    at(map, turn.cos() * out, turn.sin() * out)
                })
                .sum::<f32>()
                / 32.0
        };
        for seed in 0..3 {
            let crater = landform_picture(Landform::Crater, seed);
            assert!(round(&crater, 0.05) < -0.5 && round(&crater, 0.62) > 0.1);
            let mesa = landform_picture(Landform::Mesa, seed);
            assert!(round(&mesa, 0.3) > 0.85 && round(&mesa, 0.7) < 0.4);
            let ridge = landform_picture(Landform::Ridge, seed);
            let along = [-0.4, -0.2, 0.0, 0.2, 0.4].map(|x| {
                (-10..=10)
                    .map(|z| at(&ridge, x, z as f32 * 0.05))
                    .fold(0.0, f32::max)
            });
            assert!(along.iter().all(|crest| *crest > 0.4), "{along:?}");
            assert!(at(&ridge, 0.0, 0.85) < 0.2 && at(&ridge, 0.0, -0.85) < 0.2);
            for form in [Landform::Hill, Landform::Mountain] {
                let map = landform_picture(form, seed);
                assert!(round(&map, 0.1) > 1.5 * round(&map, 0.5), "{form:?}");
            }
        }
    }
}
