use asterune_core_types::enums::{RENDER_LAYER_DEFAULT, RENDER_LAYER_VIEWMODEL};
use asterune_runtime::instance::GeometryComponent;
use asterune_runtime::instance::geometry::deform::{MeshDeformation, SkinBinding, SkinBone};
use asterune_runtime::instance::object::Shape;
use glam::{Mat4, Quat, Vec3};

use super::temporal::{camera_at, offscreen, write_frame};
use crate::mesh;
use crate::render::geometry::skinning::GpuSkinning;
use crate::render::post::screen_space::SCREEN_CONTACT_SHADOWS;
use crate::render::{
    Geometry, Gfx, GpuMesh, GuiRenderData, ParticleBatcher, effects, pack_local_lights,
    perspective_reverse_z,
};

const SUN: Vec3 = Vec3::new(0.6, 1.0, 0.8);

fn block(gfx: &Gfx, size: Vec3, model: Mat4, top_normal: Vec3) -> GpuMesh {
    let (mut vertices, indices) = mesh::cuboid(size);
    for vertex in &mut vertices {
        if vertex.normal[1] > 0.99 {
            vertex.normal = top_normal.to_array();
        }
    }
    let cube = Geometry::new(gfx, &vertices, &indices);
    let mesh = GpuMesh::new(gfx, cube, None, [0.6, 0.6, 0.6, 1.0], [1.0; 2], false, 0);
    mesh.write_model(gfx, model);
    mesh
}

fn visibility(
    gfx: &mut Gfx,
    meshes: [&GpuMesh; 2],
    lamp: Option<effects::LocalLight>,
    seen: (Vec3, Mat4),
    sun: Vec3,
) -> Vec<u8> {
    drawn(gfx, meshes, lamp, seen, sun, false)
}

fn drawn(
    gfx: &mut Gfx,
    meshes: [&GpuMesh; 2],
    lamp: Option<effects::LocalLight>,
    (eye, view): (Vec3, Mat4),
    sun: Vec3,
    lamp_only: bool,
) -> Vec<u8> {
    gfx.set_temporal_accumulation(false);
    let particles = ParticleBatcher::new(meshes[1].geometry.clone());
    let sun = sun.normalize();
    let mut camera = camera_at(view);
    let cascades = gfx.sun_cascades(eye, -eye.normalize(), 1.0, sun);
    camera.cascade_view_proj = cascades.map(|(matrix, _)| matrix.to_cols_array_2d());
    camera.cascade_blend = cascades.map(|(_, fit)| fit);
    camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
    camera.sun_dir = sun.extend(1.0).to_array();
    camera.ambient = [0.1, 0.1, 0.1, 1.0];
    camera.key_color = [0.7, 0.7, 0.7, 1.0];
    camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
    camera.local_meta = [0.0, gfx.shadow_distance(), 0.0, 2.0];
    if let Some(light) = lamp {
        let packed = pack_local_lights(&[(light, 0.05)], eye, true);
        gfx.write_local_lights(&packed.uniforms);
        gfx.write_projected_shadow_casters(&packed.projected_shadow_casters);
        gfx.write_point_shadow_casters(&packed.point_shadow_casters);
        camera.local_shadow_matrices = packed.shadow_matrices;
        camera.local_meta = [1.0, gfx.shadow_distance(), 0.0, 9.0];
    }
    if lamp_only {
        camera.ambient = [0.0, 0.0, 0.0, 1.0];
        camera.indoor_ambient = camera.ambient;
        camera.key_color = [0.0, 0.0, 0.0, 1.0];
        camera.lighting_params[2] = 1.0;
        camera.local_meta[3] = 0.0;
    }
    write_frame(gfx, &camera);
    gfx.render(
        meshes.into_iter(),
        None,
        &particles,
        &GuiRenderData::default(),
        eye,
        view,
        effects::PostProcess::default(),
        None,
    )
    .unwrap()
    .unwrap()
}

fn post_shadow(
    gfx: &mut Gfx,
    lamp: Option<effects::LocalLight>,
    floor_normal: Vec3,
    sun: Vec3,
) -> impl Fn(f32, f32) -> u8 + use<> {
    layered_post_shadow(gfx, lamp, floor_normal, sun, RENDER_LAYER_DEFAULT)
}

fn layered_post_shadow(
    gfx: &mut Gfx,
    lamp: Option<effects::LocalLight>,
    floor_normal: Vec3,
    sun: Vec3,
    layer: u8,
) -> impl Fn(f32, f32) -> u8 + use<> {
    let stand = |y| Mat4::from_translation(Vec3::Y * y);
    let floor = block(gfx, Vec3::new(3.0, 0.1, 3.0), stand(-0.05), floor_normal);
    let mut post = block(gfx, Vec3::new(0.02, 0.24, 0.02), stand(0.12), Vec3::Y);
    post.set_render_layer(layer);
    let eye = Vec3::new(0.0, 0.56, 0.44);
    let view = perspective_reverse_z(1.0, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let pixels = visibility(gfx, [&floor, &post], lamp, (eye, view), sun);
    move |x: f32, z: f32| {
        let ndc = view.project_point3(Vec3::new(x, 0.0, z));
        let col = ((1.0 + ndc.x) * 240.0) as usize;
        let row = ((1.0 - ndc.y) * 160.0) as usize;
        pixels[(row * 480 + col) * 4]
    }
}

#[test]
fn thin_post_casts_continuous_shadow() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    for screen in [false, true] {
        gfx.set_screen_space(screen);
        let sample = post_shadow(&mut gfx, None, Vec3::Y, SUN);
        assert_eq!(
            gfx.screen_space.frame.get().has(SCREEN_CONTACT_SHADOWS),
            screen
        );
        let lit = sample(0.2, 0.2);
        let mut brightest = 0;
        let mut darkest = lit;
        for mm in 22..235 {
            let t = mm as f32 * 0.001;
            let (x, z) = (-0.6 * t, -0.8 * t);
            brightest = brightest.max(sample(x, z));
            for side in [-0.02, 0.02] {
                darkest = darkest.min(sample(x + side * 0.8, z - side * 0.6));
            }
        }
        assert!(brightest < lit / 3, "shadow core {brightest}, lit {lit}");
        assert!(
            darkest > lit.saturating_sub(20),
            "outside {darkest}, lit {lit}, screen space {screen}"
        );
        assert!(sample(-0.156, -0.208) > lit.saturating_sub(20));
    }
}

