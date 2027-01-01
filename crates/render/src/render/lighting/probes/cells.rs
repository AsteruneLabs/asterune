use std::cell::Cell;

use glam::{IVec3, UVec3, Vec3};

pub(crate) const CELLS: UVec3 = UVec3::new(32, 16, 32);
pub(crate) const CELL_SIZE: f32 = 4.48;

pub(crate) struct ProbeCells {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    #[cfg_attr(not(feature = "render-shadows"), allow(dead_code))]
    pub(crate) empty_view: wgpu::TextureView,
    corner: Cell<Option<IVec3>>,
    key: Cell<u64>,
}

fn texture(device: &wgpu::Device, size: UVec3, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: size.z,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rg32Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

pub(crate) type Reach = (Vec3, Vec3);

impl ProbeCells {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let grid = texture(device, CELLS, "probe_cells");
        let empty = texture(device, UVec3::ONE, "probe_cells_empty");
        Self {
            view: grid.create_view(&Default::default()),
            empty_view: empty.create_view(&Default::default()),
            texture: grid,
            corner: Cell::new(None),
            key: Cell::new(0),
        }
    }

    pub(crate) fn origin(&self) -> Option<[f32; 4]> {
        self.corner
            .get()
            .map(|corner| (corner.as_vec3() * CELL_SIZE).extend(CELL_SIZE).to_array())
    }

    pub(crate) fn update(
        &self,
        queue: &wgpu::Queue,
        camera: Vec3,
        volumes: &[Reach],
        reflection: &[Reach],
    ) {
        let corner = (camera / CELL_SIZE).floor().as_ivec3() - (CELLS / 2).as_ivec3();
        let key = [volumes, reflection]
            .iter()
            .flat_map(|list| list.iter())
            .flat_map(|(min, max)| min.to_array().into_iter().chain(max.to_array()))
            .fold(
                (volumes.len() as u64) << 32 | reflection.len() as u64,
                |hash, value| (hash ^ u64::from(value.to_bits())).wrapping_mul(0x100_0000_01b3),
            );
        if self.corner.get() == Some(corner) && self.key.get() == key {
            return;
        }
        self.corner.set(Some(corner));
        self.key.set(key);
        let cells = cell_masks(corner, volumes, reflection);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&cells),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(CELLS.x * 8),
                rows_per_image: Some(CELLS.y),
            },
            wgpu::Extent3d {
                width: CELLS.x,
                height: CELLS.y,
                depth_or_array_layers: CELLS.z,
            },
        );
    }
}

pub(crate) fn cell_masks(corner: IVec3, volumes: &[Reach], reflection: &[Reach]) -> Vec<[u32; 2]> {
    let mut cells = vec![[0_u32; 2]; (CELLS.x * CELLS.y * CELLS.z) as usize];
    for (channel, list) in [volumes, reflection].into_iter().enumerate() {
        for (bit, (min, max)) in list.iter().enumerate().take(32) {
            let low = ((*min / CELL_SIZE).floor().as_ivec3() - corner).max(IVec3::ZERO);
            let high = ((*max / CELL_SIZE).floor().as_ivec3() - corner).min(CELLS.as_ivec3() - 1);
            if low.cmpgt(high).any() {
                continue;
            }
            for z in low.z..=high.z {
                for y in low.y..=high.y {
                    for x in low.x..=high.x {
                        let index = ((z as u32 * CELLS.y + y as u32) * CELLS.x + x as u32) as usize;
                        cells[index][channel] |= 1 << bit;
                    }
                }
            }
        }
    }
    cells
}
