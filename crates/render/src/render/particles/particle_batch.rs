use std::rc::Rc;

use crate::render::bind;
#[cfg(feature = "particles")]
use crate::render::effects;
#[cfg(feature = "particles")]
use crate::render::effects::BlendMode;
#[cfg(feature = "particles")]
use crate::render::geometry::bundle::StaticInstance;
use crate::render::geometry::mesh::Geometry;
use crate::render::gfx::Gfx;
use crate::render::pipelines::create_texture;
use crate::render::uniforms::ModelUniforms;

pub struct ParticleBatcher {
    #[cfg(feature = "particles")]
    pub(crate) quad: Rc<Geometry>,
    pub(super) textures: std::collections::HashMap<u32, wgpu::BindGroup>,
    #[cfg(feature = "particles")]
    pub(crate) batches: Vec<ParticleBatch>,
    #[cfg(feature = "particles")]
    slots: std::collections::HashMap<(u32, usize), usize>,
    #[cfg(feature = "particles")]
    last_slot: Option<((u32, usize), usize)>,
    #[cfg(feature = "particles")]
    pub(crate) ordered: OrderedParticles,
    #[cfg(feature = "particles")]
    meshes: std::collections::HashMap<u32, Rc<Geometry>>,
    #[cfg(feature = "particles")]
    pub(crate) mesh_batches: Vec<MeshParticleBatch>,
}

#[cfg(feature = "particles")]
pub(crate) struct MeshParticleBatch {
    pub(crate) texture: u32,
    pub(crate) mesh: u32,
    pub(crate) shadow: bool,
    pub(crate) instances: Vec<StaticInstance>,
    bounds: Option<(glam::Vec3, glam::Vec3)>,
    buffer: Option<wgpu::Buffer>,
    capacity: usize,
}

#[cfg(feature = "particles")]
impl MeshParticleBatch {
    fn casts_near(
        &self,
        position: glam::Vec3,
        range: f32,
        frustum: Option<crate::render::scene::Frustum>,
    ) -> bool {
        let Some((min, max)) = self
            .bounds
            .filter(|_| self.shadow && !self.instances.is_empty())
        else {
            return false;
        };
        let center = (min + max) * 0.5;
        let radius = (max - min).length() * 0.5;
        center.distance_squared(position) <= (range + radius).powi(2)
            && frustum.is_none_or(|frustum| {
                frustum.intersects(crate::render::scene::BoundingSphere { center, radius })
            })
    }
}

#[cfg(feature = "particles")]
pub(crate) struct ParticleBatch {
    pub(crate) texture: u32,
    pub(crate) blend: effects::BlendMode,
    pub(crate) instances: Vec<StaticInstance>,
    buffer: Option<wgpu::Buffer>,
    capacity: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg(feature = "particles")]
pub(crate) struct ParticleRun {
    texture: u32,
    blend: effects::BlendMode,
    range: std::ops::Range<u32>,
}

#[derive(Default)]
#[cfg(feature = "particles")]
pub(crate) struct OrderedParticles {
    instances: Vec<StaticInstance>,
    pub(crate) tags: Vec<(u32, effects::BlendMode)>,
    sort_keys: Vec<ParticleSortKey>,
    sort_scratch: Vec<ParticleSortKey>,
    sorted: Vec<StaticInstance>,
    sorted_tags: Vec<(u32, effects::BlendMode)>,
    pub(crate) runs: Vec<ParticleRun>,
    buffer: Option<wgpu::Buffer>,
    capacity: usize,
}

#[derive(Clone, Copy, Default)]
#[cfg(feature = "particles")]
struct ParticleSortKey {
    depth: u32,
    index: u32,
}

