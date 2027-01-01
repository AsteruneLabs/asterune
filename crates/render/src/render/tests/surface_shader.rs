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

const PAINT: &str = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {
    var out = base;
    out.color = vec4<f32>(param(0u).xyz, 1.0);
    out.roughness = 1.0;
    out.metallic = 0.0;
    return out;
}
";

struct Painted {
    gfx: Gfx,
    camera: CameraUniforms,
    sky: SkyUniforms,
    view_proj: glam::Mat4,
    particles: ParticleBatcher,
    mesh: GpuMesh,
}

impl Painted {
    fn new() -> Option<Self> {
        let Ok(mut gfx) = Gfx::new_offscreen(48, 48) else {
            eprintln!("skipping: no compatible GPU adapter");
            return None;
        };
        gfx.world_variants.build_synchronously();
        gfx.set_offscreen_readback(true);
        let white = vec![255_u8; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
        gfx.set_skybox(Some(&std::array::from_fn(|_| white.clone())));
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let view_proj = perspective_reverse_z(0.9, 1.0, 0.1, 100.0);
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_proj.to_cols_array_2d();
        camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
        camera.key_color = [0.0, 0.0, 0.0, 0.5];
        camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
        camera.local_meta = [0.0, 0.0, 1.0, 0.0];
        let sky = SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_proj),
            settings: [1.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        let mut mesh = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.set_material(1, "");
        mesh.set_material_variant("ScriptPaint", 1);
        mesh.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -3.0))
                * glam::Mat4::from_scale(glam::Vec3::splat(2.0)),
        );
        Some(Self {
            gfx,
            camera,
            sky,
            view_proj,
            particles,
            mesh,
        })
    }

    fn centre(&mut self, color: [f32; 4], shader: &str) -> [i32; 3] {
        let variant = MaterialVariantDescription {
            name: "ScriptPaint".to_owned(),
            base_material: 1,
            material_asset: String::new(),
            metres_per_tile: 0.0,
            roughness: -1.0,
            metalness: -1.0,
            channels: Default::default(),
            surface_shader: shader.to_owned(),
            shader_params: vec![color],
        };
        let mut pixels = Vec::new();
        for _ in 0..2 {
            self.gfx
                .set_material_variants(vec![variant.clone()], Vec::new());
            self.gfx.write_frame_uniforms(&self.camera, &self.sky);
            pixels = self
                .gfx
                .render(
                    std::iter::once(&self.mesh),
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
        let at = (24 * 48 + 24) * 4;
        std::array::from_fn(|channel| i32::from(pixels[at + channel]))
    }
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 0.0];

#[test]
fn surface_shader_applies_to_matching_variant() {
    let Some(mut painted) = Painted::new() else {
        return;
    };
    let [red_a, red_g, red_b] = painted.centre(RED, PAINT);
    let [blue_a, blue_g, blue_b] = painted.centre(BLUE, PAINT);
    eprintln!("red param: {red_a} {red_g} {red_b}; blue param: {blue_a} {blue_g} {blue_b}");
    assert!(
        (red_a - red_b).abs() > 60 && (blue_a - blue_b).abs() > 60,
        "the parameter decides the colour"
    );
    assert!(
        (red_a - red_b).signum() == -(blue_a - blue_b).signum(),
        "red and blue swap channels"
    );
    assert!(red_g < 40 && blue_g < 40);
    let broken =
        "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput { return nope; }";
    let [plain_a, plain_g, plain_b] = painted.centre(RED, broken);
    assert!(matches!(
        crate::render::shader_reports::compile_result(broken),
        Some(Some(_))
    ));
    assert!(
        (plain_a - plain_b).abs() < 30 && plain_g > 40,
        "a white part stays white: {plain_a} {plain_g} {plain_b}"
    );
}

#[test]
fn pending_variant_compilation_preserves_active_shader() {
    let Some(mut painted) = Painted::new() else {
        return;
    };
    let before = painted.centre(RED, PAINT);
    let old_key = painted.gfx.world_variants.frame_key();
    painted.gfx.world_variants.stop_building();
    painted.camera.fog_params[3] = 1.0;
    let after = painted.centre(RED, PAINT);
    assert_ne!(painted.gfx.world_variants.frame_key(), old_key);
    for (before, after) in before.iter().zip(after) {
        assert!((before - after).abs() < 12, "{before} became {after}");
    }
    assert!((after[0] - after[2]).abs() > 60, "{after:?}");
}
