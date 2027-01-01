use std::hash::{Hash, Hasher};
use std::sync::Arc;

use asterune_core_types::terrain::water::{
    WATER_BLOCK, WATER_PAGE, WaterBlock, WaterPage, WaterSurface,
};
use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Vec2, Vec3, Vec4};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::render::scene::Frustum;
use crate::render::terrain::water_look::{SheetId, WaterSheet};
use crate::render::terrain::waterside::{SideBlock, Window};

mod tree;

use tree::{Kind, QUARTERS, Square, Tree, cut_by};

const TILE_CELLS: i32 = 16;
const FINEST: f32 = 0.25;
const REACH: f32 = 96.0;
const RUNNING_REACH: f32 = 384.0;
const RUNNING_WIDEST: f32 = 4.0;
const MORPH_FROM: f32 = 0.7;
const LARGEST: u32 = 10;
const SPACINGS: usize = LARGEST as usize + TILE_SIZES;
const FARTHEST: f32 = 16_384.0;
const DEEP: f32 = 12.0;
const WAVE_REACH: f32 = 5.0;

const FIRST_SIDE: u32 = WATER_PAGE as u32 * 32;
const LARGEST_SIDE: u32 = WATER_PAGE as u32 * 256;

/// One tile of the grid. Must match `vs_sheet` in `shaders/water.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct SheetTile {
    place: [f32; 4],
    page: [f32; 3],
    body: u32,
    morph: [f32; 2],
}

impl SheetTile {
    pub(crate) const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x4, 1 => Float32x3, 2 => Uint32, 3 => Float32x2
    ];

    pub(crate) fn xz_bounds(&self) -> ([f32; 2], [f32; 2]) {
        let span = self.place[2] * self.place[3];
        (
            [self.place[0], self.place[1]],
            [self.place[0] + span, self.place[1] + span],
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct Paged {
    slot: u32,
    low: f32,
    high: f32,
}

impl Paged {
    fn new(slot: u32, page: &WaterPage) -> Self {
        let (low, high) = page
            .height
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), height| {
                (low.min(*height), high.max(*height))
            });
        Self { slot, low, high }
    }

    fn square(self, atlas: &Atlas) -> Square {
        Square {
            kind: Kind::Page(atlas.corner(self.slot).map(|at| at as u16)),
            low: self.low,
            high: self.high,
        }
    }
}

struct Body {
    version: u64,
    surface: Arc<WaterSurface>,
    level: f32,
    pages: FxHashMap<IVec2, Paged>,
    tree: Tree,
    seen: u64,
}

struct Atlas {
    side: u32,
    height: wgpu::Texture,
    flow: wgpu::Texture,
    free: Vec<u32>,
}

impl Atlas {
    fn new(device: &wgpu::Device, side: u32) -> Self {
        let texture = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let pages = (side / WATER_PAGE as u32).pow(2);
        Self {
            side,
            height: texture("water_heights", wgpu::TextureFormat::R32Float),
            flow: texture("water_flow", wgpu::TextureFormat::Rgba16Float),
            free: (0..pages).rev().collect(),
        }
    }

    fn corner(&self, slot: u32) -> [u32; 2] {
        let row = self.side / WATER_PAGE as u32;
        [slot % row, slot / row].map(|at| at * WATER_PAGE as u32)
    }

    fn write(&self, queue: &wgpu::Queue, slot: u32, page: &WaterPage) {
        let [x, y] = self.corner(slot);
        let write = |texture: &wgpu::Texture, bytes: &[u8], texel: u32| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(WATER_PAGE as u32 * texel),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: WATER_PAGE as u32,
                    height: WATER_PAGE as u32,
                    depth_or_array_layers: 1,
                },
            );
        };
        write(&self.height, bytemuck::cast_slice(&page.height), 4);
        let flow: Vec<[u16; 4]> = page
            .flow
            .iter()
            .map(|texel| texel.map(|value| half::f16::from_f32(value.clamp(-1e4, 1e4)).to_bits()))
            .collect();
        write(&self.flow, bytemuck::cast_slice(&flow), 8);
    }
}

enum Block {
    Dry,
    Open,
    Page(Box<WaterPage>),
}

