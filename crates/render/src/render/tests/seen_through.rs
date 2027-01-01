use asterune_core_types::materials::MaterialChannels;
use asterune_game_protocol::WaterLook;
use asterune_runtime::World;
use asterune_runtime::instance::object::{BuiltinComponent, FogVolume, Water, WaterForm};
use bytemuck::Zeroable;
use glam::Vec3;

use crate::render::depth::perspective_infinite_reverse_z;
use crate::render::geometry::impostors::{IMPOSTOR_VIEWS, ImpostorInstance};
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::materials::material_variants::MaterialVariantDescription;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
use crate::render::{GpuFogVolume, effects};

const SIZE: (u32, u32) = (64, 36);

fn midday() -> SkyUniforms {
    SkyUniforms {
        sun_dir: Vec3::new(0.3, 0.8, 0.4).normalize().extend(1.0).to_array(),
        ..Default::default()
    }
}

fn picture(
    gfx: &mut Gfx,
    meshes: &[&GpuMesh],
    from: (Vec3, Vec3),
    sky: SkyUniforms,
    light: f32,
    frames: u32,
) -> Vec<[u8; 3]> {
    picture_with_alpha(gfx, meshes, from, sky, light, frames)
        .into_iter()
        .map(|[r, g, b, _]| [r, g, b])
        .collect()
}

fn picture_with_alpha(
    gfx: &mut Gfx,
    meshes: &[&GpuMesh],
    from: (Vec3, Vec3),
    sky: SkyUniforms,
    light: f32,
    frames: u32,
) -> Vec<[u8; 4]> {
    picture_in(gfx, meshes, from, sky, light, frames, |_| {})
}

fn picture_in(
    gfx: &mut Gfx,
    meshes: &[&GpuMesh],
    (eye, forward): (Vec3, Vec3),
    sky: SkyUniforms,
    light: f32,
    frames: u32,
    adjust: impl Fn(&mut CameraUniforms),
) -> Vec<[u8; 4]> {
    let (vertices, indices) = crate::mesh::cuboid(Vec3::ONE);
    let particles = ParticleBatcher::new(Geometry::new(gfx, &vertices, &indices));
    let aspect = SIZE.0 as f32 / SIZE.1 as f32;
    let view_proj = perspective_infinite_reverse_z(70f32.to_radians(), aspect, 0.1)
        * glam::camera::rh::view::look_to_mat4(eye, forward, Vec3::Y);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.camera_pos = eye.extend(2048.0).to_array();
    camera.ambient = [light, light, light, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [light, light, light, 1.0];
    camera.sun_dir = Vec3::new(0.3, 0.8, 0.4).normalize().extend(0.0).to_array();
    camera.lighting_params = [1.0, 0.0, 0.0, 0.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    adjust(&mut camera);
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        ..sky
    };
    let mut pixels = Vec::new();
    for _ in 0..frames {
        gfx.write_frame_uniforms(&camera, &sky);
        pixels = gfx
            .render(
                meshes.iter().copied(),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels");
    }
    pixels.as_chunks::<4>().0.to_vec()
}

fn mean_of_rows(pixels: &[[u8; 3]], rows: std::ops::Range<u32>) -> [f32; 3] {
    let pixels = &pixels[(rows.start * SIZE.0) as usize..(rows.end * SIZE.0) as usize];
    [0, 1, 2].map(|channel| {
        pixels.iter().map(|p| f32::from(p[channel])).sum::<f32>() / pixels.len() as f32
    })
}

#[test]
fn underwater_view_shows_sky_above_horizon() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE.0, SIZE.1) else {
        eprintln!("skipping waterline sky test: no compatible GPU adapter");
        return;
    };
    let level = (Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Z);
    let mut sky_from = |in_water: f32| {
        let sky = SkyUniforms {
            cloud_wind: [0.0, in_water, 0.0, 0.0],
            ..midday()
        };
        let pixels = picture(&mut gfx, &[], level, sky, 0.4, 2);
        [mean_of_rows(&pixels, 0..16), mean_of_rows(&pixels, 20..36)]
    };
    let [dry_above, dry_below] = sky_from(0.0);
    let [above, below] = sky_from(1.0);
    assert!(dry_above[2] > 60.0 && dry_below[2] > 20.0, "no sky at all");
    for (wet, dry) in above.iter().zip(dry_above) {
        assert!((wet - dry).abs() < 3.0, "{above:?} is not {dry_above:?}");
    }
    assert!(below[2] < 3.0, "sky under the water: {below:?}");
    let [deep, _] = sky_from(2.0);
    assert!(deep[2] < 3.0, "sky from deep in the water: {deep:?}");
}

