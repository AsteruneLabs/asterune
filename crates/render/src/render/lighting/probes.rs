pub(crate) mod bake;
mod cells;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::sync::Arc;

use asterune_runtime::baked_lighting::{
    self, IRRADIANCE_INTERIOR, IRRADIANCE_TILE, ProbeGridBake, ProbeGridOrCube, ScenarioWeights,
    VISIBILITY_INTERIOR, VISIBILITY_TILE, border_source, f16_bits,
};
use asterune_runtime::instance::object::{ComponentKind, LightProbeVolume};
use asterune_runtime::world::World;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};

pub(crate) use self::cells::ProbeCells;

pub(crate) const TILES_PER_ROW: u32 = 128;
pub(crate) const MAX_PROBE_VOLUMES: usize = 32;
pub(crate) const MAX_REFLECTION_PROBES: usize = 32;
const MAX_ROWS: u32 = 800;
pub(crate) const PROBE_ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[derive(Clone, Debug)]
pub struct ProbeVolumeDescription {
    pub id: u64,
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub resolution: [u32; 3],
    pub intensity: f32,
    pub blend_distance: f32,
    pub normal_bias: f32,
    pub view_bias: f32,
    pub sky_occlusion: bool,
    pub priority: i32,
    pub bounces: u8,
    pub bake: Option<Arc<ProbeGridOrCube>>,
    pub baked_lighting: String,
    pub bake_request: u32,
}

impl ProbeVolumeDescription {
    pub fn grid(&self) -> Option<&ProbeGridBake> {
        self.bake
            .as_deref()
            .and_then(ProbeGridOrCube::as_grid)
            .filter(|grid| grid.resolution == self.resolution)
    }

    pub fn probe_count(&self) -> u32 {
        self.resolution.iter().product()
    }

    pub fn spacing(&self) -> Vec3 {
        let steps = Vec3::new(
            (self.resolution[0] - 1).max(1) as f32,
            (self.resolution[1] - 1).max(1) as f32,
            (self.resolution[2] - 1).max(1) as f32,
        );
        self.size / steps
    }

    pub fn probe_corner(&self, [x, y, z]: [u32; 3]) -> Vec3 {
        Vec3::new(x as f32, y as f32, z as f32) * self.spacing() - self.size * 0.5
    }

    pub fn probe_coordinate(&self, index: u32) -> [u32; 3] {
        let [rx, ry, _] = self.resolution;
        [index % rx, (index / rx) % ry, index / (rx * ry)]
    }

    pub fn world_bounds(&self) -> (Vec3, Vec3) {
        let half = self.size * 0.5 + Vec3::splat(self.blend_distance);
        let axes = [
            self.rotation * Vec3::X,
            self.rotation * Vec3::Y,
            self.rotation * Vec3::Z,
        ];
        let extent = axes[0].abs() * half.x + axes[1].abs() * half.y + axes[2].abs() * half.z;
        (self.position - extent, self.position + extent)
    }

    pub fn inputs(&self, world: &World, quality: u8) -> u64 {
        baked_lighting::BakeInputs {
            kind: 1,
            position: self.position,
            rotation: self.rotation,
            size: self.size,
            settings: vec![
                self.resolution[0] as f32,
                self.resolution[1] as f32,
                self.resolution[2] as f32,
                f32::from(self.bounces),
                if self.sky_occlusion { 1.0 } else { 0.0 },
                f32::from(quality),
            ],
        }
        .hash(world)
    }
}

pub fn light_probe_volumes(world: &World) -> Vec<ProbeVolumeDescription> {
    world
        .instances()
        .regions(ComponentKind::LightProbeVolume)
        .filter_map(|(id, object, region)| {
            let volume = object
                .light_probe_volume()
                .filter(|volume| volume.enabled)?;
            let region = region.at_least(LightProbeVolume::MIN_SIZE);
            let bake = world
                .runtime_bake((id, ComponentKind::LightProbeVolume))
                .cloned()
                .or_else(|| baked_lighting::load(&volume.baked_lighting));
            Some(ProbeVolumeDescription {
                id,
                position: region.position,
                rotation: region.rotation,
                size: region.size,
                resolution: volume.resolution(region.size),
                intensity: volume.intensity.clamp(0.0, 16.0),
                blend_distance: volume.blend_distance.max(0.0),
                normal_bias: volume.normal_bias.clamp(0.0, 8.0),
                view_bias: volume.view_bias.clamp(0.0, 8.0),
                sky_occlusion: volume.sky_occlusion,
                priority: volume.priority,
                bounces: volume.bounces.clamp(1, 4),
                bake,
                baked_lighting: volume.baked_lighting.clone(),
                bake_request: volume.bake_request,
            })
        })
        .collect()
}

