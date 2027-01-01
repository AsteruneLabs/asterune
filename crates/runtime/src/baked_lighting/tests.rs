use crate::World;
use glam::{Quat, Vec2, Vec3};

use super::*;

fn uniform_grid(resolution: [u32; 3], light: [f32; 4], distance: f32) -> ProbeGridBake {
    let mut grid = ProbeGridBake::empty(resolution, [8.0; 3]);
    grid.irradiance.fill(light.map(f16_bits));
    grid.visibility
        .fill([f16_bits(distance), f16_bits(distance * distance)]);
    grid
}

#[test]
fn probe_grid_round_trips_through_file() {
    let mut grid = uniform_grid([2, 3, 4], [0.25, 0.5, 1.0, 0.75], 6.0);
    grid.inputs = 0xdead_beef;
    grid.quality = BakeQuality::Preview;
    grid.bounces = 3;
    grid.probes[5] = [0.5, -0.25, 1.0, 0.0];
    let bytes = encode_grid(&grid);
    assert_eq!(peek(&bytes).unwrap(), (BakeKind::ProbeGrid, 0xdead_beef));
    let decoded = decode(&bytes).unwrap();
    assert_eq!(decoded.as_grid(), Some(&grid));
    assert!(
        decode(&bytes[..bytes.len() - 3]).is_err(),
        "a cut file is refused"
    );
    assert!(matches!(
        decode(b"something else"),
        Err(BakeError::NotABake)
    ));
}

fn lightmaps(objects: Vec<LightmappedObject>) -> LightmapBake {
    let mut page = vec![[0u16; 4]; 16];
    page[5] = [0.25, 0.5, 1.0, 0.75].map(f16_bits);
    LightmapBake {
        inputs: 0x1234,
        quality: BakeQuality::Preview,
        bounces: 2,
        page_size: 4,
        pages: vec![page.clone(), page],
        objects,
    }
}

fn lightmapped(unique_id: u64, page: u32, indices: Vec<u32>) -> LightmappedObject {
    LightmappedObject {
        unique_id,
        source: 77,
        page,
        vertices: (0..3)
            .map(|i| LightmapVertex {
                position: [i as f32, 1.0, 2.0],
                normal: [0.0, 1.0, 0.0],
                uv: [0.5, i as f32],
                uv2: [0.25 * i as f32, 0.75],
                color: [1.0, 0.5, 0.25, 1.0],
            })
            .collect(),
        indices,
    }
}

#[test]
fn lightmaps_round_trip_through_file() {
    let bake = lightmaps(vec![
        lightmapped(3, 0, vec![0, 1, 2]),
        lightmapped(9, 1, vec![2, 1, 0]),
    ]);
    let bytes = encode_lightmaps(&bake);
    assert_eq!(peek(&bytes).unwrap(), (BakeKind::Lightmaps, 0x1234));
    let decoded = decode(&bytes).unwrap();
    assert_eq!(decoded.as_lightmaps(), Some(&bake));
    assert_eq!(decoded.as_lightmaps().unwrap().object(9).unwrap().page, 1);
    assert!(decoded.as_lightmaps().unwrap().object(4).is_none());
    assert!(
        decode(&bytes[..bytes.len() - 3]).is_err(),
        "a cut file is refused"
    );
}

#[test]
fn lightmaps_with_broken_mesh_are_rejected() {
    let past_end = lightmaps(vec![lightmapped(3, 0, vec![0, 1, 3])]);
    assert!(decode(&encode_lightmaps(&past_end)).is_err());
    let no_page = lightmaps(vec![lightmapped(3, 2, vec![0, 1, 2])]);
    assert!(decode(&encode_lightmaps(&no_page)).is_err());
    let unsorted = lightmaps(vec![
        lightmapped(9, 0, vec![0, 1, 2]),
        lightmapped(3, 0, vec![0, 1, 2]),
    ]);
    assert!(decode(&encode_lightmaps(&unsorted)).is_err());
}

