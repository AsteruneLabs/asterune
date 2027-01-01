use std::cell::{Cell, RefCell};

use asterune_runtime::instance::object::ComponentKind;
use asterune_runtime::world::World;

use crate::assets::textures::decals;
use crate::render::buffers;
use crate::render::gfx::Gfx;
use crate::settings;

const DECAL_TEXTURE_SIZE: u32 = 512;
const DECAL_TEXTURE_LAYERS: u32 = 32;
const DECAL_TEXTURE_MIPS: u32 = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct DecalDescription {
    pub id: u64,
    pub transform: glam::Mat4,
    pub texture: String,
    pub normal_map: String,
    pub surface_map: String,
    pub color: [f32; 3],
    pub opacity: f32,
    pub angle_fade: f32,
    pub sort_order: i32,
}

pub fn decal_projectors(world: &World) -> Vec<DecalDescription> {
    world
        .instances()
        .regions(ComponentKind::DecalProjector)
        .filter_map(|(id, object, region)| {
            let decal = object
                .decal_projector()
                .filter(|decal| decal.enabled && decal.transparency < 1.0)?;
            Some(DecalDescription {
                id,
                transform: glam::Mat4::from_scale_rotation_translation(
                    region.size.max(glam::Vec3::splat(0.05)),
                    region.rotation,
                    region.position,
                ),
                texture: decal.texture.trim().to_owned(),
                normal_map: decal.normal_map.trim().to_owned(),
                surface_map: decal.surface_map.trim().to_owned(),
                color: decal.color,
                opacity: 1.0 - decal.transparency.clamp(0.0, 1.0),
                angle_fade: decal.angle_fade.clamp(0.0, 1.0),
                sort_order: decal.sort_order,
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DecalLayers {
    pub color: Option<u32>,
    pub normal: Option<u32>,
    pub surface: Option<u32>,
}

pub fn bundled_decal_companions(texture: &str) -> Option<(String, String)> {
    let name = texture.trim().strip_prefix("astasset://decals/")?;
    if name.contains('-') {
        return None;
    }
    Some((
        format!("astasset://decals/{name}-normal"),
        format!("astasset://decals/{name}-surface"),
    ))
}

pub(crate) struct DecalTextures {
    texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    layers: RefCell<Vec<Option<(String, u64)>>>,
    frame: Cell<u64>,
}

impl DecalTextures {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("decal_textures"),
            size: wgpu::Extent3d {
                width: DECAL_TEXTURE_SIZE,
                height: DECAL_TEXTURE_SIZE,
                depth_or_array_layers: DECAL_TEXTURE_LAYERS,
            },
            mip_level_count: DECAL_TEXTURE_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("decal_textures_view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Self {
            texture,
            view,
            layers: RefCell::new(vec![None; DECAL_TEXTURE_LAYERS as usize]),
            frame: Cell::new(0),
        }
    }
}

const MAX_DECALS: usize = 1024;

pub(crate) struct Decals {
    buffer: wgpu::Buffer,
    last: RefCell<Vec<[f32; 4]>>,
}

impl Decals {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let capacity = 1 + (MAX_DECALS * 2 - 1) * 2 + MAX_DECALS * 5;
        Self {
            buffer: Self::create(device, capacity),
            last: RefCell::new(Vec::new()),
        }
    }

    fn create(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        buffers::storage(device, "decals", (capacity * 16) as u64)
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }
}

fn pack_decals(decals: &[(DecalDescription, DecalLayers)]) -> Vec<[f32; 4]> {
    let bounds: Vec<(glam::Vec3, glam::Vec3)> = decals
        .iter()
        .map(|(decal, _)| {
            let corners = [-0.5f32, 0.5];
            let mut low = glam::Vec3::splat(f32::MAX);
            let mut high = glam::Vec3::splat(f32::MIN);
            for x in corners {
                for y in corners {
                    for z in corners {
                        let point = decal.transform.transform_point3(glam::Vec3::new(x, y, z));
                        low = low.min(point);
                        high = high.max(point);
                    }
                }
            }
            (low, high)
        })
        .collect();
    let mut nodes: Vec<([f32; 3], u32, [f32; 3], u32)> = Vec::new();
    let mut indices: Vec<usize> = (0..decals.len()).collect();
    if !decals.is_empty() {
        build_decal_tree(&bounds, &mut indices[..], &mut nodes);
    }
    let node_offset = 1usize;
    let decal_offset = node_offset + nodes.len() * 2;
    let mut data = Vec::with_capacity(decal_offset + decals.len() * 5);
    data.push([
        decals.len() as f32,
        nodes.len() as f32,
        node_offset as f32,
        decal_offset as f32,
    ]);
    for (low, leaf, high, escape) in &nodes {
        data.push([low[0], low[1], low[2], *leaf as f32]);
        data.push([high[0], high[1], high[2], *escape as f32]);
    }
    for (decal, layers) in decals {
        let to_decal = decal.transform.inverse();
        let rows = [to_decal.row(0), to_decal.row(1), to_decal.row(2)];
        for row in rows {
            data.push(row.to_array());
        }
        data.push([
            decal.color[0],
            decal.color[1],
            decal.color[2],
            decal.opacity,
        ]);
        let layer = |layer: Option<u32>| layer.map_or(-1.0, |layer| layer as f32);
        data.push([
            layer(layers.color),
            layer(layers.normal),
            layer(layers.surface),
            decal.angle_fade,
        ]);
    }
    data
}

fn build_decal_tree(
    bounds: &[(glam::Vec3, glam::Vec3)],
    indices: &mut [usize],
    nodes: &mut Vec<([f32; 3], u32, [f32; 3], u32)>,
) {
    let (low, high) = indices.iter().fold(
        (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN)),
        |(low, high), index| (low.min(bounds[*index].0), high.max(bounds[*index].1)),
    );
    let at = nodes.len();
    if indices.len() == 1 {
        nodes.push((
            low.to_array(),
            indices[0] as u32 + 1,
            high.to_array(),
            at as u32 + 1,
        ));
        return;
    }
    nodes.push((low.to_array(), 0, high.to_array(), 0));
    let extent = high - low;
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };
    indices.sort_by(|a, b| {
        let ca = (bounds[*a].0 + bounds[*a].1)[axis];
        let cb = (bounds[*b].0 + bounds[*b].1)[axis];
        ca.total_cmp(&cb)
    });
    let middle = indices.len() / 2;
    let (left, right) = indices.split_at_mut(middle);
    build_decal_tree(bounds, left, nodes);
    build_decal_tree(bounds, right, nodes);
    nodes[at].3 = nodes.len() as u32;
}

impl Gfx {
    pub fn decal_texture_layer(&self, source: &str) -> Option<u32> {
        let frame = self.decal_textures.frame.get();
        let mut layers = self.decal_textures.layers.borrow_mut();
        let (index, slot) = layers
            .iter_mut()
            .enumerate()
            .find(|(_, slot)| slot.as_ref().is_some_and(|(held, _)| held == source))?;
        if let Some((_, used)) = slot {
            *used = frame;
        }
        Some(index as u32)
    }

    pub fn upload_decal_texture(&self, source: &str, rgba: &[u8], size: u32) -> u32 {
        if let Some(layer) = self.decal_texture_layer(source) {
            return layer;
        }
        let frame = self.decal_textures.frame.get();
        let layer = {
            let mut layers = self.decal_textures.layers.borrow_mut();
            let index = layers
                .iter()
                .position(Option::is_none)
                .or_else(|| {
                    layers
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, slot)| slot.as_ref().map_or(0, |(_, used)| *used))
                        .map(|(index, _)| index)
                })
                .expect("the array has layers");
            layers[index] = Some((source.to_owned(), frame));
            index as u32
        };
        let Some(image) = image::RgbaImage::from_raw(size, size, rgba.to_vec()) else {
            return layer;
        };
        let mut level = if size == DECAL_TEXTURE_SIZE {
            image
        } else {
            image::imageops::resize(
                &image,
                DECAL_TEXTURE_SIZE,
                DECAL_TEXTURE_SIZE,
                image::imageops::FilterType::Triangle,
            )
        };
        for mip in 0..DECAL_TEXTURE_MIPS {
            let edge = (DECAL_TEXTURE_SIZE >> mip).max(1);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.decal_textures.texture,
                    mip_level: mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                level.as_raw(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * edge),
                    rows_per_image: Some(edge),
                },
                wgpu::Extent3d {
                    width: edge,
                    height: edge,
                    depth_or_array_layers: 1,
                },
            );
            if mip + 1 < DECAL_TEXTURE_MIPS {
                level = image::imageops::resize(
                    &level,
                    (edge / 2).max(1),
                    (edge / 2).max(1),
                    image::imageops::FilterType::Triangle,
                );
            }
        }
        layer
    }

    pub fn set_decals(&self, mut decals: Vec<(DecalDescription, DecalLayers)>) {
        self.decal_textures
            .frame
            .set(self.decal_textures.frame.get() + 1);
        let limit = (settings::current().profile().decal_limit as usize).min(MAX_DECALS);
        let camera = glam::Vec3::from_slice(&self.frame_camera.get().camera_pos[..3]);
        if decals.len() > limit {
            decals.sort_by(|(a, _), (b, _)| {
                let da = a.transform.w_axis.truncate().distance_squared(camera);
                let db = b.transform.w_axis.truncate().distance_squared(camera);
                da.total_cmp(&db)
            });
            decals.truncate(limit);
        }
        decals.retain(|(_, layers)| layers.color.is_some());
        self.world_variants
            .update_scene(|scene| scene.decals = !decals.is_empty());
        decals.sort_by(|(a, _), (b, _)| a.sort_order.cmp(&b.sort_order).then(a.id.cmp(&b.id)));
        let data = pack_decals(&decals);
        if data == *self.decals.last.borrow() {
            return;
        }
        self.queue
            .write_buffer(&self.decals.buffer, 0, bytemuck::cast_slice(&data));
        *self.decals.last.borrow_mut() = data;
    }
}