/// One reflection probe as the shaders read it. Must match `ReflectionProbe`
/// in `shaders/light_probes.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(crate) struct GpuReflectionProbe {
    pub world_to_local: [[f32; 4]; 4],
    pub extent: [f32; 4],
    pub params: [f32; 4],
    pub projection: [f32; 4],
    pub projection_extent: [f32; 4],
}

/// One probe volume as the shaders read it. Must match `ProbeVolume` in
/// `shaders/light_probes.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(crate) struct GpuProbeVolume {
    pub world_to_local: [[f32; 4]; 4],
    pub extent: [f32; 4],
    pub grid: [f32; 4],
    pub params: [f32; 4],
    pub spacing: [f32; 4],
}

/// The block at 42. Must match `LightProbes` in `shaders/light_probes.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct LightProbesUniform {
    pub counts: [u32; 4],
    pub cells_origin: [f32; 4],
    pub cells_size: [u32; 4],
    pub reflection: [GpuReflectionProbe; MAX_REFLECTION_PROBES],
    pub volumes: [GpuProbeVolume; MAX_PROBE_VOLUMES],
}

pub(crate) fn box_world_to_local(position: Vec3, rotation: Quat) -> [[f32; 4]; 4] {
    Mat4::from_rotation_translation(rotation, position)
        .inverse()
        .to_cols_array_2d()
}

fn bits(count: usize) -> u32 {
    if count >= 32 {
        u32::MAX
    } else {
        (1_u32 << count) - 1
    }
}

impl LightProbesUniform {
    pub(crate) fn new(reflection: &[GpuReflectionProbe], volumes: &[GpuProbeVolume]) -> Self {
        let mut block = Self::zeroed();
        let reflection = &reflection[..reflection.len().min(MAX_REFLECTION_PROBES)];
        let volumes = &volumes[..volumes.len().min(MAX_PROBE_VOLUMES)];
        block.reflection[..reflection.len()].copy_from_slice(reflection);
        block.volumes[..volumes.len()].copy_from_slice(volumes);
        block.counts = [
            reflection.len() as u32,
            volumes.len() as u32,
            bits(volumes.len()),
            bits(reflection.len()),
        ];
        block
    }
}

pub(crate) struct ProbeAtlas {
    pub(crate) irradiance: wgpu::Texture,
    pub(crate) irradiance_view: wgpu::TextureView,
    pub(crate) visibility: wgpu::Texture,
    pub(crate) visibility_view: wgpu::TextureView,
    pub(crate) data: wgpu::Texture,
    pub(crate) data_view: wgpu::TextureView,
    pub(crate) rows: u32,
}

impl ProbeAtlas {
    fn new(device: &wgpu::Device, rows: u32) -> Self {
        let rows = rows.clamp(1, MAX_ROWS);
        let texture = |label: &str, tile: u32| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: TILES_PER_ROW * tile,
                    height: rows * tile,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: PROBE_ATLAS_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let irradiance = texture("probe_irradiance_atlas", IRRADIANCE_TILE);
        let visibility = texture("probe_visibility_atlas", VISIBILITY_TILE);
        let data = texture("probe_data_atlas", 1);
        Self {
            irradiance_view: irradiance.create_view(&Default::default()),
            visibility_view: visibility.create_view(&Default::default()),
            data_view: data.create_view(&Default::default()),
            irradiance,
            visibility,
            data,
            rows,
        }
    }