#[cfg(feature = "particles")]
fn sort_particle_keys(
    instances: &[StaticInstance],
    keys: &mut Vec<ParticleSortKey>,
    scratch: &mut Vec<ParticleSortKey>,
) {
    keys.clear();
    keys.extend(
        instances
            .iter()
            .enumerate()
            .map(|(index, instance)| ParticleSortKey {
                depth: {
                    let bits = instance.sort_depth().to_bits();
                    if bits & 0x8000_0000 != 0 {
                        bits
                    } else {
                        !(bits ^ 0x8000_0000)
                    }
                },
                index: index as u32,
            }),
    );
    if keys.len() < 256 {
        keys.sort_unstable_by_key(|key| key.depth);
    } else {
        scratch.resize(keys.len(), ParticleSortKey::default());
        for shift in [0, 8, 16, 24] {
            let mut offsets = [0usize; 256];
            for key in keys.iter() {
                offsets[((key.depth >> shift) & 255) as usize] += 1;
            }
            let mut start = 0;
            for offset in &mut offsets {
                let count = *offset;
                *offset = start;
                start += count;
            }
            for key in keys.iter() {
                let offset = &mut offsets[((key.depth >> shift) & 255) as usize];
                scratch[*offset] = *key;
                *offset += 1;
            }
            std::mem::swap(keys, scratch);
        }
    }
}

#[cfg(test)]
#[cfg(feature = "particles")]
fn sort_particle_instances(
    instances: &mut Vec<StaticInstance>,
    keys: &mut Vec<ParticleSortKey>,
    scratch: &mut Vec<ParticleSortKey>,
    sorted: &mut Vec<StaticInstance>,
) {
    sort_particle_keys(instances, keys, scratch);
    sorted.clear();
    sorted.extend(keys.iter().map(|key| instances[key.index as usize]));
    std::mem::swap(instances, sorted);
}

#[cfg(feature = "particles")]
impl OrderedParticles {
    fn clear(&mut self) {
        self.instances.clear();
        self.tags.clear();
        self.runs.clear();
    }

    fn sort(&mut self) {
        sort_particle_keys(&self.instances, &mut self.sort_keys, &mut self.sort_scratch);
        self.sorted.clear();
        self.sorted_tags.clear();
        for key in &self.sort_keys {
            self.sorted.push(self.instances[key.index as usize]);
            self.sorted_tags.push(self.tags[key.index as usize]);
        }
        std::mem::swap(&mut self.instances, &mut self.sorted);
        std::mem::swap(&mut self.tags, &mut self.sorted_tags);
        self.runs.clear();
        for (index, &(texture, blend)) in self.tags.iter().enumerate() {
            let index = index as u32;
            match self.runs.last_mut() {
                Some(run) if run.texture == texture && run.blend == blend => {
                    run.range.end = index + 1
                }
                _ => self.runs.push(ParticleRun {
                    texture,
                    blend,
                    range: index..index + 1,
                }),
            }
        }
    }
}

impl ParticleBatcher {
    #[cfg_attr(not(feature = "particles"), allow(unused_variables))]
    pub fn new(quad: Rc<Geometry>) -> Self {
        Self {
            #[cfg(feature = "particles")]
            quad,
            textures: std::collections::HashMap::new(),
            #[cfg(feature = "particles")]
            batches: Vec::new(),
            #[cfg(feature = "particles")]
            slots: std::collections::HashMap::new(),
            #[cfg(feature = "particles")]
            last_slot: None,
            #[cfg(feature = "particles")]
            ordered: OrderedParticles::default(),
            #[cfg(feature = "particles")]
            meshes: std::collections::HashMap::new(),
            #[cfg(feature = "particles")]
            mesh_batches: Vec::new(),
        }
    }

    #[cfg(feature = "particles")]
    pub fn has_mesh(&self, key: u32) -> bool {
        self.meshes.contains_key(&key)
    }

    #[cfg(feature = "particles")]
    pub fn insert_mesh(&mut self, key: u32, geometry: Rc<Geometry>) {
        self.meshes.insert(key, geometry);
    }

