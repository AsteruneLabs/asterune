use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use asterune_runtime::instance::BuildIdHasher;

use crate::render::geometry::bundle::StaticInstance;
use crate::render::geometry::drawn_as::DrawnAs;
use crate::render::materials::material_variants::MaterialRows;
use crate::render::world_variants::DrawNeeds;
use crate::render::{Geometry, Gfx, GpuMesh};

struct Group {
    geometry: Rc<Geometry>,
    binding: wgpu::BindGroup,
    range: std::ops::Range<u32>,
    needs: DrawNeeds,
}

struct Bucket {
    geometry: Rc<Geometry>,
    binding: wgpu::BindGroup,
    instances: Vec<StaticInstance>,
    previous: Vec<[[f32; 4]; 4]>,
    needs: DrawNeeds,
    ids: Vec<u64>,
}

#[derive(Default)]
pub(crate) struct DynamicInstances {
    pub enabled: bool,
    buffer: Option<wgpu::Buffer>,
    previous_buffer: Option<wgpu::Buffer>,
    groups: Vec<Group>,
    data: Vec<StaticInstance>,
    previous: Vec<[[f32; 4]; 4]>,
    members: Vec<(u64, usize, u32)>,
    revisions: Vec<u64>,
    scratch_members: Vec<(u64, usize, u32)>,
    scratch_revisions: Vec<u64>,
    batched: HashSet<u64, BuildIdHasher>,
    slots: HashMap<u64, usize, BuildIdHasher>,
    layout: u64,
}

