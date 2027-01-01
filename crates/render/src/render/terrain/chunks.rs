use asterune_platform::time::{Duration, Instant};
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, OnceLock};

use asterune_core_types::terrain::TerrainField;
use asterune_core_types::terrain::tiles::KEEP_MATERIAL;
use asterune_terrain::surface::{ChunkId, SurfaceMesh, SurfaceVertex, mesh_chunk};
use glam::Vec3;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use super::detail::{self, Choice, Spans};
use super::lean::Lean;
use super::pool::{Place, Pool};
use super::relief::NearChunk;
use crate::mesh::Vertex;
use crate::render::geometry::mesh::Geometry;
use crate::render::gfx::Gfx;
use crate::render::scene::BoundingSphere;

const STREAM_BATCH: usize = 48;
const EDIT_BATCH: usize = 256;
const FIRST_BATCH: usize = 160;
const UPLOAD_BUDGET: Duration = Duration::from_millis(2);
const FIRST_BUDGET: Duration = Duration::from_millis(10);
const MOST_BOXES: usize = 64;

/// What a chunk is drawn with, one an instance. Must match `TerrainVertIn`
/// in `shaders/terrain_vertex.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ChunkInstance {
    origin: [f32; 3],
    cell: f32,
    morph: [f32; 2],
}

#[derive(Clone, Copy, Default)]
struct MaterialSet([u64; 4]);

impl MaterialSet {
    fn of(mesh: &SurfaceMesh) -> Self {
        let mut set = Self::default();
        for material in mesh.vertices.iter().flat_map(|vertex| vertex.materials) {
            if material != KEEP_MATERIAL {
                set.0[usize::from(material / 64)] |= 1 << (material % 64);
            }
        }
        set
    }

    fn union(self, other: Self) -> Self {
        Self(std::array::from_fn(|at| self.0[at] | other.0[at]))
    }

    fn iter(self) -> impl Iterator<Item = u8> {
        (0..=u8::MAX).filter(move |at| self.0[usize::from(at / 64)] >> (at % 64) & 1 != 0)
    }
}

struct Chunk {
    place: Option<Place>,
    bounds: BoundingSphere,
    traced: Option<Rc<Geometry>>,
    materials: MaterialSet,
    lean: Lean,
    serial: u64,
    chosen: u64,
}

struct Built {
    id: ChunkId,
    mesh: SurfaceMesh,
    traced: Option<(Vec<Vertex>, Vec<u32>)>,
    materials: MaterialSet,
    lean: Lean,
}

fn makers() -> Option<&'static rayon::ThreadPool> {
    static MAKERS: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    MAKERS
        .get_or_init(|| {
            let threads =
                asterune_platform::thread::available_parallelism().map_or(1, |n| n.get() / 3);
            rayon::ThreadPoolBuilder::new()
                .thread_name(|index| format!("terrain-{index}"))
                .num_threads(threads.clamp(1, 6))
                .build()
                .ok()
        })
        .as_ref()
}

struct Flight {
    ids: FxHashSet<ChunkId>,
    serial: u64,
    receiver: Receiver<Vec<Built>>,
}

impl Flight {
    fn start(
        field: &Arc<TerrainField>,
        serial: u64,
        ids: Vec<ChunkId>,
        depths: Option<&Arc<[f32; 256]>>,
        every_core: bool,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        let known = ids.iter().copied().collect();
        let field = Arc::clone(field);
        let depths = depths.cloned();
        let make = move || {
            let built = ids
                .into_par_iter()
                .map(|id| {
                    let mesh = mesh_chunk(&field, id);
                    let traced = depths
                        .as_deref()
                        .filter(|_| !mesh.is_empty())
                        .map(|depths| traced(id, &mesh, depths));
                    Built {
                        id,
                        materials: MaterialSet::of(&mesh),
                        lean: Lean::of(&mesh),
                        mesh,
                        traced,
                    }
                })
                .collect();
            let _ = sender.send(built);
        };
        match makers().filter(|_| !every_core) {
            Some(makers) => makers.spawn(make),
            None => rayon::spawn(make),
        }
        Self {
            ids: known,
            serial,
            receiver,
        }
    }

    fn landed(&self) -> Option<Vec<Built>> {
        match self.receiver.try_recv() {
            Ok(built) => Some(built),
            Err(TryRecvError::Disconnected) => Some(Vec::new()),
            Err(TryRecvError::Empty) => None,
        }
    }
}

