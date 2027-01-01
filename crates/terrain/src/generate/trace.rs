use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{TraceOptions, Traced, TracedLake, TracedRiver};
use glam::{IVec2, Vec2, Vec3};

use super::drainage::{Drainage, ROUND, filled};
use super::grid::Grid;
use crate::compose::{Columns, PER_METRE};
use crate::query::overview;

const CELLS: f32 = 1024.0 * 1024.0;
const NONE: u32 = u32::MAX;
const NOWHERE: f32 = -1e6;

pub fn trace(field: &TerrainField, min: IVec2, max: IVec2, options: &TraceOptions) -> Traced {
    let wide = (max - min).as_vec2();
    if min.cmpge(max).any() {
        return Traced::default();
    }
    let cell = (wide.x * wide.y / CELLS).sqrt().max(2.0).ceil();
    let size = (wide / cell).floor().as_ivec2() + 1;
    let stride = PER_METRE * cell as i32;
    let from = min * PER_METRE;
    let columns = Columns::new(field, from.x, from.y, (size.x, size.y), stride);
    let heights = columns.height.into_iter();
    let raw = Grid {
        corner: min.as_vec2(),
        cell,
        size,
        values: heights
            .map(|height| if height.is_nan() { NOWHERE } else { height })
            .collect(),
    };
    let sea = options.sea.max(NOWHERE);
    let brims = raw.alike(filled(&raw, sea, 1e-3));
    let (lakes, held) = lakes(&raw, &brims, 0.8, 80.0);
    let drainage = Drainage::of(&brims, sea, Some(0));

    let mut above = vec![NONE; brims.values.len()];
    for (index, into) in drainage.into.iter().enumerate() {
        let most = &mut above[*into as usize];
        if *into as usize != index
            && (*most == NONE || drainage.area[index] > drainage.area[*most as usize])
        {
            *most = index as u32;
        }
    }
    let mut mouths: Vec<usize> = (0..brims.values.len())
        .filter(|index| {
            drainage.into[*index] as usize == *index && drainage.area[*index] >= options.least_land
        })
        .collect();
    mouths.sort_by(|a, b| drainage.area[*b].total_cmp(&drainage.area[*a]));

    let mut rivers = Vec::new();
    for mouth in mouths {
        if rivers.len() >= options.most {
            break;
        }
        let mut stem = vec![mouth];
        let mut at = above[mouth];
        while at != NONE && drainage.area[at as usize] >= options.least_land {
            stem.push(at as usize);
            at = above[at as usize];
        }
        stem.reverse();
        while stem.last().is_some_and(|last| raw.values[*last] <= NOWHERE) {
            stem.pop();
        }
        let mut from = 0usize;
        for at in 0..=stem.len() {
            if at < stem.len() && held[stem[at]] == NONE {
                continue;
            }
            let reach = from.saturating_sub(1)..(at + 1).min(stem.len());
            if at - from >= 3
                && let Some(river) = river(&brims, &drainage, &stem[reach])
            {
                rivers.push(river);
            }
            from = at + 1;
        }
    }
    rivers.truncate(options.most);
    Traced { rivers, lakes }
}

pub fn lake_at(field: &TerrainField, at: Vec3) -> Option<TracedLake> {
    const CELL: f32 = 2.0;
    const REACH: i32 = 128;
    let middle = (Vec2::new(at.x, at.z) / CELL).round();
    let side = REACH * 2 + 1;
    let corner = (middle - REACH as f32) * CELL;
    let seen = overview(field, corner, CELL, side as usize, side as usize);
    let raw = Grid {
        corner,
        cell: CELL,
        size: IVec2::splat(side),
        values: seen
            .into_iter()
            .map(|seen| seen.map_or(NOWHERE, |(height, _)| height))
            .collect(),
    };
    let brims = raw.alike(filled(&raw, NOWHERE, 1e-4));
    let (lakes, held) = lakes(&raw, &brims, 0.3, 8.0);
    let lake = held[raw.index(IVec2::splat(REACH))];
    lakes.get(lake as usize).copied()
}

pub fn open_hollow(field: &TerrainField, at: Vec3) -> bool {
    const CELL: f32 = 2.0;
    const REACH: i32 = 24;
    const RISE: f32 = 0.6;
    let side = REACH * 2 + 1;
    let corner = (Vec2::new(at.x, at.z) / CELL).round() - REACH as f32;
    let ground = overview(field, corner * CELL, CELL, side as usize, side as usize);
    let height = |step: IVec2| {
        let at = step + REACH;
        ground[(at.y * side + at.x) as usize].map_or(NOWHERE, |(height, _)| height)
    };
    let here = height(IVec2::ZERO);
    let closed = ROUND
        .iter()
        .filter(|way| (1..=REACH).any(|far| height(**way * far) > here + RISE))
        .count();
    here > NOWHERE && (5..ROUND.len()).contains(&closed)
}