#[test]
fn viewmodel_casts_onto_world() {
    use effects::{LightKind, LightLayers, LocalLight};

    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let lamp = |kind, layers| {
        Some(LocalLight {
            kind,
            position: SUN * 0.5,
            color: Vec3::ONE,
            brightness: 2.0,
            range: 4.0,
            shadows: true,
            layers,
            ..Default::default()
        })
    };
    let spot = LightKind::Spot {
        direction: -SUN.normalize(),
        angle: 90.0,
    };
    for (lamp, blocked) in [
        (None, true),
        (lamp(LightKind::Point, LightLayers::Both), true),
        (lamp(spot, LightLayers::Both), true),
        (lamp(LightKind::Point, LightLayers::World), false),
        (lamp(spot, LightLayers::World), false),
    ] {
        let sample = layered_post_shadow(&mut gfx, lamp, Vec3::Y, SUN, RENDER_LAYER_VIEWMODEL);
        let (behind, beside) = (sample(-0.048, -0.064), sample(0.1, -0.1));
        assert!(beside > 200, "{lamp:?}: lit floor {beside}");
        assert_eq!(
            behind < beside / 3,
            blocked,
            "{lamp:?}: {behind} of {beside}"
        );
    }
}

#[test]
fn slanted_shadow_edge_resists_aliasing() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let floor = Mat4::from_translation(-Vec3::Y * 0.05);
    let floor = block(&gfx, Vec3::new(3.0, 0.1, 3.0), floor, Vec3::Y);
    let eye = Vec3::Y * 5.0;
    let fov = 0.08_f32;
    let pixel = 2.0 * eye.y * (0.5 * fov).tan() / 320.0;
    let cascade = gfx.cascade_view_projections(eye, -Vec3::Y, 1.0, SUN.normalize())[1];
    let texel = 2.0 / (cascade.row(0).truncate().length() * gfx.shadow_resolution());
    assert!(texel > 5.0 * pixel, "texel {texel}, pixel {pixel}");
    let height = 0.5;
    for degrees in [12.0_f32, 18.0, 25.0] {
        let turn = glam::Quat::from_rotation_y(degrees.to_radians());
        let away = turn * -Vec3::new(SUN.x, 0.0, SUN.z).normalize();
        let edge = Vec3::new(SUN.x, SUN.y, SUN.z) * height / SUN.y;
        let slab = Mat4::from_translation(edge - away * 0.5)
            * Mat4::from_quat(glam::Quat::from_rotation_arc(Vec3::Z, away));
        let slab = block(&gfx, Vec3::new(3.0, 0.002, 1.0), slab, Vec3::Y);
        let view = perspective_reverse_z(fov, 1.5, 0.01, 100.0)
            * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, away);
        let pixels = visibility(&mut gfx, [&floor, &slab], None, (eye, view), SUN);
        let at = |col: usize, row: usize| f32::from(pixels[(row * 480 + col) * 4]);
        let (lit, dark) = (at(240, 0), at(240, 319));
        assert!(lit > 200.0 && dark < 20.0, "lit {lit}, dark {dark}");
        for level in [0.25, 0.5, 0.75] {
            let level = dark + (lit - dark) * level;
            let line: Vec<f32> = (0..480)
                .map(|col| {
                    let row = (0..320).find(|&row| at(col, row) < level).unwrap();
                    let (above, below) = (at(col, row - 1), at(col, row));
                    row as f32 - (level - below) / (above - below)
                })
                .collect();
            let mean = line.iter().sum::<f32>() / 480.0;
            let stray = (line.iter().map(|row| (row - mean).powi(2)).sum::<f32>() / 480.0).sqrt();
            let stray = stray * pixel / texel;
            assert!(
                stray < 0.15,
                "an edge at {degrees} degrees strays {stray} texels"
            );
        }
    }
}

#[cfg(feature = "particles")]
#[test]
fn mesh_particle_casts_sun_shadow() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    let (vertices, indices) = mesh::cuboid(Vec3::new(3.0, 0.1, 3.0));
    let floor = GpuMesh::new(
        &gfx,
        Geometry::new(&gfx, &vertices, &indices),
        None,
        [0.6, 0.6, 0.6, 1.0],
        [1.0; 2],
        false,
        0,
    );
    floor.write_model(&gfx, Mat4::from_translation(-Vec3::Y * 0.05));
    let (vertices, indices) = mesh::cuboid(Vec3::new(0.06, 0.24, 0.06));
    let post = std::rc::Rc::new(Geometry::new(&gfx, &vertices, &indices));
    let mut particles = ParticleBatcher::new((*post).clone());
    particles.insert_mesh(7, std::rc::Rc::clone(&post));
    particles.begin();
    particles.push_mesh(
        0,
        7,
        true,
        crate::render::StaticInstance::mesh_particle(
            Mat4::from_translation(Vec3::Y * 0.12),
            [0.6, 0.6, 0.6, 1.0],
        ),
    );
    particles.upload(&gfx);

    let eye = Vec3::new(0.0, 0.56, 0.44);
    let sun = SUN.normalize();
    let fov = 1.0;
    let view = perspective_reverse_z(fov, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let mut camera = camera_at(view);
    let cascades = gfx.sun_cascades(eye, -eye.normalize(), fov, sun);
    camera.cascade_view_proj = cascades.map(|(matrix, _)| matrix.to_cols_array_2d());
    camera.cascade_blend = cascades.map(|(_, fit)| fit);
    camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
    camera.sun_dir = sun.extend(1.0).to_array();
    camera.ambient = [0.1, 0.1, 0.1, 1.0];
    camera.key_color = [0.7, 0.7, 0.7, 1.0];
    camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
    camera.local_meta = [0.0, gfx.shadow_distance(), 0.0, 2.0];
    write_frame(&gfx, &camera);
    let pixels = gfx
        .render(
            [&floor].into_iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            eye,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap();
    let sample = |x: f32, z: f32| {
        let ndc = view.project_point3(Vec3::new(x, 0.0, z));
        let col = ((1.0 + ndc.x) * 240.0) as usize;
        let row = ((1.0 - ndc.y) * 160.0) as usize;
        pixels[(row * 480 + col) * 4]
    };
    let lit = sample(0.2, 0.2);
    let shaded = sample(-0.6 * 0.15, -0.8 * 0.15);
    assert!(
        shaded < lit / 2,
        "under the particle {shaded}, open floor {lit}"
    );
}

#[test]
fn spot_shadow_hardens_near_contact() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let position = Vec3::new(1.2, 2.0, 1.6);
    let light = effects::LocalLight {
        kind: effects::LightKind::Spot {
            direction: -position.normalize(),
            angle: 32.0,
        },
        position,
        color: Vec3::ONE,
        brightness: 1.0,
        range: 6.0,
        shadows: true,
        source_radius: 0.025,
        ..Default::default()
    };
    let small = post_shadow(&mut gfx, Some(light), Vec3::Y, SUN);
    let large = post_shadow(
        &mut gfx,
        Some(effects::LocalLight {
            source_radius: 0.4,
            ..light
        }),
        Vec3::Y,
        SUN,
    );
    let lit = small(0.2, 0.2);
    assert!(small(-0.015, -0.02) < lit / 3);
    assert!(large(-0.015, -0.02) < lit / 3);
    assert!(small(-0.03, -0.04) < lit / 3);
    assert!(large(-0.03, -0.04) < lit / 3);
    assert!(small(-0.12, -0.16) < lit / 3);
    assert!(large(-0.12, -0.16) > lit / 2);
    assert!(small(-0.096, -0.178) > lit.saturating_sub(20));
}

