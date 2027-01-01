use asterune_platform::time::Instant;
use std::mem;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use glam::{IVec3, Vec3};

use crate::render::effects::lights::{LightKind, LightOccluder, LocalLight};
use crate::settings;

pub(crate) const LEGACY_LIGHT_GRID_CHUNK_SIZE: [usize; 3] = [32, 16, 32];

pub(crate) const LEGACY_LIGHT_GRID_CHUNK_COUNT: [usize; 3] = [4, 4, 4];

pub(crate) const LEGACY_LIGHT_GRID_SIZE: [usize; 3] = [
    LEGACY_LIGHT_GRID_CHUNK_SIZE[0] * LEGACY_LIGHT_GRID_CHUNK_COUNT[0],
    LEGACY_LIGHT_GRID_CHUNK_SIZE[1] * LEGACY_LIGHT_GRID_CHUNK_COUNT[1],
    LEGACY_LIGHT_GRID_CHUNK_SIZE[2] * LEGACY_LIGHT_GRID_CHUNK_COUNT[2],
];

pub const LEGACY_LIGHT_GRID_CELL_SIZE: f32 = 1.12;

pub const LEGACY_LIGHT_GRID_CELL_COUNT: usize =
    LEGACY_LIGHT_GRID_SIZE[0] * LEGACY_LIGHT_GRID_SIZE[1] * LEGACY_LIGHT_GRID_SIZE[2];

pub(super) fn skylight_power_curve(value: u8) -> u8 {
    let inverse = 255_u32 - u32::from(value);
    let squared = inverse * inverse;
    let fourth = squared * squared;
    (252 - (fourth >> 24)) as u8
}

fn fixed_point_normalized(x: f32, y: f32, z: f32, bits: u32) -> [i32; 3] {
    let target_sum = 1_i32 << bits;
    let quantize = |value: f32| (value.clamp(0.0, 1.0) * target_sum as f32 + 0.5) as i32;
    let mut result = [quantize(x), quantize(y), quantize(z)];

    result[2] = (result[2] + (target_sum - result.iter().sum::<i32>()) / 3).max(0);
    result[0] = (result[0] + (target_sum - result.iter().sum::<i32>()) / 2).max(0);
    result[1] = (result[1] + target_sum - result.iter().sum::<i32>()).max(0);
    result
}

pub(super) fn directional_contribution(direction: Vec3) -> [i32; 3] {
    let [x, y, z] = direction.abs().to_array();
    if z >= y && z >= x {
        let x = x / z;
        let y = y / z;
        let corner = x * y / 6.0;
        fixed_point_normalized(
            x / 2.0 - corner,
            y / 2.0 - corner,
            1.0 - x / 2.0 - y / 2.0 + 2.0 * corner,
            8,
        )
    } else if y >= z && y >= x {
        let x = x / y;
        let z = z / y;
        let corner = x * z / 6.0;
        fixed_point_normalized(
            x / 2.0 - corner,
            1.0 - x / 2.0 - z / 2.0 + 2.0 * corner,
            z / 2.0 - corner,
            8,
        )
    } else {
        let y = y / x;
        let z = z / x;
        let corner = y * z / 6.0;
        fixed_point_normalized(
            1.0 - y / 2.0 - z / 2.0 + 2.0 * corner,
            y / 2.0 - corner,
            z / 2.0 - corner,
            8,
        )
    }
}

pub(crate) struct LightGrid {
    size: [usize; 3],
    pub(super) cells: Vec<Vec3>,
    scratch: Vec<Vec3>,
    pub(super) occupancy: Vec<f32>,
    skylight: Vec<f32>,
    directional: Vec<f32>,
    pub origin: Vec3,
    pub cell_size: f32,
}

const ROWS: usize = 8;

fn diffuse_rows(
    skylight: &mut [f32],
    occupancy: &[f32],
    cells: &mut [[[f32; ROWS]; 2]],
    falloff: f32,
) {
    let length = cells.len();
    let rows = skylight.chunks(length).zip(occupancy.chunks(length));
    for (row, (skylight, occupancy)) in rows.enumerate() {
        for ((cell, value), occupancy) in cells.iter_mut().zip(skylight).zip(occupancy) {
            cell[0][row] = *value;
            cell[1][row] = 1.0 - occupancy.clamp(0.0, 1.0);
        }
    }
    let spread = |carried: &mut [f32; ROWS], [values, open]: &mut [[f32; ROWS]; 2]| {
        for ((carried, value), open) in carried.iter_mut().zip(values).zip(open) {
            *carried = (*carried * falloff * *open).max(*value);
            *value = *carried;
        }
    };
    let mut carried = [0.0; ROWS];
    cells.iter_mut().for_each(|cell| spread(&mut carried, cell));
    carried = [0.0; ROWS];
    cells
        .iter_mut()
        .rev()
        .for_each(|cell| spread(&mut carried, cell));
    for (row, skylight) in skylight.chunks_mut(length).enumerate() {
        for (value, cell) in skylight.iter_mut().zip(&*cells) {
            *value = cell[0][row];
        }
    }
}