#[test]
fn reflection_cube_round_trips_through_file() {
    let mips = |red: f32| -> Vec<Vec<u32>> {
        (0..3)
            .map(|level| {
                let edge = 4_usize >> level;
                (0..edge * edge * 6)
                    .map(|texel| rgb9e5([texel as f32 * 0.1, red, 0.0]))
                    .collect()
            })
            .collect()
    };
    let cube = ReflectionBake {
        inputs: 7,
        quality: BakeQuality::Production,
        size: 4,
        mips: mips(1.0),
        scenarios: vec![ScenarioLayer {
            scenario: "Night".into(),
            data: mips(3.0),
        }],
    };
    let decoded = decode(&encode_reflection(&cube)).unwrap();
    assert_eq!(decoded.as_cube(), Some(&cube));
    let half_on = cube.composed_mips(&ScenarioWeights::new([("Night".to_owned(), 0.5)]));
    assert!((half_on[0][0][1] - 2.0).abs() < 0.02, "{:?}", half_on[0][0]);
    let off = cube.composed_mips(&ScenarioWeights::default());
    assert!((off[0][0][1] - 1.0).abs() < 0.01);
}

#[test]
fn scenario_layers_round_trip_and_contribute_light() {
    let mut grid = uniform_grid([2, 2, 2], [0.25, 0.25, 0.25, 0.5], 6.0);
    let lamp = uniform_grid([2, 2, 2], [1.25, 0.25, 0.25, 0.5], 6.0).irradiance;
    let alarm = uniform_grid([2, 2, 2], [0.25, 0.25, 2.25, 0.5], 6.0).irradiance;
    grid.scenarios = vec![
        ScenarioLayer {
            scenario: "Lamps".into(),
            data: lamp,
        },
        ScenarioLayer {
            scenario: "Alarm".into(),
            data: alarm,
        },
    ];
    let decoded = decode(&encode_grid(&grid)).unwrap();
    assert_eq!(decoded.as_grid(), Some(&grid));
    assert_eq!(decoded.scenario_names(), ["Lamps", "Alarm"]);

    let off = grid.composed_irradiance(&ScenarioWeights::new([("Lamps".to_owned(), 0.0)]));
    assert!(matches!(off, std::borrow::Cow::Borrowed(_)));
    let weights = ScenarioWeights::new([("Lamps".to_owned(), 1.0), ("Alarm".to_owned(), 0.5)]);
    let texel = grid.composed_irradiance(&weights)[0].map(f16_value);
    assert!((texel[0] - 1.25).abs() < 0.01, "{texel:?}");
    assert!((texel[2] - 1.25).abs() < 0.01, "{texel:?}");
    assert_eq!(texel[3], 0.5, "the sky's share is the base's");
    let frame = GridFrame {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(8.0),
        blend_distance: 1.0,
        normal_bias: 0.0,
    };
    let sampled = grid
        .sample_with(&frame, Vec3::ZERO, Vec3::Y, &weights)
        .unwrap();
    assert!((sampled.light - Vec3::new(1.25, 0.25, 1.25)).length() < 0.02);
    let base = grid.sample(&frame, Vec3::ZERO, Vec3::Y).unwrap();
    assert!((base.light - Vec3::splat(0.25)).length() < 0.01);
}

#[test]
fn scenario_weights_merge_names_and_default_to_zero() {
    let weights = ScenarioWeights::new([
        ("Night".to_owned(), 0.25),
        ("Alarm".to_owned(), f32::NAN),
        ("Night".to_owned(), 0.75),
    ]);
    assert_eq!(weights.get("Night"), 0.75);
    assert_eq!(weights.get("Alarm"), 0.0);
    assert_eq!(weights.get("Day"), 0.0);
}

#[test]
fn shared_exponent_colours_keep_light() {
    for colour in [
        [0.0, 0.0, 0.0],
        [1.0, 0.5, 0.25],
        [12.0, 0.01, 3.0],
        [0.001, 0.002, 0.0005],
    ] {
        let back = rgb9e5_value(rgb9e5(colour));
        let largest = colour.iter().copied().fold(0.0_f32, f32::max);
        for channel in 0..3 {
            assert!(
                (back[channel] - colour[channel]).abs() <= largest / 256.0 + 1e-6,
                "{colour:?} came back as {back:?}"
            );
        }
    }
    assert_eq!(rgb9e5_value(rgb9e5([-1.0, f32::NAN, 0.0])), [0.0; 3]);
}

