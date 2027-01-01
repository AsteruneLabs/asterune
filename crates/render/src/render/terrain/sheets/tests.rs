use asterune_core_types::terrain::water::{WATER_BLOCK_SAMPLES, WaterBlock, WaterFlow};
use asterune_game_protocol::WaterLook;
use glam::Mat4;

use super::*;

fn block(bed: f32) -> Arc<WaterBlock> {
    Arc::new(WaterBlock {
        bed: Box::new([bed; WATER_BLOCK_SAMPLES]),
        flow: None,
        shore: None,
    })
}

fn sea() -> Arc<WaterSurface> {
    let mut sea = WaterSurface {
        endless: true,
        min: Vec3::NEG_INFINITY,
        max: Vec3::new(f32::INFINITY, 0.0, f32::INFINITY),
        ..WaterSurface::none(2.0)
    };
    for y in -2..2 {
        for x in -2..2 {
            sea.blocks.insert(IVec2::new(x, y), block(-90.0));
        }
    }
    for index in 0..9 {
        let at = IVec2::new(index % 3, 2 + index / 3);
        sea.blocks.insert(at, block(f32::INFINITY));
    }
    sea.blocks.insert(IVec2::X, block(-1.0));
    Arc::new(sea)
}

fn tiles_from(surface: &Arc<WaterSurface>, eye: Vec3) -> Option<Vec<SheetTile>> {
    let gfx = crate::render::Gfx::new_offscreen(8, 8).ok()?;
    let mut sheets = Sheets::new(&gfx.device);
    let sheet = WaterSheet {
        id: (1, false),
        version: 1,
        surface,
        look: WaterLook::default(),
    };
    sheets.sync(&gfx.device, &gfx.queue, std::iter::once((sheet, 0)));
    let everything = Frustum::from_view_projection(Mat4::ZERO);
    let view = SheetView {
        eye,
        frustum: &everything,
        wave_reach: &|_| 0.0,
    };
    Some(sheets.tiles(&view).concat())
}

fn covers(tile: &SheetTile, x: f32, z: f32) -> bool {
    let [left, top, spacing, cells] = tile.place;
    let side = spacing * cells;
    (left..left + side).contains(&x) && (top..top + side).contains(&z)
}

#[test]
fn tiles_cover_only_water_without_overlap() {
    let Some(tiles) = tiles_from(&sea(), Vec3::new(3.0, 2.0, -5.0)) else {
        return;
    };
    let over = |x: f32, z: f32| tiles.iter().filter(|tile| covers(tile, x, z)).count();
    for (x, z) in [
        (-1.0, -1.0),
        (40.0, 5.0),
        (63.0, 31.0),
        (100.0, -700.0),
        (-9000.0, 12_000.0),
    ] {
        assert_eq!(over(x, z), 1, "at {x}, {z}");
    }
    assert_eq!(over(48.0, 112.0), 0);
}

#[test]
fn shallow_water_is_drawn_from_page() {
    let Some(tiles) = tiles_from(&sea(), Vec3::new(3.0, 2.0, -5.0)) else {
        return;
    };
    let tile = |x: f32, z: f32| tiles.iter().find(|tile| covers(tile, x, z)).unwrap();
    assert_eq!(tile(40.0, 5.0).page[2], 0.5, "half a texel to the metre");
    assert_eq!(tile(-9000.0, 0.0).page[2], 0.0);
}

#[test]
fn adjacent_water_lods_differ_by_at_most_one_step() {
    let Some(tiles) = tiles_from(&sea(), Vec3::new(3.0, 2.0, -5.0)) else {
        return;
    };
    let spacing = |x: f32| {
        tiles
            .iter()
            .find(|tile| covers(tile, -x, -40.0))
            .unwrap()
            .place[2]
    };
    let mut last = spacing(1.0);
    assert!(last <= 0.5);
    for step in 1..4000 {
        let next = spacing(step as f32 * 2.0);
        assert!(next == last || next == last * 2.0, "{last} beside {next}");
        last = next;
    }
    assert!(last >= 64.0);
}