    fn copy_rows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        other: &Self,
        from: u32,
        to: u32,
        rows: u32,
    ) {
        for (source, target, tile) in [
            (&self.irradiance, &other.irradiance, IRRADIANCE_TILE),
            (&self.visibility, &other.visibility, VISIBILITY_TILE),
            (&self.data, &other.data, 1),
        ] {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: source,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: from * tile,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: target,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: to * tile,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: TILES_PER_ROW * tile,
                    height: rows * tile,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

pub(crate) fn rows_for(probes: u32) -> u32 {
    probes.div_ceil(TILES_PER_ROW).max(1)
}

pub(crate) fn slot_of(first_row: u32, index: u32) -> u32 {
    first_row * TILES_PER_ROW + index
}

#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "render-shadows"), allow(dead_code))]
pub(crate) enum Holding {
    Bake(usize),
    Nothing,
    Baking {
        shown: bool,
    },
    Pinned {
        bake: Arc<ProbeGridOrCube>,
        before: String,
    },
}

pub(crate) struct VolumeEntry {
    pub(crate) description: ProbeVolumeDescription,
    pub(crate) first_row: u32,
    pub(crate) rows: u32,
    pub(crate) holding: Holding,
    pub(crate) composed: Vec<f32>,
}

impl VolumeEntry {
    pub(crate) fn is_baking(&self) -> bool {
        matches!(self.holding, Holding::Baking { .. })
    }

    fn shown_grid(&self) -> Option<&ProbeGridBake> {
        match &self.holding {
            Holding::Bake(_) => self.description.grid(),
            Holding::Pinned { bake, .. } => bake.as_grid(),
            Holding::Nothing | Holding::Baking { .. } => None,
        }
    }

    pub(crate) fn shown(&self) -> bool {
        match self.holding {
            Holding::Bake(_) | Holding::Pinned { .. } => true,
            Holding::Nothing => false,
            Holding::Baking { shown } => shown,
        }
    }

    pub(crate) fn compose(
        &mut self,
        queue: &wgpu::Queue,
        atlas: &ProbeAtlas,
        weights: &ScenarioWeights,
    ) {
        let Some(grid) = self.shown_grid() else {
            return;
        };
        let now = layer_weights(grid, weights);
        if now == self.composed {
            return;
        }
        upload_irradiance(queue, atlas, self.first_row, grid, weights);
        self.composed = now;
    }

    pub(crate) fn gpu(&self) -> GpuProbeVolume {
        let volume = &self.description;
        let spacing = volume.spacing();
        GpuProbeVolume {
            world_to_local: box_world_to_local(volume.position, volume.rotation),
            extent: (volume.size * 0.5).extend(volume.blend_distance).to_array(),
            grid: [
                volume.resolution[0] as f32,
                volume.resolution[1] as f32,
                volume.resolution[2] as f32,
                volume.intensity,
            ],
            params: [
                slot_of(self.first_row, 0) as f32,
                volume.normal_bias,
                volume.view_bias,
                if volume.sky_occlusion { 1.0 } else { 0.0 },
            ],
            spacing: spacing.extend(volume.priority as f32).to_array(),
        }
    }
}

pub(crate) struct ProbeVolumes {
    pub(crate) atlas: ProbeAtlas,
    pub(crate) entries: Vec<VolumeEntry>,
    pub(crate) pending: RefCell<Option<Vec<ProbeVolumeDescription>>>,
    pub(crate) scenario_weights: RefCell<ScenarioWeights>,
    pub(crate) cells: ProbeCells,
}

impl ProbeVolumes {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            atlas: ProbeAtlas::new(device, 4),
            entries: Vec::new(),
            pending: RefCell::new(None),
            scenario_weights: RefCell::new(ScenarioWeights::default()),
            cells: ProbeCells::new(device),
        }
    }

    pub(crate) fn entry(&self, id: u64) -> Option<&VolumeEntry> {
        self.entries
            .iter()
            .find(|entry| entry.description.id == id && !entry.is_baking())
    }

    pub(crate) fn baking_entry(&self, id: u64) -> Option<&VolumeEntry> {
        self.entries
            .iter()
            .find(|entry| entry.description.id == id && entry.is_baking())
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn baking_entry_mut(&mut self, id: u64) -> Option<&mut VolumeEntry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.description.id == id && entry.is_baking())
    }

    pub(crate) fn allocate(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rows: u32,
    ) -> Option<(u32, bool)> {
        let mut taken: Vec<(u32, u32)> = self
            .entries
            .iter()
            .map(|entry| (entry.first_row, entry.rows))
            .collect();
        taken.sort_unstable();
        let mut cursor = 0;
        for (first, length) in &taken {
            if first.saturating_sub(cursor) >= rows {
                return Some((cursor, false));
            }
            cursor = cursor.max(first + length);
        }
        if self.atlas.rows.saturating_sub(cursor) >= rows {
            return Some((cursor, false));
        }
        let used: u32 = taken.iter().map(|(_, length)| length).sum();
        if used + rows > MAX_ROWS {
            return None;
        }
        let grown = ProbeAtlas::new(device, (used + rows).next_power_of_two().clamp(4, MAX_ROWS));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("probe_atlas_grow"),
        });
        self.entries.sort_by_key(|entry| entry.first_row);
        let mut next = 0;
        for entry in &mut self.entries {
            self.atlas
                .copy_rows(&mut encoder, &grown, entry.first_row, next, entry.rows);
            entry.first_row = next;
            next += entry.rows;
        }
        queue.submit(std::iter::once(encoder.finish()));
        self.atlas = grown;
        Some((next, true))
    }

    pub(crate) fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        volumes: Vec<ProbeVolumeDescription>,
        baking: Option<u64>,
        weights: &ScenarioWeights,
    ) -> bool {
        self.entries.retain(|entry| {
            Some(entry.description.id) == baking
                || volumes
                    .iter()
                    .any(|volume| volume.id == entry.description.id)
        });
        let mut replaced = false;
        for volume in volumes {
            let rows = rows_for(volume.probe_count());
            let identity = volume
                .grid()
                .map(|grid| grid as *const ProbeGridBake as usize);
            let baking_this = Some(volume.id) == baking;
            if baking_this {
                continue;
            }
            let position = self
                .entries
                .iter()
                .position(|entry| entry.description.id == volume.id && !entry.is_baking());
            let index = match position {
                Some(index) if self.entries[index].rows == rows => index,
                _ => {
                    if let Some(index) = position {
                        self.entries.remove(index);
                    }
                    let Some((first_row, grew)) = self.allocate(device, queue, rows) else {
                        tracing::warn!(
                            "Probe atlases full; LightProbeVolume {} not shown",
                            volume.id
                        );
                        continue;
                    };
                    replaced |= grew;
                    self.entries.push(VolumeEntry {
                        description: volume.clone(),
                        first_row,
                        rows,
                        holding: Holding::Nothing,
                        composed: Vec::new(),
                    });
                    self.entries.len() - 1
                }
            };
            let entry = &mut self.entries[index];
            let resized = entry.description.resolution != volume.resolution;
            if let Holding::Pinned { bake, before } = &entry.holding
                && !resized
            {
                let adopted = volume.bake.as_ref().is_some_and(|named| {
                    Arc::ptr_eq(named, bake)
                        || named.inputs() == bake.inputs()
                            && volume.grid().is_some()
                            && named.as_grid().map(|grid| grid.resolution)
                                == bake.as_grid().map(|grid| grid.resolution)
                });
                if adopted {
                    entry.holding = identity.map_or(Holding::Nothing, Holding::Bake);
                    entry.description = volume;
                    entry.compose(queue, &self.atlas, weights);
                    continue;
                }
                if volume.baked_lighting == *before {
                    entry.description = volume;
                    entry.compose(queue, &self.atlas, weights);
                    continue;
                }
            }
            entry.description = volume;
            let current = match &entry.holding {
                Holding::Bake(held) => Some(*held),
                _ => None,
            };
            if current != identity || resized {
                if let Some(grid) = entry.description.grid() {
                    upload_grid(queue, &self.atlas, entry.first_row, grid, weights);
                    entry.composed = layer_weights(grid, weights);
                }
                entry.holding = identity.map_or(Holding::Nothing, Holding::Bake);
            } else {
                entry.compose(queue, &self.atlas, weights);
            }
        }
        replaced
    }

    pub(crate) fn shown_entries(&self, camera: Vec3) -> Vec<&VolumeEntry> {
        let replaced = |entry: &VolumeEntry| {
            !entry.is_baking()
                && self.entries.iter().any(|other| {
                    other.is_baking()
                        && other.shown()
                        && other.description.id == entry.description.id
                })
        };
        let mut shown: Vec<&VolumeEntry> = self
            .entries
            .iter()
            .filter(|entry| entry.shown() && !replaced(entry))
            .collect();
        if shown.len() > MAX_PROBE_VOLUMES {
            shown.sort_by(|a, b| {
                distance_to_box(camera, &a.description)
                    .total_cmp(&distance_to_box(camera, &b.description))
            });
            shown.truncate(MAX_PROBE_VOLUMES);
        }
        shown.sort_by(|a, b| volume_order(&a.description, &b.description));
        shown
    }
}