    #[cfg(feature = "particles")]
    pub fn forget_meshes<'a>(&mut self, keys: impl IntoIterator<Item = &'a u32>) {
        for key in keys {
            self.meshes.remove(key);
        }
        self.mesh_batches
            .retain(|batch| self.meshes.contains_key(&batch.mesh));
    }

    #[cfg(feature = "particles")]
    pub fn mesh_shape(&self, key: u32) -> Option<(u32, glam::Vec3, f32)> {
        let mesh = self.meshes.get(&key)?;
        let (center, radius) = mesh.local_sphere();
        Some((mesh.index_count, center, radius))
    }

    #[cfg(feature = "particles")]
    pub(crate) fn mesh(&self, key: u32) -> Option<&Rc<Geometry>> {
        self.meshes.get(&key)
    }

    #[cfg(feature = "particles")]
    pub(crate) fn texture(&self, key: u32) -> Option<&wgpu::BindGroup> {
        self.textures.get(&key)
    }

    #[cfg(feature = "particles")]
    pub fn push_mesh(&mut self, texture: u32, mesh: u32, shadow: bool, instance: StaticInstance) {
        let sphere = self.meshes.get(&mesh).map(|geometry| {
            let model = instance.model_matrix();
            let (center, radius) = geometry.local_sphere();
            let scale = model
                .x_axis
                .truncate()
                .length()
                .max(model.y_axis.truncate().length())
                .max(model.z_axis.truncate().length());
            (model.transform_point3(center), radius * scale)
        });
        let batch = match self.mesh_batches.iter().position(|batch| {
            batch.texture == texture && batch.mesh == mesh && batch.shadow == shadow
        }) {
            Some(index) => &mut self.mesh_batches[index],
            None => {
                self.mesh_batches.push(MeshParticleBatch {
                    texture,
                    mesh,
                    shadow,
                    instances: Vec::new(),
                    bounds: None,
                    buffer: None,
                    capacity: 0,
                });
                self.mesh_batches.last_mut().expect("just pushed")
            }
        };
        if let Some((center, radius)) = sphere {
            let extent = glam::Vec3::splat(radius);
            let (low, high) = (center - extent, center + extent);
            batch.bounds = Some(match batch.bounds {
                Some((min, max)) => (min.min(low), max.max(high)),
                None => (low, high),
            });
        }
        batch.instances.push(instance);
    }

    #[cfg(feature = "particles")]
    pub(crate) fn mesh_shadow_bounds(
        &self,
    ) -> impl Iterator<Item = crate::render::scene::BoundingSphere> + '_ {
        self.mesh_batches
            .iter()
            .filter(|batch| batch.shadow && !batch.instances.is_empty())
            .filter_map(|batch| batch.bounds)
            .map(|(min, max)| crate::render::scene::BoundingSphere {
                center: (min + max) * 0.5,
                radius: (max - min).length() * 0.5,
            })
    }

    #[cfg(feature = "particles")]
    pub(crate) fn mesh_shadows_near(
        &self,
        position: glam::Vec3,
        range: f32,
        frustum: Option<crate::render::scene::Frustum>,
    ) -> bool {
        self.mesh_batches
            .iter()
            .any(|batch| batch.casts_near(position, range, frustum))
    }

    pub fn has_texture(&self, key: u32) -> bool {
        self.textures.contains_key(&key)
    }

    pub fn forget_textures<'a>(&mut self, keys: impl IntoIterator<Item = &'a u32>) {
        for key in keys {
            self.textures.remove(key);
        }
        #[cfg(feature = "particles")]
        self.forget_batches();
    }

    #[cfg(feature = "particles")]
    fn forget_batches(&mut self) {
        self.batches
            .retain(|batch| self.textures.contains_key(&batch.texture));
        self.slots = self
            .batches
            .iter()
            .enumerate()
            .map(|(slot, batch)| ((batch.texture, batch.blend.index()), slot))
            .collect();
        self.last_slot = None;
        self.ordered.clear();
    }

    pub fn insert_texture(&mut self, gfx: &Gfx, key: u32, rgba: &[u8], size: u32) {
        if self.textures.contains_key(&key) {
            return;
        }
        self.textures
            .insert(key, gfx.create_particle_bind_group(rgba, size));
    }

    #[cfg(feature = "particles")]
    pub fn begin(&mut self) {
        for batch in &mut self.batches {
            batch.instances.clear();
        }
        for batch in &mut self.mesh_batches {
            batch.instances.clear();
            batch.bounds = None;
        }
        self.ordered.clear();
    }

    #[cfg(feature = "particles")]
    pub fn push(&mut self, texture: u32, blend: effects::BlendMode, instance: StaticInstance) {
        if blend.is_order_dependent() {
            self.ordered.instances.push(instance);
            self.ordered.tags.push((texture, blend));
            return;
        }
        let key = (texture, blend.index());
        if let Some((previous, slot)) = self.last_slot
            && previous == key
        {
            self.batches[slot].instances.push(instance);
            return;
        }
        let slot = *self.slots.entry(key).or_insert_with(|| {
            self.batches.push(ParticleBatch {
                texture,
                blend,
                instances: Vec::new(),
                buffer: None,
                capacity: 0,
            });
            self.batches.len() - 1
        });
        self.last_slot = Some((key, slot));
        self.batches[slot].instances.push(instance);
    }

    #[cfg(feature = "particles")]
    pub fn upload(&mut self, gfx: &Gfx) {
        for batch in self
            .mesh_batches
            .iter_mut()
            .filter(|batch| !batch.instances.is_empty())
        {
            upload_instances(
                gfx,
                &batch.instances,
                &mut batch.buffer,
                &mut batch.capacity,
            );
        }
        for batch in &mut self.batches {
            if batch.instances.is_empty() {
                continue;
            }
            upload_instances(
                gfx,
                &batch.instances,
                &mut batch.buffer,
                &mut batch.capacity,
            );
        }
        if !self.ordered.instances.is_empty() {
            self.ordered.sort();
            upload_instances(
                gfx,
                &self.ordered.instances,
                &mut self.ordered.buffer,
                &mut self.ordered.capacity,
            );
        }
    }

    #[cfg(feature = "particles")]
    pub fn instance_count(&self) -> usize {
        self.batches
            .iter()
            .map(|batch| batch.instances.len())
            .sum::<usize>()
            + self.ordered.instances.len()
            + self
                .mesh_batches
                .iter()
                .map(|batch| batch.instances.len())
                .sum::<usize>()
    }

    #[cfg(feature = "particles")]
    pub(crate) fn has_mesh_draws(&self) -> bool {
        self.mesh_batches
            .iter()
            .any(|batch| !batch.instances.is_empty())
    }

    #[cfg(feature = "particles")]
    pub(crate) fn drawable(
        &self,
    ) -> impl Iterator<
        Item = (
            &wgpu::BindGroup,
            &wgpu::Buffer,
            std::ops::Range<u32>,
            effects::BlendMode,
        ),
    > {
        let ordered = self.ordered.runs.iter().filter_map(move |run| {
            let bind_group = self.textures.get(&run.texture)?;
            let buffer = self.ordered.buffer.as_ref()?;
            Some((bind_group, buffer, run.range.clone(), run.blend))
        });
        let batched = self.batches.iter().filter_map(move |batch| {
            if batch.instances.is_empty() {
                return None;
            }
            let bind_group = self.textures.get(&batch.texture)?;
            let buffer = batch.buffer.as_ref()?;
            Some((
                bind_group,
                buffer,
                0..batch.instances.len() as u32,
                batch.blend,
            ))
        });
        ordered.chain(batched)
    }
}