#[test]
fn octahedral_mapping_is_own_inverse() {
    for direction in [
        Vec3::X,
        -Vec3::Y,
        Vec3::new(0.3, -0.4, -0.866).normalize(),
        Vec3::new(-0.7, 0.1, 0.7).normalize(),
        -Vec3::Z,
    ] {
        let back = oct_decode(oct_encode(direction));
        assert!(back.distance(direction) < 1e-4, "{direction} → {back}");
    }
}

#[test]
fn tile_borders_continue_fold() {
    for interior in [IRRADIANCE_INTERIOR, VISIBILITY_INTERIOR] {
        let texel = 2.0 / interior as f32;
        for y in 0..interior + 2 {
            for x in 0..interior + 2 {
                let (sx, sy) = border_source(x, y, interior);
                assert!(sx < interior && sy < interior);
                if (1..=interior).contains(&x) && (1..=interior).contains(&y) {
                    assert_eq!((sx, sy), (x - 1, y - 1));
                    continue;
                }
                let point = (Vec2::new(x as f32, y as f32) - 0.5) * texel - Vec2::ONE;
                let mut folded = point;
                if folded.x.abs() > 1.0 {
                    folded = Vec2::new(folded.x.signum() * 2.0 - folded.x, -folded.y);
                }
                if folded.y.abs() > 1.0 {
                    folded = Vec2::new(-folded.x, folded.y.signum() * 2.0 - folded.y);
                }
                let expected = oct_decode(folded);
                let source = octahedral::texel_direction(sx, sy, interior);
                assert!(
                    expected.distance(source) < 1e-3,
                    "border ({x},{y}) of {interior} copies ({sx},{sy})"
                );
            }
        }
    }
}

#[test]
fn uniform_grid_reads_back_light() {
    let grid = uniform_grid([3, 3, 3], [0.5, 0.25, 0.125, 0.5], 100.0);
    let frame = GridFrame {
        position: Vec3::new(10.0, 0.0, 0.0),
        rotation: Quat::from_rotation_y(0.7),
        size: Vec3::splat(8.0),
        blend_distance: 2.0,
        normal_bias: 0.25,
    };
    let inside = grid
        .sample(&frame, Vec3::new(10.5, 1.0, -1.0), Vec3::Y)
        .unwrap();
    assert!((inside.light - Vec3::new(0.5, 0.25, 0.125)).length() < 1e-3);
    assert!((inside.sky - 0.5).abs() < 1e-3);
    assert_eq!(inside.weight, 1.0);
    let fringe = grid
        .sample(&frame, Vec3::new(10.0, 5.0, 0.0), Vec3::Y)
        .unwrap();
    assert!((fringe.weight - 0.5).abs() < 1e-3, "{fringe:?}");
    assert!(
        grid.sample(&frame, Vec3::new(10.0, 9.0, 0.0), Vec3::Y)
            .is_none()
    );
}

#[test]
fn probe_interpolation_ignores_occluded_probes() {
    let mut grid = uniform_grid([2, 2, 2], [0.0, 0.0, 0.0, 0.0], 100.0);
    for z in 0..2 {
        for x in 0..2 {
            let index = grid.probe_index([x, 0, z]);
            for texel in 0..format::VISIBILITY_TEXELS {
                grid.visibility[index * format::VISIBILITY_TEXELS + texel] =
                    [f16_bits(0.5), f16_bits(0.25)];
            }
            for texel in 0..format::IRRADIANCE_TEXELS {
                grid.irradiance[index * format::IRRADIANCE_TEXELS + texel] =
                    [1.0, 1.0, 1.0, 0.0].map(f16_bits);
            }
        }
    }
    let frame = GridFrame {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(8.0),
        blend_distance: 0.0,
        normal_bias: 0.0,
    };
    let near_top = grid
        .sample(&frame, Vec3::new(0.0, 2.0, 0.0), Vec3::Y)
        .unwrap();
    assert!(near_top.light.x < 0.1, "the wall leaked: {near_top:?}");
    for z in 0..2 {
        for x in 0..2 {
            let index = grid.probe_index([x, 1, z]);
            grid.probes[index][3] = 0.0;
        }
    }
    let bottom_only = grid
        .sample(&frame, Vec3::new(0.0, -2.0, 0.0), Vec3::Y)
        .unwrap();
    assert!(bottom_only.light.x > 0.9, "{bottom_only:?}");
}

