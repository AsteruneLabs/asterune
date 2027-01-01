use asterune_runtime::instance::NumberSequenceKeypointComponent;

use super::*;
use crate::mesh;
use crate::render::buffers;
use crate::render::depth::perspective_reverse_z;
use crate::render::geometry::mesh::Geometry;
use crate::render::gui::GuiRenderData;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};

impl GpuParticles {
    fn read_pool(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<GpuParticleSlot> {
        let size = self._pool.size();
        let staging = buffers::readback(device, "pool_readback", size);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self._pool, 0, &staging, 0, size);
        queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        bytemuck::cast_slice::<u8, GpuParticleSlot>(
            &slice
                .get_mapped_range()
                .expect("buffer readback must be mapped"),
        )
        .to_vec()
    }
}

fn run_emitter_on(
    gfx: &mut Gfx,
    particles: &ParticleBatcher,
    style: GpuEmitterStyle,
    colliders: &[GpuParticleCollider],
    surface: Option<std::sync::Arc<Vec<[f32; 8]>>>,
    frames: usize,
) -> Option<Vec<glam::Vec3>> {
    let mut camera = CameraUniforms::zeroed();
    let view_proj = perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        ..Default::default()
    };
    let mut emitter = effects::Emitter::new(
        effects::ParticleKind::Custom,
        glam::Vec3::new(0.0, 4.0, -8.0),
    );
    emitter.rate = 300.0;
    emitter.life = glam::Vec2::splat(5.0);
    emitter.speed_range = glam::Vec2::ZERO;
    emitter.global_force = glam::Vec3::new(0.0, -40.0, 0.0);
    emitter.spawn_box = glam::Vec3::new(1.0, 0.1, 1.0);
    let frame = glam::Mat4::from_translation(emitter.position);
    gfx.set_offscreen_readback(false);
    for step in 0..frames {
        gfx.write_frame_uniforms(&camera, &sky);
        let input = GpuEmitterInput {
            key: GpuEmitterKey {
                instance: 9,
                part: 0,
            },
            births: emitter.births(1.0 / 30.0),
            emitter: emitter.clone(),
            frame,
            style,
            texture: 0,
            clear: step == 0,
            demand: 2000,
            surface: surface.clone(),
            mesh: None,
        };
        gfx.set_gpu_particles(&[input], &[], colliders, glam::Vec3::ZERO, 1.0 / 30.0);
        gfx.render(
            std::iter::empty(),
            None,
            particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .unwrap();
    }
    gfx.set_offscreen_readback(true);
    assert_eq!(gfx.gpu_error_count(), 0, "the simulation validates");
    let gpu = gfx.gpu_particles.as_ref()?;
    Some(
        gpu.read_pool(&gfx.device, &gfx.queue)
            .iter()
            .filter(|slot| {
                slot.position_age[3] >= 0.0 && slot.position_age[3] < slot.velocity_life[3]
            })
            .map(|slot| glam::Vec3::from_slice(&slot.position_age[..3]))
            .collect(),
    )
}