#[cfg(feature = "particles")]
fn upload_instances(
    gfx: &Gfx,
    instances: &[StaticInstance],
    buffer: &mut Option<wgpu::Buffer>,
    capacity: &mut usize,
) {
    if *capacity < instances.len() {
        *capacity = instances.len().next_power_of_two();
        *buffer = Some(gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle_instances"),
            size: (*capacity * std::mem::size_of::<StaticInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    let buffer = buffer.as_ref().expect("capacity implies a buffer");
    gfx.queue
        .write_buffer(buffer, 0, bytemuck::cast_slice(instances));
}

impl Gfx {
    fn create_particle_bind_group(&self, rgba: &[u8], size: u32) -> wgpu::BindGroup {
        let view = create_texture(&self.device, &self.queue, rgba, size);
        let uniforms = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle_unused_model_uniform"),
            size: std::mem::size_of::<ModelUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particle_texture_bg"),
            layout: &self.model_bgl,
            entries: &[
                bind::buffer(0, &uniforms),
                bind::view(1, &view),
                bind::sampler(2, &self.sampler_clamp),
                bind::view(3, &self.flat_normal_view),
                bind::view(4, &self.white_texture_view),
                bind::view(5, &self.white_texture_view),
                bind::view(6, &self.no_previous_positions_view),
            ],
        })
    }

    #[cfg(feature = "particles")]
    pub(crate) fn draw_particle_batches<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
    ) {
        self.draw_particle_batches_where(pass, batcher, |_| true);
    }

    #[cfg(feature = "particles")]
    pub(crate) fn draw_particle_batches_where<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
        keep: impl Fn(BlendMode) -> bool,
    ) {
        let mut bound: Option<usize> = None;
        for (bind_group, buffer, range, blend) in batcher.drawable() {
            if !keep(blend) {
                continue;
            }
            if bound != Some(blend.index()) {
                pass.set_pipeline(&self.pipelines.particle_instanced[blend.index()]);
                bound = Some(blend.index());
            }
            pass.set_bind_group(1, bind_group, &[]);
            pass.set_vertex_buffer(0, Some(batcher.quad.vbuf.slice(..)));
            pass.set_vertex_buffer(1, Some(buffer.slice(..)));
            pass.set_index_buffer(batcher.quad.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..batcher.quad.index_count, 0, range);
        }
    }

    #[cfg(feature = "particles")]
    pub(crate) fn draw_mesh_particles<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
    ) {
        let mut bound = false;
        for batch in &batcher.mesh_batches {
            let (Some(buffer), Some(texture), Some(mesh)) = (
                batch.buffer.as_ref(),
                batcher.textures.get(&batch.texture),
                batcher.meshes.get(&batch.mesh),
            ) else {
                continue;
            };
            if batch.instances.is_empty() {
                continue;
            }
            if !bound {
                pass.set_pipeline(&self.pipelines.particle_mesh);
                bound = true;
            }
            pass.set_bind_group(1, texture, &[]);
            pass.set_vertex_buffer(0, Some(mesh.vbuf.slice(..)));
            pass.set_vertex_buffer(1, Some(buffer.slice(..)));
            pass.set_index_buffer(mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..batch.instances.len() as u32);
        }
    }

    #[cfg(feature = "particles")]
    pub(crate) fn draw_mesh_particle_shadows<'a>(
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
        pipeline: &'a wgpu::RenderPipeline,
        light: Option<(glam::Vec3, f32, Option<crate::render::scene::Frustum>)>,
    ) {
        let mut bound = false;
        for batch in &batcher.mesh_batches {
            let (Some(buffer), Some(mesh)) =
                (batch.buffer.as_ref(), batcher.meshes.get(&batch.mesh))
            else {
                continue;
            };
            if batch.instances.is_empty() || !batch.shadow {
                continue;
            }
            if let Some((position, range, frustum)) = light
                && !batch.casts_near(position, range, frustum)
            {
                continue;
            }
            if !bound {
                pass.set_pipeline(pipeline);
                bound = true;
            }
            pass.set_vertex_buffer(0, Some(mesh.vbuf.slice(..)));
            pass.set_vertex_buffer(1, Some(buffer.slice(..)));
            pass.set_index_buffer(mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..batch.instances.len() as u32);
        }
    }

    #[cfg(feature = "particles")]
    pub(crate) fn draw_particle_glow<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
    ) {
        pass.set_pipeline(&self.glow.static_source_pipeline);
        for (bind_group, buffer, range, _) in batcher.drawable() {
            pass.set_bind_group(1, bind_group, &[]);
            pass.set_vertex_buffer(0, Some(batcher.quad.vbuf.slice(..)));
            pass.set_vertex_buffer(1, Some(buffer.slice(..)));
            pass.set_index_buffer(batcher.quad.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..batcher.quad.index_count, 0, range);
        }
    }
}