#[test]
fn strip_light_casts_shadow_from_each_end() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let (long, short) = (0.5, 0.01);
    for (axis_u, axis_v, along) in [
        (Vec3::X * long, Vec3::Z * short, Vec3::X),
        (Vec3::X * short, Vec3::Z * long, Vec3::Z),
    ] {
        let light = effects::LocalLight {
            kind: effects::LightKind::Area {
                direction: -Vec3::Y,
                axis_u,
                axis_v,
                two_sided: false,
            },
            position: Vec3::Y,
            color: Vec3::ONE,
            brightness: 1.0,
            range: 4.0,
            shadows: true,
            source_radius: 0.0,
            ..Default::default()
        };
        assert_eq!(effects::projected_shadow_views(light).len(), 2);
        let sample = post_shadow(&mut gfx, Some(light), Vec3::Y, SUN);
        let lit = sample(0.3, 0.3);
        let half = sample(along.x * 0.1, along.z * 0.1);
        let beside = sample(along.z * 0.1, along.x * 0.1);
        assert!(
            half > lit / 3 && half < lit - lit / 8,
            "{along}: {half} of {lit}"
        );
        assert!(
            beside > lit.saturating_sub(20),
            "{along}: {beside} of {lit}"
        );
    }
}

#[test]
fn point_shadow_keeps_thin_blockers() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let light = effects::LocalLight {
        position: Vec3::new(0.6, 1.0, 0.8),
        color: Vec3::ONE,
        brightness: 1.0,
        range: 4.0,
        shadows: true,
        source_radius: 0.04,
        ..Default::default()
    };
    let sample = post_shadow(&mut gfx, Some(light), Vec3::Y, SUN);
    let lit = sample(0.2, 0.2);
    let brightest = (22..180)
        .map(|mm| {
            let t = mm as f32 * 0.001;
            sample(-0.6 * t, -0.8 * t)
        })
        .max()
        .unwrap();
    assert!(brightest < lit / 3, "core {brightest}, lit {lit}");
    for side in [-0.03, 0.03] {
        assert!(sample(-0.066 + 0.8 * side, -0.088 - 0.6 * side) > lit.saturating_sub(20));
    }
}

#[test]
fn smooth_normals_do_not_shadow_flat_receivers() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let sample = post_shadow(&mut gfx, None, SUN.normalize(), SUN);
    let darkest = (0..100)
        .map(|i| sample(0.15, i as f32 * 0.002 - 0.1))
        .min()
        .unwrap();
    assert!(darkest > 220, "lit floor {darkest}");
}

const LOW_SUN: Vec3 = Vec3::new(2.0, 1.0, 0.2);

fn valley_light(gfx: &mut Gfx, lamp: Option<effects::LocalLight>, fold_normal: Vec3) -> (u8, u8) {
    let slope = 10.0_f32.to_radians().tan();
    let mut vertices = Vec::new();
    for x in [-0.5_f32, 0.0, 0.5] {
        for z in [0.5, -0.5] {
            let side = Vec3::new(-x.signum() * slope, 1.0, 0.0).normalize();
            vertices.push(mesh::Vertex {
                position: [x, slope * x.abs(), z],
                normal: if x == 0.0 { fold_normal } else { side }.to_array(),
                ..mesh::cuboid(Vec3::ONE).0[0]
            });
        }
    }
    let indices = [0, 2, 1, 1, 2, 3, 2, 4, 3, 3, 4, 5];
    let valley = Geometry::new(gfx, &vertices, &indices);
    let valley = GpuMesh::new(gfx, valley, None, [0.6, 0.6, 0.6, 1.0], [1.0; 2], false, 0);
    valley.write_model(gfx, Mat4::IDENTITY);
    let away = Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0));
    let hidden = block(gfx, Vec3::splat(0.02), away, Vec3::Y);
    let eye = Vec3::new(0.0, 0.56, 0.44);
    let view = perspective_reverse_z(0.2, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let pixels = visibility(gfx, [&valley, &hidden], lamp, (eye, view), LOW_SUN);
    let red = || pixels.as_chunks::<4>().0.iter().map(|pixel| pixel[0]);
    (red().min().unwrap(), red().max().unwrap())
}

#[test]
fn shallow_smooth_fold_stays_lit() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let position = LOW_SUN;
    let spot = effects::LocalLight {
        kind: effects::LightKind::Spot {
            direction: -position.normalize(),
            angle: 32.0,
        },
        position,
        color: Vec3::ONE,
        brightness: 1.0,
        range: 6.0,
        shadows: true,
        ..Default::default()
    };
    let point = effects::LocalLight {
        kind: effects::LightKind::Point,
        ..spot
    };
    for lamp in [None, Some(spot), Some(point)] {
        for degrees in [0.0_f32, 8.0, -8.0] {
            let angle = degrees.to_radians();
            let normal = Vec3::new(angle.sin(), angle.cos(), 0.0);
            let (darkest, lit) = valley_light(&mut gfx, lamp, normal);
            assert!(
                darkest > 220,
                "fold {darkest}, lit {lit}, normal at {degrees}, {:?}",
                lamp.map(|lamp| lamp.kind)
            );
        }
    }
}

#[test]
fn grazing_light_crosses_smooth_corrugations() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let sun = Vec3::new(1.0, 0.31, 0.275);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for row in 0..5 {
        for col in 0..7 {
            let x = (col as f32 - 3.0) * 0.075;
            let y = (row as f32 - 2.0) * 0.075;
            let z = if col % 2 == 0 { 0.0085 } else { -0.0085 }
                + if row % 2 == 0 { 0.0015 } else { -0.0015 };
            vertices.push(mesh::Vertex {
                position: [x, y, z],
                normal: Vec3::Z.to_array(),
                ..mesh::Vertex::PLAIN
            });
            if row < 4 && col < 6 {
                let a = row * 7 + col;
                indices.extend_from_slice(&[a, a + 1, a + 8, a, a + 8, a + 7]);
            }
        }
    }
    let sheet = Geometry::new(&gfx, &vertices, &indices);
    let sheet = GpuMesh::new(&gfx, sheet, None, [1.0; 4], [1.0; 2], false, 0);
    sheet.write_model(&gfx, Mat4::IDENTITY);
    let eye = Vec3::Z * 0.5;
    let view = perspective_reverse_z(0.47, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let spot = effects::LocalLight {
        kind: effects::LightKind::Spot {
            direction: -sun.normalize(),
            angle: 20.0,
        },
        position: sun * 3.5,
        color: Vec3::ONE,
        brightness: 1.0,
        range: 6.0,
        shadows: true,
        ..Default::default()
    };
    let size = Vec3::new(0.015, 0.1, 0.024);
    let away = Mat4::from_translation(-Vec3::Z);
    let post = block(&gfx, size, away, Vec3::Y);
    for lamp in [Some(spot), None] {
        post.write_model(&gfx, away);
        let pixels = visibility(&mut gfx, [&sheet, &post], lamp, (eye, view), sun);
        let darkest = pixels.iter().step_by(4).min().copied().unwrap();

        post.write_model(&gfx, Mat4::from_translation(Vec3::new(0.1, 0.031, 0.022)));
        let pixels = visibility(&mut gfx, [&sheet, &post], lamp, (eye, view), sun);
        let centre = pixels[(160 * 480 + 240) * 4];
        let kind = lamp.map(|light| light.kind);
        assert!(darkest > 220, "open sheet {darkest}, {kind:?}");
        assert!(centre < 40, "behind post {centre}, {kind:?}");
    }
}