fn makes(flight: Option<&Flight>, id: &ChunkId) -> bool {
    flight.is_some_and(|flight| flight.ids.contains(id))
}

fn traced(id: ChunkId, mesh: &SurfaceMesh, depths: &[f32; 256]) -> (Vec<Vertex>, Vec<u32>) {
    let (origin, cell) = (id.origin(), ChunkId::cell(id.level));
    let vertices = mesh
        .vertices
        .iter()
        .map(|vertex| {
            let depth: f32 = vertex
                .materials
                .iter()
                .zip(vertex.own_shares())
                .map(|(material, share)| depths[usize::from(*material)] * f32::from(share) / 255.0)
                .sum();
            let place = origin + vertex.cells() * cell - vertex.normal() * depth * 0.5;
            Vertex {
                position: place.to_array(),
                normal: vertex.normal().to_array(),
                uv: traced_materials(vertex),
                ..Vertex::PLAIN
            }
        })
        .collect();
    (
        vertices,
        mesh.indices.iter().copied().map(u32::from).collect(),
    )
}

fn traced_materials(vertex: &SurfaceVertex) -> [f32; 2] {
    let shares = vertex.own_shares();
    let mut slots = [0, 1, 2, 3];
    slots.sort_by_key(|slot: &usize| std::cmp::Reverse(shares[*slot]));
    let packed = |bytes: [u8; 4]| {
        let [a, b, c, _] = slots.map(|slot| u32::from(bytes[slot]));
        (a | b << 8 | c << 16) as f32
    };
    [packed(vertex.materials), packed(shares)]
}

pub(super) struct Drawn {
    id: ChunkId,
    page: usize,
    indices: Range<u32>,
    base: i32,
    pub(super) bounds: BoundingSphere,
    lean: Lean,
}

impl Drawn {
    pub(super) fn is_within(&self, eye: Vec3, reach: f32) -> bool {
        detail::away(self.id, eye) < reach
    }

    pub(super) fn is_lit(&self, light: Vec3) -> bool {
        self.lean.is_lit(light)
    }
}

#[derive(Default)]
pub(crate) struct Chunks {
    seen: Option<(u64, u64)>,
    snapshot: Arc<TerrainField>,
    serial: u64,
    spans: Spans,
    resident: FxHashMap<ChunkId, Chunk>,
    pool: Pool,
    stale: FxHashSet<ChunkId>,
    edits: Option<Flight>,
    stream: Option<Flight>,
    ready: VecDeque<(u64, Built)>,
    chosen_for: Option<(Vec3, f32)>,
    choices: u64,
    landed: bool,
    bare: bool,
    missing: Vec<ChunkId>,
    early: Vec<ChunkId>,
    drawn: Vec<Drawn>,
    instances: Option<wgpu::Buffer>,
    shown_serial: u64,
    materials: MaterialSet,
    revision: u64,
    laid: u64,
    edited: bool,
    makeshift: bool,
    depths: Option<Arc<[f32; 256]>>,
}

impl Chunks {
    pub(crate) fn materials(&self) -> impl Iterator<Item = u8> + use<> {
        self.materials.iter()
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn laid(&self) -> (u64, Option<u32>) {
        let reach = self.chosen_for.map(|(_, distance)| distance.to_bits());
        (self.laid, reach)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.drawn.is_empty()
    }

    pub(crate) fn behind(&self) -> bool {
        self.edits.is_some()
            || !self.stale.is_empty()
            || !self.missing.is_empty()
            || !self.ready.is_empty()
    }

    pub(crate) fn drawn_count(&self) -> usize {
        self.drawn.len()
    }

    pub(crate) fn triangle_count(&self) -> usize {
        self.drawn.iter().map(|chunk| chunk.indices.len() / 3).sum()
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.pool.bytes()
    }

    pub(crate) fn traced(&self) -> impl Iterator<Item = &Rc<Geometry>> {
        self.drawn
            .iter()
            .filter_map(|chunk| self.resident.get(&chunk.id)?.traced.as_ref())
    }

    pub(crate) fn follows_ground(&self) -> bool {
        self.seen.is_some()
    }

    pub(crate) fn clear(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            laid: self.laid.wrapping_add(1),
            serial: self.serial + 1,
            choices: self.choices,
            ..Self::default()
        };
    }