#[test]
fn grid_excludes_occluded_exterior_points() {
    // Every probe sees half a metre (a wall hugs the box's +z face, as the
    // probe-leak lintel does): a point just past the face, on the wall's
    // outer side, must not take their light; inside the box they still speak.
    // Probes 2 m apart: the say falls over the first metre past the box.
    let grid = uniform_grid([5, 5, 5], [1.0, 0.0, 0.0, 0.0], 0.5);
    let frame = GridFrame {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(8.0),
        blend_distance: 4.0,
        normal_bias: 0.0,
    };
    let outer_face = grid
        .sample(&frame, Vec3::new(1.0, 1.0, 5.0), Vec3::Z)
        .unwrap();
    assert!(outer_face.weight < 0.01, "the wall leaked: {outer_face:?}");
    let inner = grid
        .sample(&frame, Vec3::new(1.0, 1.0, 3.0), Vec3::Z)
        .unwrap();
    assert_eq!(inner.weight, 1.0);
    let edge = grid
        .sample(&frame, Vec3::new(1.0, 1.0, 4.5), Vec3::Z)
        .unwrap();
    assert!(edge.weight > 0.3 && edge.weight < 0.9, "{edge:?}");
}

#[test]
fn grid_resolution_keeps_to_budget() {
    assert_eq!(grid_resolution([32.0, 16.0, 32.0], 4.0), [9, 5, 9]);
    assert_eq!(grid_resolution([0.0, 0.0, 0.0], 4.0), [2, 2, 2]);
    let large = grid_resolution([2000.0, 400.0, 2000.0], 1.0);
    assert!(
        large.iter().product::<u32>() <= MAX_VOLUME_PROBES,
        "{large:?}"
    );
    assert!(
        large
            .iter()
            .all(|&axis| (2..=MAX_AXIS_PROBES).contains(&axis))
    );
}

#[test]
fn bake_inputs_track_lights_affecting_target() {
    let mut world = World::new();
    let near = world.spawn(
        crate::world_api::Object::block()
            .anchored()
            .at(Vec3::new(2.0, 0.0, 0.0)),
    );
    let far = world.spawn(
        crate::world_api::Object::block()
            .anchored()
            .at(Vec3::new(5000.0, 0.0, 0.0)),
    );
    let place = |world: &mut World, id, position: Vec3| {
        world
            .set_object_world_frame(id, "Transform", crate::instance::object::Pose::at(position))
            .unwrap();
    };
    let target = BakeInputs {
        kind: 1,
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(16.0),
        settings: vec![4.0, 2.0],
    };
    let first = target.hash(&world);
    assert_eq!(first, target.hash(&world), "the same place hashes the same");
    place(&mut world, far, Vec3::new(5010.0, 0.0, 0.0));
    assert_eq!(first, target.hash(&world), "a far part does not matter");
    place(&mut world, near, Vec3::new(3.0, 0.0, 0.0));
    let moved = target.hash(&world);
    assert_ne!(first, moved, "a part inside does");
    world.lighting.clock_time += 1.0;
    assert_ne!(moved, target.hash(&world), "the sun does");
    let wider = BakeInputs {
        settings: vec![2.0, 2.0],
        ..target
    };
    assert_ne!(wider.hash(&world), target.hash(&world), "the settings do");
}

#[test]
fn bake_key_tracks_scenario_assignment_only() {
    use crate::instance::{ClassId, InstanceComponent};
    let mut world = World::new();
    let lamp = world.spawn(
        crate::world_api::Object::block()
            .anchored()
            .at(Vec3::new(2.0, 0.0, 0.0)),
    );
    let light = world.create_instance(ClassId::PointLight).unwrap();
    assert!(world.set_instance_parent(light, Some(lamp)));
    let target = BakeInputs {
        kind: 1,
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(16.0),
        settings: vec![4.0],
    };
    let shared = target.hash(&world);
    let night = world.create_instance(ClassId::LightingScenario).unwrap();
    world
        .instances_mut()
        .set_name(night, "Night".into())
        .unwrap();
    let root = world.world_root_id();
    assert!(world.set_instance_parent(night, Some(root)));
    assert!(world.set_instance_parent(lamp, Some(night)));
    assert_eq!(world.lighting_scenario_of(light), Some(night));
    assert_eq!(world.scenario_target_weights().get("Night"), 1.0);
    let in_night = target.hash(&world);
    assert_ne!(
        shared, in_night,
        "moving a light into a scenario needs a rebake"
    );
    if let Some(InstanceComponent::LightingScenario(scenario)) =
        world.node_mut(night).map(|node| &mut node.component)
    {
        scenario.enabled = false;
        scenario.brightness = 3.0;
    }
    assert_eq!(world.scenario_target_weights().get("Night"), 0.0);
    assert_eq!(in_night, target.hash(&world), "switching it off does not");
}