const SIDE_SUN: Vec3 = Vec3::new(1.0, 0.2, 0.1);

fn ball_light(
    gfx: &mut Gfx,
    lamp: Option<effects::LocalLight>,
    other: &GpuMesh,
) -> Vec<(Vec3, f32, u8)> {
    ball_drawn(gfx, lamp, other, false)
}

fn ball_drawn(
    gfx: &mut Gfx,
    lamp: Option<effects::LocalLight>,
    other: &GpuMesh,
    lamp_only: bool,
) -> Vec<(Vec3, f32, u8)> {
    const RADIUS: f32 = 0.5;
    let (vertices, indices) = mesh::sphere(12, 8);
    let ball = Geometry::new(gfx, &vertices, &indices);
    let ball = GpuMesh::new(gfx, ball, None, [0.6, 0.6, 0.6, 1.0], [1.0; 2], false, 0);
    ball.write_model(gfx, Mat4::IDENTITY);
    let eye = Vec3::Z * 2.0;
    let view = perspective_reverse_z(0.5, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let pixels = drawn(gfx, [&ball, other], lamp, (eye, view), SIDE_SUN, lamp_only);
    let back = view.inverse();
    let mut seen = Vec::new();
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let (col, row) = (index % 480, index / 480);
        let x = (col as f32 + 0.5) / 240.0 - 1.0;
        let y = 1.0 - (row as f32 + 0.5) / 160.0;
        let ray = (back.project_point3(Vec3::new(x, y, 0.5)) - eye).normalize();
        let along = ray.dot(eye);
        let inside = along * along - eye.length_squared() + RADIUS * RADIUS;
        if inside <= 0.0 {
            continue;
        }
        let at = eye + ray * (-along - inside.sqrt());
        let to_light = lamp.map_or(SIDE_SUN, |lamp| lamp.position - at);
        seen.push((at, at.dot(to_light.normalize()) / RADIUS, pixel[0]));
    }
    seen
}

fn side_lamps() -> [Option<effects::LocalLight>; 3] {
    let position = SIDE_SUN * 2.0;
    let spot = effects::LocalLight {
        kind: effects::LightKind::Spot {
            direction: -position.normalize(),
            angle: 40.0,
        },
        position,
        color: Vec3::ONE,
        brightness: 1.0,
        range: 6.0,
        shadows: true,
        ..Default::default()
    };
    let point = effects::LocalLight {
        kind: effects::LightKind::Point,
        ..spot
    };
    [None, Some(spot), Some(point)]
}

#[test]
fn coarse_smooth_ball_is_lit_up_to_terminator() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let away = Mat4::from_translation(Vec3::Y * -3.0);
    let hidden = block(&gfx, Vec3::splat(0.02), away, Vec3::Y);
    for lamp in side_lamps() {
        let (darkest, at, cosine) = ball_light(&mut gfx, lamp, &hidden)
            .into_iter()
            .filter(|(at, cosine, _)| *cosine > 0.08 && at.z > 0.35)
            .map(|(at, cosine, light)| (light, at, cosine))
            .min_by_key(|(light, ..)| *light)
            .unwrap();
        assert!(
            darkest > 200,
            "{darkest} at {at}, cosine {cosine}, {:?}",
            lamp.map(|lamp| lamp.kind)
        );
    }
}

#[test]
fn lamp_light_ends_at_smooth_terminator() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let away = Mat4::from_translation(Vec3::Y * -3.0);
    let hidden = block(&gfx, Vec3::splat(0.02), away, Vec3::Y);
    for lamp in side_lamps().into_iter().flatten() {
        let lamp = effects::LocalLight {
            brightness: 4.0,
            ..lamp
        };
        let ball = ball_drawn(&mut gfx, Some(lamp), &hidden, true);
        let light = |low: f32, high: f32| {
            ball.iter()
                .filter(move |(at, cosine, _)| at.z > 0.35 && (low..high).contains(cosine))
                .map(|(.., light)| *light)
        };
        let past = light(-0.26, -0.05).max().unwrap();
        let before = light(0.2, 0.3).min().unwrap();
        assert!(
            past < 10 && before > 60,
            "{past} past the terminator, {before} before it, {:?}",
            lamp.kind
        );
    }
}

#[test]
fn low_blocker_shades_coarse_ball_at_terminator() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let post = Mat4::from_translation(Vec3::new(0.15, 0.0, 0.5));
    let post = block(&gfx, Vec3::new(0.02, 0.2, 0.1), post, Vec3::Y);
    for (lamp, reach) in side_lamps().into_iter().zip([0.11, 0.11, 0.09]) {
        let brightest = ball_light(&mut gfx, lamp, &post)
            .into_iter()
            .filter(|(at, ..)| (-0.03..reach).contains(&at.x) && at.y.abs() < 0.04 && at.z > 0.0)
            .map(|(.., light)| light)
            .max()
            .unwrap();
        assert!(
            brightest < 40,
            "{brightest} behind the post, {:?}",
            lamp.map(|lamp| lamp.kind)
        );
    }
}

