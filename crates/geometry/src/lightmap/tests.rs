use glam::{Mat4, Vec2, Vec3};

use super::*;

fn quad(half: f32, y: f32, up: bool) -> Object {
    let normal = if up { Vec3::Y } else { Vec3::NEG_Y };
    let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let vertices = corners
        .iter()
        .map(|[x, z]| Vertex {
            position: Vec3::new(x * half, y, z * half),
            normal,
            uv: Vec2::new((x + 1.0) * 0.5, (z + 1.0) * 0.5),
            uv2: Vec2::new((x + 1.0) * 0.5, (z + 1.0) * 0.5),
            color: [1.0; 4],
        })
        .collect();
    let indices = if up {
        vec![0, 2, 1, 0, 3, 2]
    } else {
        vec![0, 1, 2, 0, 2, 3]
    };
    Object {
        vertices,
        indices,
        transform: Mat4::IDENTITY,
        own_uvs: false,
        albedo: Vec3::splat(0.5),
        emissive: Vec3::ZERO,
        scale: 1.0,
    }
}

fn cube(at: Vec3, size: f32) -> Object {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for axis in 0..3 {
        for sign in [-1.0f32, 1.0] {
            let mut normal = Vec3::ZERO;
            normal[axis] = sign;
            let (u, v) = normal.any_orthonormal_pair();
            let base = vertices.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                vertices.push(Vertex {
                    position: (normal + u * a + v * b) * 0.5,
                    normal,
                    uv: Vec2::ZERO,
                    uv2: Vec2::ZERO,
                    color: [1.0; 4],
                });
            }
            if u.cross(v).dot(normal) > 0.0 {
                indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            } else {
                indices.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
            }
        }
    }
    Object {
        vertices,
        indices,
        transform: Mat4::from_scale_rotation_translation(
            Vec3::splat(size),
            glam::Quat::IDENTITY,
            at,
        ),
        own_uvs: false,
        albedo: Vec3::splat(0.5),
        emissive: Vec3::ZERO,
        scale: 1.0,
    }
}

fn settings() -> Settings {
    Settings {
        texels_per_metre: 8.0,
        page_size: 128,
        padding: 2,
        max_charts: 64,
        bounces: 1,
        samples: 1024,
    }
}

fn middle_texel(baked: &Baked, object: usize) -> [f32; 4] {
    let laid = baked.objects[object].as_ref().unwrap();
    let middle =
        laid.uv2.iter().copied().sum::<Vec2>() / laid.uv2.len() as f32 * baked.page_size as f32;
    baked.pages[laid.page as usize]
        [middle.y as usize * baked.page_size as usize + middle.x as usize]
}

fn square_view_factor(a: f32, h: f32) -> f32 {
    let x = a / h;
    let root = (1.0 + x * x).sqrt();
    4.0 * (2.0 * x / root * (x / root).atan()) / (2.0 * std::f32::consts::PI)
}

#[test]
fn cube_unwrap_produces_six_disjoint_charts() {
    let scene = Scene {
        objects: vec![cube(Vec3::ZERO, 2.0)],
        ..Default::default()
    };
    let (objects, pages) = layout(&scene, &settings());
    assert_eq!(pages, 1);
    let laid = objects[0].as_ref().unwrap();
    assert_eq!(laid.vertices.len(), 24);
    assert_eq!(laid.indices.len(), 36);
    let size = 128.0;
    let mut claimed = vec![usize::MAX; 128 * 128];
    for (triangle, corners) in laid.indices.chunks(3).enumerate() {
        let face = triangle / 2;
        let uv: Vec<Vec2> = corners
            .iter()
            .map(|&i| laid.uv2[i as usize] * size)
            .collect();
        let span = uv
            .iter()
            .fold(Vec2::ZERO, |most, at| most.max((*at - uv[0]).abs()));
        assert!((span.max_element() - 16.0).abs() < 0.01, "{span}");
        let low = uv[0].min(uv[1]).min(uv[2]);
        let high = uv[0].max(uv[1]).max(uv[2]);
        for y in low.y as usize..high.y.ceil() as usize {
            for x in low.x as usize..high.x.ceil() as usize {
                let owner = &mut claimed[y * 128 + x];
                assert!(
                    *owner == usize::MAX || *owner == face,
                    "faces {owner} and {face} share texel {x},{y}"
                );
                *owner = face;
            }
        }
    }
}

