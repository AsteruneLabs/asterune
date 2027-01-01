use std::rc::Rc;

use asterune_runtime::baked_lighting::{BakeQuality, GridFrame, ProbeGridOrCube};
use bytemuck::Zeroable;
use glam::Mat4;

use super::super::bake::{BakeOutcome, BakeRequest, BakeTarget, BakeTargetKind};
use super::*;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::uniforms::CameraUniforms;

struct Room {
    gfx: crate::render::Gfx,
    meshes: Vec<GpuMesh>,
}

impl Room {
    fn new() -> Self {
        let gfx = crate::render::Gfx::new_offscreen(64, 64).expect("a GPU for the bake");
        let mut camera = CameraUniforms::zeroed();
        camera.lighting_params = [1.0, 0.5, 1.0, 1.0];
        camera.ambient = [0.0, 0.0, 0.0, 1.0];
        camera.indoor_ambient = [0.0, 0.0, 0.0, 1.0];
        camera.key_color = [0.0, 0.0, 0.0, 1.0];
        camera.sun_dir = [0.0, 1.0, 0.0, 0.0];
        gfx.frame_camera.set(camera);
        Self {
            gfx,
            meshes: Vec::new(),
        }
    }

    fn block(&mut self, center: Vec3, size: Vec3, neon: bool) {
        let (vertices, indices) = crate::mesh::cuboid(size);
        let geometry: Rc<Geometry> = Geometry::new(&self.gfx, &vertices, &indices);
        let mut mesh = GpuMesh::new(
            &self.gfx,
            geometry,
            None,
            if neon {
                [1.0, 0.8, 0.6, 1.0]
            } else {
                [0.7, 0.7, 0.7, 1.0]
            },
            [1.0; 2],
            false,
            1,
        );
        if neon {
            mesh.set_material_slot(2, 0);
        }
        self.gfx.begin_model_updates();
        mesh.write_model(&self.gfx, Mat4::from_translation(center));
        self.meshes.push(mesh);
    }

    fn two_rooms() -> Self {
        let mut room = Self::new();
        room.block(
            Vec3::new(0.0, -0.14, 0.0),
            Vec3::new(11.76, 0.28, 6.16),
            false,
        );
        room.block(
            Vec3::new(0.0, 2.94, 0.0),
            Vec3::new(11.76, 0.28, 6.16),
            false,
        );
        room.block(
            Vec3::new(-5.74, 1.4, 0.0),
            Vec3::new(0.28, 2.8, 6.16),
            false,
        );
        room.block(Vec3::new(5.74, 1.4, 0.0), Vec3::new(0.28, 2.8, 6.16), false);
        room.block(
            Vec3::new(0.0, 1.4, -2.94),
            Vec3::new(11.76, 2.8, 0.28),
            false,
        );
        room.block(
            Vec3::new(0.0, 1.4, 2.94),
            Vec3::new(11.76, 2.8, 0.28),
            false,
        );
        room.block(Vec3::new(0.0, 1.4, 0.0), Vec3::new(0.28, 2.8, 5.6), false);
        room.block(Vec3::new(-2.8, 1.4, 0.0), Vec3::splat(0.56), true);
        room
    }

    fn volume() -> ProbeVolumeDescription {
        let size = Vec3::new(11.2, 2.8, 5.6);
        ProbeVolumeDescription {
            id: 7,
            position: Vec3::new(0.0, 1.4, 0.0),
            rotation: Quat::IDENTITY,
            size,
            resolution: asterune_runtime::baked_lighting::grid_resolution(size.to_array(), 0.7),
            intensity: 1.0,
            blend_distance: 0.28,
            normal_bias: 0.084,
            view_bias: 0.084,
            sky_occlusion: true,
            priority: 0,
            bounces: 2,
            bake: None,
            baked_lighting: String::new(),
            bake_request: 0,
        }
    }

    fn bake(&mut self, volume: &ProbeVolumeDescription) -> (ProbeGridBake, Vec<u8>) {
        self.bake_lit(volume, Vec::new())
    }