#[test]
fn distant_water_preserves_waterfalls() {
    let running = |bed: f32| WaterBlock {
        flow: Some(WaterFlow {
            surface: Box::new([bed + 1.0; WATER_BLOCK_SAMPLES]),
            velocity: Box::new([[0.0; 2]; WATER_BLOCK_SAMPLES]),
            foam: Box::new([0; WATER_BLOCK_SAMPLES]),
        }),
        ..WaterBlock::clone(&block(bed))
    };
    let mut river = WaterSurface {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(3200.0, 100.0, 16.0),
        ..WaterSurface::none(1.0)
    };
    for x in 0..200 {
        let block = Arc::new(running(100.0 - x as f32 * 0.5));
        river.blocks.insert(IVec2::new(x, 0), block);
    }
    let Some(tiles) = tiles_from(&Arc::new(river), Vec3::new(0.0, 101.0, 8.0)) else {
        return;
    };
    let widest = |from: f32, to: f32| {
        let there = tiles
            .iter()
            .filter(|tile| (from..to).contains(&tile.place[0]));
        there.map(|tile| tile.place[2]).fold(0.0, f32::max)
    };
    assert!(widest(0.0, 90.0) <= 1.0);
    assert_eq!(widest(100.0, 350.0), 1.0);
    assert_eq!(widest(2000.0, 3200.0), 4.0);
}

#[test]
fn tile_indices_cover_every_cell() {
    let (indices, ranges) = tile_indices();
    assert_eq!(indices.len() as u32, ranges[TILE_SIZES - 1].end);
    for (size, range) in ranges.iter().enumerate() {
        let cells = 16u32 >> size;
        assert_eq!(range.len() as u32, cells * cells * 6);
        let of = &indices[range.start as usize..range.end as usize];
        assert_eq!(
            of.iter().copied().max(),
            Some(((cells + 1) * (cells + 1) - 1) as u16)
        );
    }
}

fn wet_map(sheets: &Sheets, gfx: &crate::render::Gfx) -> impl Fn(f32, f32) -> [f32; 2] {
    use crate::render::buffers;
    use crate::render::terrain::waterside::Waterside;
    const SIDE: u32 = 512;
    let map = Waterside::new(&gfx.device);
    map.ask(Vec3::ZERO, sheets.version(), |window| {
        sheets.beside(window, &|_| 0.25)
    });
    let mut encoder = gfx.device.create_command_encoder(&Default::default());
    map.run(&gfx.device, &gfx.queue, &mut encoder, || sheets.views());
    let buffer = buffers::readback(&gfx.device, "wet_map", u64::from(SIDE * SIDE * 4));
    encoder.copy_texture_to_buffer(
        map.view.texture().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIDE * 4),
                rows_per_image: None,
            },
        },
        map.view.texture().size(),
    );
    gfx.queue.submit(Some(encoder.finish()));
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    let bytes = buffer.slice(..).get_mapped_range().expect("it is mapped");
    let halves: Vec<[u16; 2]> = bytemuck::pod_collect_to_vec(&bytes);
    move |x, z| {
        let texel = |at: f32| ((at + 128.0) * 2.0) as usize;
        let [wet, under] = halves[texel(z) * SIDE as usize + texel(x)];
        let value = crate::render::lighting::probes::f16_to_f32;
        [value(wet), -value(under)]
    }
}