fn block_of(surface: &WaterSurface, at: IVec2) -> Block {
    if let Some(block) = surface.blocks.get(&at)
        && block.flow.is_none()
        && block.bed.iter().all(|bed| surface.level - bed > DEEP)
    {
        return Block::Open;
    }
    surface
        .page(at)
        .map_or(Block::Dry, |page| Block::Page(Box::new(page)))
}

const SIDES: [IVec2; 4] = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];

fn has_block(surface: &WaterSurface, at: IVec2) -> bool {
    let has = |at: IVec2| surface.blocks.contains_key(&at);
    has(at) || (!surface.endless && SIDES.iter().any(|step| has(at + step)))
}

fn blocks_of(surface: &WaterSurface) -> Vec<(IVec2, Block)> {
    let mut places: Vec<IVec2> = surface.blocks.keys().copied().collect();
    if !surface.endless {
        let beside = surface.blocks.keys();
        places.extend(beside.flat_map(|at| SIDES.map(|step| *at + step)));
    }
    places.sort_unstable_by_key(|at| (at.y, at.x));
    places.dedup();
    places
        .into_par_iter()
        .map(|at| (at, block_of(surface, at)))
        .collect()
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Lie {
    pub level: f32,
    pub risen: f32,
    pub still: bool,
}

pub(crate) struct Sheets {
    atlas: Atlas,
    bodies: FxHashMap<SheetId, Body>,
    drawn: Vec<(SheetId, u32)>,
    clock: u64,
    largest: u32,
    left_out: FxHashMap<SheetId, (u64, usize)>,
    tiles: [Vec<SheetTile>; TILE_SIZES],
}

pub(crate) struct SheetView<'a> {
    pub eye: Vec3,
    pub frustum: &'a Frustum,
    pub wave_reach: &'a dyn Fn(u32) -> f32,
}

