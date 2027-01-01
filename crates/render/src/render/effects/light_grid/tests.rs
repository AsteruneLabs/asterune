use asterune_runtime::{Aabb, PrimitiveCollider};

use super::*;

#[test]
fn light_grid_blur_matches_reference() {
    let mut grid = LightGrid::new([3, 1, 1], Vec3::ZERO, 1.0);
    grid.clear(Vec3::ZERO);
    grid.cells[0] = Vec3::ONE;
    grid.blur_local();
    assert_eq!(grid.cells[1].x, 7.0 / 255.0);

    let mut quantized = LightGrid::new([1, 1, 1], Vec3::ZERO, 1.0);
    quantized.clear(Vec3::ZERO);
    quantized.inject(LocalLight {
        kind: LightKind::Point,
        position: Vec3::splat(0.5),
        color: Vec3::splat(0.5),
        brightness: 0.5,
        range: 10.0,
        shadows: false,
        ..Default::default()
    });
    assert_eq!(quantized.cells[0], Vec3::splat(64.0 / 255.0));
}

#[test]
fn legacy_grid_roof_occlusion() {
    use asterune_runtime::instance::object::Shape;
    use asterune_runtime::{Aabb, PrimitiveCollider};

    assert_eq!(skylight_power_curve(0), 0);
    assert_eq!(skylight_power_curve(255), 252);
    let roof = PrimitiveCollider {
        object: Some(1),
        body: None,
        position: Vec3::new(2.8, 2.8, 2.8),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::new(3.36, 0.56, 3.36),
        shape: Shape::Block,
        bounds: Aabb::from_center_size(Vec3::new(2.8, 2.8, 2.8), Vec3::new(3.36, 0.56, 3.36)),
        mesh: None,
        climbable: false,
    };
    let mut grid = LightGrid::new([5, 3, 5], Vec3::ZERO, 1.12);
    grid.voxelize(&[LightOccluder {
        surface: None,
        collider: roof,
        opacity: 1.0,
    }]);
    grid.seed_skylight(true, true);
    let cells = grid.gpu_cells(Vec3::ONE, 0.0);
    assert!(
        cells[grid.index(2, 0, 2)][0] < cells[grid.index(0, 0, 0)][0],
        "a roofed column should receive less sky irradiance than an open column"
    );
}

fn unevenly_occupied_grid() -> LightGrid {
    let mut grid = LightGrid::new([5, 3, 7], Vec3::ZERO, 1.0);
    for (i, occupancy) in grid.occupancy.iter_mut().enumerate() {
        *occupancy = [0.0, 0.0, 1.0, 0.3, 0.0, 0.75, 0.0][i * i % 7];
    }
    grid
}

#[test]
fn sky_seed_averages_eight_neighbours_above() {
    let mut grid = unevenly_occupied_grid();
    let [size_x, size_y, size_z] = grid.size;
    let mut expected = vec![0.0; grid.skylight.len()];
    let mut leaving = std::collections::HashMap::new();
    for y in (0..size_y).rev() {
        for (z, x) in (0..size_z).flat_map(|z| (0..size_x).map(move |x| (z, x))) {
            let mut sum = 0;
            for (dz, dx) in (-1..=1).flat_map(|dz| (-1..=1).map(move |dx| (dz, dx))) {
                if (dz, dx) != (0, 0) {
                    let above = (x as i32 + dx, y + 1, z as i32 + dz);
                    sum += leaving.get(&above).copied().unwrap_or(255);
                }
            }
            let light = (sum + 7) / 8;
            let index = grid.index(x, y, z);
            expected[index] = light as f32 / 255.0;
            let blocked = (grid.occupancy[index] * 255.0).round() as i32;
            leaving.insert((x as i32, y, z as i32), (light - blocked).max(0));
        }
    }
    grid.seed_skylight(true, false);
    assert_eq!(grid.skylight, expected);
}