    pub(crate) fn sync(
        &mut self,
        gfx: &Gfx,
        field: &TerrainField,
        eye: Vec3,
        draw_distance: f32,
        depths: &[f32; 256],
    ) -> bool {
        let before = self.revision;
        let tracing = gfx.keeps_instances_for_ray_tracing();
        if self.depths.as_deref() != Some(depths) {
            self.depths = Some(Arc::new(*depths));
            self.laid = self.laid.wrapping_add(1);
            if tracing {
                self.make_again();
            }
        }
        self.follow(field);
        self.receive(gfx);
        let settled = !(self.landed && (self.bare || self.ready.is_empty()))
            && self.chosen_for.is_some_and(|(from, distance)| {
                from.distance(eye) < detail::SLACK && distance == draw_distance
            });
        if !settled {
            self.choose(gfx, eye, draw_distance);
        }
        self.launch(tracing);
        self.revision != before || self.behind()
    }

    fn make_again(&mut self) {
        let on_screen: FxHashSet<ChunkId> = self.drawn.iter().map(|chunk| chunk.id).collect();
        let pool = &mut self.pool;
        self.resident.retain(|id, chunk| {
            let keep = on_screen.contains(id) || chunk.place.is_none();
            if !keep && let Some(place) = &chunk.place {
                pool.remove(place);
            }
            keep
        });
        let coming: Vec<ChunkId> = self.coming().collect();
        self.stale.extend(coming);
        self.stale.extend(on_screen);
        self.serial += 1;
        self.chosen_for = None;
    }

    fn follow(&mut self, field: &TerrainField) {
        let now = (field.generation(), field.revision());
        if self.seen == Some(now) {
            return;
        }
        let mut boxes: Vec<(Vec3, Vec3)> = match self.seen {
            None => Vec::new(),
            Some((generation, revision)) => {
                let changes = field.changes_since(generation, revision);
                if changes.full {
                    field.differing_boxes(&self.snapshot)
                } else {
                    changes.boxes().collect()
                }
            }
        };
        if boxes.len() > MOST_BOXES {
            boxes = boxes
                .into_iter()
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
                .into_iter()
                .collect();
        }
        self.seen = Some(now);
        self.snapshot = Arc::new(field.clone());
        self.serial += 1;
        self.chosen_for = None;
        if boxes.is_empty() {
            return;
        }
        let edited = |id: &ChunkId| boxes.iter().any(|edit| detail::shows(*id, *edit));
        let on_screen: FxHashSet<ChunkId> = self.drawn.iter().map(|chunk| chunk.id).collect();
        let pool = &mut self.pool;
        let stale = &mut self.stale;
        self.resident.retain(|id, chunk| {
            if !edited(id) {
                return true;
            }
            if on_screen.contains(id) {
                stale.insert(*id);
                return true;
            }
            if let Some(place) = &chunk.place {
                pool.remove(place);
            }
            false
        });
        let coming: Vec<ChunkId> = self.coming().filter(|id| edited(id)).collect();
        self.stale.extend(coming);
        self.stale.extend(self.spans.edited(&self.snapshot, &boxes));
    }

    fn coming(&self) -> impl Iterator<Item = ChunkId> {
        [&self.edits, &self.stream]
            .into_iter()
            .flatten()
            .flat_map(|flight| &flight.ids)
            .chain(self.ready.iter().map(|(_, built)| &built.id))
            .copied()
    }

    fn receive(&mut self, gfx: &Gfx) {
        if let Some(built) = self.edits.as_ref().and_then(Flight::landed) {
            let serial = self.edits.take().map_or(0, |flight| flight.serial);
            for built in built {
                self.install(gfx, serial, built);
            }
            self.edited = true;
            self.chosen_for = None;
        }
        if let Some(built) = self.stream.as_ref().and_then(Flight::landed) {
            let serial = self.stream.take().map_or(0, |flight| flight.serial);
            self.ready
                .extend(built.into_iter().map(|built| (serial, built)));
        }
        let budget = if self.bare {
            FIRST_BUDGET
        } else {
            UPLOAD_BUDGET
        };
        let started = Instant::now();
        while started.elapsed() < budget
            && let Some((serial, built)) = self.ready.pop_front()
        {
            self.install(gfx, serial, built);
        }
    }