impl Sheets {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            atlas: Atlas::new(device, FIRST_SIDE),
            bodies: FxHashMap::default(),
            drawn: Vec::new(),
            clock: 0,
            largest: LARGEST_SIDE.min(device.limits().max_texture_dimension_2d),
            left_out: FxHashMap::default(),
            tiles: Default::default(),
        }
    }

    pub(crate) fn views(&self) -> [wgpu::TextureView; 2] {
        [&self.atlas.height, &self.atlas.flow]
            .map(|texture| texture.create_view(&Default::default()))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.drawn.is_empty()
    }

    pub(crate) fn hold(&self, eye: Vec3) -> bool {
        const OVER: f32 = 0.5;
        let drawn = self.drawn.iter().filter_map(|(id, _)| self.bodies.get(id));
        drawn.into_iter().any(|body| {
            let water = body.surface.at(eye.x, eye.z);
            water.is_some_and(|water| (water.bed..water.surface + OVER).contains(&eye.y))
        })
    }

    pub(crate) fn beside(&self, window: Window, reach: &dyn Fn(u32) -> f32) -> Vec<SideBlock> {
        let (min, max) = window.bounds();
        let mut found = Vec::new();
        for (id, look) in &self.drawn {
            let Some(body) = self.bodies.get(id) else {
                continue;
            };
            let surface = &body.surface;
            let fine = if surface.is_still() {
                surface.cell.recip()
            } else {
                -surface.cell.recip()
            };
            let side = surface.block_side();
            let low = (min / side).floor().as_ivec2();
            let high = (max / side).floor().as_ivec2();
            for y in low.y..=high.y {
                for x in low.x..=high.x {
                    let at = IVec2::new(x, y);
                    let page = match body.tree.block(at).kind {
                        Kind::Page([x, y]) => [f32::from(x) + 1.0, f32::from(y) + 1.0, fine],
                        Kind::Open => [0.0; 3],
                        Kind::Nothing | Kind::Mixed(_) => continue,
                    };
                    let corner = at.as_vec2() * side;
                    found.push(SideBlock {
                        place: [corner.x, corner.y, side, surface.level],
                        page: [page[0], page[1], page[2], reach(*look)],
                    });
                }
            }
        }
        found
    }

    pub(crate) fn version(&self) -> u64 {
        let mut hasher = rustc_hash::FxHasher::default();
        for (id, look) in &self.drawn {
            let version = self.bodies.get(id).map(|body| body.version);
            (id, look, version, self.atlas.side).hash(&mut hasher);
        }
        hasher.finish()
    }

    pub(crate) fn lies(&self, id: SheetId) -> Lie {
        self.bodies.get(&id).map_or_else(Lie::default, |body| Lie {
            level: body.surface.level,
            risen: body.surface.level - body.level,
            still: body.surface.is_still(),
        })
    }

    pub(crate) fn sync<'a>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sheets: impl Iterator<Item = (WaterSheet<'a>, u32)>,
    ) -> bool {
        const KEPT: u64 = 240;
        self.clock += 1;
        self.drawn.clear();
        let mut grown = false;
        let left_out = std::mem::take(&mut self.left_out);
        for (sheet, look) in sheets {
            if sheet.surface.is_empty() {
                continue;
            }
            let fits = match self.bodies.get_mut(&sheet.id) {
                Some(body) if body.version == sheet.version => true,
                Some(body) if same_blocks(&body.surface, sheet.surface) => {
                    body.version = sheet.version;
                    body.surface = Arc::clone(sheet.surface);
                    true
                }
                _ => {
                    let was_out = left_out.get(&sheet.id).copied();
                    self.patch(queue, &sheet)
                        || self.lay(device, queue, &sheet, was_out, &mut grown)
                }
            };
            if !fits {
                continue;
            }
            if let Some(body) = self.bodies.get_mut(&sheet.id) {
                body.seen = self.clock;
                self.drawn.push((sheet.id, look));
            }
        }
        let gone: Vec<SheetId> = self
            .bodies
            .iter()
            .filter(|(_, body)| body.seen + KEPT < self.clock)
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.drop_body(id);
        }
        grown
    }

    fn drop_body(&mut self, id: SheetId) {
        if let Some(body) = self.bodies.remove(&id) {
            self.atlas
                .free
                .extend(body.pages.values().map(|page| page.slot));
        }
    }

    fn has_room(&self, wanted: usize) -> bool {
        let taken: usize = self.bodies.values().map(|body| body.pages.len()).sum();
        let most = (self.largest / WATER_PAGE as u32).pow(2) as usize;
        taken + wanted <= most
    }

    fn lay(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sheet: &WaterSheet,
        was_out: Option<(u64, usize)>,
        grown: &mut bool,
    ) -> bool {
        if let Some((version, wanted)) = was_out
            && version == sheet.version
            && !self.has_room(wanted)
        {
            self.left_out.insert(sheet.id, (version, wanted));
            return false;
        }
        self.drop_body(sheet.id);
        let blocks = blocks_of(sheet.surface);
        let wanted = blocks
            .iter()
            .filter(|(_, block)| matches!(block, Block::Page(_)))
            .count();
        if !self.has_room(wanted) {
            self.left_out.insert(sheet.id, (sheet.version, wanted));
            return false;
        }
        while self.atlas.free.len() < wanted {
            let side = (self.atlas.side * 2).min(self.largest);
            self.atlas = Atlas::new(device, side);
            *grown = true;
            for body in self.bodies.values_mut() {
                for (at, page) in &mut body.pages {
                    let slot = self.atlas.free.pop().expect("four times the room");
                    page.slot = slot;
                    body.tree.put(*at, Some(page.square(&self.atlas)));
                    if let Some(made) = body.surface.page(*at) {
                        self.atlas.write(queue, slot, &made);
                    }
                }
                body.level = body.surface.level;
            }
        }
        let mut pages = FxHashMap::default();
        let mut tree = Tree::new(
            (side_of(LARGEST) / sheet.surface.block_side())
                .log2()
                .round() as u32,
            sheet.surface.endless,
        );
        for (at, block) in &blocks {
            let square = match block {
                Block::Dry => Square::NOTHING,
                Block::Open => Square::OPEN,
                Block::Page(page) => {
                    let slot = self.atlas.free.pop().expect("there is room");
                    self.atlas.write(queue, slot, page);
                    let page = Paged::new(slot, page);
                    pages.insert(*at, page);
                    page.square(&self.atlas)
                }
            };
            tree.put(*at, Some(square));
        }
        let body = Body {
            version: sheet.version,
            surface: Arc::clone(sheet.surface),
            level: sheet.surface.level,
            pages,
            tree,
            seen: self.clock,
        };
        self.bodies.insert(sheet.id, body);
        true
    }

    fn patch(&mut self, queue: &wgpu::Queue, sheet: &WaterSheet) -> bool {
        let Some(body) = self.bodies.get_mut(&sheet.id) else {
            return false;
        };
        let (was, now) = (&body.surface, sheet.surface);
        if was.cell != now.cell
            || was.endless != now.endless
            || was.is_still() != now.is_still()
            || body.level != now.level
        {
            return false;
        }
        let changed = changed_blocks(was, now);
        let mut places: Vec<IVec2> = changed
            .iter()
            .flat_map(|at| (0..9).map(move |step| *at + IVec2::new(step % 3 - 1, step / 3 - 1)))
            .collect();
        places.sort_unstable_by_key(|at| (at.y, at.x));
        places.dedup();
        let blocks: Vec<(IVec2, Option<Block>)> = places
            .into_par_iter()
            .map(|at| (at, has_block(now, at).then(|| block_of(now, at))))
            .collect();
        let new = |(at, block): &&(IVec2, Option<Block>)| {
            matches!(block, Some(Block::Page(_))) && !body.pages.contains_key(at)
        };
        if blocks.iter().filter(new).count() > self.atlas.free.len() {
            return false;
        }
        for (at, block) in blocks {
            let paged = body.pages.remove(&at).map(|page| page.slot);
            let (square, slot) = match &block {
                Some(Block::Page(page)) => {
                    let slot = paged.or_else(|| self.atlas.free.pop());
                    let slot = slot.expect("there is room");
                    self.atlas.write(queue, slot, page);
                    let page = Paged::new(slot, page);
                    body.pages.insert(at, page);
                    (Some(page.square(&self.atlas)), None)
                }
                Some(Block::Open) => (Some(Square::OPEN), paged),
                Some(Block::Dry) => (Some(Square::NOTHING), paged),
                None => (None, paged),
            };
            body.tree.put(at, square);
            self.atlas.free.extend(slot);
        }
        body.version = sheet.version;
        body.surface = Arc::clone(now);
        true
    }

    pub(crate) fn tiles(&mut self, view: &SheetView) -> &[Vec<SheetTile>; TILE_SIZES] {
        self.tiles.iter_mut().for_each(Vec::clear);
        for (id, look) in &self.drawn {
            let Some(body) = self.bodies.get(id) else {
                continue;
            };
            let running = !body.surface.is_still();
            let mut walk = Walk {
                body,
                look: *look,
                eye: view.eye,
                planes: view.frustum.planes(),
                reach: (view.wave_reach)(*look),
                block: body.surface.block_side(),
                texels: body.surface.cell.recip(),
                ends: std::array::from_fn(|spacing| end_of(spacing as u32, running)),
                tiles: &mut self.tiles,
            };
            walk.start();
        }
        &self.tiles
    }
}

