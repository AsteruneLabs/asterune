use bytemuck::Zeroable;

use crate::mesh;
use crate::render::depth::perspective_infinite_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};

const WIDTH: u32 = 160;
const HEIGHT: u32 = 90;

struct NeonScene {
    gfx: Gfx,
    particles: ParticleBatcher,
    panel: GpuMesh,
    wall: GpuMesh,
    eye: glam::Vec3,
    projection: glam::Mat4,
}

impl NeonScene {
    fn new(color: [f32; 4]) -> Option<Self> {
        let Ok(gfx) = Gfx::new_offscreen(WIDTH, HEIGHT) else {
            eprintln!("skipping glow test: no compatible GPU adapter");
            return None;
        };
        let (vertices, indices) = mesh::cuboid(glam::Vec3::splat(2.0));
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let mut panel = GpuMesh::new(&gfx, cube.clone(), None, color, [1.0; 2], false, 0);
        panel.set_material(2, "");
        panel.write_model(&gfx, glam::Mat4::IDENTITY);
        let wall = GpuMesh::new(
            &gfx,
            cube,
            None,
            [0.02, 0.02, 0.02, 1.0],
            [1.0; 2],
            false,
            0,
        );
        wall.write_model(
            &gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(20.0, 20.0, 0.1),
                glam::Quat::IDENTITY,
                glam::Vec3::new(0.0, 0.0, -2.0),
            ),
        );
        Some(Self {
            gfx,
            particles,
            panel,
            wall,
            eye: glam::Vec3::new(0.0, 0.0, 4.0),
            projection: perspective_infinite_reverse_z(
                70f32.to_radians(),
                WIDTH as f32 / HEIGHT as f32,
                0.1,
            ),
        })
    }

    fn row(&mut self, post: effects::PostProcess, exposure: f32, channel: usize) -> Vec<f32> {
        self.exposed_row(post, exposure, channel, None, 2)
    }

    fn exposed_row(
        &mut self,
        post: effects::PostProcess,
        exposure: f32,
        channel: usize,
        automatic: Option<f32>,
        frames: usize,
    ) -> Vec<f32> {
        let view_proj = self.projection
            * glam::camera::rh::view::look_to_mat4(self.eye, glam::Vec3::NEG_Z, glam::Vec3::Y);
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_proj.to_cols_array_2d();
        camera.camera_pos = self.eye.extend(2048.0).to_array();
        camera.key_color = [0.0, 0.0, 0.0, exposure];
        if let Some(ev) = automatic {
            camera.auto_exposure = [1.0, ev, ev, 1000.0];
            self.gfx.set_frame_seconds(0.1);
        }
        camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
        self.gfx.write_frame_uniforms(
            &camera,
            &SkyUniforms {
                ndc_to_ray: sky_ray_matrix(
                    self.projection
                        * glam::camera::rh::view::look_to_mat4(
                            glam::Vec3::ZERO,
                            glam::Vec3::NEG_Z,
                            glam::Vec3::Y,
                        ),
                ),
                ..Default::default()
            },
        );
        let mut pixels = Vec::new();
        for _ in 0..frames {
            pixels = self
                .gfx
                .render(
                    [&self.panel, &self.wall].into_iter(),
                    None,
                    &self.particles,
                    &GuiRenderData::default(),
                    self.eye,
                    view_proj,
                    post,
                    None,
                )
                .expect("offscreen frame")
                .expect("pixels");
        }
        (0..WIDTH)
            .map(|x| f32::from(pixels[((HEIGHT / 2 * WIDTH + x) * 4) as usize + channel]))
            .collect()
    }
}

#[test]
fn close_neon_edges_remain_visible_under_bloom() {
    let Some(mut scene) = NeonScene::new([0.01, 0.025, 0.1, 1.0]) else {
        return;
    };
    let glow = |glow_halo| effects::PostProcess {
        glow_halo,
        ..Default::default()
    };
    let bare = scene.row(glow(0.0), 1.0, 2);
    let glowing = scene.row(glow(1.0), 1.0, 2);
    let blue = |x: u32| glowing[x as usize];
    let centre = blue(WIDTH / 2);
    assert!(centre > 40.0, "the neon shows: {centre}");
    let own = bare[(WIDTH / 2) as usize];
    assert!(
        (centre - own).abs() <= own * 0.04 + 1.0,
        "the halo is not painted over the neon: {centre} with it, {own} without"
    );
    let edge = (WIDTH / 2..WIDTH)
        .find(|&x| blue(x) < centre * 0.75)
        .expect("the panel ends inside the picture");
    let inside = blue(edge - 3);
    assert!(
        (inside - centre).abs() <= centre * 0.06,
        "even out to the edge: {inside} near it, {centre} in the middle"
    );
    let outside = blue(edge + 3);
    let far = blue(WIDTH - 1);
    assert!(
        outside > far + 4.0,
        "a halo beside it: {outside} against {far}"
    );
    assert!(
        outside < centre * 0.75,
        "the halo is dimmer than the neon: {outside} against {centre}"
    );
}

#[test]
fn strong_red_glow_stays_red_through_aces() {
    let Some(mut scene) = NeonScene::new([1.0, 0.02, 0.02, 1.0]) else {
        return;
    };
    scene
        .gfx
        .set_tonemapper(crate::render::post::tonemap::Tonemapper::Aces);
    let post = effects::PostProcess {
        glow_halo: 0.0,
        ..Default::default()
    };
    let centre = (WIDTH / 2) as usize;
    for exposure in [1.0, 4.0, 16.0, 64.0] {
        let [r, g, b] = [0, 1, 2].map(|channel| scene.row(post, exposure, channel)[centre]);
        assert!(
            r - g > 64.0 && (g - b).abs() <= 6.0,
            "{r}, {g}, {b} at {exposure}x"
        );
    }
}

#[cfg(feature = "render-post")]
#[test]
fn bloom_threshold_uses_display_brightness() {
    let Some(mut scene) = NeonScene::new([0.5, 0.5, 0.5, 1.0]) else {
        return;
    };
    let post = |bloom_intensity| effects::PostProcess {
        glow_halo: 0.0,
        bloom_threshold: 1.2,
        bloom_size: 24.0,
        bloom_intensity,
        ..Default::default()
    };
    let beside = (WIDTH * 3 / 4) as usize;
    for (exposure, blooms) in [(1.0, false), (4.0, true)] {
        let without = scene.row(post(0.0), exposure, 1)[beside];
        let with = scene.row(post(1.0), exposure, 1)[beside];
        assert_eq!(
            with > without + 3.0,
            blooms,
            "shown at {exposure}x: {with} with bloom, {without} without"
        );
    }
    let manual = scene.row(post(1.0), 4.0, 1);
    drop(scene);
    let Some(mut scene) = NeonScene::new([0.5, 0.5, 0.5, 1.0]) else {
        return;
    };
    let automatic = scene.exposed_row(post(1.0), 1.0, 1, Some(2.0), 1);
    assert!(manual[beside] > 10.0, "the reference has a halo");
    assert!(
        (automatic[beside] - manual[beside]).abs() <= 2.0,
        "automatic exposure blooms on the first frame: {} against {}",
        automatic[beside],
        manual[beside]
    );
}