fn diffuse_plane(skylight: &mut [f32], occupancy: &[f32], carried: &mut [f32], falloff: f32) {
    for ((value, occupancy), carried) in skylight.iter_mut().zip(occupancy).zip(carried) {
        let open = 1.0 - occupancy.clamp(0.0, 1.0);
        *carried = (*carried * falloff * open).max(*value);
        *value = *carried;
    }
}

impl LightGrid {
    pub(crate) fn new(size: [usize; 3], origin: Vec3, cell_size: f32) -> Self {
        let count = size.into_iter().product();
        Self {
            size,
            cells: vec![Vec3::ZERO; count],
            scratch: vec![Vec3::ZERO; count],
            occupancy: vec![0.0; count],
            skylight: vec![0.0; count],
            directional: vec![1.0; count],
            origin,
            cell_size: cell_size.max(0.25),
        }
    }

    pub(crate) fn camera_centered(focus: Vec3) -> Self {
        let cell = LEGACY_LIGHT_GRID_CELL_SIZE;
        let focus_cell = (focus / cell).floor().as_ivec3();
        let chunk_size = IVec3::new(
            LEGACY_LIGHT_GRID_CHUNK_SIZE[0] as i32,
            LEGACY_LIGHT_GRID_CHUNK_SIZE[1] as i32,
            LEGACY_LIGHT_GRID_CHUNK_SIZE[2] as i32,
        );
        let grid_center = IVec3::new(
            LEGACY_LIGHT_GRID_CHUNK_COUNT[0] as i32 / 2,
            LEGACY_LIGHT_GRID_CHUNK_COUNT[1] as i32 / 2,
            LEGACY_LIGHT_GRID_CHUNK_COUNT[2] as i32 / 2,
        );
        let chunk_center = chunk_size / 2;
        let adjusted = focus_cell + chunk_center;
        let camera_chunk = IVec3::new(
            adjusted.x.div_euclid(chunk_size.x),
            adjusted.y.div_euclid(chunk_size.y),
            adjusted.z.div_euclid(chunk_size.z),
        );
        let corner_chunk = camera_chunk - grid_center;
        Self::new(
            LEGACY_LIGHT_GRID_SIZE,
            (corner_chunk * chunk_size).as_vec3() * cell,
            cell,
        )
    }

    pub(crate) fn clear(&mut self, skylight: Vec3) {
        self.cells.fill(skylight.max(Vec3::ZERO));
    }