#[cfg(all(test, feature = "particles"))]
mod tests {
    use super::*;

    #[test]
    fn indirect_sort_preserves_order() {
        let mut keys = Vec::new();
        let mut sorted = Vec::new();
        let mut scratch = Vec::new();
        for count in [0, 1, 8192, 17, 16384, 0] {
            let mut instances: Vec<_> = (0..count)
                .map(|i| {
                    StaticInstance::particle(
                        glam::Mat4::from_translation(glam::Vec3::new(i as f32, 2.0, 3.0)),
                        [i as f32, 0.5, 0.2, 0.8],
                        5,
                        ((i * 7919) % 1024) as f32,
                        glam::Vec3::ZERO,
                    )
                })
                .collect();
            let mut expected: Vec<Vec<u8>> = instances
                .iter()
                .map(|v| bytemuck::bytes_of(v).to_vec())
                .collect();
            sort_particle_instances(&mut instances, &mut keys, &mut scratch, &mut sorted);
            assert!(
                instances
                    .windows(2)
                    .all(|p| p[0].sort_depth() >= p[1].sort_depth())
            );
            let mut actual: Vec<Vec<u8>> = instances
                .iter()
                .map(|v| bytemuck::bytes_of(v).to_vec())
                .collect();
            actual.sort();
            expected.sort();
            assert_eq!(
                actual, expected,
                "sorting cannot drop or modify a billboard"
            );
        }
    }