#[test]
fn unobstructed_floor_receives_only_skylight() {
    let scene = Scene {
        objects: vec![quad(2.0, 0.0, true)],
        sky: Vec3::ONE,
        ..Default::default()
    };
    let baked = bake(&scene, &settings(), &|_| true).unwrap();
    let texel = middle_texel(&baked, 0);
    assert_eq!(texel, [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn floor_emission_lights_ceiling_by_view_factor() {
    let mut floor = quad(2.0, 0.0, true);
    floor.albedo = Vec3::ZERO;
    floor.emissive = Vec3::new(1.0, 0.5, 0.25);
    floor.scale = 0.0;
    let ceiling = quad(1.0, 1.0, false);
    let scene = Scene {
        objects: vec![floor, ceiling],
        sky: Vec3::ONE,
        ..Default::default()
    };
    let baked = bake(&scene, &settings(), &|_| true).unwrap();
    assert_eq!(baked.objects[0], Err(Skipped::Nothing));
    let seen = square_view_factor(2.0, 1.0);
    let texel = middle_texel(&baked, 1);
    assert!((texel[0] - seen).abs() < 0.03, "{texel:?} vs {seen}");
    assert!((texel[1] - seen * 0.5).abs() < 0.02, "{texel:?}");
    assert!((texel[3] - (1.0 - seen)).abs() < 0.03, "{texel:?}");
}

#[test]
fn roof_reduces_sky_view_factor() {
    let floor = quad(3.0, 0.0, true);
    let mut roof = quad(1.0, 1.0, false);
    roof.scale = 0.0;
    let scene = Scene {
        objects: vec![floor, roof],
        ..Default::default()
    };
    let baked = bake(&scene, &settings(), &|_| true).unwrap();
    let open = 1.0 - square_view_factor(1.0, 1.0);
    let texel = middle_texel(&baked, 0);
    assert!((texel[3] - open).abs() < 0.03, "{texel:?} vs {open}");
}

#[test]
fn ceiling_blocks_bounced_sunlight() {
    let floor = quad(2.0, 0.0, true);
    let ceiling = quad(2.2, 1.0, false);
    let sun = |direction: Vec3| Light::Sun {
        direction: direction.normalize(),
        color: Vec3::ONE,
    };
    let overhead = Scene {
        objects: vec![floor.clone(), ceiling.clone()],
        lights: vec![sun(Vec3::Y)],
        ..Default::default()
    };
    let low = Scene {
        objects: vec![floor, ceiling],
        lights: vec![sun(Vec3::new(1.0, 0.3, 0.0))],
        ..Default::default()
    };
    let dark = middle_texel(&bake(&overhead, &settings(), &|_| true).unwrap(), 1);
    let lit = middle_texel(&bake(&low, &settings(), &|_| true).unwrap(), 1);
    assert!(dark[0] < 1e-6, "{dark:?}");
    assert!(lit[0] > 0.01, "{lit:?}");
    assert_eq!(lit[0], lit[1], "white light stays white");
}

#[test]
fn texels_buried_in_block_are_counted_and_filled() {
    let floor = quad(2.0, 0.0, true);
    let mut block = cube(Vec3::ZERO, 1.0);
    block.scale = 0.0;
    let scene = Scene {
        objects: vec![floor, block],
        sky: Vec3::ONE,
        ..Default::default()
    };
    let mut few = settings();
    few.samples = 64;
    let baked = bake(&scene, &few, &|_| true).unwrap();
    assert!(
        (40..=100).contains(&baked.hidden_texels),
        "{}",
        baked.hidden_texels
    );
    let middle = middle_texel(&baked, 0);
    assert!(middle.iter().all(|value| value.is_finite()));
}

#[test]
fn own_lightmap_uvs_keep_layout_at_density() {
    let mut floor = quad(1.0, 0.0, true);
    floor.own_uvs = true;
    let scene = Scene {
        objects: vec![floor],
        ..Default::default()
    };
    let (objects, _) = layout(&scene, &settings());
    let laid = objects[0].as_ref().unwrap();
    assert_eq!(laid.vertices.len(), 4);
    for (vertex, uv2) in laid.vertices.iter().zip(&laid.uv2) {
        let expected = vertex.uv2 * 16.0;
        let at = *uv2 * 128.0 - (laid.uv2.iter().copied().fold(Vec2::INFINITY, Vec2::min) * 128.0);
        assert!(
            (at - expected).abs().max_element() < 0.01,
            "{at} vs {expected}"
        );
    }
}

#[test]
fn page_overflow_preserves_whole_objects() {
    let objects: Vec<Object> = (0..6)
        .map(|i| cube(Vec3::new(i as f32 * 3.0, 0.0, 0.0), 2.0))
        .collect();
    let scene = Scene {
        objects,
        ..Default::default()
    };
    let mut small = settings();
    small.page_size = 64;
    let (objects, pages) = layout(&scene, &small);
    assert!(pages >= 2, "{pages}");
    for laid in &objects {
        let laid = laid.as_ref().unwrap();
        assert!(
            laid.uv2
                .iter()
                .all(|uv| uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all())
        );
    }
}

#[test]
fn chart_overflow_skips_object_lightmap() {
    let mut few = settings();
    few.max_charts = 5;
    let scene = Scene {
        objects: vec![cube(Vec3::ZERO, 1.0)],
        ..Default::default()
    };
    let (objects, _) = layout(&scene, &few);
    assert_eq!(objects[0], Err(Skipped::TooManyCharts(6)));
}

#[test]
fn cancelled_bake_returns_error() {
    let scene = Scene {
        objects: vec![quad(2.0, 0.0, true)],
        ..Default::default()
    };
    assert_eq!(
        bake(&scene, &settings(), &|_| false).unwrap_err(),
        "stopped"
    );
}

fn direct_at(scene: &Scene, point: Vec3, normal: Vec3) -> Vec3 {
    let (objects, _) = lay_out(scene, &settings());
    World::build(scene, &objects, 128).direct(point, normal)
}

fn lamp(position: Vec3, facing: Vec3, shape: LampShape) -> Lamp {
    Lamp {
        position,
        color: Vec3::ONE,
        range: 60.0,
        facing,
        reference: Vec3::X,
        shape,
        cookie: None,
        profile: None,
    }
}

fn lit_by(lamp: Lamp) -> Scene {
    Scene {
        lights: vec![Light::Lamp(lamp)],
        ..Default::default()
    }
}

#[test]
fn area_light_view_factor_matches_projected_solid_angle() {
    let corners = [
        Vec3::new(1.0, 1.0, -1.0),
        Vec3::new(-1.0, 1.0, -1.0),
        Vec3::new(-1.0, 1.0, 1.0),
        Vec3::new(1.0, 1.0, 1.0),
    ];
    let expected = 2.0 * std::f32::consts::PI * square_view_factor(1.0, 1.0);
    let got = projected_solid_angle(Vec3::ZERO, Vec3::Y, &corners);
    assert!((got - expected).abs() < 1e-3, "{got} vs {expected}");
    assert_eq!(
        projected_solid_angle(Vec3::ZERO, Vec3::NEG_Y, &corners),
        0.0,
        "behind the surface"
    );
}

#[test]
fn distant_area_light_approximates_point_light() {
    let small = |two_sided: bool, facing: Vec3| {
        lit_by(lamp(
            Vec3::new(0.0, 3.0, 0.0),
            facing,
            LampShape::Area {
                u: Vec3::X * 0.05,
                v: Vec3::Z * 0.05,
                two_sided,
            },
        ))
    };
    let window = (1.0 - (3.0f32 / 60.0).powi(4)).powi(2);
    let point = 1.96 / 9.0 * window;
    let down = direct_at(&small(false, Vec3::NEG_Y), Vec3::ZERO, Vec3::Y);
    assert!((down.x - point).abs() < point * 0.02, "{down} vs {point}");
    assert_eq!(
        direct_at(&small(false, Vec3::Y), Vec3::ZERO, Vec3::Y),
        Vec3::ZERO,
        "its back is dark"
    );
    let both = direct_at(&small(true, Vec3::Y), Vec3::ZERO, Vec3::Y);
    assert!((both.x - point).abs() < point * 0.02, "two-sided: {both}");
}

#[test]
fn area_light_occlusion_scales_with_coverage() {
    let panel = lamp(
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::NEG_Y,
        LampShape::Area {
            u: Vec3::X * 2.0,
            v: Vec3::Z * 2.0,
            two_sided: false,
        },
    );
    let open = direct_at(&lit_by(panel.clone()), Vec3::ZERO, Vec3::Y);
    let mut plate = quad(1.0, 1.0, false);
    for vertex in &mut plate.vertices {
        vertex.position.x -= 1.0;
    }
    let shaded = Scene {
        objects: vec![plate],
        ..lit_by(panel)
    };
    let partly = direct_at(&shaded, Vec3::new(0.0, 0.01, 0.0), Vec3::Y);
    assert!(
        partly.x > open.x * 0.2 && partly.x < open.x * 0.9,
        "{partly} of {open}"
    );
}

#[test]
fn spotlight_cookie_tints_cone() {
    let mut spot = lamp(
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::NEG_Y,
        LampShape::Spot { cos_outer: 0.5 },
    );
    spot.cookie = Some(std::sync::Arc::new(Picture {
        width: 8,
        height: 1,
        texels: [[Vec3::X; 4], [Vec3::Y; 4]].concat(),
    }));
    let toward = |x: f32| direct_at(&lit_by(spot.clone()), Vec3::new(x, 0.0, 0.0), Vec3::Y);
    let (left, right) = (toward(-0.5), toward(0.5));
    assert!(
        left.x > left.y * 4.0,
        "red on the reference's far side: {left}"
    );
    assert!(right.y > right.x * 4.0, "green on its near side: {right}");
}

#[test]
fn lamp_profile_attenuates_by_angle() {
    let mut point = lamp(Vec3::new(0.0, 2.0, 0.0), Vec3::NEG_Y, LampShape::Point);
    let plain = direct_at(&lit_by(point.clone()), Vec3::ZERO, Vec3::Y);
    point.profile = Some(std::sync::Arc::new(Picture {
        width: 1,
        height: 2,
        texels: vec![Vec3::ONE, Vec3::ZERO],
    }));
    let under = direct_at(&lit_by(point.clone()), Vec3::ZERO, Vec3::Y);
    let over = direct_at(&lit_by(point), Vec3::new(0.0, 4.0, 0.0), Vec3::NEG_Y);
    assert!(under.x > plain.x * 0.7, "{under} of {plain}");
    assert!(over.x < plain.x * 0.3, "behind it: {over}");
}

#[test]
fn sky_texture_contributes_directional_bounce() {
    let ceiling_light = |horizon: Vec3, overhead: Vec3| {
        let sky = SkyMap::from_fn(64, move |d| {
            if d.y.abs() < 0.35 {
                horizon
            } else if d.y > 0.0 {
                overhead
            } else {
                Vec3::ZERO
            }
        });
        let scene = Scene {
            objects: vec![quad(2.0, 0.0, true), quad(2.2, 1.0, false)],
            sky_map: Some(std::sync::Arc::new(sky)),
            ..Default::default()
        };
        let mut two = settings();
        two.bounces = 2;
        two.samples = 256;
        middle_texel(&bake(&scene, &two, &|_| true).unwrap(), 1)
    };
    let red_low = ceiling_light(Vec3::X, Vec3::Z);
    let red_high = ceiling_light(Vec3::Z, Vec3::X);
    assert!(
        red_low[0] > red_high[0] * 1.5,
        "{red_low:?} vs {red_high:?}"
    );
    assert!(
        red_low[2] * 1.5 < red_high[2],
        "{red_low:?} vs {red_high:?}"
    );
}