#[test]
fn skylight_spreads_both_ways_along_each_axis() {
    const FALLOFF: f32 = 0.8;
    let mut grid = unevenly_occupied_grid();
    for (i, light) in grid.skylight.iter_mut().enumerate() {
        *light = (i * 37 % 101) as f32 / 400.0;
    }
    let [size_x, size_y, size_z] = grid.size;
    let mut expected = grid.skylight.clone();
    for _ in 0..2 {
        for (length, stride) in [(size_x, 1), (size_y, size_x), (size_z, size_x * size_y)] {
            let starts = (0..expected.len()).filter(|i| i / stride % length == 0);
            for start in starts {
                let line: Vec<usize> = (0..length).map(|step| start + step * stride).collect();
                let mut spread = |cells: &mut dyn Iterator<Item = &usize>| {
                    let mut carried = 0.0_f32;
                    for &cell in cells {
                        let open = 1.0 - grid.occupancy[cell];
                        carried = (carried * FALLOFF * open).max(expected[cell]);
                        expected[cell] = carried;
                    }
                };
                spread(&mut line.iter());
                spread(&mut line.iter().rev());
            }
        }
    }
    grid.diffuse_skylight(FALLOFF, 2);
    assert_eq!(grid.skylight, expected);
}

#[test]
fn legacy_grid_alpha_is_directional_visibility() {
    use asterune_runtime::instance::object::Shape;
    use asterune_runtime::{Aabb, PrimitiveCollider};

    assert_eq!(directional_contribution(Vec3::Y), [0, 256, 0]);
    assert_eq!(
        directional_contribution(Vec3::new(1.0, 1.0, 1.0)),
        [85, 86, 85]
    );

    let roof = PrimitiveCollider {
        object: Some(3),
        body: None,
        position: Vec3::new(2.0, 10.0, 2.0),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::new(3.8, 2.0, 3.8),
        shape: Shape::Block,
        bounds: Aabb::from_center_size(Vec3::new(2.0, 10.0, 2.0), Vec3::new(3.8, 2.0, 3.8)),
        mesh: None,
        climbable: false,
    };
    let mut grid = LightGrid::new([3, 3, 1], Vec3::ZERO, 4.0);
    grid.voxelize(&[LightOccluder {
        surface: None,
        collider: roof,
        opacity: 1.0,
    }]);
    grid.seed_directional(true, Vec3::Y);
    let cells = grid.gpu_cells(Vec3::ZERO, 0.0);
    assert!(
        cells[grid.index(0, 0, 0)][3] < cells[grid.index(2, 0, 0)][3],
        "RGBA alpha must retain coarse global-sun occlusion"
    );

    grid.seed_directional(false, Vec3::Y);
    assert!(
        grid.gpu_cells(Vec3::ZERO, 0.0)
            .iter()
            .all(|cell| cell[3] == 1.0)
    );
}

#[test]
fn legacy_grid_cache_reuses_within_hysteresis() {
    let mut cache = LegacyLightGridCache::default();
    assert!(cache.update(Vec3::ZERO, &[], &[], false, Vec3::Y, Vec3::ZERO, false));
    assert_eq!(cache.rebuild_count(), 1);
    assert_eq!(cache.size(), [128, 64, 128]);
    assert_eq!(cache.cells().len(), 128 * 64 * 128);

    assert!(!cache.update(
        Vec3::new(4.0, 0.0, 4.0),
        &[],
        &[],
        false,
        Vec3::Y,
        Vec3::ZERO,
        false,
    ));
    assert_eq!(cache.rebuild_count(), 1);

    assert!(cache.update(
        Vec3::new(300.0, 0.0, 0.0),
        &[],
        &[],
        false,
        Vec3::Y,
        Vec3::ZERO,
        false,
    ));
    assert_eq!(cache.rebuild_count(), 2);

    let collider = PrimitiveCollider {
        object: Some(9),
        body: None,
        position: Vec3::new(300.0, 2.0, 0.0),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::splat(4.0),
        shape: asterune_runtime::instance::object::Shape::Block,
        bounds: Aabb::from_center_size(Vec3::new(300.0, 2.0, 0.0), Vec3::splat(4.0)),
        mesh: None,
        climbable: false,
    };
    let mut occluder = LightOccluder {
        surface: None,
        collider,
        opacity: 1.0,
    };
    assert!(cache.update(
        Vec3::new(300.0, 0.0, 0.0),
        &[occluder.clone()],
        &[],
        false,
        Vec3::Y,
        Vec3::ZERO,
        false,
    ));
    occluder.opacity = 0.25;
    assert!(cache.update(
        Vec3::new(300.0, 0.0, 0.0),
        &[occluder],
        &[],
        false,
        Vec3::Y,
        Vec3::ZERO,
        false,
    ));
    assert_eq!(cache.rebuild_count(), 4);
}