#[test]
fn classic_haze_excludes_underwater_pixels() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE.0, SIZE.1) else {
        eprintln!("skipping underwater haze test: no compatible GPU adapter");
        return;
    };
    let floor = floor_at(&gfx, -20.0, 0.1);
    let down = (Vec3::ZERO, Vec3::new(0.0, -1.0, -0.01).normalize());
    let mut middle = |submerged: f32, haze: f32| {
        let pixels = picture_in(&mut gfx, &[&floor], down, midday(), 0.4, 2, |camera| {
            camera.submerged_water = [5.0, 0.0, 0.0, submerged];
            camera.atmosphere_params = [haze, 0.0, 0.0, 0.0];
            camera.atmosphere_color = [1.0, 1.0, 1.0, 0.0];
        });
        pixels[(SIZE.0 * SIZE.1 / 2 + SIZE.0 / 2) as usize].map(f32::from)
    };
    let (dry_clear, dry_hazy) = (middle(0.0, 0.0), middle(0.0, 0.05));
    assert!(
        dry_hazy[0] > dry_clear[0] + 40.0,
        "no haze in the air at all"
    );
    let (clear, hazy) = (middle(1.0, 0.0), middle(1.0, 0.05));
    for (hazy, clear) in hazy.iter().zip(clear) {
        assert!((hazy - clear).abs() < 2.0, "{hazy} is not {clear}");
    }
}

fn sea_of(look: WaterLook) -> World {
    let mut world = World::new();
    let sea = world.spawn(asterune_runtime::world_api::Object::empty());
    let water = Water {
        form: WaterForm::Sea,
        look: WaterLook {
            wave_size: 0.0,
            ..look
        },
        ..Water::default()
    };
    let _ = world
        .instances_mut()
        .add_builtin(sea, BuiltinComponent::Water(water));
    let started = std::time::Instant::now();
    loop {
        world.sync_ground_features();
        world.sync_waters(0.0, 0.0);
        if !world.waters().is_settling() {
            return world;
        }
        assert!(started.elapsed().as_secs() < 60, "the water never settled");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn floor_at(gfx: &Gfx, height: f32, shade: f32) -> GpuMesh {
    let floor = slab(gfx, shade);
    put_at(gfx, &floor, height);
    floor
}

fn slab(gfx: &Gfx, shade: f32) -> GpuMesh {
    let (vertices, indices) = crate::mesh::cuboid(Vec3::new(200.0, 1.0, 200.0));
    let geometry = Geometry::new(gfx, &vertices, &indices);
    let color = [shade, shade, shade, 1.0];
    GpuMesh::new(gfx, geometry, None, color, [1.0; 2], false, 0)
}

fn put_at(gfx: &Gfx, slab: &GpuMesh, height: f32) {
    slab.write_model(gfx, glam::Mat4::from_translation(Vec3::Y * (height - 0.5)));
}

#[test]
fn deep_floor_blue_is_bounded_by_water_color() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE.0, SIZE.1) else {
        eprintln!("skipping deep floor test: no compatible GPU adapter");
        return;
    };
    let color = [0.05, 0.33, 0.36];
    gfx.set_waters(&sea_of(WaterLook {
        color,
        transparency: 0.9,
        ..WaterLook::default()
    }));
    let down = Vec3::new(0.0, -1.0, -0.4).normalize();
    let mut light_of = |shade: f32| {
        let floor = floor_at(&gfx, -12.0, shade);
        let from = (Vec3::new(0.0, 6.0, 0.0), down);
        let seen = picture(&mut gfx, &[&floor], from, midday(), 1.0, 2);
        mean_of_rows(&seen, 8..28).map(|value| (value / 255.0).powf(2.2))
    };
    let (pale, black) = (light_of(0.8), light_of(0.0));
    let [_, green, blue] = [0, 1, 2].map(|channel| pale[channel] - black[channel]);
    assert!(green > 0.01, "no floor in sight: {pale:?} {black:?}");
    let (seen, own) = (blue / green, color[2] / color[1]);
    assert!(
        seen < own * 1.15,
        "{seen} times as blue as green, not {own}"
    );
}

fn fill_with_glowing_fog(gfx: &mut Gfx) {
    let fog = FogVolume {
        density: 0.1,
        emission: [0.1, 0.1, 0.1],
        emission_brightness: 1.0,
        edge_fade: 0.0,
        ..Default::default()
    };
    gfx.set_fog_volumes(vec![GpuFogVolume::new(
        &fog,
        Vec3::Y * 10.0,
        glam::Quat::IDENTITY,
        Vec3::new(200.0, 20.0, 200.0),
    )]);
}