pub fn shore(field: &TerrainField, lake: &TracedLake) -> Vec<Vec3> {
    const SIDES: usize = 64;
    const CELLS: f32 = 48.0;
    let cell = (lake.reach / CELLS).max(0.5);
    let half = (lake.reach / cell).ceil() as i32 + 1;
    let side = half * 2 + 1;
    let middle = Vec2::new(lake.surface.x, lake.surface.z);
    let corner = middle - half as f32 * cell;
    let ground = overview(field, corner, cell, side as usize, side as usize);
    let dry = |at: Vec2| {
        let at = ((at - corner) / cell).round().as_ivec2();
        ground[(at.y * side + at.x) as usize].is_some_and(|(height, _)| height > lake.surface.y)
    };
    (0..=SIDES)
        .map(|step| {
            let part = (step % SIDES) as f32 / SIDES as f32;
            let way = Vec2::from_angle(part * std::f32::consts::TAU);
            let far = (1..half)
                .map(|far| far as f32 * cell)
                .find(|far| dry(middle + way * *far))
                .unwrap_or(lake.reach);
            let at = middle + way * far;
            Vec3::new(at.x, lake.surface.y, at.y)
        })
        .collect()
}

pub fn spills(field: &TerrainField, at: Vec3, reach: f32) -> bool {
    let cell = (reach / 96.0).max(1.0);
    let half = (reach / cell).ceil() as i32 + 1;
    let side = half * 2 + 1;
    let middle = Vec2::new(at.x, at.z);
    let corner = middle - half as f32 * cell;
    let ground = overview(field, corner, cell, side as usize, side as usize);
    let index = |at: IVec2| (at.y * side + at.x) as usize;
    let wet = |cell: IVec2| ground[index(cell)].is_none_or(|(height, _)| height < at.y);
    let start = IVec2::splat(half);
    if !wet(start) {
        return false;
    }
    let mut seen = vec![false; ground.len()];
    seen[index(start)] = true;
    let mut next = vec![start];
    while let Some(here) = next.pop() {
        if (here - half).as_vec2().length() * cell > reach {
            return true;
        }
        for beside in ROUND.map(|step| here + step) {
            if wet(beside) && !std::mem::replace(&mut seen[index(beside)], true) {
                next.push(beside);
            }
        }
    }
    false
}