pub trait DecalImages {
    fn decal_pixels(&mut self, source: &str) -> Option<(&[u8], u32)>;
}

pub fn decal_layers_for(
    gfx: &Gfx,
    loader: &mut impl DecalImages,
    decal: &DecalDescription,
) -> DecalLayers {
    let mut layer = |source: &str| -> Option<u32> {
        if source.is_empty() {
            return None;
        }
        let key = format!("decal:{source}");
        if let Some(layer) = gfx.decal_texture_layer(&key) {
            return Some(layer);
        }
        let (rgba, size) = loader.decal_pixels(source)?;
        Some(gfx.upload_decal_texture(&key, rgba, size))
    };
    let companions = bundled_decal_companions(&decal.texture);
    let normal = if decal.normal_map.is_empty() {
        companions
            .as_ref()
            .map(|(normal, _)| normal.clone())
            .unwrap_or_default()
    } else {
        decal.normal_map.clone()
    };
    let surface = if decal.surface_map.is_empty() {
        companions
            .as_ref()
            .map(|(_, surface)| surface.clone())
            .unwrap_or_default()
    } else {
        decal.surface_map.clone()
    };
    DecalLayers {
        color: layer(&decal.texture),
        normal: layer(&normal),
        surface: layer(&surface),
    }
}

