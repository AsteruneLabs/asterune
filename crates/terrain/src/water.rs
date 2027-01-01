use std::sync::Arc;

mod falls;
mod live;
mod river;
mod shallow;
mod shore;
mod still;

use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{
    LiveWater, WATER_BLOCK, WATER_BLOCK_SAMPLES, WaterOrder, WaterSurface,
};
use glam::{IVec2, IVec3};

use crate::compose::{PER_METRE, QUARTER, compose};
use crate::surface::surface_spans;

pub fn settle(field: &TerrainField, order: &WaterOrder) -> WaterSurface {
    match order {
        WaterOrder::Lake { seed, reach } => still::lake(field, *seed, *reach),
        WaterOrder::Sea { level } => still::sea(field, *level),
        WaterOrder::River {
            points,
            speed,
            still,
        } => river::run(field, points, *speed, still),
    }
}

pub fn enliven(
    field: &TerrainField,
    order: &WaterOrder,
    settled: &Arc<WaterSurface>,
) -> Box<dyn LiveWater> {
    Box::new(live::Live::new(field, order, settled))
}

fn stride_of(cell: f32) -> i32 {
    ((cell * PER_METRE as f32).round() as i32).max(1)
}

fn open_at(field: &TerrainField, block: IVec2, stride: i32, height: f32) -> [bool; 256] {
    let corner = block * WATER_BLOCK * stride;
    let y = (height / QUARTER).floor() as i32;
    let row = compose(
        field,
        IVec3::new(corner.x, y, corner.y),
        IVec3::new(WATER_BLOCK, 1, WATER_BLOCK),
        stride,
    );
    std::array::from_fn(|index| row.distance[index] > 0.0)
}

fn lowest_under(field: &TerrainField, block: IVec2, stride: i32, none: f32) -> f32 {
    let side = (WATER_BLOCK * stride) as f32 * QUARTER;
    let corner = block.as_vec2() * side;
    let stored = field.bounds().map(|(min, _)| min.y);
    let here = surface_spans(field, corner, corner + side);
    let here = here.first().map(|(bottom, _)| *bottom);
    stored
        .into_iter()
        .chain(here)
        .reduce(f32::min)
        .unwrap_or(none)
}

fn beds(
    field: &TerrainField,
    block: IVec2,
    stride: i32,
    top: f32,
    deepest: f32,
) -> Box<[f32; WATER_BLOCK_SAMPLES]> {
    const ROWS: i32 = 8;
    let corner = block * WATER_BLOCK * stride;
    let step = stride as f32 * QUARTER;
    let first = (top / QUARTER).floor() as i32;
    let mut found = [f32::NAN; WATER_BLOCK_SAMPLES];
    let mut above = [f32::NAN; WATER_BLOCK_SAMPLES];
    let mut left = WATER_BLOCK_SAMPLES;
    let rows = (deepest / step).ceil() as i32;
    let mut row = 0;
    while row < rows && left > 0 {
        let low = first - (row + ROWS - 1) * stride;
        let samples = compose(
            field,
            IVec3::new(corner.x, low, corner.y),
            IVec3::new(WATER_BLOCK, ROWS, WATER_BLOCK),
            stride,
        );
        for down in 0..ROWS {
            let from = ((ROWS - 1 - down) as usize) * WATER_BLOCK_SAMPLES;
            let y = (first - (row + down) * stride) as f32 * QUARTER;
            for index in 0..WATER_BLOCK_SAMPLES {
                if !found[index].is_nan() {
                    continue;
                }
                let distance = samples.distance[from + index];
                if distance <= 0.0 {
                    let over = above[index];
                    found[index] = if over.is_nan() {
                        top
                    } else {
                        y + step * (-distance / (over - distance)).clamp(0.0, 1.0)
                    };
                    left -= 1;
                }
                above[index] = distance;
            }
        }
        row += ROWS;
    }
    Box::new(found.map(|bed| {
        if bed.is_nan() {
            top - deepest
        } else {
            bed.max(top - deepest)
        }
    }))
}

#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod tests;