    fn install(&mut self, gfx: &Gfx, serial: u64, built: Built) {
        let Built {
            id,
            mesh,
            traced,
            materials,
            lean,
        } = built;
        if let Some(old) = self.resident.get(&id) {
            if old.serial > serial {
                return;
            }
            if let Some(place) = &old.place {
                self.pool.remove(place);
            }
        }
        let place = (!mesh.is_empty()).then(|| {
            self.pool.add(
                &gfx.device,
                &gfx.queue,
                bytemuck::cast_slice(&mesh.vertices),
                size_of::<SurfaceVertex>(),
                &mesh.indices,
            )
        });
        self.resident.insert(
            id,
            Chunk {
                place,
                bounds: BoundingSphere {
                    center: (mesh.min + mesh.max) * 0.5,
                    radius: mesh.min.distance(mesh.max) * 0.5,
                },
                materials,
                lean,
                traced: traced.map(|(vertices, indices)| Geometry::new(gfx, &vertices, &indices)),
                serial,
                chosen: 0,
            },
        );
        self.landed = true;
    }

    fn choose(&mut self, gfx: &Gfx, eye: Vec3, draw_distance: f32) {
        let resident = &self.resident;
        let Choice {
            drawn,
            missing,
            early,
            covered,
            makeshift,
        } = detail::choose(
            &self.snapshot,
            &mut self.spans,
            eye,
            draw_distance,
            0,
            |id| resident.contains_key(&id),
        );
        self.chosen_for = Some((eye, draw_distance));
        self.landed = false;
        self.bare = !covered;
        self.missing = missing;
        self.early = early;
        self.choices += 1;
        if self.edited || self.makeshift || makeshift {
            self.laid = self.laid.wrapping_add(1);
        }
        (self.edited, self.makeshift) = (false, makeshift);
        self.show(gfx, drawn);
        let (pool, now) = (&mut self.pool, self.choices);
        self.resident.retain(|id, chunk| {
            let keep = chunk.chosen == now || detail::of_use(*id, eye, draw_distance);
            if !keep && let Some(place) = &chunk.place {
                pool.remove(place);
            }
            keep
        });
        if self.stale.is_empty() {
            return;
        }
        let wanted: FxHashSet<ChunkId> =
            self.missing.iter().copied().chain(self.coming()).collect();
        let resident = &self.resident;
        self.stale
            .retain(|id| resident.contains_key(id) || wanted.contains(id));
    }