pub fn bundled_decal_layers(gfx: &Gfx, decal: &DecalDescription) -> DecalLayers {
    let layer = |source: &str| -> Option<u32> {
        let bytes = decals::builtin(source)?;
        let key = format!("decal:{source}");
        if let Some(layer) = gfx.decal_texture_layer(&key) {
            return Some(layer);
        }
        let image = image::load_from_memory(bytes).ok()?.resize_exact(
            DECAL_TEXTURE_SIZE,
            DECAL_TEXTURE_SIZE,
            image::imageops::FilterType::Triangle,
        );
        Some(gfx.upload_decal_texture(&key, image.to_rgba8().as_raw(), DECAL_TEXTURE_SIZE))
    };
    let companions = bundled_decal_companions(&decal.texture);
    DecalLayers {
        color: layer(&decal.texture),
        normal: companions.as_ref().and_then(|(normal, _)| {
            layer(if decal.normal_map.is_empty() {
                normal
            } else {
                &decal.normal_map
            })
        }),
        surface: companions.as_ref().and_then(|(_, surface)| {
            layer(if decal.surface_map.is_empty() {
                surface
            } else {
                &decal.surface_map
            })
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decal(id: u64, at: glam::Vec3, order: i32) -> (DecalDescription, DecalLayers) {
        (
            DecalDescription {
                id,
                transform: glam::Mat4::from_scale_rotation_translation(
                    glam::Vec3::splat(2.0),
                    glam::Quat::IDENTITY,
                    at,
                ),
                texture: "astasset://decals/puddle".into(),
                normal_map: String::new(),
                surface_map: String::new(),
                color: [1.0; 3],
                opacity: 1.0,
                angle_fade: 0.5,
                sort_order: order,
            },
            DecalLayers {
                color: Some(0),
                normal: Some(1),
                surface: None,
            },
        )
    }

    #[test]
    fn decal_tree_covers_decal_boxes() {
        let decals: Vec<_> = (0..9)
            .map(|i| {
                decal(
                    i,
                    glam::Vec3::new(i as f32 * 5.0, 0.0, (i % 3) as f32 * 7.0),
                    0,
                )
            })
            .collect();
        let data = pack_decals(&decals);
        let header = data[0];
        let (count, node_count, node_offset) =
            (header[0] as usize, header[1] as usize, header[2] as usize);
        assert_eq!(count, 9);
        for (index, (description, _)) in decals.iter().enumerate() {
            let point = description.transform.w_axis.truncate();
            let mut found = false;
            let mut node = 0usize;
            while node < node_count {
                let low = data[node_offset + node * 2];
                let high = data[node_offset + node * 2 + 1];
                let inside = point.x >= low[0]
                    && point.y >= low[1]
                    && point.z >= low[2]
                    && point.x <= high[0]
                    && point.y <= high[1]
                    && point.z <= high[2];
                if !inside {
                    node = high[3] as usize;
                    continue;
                }
                let leaf = low[3] as u32;
                if leaf == index as u32 + 1 {
                    found = true;
                }
                node += 1;
            }
            assert!(found, "decal {index} was not reached");
        }
    }

    #[test]
    fn bundled_decal_companion_maps() {
        assert_eq!(
            bundled_decal_companions("astasset://decals/cracks"),
            Some((
                "astasset://decals/cracks-normal".into(),
                "astasset://decals/cracks-surface".into()
            ))
        );
        assert_eq!(bundled_decal_companions("example://1"), None);
    }
}
