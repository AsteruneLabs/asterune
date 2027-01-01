use std::collections::HashMap;
use std::rc::{Rc, Weak};

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::bundle::StaticInstance;
use super::drawn_as::DrawnAs;
use crate::mesh::pieces::Piece;
use crate::render::geometry::gpu_cull::GpuCull;
use crate::render::gfx::pipeline_cache;
use crate::render::layout;
use crate::render::materials::material_variants::MaterialRows;
use crate::render::scene::{BoundingSphere, Frustum};
use crate::render::shaders::Wgsl;
use crate::render::world_variants::DrawNeeds;
use crate::render::{Geometry, Gfx, GpuMesh, SurfaceBinding, bind, buffers};

const STILL_CULL_SHADER: Wgsl = Wgsl::new(|| wgsl!("still_cull"));

pub(crate) const LEAST_MESHES: usize = 128;

const RETRY_FRAMES: u64 = 600;

const COMMAND_BYTES: u64 = 20;
const FREE: u64 = u64::MAX;

/// The lists the cull writes, each holding every group's draws. Must match
/// `still_cull.wgsl`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum List {
    Early = 0,
    Late = 1,
    Visible = 2,
}

const LISTS: u64 = 3;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    viewport: [f32; 4],
    pyramid: [u32; 4],
    counts: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Item {
    low: [f32; 3],
    group: u32,
    high: [f32; 3],
    indices: u32,
    first_index: u32,
    base_vertex: u32,
    radius: f32,
    row: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Command {
    indices: u32,
    instances: u32,
    first_index: u32,
    base_vertex: u32,
    first_instance: u32,
}

struct Member {
    id: u64,
    geometry: Weak<Geometry>,
    revision: u64,
    group: u32,
    neon: bool,
    stamp: u32,
    items: std::ops::Range<u32>,
}

type GroupKey = ((wgpu::TextureView, bool, usize), u32);

struct Group {
    key: GroupKey,
    _maps: Option<Rc<SurfaceBinding>>,
    binding: wgpu::BindGroup,
    needs: DrawNeeds,
    live: u32,
    neon: u32,
    draws: u32,
    first: u32,
    room: u32,
    low: glam::Vec3,
    high: glam::Vec3,
}

struct Rows {
    models: wgpu::Buffer,
    previous: wgpu::Buffer,
    slots: usize,
}

struct Items {
    items: wgpu::Buffer,
    found: wgpu::Buffer,
    slots: usize,
}

struct Lists {
    draws: wgpu::Buffer,
    counts: wgpu::Buffer,
    first: wgpu::Buffer,
}

#[derive(Default)]
pub(crate) struct StillMeshes {
    members: Vec<Member>,
    free: Vec<u32>,
    live: usize,
    stamp: u32,
    items: Vec<Item>,
    free_items: HashMap<u32, Vec<u32>>,
    dirty_items: Vec<u32>,
    models: Vec<StaticInstance>,
    previous: Vec<[[f32; 4]; 4]>,
    dirty: Vec<u32>,
    groups: Vec<Option<Group>>,
    group_of: HashMap<GroupKey, u32>,
    room: u32,
    regroup: bool,
    rows: Option<Rows>,
    item_rows: Option<Items>,
    lists: Option<Lists>,
    bind_group: Option<wgpu::BindGroup>,
    order: Vec<u32>,
    arena_generation: u64,
    material_revision: u64,
    refused_until: Option<u64>,
    #[cfg(test)]
    pub(crate) written: usize,
}

pub(crate) fn holds(mesh: &GpuMesh) -> bool {
    mesh.static_shadow
        && mesh.geometry.index_count > 0
        && mesh.geometry.local_box().is_some()
        && mesh.can_instance_texture()
        && DrawnAs::Seen.can_instance_with_neon(mesh)
}

impl StillMeshes {
    pub(crate) fn may_hold(&self, frame: u64) -> bool {
        self.refused_until.is_none_or(|until| frame >= until)
    }

    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        (self.live, self.group_of.len(), self.live)
    }

    pub(crate) fn clear(&mut self) {
        if !self.members.is_empty() {
            *self = Self {
                rows: self.rows.take(),
                item_rows: self.item_rows.take(),
                refused_until: self.refused_until,
                ..Default::default()
            };
        }
    }

    pub(crate) fn sync(
        &mut self,
        gfx: &Gfx,
        meshes: &[&GpuMesh],
        materials: &MaterialRows,
    ) -> bool {
        let mut arena = gfx.geometry_arena.borrow_mut();
        if self.arena_generation != arena.generation() {
            self.clear();
            self.arena_generation = arena.generation();
        }
        let same_materials = self.material_revision == materials.revision();
        self.material_revision = materials.revision();
        self.stamp = self.stamp.wrapping_add(1);
        let mut changed: Vec<&GpuMesh> = Vec::new();
        let mut kept = 0;
        for mesh in meshes {
            mesh.settle(gfx);
            if let Some(member) = self.members.get_mut(mesh.still_slot.get() as usize)
                && member.id == mesh.id
            {
                member.stamp = self.stamp;
                kept += 1;
                if same_materials
                    && member.revision == mesh.shadow_revision.get()
                    && std::ptr::eq(member.geometry.as_ptr(), Rc::as_ptr(&mesh.geometry))
                {
                    continue;
                }
            }
            changed.push(mesh);
        }
        if kept != self.live {
            for slot in 0..self.members.len() {
                let member = &self.members[slot];
                if member.id != FREE && member.stamp != self.stamp {
                    self.release(slot as u32);
                }
            }
        }
        if !changed.is_empty() {
            if !arena.ensure(gfx, &changed, DrawnAs::Seen) {
                self.clear();
                self.refused_until = Some(gfx.frame_serial.get() + RETRY_FRAMES);
                return false;
            }
            for mesh in changed {
                let region = arena.region(&mesh.geometry);
                self.place(mesh, region, materials);
            }
        }
        self.refused_until = None;
        self.flush(gfx);
        true
    }

    fn place(&mut self, mesh: &GpuMesh, region: (u32, u32), materials: &MaterialRows) {
        let key = (
            mesh.instance_texture_key().expect("held meshes have one"),
            DrawNeeds::class_of_meta(mesh.draw_meta(), materials),
        );
        let neon = mesh.is_neon();
        let held = mesh.still_slot.get();
        let slot = if self
            .members
            .get(held as usize)
            .is_some_and(|member| member.id == mesh.id)
        {
            self.leave_group(held);
            held
        } else {
            self.live += 1;
            self.free.pop().unwrap_or_else(|| {
                self.members.push(Member {
                    id: FREE,
                    geometry: Weak::new(),
                    revision: 0,
                    group: 0,
                    neon: false,
                    stamp: 0,
                    items: 0..0,
                });
                self.models.push(StaticInstance::zeroed());
                self.previous.push([[0.0; 4]; 4]);
                self.members.len() as u32 - 1
            })
        };
        mesh.still_slot.set(slot);
        let items = self.place_items(mesh, slot, region);
        let group = self.join_group(mesh, key, neon, items.len() as u32);
        for item in &mut self.items[items.start as usize..items.end as usize] {
            item.group = group;
        }
        let at = slot as usize;
        self.members[at] = Member {
            id: mesh.id,
            geometry: Rc::downgrade(&mesh.geometry),
            revision: mesh.shadow_revision.get(),
            group,
            neon,
            stamp: self.stamp,
            items,
        };
        let (model, previous) = DrawnAs::Seen
            .instance_with_neon(mesh)
            .expect("held meshes have one");
        self.models[at] = model;
        self.previous[at] = previous;
        self.dirty.push(slot);
    }

    fn place_items(
        &mut self,
        mesh: &GpuMesh,
        slot: u32,
        (base_vertex, first_index): (u32, u32),
    ) -> std::ops::Range<u32> {
        let geometry = &mesh.geometry;
        let (low, high) = geometry.local_box().expect("held meshes have one");
        let whole = [Piece {
            first: 0,
            indices: geometry.index_count,
            low,
            high,
        }];
        let pieces = match geometry.pieces() {
            [] => &whole[..],
            pieces => pieces,
        };
        let count = pieces.len() as u32;
        let first = self
            .free_items
            .get_mut(&count)
            .and_then(Vec::pop)
            .unwrap_or_else(|| {
                let first = self.items.len() as u32;
                self.items
                    .resize(self.items.len() + pieces.len(), Item::default());
                first
            });
        let radius = geometry.local_sphere().1;
        let middle = (low + high) * 0.5;
        for (at, piece) in pieces.iter().enumerate() {
            let aside = ((piece.low + piece.high) * 0.5).distance(middle);
            self.items[first as usize + at] = Item {
                low: piece.low.to_array(),
                group: 0,
                high: piece.high.to_array(),
                indices: piece.indices,
                first_index: first_index + piece.first,
                base_vertex,
                radius: radius + aside,
                row: slot,
            };
        }
        let items = first..first + count;
        self.dirty_items.extend(items.clone());
        items
    }

    fn join_group(&mut self, mesh: &GpuMesh, key: GroupKey, neon: bool, draws: u32) -> u32 {
        let index = match self.group_of.get(&key) {
            Some(index) => *index,
            None => {
                let group = Group {
                    key: key.clone(),
                    _maps: mesh.surface_residency.clone(),
                    binding: mesh.bind_group().clone(),
                    needs: mesh.draw_needs(),
                    live: 0,
                    neon: 0,
                    draws: 0,
                    first: 0,
                    room: 0,
                    low: glam::Vec3::INFINITY,
                    high: glam::Vec3::NEG_INFINITY,
                };
                let index = match self.groups.iter().position(Option::is_none) {
                    Some(index) => {
                        self.groups[index] = Some(group);
                        index
                    }
                    None => {
                        self.groups.push(Some(group));
                        self.groups.len() - 1
                    }
                } as u32;
                self.group_of.insert(key, index);
                index
            }
        };
        let group = self.groups[index as usize].as_mut().expect("just found");
        group.needs.merge(&mesh.draw_needs());
        group.live += 1;
        group.neon += u32::from(neon);
        group.draws += draws;
        let (center, radius) = mesh.world_sphere();
        group.low = group.low.min(center - radius);
        group.high = group.high.max(center + radius);
        self.regroup |= group.draws > group.room;
        index
    }

    fn leave_group(&mut self, slot: u32) {
        let member = &mut self.members[slot as usize];
        let (group, neon) = (member.group, member.neon);
        let items = std::mem::take(&mut member.items);
        let draws = items.len() as u32;
        for item in &mut self.items[items.start as usize..items.end as usize] {
            item.indices = 0;
        }
        self.free_items.entry(draws).or_default().push(items.start);
        self.dirty_items.extend(items);
        let held = self.groups[group as usize]
            .as_mut()
            .expect("a member's group is kept");
        held.live -= 1;
        held.neon -= u32::from(neon);
        held.draws -= draws;
        if held.live == 0 {
            let gone = self.groups[group as usize].take().expect("just read");
            self.group_of.remove(&gone.key);
        }
    }

    fn release(&mut self, slot: u32) {
        self.leave_group(slot);
        let member = &mut self.members[slot as usize];
        member.id = FREE;
        member.geometry = Weak::new();
        self.free.push(slot);
        self.live -= 1;
    }

    fn flush(&mut self, gfx: &Gfx) {
        self.dirty_items.sort_unstable();
        self.dirty_items.dedup();
        #[cfg(test)]
        {
            self.written = self.dirty_items.len();
        }
        let grown = |slots: usize| (slots + slots / 4).next_multiple_of(256);
        let buffer = |label, bytes: usize, usage| {
            gfx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE;
        let vertex = wgpu::BufferUsages::VERTEX;
        let slots = self.models.len();
        if self.rows.as_ref().is_none_or(|rows| rows.slots < slots) {
            let slots = grown(slots);
            self.rows = Some(Rows {
                models: buffer(
                    "still_models",
                    slots * size_of::<StaticInstance>(),
                    storage | vertex,
                ),
                previous: buffer("still_previous", slots * size_of::<[[f32; 4]; 4]>(), vertex),
                slots,
            });
            self.bind_group = None;
            self.dirty = (0..self.models.len() as u32).collect();
        }
        let slots = self.items.len();
        if self
            .item_rows
            .as_ref()
            .is_none_or(|rows| rows.slots < slots)
        {
            let slots = grown(slots);
            self.item_rows = Some(Items {
                items: buffer("still_items", slots * size_of::<Item>(), storage),
                found: buffer("still_found", slots * size_of::<u32>(), storage),
                slots,
            });
            self.bind_group = None;
            self.dirty_items = (0..self.items.len() as u32).collect();
        }
        let rows = self.rows.as_ref().expect("made above");
        for run in runs(&mut self.dirty, self.models.len()) {
            write_rows(gfx, &rows.models, &self.models, run.clone());
            write_rows(gfx, &rows.previous, &self.previous, run);
        }
        let rows = self.item_rows.as_ref().expect("made above");
        for run in runs(&mut self.dirty_items, self.items.len()) {
            write_rows(gfx, &rows.items, &self.items, run);
        }
        if self.regroup || self.lists.is_none() {
            self.regroup = false;
            self.lay_out_groups(gfx);
        }
    }

    fn lay_out_groups(&mut self, gfx: &Gfx) {
        let mut first = vec![0u32; self.groups.len().max(1)];
        self.room = 0;
        for (index, group) in self.groups.iter_mut().enumerate() {
            let Some(group) = group else { continue };
            group.first = self.room;
            group.room = group.draws + group.draws / 4 + 4;
            first[index] = group.first;
            self.room += group.room;
        }
        let mut storage = wgpu::BufferUsages::STORAGE;
        if cfg!(test) {
            storage |= wgpu::BufferUsages::COPY_SRC;
        }
        let list = |label, size| {
            gfx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: storage | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        self.lists = Some(Lists {
            draws: list(
                "still_draws",
                LISTS * u64::from(self.room.max(1)) * COMMAND_BYTES,
            ),
            counts: list("still_draw_counts", LISTS * first.len() as u64 * 4),
            first: gfx
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("still_group_first"),
                    contents: bytemuck::cast_slice(&first),
                    usage: storage,
                }),
        });
        self.bind_group = None;
    }

    #[cfg(test)]
    pub(crate) fn refuse(&mut self) {
        self.clear();
        self.refused_until = Some(u64::MAX);
    }

    #[cfg(test)]
    pub(crate) fn drawn(&self, gfx: &Gfx, list: List) -> (u32, u32) {
        let lists = self.lists.as_ref().expect("culled before");
        let read = |buffer: &wgpu::Buffer| -> Vec<u32> {
            let staging = buffers::readback(&gfx.device, "still_lists_readback", buffer.size());
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
            gfx.queue.submit([encoder.finish()]);
            staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            let mapped = staging.slice(..).get_mapped_range().expect("mapped");
            bytemuck::cast_slice(&mapped).to_vec()
        };
        let counts = read(&lists.counts);
        let draws: Vec<Command> = bytemuck::cast_slice(&read(&lists.draws)).to_vec();
        let (mut calls, mut indices) = (0, 0);
        for (index, group) in self.groups.iter().enumerate() {
            let Some(group) = group else { continue };
            let count = counts[list as usize * self.groups.len() + index];
            let first = list as usize * self.room as usize + group.first as usize;
            calls += count;
            indices += draws[first..first + count as usize]
                .iter()
                .map(|draw| draw.indices)
                .sum::<u32>();
        }
        (calls, indices / 3)
    }

    pub(crate) fn cull_early(
        &mut self,
        gfx: &Gfx,
        cull: &GpuCull,
        encoder: &mut wgpu::CommandEncoder,
        view: View,
    ) {
        let (Some(rows), Some(item_rows), Some(lists)) = (&self.rows, &self.item_rows, &self.lists)
        else {
            return;
        };
        let frustum = Frustum::from_view_projection(view.view_proj);
        let groups = &self.groups;
        self.order.clear();
        self.order.extend((0..groups.len() as u32).filter(|index| {
            groups[*index as usize].as_ref().is_some_and(|group| {
                frustum.intersects(BoundingSphere {
                    center: (group.low + group.high) * 0.5,
                    radius: (group.high - group.low).length() * 0.5,
                })
            })
        }));
        self.order.sort_by_key(|index| {
            groups[*index as usize]
                .as_ref()
                .map(|group| (group.needs.alpha_mask, group.key.1))
        });
        let uniform = FrameUniform {
            view_proj: view.view_proj.to_cols_array_2d(),
            eye: view.eye.extend(view.draw_distance.min(1.0e9)).to_array(),
            viewport: view.viewport,
            pyramid: GpuCull::pyramid_shape(view.target),
            counts: [
                self.items.len() as u32,
                self.groups.len().max(1) as u32,
                self.room,
                0,
            ],
        };
        gfx.queue
            .write_buffer(&cull.still.uniform, 0, bytemuck::bytes_of(&uniform));
        encoder.clear_buffer(&lists.counts, 0, None);
        let bind_group = self.bind_group.get_or_insert_with(|| {
            gfx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("still_cull"),
                layout: &cull.still.layout,
                entries: &[
                    bind::buffer(0, &cull.still.uniform),
                    bind::buffer(1, &item_rows.items),
                    bind::buffer(2, &rows.models),
                    bind::buffer(3, &item_rows.found),
                    bind::buffer(4, &lists.draws),
                    bind::buffer(5, &lists.counts),
                    bind::buffer(6, &lists.first),
                ],
            })
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("still_cull_early"),
            timestamp_writes: crate::render::gpu_scopes::compute("still_cull_early"),
        });
        pass.set_bind_group(0, &*bind_group, &[]);
        for pipeline in &cull.still.early {
            pass.set_pipeline(pipeline);
            pass.dispatch_workgroups(uniform.counts[0].div_ceil(64), 1, 1);
        }
    }

    pub(crate) fn cull_late(&self, cull: &GpuCull, encoder: &mut wgpu::CommandEncoder) {
        let (Some(bind_group), Some(pyramid)) = (&self.bind_group, cull.pyramid_binding()) else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("still_cull_late"),
            timestamp_writes: crate::render::gpu_scopes::compute("still_cull_late"),
        });
        pass.set_bind_group(0, bind_group, &[]);
        pass.set_bind_group(1, pyramid, &[]);
        for pipeline in &cull.still.late {
            pass.set_pipeline(pipeline);
            pass.dispatch_workgroups((self.items.len() as u32).div_ceil(64), 1, 1);
        }
    }

    pub(crate) fn glows(&self) -> bool {
        self.groups.iter().flatten().any(|group| group.neon > 0)
    }

    pub(crate) fn draw_depth(&self, gfx: &Gfx, pass: &mut wgpu::RenderPass<'_>, list: List) {
        self.draw_groups(gfx, pass, list, |group| {
            Some(if group.needs.alpha_mask {
                gfx.pipelines.static_prepass.clone()
            } else {
                gfx.pipelines.static_prepass_solid.clone()
            })
        });
    }

    pub(crate) fn draw_opaque(&self, gfx: &Gfx, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(rows) = &self.rows {
            pass.set_vertex_buffer(2, Some(rows.previous.slice(..)));
        }
        let frame_key = gfx.world_variants.frame_key();
        let materials = gfx.material_rows.borrow();
        self.draw_groups(gfx, pass, List::Visible, |group| {
            let variant = gfx
                .world_variants
                .for_draw(frame_key, &group.needs, &materials);
            Some(variant.map_or_else(
                || gfx.pipelines.moving_world.clone(),
                |(_, pipelines)| pipelines.moving_for(gfx.opaque_after_prepass.get()).clone(),
            ))
        });
    }

    pub(crate) fn draw_glow(
        &self,
        gfx: &Gfx,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
    ) {
        self.draw_groups(gfx, pass, List::Visible, |group| {
            (group.neon > 0).then(|| pipeline.clone())
        });
    }

    pub(crate) fn command(&self, mesh: &GpuMesh) -> Option<(u32, Command)> {
        let slot = mesh.still_slot.get();
        let member = self.members.get(slot as usize)?;
        (member.id == mesh.id).then(|| {
            let first = &self.items[member.items.start as usize];
            let command = Command {
                indices: mesh.geometry.index_count,
                instances: 1,
                first_index: first.first_index,
                base_vertex: first.base_vertex,
                first_instance: slot,
            };
            (member.group, command)
        })
    }

    pub(crate) fn binding(&self, group: u32) -> Option<&wgpu::BindGroup> {
        Some(&self.groups.get(group as usize)?.as_ref()?.binding)
    }

    pub(crate) fn bind(&self, gfx: &Gfx, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let arena = gfx.geometry_arena.borrow();
        let (Some(rows), Some((vertices, indices))) = (&self.rows, arena.buffers()) else {
            return false;
        };
        pass.set_vertex_buffer(0, Some(vertices.slice(..)));
        pass.set_vertex_buffer(1, Some(rows.models.slice(..)));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        true
    }

    fn draw_groups(
        &self,
        gfx: &Gfx,
        pass: &mut wgpu::RenderPass<'_>,
        list: List,
        pipeline_for: impl Fn(&Group) -> Option<wgpu::RenderPipeline>,
    ) {
        let Some(lists) = &self.lists else { return };
        if !self.bind(gfx, pass) {
            return;
        }
        pass.set_bind_group(0, &gfx.camera_bgs[gfx.active_environment.get()], &[]);
        let list = list as u64;
        let mut current: Option<wgpu::RenderPipeline> = None;
        for index in &self.order {
            let Some(group) = &self.groups[*index as usize] else {
                continue;
            };
            let Some(pipeline) = pipeline_for(group) else {
                continue;
            };
            if current.as_ref() != Some(&pipeline) {
                pass.set_pipeline(&pipeline);
                current = Some(pipeline);
            }
            pass.set_bind_group(1, &group.binding, &[]);
            pass.multi_draw_indexed_indirect_count(
                &lists.draws,
                (list * u64::from(self.room) + u64::from(group.first)) * COMMAND_BYTES,
                &lists.counts,
                (list * self.groups.len() as u64 + u64::from(*index)) * 4,
                group.draws,
            );
        }
    }
}