#[test]
fn wetness_falls_off_with_shore_distance() {
    let Ok(gfx) = crate::render::Gfx::new_offscreen(8, 8) else {
        return;
    };
    let mut bed = Box::new([f32::INFINITY; WATER_BLOCK_SAMPLES]);
    for (index, bed) in bed.iter_mut().enumerate() {
        let x = (index as i32 % WATER_BLOCK) as f32 * 2.0;
        if x < 16.0 {
            *bed = 3.0 - (16.0 - x) * 0.25;
        }
    }
    let mut bay = WaterSurface {
        level: 3.0,
        min: Vec3::ZERO,
        max: Vec3::new(32.0, 3.0, 32.0),
        ..WaterSurface::none(2.0)
    };
    let shallow = WaterBlock {
        bed,
        flow: None,
        shore: None,
    };
    bay.blocks.insert(IVec2::ZERO, Arc::new(shallow));
    let bay = Arc::new(bay);
    let mut sheets = Sheets::new(&gfx.device);
    let sheet = WaterSheet {
        id: (1, false),
        version: 1,
        surface: &bay,
        look: WaterLook::default(),
    };
    sheets.sync(&gfx.device, &gfx.queue, std::iter::once((sheet, 0)));
    let map = wet_map(&sheets, &gfx);
    let close = |found: f32, expected: f32| (found - expected).abs() < 0.05;
    let [wet, under] = map(6.25, 12.25);
    assert!(close(wet, 3.25) && close(under, 0.5625), "{wet} {under}");
    let [wet, _] = map(17.0, 12.25);
    assert!(close(wet, 3.25), "a step up the beach: {wet}");
    assert!(map(29.0, 12.0)[0] < 2.8, "{:?}", map(29.0, 12.0));
    for (x, z) in [(-50.0, 12.0), (90.0, 90.0)] {
        assert!(map(x, z)[0] < -100.0, "{:?} at {x}, {z}", map(x, z));
    }
}

#[test]
fn wet_map_tracks_visible_water_bodies() {
    let Ok(gfx) = crate::render::Gfx::new_offscreen(8, 8) else {
        return;
    };
    let mut sheets = Sheets::new(&gfx.device);
    let surface = sea();
    let mut versions = Vec::new();
    for version in [1, 1, 2] {
        let sheet = WaterSheet {
            id: (1, false),
            version,
            surface: &surface,
            look: WaterLook::default(),
        };
        sheets.sync(&gfx.device, &gfx.queue, std::iter::once((sheet, 0)));
        versions.push(sheets.version());
    }
    assert_eq!(versions[0], versions[1]);
    assert_ne!(versions[1], versions[2]);
}

fn pond(beds: &[(i32, f32)]) -> WaterSurface {
    let mut pond = WaterSurface {
        level: 3.0,
        ..WaterSurface::none(2.0)
    };
    for (x, bed) in beds {
        pond.blocks.insert(IVec2::X * *x, block(*bed));
    }
    bound(&mut pond);
    pond
}

fn bound(pond: &mut WaterSurface) {
    let along = |at: i32| at as f32 * 32.0;
    let blocks = || pond.blocks.keys().map(|at| at.x);
    let (first, last) = (blocks().min().unwrap(), blocks().max().unwrap());
    pond.min = Vec3::new(along(first), -90.0, 0.0);
    pond.max = Vec3::new(along(last + 1), 3.0, 32.0);
}