impl DynamicInstances {
    #[cfg(any(all(feature = "xr", not(target_os = "android")), test))]
    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.data.len(), self.groups.len())
    }

    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Self {
            enabled: self.enabled,
            layout: self.layout.wrapping_add(1),
            ..Self::default()
        };
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &mut Vec<&GpuMesh>,
        rows: Option<&MaterialRows>,
        drawn: DrawnAs,
    ) {
        self.group(device, queue, meshes, rows, drawn, !drawn.casts());
    }

    pub(crate) fn prepare_oit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &mut Vec<&GpuMesh>,
        rows: Option<&MaterialRows>,
    ) {
        self.group(device, queue, meshes, rows, DrawnAs::Seen, false);
    }

    fn group(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &mut Vec<&GpuMesh>,
        rows: Option<&MaterialRows>,
        drawn: DrawnAs,
        want_previous: bool,
    ) {
        if !self.enabled {
            self.groups.clear();
            self.data.clear();
            self.previous.clear();
            self.members.clear();
            self.revisions.clear();
            self.batched.clear();
            self.slots.clear();
            return;
        }
        // In id order: the list is sorted for drawing and its order
        // shifts as things move, which must not regroup everything.
        // With `rows`, parts are only grouped with parts of their shading
        // class, so each group draws with the variant it needs and no more.
        let class = |mesh: &GpuMesh| {
            rows.map_or(0, |rows| DrawNeeds::class_of_meta(mesh.draw_meta(), rows))
        };
        let mut candidates: Vec<(u64, usize, u32, u64, &GpuMesh)> = meshes
            .iter()
            .copied()
            .filter(|mesh| drawn.can_instance(mesh) && mesh.can_instance_texture())
            .map(|mesh| {
                (
                    mesh.id,
                    drawn.geometry_key(mesh),
                    class(mesh),
                    drawn.revision(mesh),
                    mesh,
                )
            })
            .collect();
        candidates.sort_unstable_by_key(|(id, ..)| *id);
        self.scratch_members.clear();
        self.scratch_revisions.clear();
        for (id, geometry, class, revision, _) in &candidates {
            self.scratch_members.push((*id, *geometry, *class));
            self.scratch_revisions.push(*revision);
        }
        if self.members == self.scratch_members {
            let mut changed = false;
            for (index, (id, .., revision, mesh)) in candidates.iter().enumerate() {
                if self.revisions[index] == *revision {
                    continue;
                }
                self.revisions[index] = *revision;
                if let Some(&slot) = self.slots.get(id)
                    && let Some((data, previous)) = drawn.instance(mesh)
                {
                    self.data[slot] = data;
                    if want_previous {
                        self.previous[slot] = previous;
                    }
                    changed = true;
                }
            }
            if changed {
                self.upload(device, queue, want_previous);
            }
            meshes.retain(|mesh| !self.batched.contains(&mesh.id));
            return;
        }
        std::mem::swap(&mut self.members, &mut self.scratch_members);
        std::mem::swap(&mut self.revisions, &mut self.scratch_revisions);
        self.layout = self.layout.wrapping_add(1);
        self.groups.clear();
        self.data.clear();
        self.previous.clear();
        self.slots.clear();
        let mut geometry_counts: HashMap<_, u32> = HashMap::with_capacity(self.members.len());
        for (_, geometry, class) in &self.members {
            *geometry_counts.entry((*geometry, *class)).or_insert(0u32) += 1;
        }
        #[expect(
            clippy::mutable_key_type,
            reason = "a TextureView hashes and compares by identity, which never changes"
        )]
        let mut indices = HashMap::with_capacity(meshes.len());
        let mut buckets: Vec<Bucket> = Vec::new();
        for mesh in meshes.iter().copied() {
            let class = class(mesh);
            if geometry_counts
                .get(&(drawn.geometry_key(mesh), class))
                .copied()
                .unwrap_or(0)
                < 2
            {
                continue;
            }
            let Some((data, previous)) = drawn.instance(mesh) else {
                continue;
            };
            let Some(binding) = mesh.instance_texture_key() else {
                continue;
            };
            let index = match indices.entry((drawn.geometry_key(mesh), binding, class)) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert((mesh, None));
                    continue;
                }
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    let (first, index) = entry.get_mut();
                    *index.get_or_insert_with(|| {
                        let (first_data, first_previous) = drawn.instance(first).unwrap();
                        buckets.push(Bucket {
                            geometry: Rc::clone(drawn.geometry(mesh)),
                            binding: mesh.bind_group().clone(),
                            instances: vec![first_data],
                            previous: vec![first_previous],
                            needs: first.draw_needs(),
                            ids: vec![first.id],
                        });
                        buckets.len() - 1
                    })
                }
            };
            let bucket = &mut buckets[index];
            bucket.instances.push(data);
            bucket.previous.push(previous);
            bucket.needs.merge(&mesh.draw_needs());
            bucket.ids.push(mesh.id);
        }
        self.batched.clear();
        for Bucket {
            geometry,
            binding,
            instances,
            previous,
            needs,
            ids,
        } in buckets
        {
            if instances.len() < 2 {
                continue;
            }
            let first = self.data.len() as u32;
            for (offset, id) in ids.iter().enumerate() {
                self.slots.insert(*id, first as usize + offset);
            }
            self.data.extend(instances);
            if want_previous {
                self.previous.extend(previous);
            }
            self.groups.push(Group {
                geometry,
                binding,
                range: first..self.data.len() as u32,
                needs,
            });
            self.batched.extend(ids);
        }
        meshes.retain(|mesh| !self.batched.contains(&mesh.id));
        self.upload(device, queue, want_previous);
    }

    pub(crate) fn draw_instanced_with<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        pipeline: &'a wgpu::RenderPipeline,
    ) {
        if self.groups.is_empty() {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(1, Some(self.buffer.as_ref().unwrap().slice(..)));
        for group in &self.groups {
            pass.set_bind_group(1, &group.binding, &[]);
            pass.set_vertex_buffer(0, Some(group.geometry.vbuf.slice(..)));
            pass.set_index_buffer(group.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..group.geometry.index_count, 0, group.range.clone());
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, include_previous: bool) {
        if self.data.is_empty() {
            return;
        }
        let grow = |buffer: &mut Option<wgpu::Buffer>, bytes: &[u8], label: &'static str| {
            if buffer
                .as_ref()
                .is_none_or(|buffer| buffer.size() < bytes.len() as u64)
            {
                *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: (bytes.len() as u64).next_power_of_two(),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            queue.write_buffer(buffer.as_ref().unwrap(), 0, bytes);
        };
        grow(
            &mut self.buffer,
            bytemuck::cast_slice(&self.data),
            "dynamic_instances",
        );
        if include_previous && !self.previous.is_empty() {
            grow(
                &mut self.previous_buffer,
                bytemuck::cast_slice(&self.previous),
                "dynamic_instances_previous",
            );
        }
    }

    #[cfg(feature = "render-shadows")]
    pub fn layout(&self) -> u64 {
        self.layout
    }

    pub(crate) fn draw(&self, gfx: &Gfx, pass: &mut wgpu::RenderPass<'_>, depth_only: bool) {
        if self.groups.is_empty() {
            return;
        }
        let frame_key = gfx.world_variants.frame_key();
        let rows = gfx.material_rows.borrow();
        pass.set_bind_group(0, &gfx.camera_bgs[gfx.active_environment.get()], &[]);
        pass.set_vertex_buffer(1, Some(self.buffer.as_ref().unwrap().slice(..)));
        if !depth_only {
            pass.set_vertex_buffer(2, Some(self.previous_buffer.as_ref().unwrap().slice(..)));
        }
        for group in &self.groups {
            pass.set_bind_group(1, &group.binding, &[]);
            if depth_only {
                pass.set_pipeline(if group.needs.alpha_mask {
                    &gfx.pipelines.static_prepass
                } else {
                    &gfx.pipelines.static_prepass_solid
                });
            } else {
                let variant = gfx.world_variants.for_draw(frame_key, &group.needs, &rows);
                pass.set_pipeline(
                    variant
                        .as_ref()
                        .map_or(&gfx.pipelines.moving_world, |(_, p)| {
                            p.moving_for(gfx.opaque_after_prepass.get())
                        }),
                );
            }
            pass.set_vertex_buffer(0, Some(group.geometry.vbuf.slice(..)));
            pass.set_index_buffer(group.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            for range in
                super::bundle::draw_ranges(group.geometry.vertex_count, group.range.len() as u32)
            {
                pass.draw_indexed(
                    0..group.geometry.index_count,
                    0,
                    group.range.start + range.start..group.range.start + range.end,
                );
            }
        }
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn encode_sun_shadow<'a>(
        &'a self,
        gfx: &'a Gfx,
        encoder: &mut wgpu::RenderBundleEncoder<'a>,
        cascade: usize,
    ) {
        if self.groups.is_empty() {
            return;
        }
        encoder.set_bind_group(0, &gfx.sun_shadows.camera_bgs[cascade], &[]);
        encoder.set_vertex_buffer(1, Some(self.buffer.as_ref().unwrap().slice(..)));
        let mut last_masked: Option<bool> = None;
        for group in &self.groups {
            let masked = group.needs.alpha_mask;
            if last_masked != Some(masked) {
                encoder.set_pipeline(if masked {
                    &gfx.shadow_pipelines.static_sun
                } else {
                    &gfx.shadow_pipelines.static_sun_solid
                });
                last_masked = Some(masked);
            }
            encoder.set_bind_group(1, &group.binding, &[]);
            encoder.set_vertex_buffer(0, Some(group.geometry.vbuf.slice(..)));
            encoder.set_index_buffer(group.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            for range in
                super::bundle::draw_ranges(group.geometry.vertex_count, group.range.len() as u32)
            {
                encoder.draw_indexed(
                    0..group.geometry.index_count,
                    0,
                    group.range.start + range.start..group.range.start + range.end,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