pub(crate) fn volume_order(
    a: &ProbeVolumeDescription,
    b: &ProbeVolumeDescription,
) -> std::cmp::Ordering {
    let volume = |v: &ProbeVolumeDescription| v.size.x * v.size.y * v.size.z;
    b.priority
        .cmp(&a.priority)
        .then(volume(a).total_cmp(&volume(b)))
        .then(a.id.cmp(&b.id))
}

fn distance_to_box(point: Vec3, volume: &ProbeVolumeDescription) -> f32 {
    let local = volume.rotation.inverse() * (point - volume.position);
    (local.abs() - volume.size * 0.5).max(Vec3::ZERO).length()
}

fn layer_weights(grid: &ProbeGridBake, weights: &ScenarioWeights) -> Vec<f32> {
    grid.scenarios
        .iter()
        .map(|layer| weights.get(&layer.scenario))
        .collect()
}

pub(crate) fn grid_texels(
    grid: &ProbeGridBake,
    rows: u32,
    weights: &ScenarioWeights,
) -> [Vec<u8>; 3] {
    let composed = grid.composed_irradiance(weights);
    let count = grid.probe_count();
    let tile_texels = |tile: u32| (TILES_PER_ROW * tile) as usize;
    let mut irradiance =
        vec![0_u8; tile_texels(IRRADIANCE_TILE) * (rows * IRRADIANCE_TILE) as usize * 8];
    let mut visibility =
        vec![0_u8; tile_texels(VISIBILITY_TILE) * (rows * VISIBILITY_TILE) as usize * 8];
    let mut data = vec![0_u8; TILES_PER_ROW as usize * rows as usize * 8];
    let put = |buffer: &mut [u8], width: usize, x: usize, y: usize, texel: [u16; 4]| {
        let at = (y * width + x) * 8;
        for (channel, value) in texel.iter().enumerate() {
            buffer[at + channel * 2..at + channel * 2 + 2].copy_from_slice(&value.to_le_bytes());
        }
    };
    let irradiance_texels = (IRRADIANCE_INTERIOR * IRRADIANCE_INTERIOR) as usize;
    let visibility_texels = (VISIBILITY_INTERIOR * VISIBILITY_INTERIOR) as usize;
    for probe in 0..count {
        let column = probe % TILES_PER_ROW as usize;
        let row = probe / TILES_PER_ROW as usize;
        for (tile, interior, width, buffer) in [
            (
                IRRADIANCE_TILE,
                IRRADIANCE_INTERIOR,
                tile_texels(IRRADIANCE_TILE),
                &mut irradiance,
            ),
            (
                VISIBILITY_TILE,
                VISIBILITY_INTERIOR,
                tile_texels(VISIBILITY_TILE),
                &mut visibility,
            ),
        ] {
            for y in 0..tile {
                for x in 0..tile {
                    let (sx, sy) = border_source(x, y, interior);
                    let source = (sy * interior + sx) as usize;
                    let texel = if interior == IRRADIANCE_INTERIOR {
                        composed[probe * irradiance_texels + source]
                    } else {
                        let [mean, squared] = grid.visibility[probe * visibility_texels + source];
                        [mean, squared, 0, 0]
                    };
                    put(
                        buffer,
                        width,
                        column * tile as usize + x as usize,
                        row * tile as usize + y as usize,
                        texel,
                    );
                }
            }
        }
        let [x, y, z, valid] = grid.probes[probe];
        put(
            &mut data,
            TILES_PER_ROW as usize,
            column,
            row,
            [f16_signed(x), f16_signed(y), f16_signed(z), f16_bits(valid)],
        );
    }
    [irradiance, visibility, data]
}