#[test]
fn low_bar_shades_narrow_smooth_tube() {
    const RADIUS: f32 = 0.025;
    const SIDES: u32 = 24;
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for side in 0..=SIDES {
        let (z, y) = (side as f32 * std::f32::consts::TAU / SIDES as f32).sin_cos();
        for x in [-0.15, 0.15] {
            vertices.push(mesh::Vertex {
                position: [x, y * RADIUS, z * RADIUS],
                normal: [0.0, y, z],
                ..mesh::Vertex::PLAIN
            });
        }
        if side < SIDES {
            let a = side * 2;
            indices.extend_from_slice(&[a, a + 2, a + 1, a + 1, a + 2, a + 3]);
        }
    }
    let tube = Geometry::new(&gfx, &vertices, &indices);
    let tube = GpuMesh::new(&gfx, tube, None, [0.6; 4], [1.0; 2], false, 0);
    tube.write_model(&gfx, Mat4::IDENTITY);
    let sun = Vec3::new(0.1, 1.0, 0.6);
    let eye = Vec3::new(0.0, 0.1, -0.4);
    let view = perspective_reverse_z(0.2, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let size = Vec3::new(0.3, 0.006, 0.036);
    let bar = block(&gfx, size, Mat4::from_translation(Vec3::Y * -3.0), Vec3::Y);
    let light = |gfx: &mut Gfx, bar: &GpuMesh| {
        let pixels = visibility(gfx, [&tube, bar], None, (eye, view), sun);
        let mut seen = Vec::new();
        for degrees in 20..=40 {
            let (z, y) = (degrees as f32).to_radians().sin_cos();
            for step in -20..=20 {
                let at = Vec3::new(step as f32 * 0.002, y * RADIUS, -z * RADIUS);
                let ndc = view.project_point3(at);
                let col = ((1.0 + ndc.x) * 240.0) as usize;
                let row = ((1.0 - ndc.y) * 160.0) as usize;
                seen.push(pixels[(row * 480 + col) * 4]);
            }
        }
        seen
    };
    let darkest = light(&mut gfx, &bar).into_iter().min().unwrap();
    let above = RADIUS + 0.004 + size.y / 2.0;
    bar.write_model(&gfx, Mat4::from_translation(Vec3::Y * above));
    let brightest = light(&mut gfx, &bar).into_iter().max().unwrap();
    assert!(
        darkest > 220 && brightest < 40,
        "{darkest} in the open, {brightest} under the bar"
    );
}

#[test]
fn low_wall_casts_contact_shadow() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let floor = Mat4::from_translation(Vec3::Y * -0.05);
    let floor = block(&gfx, Vec3::new(3.0, 0.1, 3.0), floor, Vec3::Y);
    let wall = Mat4::from_translation(Vec3::new(0.01, 0.02, 0.0));
    let wall = block(&gfx, Vec3::new(0.02, 0.04, 0.6), wall, Vec3::Y);
    let eye = Vec3::new(0.0, 0.7, 0.05);
    let view = perspective_reverse_z(0.5, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    for lamp in side_lamps() {
        let pixels = visibility(&mut gfx, [&floor, &wall], lamp, (eye, view), SIDE_SUN);
        let light = |x: f32| {
            let ndc = view.project_point3(Vec3::new(x, 0.0, 0.0));
            let col = ((1.0 + ndc.x) * 240.0) as usize;
            let row = ((1.0 - ndc.y) * 160.0) as usize;
            pixels[(row * 480 + col) * 4]
        };
        let shaded = (1..12).map(|i| light(i as f32 * -0.01)).max().unwrap();
        let lit = (1..12)
            .map(|i| light(0.03 + i as f32 * 0.01))
            .min()
            .unwrap();
        assert!(
            shaded < 40 && lit > 200,
            "{shaded} behind the wall, {lit} before it, {:?}",
            lamp.map(|lamp| lamp.kind)
        );
    }
}

#[test]
fn reposed_mesh_moves_lamp_shadow() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    if !GpuSkinning::supported(&gfx.device) {
        eprintln!("skipping: no compute shaders");
        return;
    }
    gfx.set_screen_space(false);
    let post = GeometryComponent::from_shape(Shape::Block, Vec3::new(0.06, 0.2, 0.06));
    let baked = post.baked();
    let mut deformation = MeshDeformation {
        bones: vec![SkinBone {
            name: "Only".into(),
            rest_position: Vec3::ZERO,
            rest_rotation: Quat::IDENTITY,
        }],
        ..Default::default()
    };
    for slot in 0..post.mesh().positions.len() {
        deformation.set_vertex_weights(slot, &[(0, 1.0)]);
    }
    let binding = SkinBinding::new(&deformation, baked);
    let skinning = GpuSkinning::new(&gfx.device);
    let source = skinning.source(&gfx, &baked.vertices, &binding);
    let floor = block(
        &gfx,
        Vec3::new(3.0, 0.1, 3.0),
        Mat4::from_translation(Vec3::Y * -0.05),
        Vec3::Y,
    );
    let eye = Vec3::new(0.0, 0.56, 0.44);
    let view = perspective_reverse_z(1.0, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let overhead = effects::LocalLight {
        kind: effects::LightKind::Spot {
            direction: -Vec3::Y,
            angle: 60.0,
        },
        position: Vec3::Y * 2.0,
        color: Vec3::ONE,
        brightness: 1.0,
        range: 4.0,
        shadows: true,
        ..Default::default()
    };
    let point = effects::LocalLight {
        kind: effects::LightKind::Point,
        ..overhead
    };
    for lamp in [overhead, point] {
        let mesh = skinning.mesh(
            &gfx,
            &source,
            baked.vertices.len(),
            &baked.indices,
            1,
            baked.key,
            binding.key,
        );
        mesh.geometry.set_local_sphere((Vec3::ZERO, 0.5));
        let geometry = mesh.geometry.clone();
        let post = GpuMesh::new(&gfx, geometry, None, [0.6; 4], [1.0; 2], false, 0);
        post.write_model(&gfx, Mat4::IDENTITY);
        for x in [-0.2_f32, 0.2] {
            let above = Vec3::new(x, 0.3, 0.0);
            let skin = deformation.skin_matrices(|_| Some((above, Quat::IDENTITY)));
            skinning.write_pose(&gfx, &mesh, &skin, Vec3::ONE);
            skinning.queue(&gfx, std::iter::once((1, &mesh)));
            let pixels = visibility(&mut gfx, [&floor, &post], Some(lamp), (eye, view), SUN);
            let light = |x: f32| {
                let ndc = view.project_point3(Vec3::new(x, 0.0, 0.0));
                let col = ((1.0 + ndc.x) * 240.0) as usize;
                let row = ((1.0 - ndc.y) * 160.0) as usize;
                pixels[(row * 480 + col) * 4]
            };
            let (under, clear) = (light(1.2 * x), light(-1.2 * x));
            assert!(
                under < 40 && clear > 200,
                "posed at {x}: {under} under it, {clear} across, {:?}",
                lamp.kind
            );
        }
    }
}

/// Bent normals must not let a low blocker's light through where the map's
/// texels are nearly as large as it is.
#[test]
fn bent_receiver_keeps_low_shadow() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let eye = Vec3::Y * 12.0;
    let view = perspective_reverse_z(0.05, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, -Vec3::Z);
    let mut darkest = |normal: Vec3| {
        let floor = Mat4::from_translation(-Vec3::Y * 0.05);
        let floor = block(&gfx, Vec3::new(3.0, 0.1, 3.0), floor, normal);
        let slab = Mat4::from_translation(Vec3::Y * 0.025);
        let slab = block(&gfx, Vec3::new(0.2, 0.05, 0.4), slab, Vec3::Y);
        let pixels = visibility(&mut gfx, [&floor, &slab], None, (eye, view), LOW_SUN);
        (100..200)
            .map(|mm| {
                let ndc = view.project_point3(Vec3::new(-0.001 * mm as f32, 0.0, 0.0));
                pixels[(160 * 480 + ((1.0 + ndc.x) * 240.0) as usize) * 4]
            })
            .min()
            .unwrap()
    };
    let flat = darkest(Vec3::Y);
    assert!(flat < 80, "flat {flat}");
    for tilt in [-0.25, 0.25] {
        let bent = darkest(Vec3::new(tilt, 1.0, 0.0).normalize());
        assert!(bent < flat + 20, "tilt {tilt}: bent {bent}, flat {flat}");
    }
}