    fn show(&mut self, gfx: &Gfx, ids: Vec<ChunkId>) {
        let mut newest = None;
        let mut materials = MaterialSet::default();
        let mut drawn: Vec<Drawn> = ids
            .into_iter()
            .filter_map(|id| {
                let chunk = self.resident.get_mut(&id)?;
                chunk.chosen = self.choices;
                newest = newest.max(Some(chunk.serial));
                materials = materials.union(chunk.materials);
                let place = chunk.place.as_ref()?;
                Some(Drawn {
                    id,
                    page: place.page,
                    indices: place.indices.clone(),
                    base: place.vertices.start as i32,
                    bounds: chunk.bounds,
                    lean: chunk.lean,
                })
            })
            .collect();
        drawn.sort_by_key(|chunk| chunk.page);
        let same = drawn.len() == self.drawn.len()
            && newest.is_none_or(|newest| newest <= self.shown_serial)
            && drawn
                .iter()
                .zip(&self.drawn)
                .all(|(a, b)| a.id == b.id && a.page == b.page && a.base == b.base);
        if same {
            return;
        }
        self.shown_serial = newest.unwrap_or(0);
        self.revision = self.revision.wrapping_add(1);
        self.materials = materials;
        self.drawn = drawn;
        let instances: Vec<ChunkInstance> = self
            .drawn
            .iter()
            .map(|chunk| ChunkInstance {
                origin: chunk.id.origin().to_array(),
                cell: ChunkId::cell(chunk.id.level),
                morph: detail::morph_range(chunk.id.level).into(),
            })
            .collect();
        let bytes: &[u8] = bytemuck::cast_slice(&instances);
        if bytes.is_empty() {
            return;
        }
        let size = bytes.len() as u64;
        let buffer = match self.instances.take() {
            Some(buffer) if buffer.size() >= size => buffer,
            _ => gfx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terrain_chunks"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        };
        gfx.queue.write_buffer(&buffer, 0, bytes);
        self.instances = Some(buffer);
    }

    fn launch(&mut self, tracing: bool) {
        let depths = self.depths.clone().filter(|_| tracing);
        let traced = depths.as_ref();
        if self.edits.is_none() && !self.stale.is_empty() {
            let mut ids: Vec<ChunkId> = self.stale.iter().copied().collect();
            if ids.len() > EDIT_BATCH
                && let Some((eye, _)) = self.chosen_for
            {
                ids.sort_by(|a, b| detail::away(*a, eye).total_cmp(&detail::away(*b, eye)));
                ids.truncate(EDIT_BATCH);
            }
            for id in &ids {
                self.stale.remove(id);
            }
            self.edits = Some(Flight::start(
                &self.snapshot,
                self.serial,
                ids,
                traced,
                true,
            ));
        }
        if self.stream.is_none() && self.ready.len() < STREAM_BATCH {
            let made: FxHashSet<ChunkId> = self.ready.iter().map(|(_, built)| built.id).collect();
            let ids: Vec<ChunkId> = self
                .missing
                .iter()
                .chain(&self.early)
                .filter(|id| {
                    !makes(self.edits.as_ref(), id)
                        && !self.stale.contains(id)
                        && !made.contains(id)
                        && !self.resident.contains_key(id)
                })
                .copied()
                .take(if self.bare { FIRST_BATCH } else { STREAM_BATCH })
                .collect();
            if !ids.is_empty() {
                self.stream = Some(Flight::start(
                    &self.snapshot,
                    self.serial,
                    ids,
                    traced,
                    self.bare,
                ));
            }
        }
    }

    pub(crate) fn near(
        &self,
        eye: Vec3,
        reach: f32,
        seen: impl Fn(BoundingSphere) -> bool,
    ) -> Vec<(&wgpu::Buffer, &wgpu::Buffer, Vec<NearChunk>)> {
        let mut pages: Vec<(usize, Vec<NearChunk>)> = Vec::new();
        for chunk in &self.drawn {
            if detail::away(chunk.id, eye) >= reach || !seen(chunk.bounds) {
                continue;
            }
            if pages.last().is_none_or(|(page, _)| *page != chunk.page) {
                pages.push((chunk.page, Vec::new()));
            }
            if let Some((_, chunks)) = pages.last_mut() {
                chunks.push(NearChunk {
                    origin: chunk.id.origin().to_array(),
                    cell: ChunkId::cell(chunk.id.level),
                    morph: detail::morph_range(chunk.id.level).into(),
                    indices: chunk.indices.clone(),
                    base: chunk.base as u32,
                });
            }
        }
        pages
            .into_iter()
            .map(|(page, chunks)| {
                let (vertices, indices) = self.pool.page(page);
                (vertices, indices, chunks)
            })
            .collect()
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, seen: impl Fn(&Drawn) -> bool) {
        let Some(instances) = &self.instances else {
            return;
        };
        pass.set_vertex_buffer(1, Some(instances.slice(..)));
        let mut page = None;
        for (at, chunk) in self.drawn.iter().enumerate() {
            if !seen(chunk) {
                continue;
            }
            if page != Some(chunk.page) {
                self.pool.bind(pass, chunk.page);
                page = Some(chunk.page);
            }
            let at = at as u32;
            pass.draw_indexed(chunk.indices.clone(), chunk.base, at..at + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use asterune_core_types::terrain::TerrainMaterial;
    use asterune_core_types::terrain::shapes::Shape;
    use asterune_terrain::edit::fill;
    use glam::{IVec2, IVec3};

    use super::*;

    fn plain(half: i32) -> TerrainField {
        let mut field = TerrainField::new();
        let (min, max) = (IVec2::splat(-half), IVec2::splat(half));
        asterune_terrain::landscape::flat(&mut field, min, max, 0.3, TerrainMaterial::GRASS);
        field
    }

    fn settle(chunks: &mut Chunks, gfx: &Gfx, field: &TerrainField, eye: Vec3) -> usize {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut frames = 0;
        while chunks.sync(gfx, field, eye, 600.0, &[0.0; 256]) || chunks.stream.is_some() {
            assert!(Instant::now() < deadline, "never settled");
            asterune_platform::thread::sleep(Duration::from_millis(1));
            frames += 1;
        }
        frames
    }

    fn over(chunks: &Chunks, point: Vec3) -> Vec<ChunkId> {
        chunks
            .drawn
            .iter()
            .map(|chunk| chunk.id)
            .filter(|id| {
                let (min, max) = id.bounds();
                point.cmpge(min).all() && point.cmplt(max).all()
            })
            .collect()
    }

    #[test]
    fn terrain_edit_replaces_only_affected_chunks() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let gfx = Gfx::new_offscreen(32, 32).expect("offscreen terrain GPU");
        let mut field = plain(400);
        let mut chunks = Chunks::default();
        let eye = Vec3::new(3.0, 12.0, 5.0);
        settle(&mut chunks, &gfx, &field, eye);
        let (count, revision) = (chunks.drawn_count(), chunks.revision());
        let laid = chunks.laid();
        assert!(count > 100);
        assert!(
            !chunks.sync(&gfx, &field, eye, 600.0, &[0.0; 256]),
            "holds still"
        );
        assert_eq!(chunks.revision(), revision);
        let before: FxHashMap<ChunkId, u64> = chunks
            .resident
            .iter()
            .map(|(id, chunk)| (*id, chunk.serial))
            .collect();
        let tower = Shape::Block {
            position: Vec3::new(20.0, 10.0, 20.0),
            rotation: glam::Quat::IDENTITY,
            size: Vec3::new(4.0, 24.0, 4.0),
        };
        fill(&mut field, &tower, Some(TerrainMaterial::ROCK));
        settle(&mut chunks, &gfx, &field, eye);
        assert!(chunks.revision() > revision);
        assert_ne!(chunks.laid(), laid);
        assert_eq!(over(&chunks, Vec3::new(20.0, 20.0, 20.0)).len(), 1);
        let remade = chunks
            .drawn
            .iter()
            .filter(|chunk| before.get(&chunk.id) != Some(&chunks.resident[&chunk.id].serial))
            .count();
        assert!((4..30).contains(&remade), "{remade} of {count}");
    }

    #[test]
    fn camera_motion_changes_terrain_lods_not_placement() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let gfx = Gfx::new_offscreen(32, 32).expect("offscreen terrain GPU");
        let field = plain(400);
        let mut chunks = Chunks::default();
        let eye = |step: i32| Vec3::new(3.0 + step as f32, 12.0, 5.0);
        settle(&mut chunks, &gfx, &field, eye(0));
        let (laid, revision) = (chunks.laid(), chunks.revision());
        for step in 1..40 {
            settle(&mut chunks, &gfx, &field, eye(step));
            assert_eq!(chunks.laid(), laid, "step {step}");
        }
        assert!(chunks.revision() > revision + 4);
        settle(&mut chunks, &gfx, &field, eye(240));
        assert_ne!(chunks.laid(), laid);
    }

    #[test]
    fn concurrent_terrain_edit_requeues_chunk() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let gfx = Gfx::new_offscreen(32, 32).expect("offscreen terrain GPU");
        let mut field = plain(64);
        let mut chunks = Chunks::default();
        let eye = Vec3::new(3.0, 12.0, 5.0);
        chunks.sync(&gfx, &field, eye, 600.0, &[0.0; 256]);
        assert!(chunks.stream.is_some());
        for _ in 0..3 {
            let pit = Shape::Ball {
                center: Vec3::new(4.0, 0.3, 4.0),
                radius: 3.0,
            };
            fill(&mut field, &pit, None);
            chunks.sync(&gfx, &field, eye, 600.0, &[0.0; 256]);
        }
        settle(&mut chunks, &gfx, &field, eye);
        let mut fresh = Chunks::default();
        settle(&mut fresh, &gfx, &field, eye);
        assert_eq!(chunks.drawn_count(), fresh.drawn_count());
        assert_eq!(chunks.triangle_count(), fresh.triangle_count());
        let id = ChunkId::new(0, IVec3::ZERO);
        assert_eq!(chunks.resident[&id].serial, chunks.serial);
    }

    #[test]
    fn long_flight_bounds_terrain_cache_to_view() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let gfx = Gfx::new_offscreen(32, 32).expect("offscreen terrain GPU");
        let mut field = plain(1000);
        let mut chunks = Chunks::default();
        let eye = |step: i32| Vec3::new(step as f32 * 150.0 - 600.0, 10.0, 0.0);
        settle(&mut chunks, &gfx, &field, eye(0));
        let (resident, bytes) = (chunks.resident.len(), chunks.bytes());
        for step in 1..8 {
            settle(&mut chunks, &gfx, &field, eye(step));
            assert!(chunks.resident.len() < resident * 2);
        }
        assert!(chunks.bytes() <= bytes * 2);
        field.clear();
        settle(&mut chunks, &gfx, &field, eye(7));
        assert!(chunks.is_empty());
        assert_eq!(chunks.triangle_count(), 0);
    }
}