#[test]
fn legacy_grid_relights_after_cell_change() {
    let mut cache = LegacyLightGridCache::default();
    let cell = LEGACY_LIGHT_GRID_CELL_SIZE;
    let mut update = |shift: f32| {
        let position = Vec3::new(0.5 + shift, 4.5, 0.5) * cell;
        let size = Vec3::splat(0.9 * cell);
        let roof = LightOccluder {
            surface: None,
            collider: PrimitiveCollider {
                object: Some(9),
                body: None,
                position,
                rotation: glam::Quat::IDENTITY,
                size,
                shape: asterune_runtime::instance::object::Shape::Block,
                bounds: Aabb::from_center_size(position, size),
                mesh: None,
                climbable: false,
            },
            opacity: 1.0,
        };
        let relit = cache.update(Vec3::ZERO, &[roof], &[], true, Vec3::Y, Vec3::ZERO, true);
        (relit, cache.rebuild_count())
    };
    assert_eq!(update(0.0), (true, 1));
    assert_eq!(update(0.01), (false, 1));
    assert_eq!(update(0.02), (false, 1));
    assert_eq!(update(1.0), (true, 2));
    assert_eq!(update(1.0), (false, 2));
    assert_eq!(update(0.0), (true, 3));
}

#[test]
fn light_grid_idle_on_subcell_motion() {
    let mut scheduler = LegacyLightGridScheduler::default();
    assert!(
        scheduler
            .update(
                Vec3::splat(0.28),
                &std::sync::Arc::from([]),
                &[],
                true,
                Vec3::Y,
                Vec3::splat(0.1),
                false
            )
            .is_some()
    );
    for focus in [Vec3::splat(0.308), Vec3::splat(1.117), Vec3::splat(0.0028)] {
        assert!(
            scheduler
                .update(
                    focus,
                    &std::sync::Arc::from([]),
                    &[],
                    true,
                    Vec3::Y,
                    Vec3::splat(0.1),
                    false
                )
                .is_none()
        );
        assert!(!scheduler.took_job());
        assert!(!scheduler.has_in_flight_rebuild());
        assert_eq!(
            LightGrid::camera_centered(focus).origin,
            LightGrid::camera_centered(
                (focus / LEGACY_LIGHT_GRID_CELL_SIZE).floor() * LEGACY_LIGHT_GRID_CELL_SIZE
            )
            .origin
        );
    }
    scheduler.update(
        Vec3::splat(-0.0028),
        &std::sync::Arc::from([]),
        &[],
        true,
        Vec3::Y,
        Vec3::splat(0.1),
        false,
    );
    assert!(scheduler.took_job());
    assert!(scheduler.has_in_flight_rebuild());
}

#[test]
fn legacy_lighting_rebuilds_off_thread() {
    let mut scheduler = LegacyLightGridScheduler::default();
    let initial = scheduler
        .update(
            Vec3::ZERO,
            &std::sync::Arc::from([]),
            &[],
            true,
            Vec3::Y,
            Vec3::splat(0.1),
            false,
        )
        .expect("first complete volume is available immediately");
    assert_eq!(initial.len(), LEGACY_LIGHT_GRID_CELL_COUNT);

    assert!(
        scheduler
            .update(
                Vec3::ZERO,
                &std::sync::Arc::from([]),
                &[],
                true,
                Vec3::new(0.01, 0.99995, 0.0).normalize(),
                Vec3::splat(0.101),
                false,
            )
            .is_none()
    );
    assert!(scheduler.has_in_flight_rebuild());
    assert_eq!(scheduler.size(), LEGACY_LIGHT_GRID_SIZE);
}