fn runs(dirty: &mut Vec<u32>, slots: usize) -> Vec<std::ops::Range<usize>> {
    let mut dirty = std::mem::take(dirty);
    dirty.sort_unstable();
    dirty.dedup();
    if dirty.len() > slots / 8 {
        return std::iter::once(0..slots).collect();
    }
    dirty
        .chunk_by(|a, b| a + 1 == *b)
        .map(|run| run[0] as usize..run[0] as usize + run.len())
        .collect()
}

fn write_rows<T: Pod>(gfx: &Gfx, buffer: &wgpu::Buffer, rows: &[T], run: std::ops::Range<usize>) {
    gfx.queue.write_buffer(
        buffer,
        (run.start * size_of::<T>()) as u64,
        bytemuck::cast_slice(&rows[run]),
    );
}

pub(crate) struct View {
    pub(crate) view_proj: glam::Mat4,
    pub(crate) eye: glam::Vec3,
    pub(crate) draw_distance: f32,
    pub(crate) viewport: [f32; 4],
    pub(crate) target: [u32; 2],
}

pub(crate) struct StillCull {
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    early: [wgpu::ComputePipeline; 2],
    late: [wgpu::ComputePipeline; 2],
}

impl StillCull {
    pub(crate) const FEATURES: wgpu::Features =
        wgpu::Features::INDIRECT_FIRST_INSTANCE.union(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT);

    pub(crate) fn new(device: &wgpu::Device, pyramid: &wgpu::BindGroupLayout) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("still_cull_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage(1, compute),
                layout::storage(2, compute),
                layout::storage_mut(3, compute),
                layout::storage_mut(4, compute),
                layout::storage_mut(5, compute),
                layout::storage(6, compute),
            ],
        });
        let shader =
            crate::render::builtin_shaders::module(device, "still_cull", STILL_CULL_SHADER);
        let pipeline = |entry: &str, groups: &[Option<&wgpu::BindGroupLayout>]| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: groups,
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        Self {
            early: ["cull_early", "list_early"].map(|entry| pipeline(entry, &[Some(&layout)])),
            late: ["cull_late", "list_late"]
                .map(|entry| pipeline(entry, &[Some(&layout), Some(pyramid)])),
            uniform: buffers::uniform(device, "still_cull_frame", size_of::<FrameUniform>() as u64),
            layout,
        }
    }
}