#[test]
fn lightmaps_cover_still_opaque_objects_only() {
    use crate::world_api::Object;
    let mut world = World::new();
    let still = world.spawn(Object::block().anchored());
    let falling = world.spawn(Object::block());
    let glass = world.spawn(Object::block().anchored());
    let left_out = world.spawn(Object::block().anchored());
    let finer = world.spawn(Object::block().anchored());
    world
        .object_mut(glass)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .transparency = 0.5;
    world
        .object_mut(left_out)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .lightmap_scale = 0.0;
    world
        .object_mut(finer)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .lightmap_scale = 2.0;
    assert_eq!(lightmap_scale(&world, still), Some(1.0));
    assert_eq!(lightmap_scale(&world, falling), None);
    assert_eq!(lightmap_scale(&world, glass), None);
    assert_eq!(lightmap_scale(&world, left_out), None);
    assert_eq!(lightmap_scale(&world, finer), Some(2.0));
}

#[test]
fn lightmap_source_tracks_object_shape_and_size() {
    use crate::instance::object::{Geometry, GeometrySource, Shape};
    let block = Geometry::block(Vec3::new(2.0, 1.0, 1.0));
    let ball = Geometry::primitive(Shape::Ball, Vec3::new(2.0, 1.0, 1.0));
    let longer = Geometry::block(Vec3::new(3.0, 1.0, 1.0));
    assert_eq!(object_source(&block), object_source(&block.clone()));
    assert_ne!(object_source(&block), object_source(&ball));
    assert_ne!(object_source(&block), object_source(&longer));
    let asset = Geometry {
        source: GeometrySource::Asset(Default::default()),
        ..block
    };
    assert_eq!(
        object_source(&asset),
        None,
        "a model file's mesh is not lightmapped"
    );
}

#[test]
fn lightmap_source_tracks_model_file_contents() {
    let root = asterune_testkit::scratch_path("lightmap-model-source");
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("Rock.glb");
    std::fs::write(&file, b"glTF first export").unwrap();
    let reference = format!("file://{}", file.display());
    let start = std::time::Instant::now();
    let first = lightmaps::model_content_at(&reference, start);
    assert_ne!(first, 0, "read");
    std::fs::write(&file, b"glTF the second export").unwrap();
    assert_eq!(
        lightmaps::model_content_at(&reference, start),
        first,
        "not looked at again at once"
    );
    let later = start + std::time::Duration::from_secs(2);
    assert_ne!(
        lightmaps::model_content_at(&reference, later),
        first,
        "its mesh changed"
    );
    assert_eq!(
        lightmaps::model_content_at("astasset://Meshes/Rock", start),
        0,
        "the engine's own"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn object_transform_invalidates_lightmap() {
    use crate::world_api::Object;
    let mut world = World::new();
    let wall = world.spawn(Object::block().anchored().at(Vec3::new(0.0, 1.0, 0.0)));
    let settings = crate::instance::LightmapsComponent::default();
    let baked = lightmap_inputs(&world, &settings, 1.0);
    assert_eq!(baked, lightmap_inputs(&world, &settings, 1.0));
    let mut finer = settings.clone();
    finer.texels_per_metre = 8.0;
    assert_ne!(
        baked,
        lightmap_inputs(&world, &finer, 1.0),
        "its settings count"
    );
    assert_ne!(
        baked,
        lightmap_inputs(&world, &settings, 0.0),
        "its quality counts"
    );
    let mut frame = world.instances().local_frame(wall).unwrap();
    frame.position.x += 0.5;
    assert!(world.instances_mut().set_local_frame(wall, frame));
    let moved = lightmap_inputs(&world, &settings, 1.0);
    assert_ne!(baked, moved, "a moved Object");
    world
        .object_mut(wall)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .lightmap_scale = 3.0;
    assert_ne!(
        moved,
        lightmap_inputs(&world, &settings, 1.0),
        "a rescaled Object"
    );
}