#[test]
fn world_collision_operators_and_surfaces_shape_particles() {
    let Ok(mut gfx) = Gfx::new_offscreen(32, 32) else {
        eprintln!("skipping: no GPU particles here");
        return;
    };
    if !GpuParticles::supported(&gfx.device) {
        eprintln!("skipping: no GPU particles here");
        return;
    }
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube);

    let floor = GpuParticleCollider::new(
        glam::Vec3::new(0.0, -1.0, -8.0),
        glam::Quat::IDENTITY,
        glam::Vec3::new(40.0, 2.0, 40.0),
        false,
    );
    let falling = GpuEmitterStyle {
        collision_mode: 1,
        bounciness: 0.0,
        world_collision: true,
        ..Default::default()
    };
    let Some(landed) = run_emitter_on(&mut gfx, &particles, falling, &[floor], None, 45) else {
        eprintln!("skipping: no GPU particles here");
        return;
    };
    assert!(landed.len() > 100, "{} particles", landed.len());
    let lowest = landed.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    assert!(
        lowest > -0.3,
        "particles rest on the floor (lowest {lowest})"
    );
    let unblocked = run_emitter_on(
        &mut gfx,
        &particles,
        GpuEmitterStyle {
            world_collision: false,
            ..falling
        },
        &[floor],
        None,
        45,
    )
    .unwrap();
    let lowest = unblocked.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    assert!(
        lowest < -5.0,
        "without world collision they fall through (lowest {lowest})"
    );

    let lift = "fn operate(particle: ParticleState) -> ParticleState {\n    var out = particle;\n    out.velocity = vec3<f32>(0.0, param(0u).x, 0.0);\n    return out;\n}\n";
    let operator = super::super::operators::operator_index(lift).expect("the operator compiles");
    let mut params = [[0.0; 4]; 4];
    params[0][0] = 10.0;
    let rising = run_emitter_on(
        &mut gfx,
        &particles,
        GpuEmitterStyle {
            operator,
            operator_params: params,
            ..Default::default()
        },
        &[],
        None,
        20,
    )
    .unwrap();
    assert!(
        rising.iter().all(|p| p.y >= 3.85),
        "nothing falls with the operator lifting"
    );
    assert!(rising.iter().any(|p| p.y > 5.0));

    let ring: Vec<[f32; 8]> = (0..64)
        .map(|index| {
            let angle = index as f32 / 64.0 * std::f32::consts::TAU;
            [
                2.0 * angle.cos(),
                0.0,
                2.0 * angle.sin(),
                0.0,
                angle.cos(),
                0.0,
                angle.sin(),
                0.0,
            ]
        })
        .collect();
    let born = run_emitter_on(
        &mut gfx,
        &particles,
        GpuEmitterStyle::default(),
        &[],
        Some(std::sync::Arc::new(ring)),
        1,
    )
    .unwrap();
    assert!(!born.is_empty());
    for position in &born {
        let flat = glam::Vec2::new(position.x, position.z + 8.0).length();
        assert!((flat - 2.0).abs() < 0.2, "born on the ring: {position}");
    }
}

#[test]
fn pool_change_keeps_particle_pipelines() {
    let quality = crate::settings::TestQuality::new("high");
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping GPU particles: no compatible GPU adapter");
        return;
    };
    if !gfx.ready_gpu_particles() {
        eprintln!("skipping GPU particles: too few storage buffers");
        return;
    }
    let made = |gfx: &Gfx| {
        let particles = gfx.gpu_particles.as_ref().expect("made ready");
        (
            particles.pool_capacity(),
            particles.pipelines.simulate.clone(),
        )
    };
    let (small, simulate) = made(&gfx);
    quality.set("ultra");
    assert!(gfx.ready_gpu_particles());
    let (large, kept) = made(&gfx);
    assert!(large > small, "{small} to {large}");
    assert!(kept == simulate);
}