    pub(crate) fn voxelize(&mut self, occluders: &[LightOccluder]) {
        self.occupancy.fill(0.0);
        let quarter = self.cell_size * 0.25;
        let sub_half = Vec3::splat(quarter);
        let limit = IVec3::new(
            self.size[0] as i32 - 1,
            self.size[1] as i32 - 1,
            self.size[2] as i32 - 1,
        );
        let mut coverage: [Vec<u32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for occluder in occluders {
            let local_min = ((occluder.collider.bounds.min - self.origin) / self.cell_size)
                .floor()
                .as_ivec3();
            let local_max = ((occluder.collider.bounds.max - self.origin) / self.cell_size)
                .floor()
                .as_ivec3();
            let min = local_min.max(IVec3::ZERO);
            let max = local_max.min(limit);
            if !min.cmple(max).all() {
                continue;
            }
            let opacity = occluder.opacity.clamp(0.0, 1.0);
            if let Some(surface) = &occluder.surface {
                let first = (self.origin / self.cell_size).round().as_ivec3();
                for cell in surface.0.iter() {
                    let local = *cell - first;
                    if local.cmplt(IVec3::ZERO).any() || local.cmpgt(limit).any() {
                        continue;
                    }
                    let index = self.index(local.x as usize, local.y as usize, local.z as usize);
                    self.occupancy[index] = self.occupancy[index].max(opacity);
                }
                continue;
            }
            if let Some(bounds) = occluder.collider.axis_aligned_box() {
                for axis in 0..3 {
                    let counts = &mut coverage[axis];
                    counts.clear();
                    for cell in min[axis]..=max[axis] {
                        let center = self.origin[axis] + (cell as f32 + 0.5) * self.cell_size;
                        let covered = [-quarter, quarter]
                            .into_iter()
                            .filter(|delta| {
                                let low = center + delta - quarter;
                                let high = center + delta + quarter;
                                low < bounds.max[axis] && high > bounds.min[axis]
                            })
                            .count() as u32;
                        counts.push(covered);
                    }
                }
                for z in min.z..=max.z {
                    let cover_z = coverage[2][(z - min.z) as usize];
                    if cover_z == 0 {
                        continue;
                    }
                    for y in min.y..=max.y {
                        let cover_y = coverage[1][(y - min.y) as usize];
                        if cover_y == 0 {
                            continue;
                        }
                        for x in min.x..=max.x {
                            let covered = cover_z * cover_y * coverage[0][(x - min.x) as usize];
                            if covered == 0 {
                                continue;
                            }
                            let index = self.index(x as usize, y as usize, z as usize);
                            self.occupancy[index] =
                                (self.occupancy[index] + opacity * covered as f32 / 8.0).min(1.0);
                        }
                    }
                }
                continue;
            }
            let prepared = occluder.collider.prepare_overlap(sub_half);
            for z in min.z as usize..=max.z as usize {
                for y in min.y as usize..=max.y as usize {
                    for x in min.x as usize..=max.x as usize {
                        let index = self.index(x, y, z);
                        if self.occupancy[index] >= 1.0 {
                            continue;
                        }
                        let center = self.cell_center(x, y, z);
                        for dz in [-quarter, quarter] {
                            for dy in [-quarter, quarter] {
                                for dx in [-quarter, quarter] {
                                    if prepared.overlaps(center + Vec3::new(dx, dy, dz)) {
                                        self.occupancy[index] =
                                            (self.occupancy[index] + opacity / 8.0).min(1.0);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn seed_skylight(&mut self, enabled: bool, display_curve: bool) {
        self.skylight.fill(0.0);
        if !enabled {
            return;
        }
        let [size_x, size_y, size_z] = self.size;
        let shown: [f32; 256] = std::array::from_fn(|light| {
            let light = light as u8;
            f32::from(if display_curve {
                skylight_power_curve(light)
            } else {
                light
            }) / 255.0
        });
        let width = size_x + 2;
        let mut above = vec![255_u8; width * (size_z + 2)];
        let mut layer = above.clone();
        for y in (0..size_y).rev() {
            for z in 0..size_z {
                let row = |z: usize| &above[z * width..][..width];
                let (behind, beside, ahead) = (row(z), row(z + 1), row(z + 2));
                let leaving = &mut layer[(z + 1) * width + 1..][..size_x];
                for (x, light) in leaving.iter_mut().enumerate() {
                    let three = |row: &[u8]| {
                        u16::from(row[x]) + u16::from(row[x + 1]) + u16::from(row[x + 2])
                    };
                    let sides = u16::from(beside[x]) + u16::from(beside[x + 2]);
                    *light = ((three(behind) + sides + three(ahead) + 7) >> 3) as u8;
                }
                let start = (z * size_y + y) * size_x;
                let skylight = &mut self.skylight[start..][..size_x];
                let occupancy = &self.occupancy[start..][..size_x];
                for ((light, skylight), occupancy) in
                    leaving.iter_mut().zip(skylight).zip(occupancy)
                {
                    *skylight = shown[usize::from(*light)];
                    if *occupancy > 0.0 {
                        *light = light.saturating_sub((occupancy * 255.0).round() as u8);
                    }
                }
            }
            std::mem::swap(&mut above, &mut layer);
        }
    }

    pub(crate) fn seed_directional(&mut self, enabled: bool, direction_to_sun: Vec3) {
        self.directional.fill(1.0);
        if !enabled {
            return;
        }
        let light_direction = -direction_to_sun.normalize_or_zero();
        if light_direction.length_squared() < 0.5 {
            return;
        }

        let contribution = directional_contribution(light_direction);
        debug_assert_eq!(contribution.iter().sum::<i32>(), 256);
        let neg_x = light_direction.x < 0.0;
        let neg_z = light_direction.z < 0.0;
        let step_x = if neg_x { 1_isize } else { -1 };
        let step_z = if neg_z { 1_isize } else { -1 };
        let padded = [self.size[0] + 2, self.size[1] + 2, self.size[2] + 2];
        let padded_index = |x: usize, y: usize, z: usize| (y * padded[2] + z) * padded[0] + x;
        let mut irradiance = vec![255_u8; padded.into_iter().product()];

        for y in (0..self.size[1]).rev() {
            for zi in 0..self.size[2] {
                let z = if neg_z { self.size[2] - 1 - zi } else { zi };
                for xi in 0..self.size[0] {
                    let x = if neg_x { self.size[0] - 1 - xi } else { xi };
                    let px = x + 1;
                    let py = y + 1;
                    let pz = z + 1;
                    let incoming_x =
                        irradiance[padded_index((px as isize + step_x) as usize, py, pz)];
                    let incoming_y = irradiance[padded_index(px, py + 1, pz)];
                    let incoming_z =
                        irradiance[padded_index(px, py, (pz as isize + step_z) as usize)];
                    let result = ((i32::from(incoming_x) * contribution[0]
                        + i32::from(incoming_y) * contribution[1]
                        + i32::from(incoming_z) * contribution[2]
                        + 255)
                        >> 8) as u8;
                    let index = self.index(x, y, z);
                    self.directional[index] = f32::from(result) / 255.0;
                    let occupancy = (self.occupancy[index] * 255.0).round() as u8;
                    irradiance[padded_index(px, py, pz)] = result.saturating_sub(occupancy);
                }
            }
        }
    }

    pub(crate) fn diffuse_skylight(&mut self, falloff: f32, rounds: usize) {
        let [size_x, size_y, size_z] = self.size;
        let slab = size_x * size_y;
        let mut carried = vec![0.0_f32; slab.max(size_x)];
        let mut cells = vec![[[0.0; ROWS]; 2]; size_x];
        for _ in 0..rounds {
            let rows = self.skylight.chunks_mut(size_x * ROWS);
            for (skylight, occupancy) in rows.zip(self.occupancy.chunks(size_x * ROWS)) {
                diffuse_rows(skylight, occupancy, &mut cells, falloff);
            }
            for z in 0..size_z {
                let base = z * slab;
                for direction in 0..2 {
                    carried[..size_x].fill(0.0);
                    for step in 0..size_y {
                        let y = if direction == 0 {
                            step
                        } else {
                            size_y - 1 - step
                        };
                        let row = base + y * size_x;
                        diffuse_plane(
                            &mut self.skylight[row..row + size_x],
                            &self.occupancy[row..row + size_x],
                            &mut carried[..size_x],
                            falloff,
                        );
                    }
                }
            }
            for direction in 0..2 {
                carried[..slab].fill(0.0);
                for step in 0..size_z {
                    let z = if direction == 0 {
                        step
                    } else {
                        size_z - 1 - step
                    };
                    let base = z * slab;
                    diffuse_plane(
                        &mut self.skylight[base..base + slab],
                        &self.occupancy[base..base + slab],
                        &mut carried[..slab],
                        falloff,
                    );
                }
            }
        }
    }

    pub(crate) fn inject(&mut self, light: LocalLight) {
        let mut extent = Vec3::splat(light.range.max(0.001));
        if let LightKind::Surface { axis_u, axis_v, .. } | LightKind::Area { axis_u, axis_v, .. } =
            light.kind
        {
            extent += axis_u.abs() + axis_v.abs();
        }
        let min = (((light.position - extent - self.origin) / self.cell_size) - Vec3::splat(0.5))
            .ceil()
            .max(Vec3::ZERO)
            .as_uvec3();
        let max = (((light.position + extent - self.origin) / self.cell_size) - Vec3::splat(0.5))
            .floor()
            .min(Vec3::from_array(self.size.map(|n| n as f32 - 1.0)));
        if !min.as_vec3().cmple(max).all() {
            return;
        }
        let max = max.as_uvec3();
        let shadow_mask = (light.shadows
            && !matches!(
                light.kind,
                LightKind::Surface { .. } | LightKind::Area { .. }
            ))
        .then(|| self.local_shadow_mask(light.position));
        for z in min.z as usize..=max.z as usize {
            for y in min.y as usize..=max.y as usize {
                for x in min.x as usize..=max.x as usize {
                    let point = self.cell_center(x, y, z);
                    let index = self.index(x, y, z);
                    let shadow = shadow_mask
                        .as_ref()
                        .map_or(1.0, |mask| f32::from(mask[index]) / 255.0);
                    let factor = (light.attenuation(point) * shadow * 65536.0 + 0.5) as u32;
                    let quantized = |channel: f32| {
                        let color = (channel.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                        ((color * factor) >> 16).min(255) as u8
                    };
                    let incoming = light.color.to_array().map(quantized);
                    let current = self.cells[index]
                        .to_array()
                        .map(|channel| (channel.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                    self.cells[index] = Vec3::from_array(std::array::from_fn(|channel| {
                        f32::from(current[channel].saturating_add(incoming[channel])) / 255.0
                    }));
                }
            }
        }
    }

    pub(super) fn local_shadow_mask(&self, light_position: Vec3) -> Vec<u8> {
        let grid_position = (light_position - self.origin) / self.cell_size;
        let light_cell = grid_position.floor().as_ivec3();
        let axis_orders = |cell: i32, size: usize| {
            let negative = if cell < 0 {
                Vec::new()
            } else {
                (0..=usize::try_from(cell).unwrap_or(usize::MAX).min(size - 1))
                    .rev()
                    .collect()
            };
            let positive_start = usize::try_from(cell.saturating_add(1))
                .unwrap_or(0)
                .min(size);
            let positive = (positive_start..size).collect();
            [negative, positive]
        };
        let x_orders = axis_orders(light_cell.x, self.size[0]);
        let y_orders = axis_orders(light_cell.y, self.size[1]);
        let z_orders = axis_orders(light_cell.z, self.size[2]);
        let mut mask = vec![255_u8; self.cells.len()];
        let incoming = |mask: &[u8], x: i32, y: i32, z: i32| {
            if x < 0
                || y < 0
                || z < 0
                || x >= self.size[0] as i32
                || y >= self.size[1] as i32
                || z >= self.size[2] as i32
            {
                255
            } else {
                mask[self.index(x as usize, y as usize, z as usize)]
            }
        };

        for x_side in &x_orders {
            for y_side in &y_orders {
                for z_side in &z_orders {
                    for &y in y_side {
                        for &z in z_side {
                            for &x in x_side {
                                let x = x as i32;
                                let y = y as i32;
                                let z = z as i32;
                                let step_x = if x <= light_cell.x { 1 } else { -1 };
                                let step_y = if y <= light_cell.y { 1 } else { -1 };
                                let step_z = if z <= light_cell.z { 1 } else { -1 };
                                let axis_weight =
                                    |coordinate: i32, light_axis: i32, position: f32| {
                                        if coordinate == light_axis {
                                            0.0
                                        } else {
                                            (coordinate as f32 - position).powi(2)
                                        }
                                    };
                                let weights = [
                                    axis_weight(x, light_cell.x, grid_position.x),
                                    axis_weight(y, light_cell.y, grid_position.y),
                                    axis_weight(z, light_cell.z, grid_position.z),
                                ];
                                let weight_sum = weights.iter().sum::<f32>();
                                let result = if weight_sum == 0.0 {
                                    255
                                } else {
                                    ((f32::from(incoming(&mask, x + step_x, y, z)) * weights[0]
                                        + f32::from(incoming(&mask, x, y + step_y, z))
                                            * weights[1]
                                        + f32::from(incoming(&mask, x, y, z + step_z))
                                            * weights[2])
                                        / weight_sum
                                        + 0.5) as u8
                                };
                                let index = self.index(x as usize, y as usize, z as usize);
                                let occupancy = (self.occupancy[index] * 255.0).round() as u8;
                                mask[index] = result.saturating_sub(occupancy);
                            }
                        }
                    }
                }
            }
        }
        mask
    }
    pub(crate) fn blur_local(&mut self) {
        self.blur_axis(1, 4);
        self.blur_axis(2, 4);
        self.blur_axis(0, 2);
    }
    pub(crate) fn gpu_skylight_cells(&self) -> Vec<[f32; 4]> {
        self.skylight
            .iter()
            .map(|skylight| [0.0, 0.0, 0.0, *skylight])
            .collect()
    }

    pub(crate) fn gpu_cells(&self, sky_ambient: Vec3, local_scale: f32) -> Vec<[f32; 4]> {
        self.cells
            .iter()
            .zip(&self.skylight)
            .zip(&self.directional)
            .map(|((local, skylight), directional)| {
                (*local * local_scale + sky_ambient * *skylight)
                    .max(Vec3::ZERO)
                    .extend(*directional)
                    .to_array()
            })
            .collect()
    }

    pub(crate) fn size(&self) -> [usize; 3] {
        self.size
    }

    fn blur_axis(&mut self, axis: usize, divisor: u16) {
        for z in 0..self.size[2] {
            for y in 0..self.size[1] {
                for x in 0..self.size[0] {
                    let mut value = self.cells[self.index(x, y, z)]
                        .to_array()
                        .map(|channel| (channel.clamp(0.0, 1.0) * 255.0 + 0.5) as u16);
                    for offset in [-1_isize, 1] {
                        let mut position = [x as isize, y as isize, z as isize];
                        position[axis] += offset;
                        if position[axis] >= 0 && position[axis] < self.size[axis] as isize {
                            let neighbor = self.cells[self.index(
                                position[0] as usize,
                                position[1] as usize,
                                position[2] as usize,
                            )]
                            .to_array();
                            for channel in 0..3 {
                                value[channel] +=
                                    (neighbor[channel].clamp(0.0, 1.0) * 255.0 + 0.5) as u16;
                            }
                        }
                    }
                    let index = self.index(x, y, z);
                    self.scratch[index] = Vec3::from_array(
                        value.map(|channel| f32::from((channel / divisor).min(255)) / 255.0),
                    );
                }
            }
        }
        std::mem::swap(&mut self.cells, &mut self.scratch);
    }

    fn cell_center(&self, x: usize, y: usize, z: usize) -> Vec3 {
        self.origin + Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5) * self.cell_size
    }

    pub(super) fn index(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.size[1] + y) * self.size[0] + x
    }
}

pub(crate) struct LegacyLightGridCache {
    grid: Option<LightGrid>,
    cells: Vec<[f32; 4]>,
    occluders: Vec<LightOccluder>,
    lights: Vec<LocalLight>,
    global_shadows: bool,
    sun: Vec3,
    sky_ambient: Vec3,
    skylight_only: bool,
    rebuild_count: u64,
    uploaded: Vec<[f32; 4]>,
    uploaded_origin: Vec3,
    occupancy: Vec<f32>,
}

impl Default for LegacyLightGridCache {
    fn default() -> Self {
        Self {
            grid: None,
            cells: Vec::new(),
            occluders: Vec::new(),
            lights: Vec::new(),
            global_shadows: false,
            sun: Vec3::ZERO,
            sky_ambient: Vec3::ZERO,
            skylight_only: false,
            rebuild_count: 0,
            uploaded: Vec::new(),
            uploaded_origin: Vec3::ZERO,
            occupancy: Vec::new(),
        }
    }
}

impl LegacyLightGridCache {
    pub(crate) fn update(
        &mut self,
        focus: Vec3,
        occluders: &[LightOccluder],
        lights: &[LocalLight],
        global_shadows: bool,
        sun: Vec3,
        sky_ambient: Vec3,
        skylight_only: bool,
    ) -> bool {
        let needs_recenter = self.grid.as_ref().is_none_or(|grid| {
            let chunk_world = Vec3::new(
                LEGACY_LIGHT_GRID_CHUNK_SIZE[0] as f32,
                LEGACY_LIGHT_GRID_CHUNK_SIZE[1] as f32,
                LEGACY_LIGHT_GRID_CHUNK_SIZE[2] as f32,
            ) * grid.cell_size;
            let camera_chunk = (focus / chunk_world).floor().as_ivec3();
            let corner_chunk = (grid.origin / chunk_world).round().as_ivec3();
            let center = IVec3::new(
                LEGACY_LIGHT_GRID_CHUNK_COUNT[0] as i32 / 2,
                LEGACY_LIGHT_GRID_CHUNK_COUNT[1] as i32 / 2,
                LEGACY_LIGHT_GRID_CHUNK_COUNT[2] as i32 / 2,
            );
            let offset = camera_chunk - (corner_chunk + center);
            !((-1..=0).contains(&offset.x)
                && (-1..=0).contains(&offset.y)
                && (-1..=0).contains(&offset.z))
        });
        let relit = needs_recenter
            || self.lights != lights
            || self.global_shadows != global_shadows
            || self.sun != sun
            || self.sky_ambient != sky_ambient
            || self.skylight_only != skylight_only;
        if !relit && self.occluders == occluders {
            return false;
        }

        let mut grid = if needs_recenter {
            LightGrid::camera_centered(focus)
        } else {
            self.grid.take().expect("retained LightGrid exists")
        };
        self.occupancy.clone_from(&grid.occupancy);
        grid.voxelize(occluders);
        self.occluders.clear();
        self.occluders.extend_from_slice(occluders);
        if !relit && self.occupancy == grid.occupancy {
            self.grid = Some(grid);
            return false;
        }
        grid.clear(Vec3::ZERO);
        if skylight_only {
            grid.seed_skylight(true, false);
            grid.diffuse_skylight(0.82, 2);
            self.cells = grid.gpu_skylight_cells();
        } else {
            grid.seed_skylight(global_shadows, true);
            grid.seed_directional(global_shadows, sun);
            for light in lights.iter().copied() {
                grid.inject(light);
            }
            if !lights.is_empty() {
                grid.blur_local();
            }
            self.cells = grid.gpu_cells(sky_ambient, 1.0);
        }
        self.grid = Some(grid);
        self.lights.clear();
        self.lights.extend_from_slice(lights);
        self.global_shadows = global_shadows;
        self.sun = sun;
        self.sky_ambient = sky_ambient;
        self.skylight_only = skylight_only;
        self.rebuild_count = self.rebuild_count.wrapping_add(1);
        true
    }

    #[cfg(test)]
    pub(crate) fn cells(&self) -> &[[f32; 4]] {
        &self.cells
    }

    pub(crate) fn origin(&self) -> Vec3 {
        self.grid.as_ref().map_or(Vec3::ZERO, |grid| grid.origin)
    }

    pub(crate) fn size(&self) -> [usize; 3] {
        self.grid.as_ref().map_or([0; 3], LightGrid::size)
    }

    #[cfg(test)]
    pub(crate) fn rebuild_count(&self) -> u64 {
        self.rebuild_count
    }

    fn take_snapshot(&mut self) -> LegacyLightGridResult {
        let origin = self.origin();
        let cells = mem::take(&mut self.cells);
        let upload = if self.uploaded.len() == cells.len() && self.uploaded_origin == origin {
            LegacyLightGridUpload::changes(&self.uploaded, &cells)
        } else {
            LegacyLightGridUpload::full(cells.clone())
        };
        self.uploaded = cells;
        self.uploaded_origin = origin;
        LegacyLightGridResult {
            origin,
            size: self.size(),
            upload,
        }
    }
}

#[derive(Clone)]
struct LegacyLightGridJob {
    place: u64,
    focus: Vec3,
    occluders: std::sync::Arc<[LightOccluder]>,
    lights: Vec<LocalLight>,
    global_shadows: bool,
    sun: Vec3,
    sky_ambient: Vec3,
    skylight_only: bool,
}

impl PartialEq for LegacyLightGridJob {
    fn eq(&self, other: &Self) -> bool {
        self.place == other.place
            && self.focus == other.focus
            && (std::sync::Arc::ptr_eq(&self.occluders, &other.occluders)
                || self.occluders == other.occluders)
            && self.lights == other.lights
            && self.global_shadows == other.global_shadows
            && self.sun == other.sun
            && self.sky_ambient == other.sky_ambient
            && self.skylight_only == other.skylight_only
    }
}

impl LegacyLightGridJob {
    fn new(
        focus: Vec3,
        occluders: &std::sync::Arc<[LightOccluder]>,
        lights: &[LocalLight],
        global_shadows: bool,
        sun: Vec3,
        sky_ambient: Vec3,
        skylight_only: bool,
    ) -> Self {
        Self {
            place: 0,
            focus,
            occluders: std::sync::Arc::clone(occluders),
            lights: lights.to_vec(),
            global_shadows,
            sun,
            sky_ambient,
            skylight_only,
        }
    }
}

struct LegacyLightGridResult {
    origin: Vec3,
    size: [usize; 3],
    upload: LegacyLightGridUpload,
}

pub struct LegacyLightGridUpload {
    pub(crate) runs: Vec<(usize, Vec<[f32; 4]>)>,
    pub(crate) staged: Option<wgpu::Buffer>,
}

impl LegacyLightGridUpload {
    fn full(cells: Vec<[f32; 4]>) -> Self {
        Self {
            runs: vec![(0, cells)],
            staged: None,
        }
    }

    pub(crate) fn stage(&mut self, device: &wgpu::Device) {
        let bytes: usize = self
            .runs
            .iter()
            .map(|(_, cells)| std::mem::size_of_val(cells.as_slice()))
            .sum();
        if bytes == 0 {
            return;
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("legacy_light_grid_staging"),
            size: bytes as u64,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        {
            let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() else {
                return;
            };
            let mut at = 0;
            for (_, cells) in &self.runs {
                let cells: &[u8] = bytemuck::cast_slice(cells);
                mapped.slice(at..at + cells.len()).copy_from_slice(cells);
                at += cells.len();
            }
        }
        buffer.unmap();
        self.staged = Some(buffer);
    }

    pub(crate) fn copy(&self, encoder: &mut wgpu::CommandEncoder, grid: &wgpu::Buffer) {
        let Some(staged) = &self.staged else {
            return;
        };
        let mut from = 0;
        for (start, cells) in &self.runs {
            let bytes = std::mem::size_of_val(cells.as_slice()) as u64;
            let to = (start * std::mem::size_of::<[f32; 4]>()) as u64;
            encoder.copy_buffer_to_buffer(staged, from, grid, to, bytes);
            from += bytes;
        }
    }

    fn changes(before: &[[f32; 4]], after: &[[f32; 4]]) -> Self {
        const BRIDGE: usize = 64;
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut index = 0;
        while index < after.len() {
            if before[index] == after[index] {
                index += 1;
                continue;
            }
            let start = index;
            while index < after.len() && before[index] != after[index] {
                index += 1;
            }
            match spans.last_mut() {
                Some((_, end)) if start - *end <= BRIDGE => *end = index,
                _ => spans.push((start, index)),
            }
        }
        Self {
            runs: spans
                .into_iter()
                .map(|(start, end)| (start, after[start..end].to_vec()))
                .collect(),
            staged: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.runs.iter().map(|(_, cells)| cells.len()).sum()
    }
}

struct LegacyLightGridWorkerResult {
    job: LegacyLightGridJob,
    snapshot: Option<LegacyLightGridResult>,
    rebuild_ms: f64,
}

fn light_grid_duty_divisor() -> f64 {
    use std::sync::OnceLock;
    static OVERRIDE: OnceLock<Option<f64>> = OnceLock::new();
    OVERRIDE
        .get_or_init(|| {
            asterune_env::LIGHT_GRID_DUTY
                .parse::<f64>()
                .filter(|value| *value >= 1.0)
        })
        .unwrap_or_else(|| settings::current().profile().light_grid_duty)
}

/// How the worker stages and hands over a rebuild. The scheduler takes it
/// back when it goes: the worker may have seconds left on its job, and must
/// not be the last to hold the device.
struct Outbox {
    device: Option<wgpu::Device>,
    results: Sender<LegacyLightGridWorkerResult>,
}

fn lock(outbox: &Mutex<Option<Outbox>>) -> MutexGuard<'_, Option<Outbox>> {
    outbox.lock().unwrap_or_else(PoisonError::into_inner)
}

fn focus_cell(focus: Vec3) -> Vec3 {
    (focus / LEGACY_LIGHT_GRID_CELL_SIZE).floor() * LEGACY_LIGHT_GRID_CELL_SIZE
}

pub struct LegacyLightGridScheduler {
    place: u64,
    origin: Vec3,
    size: [usize; 3],
    latest_requested: Option<LegacyLightGridJob>,
    completed: Option<LegacyLightGridJob>,
    pending: Option<LegacyLightGridJob>,
    in_flight: bool,
    dispatched_job: bool,
    last_rebuild_ms: f64,
    last_rebuild_finished: Option<Instant>,
    device: Option<wgpu::Device>,
    job_tx: Option<Sender<LegacyLightGridJob>>,
    result_rx: Option<Receiver<LegacyLightGridWorkerResult>>,
    outbox: Arc<Mutex<Option<Outbox>>>,
}

impl Default for LegacyLightGridScheduler {
    fn default() -> Self {
        Self {
            place: 0,
            origin: Vec3::ZERO,
            size: [0; 3],
            latest_requested: None,
            completed: None,
            pending: None,
            in_flight: false,
            dispatched_job: false,
            last_rebuild_ms: 0.0,
            last_rebuild_finished: None,
            device: None,
            job_tx: None,
            result_rx: None,
            outbox: Arc::default(),
        }
    }
}

impl LegacyLightGridScheduler {
    pub fn stage_for(&mut self, device: &wgpu::Device) {
        if self.device.is_none() {
            self.device = Some(device.clone());
        }
    }

    pub fn ready(&self, focus: Vec3) -> bool {
        self.job_tx.is_none() || (!self.in_flight && self.within_rebuild_budget(focus_cell(focus)))
    }

    pub fn collect(&mut self) -> Option<LegacyLightGridUpload> {
        self.dispatched_job = false;
        let mut upload = None;
        if let Some(receiver) = &self.result_rx {
            while let Ok(result) = receiver.try_recv() {
                self.in_flight = false;
                if result.job.place != self.place {
                    continue;
                }
                self.completed = Some(result.job);
                self.last_rebuild_finished = Some(Instant::now());
                // Finding nothing to relight is quick; a part that never
                // rests must not have it done all the more often for that.
                if let Some(snapshot) = result.snapshot {
                    self.last_rebuild_ms = result.rebuild_ms;
                    self.origin = snapshot.origin;
                    self.size = snapshot.size;
                    upload = Some(snapshot.upload);
                }
            }
        }
        upload
    }

    pub fn update(
        &mut self,
        focus: Vec3,
        occluders: &std::sync::Arc<[LightOccluder]>,
        lights: &[LocalLight],
        global_shadows: bool,
        sun: Vec3,
        sky_ambient: Vec3,
        skylight_only: bool,
    ) -> Option<LegacyLightGridUpload> {
        let focus = focus_cell(focus);
        let mut current = LegacyLightGridJob::new(
            focus,
            occluders,
            lights,
            global_shadows,
            sun,
            sky_ambient,
            skylight_only,
        );
        current.place = self.place;

        if self.job_tx.is_none() {
            let mut cache = LegacyLightGridCache::default();
            let started = asterune_platform::time::Instant::now();
            cache.update(
                current.focus,
                &current.occluders,
                &current.lights,
                current.global_shadows,
                current.sun,
                current.sky_ambient,
                current.skylight_only,
            );
            self.last_rebuild_ms = started.elapsed().as_secs_f64() * 1_000.0;
            let snapshot = cache.take_snapshot();
            self.origin = snapshot.origin;
            self.size = snapshot.size;
            self.latest_requested = Some(current.clone());
            self.completed = Some(current);
            self.start_worker(cache);
            self.dispatched_job = true;
            return Some(snapshot.upload);
        }

        let upload = self.collect();
        if self
            .latest_requested
            .as_ref()
            .is_none_or(|requested| requested != &current)
        {
            self.latest_requested = Some(current.clone());
            if self
                .completed
                .as_ref()
                .is_none_or(|completed| completed != &current)
            {
                self.pending = Some(current);
            }
        }

        if !self.in_flight
            && let Some(job) = self.pending.take()
        {
            if self.within_rebuild_budget(job.focus) {
                if self
                    .job_tx
                    .as_ref()
                    .is_some_and(|sender| sender.send(job).is_ok())
                {
                    self.in_flight = true;
                    self.dispatched_job = true;
                }
            } else {
                self.pending = Some(job);
            }
        }

        upload
    }

    pub fn forget_place(&mut self) {
        self.place += 1;
        self.latest_requested = None;
        self.completed = None;
        self.pending = None;
        self.origin = Vec3::ZERO;
        self.size = [0; 3];
    }

    pub fn origin(&self) -> Vec3 {
        self.origin
    }

    pub fn size(&self) -> [usize; 3] {
        self.size
    }

    pub fn took_job(&self) -> bool {
        self.dispatched_job
    }

    pub fn last_rebuild_ms(&self) -> f64 {
        self.last_rebuild_ms
    }

    fn within_rebuild_budget(&self, focus: Vec3) -> bool {
        let Some(finished) = self.last_rebuild_finished else {
            return true;
        };
        let mut wait = self.last_rebuild_ms * light_grid_duty_divisor();
        if self
            .completed
            .as_ref()
            .is_some_and(|job| job.skylight_only && job.focus == focus)
        {
            wait = (wait * 3.0).max(500.0);
        }
        finished.elapsed().as_secs_f64() * 1_000.0 >= wait
    }

    #[cfg(test)]
    pub(crate) fn has_in_flight_rebuild(&self) -> bool {
        self.in_flight
    }

    fn start_worker(&mut self, cache: LegacyLightGridCache) {
        let (job_tx, job_rx) = mpsc::channel::<LegacyLightGridJob>();
        let (results, result_rx) = mpsc::channel::<LegacyLightGridWorkerResult>();
        *lock(&self.outbox) = Some(Outbox {
            device: self.device.clone(),
            results,
        });
        let outbox = Arc::clone(&self.outbox);
        let state = Mutex::new((0, cache));
        let worker = asterune_platform::thread::serve("legacy-light-grid", 1, job_rx, move |job| {
            let (place, cache) = &mut *state.lock().unwrap_or_else(PoisonError::into_inner);
            if job.place != *place {
                *place = job.place;
                *cache = LegacyLightGridCache::default();
            }
            let started = asterune_platform::time::Instant::now();
            let rebuilt = cache.update(
                job.focus,
                &job.occluders,
                &job.lights,
                job.global_shadows,
                job.sun,
                job.sky_ambient,
                job.skylight_only,
            );
            let mut snapshot = rebuilt.then(|| cache.take_snapshot());
            let outbox = lock(&outbox);
            let Some(Outbox { device, results }) = &*outbox else {
                return false;
            };
            if let (Some(snapshot), Some(device)) = (&mut snapshot, device) {
                snapshot.upload.stage(device);
            }
            results
                .send(LegacyLightGridWorkerResult {
                    job,
                    snapshot,
                    rebuild_ms: started.elapsed().as_secs_f64() * 1_000.0,
                })
                .is_ok()
        });
        assert!(
            !asterune_platform::HAS_THREADS || !worker.is_empty(),
            "no thread for the light grid"
        );
        self.job_tx = Some(job_tx);
        self.result_rx = Some(result_rx);
    }
}

impl Drop for LegacyLightGridScheduler {
    fn drop(&mut self) {
        lock(&self.outbox).take();
        self.job_tx.take();
        self.result_rx.take();
    }
}

#[cfg(test)]
mod tests;
