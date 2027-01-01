mod cover;
mod drainage;
mod erosion;
mod forms;
mod grid;
mod landform;
mod trace;

use glam::{IVec2, Vec2, Vec3};

use self::cover::{Place, bedrock, cover};
use self::drainage::Drainage;
use self::grid::Grid;
use self::landform::{Landforms, TUNING, smooth};
use crate::edit::{Here, Idle, Left, Reshape, Touch, reshape};
use asterune_core_types::terrain::edit::Edited;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{GroundTraits, HeightSample};

pub use self::forms::landform_picture;
pub use self::trace::{lake_at, open_hollow, shore, spills, trace};
pub use asterune_core_types::terrain::generate::{Biome, GenerateOptions};
pub use asterune_core_types::terrain::water::{TraceOptions, Traced, TracedLake, TracedRiver};

const FINE_CELLS: f32 = 2400.0 * 2400.0;
const COARSE_SIDE: f32 = 560.0;
const RIM: f32 = 3.0;

pub fn generate(field: &mut TerrainField, options: &GenerateOptions) -> Edited {
    generate_with(field, options, &mut |_| true)
}

pub fn generate_with(
    field: &mut TerrainField,
    options: &GenerateOptions,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Edited {
    const PART: i32 = 512;
    const SHAPED: f32 = 0.8;
    let low = options.min.min(options.max);
    let high = options.min.max(options.max);
    let mut edited = Edited::default();
    if !low.is_finite() || !high.is_finite() {
        return edited;
    }
    let min = Vec2::new(low.x, low.z).ceil().as_ivec2();
    let max = Vec2::new(high.x, high.z).floor().as_ivec2();
    if min.cmpgt(max).any() {
        return edited;
    }
    let land = Landforms::new(options);
    let Some(made) = Made::new(&land, options, (min, max), &mut |part| {
        progress(part * SHAPED)
    }) else {
        return edited;
    };
    let mut parts = Vec::new();
    for z in (min.y..=max.y).step_by(PART as usize) {
        for x in (min.x..=max.x).step_by(PART as usize) {
            let from = IVec2::new(x, z);
            parts.push((from, (from + PART - 1).min(max)));
        }
    }
    let count = parts.len() as f32;
    for (done, (from, to)) in parts.into_iter().enumerate() {
        if !progress(SHAPED + (1.0 - SHAPED) * done as f32 / count) {
            break;
        }
        edited.join(crate::landscape::lay(field, from, to, |column| {
            made.sample(&land, options, column)
        }));
        if options.caves {
            edited.join(hollow(field, &land, from, to, low.y + 1.0));
        }
    }
    edited
}

struct Made {
    heights: Grid,
    sediment: Option<Grid>,
    flow: Option<Grid>,
}

impl Made {
    fn new(
        land: &Landforms<'_>,
        options: &GenerateOptions,
        (min, max): (IVec2, IVec2),
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Option<Self> {
        let erosion = options.erosion.clamp(0.0, 1.0);
        let wide = (max - min + 1).as_vec2();
        if erosion <= 0.0 {
            let heights = Grid::new((min - 2).as_vec2(), 1.0, max - min + 5, |at| {
                land.terraced(at, land.height(at)) + land.roughness(at, land.nature(at).rough)
            });
            return Some(Self {
                heights,
                sediment: None,
                flow: None,
            });
        }
        let margin = (wide.max_element() * 0.12).clamp(24.0, 320.0);
        let corner = min.as_vec2() - margin;
        let wide = wide + 2.0 * margin;
        let sea = land.sea * TUNING;
        let over = |cell: f32| (corner, cell, (wide / cell).ceil().as_ivec2() + 1);

        let (at, cell, size) = over((wide.max_element() / COARSE_SIDE).max(1.5));
        let mut aim = Grid::new(at, cell, size, |at| land.height(at));
        aim.values = drainage::filled(&aim, sea, 1e-3);
        let natures = aim.each(|at, _| land.nature(aim.place(at)));
        let soft: Vec<f32> = natures.iter().map(|nature| nature.soft * erosion).collect();
        let steepest: Vec<f32> = natures.iter().map(|nature| nature.steepest).collect();
        let mut valleys = aim.clone();
        let ages = erosion::Ages {
            aim: &aim.values,
            soft: &soft,
            steepest: &steepest,
            sea,
        };
        if !erosion::cut(&mut valleys, &ages, &mut |part| progress(part * 0.55)) {
            return None;
        }

        let cell = (wide.x * wide.y / FINE_CELLS).sqrt().max(1.0);
        let (at, cell, size) = over(if cell > 1.0 { cell.ceil() } else { 1.0 });
        let at = if cell == 1.0 { at.floor() } else { at };
        let soft = valleys.alike(soft);
        let steepest = valleys.alike(steepest);
        let mut heights = Grid::new(at, cell, size, |at| {
            let rough = land.nature(at).rough;
            land.terraced(at, valleys.smooth(at)) + land.roughness(at, rough)
        });
        let soft = Grid::new(at, cell, size, |at| 0.15 * erosion + 0.85 * soft.linear(at));
        let steepest = Grid::new(at, cell, size, |at| {
            let steep = steepest.linear(at);
            if steep > 1.8 { steep * 2.0 } else { steep }
        });
        let rain = erosion::Rain {
            noise: land.noise.layer(70),
            soft: &soft,
            sea,
            drops: 0.9 * erosion,
        };
        let laid = erosion::wash(&mut heights, &rain, &mut |part| {
            progress(0.55 + part * 0.35)
        })?;
        erosion::settle(&mut heights, &steepest, 12);
        let sediment = laid.iter().map(|laid| 1.0 - (-laid * 1.6).exp()).collect();
        let sediment = heights.alike(sediment);

        if !progress(0.93) {
            return None;
        }
        let (at, cell, size) = over(heights.cell.max(2.0));
        let mut wet = Grid::new(at, cell, size, |at| heights.linear(at));
        wet.values = drainage::filled(&wet, sea, 1e-3);
        let drainage = Drainage::of(&wet, sea, Some(0));
        let flow = drainage
            .area
            .iter()
            .map(|area| ((area.log10() - 2.6) / 2.9).clamp(0.0, 1.0))
            .collect();
        Some(Self {
            flow: Some(wet.alike(flow)),
            heights,
            sediment: Some(sediment),
        })
    }

    fn height(&self, metres: Vec2) -> f32 {
        if self.heights.cell == 1.0 {
            self.heights.linear(metres)
        } else {
            self.heights.smooth(metres)
        }
    }

    fn sample(
        &self,
        land: &Landforms<'_>,
        options: &GenerateOptions,
        column: IVec2,
    ) -> HeightSample {
        let metres = column.as_vec2();
        let height = self.height(metres);
        let beside = |x: f32, y: f32| self.height(metres + Vec2::new(x, y));
        let (west, east) = (beside(-1.0, 0.0), beside(1.0, 0.0));
        let (north, south) = (beside(0.0, -1.0), beside(0.0, 1.0));
        let round = beside(-4.0, 0.0) + beside(4.0, 0.0) + beside(0.0, -4.0) + beside(0.0, 4.0);
        let of = |grid: &Option<Grid>| grid.as_ref().map_or(0.0, |grid| grid.linear(metres));
        let place = Place {
            metres,
            height,
            slope: Vec2::new(east - west, south - north).length() * 0.5,
            hollow: round * 0.25 - height,
            flow: of(&self.flow),
            sediment: of(&self.sediment),
        };
        let (surface, mut under) = cover(land, &place);
        let (low, high) = (options.min.min(options.max), options.min.max(options.max));
        let inwards = (metres - Vec2::new(low.x, low.z)).min(Vec2::new(high.x, high.z) - metres);
        if inwards.min_element() < RIM {
            under = bedrock(under);
        }
        let trait_ = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let floor = options.min.y.min(options.max.y) + 1.0;
        let ceiling = options.min.y.max(options.max.y) - 1.0;
        HeightSample {
            height: soft_clamp(shored(height, land.sea * TUNING), floor, ceiling),
            surface: surface.index(),
            under: under.index(),
            traits: GroundTraits {
                flow: trait_(place.flow),
                sediment: trait_(place.sediment),
            },
        }
    }
}

fn shored(height: f32, sea: f32) -> f32 {
    const REACH: f32 = 1.6;
    let over = (height - sea) / REACH;
    if over.abs() >= 1.0 {
        return height;
    }
    let flat = over * over.abs();
    sea + REACH * (over + (flat - over) * 0.6 * (1.0 - smooth(over.abs())))
}

fn hollow(
    field: &mut TerrainField,
    land: &Landforms<'_>,
    from: IVec2,
    to: IVec2,
    floor: f32,
) -> Edited {
    let noise = land.noise.layer(60);
    let (below, above) = (from.as_vec2(), to.as_vec2());
    let spans = crate::surface::surface_spans(field, below, above);
    let Some(top) = spans.last().map(|span| span.1) else {
        return Edited::default();
    };
    reshape(
        field,
        &Reshape {
            min: Vec3::new(below.x, floor, below.y),
            max: Vec3::new(above.x, top, above.y),
            level: 2,
            margin: 0.0,
            touches: &|_, _| Touch::Some,
            solid: None,
            idle: Idle {
                ground: Left::None,
                air: Left::All,
            },
            distance: |here: &Here| {
                if here.distance > -2.5 {
                    return here.distance;
                }
                let p = here.point;
                let a = noise.perlin3(p / 16.0);
                let b = noise.layer(1).perlin3(p / 16.0 + Vec3::splat(19.3));
                let hall = noise.layer(2).perlin3(p / 27.5);
                let tunnel = (0.09 - (a * a + b * b).sqrt()) * 11.0;
                let open = tunnel.max((hall - 0.48) * 18.0);
                here.distance.max(open.min(-here.distance - 2.5))
            },
            material: |here: &Here, _| here.laid,
        },
    )
}

fn soft_clamp(value: f32, low: f32, high: f32) -> f32 {
    if high <= low {
        return low;
    }
    let knee = ((high - low) * 0.2).max(1.0);
    let top = high - knee;
    if value > top {
        top + knee * (1.0 - (-(value - top) / knee).exp())
    } else {
        value.max(low)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::distance_at;
    use crate::query::surface_height;
    use asterune_core_types::terrain::TerrainMaterial;

    fn small(biomes: Vec<Biome>) -> GenerateOptions {
        GenerateOptions {
            min: Vec3::new(-32.0, -8.0, -32.0),
            max: Vec3::new(32.0, 24.0, 32.0),
            seed: 42,
            biomes,
            biome_size: 44.8,
            ..GenerateOptions::default()
        }
    }

    fn samples(field: &TerrainField) -> Vec<HeightSample> {
        (-32..=32)
            .flat_map(|z: i32| (-32..=32).map(move |x: i32| (x, z)))
            .map(|(x, z)| {
                let tile = field
                    .height_tile(x.div_euclid(64), z.div_euclid(64))
                    .unwrap();
                tile.get((z.rem_euclid(64) * 64 + x.rem_euclid(64)) as usize)
            })
            .collect()
    }

    #[test]
    fn seeded_generation_is_deterministic_and_bounded() {
        let options = small(vec![Biome::Mountains, Biome::Plains, Biome::Water]);
        let made = |seed| {
            let mut field = TerrainField::new();
            generate(
                &mut field,
                &GenerateOptions {
                    seed,
                    ..options.clone()
                },
            );
            field
        };
        let field = made(42);
        assert_eq!(field, made(42));
        assert_ne!(field, made(43));
        let (min, max) = field.bounds().unwrap();
        assert!(min.y >= -8.0 && max.y <= 24.0, "{min} {max}");
        assert!(surface_height(&field, 31.0, 31.0, 50.0, -50.0).is_some());
        assert!(surface_height(&field, 34.0, 0.0, 50.0, -50.0).is_none());
    }

    #[test]
    fn sides_of_box_are_rock() {
        let mut field = TerrainField::new();
        generate(&mut field, &small(vec![Biome::Plains]));
        let samples = samples(&field);
        let under = |x: i32, z: i32| samples[((z + 32) * 65 + x + 32) as usize].under;
        for at in [(-32, 0), (32, 5), (7, -32), (-9, 32)] {
            assert_eq!(under(at.0, at.1), TerrainMaterial::ROCK.index(), "{at:?}");
        }
        assert_eq!(under(0, 0), TerrainMaterial::GROUND.index());
    }

    #[test]
    fn biomes_assign_materials() {
        let share = |biome, material: TerrainMaterial| {
            let mut field = TerrainField::new();
            generate(&mut field, &small(vec![biome]));
            let samples = samples(&field);
            let wearing = samples
                .iter()
                .filter(|sample| sample.surface == material.index())
                .count();
            wearing as f32 / samples.len() as f32
        };
        assert!(share(Biome::Dunes, TerrainMaterial::SAND) > 0.5);
        assert!(share(Biome::Arctic, TerrainMaterial::SNOW) > 0.3);
        assert_eq!(share(Biome::Dunes, TerrainMaterial::SNOW), 0.0);
    }

    #[test]
    fn peaks_round_off_below_ceiling() {
        assert_eq!(soft_clamp(10.0, 0.0, 100.0), 10.0);
        assert!(soft_clamp(1e6, 0.0, 100.0) <= 100.0);
        assert!(soft_clamp(-1e6, 0.0, 100.0) >= 0.0);
        assert!(soft_clamp(95.0, 0.0, 100.0) < soft_clamp(120.0, 0.0, 100.0));
    }

    #[test]
    fn cave_generation_preserves_surface() {
        let options = GenerateOptions {
            min: Vec3::new(-64.0, -60.0, -64.0),
            max: Vec3::new(64.0, 60.0, 64.0),
            ..small(vec![Biome::Hills])
        };
        let mut solid = TerrainField::new();
        generate(&mut solid, &options);
        let mut hollow = TerrainField::new();
        generate(
            &mut hollow,
            &GenerateOptions {
                caves: true,
                ..options
            },
        );
        let mut open = 0;
        for index in 0..4000 {
            let at = Vec3::new(
                (index * 37 % 120) as f32 - 60.0,
                0.0,
                (index * 71 % 120) as f32 - 60.0,
            );
            let top = surface_height(&solid, at.x, at.z, 90.0, -90.0).unwrap();
            let kept = surface_height(&hollow, at.x, at.z, 90.0, -90.0).unwrap();
            assert!((top - kept).abs() < 0.01, "{top} {kept}");
            let depth = 6.0 + (index % 23) as f32;
            open += usize::from(distance_at(&hollow, at.with_y(top - depth)) > 0.0);
        }
        assert!((100..2000).contains(&open), "{open} of 4000 open");
    }
    #[test]
    fn eroded_terrain_supports_drainage() {
        let pooled = |erosion| {
            let options = GenerateOptions {
                min: Vec3::new(-160.0, -20.0, -160.0),
                max: Vec3::new(160.0, 160.0, 160.0),
                sea_level: 0.0,
                erosion,
                ..small(vec![Biome::Mountains])
            };
            let mut field = TerrainField::new();
            generate(&mut field, &options);
            let size = IVec2::splat(301);
            let heights = crate::landscape::heights(&field, IVec2::splat(-150), size);
            let grid = Grid {
                corner: Vec2::ZERO,
                cell: 1.0,
                size,
                values: heights,
            };
            let brims = drainage::filled(&grid, -1e3, 0.0);
            let deep = brims.iter().zip(&grid.values);
            deep.map(|(brim, height)| brim - height).sum::<f32>()
        };
        let (raw, worn) = (pooled(0.0), pooled(0.8));
        assert!(worn < raw * 0.4, "{worn} of {raw}");
    }
}