#[test]
fn gpu_emitter_draws_particles() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping GPU particles: no compatible GPU adapter");
        return;
    };
    if !GpuParticles::supported(&gfx.device) {
        eprintln!("skipping GPU particles: too few storage buffers");
        return;
    }
    gfx.set_offscreen_readback(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let mut particles = ParticleBatcher::new(cube);
    particles.insert_texture(&gfx, 1, &[255; 4 * 4 * 4], 4);
    let mut camera = CameraUniforms::zeroed();
    let view_proj = perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.sun_dir = [0.0, 1.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        sun_dir: [0.0, 1.0, 0.0, 1.0],
        ..Default::default()
    };
    gfx.gpu_particles = Some(GpuParticles::new(
        &gfx.device,
        GpuParticlePipelines::new(&gfx.device, &gfx.camera_bgl, &gfx.model_bgl, true),
        gfx.fog_particle_emission(),
        4096,
    ));
    let mut emitter = effects::Emitter::new(effects::ParticleKind::Custom, glam::Vec3::ZERO);
    emitter.rate = 600.0;
    emitter.life = glam::Vec2::splat(2.0);
    emitter.speed_range = glam::Vec2::ZERO;
    emitter.color = glam::Vec3::new(0.8, 0.0, 0.0);
    emitter.custom_curves = std::sync::Arc::new(effects::ParticleCurves::from_components(
        &Vec::new(),
        &Vec::new(),
        &vec![
            NumberSequenceKeypointComponent {
                time: 0.0,
                value: 1.0,
                envelope: 0.0,
            },
            NumberSequenceKeypointComponent {
                time: 1.0,
                value: 1.0,
                envelope: 0.0,
            },
        ],
    ));
    emitter.spawn_box = glam::Vec3::new(1.0, 1.0, 0.1);
    let frame = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -5.0));
    let mut pixels = Vec::new();
    for _ in 0..4 {
        gfx.write_frame_uniforms(&camera, &sky);
        let births = emitter.births(1.0 / 30.0);
        let input = GpuEmitterInput {
            key: GpuEmitterKey {
                instance: 7,
                part: 0,
            },
            emitter: emitter.clone(),
            births,
            frame,
            style: GpuEmitterStyle::default(),
            texture: 1,
            clear: false,
            demand: 1200,
            surface: None,
            mesh: None,
        };
        gfx.set_gpu_particles(&[input], &[], &[], glam::Vec3::ZERO, 1.0 / 30.0);
        if gfx.gpu_particles.as_ref().is_none_or(|gpu| !gpu.active()) {
            if gfx.gpu_particles.is_none() {
                gfx.gpu_particles = Some(GpuParticles::new(
                    &gfx.device,
                    GpuParticlePipelines::new(&gfx.device, &gfx.camera_bgl, &gfx.model_bgl, true),
                    gfx.fog_particle_emission(),
                    4096,
                ));
            }
            let gpu = gfx.gpu_particles.as_mut().expect("made above");
            let input = GpuEmitterInput {
                key: GpuEmitterKey {
                    instance: 7,
                    part: 0,
                },
                emitter: emitter.clone(),
                births,
                frame,
                style: GpuEmitterStyle::default(),
                texture: 1,
                clear: false,
                demand: 1200,
                surface: None,
                mesh: None,
            };
            gpu.update(
                &gfx.device,
                &gfx.queue,
                &[input],
                &[],
                &[],
                glam::Vec3::ZERO,
                1.0 / 30.0,
            );
        }
        pixels = gfx
            .render(
                std::iter::empty(),
                None,
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap();
    }
    assert_eq!(
        gfx.gpu_error_count(),
        0,
        "the simulation and the draw validate"
    );
    let red = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p.map(i32::from))
        .filter(|p| p[0] > 100 && p[0] > p[1] + 60 && p[0] > p[2] + 60)
        .count();
    assert!(
        red > 64 * 64 / 10,
        "the sprites cover the middle of the frame ({red} red pixels)"
    );
}

fn input(instance: u64, rate: f32) -> GpuEmitterInput {
    let mut emitter = effects::Emitter::new(effects::ParticleKind::Custom, glam::Vec3::ZERO);
    emitter.rate = rate;
    emitter.life = glam::Vec2::new(1.0, 2.0);
    GpuEmitterInput {
        key: GpuEmitterKey { instance, part: 0 },
        emitter,
        births: 5,
        frame: glam::Mat4::IDENTITY,
        style: GpuEmitterStyle::default(),
        texture: 1,
        clear: false,
        demand: 64,
        surface: None,
        mesh: None,
    }
}