fn lakes(raw: &Grid, brims: &Grid, deepest: f32, widest: f32) -> (Vec<TracedLake>, Vec<u32>) {
    const SHALLOW: f32 = 0.2;
    let deep = |index: usize| brims.values[index] - raw.values[index];
    let mut held = vec![NONE; raw.values.len()];
    let mut seen = vec![false; raw.values.len()];
    let mut found = Vec::new();
    for start in 0..raw.values.len() {
        if seen[start] || deep(start) < SHALLOW {
            continue;
        }
        seen[start] = true;
        let mut cells = vec![start];
        let mut at = 0;
        while at < cells.len() {
            let here = raw.at(cells[at]);
            at += 1;
            for beside in ROUND.map(|step| here + step) {
                if !raw.holds(beside) {
                    continue;
                }
                let beside = raw.index(beside);
                if !seen[beside] && deep(beside) >= SHALLOW {
                    seen[beside] = true;
                    cells.push(beside);
                }
            }
        }
        let area = cells.len() as f32 * raw.cell * raw.cell;
        let bottom = cells
            .iter()
            .copied()
            .max_by(|a, b| deep(*a).total_cmp(&deep(*b)))
            .unwrap_or(start);
        if deep(bottom) < deepest || area < widest {
            continue;
        }
        let level = cells
            .iter()
            .map(|cell| brims.values[*cell])
            .fold(f32::INFINITY, f32::min);
        found.push((area, level, bottom, cells));
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let lakes = found
        .iter()
        .enumerate()
        .map(|(lake, (area, level, bottom, cells))| {
            let at = raw.place(raw.at(*bottom));
            let mut reach = 0.0f32;
            for cell in cells {
                held[*cell] = lake as u32;
                reach = reach.max(raw.place(raw.at(*cell)).distance(at));
            }
            TracedLake {
                surface: Vec3::new(at.x, level - 0.1, at.y),
                depth: deep(*bottom) - 0.1,
                area: *area,
                reach: reach + raw.cell,
            }
        });
    (lakes.collect(), held)
}

fn over_ground(brims: &Grid, point: Vec2) -> f32 {
    let at = (point - brims.corner) / brims.cell;
    let low = at.floor();
    let t = at - low;
    let (mut sum, mut weight) = (0.0, 0.0);
    for (step, share) in [
        (IVec2::ZERO, (1.0 - t.x) * (1.0 - t.y)),
        (IVec2::X, t.x * (1.0 - t.y)),
        (IVec2::Y, (1.0 - t.x) * t.y),
        (IVec2::ONE, t.x * t.y),
    ] {
        let height = brims.get(low.as_ivec2() + step);
        if height > NOWHERE * 0.5 {
            sum += height * share;
            weight += share;
        }
    }
    if weight > 0.0 {
        sum / weight
    } else {
        f32::INFINITY
    }
}

fn river(brims: &Grid, drainage: &Drainage, stem: &[usize]) -> Option<TracedRiver> {
    const WIDTH: f32 = 12.0;
    const SUNK: f32 = 0.2;
    const MOST: usize = 56;
    let mut course: Vec<(Vec2, f32)> = stem
        .iter()
        .map(|index| {
            let square_km = drainage.area[*index] * 1e-6;
            (brims.place(brims.at(*index)), WIDTH * square_km.powf(0.4))
        })
        .collect();
    for _ in 0..8 {
        let last = course.clone();
        for (at, near) in last.windows(3).enumerate() {
            let [(a, u), (b, v), (c, w)] = [near[0], near[1], near[2]];
            course[at + 1] = ((a + b * 2.0 + c) * 0.25, (u + v * 2.0 + w) * 0.25);
        }
    }
    let length: f32 = course
        .windows(2)
        .map(|pair| pair[0].0.distance(pair[1].0))
        .sum();
    let widest = course.iter().map(|(_, width)| *width).fold(0.0, f32::max);
    if length < widest * 3.0 {
        return None;
    }
    let count = ((length / (widest * 2.0).max(8.0)).ceil() as usize).clamp(2, MOST - 1);
    let spacing = length / count as f32;
    let mut made = TracedRiver {
        points: Vec::with_capacity(count + 1),
        widths: Vec::with_capacity(count + 1),
    };
    let (mut far, mut lowest) = (0.0, f32::INFINITY);
    let mut keep = |(at, width): (Vec2, f32)| {
        lowest = lowest.min(over_ground(brims, at) - SUNK);
        made.points.push(Vec3::new(at.x, lowest, at.y));
        made.widths.push(width);
    };
    keep(course[0]);
    let mut next = spacing;
    for pair in course.windows(2) {
        let step = pair[0].0.distance(pair[1].0);
        while next <= far + step && next < length - spacing * 0.5 {
            let t = (next - far) / step.max(1e-6);
            let (a, b) = (pair[0], pair[1]);
            keep((a.0.lerp(b.0, t), a.1 + (b.1 - a.1) * t));
            next += spacing;
        }
        far += step;
    }
    keep(*course.last()?);
    Some(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_core_types::terrain::TerrainMaterial;
    use glam::Vec3Swizzles;

    fn land(height: impl Fn(Vec2) -> f32) -> TerrainField {
        let mut field = TerrainField::new();
        let size = IVec2::splat(401);
        let heights: Vec<f32> = (0..size.x * size.y)
            .map(|index| {
                height(Vec2::new((index % size.x) as f32, (index / size.x) as f32) - 200.0)
            })
            .collect();
        let corner = IVec2::splat(-200);
        crate::landscape::lay_heights(&mut field, corner, size, &heights, TerrainMaterial::GRASS);
        field
    }

    fn traced(field: &TerrainField, sea: f32) -> Traced {
        let options = TraceOptions {
            sea,
            ..TraceOptions::default()
        };
        trace(field, IVec2::splat(-200), IVec2::splat(200), &options)
    }

    fn valley(at: Vec2) -> f32 {
        let floor = 30.0 * (at.x / 60.0).sin();
        20.0 - at.x * 0.05 + (at.y - floor).abs() * 0.3
    }

    #[test]
    fn river_follows_valley_floor() {
        let river = &traced(&land(valley), -100.0).rivers[0];
        let (first, last) = (river.points[0], river.points[river.points.len() - 1]);
        assert!(first.x < -100.0 && last.x > 190.0, "{first} {last}");
        for point in &river.points {
            let floor = 30.0 * (point.x / 60.0).sin();
            assert!((point.z - floor).abs() < 5.0, "{point}");
        }
        assert!(river.points.is_sorted_by(|a, b| a.y >= b.y));
        assert!(river.widths[river.widths.len() - 1] > river.widths[0] * 1.3);
    }

    #[test]
    fn river_trace_stops_at_terrain_boundary() {
        let field = land(valley);
        let options = TraceOptions {
            sea: -100.0,
            ..TraceOptions::default()
        };
        let past = trace(&field, IVec2::splat(-260), IVec2::splat(260), &options);
        let river = &past.rivers[0];
        let last = river.points[river.points.len() - 1];
        assert!((185.0..=201.0).contains(&last.x), "{last}");
        assert!((last.y - 10.0).abs() < 1.5, "{last}");
    }

    #[test]
    fn terraced_slope_forms_open_basin() {
        let field = land(|at| {
            let cut = (0.0..20.0).contains(&at.x) && at.y.abs() < 12.0;
            if cut { 0.0 } else { at.x * 0.5 }
        });
        let into = Vec3::new(8.0, 0.0, 0.0);
        assert_eq!(lake_at(&field, into), None);
        assert!(open_hollow(&field, into));
        assert!(!open_hollow(&field, Vec3::new(80.0, 40.0, 0.0)));
    }

    #[test]
    fn river_ends_at_sea() {
        let last = |sea| {
            let river = traced(&land(valley), sea).rivers.remove(0);
            river.points[river.points.len() - 1]
        };
        let end = last(15.0);
        assert!((end.x - 100.0).abs() < 8.0, "{end}");
    }

    #[test]
    fn lake_level_matches_lowest_rim() {
        let field = land(|at| {
            let out = at.length();
            let brim = if at.x > 0.0 && at.y.abs() < 6.0 {
                8.0
            } else {
                10.0
            };
            if out < 40.0 { 4.0 } else { brim }
        });
        let lakes = traced(&field, -100.0).lakes;
        assert_eq!(lakes.len(), 1, "{lakes:?}");
        let lake = lakes[0];
        assert!((lake.surface.y - 7.9).abs() < 0.1, "{lake:?}");
        assert!(lake.surface.xz().length() < 40.0);
        let area = std::f32::consts::PI * 40.0 * 40.0;
        assert!((lake.area / area - 1.0).abs() < 0.1, "{lake:?}");
    }

    #[test]
    fn sloped_pit_fills_to_lower_edge() {
        use asterune_core_types::terrain::shapes::Shape;
        let mut field = land(|at| at.x * 0.1);
        let pit = Shape::Ball {
            center: Vec3::ZERO,
            radius: 12.0,
        };
        let _ = crate::edit::fill(&mut field, &pit, None);
        let lake = lake_at(&field, Vec3::new(3.0, -11.0, 2.0)).unwrap();
        assert!((lake.surface.y + 1.3).abs() < 0.3, "{lake:?}");
        assert!((lake.reach - 12.0).abs() < 4.0, "{lake:?}");
        assert_eq!(lake_at(&field, Vec3::new(60.0, 6.0, 0.0)), None);
        assert!(!spills(&field, lake.surface, 30.0));
        assert!(spills(&field, lake.surface + Vec3::Y, 30.0));
    }

    #[test]
    fn open_bottom_pit_requires_sea_to_hold_water() {
        let field = land(|at| {
            let out = at.length();
            if out < 40.0 { f32::NAN } else { 10.0 }
        });
        let options = TraceOptions::default();
        let traced = trace(&field, IVec2::splat(-200), IVec2::splat(200), &options);
        assert_eq!(traced.lakes, []);
    }

    #[test]
    fn river_resumes_beyond_lake() {
        let field = land(|at| {
            let out = at.distance(Vec2::new(0.0, 0.0));
            valley(at).min(if out < 30.0 { 8.0 } else { f32::MAX })
        });
        let traced = traced(&field, -100.0);
        assert_eq!(traced.lakes.len(), 1);
        let inside = |point: &&Vec3| point.xz().length() < 24.0;
        assert!(traced.rivers.len() >= 2);
        let points = traced.rivers.iter().flat_map(|river| &river.points);
        assert_eq!(points.filter(inside).count(), 0);
    }
}
