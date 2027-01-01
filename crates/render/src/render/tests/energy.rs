use std::rc::Rc;

use asterune_core_types::materials::MaterialChannels;
use bytemuck::Zeroable;

use crate::mesh;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::materials::material_variants::MaterialVariantDescription;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::pipelines::SKYBOX_SIZE;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};

fn linear(byte: u8) -> f32 {
    let value = f32::from(byte) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

struct Furnace {
    gfx: Gfx,
    sphere: Rc<Geometry>,
    particles: ParticleBatcher,
    camera: CameraUniforms,
    sky: SkyUniforms,
    view_proj: glam::Mat4,
    variants: Vec<MaterialVariantDescription>,
}

impl Furnace {
    const EXPOSURE: f32 = 0.5;

    fn new(variants: Vec<MaterialVariantDescription>) -> Option<Self> {
        let Ok(mut gfx) = Gfx::new_offscreen(96, 96) else {
            eprintln!("skipping the white furnace: no compatible GPU adapter");
            return None;
        };
        gfx.set_offscreen_readback(true);
        let white = vec![255_u8; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
        gfx.set_skybox(Some(&std::array::from_fn(|_| white.clone())));
        let (vertices, indices) = mesh::sphere(48, 32);
        let sphere = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(sphere.clone());
        let view_proj = perspective_reverse_z(0.9, 1.0, 0.1, 100.0);
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_proj.to_cols_array_2d();
        camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
        camera.key_color = [0.0, 0.0, 0.0, Self::EXPOSURE];
        camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
        camera.local_meta = [0.0, 0.0, 1.0, 0.0];
        let sky = SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_proj),
            settings: [1.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        gfx.set_material_variants(variants.clone(), Vec::new());
        Some(Self {
            gfx,
            sphere,
            particles,
            camera,
            sky,
            view_proj,
            variants,
        })
    }

    fn kept(&mut self, color: [f32; 4], dress: impl FnOnce(&mut GpuMesh)) -> [f32; 2] {
        let gfx = &mut self.gfx;
        let mut mesh = GpuMesh::new(gfx, self.sphere.clone(), None, color, [1.0; 2], false, 0);
        dress(&mut mesh);
        gfx.set_material_variants(self.variants.clone(), Vec::new());
        mesh.write_model(
            gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -4.0))
                * glam::Mat4::from_scale(glam::Vec3::splat(3.0)),
        );
        let mut pixels = Vec::new();
        for _ in 0..3 {
            gfx.write_frame_uniforms(&self.camera, &self.sky);
            pixels = gfx
                .render(
                    std::iter::once(&mesh),
                    None,
                    &self.particles,
                    &GuiRenderData::default(),
                    glam::Vec3::ZERO,
                    self.view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame")
                .expect("pixels");
        }
        let radiance = |cx: usize, cy: usize| {
            let mut sum = 0.0;
            for y in cy - 2..=cy + 2 {
                for x in cx - 2..=cx + 2 {
                    sum += linear(pixels[(y * 96 + x) * 4 + 1]) + 0.04;
                }
            }
            sum / 25.0 / Self::EXPOSURE
        };
        let world = radiance(4, 4);
        assert!(
            (world - 1.0).abs() < 0.03,
            "the background should be the white world itself, read {world}"
        );
        [radiance(48, 48) / world, radiance(48, 78) / world]
    }
}

fn furnace_variant(name: &str, channels: MaterialChannels) -> MaterialVariantDescription {
    MaterialVariantDescription {
        name: name.to_owned(),
        base_material: 1,
        material_asset: String::new(),
        metres_per_tile: 0.0,
        roughness: -1.0,
        metalness: -1.0,
        channels,
        surface_shader: String::new(),
        shader_params: Vec::new(),
    }
}

#[test]
fn white_furnace_conserves_energy() {
    let Some(mut furnace) = Furnace::new(vec![
        furnace_variant("FurnaceZero", Default::default()),
        furnace_variant(
            "FurnaceCoat",
            MaterialChannels {
                clearcoat: 1.0,
                ..Default::default()
            },
        ),
        furnace_variant(
            "FurnaceSheen",
            MaterialChannels {
                sheen: 1.0,
                ..Default::default()
            },
        ),
        furnace_variant(
            "FurnaceRough",
            MaterialChannels {
                diffuse_roughness: 1.0,
                ..Default::default()
            },
        ),
    ]) else {
        return;
    };
    let cases: [(f32, Option<&str>, bool); 7] = [
        (0.0, None, true),
        (0.5, None, true),
        (1.0, None, true),
        (0.0, Some("FurnaceZero"), true),
        (0.0, Some("FurnaceCoat"), false),
        (0.0, Some("FurnaceSheen"), false),
        (0.0, Some("FurnaceRough"), true),
    ];
    for (reflectance, variant, held) in cases {
        let kept = furnace.kept([1.0; 4], |mesh| {
            mesh.set_material(1, "");
            if let Some(name) = variant {
                mesh.set_material_variant(name, 1);
            }
            mesh.set_reflectance(reflectance);
        });
        for (label, kept) in ["facing", "toward the rim"].into_iter().zip(kept) {
            eprintln!(
                "white furnace, Reflectance {reflectance}, variant {variant:?}, {label}: {:.1}% kept",
                kept * 100.0
            );
            if held {
                assert!(
                    (0.97..=1.03).contains(&kept),
                    "a white surface with Reflectance {reflectance} (variant {variant:?}) kept \
                     {:.1}% of the light it received, {label}",
                    kept * 100.0
                );
            }
        }
    }
}

#[test]
fn builtin_cloth_preserves_color_saturation() {
    let Some(mut furnace) = Furnace::new(Vec::new()) else {
        return;
    };
    let id = |name| asterune_core_types::enums::material_id(name).unwrap();
    let dark = [0.15, 0.15, 0.15, 1.0];
    let plain = furnace.kept(dark, |mesh| mesh.set_material(id("Plastic"), ""));
    for cloth in ["Fabric", "Wool", "Denim", "Carpet"] {
        let kept = furnace.kept(dark, |mesh| mesh.set_material(id(cloth), ""));
        eprintln!("{cloth} {kept:.3?}, Plastic {plain:.3?} (facing, toward the rim)");
        for (cloth_kept, plain) in kept.into_iter().zip(plain) {
            assert!(
                cloth_kept < plain + 0.05,
                "15% grey {cloth} sent back {cloth_kept:.3} of the light, Plastic {plain:.3}"
            );
        }
    }
}

#[test]
fn rough_diffuse_flattens_front_lit_sphere() {
    let Ok(mut gfx) = Gfx::new_offscreen(96, 96) else {
        eprintln!("skipping rough diffuse: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let black = vec![0_u8; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
    gfx.set_skybox(Some(&std::array::from_fn(|_| black.clone())));
    let (vertices, indices) = mesh::sphere(96, 64);
    let sphere = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(sphere.clone());
    let eye = glam::Vec3::ZERO;
    let fov = 0.09;
    let view_proj = perspective_reverse_z(fov, 1.0, 0.1, 100.0);
    let sun = glam::Vec3::Z;
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.cascade_view_proj = gfx
        .cascade_view_projections(eye, -glam::Vec3::Z, fov, sun)
        .map(|matrix| matrix.to_cols_array_2d());
    camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
    camera.sun_dir = sun.extend(1.0).to_array();
    camera.key_color = [0.5, 0.5, 0.5, 1.0];
    camera.lighting_params = [1.0, 0.0, 0.0, 0.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    camera.local_meta = [0.0, gfx.shadow_distance(), 0.0, 0.0];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        settings: [1.0, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    let variant = |name: &str, diffuse_roughness: f32| MaterialVariantDescription {
        name: name.to_owned(),
        base_material: 1,
        material_asset: String::new(),
        metres_per_tile: 0.0,
        roughness: 1.0,
        metalness: 0.0,
        channels: MaterialChannels {
            diffuse_roughness,
            ..Default::default()
        },
        surface_shader: String::new(),
        shader_params: Vec::new(),
    };
    let variants = vec![variant("Lambert", 0.0), variant("Clay", 1.0)];
    let mut shade = |name: &str| {
        let mut mesh = GpuMesh::new(
            &gfx,
            sphere.clone(),
            None,
            [0.5, 0.5, 0.5, 1.0],
            [1.0; 2],
            false,
            0,
        );
        mesh.set_material(1, "");
        mesh.set_material_variant(name, 1);
        gfx.set_material_variants(variants.clone(), Vec::new());
        mesh.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -40.0))
                * glam::Mat4::from_scale(glam::Vec3::splat(3.0)),
        );
        let mut pixels = Vec::new();
        for _ in 0..3 {
            gfx.write_frame_uniforms(&camera, &sky);
            pixels = gfx
                .render(
                    std::iter::once(&mesh),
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
        let radiance = |cx: usize, cy: usize| {
            let mut sum = 0.0;
            for y in cy - 1..=cy + 1 {
                for x in cx - 1..=cx + 1 {
                    sum += linear(pixels[(y * 96 + x) * 4 + 1]);
                }
            }
            sum / 9.0
        };
        (radiance(48, 48), radiance(48, 82))
    };
    let (lambert_centre, lambert_rim) = shade("Lambert");
    let (clay_centre, clay_rim) = shade("Clay");
    eprintln!("Lambert {lambert_centre} .. {lambert_rim}, clay {clay_centre} .. {clay_rim}");
    assert!(
        lambert_centre > 0.05,
        "the sun lights the sphere: {lambert_centre}"
    );
    let lambert_falloff = lambert_rim / lambert_centre;
    assert!(
        (0.4..0.7).contains(&lambert_falloff),
        "Lambert's rim: {lambert_falloff}"
    );
    let clay_falloff = clay_rim / clay_centre;
    assert!(
        (0.95..1.4).contains(&clay_falloff),
        "a rough sphere's rim over its centre: {clay_falloff}"
    );
    let centre = clay_centre / lambert_centre;
    assert!(
        (0.74..0.95).contains(&centre),
        "the rough centre over Lambert's: {centre}"
    );
}

#[cfg(feature = "render-gi")]
#[test]
fn indirect_light_stays_stable_beside_emitter() {
    use super::temporal::{camera_at, write_frame};
    use glam::{Mat4, Vec3};

    let mut gfx = Gfx::new_offscreen(64, 64).expect("GI test device");
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    gfx.set_frame_seconds(1.0 / 60.0);
    let projection = perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
    let mut camera = camera_at(projection);
    camera.ambient = [0.0; 4];
    camera.indoor_ambient = [0.0; 4];
    camera.lighting_params = [1.0, 0.0, 0.0, 0.0];
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let block = |position, size, material| {
        let mut mesh = GpuMesh::new(&gfx, cube.clone(), None, [1.0; 4], [1.0; 2], false, 0);
        mesh.set_material(material, "");
        mesh.write_model(
            &gfx,
            Mat4::from_translation(position) * Mat4::from_scale(size),
        );
        mesh
    };
    let wall = block(Vec3::new(0.0, 0.0, -4.5), Vec3::new(8.0, 8.0, 1.0), 1);
    let lamp = block(Vec3::new(1.5, 0.0, -1.5), Vec3::splat(0.75), 2);
    let mut draw = |lit: bool| {
        write_frame(&gfx, &camera);
        let pixels = gfx
            .render(
                std::iter::once(&wall).chain(lit.then_some(&lamp)),
                None,
                &particles,
                &GuiRenderData::default(),
                Vec3::ZERO,
                projection,
                effects::PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap();
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[1])
            .collect::<Vec<_>>()
    };
    for _ in 0..80 {
        draw(true);
    }
    let frames: Vec<_> = (0..48).map(|_| draw(true)).collect();
    let unstable = (0..frames[0].len())
        .filter(|&i| {
            let values = frames.iter().map(|p| p[i]);
            values.clone().max().unwrap() - values.min().unwrap() > 3
        })
        .count();
    assert!(
        unstable * 100 < frames[0].len(),
        "{unstable} wall pixels pulsed"
    );

    for _ in 0..63 {
        draw(false);
    }
    let dark = draw(false);
    let mean = |p: &[u8]| p.iter().map(|&v| f32::from(v)).sum::<f32>() / p.len() as f32;
    let lit = mean(&frames[0]);
    let unlit = mean(&dark);
    assert!(
        lit > 10.0 && unlit < lit * 0.2,
        "wall brightness {lit} with lamp, {unlit} without"
    );
    assert_eq!(gfx.gpu_error_count(), 0);
}

#[test]
fn minified_projector_preserves_average_light() {
    use glam::Vec3;
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    let stripes = image::RgbaImage::from_fn(256, 256, |x, _| {
        image::Rgba([if x % 2 == 0 { 0 } else { 255 }, 188, 0, 255])
    });
    let lamp = effects::LocalLight {
        kind: effects::LightKind::Spot {
            direction: -Vec3::Z,
            angle: 40.0,
        },
        color: Vec3::ONE,
        range: 10.0,
        brightness: 4.0,
        reference: Vec3::X,
        textures: gfx.upload_light_texture("stripes", &stripes) + 1,
        ..Default::default()
    };
    let lights = crate::render::pack_local_lights(&[(lamp, 0.05)], Vec3::ZERO, false);
    gfx.write_local_lights(&lights.uniforms);
    let (vertices, indices) = mesh::cuboid(Vec3::new(10.0, 10.0, 0.1));
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(geometry.clone());
    let wall = GpuMesh::new(
        &gfx,
        geometry,
        None,
        [0.5, 0.5, 0.5, 1.0],
        [1.0; 2],
        false,
        0,
    );
    wall.write_model(&gfx, glam::Mat4::from_translation(Vec3::NEG_Z * 4.0));
    let view = perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
    let mut camera = super::temporal::camera_at(view);
    camera.ambient = [0.0; 4];
    camera.indoor_ambient = camera.ambient;
    camera.local_meta[0] = 1.0;
    camera.lighting_params[0] = 1.0;
    super::temporal::write_frame(&gfx, &camera);
    let pixels = gfx
        .render(
            std::iter::once(&wall),
            None,
            &particles,
            &GuiRenderData::default(),
            Vec3::ZERO,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap();
    for x in 22..42 {
        let start = (32 * 64 + x) * 4;
        let [r, g, b] = [pixels[start], pixels[start + 1], pixels[start + 2]];
        assert!(g > b + 30 && r.abs_diff(g) <= 5, "column {x}: {r} {g} {b}");
    }
}
