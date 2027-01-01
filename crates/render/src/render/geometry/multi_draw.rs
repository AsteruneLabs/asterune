use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use asterune_runtime::instance::BuildIdHasher;

use super::drawn_as::DrawnAs;
use crate::render::materials::material_variants::MaterialRows;
use crate::render::world_variants::DrawNeeds;
use crate::render::{Geometry, Gfx, GpuMesh};

#[derive(Clone)]
struct Region {
    source: Weak<Geometry>,
    vertices: wgpu::Buffer,
    vertex: u32,
    index: u32,
    index_bytes: u64,
}

#[derive(Default)]
pub(crate) struct GeometryArena {
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    vertex_bytes: u64,
    index_bytes: u64,
    regions: HashMap<usize, Region>,
    placed: HashMap<wgpu::Buffer, u32>,
    generation: u64,
}

fn arena_budget(device: wgpu::DeviceType) -> u64 {
    let mebibytes = match device {
        _ if cfg!(target_os = "android") => 16,
        wgpu::DeviceType::DiscreteGpu => 256,
        _ => 128,
    };
    mebibytes << 20
}

fn arena_size(bytes: u64, limit: u64) -> u64 {
    (bytes + bytes / 4)
        .min(limit)
        .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        .max(wgpu::COPY_BUFFER_ALIGNMENT)
}