#[test]
fn focused_particles_stay_sharp_without_temporal_accumulation() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        return;
    };
    if !GpuParticles::supported(&gfx.device) || !crate::settings::current().profile().glow {
        return;
    }
    gfx.set_temporal_accumulation(false);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let mut particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    particles.insert_texture(&gfx, 1, &[255; 4 * 4 * 4], 4);
    gfx.gpu_particles = Some(GpuParticles::new(
        &gfx.device,
        GpuParticlePipelines::new(&gfx.device, &gfx.camera_bgl, &gfx.model_bgl, true),
        gfx.fog_particle_emission(),
        64,
    ));
    let projection = perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = projection.to_cols_array_2d();
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.sun_dir = [0.0, 1.0, 0.0, 1.0];
    camera.fog_params = [1e6, 1e6, 0.0, 0.0];
    let mut emitter = input(1, 0.0);
    emitter.births = 1;
    emitter.frame = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -5.0));
    emitter.emitter.speed_range = glam::Vec2::ZERO;
    emitter.emitter.rotation = glam::Vec2::ZERO;
    emitter.emitter.size = 0.5;
    emitter.emitter.color = glam::Vec3::X;
    let render = |gfx: &mut Gfx, focus| {
        gfx.set_depth_of_field(focus);
        gfx.write_frame_uniforms(
            &camera,
            &SkyUniforms {
                ndc_to_ray: sky_ray_matrix(projection),
                sun_dir: [0.0, 1.0, 0.0, 1.0],
                ..Default::default()
            },
        );
        gfx.gpu_particles.as_mut().unwrap().update(
            &gfx.device,
            &gfx.queue,
            std::slice::from_ref(&emitter),
            &[],
            &[],
            glam::Vec3::ZERO,
            0.0,
        );
        gfx.render(
            std::iter::empty(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            projection,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    let bare = render(&mut gfx, None);
    let focused = render(
        &mut gfx,
        Some(crate::render::post::place_post::DepthOfFieldSettings {
            focus_distance: 5.0,
            in_focus_radius: 1.0,
            near_intensity: 1.0,
            far_intensity: 1.0,
        }),
    );
    let center = (32 * 64 + 32) * 4;
    assert!(
        bare[center] > 100,
        "the particle is visible: {}",
        bare[center]
    );
    assert!(
        focused[center].abs_diff(bare[center]) <= 3,
        "a focused particle keeps its brightness: {} -> {}",
        bare[center],
        focused[center]
    );
    // Removing the emitter must not leave a distance that focuses empty sky.
    gfx.gpu_particles.as_mut().unwrap().update(
        &gfx.device,
        &gfx.queue,
        &[],
        &[],
        &[],
        glam::Vec3::ZERO,
        0.0,
    );
    gfx.render(
        std::iter::empty(),
        None,
        &particles,
        &GuiRenderData::default(),
        glam::Vec3::ZERO,
        projection,
        effects::PostProcess::default(),
        None,
    )
    .unwrap();
    assert!(!gfx.temporal.translucent_distance_written.get());
    assert_eq!(gfx.gpu_error_count(), 0);
}

#[test]
fn removed_emitter_particles_expire_naturally() {
    let mut book = GpuEmitterBook::default();
    assert_eq!(
        book.finish(vec![input(1, 10.0), input(2, 10.0)], 0.1).len(),
        2
    );
    let frame = book.finish(vec![input(1, 10.0)], 0.1);
    assert_eq!(frame.len(), 2);
    let kept = frame.iter().find(|input| input.key.instance == 2).unwrap();
    assert_eq!(kept.births, 0);
    for _ in 0..25 {
        book.finish(vec![input(1, 10.0)], 0.1);
    }
    assert_eq!(book.finish(vec![input(1, 10.0)], 0.1).len(), 1);
}

#[test]
fn explosion_spawns_once() {
    let mut book = GpuEmitterBook::default();
    book.explode(glam::Vec3::ZERO);
    let first = book.finish(Vec::new(), 1.0 / 60.0);
    assert_eq!(first.len(), 4);
    assert!(first.iter().all(|input| input.births > 0));
    let second = book.finish(Vec::new(), 1.0 / 60.0);
    assert_eq!(second.len(), 4);
    assert!(second.iter().all(|input| input.births == 0));
    for _ in 0..240 {
        book.finish(Vec::new(), 1.0 / 60.0);
    }
    assert!(book.finish(Vec::new(), 1.0 / 60.0).is_empty());
}

#[test]
fn sub_emitter_sized_for_parent() {
    let mut parent = input(1, 10.0);
    parent.style.sub_emitter = Some(GpuEmitterKey {
        instance: 2,
        part: 0,
    });
    parent.style.sub_count = 8;
    let frame = GpuEmitterBook::default().finish(vec![parent, input(2, 0.0)], 0.1);
    assert_eq!(frame[1].demand, 64 * 8);
}

#[test]
fn ring_layout_first_fit() {
    let key = |instance| GpuEmitterKey { instance, part: 0 };
    let mut layout = RingLayout::new(256);
    assert_eq!(layout.place(key(1), 20), Some(([0, 32], true)));
    assert_eq!(layout.place(key(2), 64), Some(([32, 64], true)));
    assert_eq!(layout.place(key(1), 30), Some(([0, 32], false)));
    assert_eq!(layout.place(key(1), 100), Some(([96, 128], true)));
    assert_eq!(layout.place(key(3), 10), Some(([0, 16], true)));
    assert_eq!(layout.used(), 224);
    assert_eq!(layout.place(key(4), 1000), Some(([224, 32], true)));
    layout.retain(&[key(2)].into_iter().collect());
    assert_eq!(layout.used(), 96);
}

#[test]
fn custom_curves_bake_envelopes() {
    use asterune_runtime::instance::NumberSequenceKeypointComponent as Key;
    let mut emitter = effects::Emitter::new(effects::ParticleKind::Custom, glam::Vec3::ZERO);
    emitter.custom_curves = std::sync::Arc::new(effects::ParticleCurves::from_components(
        &Vec::new(),
        &vec![
            Key {
                time: 0.0,
                value: 0.5,
                envelope: 0.25,
            },
            Key {
                time: 1.0,
                value: 0.5,
                envelope: 0.25,
            },
        ],
        &vec![
            Key {
                time: 0.0,
                value: 1.0,
                envelope: 0.0,
            },
            Key {
                time: 1.0,
                value: 3.0,
                envelope: 0.0,
            },
        ],
    ));
    let baked = bake_curves(&emitter);
    assert!((baked[0][3] - 0.75).abs() < 1e-5);
    assert!((baked[1][0] - 0.25).abs() < 1e-5);
    assert!((baked[1][1] - 1.0).abs() < 1e-5);
    assert!((baked[(PARTICLE_CURVE_SAMPLES - 1) * 2 + 1][1] - 3.0).abs() < 1e-5);
}

#[test]
fn preset_bakes_cpu_lifetime_curve() {
    let emitter = effects::Emitter::new(effects::ParticleKind::Fire, glam::Vec3::ZERO);
    let baked = bake_curves(&emitter);
    for sample in [0, 7, 31] {
        let t = sample as f32 / 31.0;
        let (color, alpha) = effects::sample_lifetime(effects::ParticleKind::Fire, t);
        assert!((baked[sample * 2][0] - color.x).abs() < 1e-5);
        assert!((baked[sample * 2][3] - alpha).abs() < 1e-5);
        assert_eq!(
            baked[sample * 2 + 1][1],
            1.0,
            "a preset's size is its growth, not a curve"
        );
    }
}

impl GpuParticles {
    fn read_mesh_translations(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> (glam::Vec3, glam::Vec3) {
        let staging = buffers::readback(device, "mesh_readback", 2 * MESH_INSTANCE_BYTES);
        let mut encoder = device.create_command_encoder(&Default::default());
        let meshes = &self.meshes;
        encoder.copy_buffer_to_buffer(&meshes.instances, 0, &staging, 0, MESH_INSTANCE_BYTES);
        encoder.copy_buffer_to_buffer(
            &meshes.shadow_instances,
            0,
            &staging,
            MESH_INSTANCE_BYTES,
            MESH_INSTANCE_BYTES,
        );
        queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let mapped = slice
            .get_mapped_range()
            .expect("buffer readback must be mapped");
        let floats: &[f32] = bytemuck::cast_slice(&mapped);
        let stride = (MESH_INSTANCE_BYTES / 4) as usize;
        let at = |base: usize| glam::Vec3::from_slice(&floats[base + 12..base + 15]);
        (at(0), at(stride))
    }
}

fn mesh_particle_run(
    force: glam::Vec3,
    attractors: &[GpuAttractor],
    speed: f32,
    seconds: f32,
    frames: usize,
    mut each: impl FnMut(&Gfx, usize),
) -> Option<Gfx> {
    let Ok(mut gfx) = Gfx::new_offscreen(32, 32) else {
        return None;
    };
    if !GpuParticles::supported(&gfx.device) || !gfx.gpu_mesh_particles_available() {
        return None;
    }
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let mut particles = ParticleBatcher::new(std::rc::Rc::clone(&cube));
    particles.insert_mesh(7, cube);
    let view_proj = perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        ..Default::default()
    };
    let mut emitter = effects::Emitter::new(effects::ParticleKind::Custom, glam::Vec3::ZERO);
    emitter.rate = 0.0;
    emitter.life = glam::Vec2::splat(100.0);
    emitter.speed_range = glam::Vec2::splat(speed);
    emitter.direction = glam::Vec3::X;
    emitter.spread = 0.0;
    emitter.spawn_box = glam::Vec3::ZERO;
    emitter.spawn_radius = 0.0;
    emitter.local_force = glam::Vec3::ZERO;
    emitter.global_force = force;
    emitter.dampening = 0.0;
    for frame in 0..frames {
        gfx.write_frame_uniforms(&camera, &sky);
        let input = GpuEmitterInput {
            key: GpuEmitterKey {
                instance: 11,
                part: 0,
            },
            births: u32::from(frame == 0),
            emitter: emitter.clone(),
            frame: glam::Mat4::IDENTITY,
            style: GpuEmitterStyle::default(),
            texture: 1,
            clear: false,
            demand: 16,
            surface: None,
            mesh: Some(GpuParticleMesh {
                key: 7,
                index_count: indices.len() as u32,
                radius: 0.5,
                shadow: true,
            }),
        };
        gfx.set_gpu_particles(&[input], attractors, &[], glam::Vec3::ZERO, seconds);
        gfx.render(
            std::iter::empty(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .unwrap();
        each(&gfx, frame);
    }
    assert_eq!(gfx.gpu_error_count(), 0, "the mesh passes validate");
    Some(gfx)
}

#[test]
fn mesh_shadow_instances_lead_by_one_frame() {
    let force = glam::Vec3::new(0.0, -2.0, 0.0);
    let dt = 0.05;
    let Some(gfx) = mesh_particle_run(force, &[], 1.0, dt, 4, |_, _| {}) else {
        return;
    };
    let gpu = gfx.gpu_particles.as_ref().expect("on");
    let slot = gpu
        .read_pool(&gfx.device, &gfx.queue)
        .into_iter()
        .find(|slot| slot.position_age[3] >= 0.0 && slot.position_age[3] < slot.velocity_life[3])
        .expect("the particle lives");
    let position = glam::Vec3::from_slice(&slot.position_age[..3]);
    let velocity = glam::Vec3::from_slice(&slot.velocity_life[..3]);
    assert!(
        velocity.x > 0.5 && position.x > 0.05,
        "it flies: {position} {velocity}"
    );
    let (lit, shadow) = gpu.read_mesh_translations(&gfx.device, &gfx.queue);
    assert!(
        lit.distance(position) < 1e-4,
        "lit where it is: {lit} vs {position}"
    );
    let expected = position + velocity * dt + force * (0.5 * dt * dt);
    assert!(
        shadow.distance(expected) < 1e-4,
        "shadow a frame on: {shadow} vs {expected}"
    );
}

#[test]
fn measured_mesh_bounds_tighten_light_reach() {
    let far = (glam::Vec3::new(20.0, 0.0, 0.0), 4.0, None);
    let near = (glam::Vec3::new(1.0, 0.0, 0.0), 4.0, None);
    let mut reached = Vec::new();
    let faint = glam::Vec3::Y * 0.01;
    let Some(gfx) = mesh_particle_run(faint, &[], 0.0, 1.0 / 60.0, 6, |gfx, _| {
        let gpu = gfx.gpu_particles.as_ref().expect("on");
        reached.push(gpu.mesh_shadows_near(far));
    }) else {
        return;
    };
    assert!(reached[0], "unmeasured, the far light is in reach");
    assert!(!reached[5], "measured, it is not: {reached:?}");
    assert!(
        gfx.gpu_particles
            .as_ref()
            .expect("on")
            .mesh_shadows_near(near),
        "the near one is"
    );
}

#[test]
fn attractors_keep_mesh_light_reach_lifelong() {
    let far = (glam::Vec3::new(20.0, 0.0, 0.0), 4.0, None);
    let attractor = GpuAttractor::new(
        &asterune_runtime::instance::object::ParticleAttractor::default(),
        &asterune_runtime::instance::Region {
            position: glam::Vec3::new(30.0, 0.0, 0.0),
            rotation: glam::Quat::IDENTITY,
            size: glam::Vec3::ZERO,
        },
    );
    let mut reached = Vec::new();
    let faint = glam::Vec3::Y * 0.01;
    let ran = mesh_particle_run(faint, &[attractor], 0.0, 1.0 / 60.0, 6, |gfx, _| {
        let gpu = gfx.gpu_particles.as_ref().expect("on");
        reached.push(gpu.mesh_shadows_near(far));
    });
    if ran.is_some() {
        assert!(reached.iter().all(|&near| near), "{reached:?}");
    }
}

#[test]
fn measured_meshes_widen_by_motion_and_spawn() {
    let words = [-16, 0, 32, 48, 16, 64, 32, 3];
    let measured = MeasuredMeshes::read(&words, 9, 1.5);
    let (low, high) = measured.bounds.expect("three live");
    assert_eq!(
        (low, high),
        (
            glam::Vec3::new(-1.0, 0.0, 2.0),
            glam::Vec3::new(3.0, 1.0, 4.0)
        )
    );
    assert_eq!((measured.speed, measured.clock), (2.0, 1.5));
    let spawn = crate::render::scene::BoundingSphere {
        center: glam::Vec3::new(0.0, 0.0, -3.0),
        radius: 0.5,
    };
    let reach = measured.reach(0.5, 6.0, 4.0, spawn);
    for point in [
        glam::Vec3::new(-2.5, -1.5, 0.5),
        glam::Vec3::new(4.5, 2.5, 5.5),
        glam::Vec3::new(0.0, 0.0, -7.0),
        glam::Vec3::new(-4.0, 0.0, -3.0),
    ] {
        assert!(
            reach.center.distance(point) <= reach.radius + 1e-4,
            "{point} in {reach:?}"
        );
    }
    let tightest = 0.5 * glam::Vec3::new(8.5, 8.0, 12.5).length();
    assert!(
        reach.radius <= tightest + 1e-4,
        "no wider than it must be: {}",
        reach.radius
    );
    let empty = MeasuredMeshes::read(&[0, 0, 0, 0, 0, 0, 0, 0], 9, 1.5);
    let only = empty.reach(0.5, 6.0, 4.0, spawn);
    assert_eq!(
        (only.center, only.radius),
        (spawn.center, 4.0),
        "the spawn, widened"
    );
}

#[test]
fn frames_after_counts_round() {
    assert!(frames_after(1, u32::MAX));
    assert!(frames_after(8, 3));
    assert!(!frames_after(3, 8));
    assert!(!frames_after(5, 5));
}