#[test]
fn place_change_discards_light_grid() {
    let mut scheduler = LegacyLightGridScheduler::default();
    let job = |scheduler: &mut LegacyLightGridScheduler, sun: Vec3| {
        scheduler.update(
            Vec3::ZERO,
            &std::sync::Arc::from([]),
            &[],
            true,
            sun,
            Vec3::splat(0.1),
            false,
        )
    };
    assert!(job(&mut scheduler, Vec3::Y).is_some());
    let old_sun = Vec3::new(0.01, 0.99995, 0.0).normalize();
    assert!(job(&mut scheduler, old_sun).is_none());
    assert!(scheduler.has_in_flight_rebuild());

    scheduler.forget_place();
    assert_eq!(
        scheduler.size(),
        [0; 3],
        "the old place's volume is not drawn on the new one"
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut uploaded = None;
    while uploaded.is_none() && std::time::Instant::now() < deadline {
        uploaded = job(&mut scheduler, Vec3::Y);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let cells = uploaded.expect("the new place's volume arrives");
    assert_eq!(cells.len(), LEGACY_LIGHT_GRID_CELL_COUNT);
    assert_eq!(scheduler.size(), LEGACY_LIGHT_GRID_SIZE);
    assert!(
        job(&mut scheduler, Vec3::Y).is_none() && !scheduler.has_in_flight_rebuild(),
        "the new place's job is what the scheduler holds as complete"
    );
}

#[test]
fn legacy_grid_detects_local_light_blockers() {
    use asterune_runtime::instance::object::Shape;
    use asterune_runtime::{Aabb, PrimitiveCollider};

    let wall = PrimitiveCollider {
        object: Some(2),
        body: None,
        position: Vec3::new(10.0, 2.0, 2.0),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::new(3.8, 3.8, 3.8),
        shape: Shape::Block,
        bounds: Aabb::from_center_size(Vec3::new(10.0, 2.0, 2.0), Vec3::new(3.8, 3.8, 3.8)),
        mesh: None,
        climbable: false,
    };
    let mut grid = LightGrid::new([5, 1, 1], Vec3::ZERO, 4.0);
    grid.voxelize(&[LightOccluder {
        surface: None,
        collider: wall,
        opacity: 1.0,
    }]);
    let mask = grid.local_shadow_mask(Vec3::new(2.0, 2.0, 2.0));
    assert!(mask[grid.index(4, 0, 0)] < 255);

    let mut fractional = LightGrid::new([3, 1, 1], Vec3::ZERO, 1.0);
    let blocker = fractional.index(1, 0, 0);
    fractional.occupancy[blocker] = 128.0 / 255.0;
    let mask = fractional.local_shadow_mask(Vec3::splat(0.5));
    assert_eq!(mask[fractional.index(0, 0, 0)], 255);
    assert_eq!(mask[fractional.index(1, 0, 0)], 127);
    assert_eq!(mask[fractional.index(2, 0, 0)], 127);
}

#[test]
fn bounded_injection_matches_full_volume() {
    for position in [
        Vec3::splat(-20.0),
        Vec3::ZERO,
        Vec3::new(12.5, 3.0, 8.0),
        Vec3::splat(200.0),
    ] {
        for kind in [
            LightKind::Point,
            LightKind::Spot {
                direction: Vec3::X,
                angle: 90.0,
            },
            LightKind::Surface {
                direction: Vec3::Y,
                angle: 120.0,
                axis_u: Vec3::new(25.0, 0.0, 25.0),
                axis_v: Vec3::new(-4.0, 0.0, 4.0),
            },
        ] {
            for shadows in [false, true] {
                let light = LocalLight {
                    position,
                    kind,
                    color: Vec3::new(0.8, 0.3, 0.9),
                    brightness: 2.0,
                    range: 15.0,
                    shadows,
                    ..Default::default()
                };
                let mut grid = LightGrid::new([16, 8, 16], Vec3::splat(-16.0), 4.0);
                for i in (0..grid.occupancy.len()).step_by(7) {
                    grid.occupancy[i] = 0.5;
                }
                let shadow_mask = (shadows && !matches!(kind, LightKind::Surface { .. }))
                    .then(|| grid.local_shadow_mask(position));
                let mut reference = Vec::new();
                for z in 0..16 {
                    for y in 0..8 {
                        for x in 0..16 {
                            let index = grid.index(x, y, z);
                            let shadow = shadow_mask
                                .as_ref()
                                .map_or(1.0, |m| f32::from(m[index]) / 255.0);
                            let factor =
                                (light.attenuation(grid.cell_center(x, y, z)) * shadow * 65536.0
                                    + 0.5) as u32;
                            reference.push(light.color.map(|channel| {
                                let color = (channel * 255.0 + 0.5) as u32;
                                ((color * factor) >> 16).min(255) as f32 / 255.0
                            }));
                        }
                    }
                }
                grid.inject(light);
                assert_eq!(grid.cells, reference, "{light:?}");
            }
        }
    }
}

#[test]
fn surface_occlusion_excludes_interior_cells() {
    use asterune_runtime::instance::object::Shape;

    let collider = PrimitiveCollider {
        object: Some(1),
        body: None,
        position: Vec3::new(10.0, 6.0, 10.0),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::new(20.0, 12.0, 20.0),
        shape: Shape::Block,
        bounds: Aabb::from_center_size(Vec3::new(10.0, 6.0, 10.0), Vec3::new(20.0, 12.0, 20.0)),
        mesh: None,
        climbable: false,
    };
    let roof: Vec<glam::IVec3> = (0..2)
        .flat_map(|x| (0..5).map(move |z| glam::IVec3::new(x, 2, z)))
        .collect();
    let mut grid = LightGrid::new([5, 3, 5], Vec3::ZERO, 4.0);
    grid.voxelize(&[LightOccluder {
        surface: Some(crate::render::effects::SurfaceCells(roof.into())),
        collider,
        opacity: 1.0,
    }]);
    grid.seed_skylight(true, true);
    let cells = grid.gpu_cells(Vec3::ONE, 0.0);
    let under_roof = cells[grid.index(0, 0, 2)][0];
    let open = cells[grid.index(4, 0, 2)][0];
    assert!(
        under_roof < open,
        "{under_roof} under the roof, {open} beside it"
    );
    assert_eq!(
        grid.occupancy[grid.index(4, 1, 2)],
        0.0,
        "the box's open side is open"
    );
}

fn cell(value: f32) -> [f32; 4] {
    [value, value + 0.25, value + 0.5, value + 0.75]
}

fn grid_buffer(gfx: &crate::render::Gfx, cells: &[[f32; 4]]) -> wgpu::Buffer {
    wgpu::util::DeviceExt::create_buffer_init(
        &gfx.device,
        &wgpu::util::BufferInitDescriptor {
            label: Some("grid"),
            contents: bytemuck::cast_slice(cells),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        },
    )
}

fn cells_after(
    gfx: &crate::render::Gfx,
    mut encoder: wgpu::CommandEncoder,
    grid: &wgpu::Buffer,
) -> Vec<[f32; 4]> {
    let readback = gfx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("grid readback"),
        size: grid.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(grid, 0, &readback, 0, grid.size());
    gfx.queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gfx.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = readback.slice(..).get_mapped_range().unwrap();
    bytemuck::cast_slice(&mapped).to_vec()
}

#[test]
fn staged_upload_copies_each_run_to_cells() {
    let gfx = crate::render::Gfx::new_offscreen(8, 8).expect("light grid test device");
    let before = vec![cell(0.0); 400];
    let mut after = before.clone();
    after[3] = cell(1.0);
    after[300] = cell(2.0);
    after[399] = cell(3.0);
    let mut upload = LegacyLightGridUpload::changes(&before, &after);
    assert_eq!(upload.runs.len(), 3);
    upload.stage(&gfx.device);
    let grid = grid_buffer(&gfx, &before);
    let mut encoder = gfx.device.create_command_encoder(&Default::default());
    upload.copy(&mut encoder, &grid);
    assert_eq!(cells_after(&gfx, encoder, &grid), after);
}

#[test]
fn unstaged_upload_follows_staged_upload() {
    let mut gfx = crate::render::Gfx::new_offscreen(8, 8).expect("light grid test device");
    let grid = grid_buffer(&gfx, &[cell(0.0); 4]);
    gfx.legacy_light_grid_buf = grid.clone();
    let mut older = LegacyLightGridUpload::full(vec![cell(1.0); 4]);
    older.stage(&gfx.device);
    gfx.write_legacy_light_grid(older);
    gfx.write_legacy_light_grid(LegacyLightGridUpload::full(vec![cell(2.0); 4]));
    let mut encoder = gfx.device.create_command_encoder(&Default::default());
    gfx.copy_light_grid(&mut encoder);
    assert_eq!(cells_after(&gfx, encoder, &grid), [cell(2.0); 4]);
}

#[test]
fn flush_light_grid_submits_staged_copies() {
    let mut gfx = crate::render::Gfx::new_offscreen(8, 8).expect("light grid test device");
    let grid = grid_buffer(&gfx, &[cell(0.0); 4]);
    gfx.legacy_light_grid_buf = grid.clone();
    let mut staged = LegacyLightGridUpload::full(vec![cell(1.0); 4]);
    staged.stage(&gfx.device);
    gfx.write_legacy_light_grid(staged);
    gfx.flush_light_grid();
    let encoder = gfx.device.create_command_encoder(&Default::default());
    assert_eq!(cells_after(&gfx, encoder, &grid), [cell(1.0); 4]);
    gfx.write_legacy_light_grid(LegacyLightGridUpload::full(vec![cell(2.0); 4]));
    let encoder = gfx.device.create_command_encoder(&Default::default());
    assert_eq!(cells_after(&gfx, encoder, &grid), [cell(2.0); 4]);
}

#[test]
fn light_grid_collects_rebuild_without_update() {
    let mut scheduler = LegacyLightGridScheduler::default();
    let update = |scheduler: &mut LegacyLightGridScheduler, ambient: f32| {
        scheduler.update(
            Vec3::ZERO,
            &std::sync::Arc::from([]),
            &[],
            true,
            Vec3::Y,
            Vec3::splat(ambient),
            false,
        )
    };
    assert!(scheduler.ready(Vec3::ZERO), "nothing made yet");
    update(&mut scheduler, 0.1).expect("the first volume");
    let ready_by = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !scheduler.ready(Vec3::ZERO) {
        assert!(std::time::Instant::now() < ready_by, "never ready again");
        std::thread::yield_now();
    }
    assert!(update(&mut scheduler, 0.4).is_none());
    assert!(scheduler.took_job());
    assert!(!scheduler.ready(Vec3::ZERO), "one rebuild at a time");
    let upload = loop {
        assert!(std::time::Instant::now() < ready_by, "never finished");
        if let Some(upload) = scheduler.collect() {
            break upload;
        }
        std::thread::yield_now();
    };
    assert!(
        upload.runs.iter().any(|(_, cells)| !cells.is_empty()),
        "the new light"
    );
    assert!(!scheduler.has_in_flight_rebuild());
    assert!(!scheduler.took_job());
    assert!(scheduler.collect().is_none(), "handed over once");
}

#[test]
fn sky_light_grid_throttle_lifts_when_focus_moves() {
    let ready = |skylight_only: bool, focus: Vec3| {
        let mut scheduler = LegacyLightGridScheduler::default();
        let occluders = std::sync::Arc::from([]);
        scheduler.update(
            Vec3::ZERO,
            &occluders,
            &[],
            true,
            Vec3::Y,
            Vec3::splat(0.1),
            skylight_only,
        );
        scheduler.last_rebuild_ms = 0.0;
        scheduler.last_rebuild_finished =
            Some(Instant::now() + std::time::Duration::from_secs(600));
        scheduler.ready(focus)
    };
    assert!(!ready(true, Vec3::splat(0.1)));
    assert!(ready(true, Vec3::X * LEGACY_LIGHT_GRID_CELL_SIZE));
    assert!(ready(false, Vec3::splat(0.1)));
}

#[test]
fn light_grid_drop_joins_device_workers() {
    let gfx = crate::render::Gfx::new_offscreen(8, 8).expect("light grid test device");
    let released = crate::render::tests::released_with(&gfx.device);
    let mut scheduler = LegacyLightGridScheduler::default();
    scheduler.stage_for(&gfx.device);
    for ambient in [0.1, 0.2] {
        scheduler.update(
            Vec3::ZERO,
            &std::sync::Arc::from([]),
            &[],
            true,
            Vec3::Y,
            Vec3::splat(ambient),
            false,
        );
    }
    assert!(scheduler.has_in_flight_rebuild());
    drop(gfx);
    drop(scheduler);
    assert_eq!(released.try_recv(), Err(mpsc::TryRecvError::Disconnected));
}