fn no_light() -> SkyUniforms {
    SkyUniforms {
        sun_dir: [0.0, 1.0, 0.0, 0.0],
        ..Default::default()
    }
}

#[test]
fn emissive_fog_brightness_matches_over_water_and_ground() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE.0, SIZE.1) else {
        eprintln!("skipping fogged water test: no compatible GPU adapter");
        return;
    };
    let world = sea_of(WaterLook::default());
    let floor = floor_at(&gfx, -2.0, 0.0);
    let down = Vec3::new(0.0, -1.0, -1.0).normalize();
    let from = (Vec3::new(0.0, 9.0, 0.0), down);
    fill_with_glowing_fog(&mut gfx);
    let night = no_light();
    let mut seen = |wet: bool| {
        let dry = World::new();
        gfx.set_waters(if wet { &world } else { &dry });
        mean_of_rows(&picture(&mut gfx, &[&floor], from, night, 0.0, 40), 8..28)
    };
    let (water, ground) = (seen(true), seen(false));
    assert!(ground[2] > 40.0, "no fog: {ground:?}");
    for (water, ground) in water.iter().zip(ground) {
        assert!((water - ground).abs() < 4.0, "{water} over {ground}");
    }
}

#[test]
fn clear_glass_is_invisible_in_emissive_fog() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE.0, SIZE.1) else {
        eprintln!("skipping glass in fog test: no compatible GPU adapter");
        return;
    };
    gfx.world_variants.build_synchronously();
    fill_with_glowing_fog(&mut gfx);
    let floor = floor_at(&gfx, -2.0, 0.0);
    let clear = MaterialVariantDescription {
        name: "Clear".to_owned(),
        base_material: 1,
        material_asset: String::new(),
        metres_per_tile: 0.0,
        roughness: 0.0,
        metalness: 0.0,
        channels: MaterialChannels {
            transmission: 1.0,
            ior: 1.0,
            thickness: 0.0,
            ..Default::default()
        },
        surface_shader: String::new(),
        shader_params: Vec::new(),
    };
    let mut glass = slab(&gfx, 1.0);
    glass.set_material(1, "");
    glass.set_material_variant("Clear", 1);
    gfx.set_material_variants(vec![clear], Vec::new());
    put_at(&gfx, &glass, 2.0);
    let down = Vec3::new(0.0, -1.0, -1.0).normalize();
    let mut seen = |meshes: &[&GpuMesh]| {
        let from = (Vec3::new(0.0, 9.0, 0.0), down);
        mean_of_rows(
            &picture(&mut gfx, meshes, from, no_light(), 0.0, 40),
            20..36,
        )
    };
    let (through, without) = (seen(&[&floor, &glass]), seen(&[&floor]));
    assert!(without[2] > 40.0, "no fog: {without:?}");
    for (through, without) in through.iter().zip(without) {
        assert!((through - without).abs() < 4.0, "{through}, not {without}");
    }
}

#[test]
fn impostor_between_two_pictures_is_opaque() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE.0, SIZE.1) else {
        eprintln!("skipping impostor alpha test: no compatible GPU adapter");
        return;
    };
    gfx.set_temporal_accumulation(false);
    let (vertices, indices) = crate::mesh::cuboid(Vec3::ONE);
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let post = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
    post.write_model(&gfx, glam::Mat4::from_scale(Vec3::new(1.0, 4.0, 1.0)));
    let half = glam::Vec2::new(1.0, 2.5);
    gfx.capture_impostor(3, &[&post], Vec3::ZERO, half);
    let level = (Vec3::ZERO, Vec3::NEG_Z);
    let bare = picture_with_alpha(&mut gfx, &[], level, midday(), 1.0, 2);
    let between = std::f32::consts::PI / IMPOSTOR_VIEWS as f32;
    let at = Vec3::new(0.0, 0.0, -6.0);
    gfx.set_impostors(&[ImpostorInstance::new(at, half, 3, 0.0).turned(between)]);
    let drawn = picture_with_alpha(&mut gfx, &[], level, midday(), 1.0, 2);
    let covered = drawn.iter().zip(&bare).filter(|(a, b)| a != b).count();
    assert!(covered > 50, "only {covered} pixels show the impostor");
    let clear = drawn.iter().filter(|p| p[3] < 255).count();
    assert_eq!(clear, 0, "see-through pixels");
}