impl GeometryArena {
    pub(crate) fn collect(&mut self) {
        let before = self.regions.len();
        let mut live_indices = 0;
        self.regions.retain(|_, region| {
            if region.source.strong_count() == 0 {
                return false;
            }
            live_indices += region.index_bytes;
            true
        });
        if self.regions.len() < before {
            #[expect(
                clippy::mutable_key_type,
                reason = "a Buffer hashes and compares by identity"
            )]
            let live: HashSet<&wgpu::Buffer> = self
                .regions
                .values()
                .map(|region| &region.vertices)
                .collect();
            self.placed.retain(|buffer, _| live.contains(buffer));
        }
        let live_vertices: u64 = self.placed.keys().map(wgpu::Buffer::size).sum();
        if before > 0
            && (self.regions.is_empty()
                || live_vertices < self.vertex_bytes / 2
                || live_indices < self.index_bytes / 2)
        {
            let generation = self.generation.wrapping_add(1);
            *self = Self {
                generation,
                ..Default::default()
            };
        }
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn region(&self, geometry: &Rc<Geometry>) -> (u32, u32) {
        let region = &self.regions[&(Rc::as_ptr(geometry) as usize)];
        (region.vertex, region.index)
    }

    pub(super) fn buffers(&self) -> Option<(&wgpu::Buffer, &wgpu::Buffer)> {
        self.vertices.as_ref().zip(self.indices.as_ref())
    }

    pub(crate) fn reserved_bytes(&self) -> u64 {
        self.vertices.as_ref().map_or(0, wgpu::Buffer::size)
            + self.indices.as_ref().map_or(0, wgpu::Buffer::size)
    }

    pub(super) fn ensure(&mut self, gfx: &Gfx, meshes: &[&GpuMesh], drawn: DrawnAs) -> bool {
        let mut seen = HashSet::new();
        let missing: Vec<_> = meshes
            .iter()
            .map(|mesh| drawn.geometry(mesh))
            .filter(|geometry| {
                let key = Rc::as_ptr(geometry) as usize;
                !self.regions.contains_key(&key) && seen.insert(key)
            })
            .collect();
        if missing.is_empty() {
            return true;
        }
        #[expect(
            clippy::mutable_key_type,
            reason = "a Buffer hashes and compares by identity"
        )]
        let mut unplaced = HashSet::new();
        let vertex_bytes = self.vertex_bytes
            + missing
                .iter()
                .filter(|g| !self.placed.contains_key(&g.vbuf) && unplaced.insert(&g.vbuf))
                .map(|g| g.vbuf.size())
                .sum::<u64>();
        let index_bytes = self.index_bytes + missing.iter().map(|g| g.ibuf.size()).sum::<u64>();
        // Optional acceleration must not make a large or low-memory scene fail
        // device validation. Such scenes retain the individual rendering path.
        let limit = gfx
            .device
            .limits()
            .max_buffer_size
            .min(arena_budget(gfx.device.adapter_info().device_type));
        if vertex_bytes > limit || index_bytes > limit {
            return false;
        }
        let mut encoder = gfx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("geometry_arena_upload"),
            });
        let grow = |buffer: &mut Option<wgpu::Buffer>,
                    bytes: u64,
                    used: u64,
                    usage: wgpu::BufferUsages,
                    encoder: &mut wgpu::CommandEncoder,
                    label| {
            if buffer.as_ref().is_some_and(|buffer| buffer.size() >= bytes) {
                return;
            }
            let next = gfx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: arena_size(bytes, limit),
                usage: usage | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if let Some(old) = buffer.take()
                && used > 0
            {
                encoder.copy_buffer_to_buffer(&old, 0, &next, 0, used);
            }
            *buffer = Some(next);
        };
        grow(
            &mut self.vertices,
            vertex_bytes,
            self.vertex_bytes,
            wgpu::BufferUsages::VERTEX,
            &mut encoder,
            "geometry_arena_vertices",
        );
        grow(
            &mut self.indices,
            index_bytes,
            self.index_bytes,
            wgpu::BufferUsages::INDEX,
            &mut encoder,
            "geometry_arena_indices",
        );
        for geometry in missing {
            let vertex = match self.placed.get(&geometry.vbuf) {
                Some(vertex) => *vertex,
                None => {
                    encoder.copy_buffer_to_buffer(
                        &geometry.vbuf,
                        0,
                        self.vertices.as_ref().unwrap(),
                        self.vertex_bytes,
                        geometry.vbuf.size(),
                    );
                    let size = std::mem::size_of::<crate::mesh::Vertex>() as u64;
                    let vertex = (self.vertex_bytes / size) as u32;
                    self.vertex_bytes += geometry.vbuf.size();
                    self.placed.insert(geometry.vbuf.clone(), vertex);
                    vertex
                }
            };
            encoder.copy_buffer_to_buffer(
                &geometry.ibuf,
                0,
                self.indices.as_ref().unwrap(),
                self.index_bytes,
                geometry.ibuf.size(),
            );
            self.regions.insert(
                Rc::as_ptr(geometry) as usize,
                Region {
                    source: Rc::downgrade(geometry),
                    vertices: geometry.vbuf.clone(),
                    vertex,
                    index: (self.index_bytes / 4) as u32,
                    index_bytes: geometry.ibuf.size(),
                },
            );
            self.index_bytes += geometry.ibuf.size();
        }
        gfx.queue.submit([encoder.finish()]);
        true
    }
}