#[test]
fn grazing_point_light_leaves_floor_lit() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let light = effects::LocalLight {
        position: Vec3::new(0.15, 0.1, 0.35),
        color: Vec3::ONE,
        brightness: 1.0,
        range: 2.0,
        shadows: true,
        ..Default::default()
    };
    let sample = post_shadow(&mut gfx, Some(light), Vec3::Y, SUN);
    let darkest = (0..160)
        .map(|i| sample(0.15, 0.1 - i as f32 * 0.002))
        .min()
        .unwrap();
    assert!(darkest > 220, "grazing light {darkest}");
}

#[test]
fn grazing_sun_leaves_floor_lit() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    gfx.set_screen_space(false);
    let sample = post_shadow(&mut gfx, None, Vec3::Y, Vec3::new(0.6, 0.024, 0.8));
    let darkest = (0..100)
        .map(|i| sample(0.15, i as f32 * 0.002 - 0.1))
        .min()
        .unwrap();
    assert!(darkest > 220, "grazing sun {darkest}");
}

#[test]
fn lod_crossfade_keeps_sunlit_surfaces_lit() {
    let Some(mut gfx) = offscreen(128, 128) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    let (vertices, indices) = mesh::sphere(64, 32);
    let sphere = Geometry::new(&gfx, &vertices, &indices);
    let levels =
        crate::render::MeshLods::build(&gfx, sphere.clone(), &vertices, &indices, false, false);
    assert!(levels.level_count() > 1);
    let particles = ParticleBatcher::new(sphere.clone());
    let mut ball = GpuMesh::new(&gfx, sphere, None, [1.0; 4], [1.0; 2], false, 0);
    ball.lod_echo = Some(levels.level(levels.level_count() - 1).clone());
    ball.set_lod_fade(0.5);
    ball.write_model(&gfx, Mat4::IDENTITY);

    let sun = Vec3::Z;
    let eye = 1.5 * sun;
    let view = perspective_reverse_z(1.0, 1.0, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let mut camera = camera_at(view);
    let cascades = gfx.sun_cascades(eye, -sun, 1.0, sun);
    camera.cascade_view_proj = cascades.map(|(matrix, _)| matrix.to_cols_array_2d());
    camera.cascade_blend = cascades.map(|(_, fit)| fit);
    camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
    camera.sun_dir = sun.extend(1.0).to_array();
    camera.ambient[3] = 1.0;
    camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
    camera.local_meta = [0.0, gfx.shadow_distance(), 0.0, 2.0];
    write_frame(&gfx, &camera);
    let pixels = gfx
        .render(
            [&ball].into_iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            eye,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap();

    let mut darkest = u8::MAX;
    let mut brightest = 0;
    for y in 40..88 {
        for x in 40..88 {
            let visibility = pixels[(y * 128 + x) * 4];
            darkest = darkest.min(visibility);
            brightest = brightest.max(visibility);
        }
    }
    assert!(
        brightest > 150 && darkest > brightest - 12,
        "sun visibility {darkest}..{brightest}"
    );
}

#[cfg(feature = "particles")]
fn particle_shadow(
    gfx: &mut Gfx,
    light: effects::LocalLight,
    particles: &mut ParticleBatcher,
    frames: usize,
    step: &mut dyn FnMut(&mut Gfx, &mut ParticleBatcher, usize),
) -> impl Fn(f32, f32) -> u8 + use<> {
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    let (vertices, indices) = mesh::cuboid(Vec3::new(3.0, 0.1, 3.0));
    let floor = GpuMesh::new(
        gfx,
        Geometry::new(gfx, &vertices, &indices),
        None,
        [0.6, 0.6, 0.6, 1.0],
        [1.0; 2],
        false,
        0,
    );
    floor.write_model(gfx, Mat4::from_translation(-Vec3::Y * 0.05));
    let eye = Vec3::new(0.0, 0.56, 0.44);
    let view = perspective_reverse_z(1.0, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let mut camera = camera_at(view);
    camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
    camera.sun_dir = SUN.normalize().extend(1.0).to_array();
    camera.ambient = [0.1, 0.1, 0.1, 1.0];
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
    let packed = pack_local_lights(&[(light, 0.05)], eye, true);
    gfx.write_local_lights(&packed.uniforms);
    gfx.write_projected_shadow_casters(&packed.projected_shadow_casters);
    gfx.write_point_shadow_casters(&packed.point_shadow_casters);
    camera.local_shadow_matrices = packed.shadow_matrices;
    camera.local_meta = [1.0, gfx.shadow_distance(), 0.0, 9.0];
    let mut pixels = Vec::new();
    for frame in 0..frames {
        write_frame(gfx, &camera);
        step(gfx, particles, frame);
        pixels = gfx
            .render(
                [&floor].into_iter(),
                None,
                &*particles,
                &GuiRenderData::default(),
                eye,
                view,
                effects::PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap();
    }
    move |x: f32, z: f32| {
        let ndc = view.project_point3(Vec3::new(x, 0.0, z));
        let col = ((1.0 + ndc.x) * 240.0) as usize;
        let row = ((1.0 - ndc.y) * 160.0) as usize;
        pixels[(row * 480 + col) * 4]
    }
}

#[cfg(feature = "particles")]
fn shadow_lamp(spot: bool) -> effects::LocalLight {
    let position = Vec3::new(0.6, 1.0, 0.8);
    effects::LocalLight {
        kind: if spot {
            effects::LightKind::Spot {
                direction: -position.normalize(),
                angle: 32.0,
            }
        } else {
            effects::LightKind::Point
        },
        position,
        color: Vec3::ONE,
        brightness: 1.0,
        range: 4.0,
        shadows: true,
        source_radius: 0.02,
        ..Default::default()
    }
}

#[cfg(feature = "particles")]
fn post_particles(gfx: &Gfx) -> ParticleBatcher {
    let (vertices, indices) = mesh::cuboid(Vec3::new(0.06, 0.24, 0.06));
    let post = Geometry::new(gfx, &vertices, &indices);
    let mut particles = ParticleBatcher::new(std::rc::Rc::clone(&post));
    particles.insert_mesh(7, post);
    particles.insert_texture(gfx, 1, &[255; 4], 1);
    particles
}

#[cfg(feature = "particles")]
fn place_post(gfx: &Gfx, particles: &mut ParticleBatcher, at: Vec3, shadow: bool) {
    particles.begin();
    particles.push_mesh(
        1,
        7,
        shadow,
        crate::render::StaticInstance::mesh_particle(
            Mat4::from_translation(at + Vec3::Y * 0.12),
            [0.6, 0.6, 0.6, 1.0],
        ),
    );
    particles.upload(gfx);
}

#[cfg(feature = "particles")]
fn cpu_post(gfx: &Gfx, shadow: bool) -> ParticleBatcher {
    let mut particles = post_particles(gfx);
    place_post(gfx, &mut particles, Vec3::ZERO, shadow);
    particles
}

#[cfg(feature = "particles")]
fn assert_post_shadow(sample: &impl Fn(f32, f32) -> u8, what: &str) {
    let lit = sample(0.2, 0.2);
    let core = sample(-0.6 * 0.08, -0.8 * 0.08);
    assert!(core < lit / 3, "{what}: shadow {core}, lit {lit}");
}

#[cfg(feature = "particles")]
#[test]
fn mesh_particle_casts_spot_and_point_shadows() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    for spot in [true, false] {
        let mut particles = cpu_post(&gfx, true);
        let sample = particle_shadow(
            &mut gfx,
            shadow_lamp(spot),
            &mut particles,
            1,
            &mut |_, _, _| {},
        );
        assert_post_shadow(&sample, if spot { "spot" } else { "point" });
    }
}

#[cfg(feature = "particles")]
#[test]
fn mesh_particle_cast_shadow_off_leaves_floor_lit() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    let mut particles = cpu_post(&gfx, false);
    let sample = particle_shadow(
        &mut gfx,
        shadow_lamp(true),
        &mut particles,
        1,
        &mut |_, _, _| {},
    );
    let lit = sample(0.2, 0.2);
    let behind = sample(-0.6 * 0.08, -0.8 * 0.08);
    assert!(
        behind > lit.saturating_sub(20),
        "behind {behind}, lit {lit}"
    );
}

/// The local shadow keeps its layer while nothing near the light changes:
/// a mesh particle that moves away, still in the light's reach, must not
/// leave its shadow behind.
#[cfg(feature = "particles")]
#[test]
fn moved_mesh_particle_shadow_follows() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    let mut particles = post_particles(&gfx);
    let sample = particle_shadow(
        &mut gfx,
        shadow_lamp(true),
        &mut particles,
        3,
        &mut |gfx, particles, frame| {
            let at = if frame < 2 {
                Vec3::ZERO
            } else {
                Vec3::X * 0.25
            };
            place_post(gfx, particles, at, true);
        },
    );
    let lit = sample(0.2, 0.2);
    let behind = sample(-0.6 * 0.08, -0.8 * 0.08);
    assert!(
        behind > lit.saturating_sub(20),
        "old shadow {behind}, lit {lit}"
    );
    assert_post_shadow(&|x, z| sample(x + 0.25, z), "moved");
}

#[cfg(feature = "particles")]
fn gpu_post(gfx: &mut Gfx, shadow: bool) -> Option<impl FnMut(&mut Gfx) + use<>> {
    use crate::render::particles::gpu_particles::{
        GpuEmitterInput, GpuEmitterKey, GpuEmitterStyle, GpuParticleMesh, GpuParticlePipelines,
        GpuParticles,
    };
    use asterune_runtime::instance::NumberSequenceKeypointComponent;
    if !GpuParticles::supported(&gfx.device) {
        return None;
    }
    gfx.gpu_particles = Some(GpuParticles::new(
        &gfx.device,
        GpuParticlePipelines::new(&gfx.device, &gfx.camera_bgl, &gfx.model_bgl, true),
        gfx.fog_particle_emission(),
        64,
    ));
    let mut emitter = effects::Emitter::new(effects::ParticleKind::Custom, Vec3::ZERO);
    emitter.rate = 0.0;
    emitter.life = glam::Vec2::splat(100.0);
    emitter.speed_range = glam::Vec2::ZERO;
    emitter.rotation = glam::Vec2::ZERO;
    emitter.spin = glam::Vec2::ZERO;
    emitter.size = 1.0;
    emitter.color = Vec3::ONE;
    emitter.local_force = Vec3::ZERO;
    emitter.global_force = Vec3::ZERO;
    let one = NumberSequenceKeypointComponent {
        time: 0.0,
        value: 1.0,
        envelope: 0.0,
    };
    emitter.custom_curves = std::sync::Arc::new(effects::ParticleCurves::from_components(
        &Vec::new(),
        &Vec::new(),
        &vec![
            one.clone(),
            NumberSequenceKeypointComponent { time: 1.0, ..one },
        ],
    ));
    let (vertices, indices) = mesh::cuboid(Vec3::new(0.06, 0.24, 0.06));
    let mut input = GpuEmitterInput {
        key: GpuEmitterKey {
            instance: 3,
            part: 0,
        },
        emitter,
        births: 1,
        frame: Mat4::from_translation(Vec3::Y * 0.12),
        style: GpuEmitterStyle::default(),
        texture: 1,
        clear: false,
        demand: 16,
        surface: None,
        mesh: Some(GpuParticleMesh {
            key: 7,
            index_count: indices.len() as u32,
            radius: 0.13,
            shadow,
        }),
    };
    drop(vertices);
    Some(move |gfx: &mut Gfx| {
        let gpu = gfx.gpu_particles.as_mut().expect("set above");
        gpu.update(
            &gfx.device,
            &gfx.queue,
            std::slice::from_ref(&input),
            &[],
            &[],
            Vec3::ZERO,
            0.0,
        );
        input.births = 0;
    })
}

#[cfg(feature = "particles")]
#[test]
fn gpu_mesh_particle_draws_and_casts_local_shadows() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    let mut particles = post_particles(&gfx);
    let Some(mut step) = gpu_post(&mut gfx, true) else {
        return;
    };
    let mut advance = |gfx: &mut Gfx, _: &mut ParticleBatcher, _| step(gfx);
    let sample = particle_shadow(
        &mut gfx,
        shadow_lamp(false),
        &mut particles,
        2,
        &mut advance,
    );
    assert_eq!(gfx.gpu_error_count(), 0, "the mesh passes validate");
    assert_post_shadow(&sample, "gpu point");
    let Some(mut step) = gpu_post(&mut gfx, false) else {
        return;
    };
    let mut advance = |gfx: &mut Gfx, _: &mut ParticleBatcher, _| step(gfx);
    let sample = particle_shadow(
        &mut gfx,
        shadow_lamp(false),
        &mut particles,
        2,
        &mut advance,
    );
    let lit = sample(0.2, 0.2);
    let behind = sample(-0.6 * 0.08, -0.8 * 0.08);
    assert!(
        behind > lit.saturating_sub(20),
        "CastShadow off: {behind}, lit {lit}"
    );
}