pub(crate) const TILE_SIZES: usize = TILE_CELLS.ilog2() as usize + 1;

pub(crate) fn tile_indices() -> (Vec<u16>, [std::ops::Range<u32>; TILE_SIZES]) {
    let mut indices = Vec::new();
    let ranges = std::array::from_fn(|size| {
        let cells = (TILE_CELLS >> size) as u16;
        let start = indices.len() as u32;
        for y in 0..cells {
            for x in 0..cells {
                let at = |x: u16, y: u16| y * (cells + 1) + x;
                indices.extend([
                    at(x, y),
                    at(x, y + 1),
                    at(x + 1, y),
                    at(x + 1, y),
                    at(x, y + 1),
                    at(x + 1, y + 1),
                ]);
            }
        }
        start..indices.len() as u32
    });
    (indices, ranges)
}

fn side_of(level: u32) -> f32 {
    FINEST * TILE_CELLS as f32 * (1u32 << level) as f32
}

fn same_blocks(a: &WaterSurface, b: &WaterSurface) -> bool {
    a.cell == b.cell
        && a.endless == b.endless
        && a.blocks.len() == b.blocks.len()
        && a.blocks.iter().all(|(at, block)| {
            block.flow.is_none()
                && b.blocks
                    .get(at)
                    .is_some_and(|other| Arc::ptr_eq(block, other))
        })
}

fn changed_blocks(a: &WaterSurface, b: &WaterSurface) -> Vec<IVec2> {
    let differs = |at: &IVec2, block: &Arc<WaterBlock>, other: &WaterSurface| {
        let other = other.blocks.get(at);
        other.is_none_or(|other| !Arc::ptr_eq(block, other))
    };
    let new = b.blocks.iter().filter(|(at, block)| differs(at, block, a));
    let gone = a.blocks.keys().filter(|at| !b.blocks.contains_key(at));
    new.map(|(at, _)| *at).chain(gone.copied()).collect()
}