struct Group {
    binding: wgpu::BindGroup,
    commands: std::ops::Range<u32>,
    needs: DrawNeeds,
    glows: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Command {
    indices: u32,
    instances: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

#[derive(Default)]
pub(crate) struct MultiDrawMeshes {
    pub(crate) enabled: bool,
    groups: Vec<Group>,
    models: Option<wgpu::Buffer>,
    previous: Option<wgpu::Buffer>,
    commands: Option<wgpu::Buffer>,
    members: Vec<(u64, usize, u32, u64)>,
    slots: Vec<(u32, u32)>,
    group_keys: Vec<Option<(wgpu::TextureView, bool, usize)>>,
    batched: HashSet<u64, BuildIdHasher>,
    blanked: Vec<bool>,
    blanked_count: usize,
    wanted: u64,
    steady: u32,
    overlaid: bool,
    generation: u64,
    #[cfg(feature = "render-shadows")]
    sun_prepared: Option<(u64, u64, bool)>,
    #[cfg(test)]
    prepare_calls: usize,
    #[cfg(test)]
    patches: usize,
    #[cfg(test)]
    overlays: usize,
}

const STEADY_FRAMES: u32 = 3;

fn members_hash(members: &[(u64, usize, u32, u64)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    members.hash(&mut hasher);
    hasher.finish()
}

fn write_instance(
    gfx: &Gfx,
    models: &wgpu::Buffer,
    previous: &wgpu::Buffer,
    slot: u32,
    model: &super::bundle::StaticInstance,
    last: &[[f32; 4]; 4],
) {
    gfx.queue.write_buffer(
        models,
        u64::from(slot) * std::mem::size_of_val(model) as u64,
        bytemuck::bytes_of(model),
    );
    gfx.queue.write_buffer(
        previous,
        u64::from(slot) * std::mem::size_of_val(last) as u64,
        bytemuck::bytes_of(last),
    );
}

fn blank_instances(gfx: &Gfx, models: &wgpu::Buffer, previous: &wgpu::Buffer, slots: &[u32]) {
    let model_size = std::mem::size_of::<super::bundle::StaticInstance>() as u64;
    let last_size = std::mem::size_of::<[[f32; 4]; 4]>() as u64;
    let mut start = 0;
    while start < slots.len() {
        let mut end = start + 1;
        while end < slots.len() && slots[end] == slots[end - 1] + 1 {
            end += 1;
        }
        let count = (end - start) as u64;
        let first = u64::from(slots[start]);
        gfx.queue.write_buffer(
            models,
            first * model_size,
            &vec![0u8; (count * model_size) as usize],
        );
        gfx.queue.write_buffer(
            previous,
            first * last_size,
            &vec![0u8; (count * last_size) as usize],
        );
        start = end;
    }
}

impl MultiDrawMeshes {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Default::default()
        }
    }

    pub(crate) fn active(&self) -> bool {
        !self.groups.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::new(self.enabled);
    }

    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        if !self.active() {
            return (0, 0, 0);
        }
        (
            self.members.len(),
            self.groups.len(),
            self.groups.last().unwrap().commands.end as usize,
        )
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn contains(&self, mesh: &GpuMesh) -> bool {
        self.batched.contains(&mesh.id)
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn prepare_sun(
        &mut self,
        gfx: &Gfx,
        stationary: &[&GpuMesh],
        inside: &[u32],
        members: u64,
        drawn: DrawnAs,
    ) {
        let key = (
            members,
            gfx.geometry_arena.borrow().generation,
            self.enabled,
        );
        if self.sun_prepared == Some(key) && !self.overlaid {
            return;
        }
        let mut stationary: Vec<&GpuMesh> = inside
            .iter()
            .map(|index| stationary[*index as usize])
            .collect();
        self.prepare_inner(gfx, &mut stationary, None, drawn);
        self.sun_prepared = Some(key);
    }

    pub(crate) fn prepare(
        &mut self,
        gfx: &Gfx,
        opaque: &mut Vec<&GpuMesh>,
        rows: Option<&MaterialRows>,
    ) {
        self.prepare_inner(gfx, opaque, rows, DrawnAs::Seen);
    }

    fn prepare_inner(
        &mut self,
        gfx: &Gfx,
        opaque: &mut Vec<&GpuMesh>,
        rows: Option<&MaterialRows>,
        drawn: DrawnAs,
    ) {
        let collapse_solid_textures = drawn.casts();
        #[cfg(feature = "render-shadows")]
        {
            self.sun_prepared = None;
        }
        #[cfg(test)]
        {
            self.prepare_calls += 1;
        }
        let supported = gfx.gpu_cull.is_some()
            && gfx
                .device
                .features()
                .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE);
        if !self.enabled || !supported {
            self.groups.clear();
            self.members.clear();
            self.batched.clear();
            return;
        }
        let mut meshes: Vec<_> = opaque
            .iter()
            .copied()
            .filter(|mesh| {
                let geometry = drawn.geometry(mesh);
                mesh.static_shadow
                    && geometry.index_count > 0
                    && mesh.can_instance_texture()
                    && drawn.can_instance_with_neon(mesh)
                    && geometry.vbuf.usage().contains(wgpu::BufferUsages::COPY_SRC)
                    && geometry.ibuf.usage().contains(wgpu::BufferUsages::COPY_SRC)
            })
            .collect();
        if meshes.len() < 128 {
            self.groups.clear();
            self.members.clear();
            self.batched.clear();
            return;
        }
        let class = |mesh: &GpuMesh| {
            rows.map_or_else(
                || u32::from(collapse_solid_textures && mesh.draw_needs().alpha_mask),
                |rows| DrawNeeds::class_of_meta(mesh.draw_meta(), rows),
            )
        };
        let mut keyed: Vec<(u64, &GpuMesh)> = meshes.iter().map(|mesh| (mesh.id, *mesh)).collect();
        keyed.sort_unstable_by_key(|(id, _)| *id);
        meshes.clear();
        meshes.extend(keyed.into_iter().map(|(_, mesh)| mesh));
        let members: Vec<_> = meshes
            .iter()
            .map(|mesh| {
                (
                    mesh.id,
                    drawn.geometry_key(mesh),
                    class(mesh),
                    drawn.revision(mesh),
                )
            })
            .collect();
        let mut arena = gfx.geometry_arena.borrow_mut();
        if self.members == members && self.generation == arena.generation && self.blanked_count == 0
        {
            opaque.retain(|mesh| !self.batched.contains(&mesh.id));
            return;
        }
        if self.generation == arena.generation
            && self.blanked_count == 0
            && self.patch(gfx, &meshes, &members, drawn)
        {
            #[cfg(test)]
            {
                self.patches += 1;
            }
            self.members = members;
            opaque.retain(|mesh| !self.batched.contains(&mesh.id));
            return;
        }
        if self.generation == arena.generation && !self.groups.is_empty() {
            let wanted = members_hash(&members);
            if wanted == self.wanted {
                self.steady = self.steady.saturating_add(1);
            } else {
                self.wanted = wanted;
                self.steady = 0;
            }
            let frame = gfx.frame_serial.get();
            let may_build =
                self.steady >= STEADY_FRAMES && gfx.multi_draw_rebuilt_at.get() != frame;
            if !may_build && self.overlay(gfx, &meshes, &members, drawn) {
                #[cfg(test)]
                {
                    self.overlays += 1;
                }
                self.overlaid = true;
                opaque.retain(|mesh| !self.batched.contains(&mesh.id));
                return;
            }
        }
        gfx.multi_draw_rebuilt_at.set(gfx.frame_serial.get());
        self.blanked = vec![false; members.len()];
        self.blanked_count = 0;
        self.steady = 0;
        self.wanted = 0;
        self.overlaid = false;
        if !arena.ensure(gfx, &meshes, drawn) {
            self.groups.clear();
            self.members.clear();
            self.batched.clear();
            return;
        }
        self.generation = arena.generation;
        self.members = members;
        self.groups.clear();
        self.batched.clear();
        #[expect(
            clippy::mutable_key_type,
            reason = "texture views hash by immutable identity"
        )]
        let mut groups = HashMap::new();
        let mut buckets: Vec<Vec<&GpuMesh>> = Vec::new();
        self.group_keys.clear();
        for mesh in &meshes {
            let tex_key = if collapse_solid_textures && !mesh.draw_needs().alpha_mask {
                None
            } else {
                Some(mesh.instance_texture_key().unwrap())
            };
            let key = (tex_key, class(mesh));
            let index = *groups.entry(key.clone()).or_insert_with(|| {
                buckets.push(Vec::new());
                self.group_keys.push(key.0);
                buckets.len() - 1
            });
            buckets[index].push(mesh);
        }
        let mut slot_of: HashMap<u64, (u32, u32), BuildIdHasher> = HashMap::default();
        let mut models = Vec::new();
        let mut previous = Vec::new();
        let mut commands = Vec::new();
        for (group, mut bucket) in buckets.into_iter().enumerate() {
            bucket.sort_unstable_by_key(|mesh| (drawn.geometry_key(mesh), mesh.id));
            let binding = if self.group_keys[group].is_none() {
                gfx.static_model_bg.clone()
            } else {
                bucket[0].bind_group().clone()
            };
            let mut needs = bucket[0].draw_needs();
            let glows = bucket.iter().any(|mesh| mesh.is_neon());
            let first = commands.len() as u32;
            let mut at = 0;
            while at < bucket.len() {
                let geometry = drawn.geometry(bucket[at]);
                let mut end = at + 1;
                while end < bucket.len() && Rc::ptr_eq(drawn.geometry(bucket[end]), geometry) {
                    end += 1;
                }
                let first_instance = models.len() as u32;
                for mesh in &bucket[at..end] {
                    let (model, last) = drawn.instance_with_neon(mesh).unwrap();
                    slot_of.insert(mesh.id, (models.len() as u32, group as u32));
                    models.push(model);
                    previous.push(last);
                    self.batched.insert(mesh.id);
                    needs.merge(&mesh.draw_needs());
                }
                let region = &arena.regions[&(Rc::as_ptr(geometry) as usize)];
                for range in super::bundle::draw_ranges(geometry.vertex_count, (end - at) as u32) {
                    commands.push(Command {
                        indices: geometry.index_count,
                        instances: range.end - range.start,
                        first_index: region.index,
                        base_vertex: region.vertex as i32,
                        first_instance: first_instance + range.start,
                    });
                }
                at = end;
            }
            self.groups.push(Group {
                binding,
                commands: first..commands.len() as u32,
                needs,
                glows,
            });
        }
        self.slots = meshes.iter().map(|mesh| slot_of[&mesh.id]).collect();
        upload(
            gfx,
            &mut self.models,
            bytemuck::cast_slice(&models),
            wgpu::BufferUsages::VERTEX,
            "multi_draw_models",
        );
        upload(
            gfx,
            &mut self.previous,
            bytemuck::cast_slice(&previous),
            wgpu::BufferUsages::VERTEX,
            "multi_draw_previous",
        );
        upload(
            gfx,
            &mut self.commands,
            bytemuck::cast_slice(&commands),
            wgpu::BufferUsages::INDIRECT,
            "multi_draw_commands",
        );
        opaque.retain(|mesh| !self.batched.contains(&mesh.id));
    }

    fn overlay(
        &mut self,
        gfx: &Gfx,
        meshes: &[&GpuMesh],
        members: &[(u64, usize, u32, u64)],
        drawn: DrawnAs,
    ) -> bool {
        if self.blanked.len() != self.members.len() || self.slots.len() != self.members.len() {
            return false;
        }
        let (Some(models), Some(previous)) = (&self.models, &self.previous) else {
            return false;
        };
        let mut kept = 0usize;
        let mut at = 0usize;
        let mut blank = Vec::new();
        for index in 0..self.members.len() {
            let held = self.members[index];
            while at < members.len() && members[at].0 < held.0 {
                at += 1;
            }
            let matched = at < members.len() && members[at].0 == held.0;
            let mut keep = matched
                && !self.blanked[index]
                && (members[at].1, members[at].2) == (held.1, held.2);
            if keep && members[at].3 != held.3 {
                let (slot, group) = self.slots[index];
                match self.rewrite(meshes[at], group, drawn) {
                    Some((model, last)) => {
                        write_instance(gfx, models, previous, slot, &model, &last);
                        self.members[index].3 = members[at].3;
                    }
                    None => keep = false,
                }
            }
            if keep {
                kept += 1;
            } else if !self.blanked[index] {
                blank.push(self.slots[index].0);
                self.blanked[index] = true;
                self.blanked_count += 1;
                self.batched.remove(&held.0);
            }
            if matched {
                at += 1;
            }
        }
        blank.sort_unstable();
        blank_instances(gfx, models, previous, &blank);
        kept * 2 >= members.len()
    }

    fn rewrite(
        &self,
        mesh: &GpuMesh,
        group: u32,
        drawn: DrawnAs,
    ) -> Option<(super::bundle::StaticInstance, [[f32; 4]; 4])> {
        let held = self.groups.get(group as usize)?;
        let needs = mesh.draw_needs();
        let same_texture = match self.group_keys.get(group as usize) {
            Some(None) => !needs.alpha_mask,
            Some(Some(held_key)) => mesh.instance_texture_key().as_ref() == Some(held_key),
            None => false,
        };
        let covered = needs
            .materials
            .iter()
            .all(|material| held.needs.materials.contains(material))
            && (!needs.surface_maps || held.needs.surface_maps)
            && (!needs.alpha_mask || held.needs.alpha_mask);
        let glow_held = !mesh.is_neon() || held.glows;
        drawn
            .instance_with_neon(mesh)
            .filter(|_| same_texture && covered && glow_held)
    }

    fn patch(
        &self,
        gfx: &Gfx,
        meshes: &[&GpuMesh],
        members: &[(u64, usize, u32, u64)],
        drawn: DrawnAs,
    ) -> bool {
        if self.groups.is_empty()
            || self.members.len() != members.len()
            || self.slots.len() != members.len()
        {
            return false;
        }
        let mut changed = Vec::new();
        for (index, (old, new)) in self.members.iter().zip(members).enumerate() {
            if (old.0, old.1, old.2) != (new.0, new.1, new.2) {
                return false;
            }
            if old.3 != new.3 {
                changed.push(index);
            }
        }
        if changed.len() > members.len() / 4 {
            return false;
        }
        let mut writes = Vec::with_capacity(changed.len());
        for index in changed {
            let mesh = meshes[index];
            let (slot, group) = self.slots[index];
            let needs = mesh.draw_needs();
            let same_texture = match self.group_keys.get(group as usize) {
                Some(None) => !needs.alpha_mask,
                Some(Some(held_key)) => mesh.instance_texture_key().as_ref() == Some(held_key),
                None => false,
            };
            let covered = self.groups.get(group as usize).is_some_and(|held| {
                needs
                    .materials
                    .iter()
                    .all(|material| held.needs.materials.contains(material))
                    && (!needs.surface_maps || held.needs.surface_maps)
                    && (!needs.alpha_mask || held.needs.alpha_mask)
            });
            let glow_held = !mesh.is_neon()
                || self
                    .groups
                    .get(group as usize)
                    .is_some_and(|held| held.glows);
            let Some(instance) = drawn
                .instance_with_neon(mesh)
                .filter(|_| same_texture && covered && glow_held)
            else {
                return false;
            };
            writes.push((slot, instance));
        }
        let (Some(models), Some(previous)) = (&self.models, &self.previous) else {
            return false;
        };
        for (slot, (model, last)) in writes {
            gfx.queue.write_buffer(
                models,
                u64::from(slot) * std::mem::size_of_val(&model) as u64,
                bytemuck::bytes_of(&model),
            );
            gfx.queue.write_buffer(
                previous,
                u64::from(slot) * std::mem::size_of_val(&last) as u64,
                bytemuck::bytes_of(&last),
            );
        }
        true
    }

    pub(crate) fn glows(&self) -> bool {
        self.groups.iter().any(|group| group.glows)
    }

    pub(crate) fn draw_glow(
        &self,
        gfx: &Gfx,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
    ) {
        if !self.glows() {
            return;
        }
        let arena = gfx.geometry_arena.borrow();
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &gfx.camera_bgs[gfx.active_environment.get()], &[]);
        pass.set_vertex_buffer(0, Some(arena.vertices.as_ref().unwrap().slice(..)));
        pass.set_index_buffer(
            arena.indices.as_ref().unwrap().slice(..),
            wgpu::IndexFormat::Uint32,
        );
        pass.set_vertex_buffer(1, Some(self.models.as_ref().unwrap().slice(..)));
        for group in self.groups.iter().filter(|group| group.glows) {
            pass.set_bind_group(1, &group.binding, &[]);
            pass.multi_draw_indexed_indirect(
                self.commands.as_ref().unwrap(),
                u64::from(group.commands.start) * std::mem::size_of::<Command>() as u64,
                group.commands.end - group.commands.start,
            );
        }
    }

    pub(crate) fn draw_with(
        &self,
        gfx: &Gfx,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        camera: &wgpu::BindGroup,
    ) {
        if !self.active() {
            return;
        }
        pass.set_pipeline(pipeline);
        self.draw_groups(gfx, pass, camera);
    }

    pub(crate) fn draw_groups(
        &self,
        gfx: &Gfx,
        pass: &mut wgpu::RenderPass<'_>,
        camera: &wgpu::BindGroup,
    ) {
        if !self.active() {
            return;
        }
        let arena = gfx.geometry_arena.borrow();
        pass.set_bind_group(0, camera, &[]);
        pass.set_vertex_buffer(0, Some(arena.vertices.as_ref().unwrap().slice(..)));
        pass.set_index_buffer(
            arena.indices.as_ref().unwrap().slice(..),
            wgpu::IndexFormat::Uint32,
        );
        pass.set_vertex_buffer(1, Some(self.models.as_ref().unwrap().slice(..)));
        for group in &self.groups {
            pass.set_bind_group(1, &group.binding, &[]);
            pass.multi_draw_indexed_indirect(
                self.commands.as_ref().unwrap(),
                u64::from(group.commands.start) * std::mem::size_of::<Command>() as u64,
                group.commands.end - group.commands.start,
            );
        }
    }

    pub(crate) fn draw(&self, gfx: &Gfx, pass: &mut wgpu::RenderPass<'_>, depth_only: bool) {
        self.draw_pass(gfx, pass, depth_only, None);
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn draw_sun(&self, gfx: &Gfx, pass: &mut wgpu::RenderPass<'_>, cascade: usize) {
        self.draw_pass(gfx, pass, true, Some(cascade));
    }

    fn draw_pass(
        &self,
        gfx: &Gfx,
        pass: &mut wgpu::RenderPass<'_>,
        depth_only: bool,
        cascade: Option<usize>,
    ) {
        if !self.active() {
            return;
        }
        let arena = gfx.geometry_arena.borrow();
        let camera = match cascade {
            #[cfg(feature = "render-shadows")]
            Some(cascade) => &gfx.sun_shadows.camera_bgs[cascade],
            _ => &gfx.camera_bgs[gfx.active_environment.get()],
        };
        pass.set_bind_group(0, camera, &[]);
        pass.set_vertex_buffer(0, Some(arena.vertices.as_ref().unwrap().slice(..)));
        pass.set_index_buffer(
            arena.indices.as_ref().unwrap().slice(..),
            wgpu::IndexFormat::Uint32,
        );
        pass.set_vertex_buffer(1, Some(self.models.as_ref().unwrap().slice(..)));
        if !depth_only {
            pass.set_vertex_buffer(2, Some(self.previous.as_ref().unwrap().slice(..)));
        }
        let frame_key = gfx.world_variants.frame_key();
        let rows = gfx.material_rows.borrow();
        for group in &self.groups {
            pass.set_bind_group(1, &group.binding, &[]);
            if cascade.is_some() {
                #[cfg(feature = "render-shadows")]
                pass.set_pipeline(if group.needs.alpha_mask {
                    &gfx.shadow_pipelines.static_sun
                } else {
                    &gfx.shadow_pipelines.static_sun_solid
                });
            } else if depth_only {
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
                        .map_or(&gfx.pipelines.moving_world, |(_, pipelines)| {
                            pipelines.moving_for(gfx.opaque_after_prepass.get())
                        }),
                );
            }
            pass.multi_draw_indexed_indirect(
                self.commands.as_ref().unwrap(),
                u64::from(group.commands.start) * std::mem::size_of::<Command>() as u64,
                group.commands.end - group.commands.start,
            );
        }
    }
}

fn upload(
    gfx: &Gfx,
    buffer: &mut Option<wgpu::Buffer>,
    data: &[u8],
    usage: wgpu::BufferUsages,
    label: &str,
) {
    if buffer
        .as_ref()
        .is_none_or(|buffer| buffer.size() < data.len() as u64)
    {
        *buffer = Some(gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (data.len().max(4) as u64).next_power_of_two(),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    gfx.queue.write_buffer(buffer.as_ref().unwrap(), 0, data);
}

#[cfg(test)]
mod tests;