#[cfg(feature = "particles")]
#[test]
fn gpu_mesh_particles_match_cpu_mesh_particles() {
    let Some(mut gfx) = offscreen(480, 320) else {
        return;
    };
    let eye = Vec3::new(0.0, 0.56, 0.44);
    let view = perspective_reverse_z(1.0, 1.5, 0.01, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let render = |gfx: &mut Gfx, particles: &ParticleBatcher| {
        let mut camera = camera_at(view);
        camera.ambient = [0.5, 0.5, 0.5, 1.0];
        camera.key_color = [0.0, 0.0, 0.0, 1.0];
        write_frame(gfx, &camera);
        gfx.render(
            std::iter::empty(),
            None,
            particles,
            &GuiRenderData::default(),
            eye,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    gfx.set_temporal_accumulation(false);
    let posted = cpu_post(&gfx, true);
    let cpu = render(&mut gfx, &posted);
    let particles = post_particles(&gfx);
    let Some(mut step) = gpu_post(&mut gfx, true) else {
        return;
    };
    step(&mut gfx);
    let gpu = render(&mut gfx, &particles);
    let covered = |pixels: &[u8]| {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] > 20)
            .count()
    };
    let (cpu_covered, gpu_covered) = (covered(&cpu), covered(&gpu));
    assert!(
        cpu_covered > 200,
        "the CPU's post shows ({cpu_covered} pixels)"
    );
    assert!(
        gpu_covered.abs_diff(cpu_covered) < cpu_covered / 20,
        "GPU post {gpu_covered} pixels, CPU post {cpu_covered}"
    );
}

#[cfg(feature = "render-terrain")]
#[test]
fn kept_sun_map_leaves_morphed_ground_lit() {
    use asterune_core_types::terrain::shapes::Shape;
    use asterune_core_types::terrain::{TerrainComponent, TerrainMaterial};

    let Some(mut gfx) = offscreen(256, 256) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    let mut terrain = TerrainComponent::default();
    for i in 0..400 {
        let at = |step: f32| (i as f32 * step).fract() - 0.5;
        let ball = Shape::Ball {
            center: Vec3::new(at(0.618_034) * 26.0, at(0.236_068), at(0.754_878) * 26.0),
            radius: 1.2,
        };
        asterune_terrain::edit::fill(&mut terrain.field, &ball, Some(TerrainMaterial::ROCK));
    }
    let sun = Vec3::new(1.0, 0.6, 0.3).normalize();
    let resolution = gfx.shadow_resolution();
    let half = resolution / 32.0;
    let map = glam::camera::rh::proj::directx::orthographic(-half, half, -half, half, 0.1, 160.0)
        * glam::camera::rh::view::look_at_mat4(sun * 80.0, Vec3::ZERO, Vec3::Y);
    let view = crate::render::orthographic_reverse_z(-12.0, 12.0, -12.0, 12.0, 0.1, 100.0)
        * glam::camera::rh::view::look_at_mat4(Vec3::Y * 40.0, Vec3::ZERO, Vec3::Z);
    let mut camera = camera_at(view);
    let mut maps =
        [crate::render::uniforms::far_cascade_off(); crate::render::constants::SHADOW_CASCADES];
    maps[1] = map;
    camera.cascade_view_proj = maps.map(|map| map.to_cols_array_2d());
    camera.sun_dir = sun.extend(1.0).to_array();
    camera.ambient = [0.1, 0.1, 0.1, 1.0];
    camera.key_color = [0.7, 0.7, 0.7, 1.0];
    camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
    camera.local_meta = [0.0, 1000.0, 0.0, 2.0];
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let mut ground = crate::render::TerrainScene::new();
    let mut shot = |eye: Vec3, kept: bool| {
        while ground.sync(&gfx, Some(&terrain), eye) || ground.meshing() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        gfx.sun_shadows.cache.borrow_mut().enabled = kept;
        camera.camera_pos = eye.extend(resolution).to_array();
        write_frame(&gfx, &camera);
        let pixels = gfx
            .render_with_terrain(
                std::iter::empty(),
                None,
                Some(&ground),
                &particles,
                &GuiRenderData::default(),
                eye,
                view,
                effects::PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap();
        (pixels, gfx.sun_shadows.cache.borrow().renders)
    };
    let (eye, on) = (Vec3::X * 42.9, Vec3::X * 41.1);
    for _ in 0..3 {
        shot(eye, true);
    }
    let (_, drawn) = shot(eye, true);
    let (kept, still) = shot(on, true);
    assert_eq!(still, drawn, "the map is kept");
    let (fresh, _) = shot(on, false);
    let darkened = kept
        .iter()
        .zip(&fresh)
        .step_by(4)
        .filter(|(kept, fresh)| fresh.saturating_sub(**kept) > 48)
        .count();
    assert!(darkened < 45, "{darkened} pixels shadow themselves");
    assert!(fresh.iter().step_by(4).any(|v| *v < 64), "no ground casts");
}

#[test]
fn narrow_lens_keeps_near_shadows() {
    let Some(mut gfx) = offscreen(128, 128) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_view_distance(600.0);
    assert!(gfx.draw_distance() <= gfx.shadow_distance() * 1.05);
    let slab = |y: f32| Mat4::from_translation(Vec3::Y * y);
    let floor = block(&gfx, Vec3::new(80.0, 0.1, 80.0), slab(-0.05), Vec3::Y);
    let roof = block(&gfx, Vec3::new(120.0, 0.1, 120.0), slab(4.0), Vec3::Y);
    let particles = ParticleBatcher::new(floor.geometry.clone());
    let sun = Vec3::new(0.05, 1.0, 0.02).normalize();
    let (eye, fov) = (Vec3::Y * 0.5, 0.35);
    for yaw in [0.0_f32, std::f32::consts::FRAC_PI_4] {
        let forward = Vec3::new(yaw.sin(), -0.27, yaw.cos()).normalize();
        let view = perspective_reverse_z(fov, 1.0, 0.01, 1000.0)
            * glam::camera::rh::view::look_to_mat4(eye, forward, Vec3::Y);
        let mut camera = camera_at(view);
        let cascades = gfx.sun_cascades(eye, forward, fov, sun);
        camera.cascade_view_proj = cascades.map(|(matrix, _)| matrix.to_cols_array_2d());
        camera.cascade_blend = cascades.map(|(_, fit)| fit);
        camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
        camera.sun_dir = sun.extend(1.0).to_array();
        camera.ambient = [0.1, 0.1, 0.1, 1.0];
        camera.key_color = [0.7, 0.7, 0.7, 1.0];
        camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
        camera.local_meta = [0.0, gfx.shadow_distance(), 0.0, 2.0];
        write_frame(&gfx, &camera);
        let pixels = gfx
            .render(
                [&floor, &roof].into_iter(),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view,
                effects::PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap();
        let brightest = pixels.iter().step_by(4).max();
        assert!(
            brightest < Some(&12),
            "yaw {yaw}: {brightest:?} under a roof"
        );
    }
}