    fn bake_lit(
        &mut self,
        volume: &ProbeVolumeDescription,
        lights: Vec<(crate::render::effects::LocalLight, f32)>,
    ) -> (ProbeGridBake, Vec<u8>) {
        self.bake_passes(volume, vec![(None, lights)])
    }

    fn bake_passes(
        &mut self,
        volume: &ProbeVolumeDescription,
        passes: Vec<(Option<&str>, Vec<(crate::render::effects::LocalLight, f32)>)>,
    ) -> (ProbeGridBake, Vec<u8>) {
        self.bake_reading(volume, passes, true)
    }

    fn bake_reading(
        &mut self,
        volume: &ProbeVolumeDescription,
        passes: Vec<(Option<&str>, Vec<(crate::render::effects::LocalLight, f32)>)>,
        waits: bool,
    ) -> (ProbeGridBake, Vec<u8>) {
        self.gfx.start_bake(BakeRequest {
            targets: passes
                .into_iter()
                .map(|(scenario, lights)| BakeTarget {
                    kind: BakeTargetKind::Volume(volume.clone()),
                    scenario_lights: match scenario {
                        Some(_) => lights
                            .iter()
                            .map(|(light, _)| (light.position, light.range))
                            .collect(),
                        None => Vec::new(),
                    },
                    lights,
                    inputs: 42,
                    scenario: scenario.map(str::to_owned),
                })
                .collect(),
            quality: BakeQuality::Preview,
        });
        self.gfx.bake.as_mut().unwrap().waits = waits;
        let meshes: Vec<&GpuMesh> = self.meshes.iter().collect();
        for _ in 0..10_000 {
            if !waits {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            self.gfx.bake_step(&meshes, None, None);
            if let Some(outcome) = self.gfx.take_bake_outcome() {
                let BakeOutcome::Finished(mut outputs) = outcome else {
                    panic!("the bake did not finish: {outcome:?}");
                };
                let output = outputs.pop().expect("one target");
                let ProbeGridOrCube::Grid(grid) = Arc::unwrap_or_clone(output.bake) else {
                    panic!("a volume bakes a grid");
                };
                return (grid, output.bytes);
            }
        }
        panic!("the bake never finished");
    }
}

fn light_difference(first: &ProbeGridBake, second: &ProbeGridBake) -> f32 {
    first
        .irradiance
        .iter()
        .zip(&second.irradiance)
        .flat_map(|(a, b)| {
            (0..4).map(move |channel| {
                (asterune_runtime::baked_lighting::f16_value(a[channel])
                    - asterune_runtime::baked_lighting::f16_value(b[channel]))
                .abs()
            })
        })
        .fold(0.0_f32, f32::max)
}

fn luma(light: Vec3) -> f32 {
    light.dot(Vec3::new(0.059528, 0.200256, 0.020216))
}

#[test]
fn wall_prevents_light_leaks_between_rooms() {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let mut room = Room::two_rooms();
    let volume = Room::volume();
    let (grid, bytes) = room.bake(&volume);
    assert_eq!(grid.inputs, 42);
    assert_eq!(grid.resolution, volume.resolution);
    let frame = GridFrame {
        position: volume.position,
        rotation: volume.rotation,
        size: volume.size,
        blend_distance: volume.blend_distance,
        normal_bias: volume.normal_bias,
    };
    let sample = |point: Vec3, normal: Vec3| {
        grid.sample(&frame, point, normal)
            .map_or(Vec3::ZERO, |sample| sample.light)
    };
    let lit = luma(sample(Vec3::new(-0.28, 1.4, 0.84), -Vec3::X));
    let dark = luma(sample(Vec3::new(0.28, 1.4, 0.84), Vec3::X));
    let far_dark = luma(sample(Vec3::new(2.8, 1.4, 0.0), -Vec3::X));
    assert!(lit > 0.01, "the lamp's room is lit: {lit}");
    assert!(
        dark < lit * 0.05 && far_dark < lit * 0.05,
        "light leaked through the wall: lit {lit}, beside the wall {dark}, far {far_dark}"
    );
    let [rx, ry, rz] = grid.resolution;
    let middle = (rx - 1) / 2;
    for z in 1..rz - 1 {
        for y in 1..ry - 1 {
            let probe = grid.probes[grid.probe_index([middle, y, z])];
            assert!(
                probe[0].abs() > 0.112 || probe[3] < 0.5,
                "probe ({middle}, {y}, {z}) stayed inside the wall: {probe:?}"
            );
        }
    }
    let sky = grid
        .sample(&frame, Vec3::new(-1.4, 1.4, 0.0), Vec3::Y)
        .map_or(1.0, |sample| sample.sky);
    assert!(sky < 0.05, "a closed room saw sky: {sky}");
    let (second, _) = room.bake(&volume);
    assert_eq!(grid.probes, second.probes);
    assert_eq!(grid.visibility, second.visibility);
    let worst = light_difference(&grid, &second);
    assert!(worst < 1e-3, "a second bake differs by {worst}");
    let _ = bytes;
    assert_eq!(room.gfx.gpu_error_count(), 0);
}

#[test]
fn asynchronous_bake_matches_blocking_bake() {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let mut room = Room::two_rooms();
    let volume = Room::volume();
    let base = || vec![(None, Vec::new())];
    let (waited, _) = room.bake_reading(&volume, base(), true);
    let (unwaited, _) = room.bake_reading(&volume, base(), false);
    assert_eq!(waited.probes, unwaited.probes);
    assert_eq!(waited.visibility, unwaited.visibility);
    let worst = light_difference(&waited, &unwaited);
    assert!(worst < 1e-3, "the light differs by {worst}");
}

#[test]
fn shadowed_lamp_lights_only_own_room() {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let mut room = Room::two_rooms();
    room.meshes.pop();
    let volume = Room::volume();
    let lamp = crate::render::effects::LocalLight {
        position: Vec3::new(-2.8, 1.4, 0.0),
        color: Vec3::ONE,
        brightness: 8.0,
        range: 11.2,
        shadows: true,
        ..Default::default()
    };
    let (grid, _) = room.bake_lit(&volume, vec![(lamp, 0.0)]);
    let frame = GridFrame {
        position: volume.position,
        rotation: volume.rotation,
        size: volume.size,
        blend_distance: volume.blend_distance,
        normal_bias: volume.normal_bias,
    };
    let sample = |point: Vec3, normal: Vec3| {
        grid.sample(&frame, point, normal)
            .map_or(Vec3::ZERO, |sample| sample.light)
    };
    let lit = luma(sample(Vec3::new(-0.28, 1.4, 0.84), -Vec3::X));
    let dark = luma(sample(Vec3::new(0.28, 1.4, 0.84), Vec3::X));
    let far_dark = luma(sample(Vec3::new(2.8, 1.4, 0.0), -Vec3::X));
    assert!(lit > 0.01, "the lamp's room is lit: {lit}");
    assert!(
        dark < lit * 1e-3 && far_dark < lit * 1e-3,
        "the lamp's light reached through the wall: lit {lit}, beside the wall {dark}, far {far_dark}"
    );
    assert_eq!(room.gfx.gpu_error_count(), 0);
}

#[test]
fn scenario_bake_isolates_light_contribution() {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let mut room = Room::two_rooms();
    room.meshes.pop();
    let volume = Room::volume();
    let lamp = crate::render::effects::LocalLight {
        position: Vec3::new(-2.8, 1.4, 0.0),
        color: Vec3::ONE,
        brightness: 8.0,
        range: 11.2,
        shadows: true,
        ..Default::default()
    };
    let (grid, bytes) = room.bake_passes(
        &volume,
        vec![(None, Vec::new()), (Some("Lamp"), vec![(lamp, 0.0)])],
    );
    assert_eq!(grid.scenarios.len(), 1);
    assert_eq!(grid.scenarios[0].scenario, "Lamp");
    let decoded = asterune_runtime::baked_lighting::decode(&bytes).unwrap();
    assert_eq!(decoded.as_grid(), Some(&grid), "the file holds the layer");
    let frame = GridFrame {
        position: volume.position,
        rotation: volume.rotation,
        size: volume.size,
        blend_distance: volume.blend_distance,
        normal_bias: volume.normal_bias,
    };
    let point = Vec3::new(-0.28, 1.4, 0.84);
    let at = |weight: f32| {
        let weights = ScenarioWeights::new([("Lamp".to_owned(), weight)]);
        luma(
            grid.sample_with(&frame, point, -Vec3::X, &weights)
                .map_or(Vec3::ZERO, |sample| sample.light),
        )
    };
    let (off, half, on) = (at(0.0), at(0.5), at(1.0));
    assert!(off < 1e-3, "the base has no lamp: {off}");
    assert!(on > 0.01, "the scenario lights its room: {on}");
    assert!(
        (half - on * 0.5).abs() < on * 0.02,
        "half the scenario is half its light: {half} of {on}"
    );
    room.gfx
        .set_scenario_weights(ScenarioWeights::new([("Lamp".to_owned(), 1.0)]));
    let mut shown = volume.clone();
    shown.bake = Some(Arc::new(ProbeGridOrCube::Grid(grid.clone())));
    shown.baked_lighting = "asset://BakedLighting/Test/lamp.astbake".into();
    room.gfx.set_light_probe_volumes(vec![shown]);
    room.gfx.take_light_probe_volumes();
    let entry = room.gfx.probe_volumes.entry(volume.id).expect("on show");
    assert_eq!(entry.composed, [1.0]);
    assert_eq!(room.gfx.gpu_error_count(), 0);
}

#[test]
fn unlit_probes_preserve_base_scenario() {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let mut room = Room::two_rooms();
    let volume = Room::volume();
    let lamp = crate::render::effects::LocalLight {
        position: Vec3::new(-4.76, 0.84, -1.96),
        color: Vec3::ONE,
        brightness: 8.0,
        range: 0.84,
        shadows: true,
        ..Default::default()
    };
    let (grid, _) = room.bake_passes(
        &volume,
        vec![(None, Vec::new()), (Some("Lamp"), vec![(lamp, 0.0)])],
    );
    let layer = &grid.scenarios[0].data;
    let texels = IRRADIANCE_INTERIOR as usize * IRRADIANCE_INTERIOR as usize;
    let reach = lamp.range * 2.0 + volume.spacing().length();
    let (mut near, mut lit) = (0, 0);
    for index in 0..volume.probe_count() {
        let corner = volume.probe_corner(volume.probe_coordinate(index));
        let [x, y, z, valid] = grid.probes[index as usize];
        if valid < 0.5 {
            continue;
        }
        let position = volume.position + volume.rotation * (corner + Vec3::new(x, y, z));
        let tile = index as usize * texels..(index as usize + 1) * texels;
        let same = layer[tile.clone()] == grid.irradiance[tile.clone()];
        if position.distance(lamp.position) > reach {
            assert!(same, "probe {index} beyond the lamp's reach took a share");
        } else {
            near += 1;
            lit += usize::from(!same);
        }
    }
    assert!(
        near > 0 && near < volume.probe_count() as usize / 4,
        "{near} probes in reach"
    );
    assert!(lit > 0, "the probes in reach took the lamp's light");
    assert_eq!(room.gfx.gpu_error_count(), 0);
}

#[test]
fn cancelled_bake_publishes_no_results() {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let mut room = Room::two_rooms();
    let volume = Room::volume();
    room.gfx.start_bake(BakeRequest {
        targets: vec![BakeTarget {
            kind: BakeTargetKind::Volume(volume.clone()),
            lights: Vec::new(),
            inputs: 1,
            scenario: None,
            scenario_lights: Vec::new(),
        }],
        quality: BakeQuality::Preview,
    });
    let meshes: Vec<&GpuMesh> = room.meshes.iter().collect();
    room.gfx.bake_step(&meshes, None, None);
    assert!(room.gfx.bake_progress().is_some());
    assert_eq!(
        room.gfx.baking(),
        Some((volume.id, ComponentKind::LightProbeVolume))
    );
    room.gfx.cancel_bake();
    room.gfx.bake_step(&meshes, None, None);
    assert!(matches!(
        room.gfx.take_bake_outcome(),
        Some(BakeOutcome::Cancelled)
    ));
    assert!(
        room.gfx
            .probe_volumes
            .entry(volume.id)
            .is_none_or(|entry| !entry.shown()),
        "a cancelled first bake shows nothing"
    );
}