#[test]
fn incremental_water_update_matches_rebuild() {
    let Ok(gfx) = crate::render::Gfx::new_offscreen(8, 8) else {
        return;
    };
    let before = Arc::new(pond(&[
        (-3, 1.0),
        (-2, 1.0),
        (-1, 2.0),
        (0, 1.0),
        (1, -60.0),
    ]));
    let mut after = WaterSurface::clone(&before);
    after.blocks.remove(&IVec2::new(-3, 0));
    after.blocks.insert(IVec2::NEG_X, block(-60.0));
    after.blocks.insert(IVec2::new(2, 0), block(2.5));
    bound(&mut after);
    let after = Arc::new(after);
    let show = |sheets: &mut Sheets, version, surface| {
        let sheet = WaterSheet {
            id: (1, false),
            version,
            surface,
            look: WaterLook::default(),
        };
        sheets.sync(&gfx.device, &gfx.queue, std::iter::once((sheet, 0)));
    };
    let (mut kept, mut fresh) = (Sheets::new(&gfx.device), Sheets::new(&gfx.device));
    show(&mut kept, 1, &before);
    show(&mut kept, 2, &after);
    show(&mut fresh, 1, &after);
    assert_eq!(kept.atlas.free.len(), fresh.atlas.free.len());

    let everything = Frustum::from_view_projection(Mat4::ZERO);
    let view = SheetView {
        eye: Vec3::new(0.0, 9.0, 10.0),
        frustum: &everything,
        wave_reach: &|_| 0.0,
    };
    let places = |sheets: &mut Sheets| {
        let mut tiles: Vec<_> = sheets.tiles(&view).concat();
        tiles.sort_by(|a, b| a.place.partial_cmp(&b.place).unwrap());
        let of = |tile: &SheetTile| (tile.place, tile.page[2]);
        tiles.iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(places(&mut kept), places(&mut fresh));
    let (kept, fresh) = (wet_map(&kept, &gfx), wet_map(&fresh, &gfx));
    for x in (-110..110).step_by(3) {
        let at = (x as f32 + 0.25, 12.25);
        assert_eq!(kept(at.0, at.1), fresh(at.0, at.1), "at {at:?}");
    }
}

#[test]
fn wetness_covers_submerged_ground() {
    let Ok(gfx) = crate::render::Gfx::new_offscreen(8, 8) else {
        return;
    };
    let runs = |index: usize| index as i32 % WATER_BLOCK <= 9;
    let sheet = WaterBlock {
        bed: Box::new([2.0; WATER_BLOCK_SAMPLES]),
        flow: Some(WaterFlow {
            surface: Box::new(std::array::from_fn(|index| {
                if runs(index) { 2.5 } else { f32::NEG_INFINITY }
            })),
            velocity: Box::new([[1.0, 0.0]; WATER_BLOCK_SAMPLES]),
            foam: Box::new([0; WATER_BLOCK_SAMPLES]),
        }),
        shore: None,
    };
    let mut surface = WaterSurface {
        level: 2.5,
        min: Vec3::new(0.0, 2.0, 0.0),
        max: Vec3::new(16.0, 2.5, 16.0),
        ..WaterSurface::none(1.0)
    };
    surface.blocks.insert(IVec2::ZERO, Arc::new(sheet));
    let surface = Arc::new(surface);
    let mut sheets = Sheets::new(&gfx.device);
    let sheet = WaterSheet {
        id: (1, true),
        version: 1,
        surface: &surface,
        look: WaterLook::default(),
    };
    sheets.sync(&gfx.device, &gfx.queue, std::iter::once((sheet, 0)));
    let map = wet_map(&sheets, &gfx);
    for x in [5.25, 9.25, 9.75, 10.25] {
        let [wet, under] = map(x, 8.25);
        assert!(
            wet > 2.0 && (under - 2.0).abs() < 0.1,
            "{wet} {under} at {x}"
        );
    }
    assert!(map(15.25, 8.25)[0] < 1.0, "{:?}", map(15.25, 8.25));
}

#[test]
fn pending_water_body_waits_for_free_slot() {
    let Ok(gfx) = crate::render::Gfx::new_offscreen(8, 8) else {
        return;
    };
    let ponds = [pond(&[(0, 1.0)]), pond(&[(40, 1.0)])].map(Arc::new);
    let mut sheets = Sheets::new(&gfx.device);
    let side = WATER_PAGE as u32 * 3;
    (sheets.largest, sheets.atlas) = (side, Atlas::new(&gfx.device, side));
    let mut show = |shown: &[usize]| {
        let shown = shown.iter().map(|at| {
            let sheet = WaterSheet {
                id: (*at as u64, false),
                version: 1,
                surface: &ponds[*at],
                look: WaterLook::default(),
            };
            (sheet, 0)
        });
        assert!(
            !sheets.sync(&gfx.device, &gfx.queue, shown),
            "it cannot grow"
        );
        let eye = |x: f32| sheets.hold(Vec3::new(x, 2.0, 16.0));
        [eye(16.0), eye(40.0 * 32.0 + 16.0)]
    };
    assert_eq!(show(&[0, 1]), [true, false]);
    assert_eq!(show(&[0, 1]), [true, false]);
    assert_eq!(show(&[1]), [false, false]);
    let after = (0..400).map(|_| show(&[1])).last();
    assert_eq!(after, Some([false, true]));
}