fn spacing_of(spacing: u32) -> f32 {
    FINEST * (1u32 << spacing) as f32
}

fn end_of(spacing: u32, running: bool) -> f32 {
    let spacing = spacing_of(spacing);
    if spacing < 1.0 || !running {
        spacing * REACH
    } else if spacing < RUNNING_WIDEST {
        spacing * RUNNING_REACH
    } else {
        FARTHEST * 2.0
    }
}

struct Walk<'a> {
    body: &'a Body,
    look: u32,
    eye: Vec3,
    planes: [Vec4; 6],
    reach: f32,
    block: f32,
    texels: f32,
    ends: [f32; SPACINGS],
    tiles: &'a mut [Vec<SheetTile>; TILE_SIZES],
}

impl Walk<'_> {
    fn start(&mut self) {
        let side = side_of(LARGEST);
        let eye = Vec2::new(self.eye.x, self.eye.z);
        let (mut low, mut high) = (eye - FARTHEST, eye + FARTHEST);
        let surface = &self.body.surface;
        if !surface.endless {
            low = low.max(Vec2::new(surface.min.x, surface.min.z) - self.block);
            high = high.min(Vec2::new(surface.max.x, surface.max.z) + self.block);
        }
        let low = (low / side).floor().as_ivec2();
        let high = (high / side).floor().as_ivec2();
        for y in low.y..=high.y {
            for x in low.x..=high.x {
                let at = IVec2::new(x, y);
                let square = self.body.tree.root(at);
                let low = at.as_vec2() * side;
                self.visit(square, low, Vec2::ZERO, LARGEST, 0x3f);
            }
        }
    }

    fn visit(&mut self, square: Square, low: Vec2, inside: Vec2, level: u32, cut: u8) {
        if square.kind == Kind::Nothing {
            return;
        }
        let side = side_of(level);
        let water = self.body.surface.level;
        let heights = (
            water + square.low - self.reach,
            water + square.high + self.reach,
        );
        let Some(cut) = cut_by(&self.planes, cut, low, side, heights) else {
            return;
        };
        let min = Vec3::new(low.x, heights.0, low.y);
        let max = Vec3::new(low.x + side, heights.1, low.y + side);
        let away = self.eye.distance_squared(self.eye.clamp(min, max));
        let within = |reach: f32| away < reach * reach;
        if !within(FARTHEST) {
            return;
        }
        let mixed = matches!(square.kind, Kind::Mixed(_));
        if mixed || (level > 0 && within(self.ends[level as usize - 1])) {
            let half = side * 0.5;
            for (place, step) in QUARTERS.into_iter().enumerate() {
                let quarter = self.body.tree.quarter(square, place);
                let step = step.as_vec2() * half;
                let inside = if half < self.block {
                    inside + step
                } else {
                    Vec2::ZERO
                };
                self.visit(quarter, low + step, inside, level - 1, cut);
            }
            return;
        }
        let most = level as usize + TILE_SIZES - 1;
        let spacing = (level as usize..most).find(|spacing| within(self.ends[*spacing]));
        let spacing = spacing.unwrap_or(most) as u32;
        self.push(square.kind, low, inside, level, spacing);
    }

    fn push(&mut self, kind: Kind, low: Vec2, inside: Vec2, level: u32, spacing: u32) {
        let page = if let Kind::Page([x, y]) = kind {
            let inside = inside * self.texels;
            [
                f32::from(x) + 1.0 + inside.x,
                f32::from(y) + 1.0 + inside.y,
                self.texels,
            ]
        } else {
            [0.0; 3]
        };
        let size = spacing - level;
        let end = self.ends[spacing as usize];
        self.tiles[size as usize].push(SheetTile {
            place: [
                low.x,
                low.y,
                spacing_of(spacing),
                (TILE_CELLS >> size) as f32,
            ],
            page,
            body: self.look,
            morph: [end * MORPH_FROM, end],
        });
    }
}

pub(crate) fn wave_reach(height_sigma: f32) -> f32 {
    height_sigma * WAVE_REACH + 0.05
}

const _: () = assert!(TILE_CELLS == WATER_BLOCK);

#[cfg(test)]
mod tests;