#[cfg(test)]
pub(crate) fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => mantissa / 1024.0 * 2f32.powi(-14),
        _ => (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

pub(crate) fn f16_signed(value: f32) -> u16 {
    let bits = f16_bits(value.abs());
    if value < 0.0 { bits | 0x8000 } else { bits }
}

pub(crate) fn upload_grid(
    queue: &wgpu::Queue,
    atlas: &ProbeAtlas,
    first_row: u32,
    grid: &ProbeGridBake,
    weights: &ScenarioWeights,
) {
    let rows = rows_for(grid.probe_count() as u32);
    let [irradiance, visibility, data] = grid_texels(grid, rows, weights);
    write_rows(
        queue,
        [
            (&atlas.irradiance, &irradiance, IRRADIANCE_TILE),
            (&atlas.visibility, &visibility, VISIBILITY_TILE),
            (&atlas.data, &data, 1),
        ],
        first_row,
        rows,
    );
}

fn upload_irradiance(
    queue: &wgpu::Queue,
    atlas: &ProbeAtlas,
    first_row: u32,
    grid: &ProbeGridBake,
    weights: &ScenarioWeights,
) {
    let rows = rows_for(grid.probe_count() as u32);
    let composed = grid.composed_irradiance(weights);
    let width = (TILES_PER_ROW * IRRADIANCE_TILE) as usize;
    let mut bytes = vec![0_u8; width * (rows * IRRADIANCE_TILE) as usize * 8];
    let interior_texels = (IRRADIANCE_INTERIOR * IRRADIANCE_INTERIOR) as usize;
    for probe in 0..grid.probe_count() {
        let column = probe % TILES_PER_ROW as usize;
        let row = probe / TILES_PER_ROW as usize;
        for y in 0..IRRADIANCE_TILE {
            for x in 0..IRRADIANCE_TILE {
                let (sx, sy) = border_source(x, y, IRRADIANCE_INTERIOR);
                let texel =
                    composed[probe * interior_texels + (sy * IRRADIANCE_INTERIOR + sx) as usize];
                let px = column * IRRADIANCE_TILE as usize + x as usize;
                let py = row * IRRADIANCE_TILE as usize + y as usize;
                let at = (py * width + px) * 8;
                for (channel, value) in texel.iter().enumerate() {
                    bytes[at + channel * 2..at + channel * 2 + 2]
                        .copy_from_slice(&value.to_le_bytes());
                }
            }
        }
    }
    write_rows(
        queue,
        [(&atlas.irradiance, &bytes, IRRADIANCE_TILE)],
        first_row,
        rows,
    );
}

fn write_rows<const N: usize>(
    queue: &wgpu::Queue,
    textures: [(&wgpu::Texture, &Vec<u8>, u32); N],
    first_row: u32,
    rows: u32,
) {
    for (texture, bytes, tile) in textures {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: first_row * tile,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(TILES_PER_ROW * tile * 8),
                rows_per_image: Some(rows * tile),
            },
            wgpu::Extent3d {
                width: TILES_PER_ROW * tile,
                height: rows * tile,
                depth_or_array_layers: 1,
            },
        );
    }
}