    #[test]
    fn sprites_sorted_across_sheets() {
        let alpha = effects::BlendMode::Alpha;
        for first in [1_u32, 2] {
            let second = 3 - first;
            let mut ordered = OrderedParticles::default();
            for (texture, depth) in [
                (first, 1.0),
                (first, 5.0),
                (second, 3.0),
                (second, 8.0),
                (first, 4.0),
            ] {
                ordered.instances.push(StaticInstance::particle(
                    glam::Mat4::IDENTITY,
                    [1.0; 4],
                    5,
                    depth,
                    glam::Vec3::ZERO,
                ));
                ordered.tags.push((texture, alpha));
            }
            ordered.sort();
            let depths: Vec<f32> = ordered
                .instances
                .iter()
                .map(StaticInstance::sort_depth)
                .collect();
            assert_eq!(depths, [8.0, 5.0, 4.0, 3.0, 1.0]);
            assert_eq!(
                ordered.runs,
                vec![
                    ParticleRun {
                        texture: second,
                        blend: alpha,
                        range: 0..1
                    },
                    ParticleRun {
                        texture: first,
                        blend: alpha,
                        range: 1..3
                    },
                    ParticleRun {
                        texture: second,
                        blend: alpha,
                        range: 3..4
                    },
                    ParticleRun {
                        texture: first,
                        blend: alpha,
                        range: 4..5
                    },
                ]
            );
        }
    }

    #[test]
    fn particle_depth_sort_total_order() {
        let mut state = 17u32;
        let mut depths: Vec<_> = (0..10_000)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                f32::from_bits(state)
            })
            .collect();
        depths.extend([0.0, -0.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN]);
        for count in [depths.len(), 255, 256, 0] {
            let mut instances: Vec<_> = depths[..count]
                .iter()
                .map(|&depth| {
                    StaticInstance::particle(
                        glam::Mat4::IDENTITY,
                        [1.0; 4],
                        0,
                        depth,
                        glam::Vec3::ZERO,
                    )
                })
                .collect();
            let mut expected = depths[..count].to_vec();
            expected.sort_unstable_by(|a, b| b.total_cmp(a));
            sort_particle_instances(
                &mut instances,
                &mut Vec::new(),
                &mut Vec::new(),
                &mut Vec::new(),
            );
            assert_eq!(
                instances
                    .iter()
                    .map(|i| i.sort_depth().to_bits())
                    .collect::<Vec<_>>(),
                expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
        }
    }
}
