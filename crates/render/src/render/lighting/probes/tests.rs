use asterune_runtime::baked_lighting::{ProbeGridBake, ScenarioWeights, f16_bits};
use glam::{IVec3, Quat, Vec3};

use super::cells::{CELLS, cell_masks};
use super::*;

#[test]
fn cell_masks_include_intersecting_lights() {
    let corner = IVec3::new(-16, -8, -16);
    let near = (Vec3::new(-8.0, -8.0, -8.0), Vec3::new(8.0, 8.0, 8.0));
    let far = (Vec3::new(4000.0, 0.0, 0.0), Vec3::new(4100.0, 10.0, 10.0));
    let cells = cell_masks(corner, &[near, far], &[near]);
    let at = |world: Vec3| {
        let cell = (world / super::cells::CELL_SIZE).floor().as_ivec3() - corner;
        cells[((cell.z as u32 * CELLS.y + cell.y as u32) * CELLS.x + cell.x as u32) as usize]
    };
    assert_eq!(at(Vec3::ZERO), [0b01, 0b1], "the near volume and probe");
    assert_eq!(
        at(Vec3::new(100.0, 0.0, 0.0)),
        [0, 0],
        "nothing reaches out there"
    );
}

#[test]
fn volumes_shade_in_priority_order() {
    let volume = |id, priority, size: f32| ProbeVolumeDescription {
        id,
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(size),
        resolution: [2; 3],
        intensity: 1.0,
        blend_distance: 1.0,
        normal_bias: 0.3,
        view_bias: 0.3,
        sky_occlusion: true,
        priority,
        bounces: 1,
        bake: None,
        baked_lighting: String::new(),
        bake_request: 0,
    };
    let mut volumes = [volume(1, 0, 100.0), volume(2, 0, 10.0), volume(3, 5, 400.0)];
    volumes.sort_by(volume_order);
    let order: Vec<u64> = volumes.iter().map(|volume| volume.id).collect();
    assert_eq!(order, [3, 2, 1], "priority first, then the smaller box");
}

#[test]
fn grid_texels_carry_fold_borders() {
    let mut grid = ProbeGridBake::empty([2, 2, 2], [4.0; 3]);
    for (index, texel) in grid.irradiance.iter_mut().enumerate() {
        *texel = [f16_bits(index as f32), 0, 0, 0];
    }
    let [irradiance, _, data] = grid_texels(&grid, 1, &ScenarioWeights::default());
    let width = (TILES_PER_ROW * IRRADIANCE_TILE) as usize;
    let red = |x: usize, y: usize| {
        let at = (y * width + x) * 8;
        asterune_runtime::baked_lighting::f16_value(u16::from_le_bytes([
            irradiance[at],
            irradiance[at + 1],
        ]))
    };
    assert_eq!(red(1, 1), 0.0);
    assert_eq!(red(0, 0), 35.0);
    assert_eq!(red(8 + 1, 1), 36.0);
    assert_eq!(data.len(), TILES_PER_ROW as usize * 8);
}

#[cfg(feature = "render-shadows")]
mod bake;