impl crate::render::Gfx {
    pub fn set_light_probe_volumes(&self, volumes: Vec<ProbeVolumeDescription>) {
        *self.probe_volumes.pending.borrow_mut() = Some(volumes);
    }

    pub fn set_scenario_weights(&self, weights: ScenarioWeights) {
        *self.probe_volumes.scenario_weights.borrow_mut() = weights;
    }

    pub(crate) fn take_light_probe_volumes(&mut self) {
        let Some(volumes) = self.probe_volumes.pending.borrow_mut().take() else {
            return;
        };
        let baking = self
            .baking()
            .and_then(|(id, kind)| (kind == ComponentKind::LightProbeVolume).then_some(id));
        let weights = if self.bake.is_some() {
            ScenarioWeights::default()
        } else {
            self.probe_volumes.scenario_weights.borrow().clone()
        };
        if self
            .probe_volumes
            .update(&self.device, &self.queue, volumes, baking, &weights)
        {
            self.rebind_probe_atlases();
        }
    }

    pub(crate) fn rebind_probe_atlases(&mut self) {
        let atlas = &self.probe_volumes.atlas;
        self.camera_resources.probe_irradiance = atlas.irradiance_view.clone();
        self.camera_resources.probe_visibility = atlas.visibility_view.clone();
        self.camera_resources.probe_data = atlas.data_view.clone();
        self.rebuild_world_bind_groups();
    }

    pub(crate) fn write_light_probes(&self) {
        let camera = Vec3::from_slice(&self.frame_camera.get().camera_pos[..3]);
        let entries = self.probe_volumes.shown_entries(camera);
        let volumes: Vec<GpuProbeVolume> = entries.iter().map(|entry| entry.gpu()).collect();
        let reaches: Vec<cells::Reach> = entries
            .iter()
            .map(|entry| entry.description.world_bounds())
            .collect();
        let (reflection, reflection_reaches) = self.reflection_probes.gpu_probes_with_reach();

        let mut block = LightProbesUniform::new(&reflection, &volumes);
        let cells = &self.probe_volumes.cells;
        cells.update(&self.queue, camera, &reaches, &reflection_reaches);
        if let Some(origin) = cells.origin() {
            block.cells_origin = origin;
            block.cells_size = [cells::CELLS.x, cells::CELLS.y, cells::CELLS.z, 0];
        }
        self.queue.write_buffer(
            &self.camera_resources.probe_uniform,
            0,
            bytemuck::bytes_of(&block),
        );
        self.world_variants.update_scene(|scene| {
            scene.reflection_probes = !reflection.is_empty();
            scene.irradiance_volumes = !volumes.is_empty();
        });
    }
}
