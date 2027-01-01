use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::shapes::Shape;
use asterune_game_protocol::WaterLook;
use asterune_geometry::{CurveKind, CurvePoint};
use glam::{IVec2, Vec3};

use crate::instance::InstanceId;
use crate::instance::object::{BuiltinComponent, Curve, Pose, Recipe, Water, WaterForm};
use crate::instance::terrain::TerrainComponent;
use crate::world::World;
use crate::world_api::{Handle, Object, WorldEdit};

fn plain() -> World {
    let mut world = World::new();
    crate::terrain::landscape::flat(
        &mut ground(&mut world).field,
        IVec2::splat(-40),
        IVec2::splat(40),
        0.0,
        TerrainMaterial::GRASS,
    );
    world
}

fn ground(world: &mut World) -> &mut TerrainComponent {
    world.terrain_mut().expect("every place has terrain")
}

fn dig(world: &mut World, at: Vec3, radius: f32) {
    let hole = Shape::Ball { center: at, radius };
    let _ = crate::terrain::edit::fill(&mut ground(world).field, &hole, None);
}

fn water(world: &mut World, at: Vec3, water: Water) -> InstanceId {
    let id = world.spawn(Object::empty().at(at));
    let _ = world
        .instances_mut()
        .add_builtin(id, BuiltinComponent::Water(water));
    id
}

fn with_waves(form: WaterForm, wave_size: f32) -> Water {
    let look = WaterLook {
        wave_size,
        ..WaterLook::default()
    };
    Water {
        form,
        look,
        ..Water::default()
    }
}

fn lake(world: &mut World, at: Vec3) -> InstanceId {
    water(world, at, with_waves(WaterForm::Lake, 0.0))
}

fn settle(world: &mut World) {
    let started = std::time::Instant::now();
    loop {
        world.sync_ground_features();
        world.sync_waters(0.0, 0.0);
        if !world.waters().is_settling() {
            return;
        }
        assert!(started.elapsed().as_secs() < 60, "the water never settled");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn lake_is_sampled_only_inside_shore() {
    let mut world = plain();
    dig(&mut world, Vec3::ZERO, 10.0);
    let id = lake(&mut world, Vec3::new(0.0, -2.0, 0.0));
    settle(&mut world);
    let found = world.sample_water(Vec3::new(1.0, -4.0, 0.0), 0.0).unwrap();
    assert_eq!((found.object, found.height), (id, -2.0));
    assert!((found.depth - 8.0).abs() < 0.4, "{found:?}");
    assert_eq!(world.water_surface_at(Vec3::new(1.0, -1.0, 0.0)), None);
    assert!(world.sample_water(Vec3::new(1.0, -1.0, 0.0), 1.5).is_some());
    assert_eq!(world.water_surface_at(Vec3::new(20.0, -4.0, 0.0)), None);
}

#[test]
fn lake_expands_into_dug_shore() {
    let mut world = plain();
    dig(&mut world, Vec3::ZERO, 10.0);
    lake(&mut world, Vec3::new(0.0, -2.0, 0.0));
    settle(&mut world);
    let beside = Vec3::new(16.0, -3.0, 0.0);
    assert_eq!(world.water_surface_at(beside), None);
    dig(&mut world, Vec3::new(14.0, -2.0, 0.0), 6.0);
    settle(&mut world);
    assert_eq!(world.water_surface_at(beside), Some(-2.0));
}

#[test]
fn water_level_tracks_object_motion_immediately() {
    let mut world = plain();
    let sea = water(
        &mut world,
        Vec3::new(0.0, 1.0, 0.0),
        with_waves(WaterForm::Sea, 0.0),
    );
    settle(&mut world);
    let handle: Handle<Object> = Handle::new(world.scene_id(), sea);
    WorldEdit::new(&mut world)
        .object_mut(handle)
        .unwrap()
        .set_position(Vec3::new(0.0, 3.0, 0.0))
        .unwrap();
    world.sync_waters(0.0, 0.0);
    let out = Vec3::new(500.0, 0.0, 0.0);
    assert_eq!(world.water_surface_at(out), Some(3.0));
}

fn river(world: &mut World) -> InstanceId {
    river_through(world, &[-30.0f32, 0.0, 30.0].map(|x| (x, -x * 0.02)))
}

fn river_through(world: &mut World, places: &[(f32, f32)]) -> InstanceId {
    let points = places
        .iter()
        .map(|(x, y)| CurvePoint::at(Vec3::new(*x, *y, 0.0)))
        .collect();
    let id = water(
        world,
        Vec3::ZERO,
        Water {
            form: WaterForm::River,
            width: 10.0,
            depth: 2.0,
            ..Water::default()
        },
    );
    let curve = asterune_geometry::Curve::new(CurveKind::CatmullRom, false, points);
    let _ = world
        .instances_mut()
        .add_builtin(id, BuiltinComponent::Curve(Curve::of(curve)));
    id
}

#[test]
fn river_flow_follows_carved_bed() {
    let mut world = plain();
    river(&mut world);
    settle(&mut world);
    let bed = world.ground().unwrap().sample(Vec3::new(0.0, -1.0, 0.0));
    assert!(bed.distance > 0.0, "nothing was cut: {bed:?}");
    assert_eq!(bed.material, TerrainMaterial::GROUND);
    let found = world.sample_water(Vec3::new(0.0, -1.0, 0.0), 0.0).unwrap();
    assert!(found.height < 0.0 && found.height > -1.2, "{found:?}");
    assert!(found.velocity.x > 0.5, "{found:?}");
}

#[test]
fn river_cuts_no_bed_under_sea() {
    let mut world = plain();
    crate::terrain::landscape::flat(
        &mut ground(&mut world).field,
        IVec2::new(10, -40),
        IVec2::new(80, 40),
        -3.0,
        TerrainMaterial::SAND,
    );
    let places = [(-30.0, 0.6), (0.0, 0.0), (14.0, -2.6), (70.0, -2.9)];
    let river = river_through(&mut world, &places);
    settle(&mut world);
    let floor = Vec3::new(50.0, -3.2, 0.0);
    let dry = world.ground().unwrap().sample(floor);
    assert!(dry.distance > 0.0, "a dry valley has its bed: {dry:?}");

    water(
        &mut world,
        Vec3::new(0.0, -0.5, 0.0),
        with_waves(WaterForm::Sea, 0.0),
    );
    settle(&mut world);
    let ground = world.ground().unwrap();
    let drowned = ground.sample(floor);
    assert!(drowned.distance < 0.0, "{drowned:?}");
    assert_eq!(drowned.material, TerrainMaterial::SAND);
    let bed = ground.sample(Vec3::new(-10.0, -1.0, 0.0));
    assert!(bed.distance > 0.0, "the river lost its bed: {bed:?}");
    assert_eq!(bed.material, TerrainMaterial::GROUND);
    assert!(world.waters().body(river).is_some());
}

#[test]
fn steep_river_digs_no_pit_in_shallow_sea() {
    let mut world = plain();
    crate::terrain::landscape::flat(
        &mut ground(&mut world).field,
        IVec2::new(0, -40),
        IVec2::new(80, 40),
        -1.0,
        TerrainMaterial::SAND,
    );
    river_through(
        &mut world,
        &[(-30.0, 0.6), (-2.0, 0.0), (4.0, -6.0), (20.0, -7.0)],
    );
    water(
        &mut world,
        Vec3::new(0.0, -0.5, 0.0),
        with_waves(WaterForm::Sea, 0.0),
    );
    settle(&mut world);
    let ground = world.ground().unwrap();
    for x in [4.0, 5.0, 6.0, 8.0] {
        let under = ground.sample(Vec3::new(x, -1.3, 0.0));
        assert!(under.distance < 0.0, "a pit {x} m out: {under:?}");
    }
    let bed = ground.sample(Vec3::new(-12.0, -1.0, 0.0));
    assert!(bed.distance > 0.0, "the river lost its bed: {bed:?}");
}

fn level_ground(world: &mut World, (from, to): (i32, i32), height: f32) {
    crate::terrain::landscape::flat(
        &mut ground(world).field,
        IVec2::new(from, -20),
        IVec2::new(to, 20),
        height,
        TerrainMaterial::SAND,
    );
}

#[test]
fn river_cuts_no_bed_under_lake() {
    let mut world = plain();
    level_ground(&mut world, (10, 38), -3.0);
    let places = [(-30.0, 0.6), (0.0, 0.0), (14.0, -2.6), (34.0, -2.9)];
    river_through(&mut world, &places);
    settle(&mut world);
    let floor = Vec3::new(24.0, -3.2, 0.0);
    let dry = world.ground().unwrap().sample(floor);
    assert!(dry.distance > 0.0, "a dry valley has its bed: {dry:?}");

    lake(&mut world, Vec3::new(30.0, -0.5, 8.0));
    settle(&mut world);
    let ground = world.ground().unwrap();
    let drowned = ground.sample(floor);
    assert!(drowned.distance < 0.0, "{drowned:?}");
    assert_eq!(drowned.material, TerrainMaterial::SAND);
    let bed = ground.sample(Vec3::new(-10.0, -1.0, 0.0));
    assert!(bed.distance > 0.0, "the river lost its bed: {bed:?}");
}

#[test]
fn river_keeps_bed_below_dammed_lake() {
    let mut world = plain();
    level_ground(&mut world, (-38, -10), -3.0);
    level_ground(&mut world, (0, 38), -4.0);
    river_through(&mut world, &[(4.0, -3.8), (20.0, -4.0), (36.0, -4.2)]);
    lake(&mut world, Vec3::new(-25.0, -0.5, 0.0));
    settle(&mut world);
    let bed = world.ground().unwrap().sample(Vec3::new(20.0, -4.5, 0.0));
    assert!(bed.distance > 0.0, "{bed:?}");
}

#[test]
fn beds_paths_and_stamps_use_named_layers() {
    use crate::instance::object::{CurveTerrain, TerrainStamp};
    use asterune_core_types::terrain::PaletteEntry;
    let mut world = plain();
    let mut layer = None;
    ground(&mut world).field.edit_palette(|palette| {
        layer = palette.set_layer(PaletteEntry {
            name: Some("Shingle".into()),
            material: Some(TerrainMaterial::SAND),
            ..PaletteEntry::default()
        });
    });
    let layer = layer.expect("room for a layer");
    let river = river(&mut world);
    world
        .instances_mut()
        .object_mut(river)
        .unwrap()
        .water_mut()
        .unwrap()
        .bed_layer = "Shingle".into();
    let path = world.spawn(Object::empty().at(Vec3::new(0.0, 0.0, 25.0)));
    let course = [-10.0, 10.0].map(|x| CurvePoint::at(Vec3::new(x, 0.0, 0.0)));
    let course = asterune_geometry::Curve::new(CurveKind::CatmullRom, false, course.into());
    let hill = world.spawn(Object::empty().at(Vec3::new(0.0, 0.0, -25.0)));
    for (id, component) in [
        (path, BuiltinComponent::Curve(Curve::of(course))),
        (
            path,
            BuiltinComponent::CurveTerrain(CurveTerrain {
                layer: "Shingle".into(),
                ..CurveTerrain::default()
            }),
        ),
        (
            hill,
            BuiltinComponent::TerrainStamp(TerrainStamp {
                size: Vec3::new(20.0, 4.0, 20.0),
                layer: "Shingle".into(),
                bare_slope: 0.0,
                ..TerrainStamp::default()
            }),
        ),
    ] {
        world.instances_mut().add_builtin(id, component).unwrap();
    }
    let found = |world: &mut World| {
        settle(world);
        let ground = world.ground().unwrap();
        [
            Vec3::new(0.0, -1.5, 0.0),
            Vec3::new(0.0, 0.0, 25.0),
            Vec3::new(0.0, 4.0, -25.0),
        ]
        .map(|at| ground.sample(at).material)
    };
    assert_eq!(found(&mut world), [layer; 3]);

    ground(&mut world)
        .field
        .edit_palette(|palette| palette.remove_layer(layer));
    assert_eq!(
        found(&mut world),
        [
            TerrainMaterial::GROUND,
            TerrainMaterial::ASPHALT,
            TerrainMaterial::ROCK
        ],
        "without the layer each goes by its Material"
    );
}

#[test]
fn river_runs_from_higher_end_and_never_uphill() {
    let mut world = plain();
    let places = [(-30.0, -1.0), (-10.0, 0.5), (10.0, -0.4), (30.0, 0.0)];
    let id = river_through(&mut world, &places);
    let course = super::river_course(world.instances(), id).unwrap();
    assert!(course[0].position.x > 25.0, "{:?}", course[0]);
    assert!(
        course
            .windows(2)
            .all(|pair| pair[1].position.y <= pair[0].position.y)
    );
    assert!((course.last().unwrap().position.y + 1.0).abs() < 0.05);
}

#[test]
fn lake_does_not_extend_down_outgoing_river() {
    let mut world = plain();
    dig(&mut world, Vec3::new(-34.0, 2.0, 0.0), 6.0);
    let id = river(&mut world);
    let lake = lake(&mut world, Vec3::new(-34.0, -0.2, 0.0));
    settle(&mut world);
    let at = |x: f32| {
        world
            .sample_water(Vec3::new(x, -0.5, 0.0), 0.5)
            .unwrap()
            .object
    };
    assert_eq!(at(-34.0), lake);
    assert_eq!(at(10.0), id);
    let lake = world.waters().body(lake).unwrap();
    assert!(lake.surface.at(10.0, 0.0).is_none());
}

#[test]
fn sea_extends_into_river_mouth() {
    let mut world = plain();
    river_through(&mut world, &[(-30.0, 0.6), (0.0, 0.0), (44.0, -0.9)]);
    let sea = water(
        &mut world,
        Vec3::new(0.0, -0.5, 0.0),
        with_waves(WaterForm::Sea, 0.0),
    );
    settle(&mut world);
    let sea = world.waters().body(sea).unwrap();
    assert!(sea.surface.at(25.0, 0.0).is_some());
    assert!(sea.surface.at(25.0, 20.0).is_none());
}

#[test]
fn river_current_transports_swimmer() {
    use crate::world::motor::MoveInput;
    let mut world = plain();
    river(&mut world);
    settle(&mut world);
    let mut body = crate::world::motor::Mover::new(Vec3::new(0.0, -0.8, 0.0));
    let mut state = None;
    for _ in 0..240 {
        state = Some(
            body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world)
                .state,
        );
    }
    assert_eq!(state, Some(crate::world::CharacterStateType::Swimming));
    assert!(body.position.x > 0.5, "{}", body.position);
}

#[test]
fn diver_splashes_once_on_surface() {
    let mut world = plain();
    dig(&mut world, Vec3::ZERO, 12.0);
    lake(&mut world, Vec3::new(0.0, -1.0, 0.0));
    settle(&mut world);
    let diver = world.spawn(
        Object::block()
            .size(Vec3::new(1.0, 2.0, 1.0))
            .at(Vec3::new(0.0, 6.0, 0.0)),
    );
    use crate::instance::object::ComponentKind;
    for kind in [ComponentKind::Movement, ComponentKind::SwimMode] {
        let _ = world
            .instances_mut()
            .add_builtin(diver, BuiltinComponent::default_of(kind));
    }
    let mut impacts = Vec::new();
    for _ in 0..180 {
        world.step(1.0 / 60.0);
        impacts.extend(world.drain_water_impacts());
    }
    let [(at, speed)] = impacts[..] else {
        panic!("{impacts:?}");
    };
    assert!((at.y + 1.0).abs() < 0.01, "{at}");
    let gravity = world.gravity * crate::world::CHARACTER_GRAVITY_SCALE;
    let from_seven_metres = (2.0 * gravity * 7.0).sqrt();
    assert!((speed / from_seven_metres - 1.0).abs() < 0.1, "{speed}");
}

#[test]
fn pending_river_update_tracks_lake() {
    let lie = |id: InstanceId, world: &mut World, at: Vec3| {
        world.instances_mut().set_world_frame(id, Pose::at(at));
    };
    let place = |river_at: Vec3, level: f32| {
        let mut world = plain();
        dig(&mut world, Vec3::new(30.0, 0.0, 0.0), 9.0);
        let lake = lake(&mut world, Vec3::new(30.0, level, 0.0));
        let river = river(&mut world);
        lie(river, &mut world, river_at);
        settle(&mut world);
        (world, river, lake)
    };
    let moved = Vec3::new(0.0, 0.0, 2.0);
    let (mut world, id, lake) = place(Vec3::ZERO, -4.0);
    lie(id, &mut world, moved);
    world.sync_ground_features();
    world.sync_waters(0.0, 0.0);
    assert!(world.waters().is_settling());
    lie(lake, &mut world, Vec3::new(30.0, -1.5, 0.0));
    settle(&mut world);
    let (fresh, fresh_id, _) = place(moved, -1.5);
    let blocks = |world: &World, id| world.waters().body(id).unwrap().surface.blocks.clone();
    assert!(blocks(&world, id) == blocks(&fresh, fresh_id));
}

#[test]
fn water_is_found_among_many_bodies() {
    let mut world = plain();
    let pits: Vec<Vec3> = (0..20)
        .map(|at| {
            Vec3::new(
                at as f32 % 5.0 * 15.0 - 30.0,
                0.0,
                (at / 5) as f32 * 15.0 - 25.0,
            )
        })
        .collect();
    let lakes: Vec<InstanceId> = pits
        .iter()
        .map(|pit| {
            dig(&mut world, *pit, 5.0);
            lake(&mut world, *pit - Vec3::Y)
        })
        .collect();
    settle(&mut world);
    let found = |world: &World, pit: Vec3| {
        let water = world.sample_water(pit - Vec3::Y * 2.0, 0.0)?;
        let hit = world
            .waters()
            .raycast(pit + Vec3::Y * 9.0, Vec3::NEG_Y, 20.0, |_| true)?;
        assert_eq!(water.object, hit.0);
        Some(water.object)
    };
    for (pit, lake) in pits.iter().zip(&lakes) {
        assert_eq!(found(&world, *pit), Some(*lake));
    }
    let _ = world.instances_mut().destroy(lakes[7]);
    settle(&mut world);
    assert_eq!(found(&world, pits[7]), None);
    assert_eq!(found(&world, pits[8]), Some(lakes[8]));
}

#[test]
fn pool_edges_dampen_waves() {
    let mut world = World::new();
    let pool = world.spawn(Object::recipe(Recipe::WaterVolume).at(Vec3::ZERO));
    let object = world.object_mut(pool).unwrap();
    object.water_mut().unwrap().look.wave_size = 0.2;
    let mut rises = |x: f32| {
        let heights: Vec<f32> = (0..60)
            .map(|step| {
                world.sync_waters(f64::from(step) * 0.2, 0.2);
                let water = world.sample_water(Vec3::new(x, 0.0, 0.0), 0.0);
                water.expect("it is in the pool").height
            })
            .collect();
        let high = heights.iter().copied().fold(f32::MIN, f32::max);
        high - heights.iter().copied().fold(f32::MAX, f32::min)
    };
    assert!(rises(0.0) > 0.4);
    assert!(rises(3.99) < 0.01);
}

#[test]
fn river_removal_restores_ground() {
    let mut world = plain();
    let id = river(&mut world);
    settle(&mut world);
    let _ = world.instances_mut().destroy(id);
    settle(&mut world);
    assert!(world.waters().bodies().next().is_none());
    let ground = world.ground().unwrap();
    assert!(ground.sample(Vec3::new(0.0, -1.0, 0.0)).distance < 0.0);
}

#[test]
fn disabling_curve_deformation_restores_ground() {
    use crate::instance::object::{ComponentKind, CurveTerrain};
    let mut world = plain();
    let id = river(&mut world);
    let _ = world
        .instances_mut()
        .remove_builtin(id, ComponentKind::Water);
    let ditch = CurveTerrain {
        mode: 1,
        ..CurveTerrain::default()
    };
    let _ = world
        .instances_mut()
        .add_builtin(id, BuiltinComponent::CurveTerrain(ditch));
    let open = |world: &mut World| {
        world.sync_ground_features();
        let ground = world.ground().unwrap();
        ground.sample(Vec3::new(0.0, -1.0, 0.0)).distance > 0.0
    };
    assert!(open(&mut world));
    world
        .edit_builtin(
            id,
            ComponentKind::CurveTerrain,
            "CurveTerrain.Enabled",
            |object| {
                object.curve_terrain_mut().unwrap().enabled = false;
            },
        )
        .unwrap();
    assert!(!open(&mut world));
}

#[test]
fn every_kind_of_water_can_be_inserted() {
    for (recipe, kind) in [
        (Recipe::Lake, WaterForm::Lake),
        (Recipe::River, WaterForm::River),
        (Recipe::Sea, WaterForm::Sea),
        (Recipe::WaterVolume, WaterForm::Pool),
    ] {
        let object = recipe.object();
        assert_eq!(object.water().map(|water| water.form), Some(kind));
        assert_eq!(object.curve().is_some(), kind == WaterForm::River);
    }
}

#[test]
fn bake_key_follows_river_bed() {
    use crate::baked_lighting::BakeInputs;
    let target = BakeInputs {
        kind: 1,
        position: Vec3::ZERO,
        rotation: glam::Quat::IDENTITY,
        size: Vec3::splat(16.0),
        settings: vec![4.0],
    };
    let key = |across: f32| {
        let mut world = plain();
        let id = river(&mut world);
        let _ = world.set_object_world_frame(
            id,
            "Transform",
            crate::instance::object::Pose::at(Vec3::new(0.0, 0.0, across)),
        );
        settle(&mut world);
        target.hash(&world)
    };
    assert_eq!(key(0.0), key(0.0));
    assert_ne!(key(0.0), key(3.0));
}

#[test]
fn stamp_motion_repositions_terrain() {
    use crate::instance::object::TerrainStamp;
    let mut world = plain();
    let id = world.spawn(Object::empty().at(Vec3::new(-20.0, 0.0, 0.0)));
    let hill = TerrainStamp {
        shape: TerrainStamp::MOUNTAIN,
        size: Vec3::new(36.0, 12.0, 36.0),
        ..TerrainStamp::default()
    };
    world
        .instances_mut()
        .add_builtin(id, BuiltinComponent::TerrainStamp(hill))
        .unwrap();
    let peak = |world: &mut World, x: f32| {
        world.sync_ground_features();
        let ground = world.ground().unwrap();
        (-16..=16)
            .flat_map(|z| (-16..=16).map(move |dx| (x + dx as f32, z as f32)))
            .filter_map(|(x, z)| ground.floors(x, z, -100.0, 100.0).pop())
            .fold(f32::MIN, |top, floor| top.max(floor.height))
    };
    let bare = peak(&mut world, 20.0);
    assert!((peak(&mut world, -20.0) - bare - 12.0).abs() < 0.5);
    world
        .instances_mut()
        .set_world_frame(id, Pose::at(Vec3::new(20.0, 500.0, 0.0)));
    assert!((peak(&mut world, -20.0) - bare).abs() < 0.01);
    assert!(
        (peak(&mut world, 20.0) - bare - 12.0).abs() < 0.5,
        "added to the ground wherever the Object floats"
    );
}

fn two_pits(live: bool) -> (World, InstanceId) {
    let mut world = plain();
    dig(&mut world, Vec3::ZERO, 10.0);
    dig(&mut world, BESIDE, 8.0);
    let lake = Water {
        live,
        ..with_waves(WaterForm::Lake, 0.0)
    };
    let id = water(&mut world, Vec3::new(0.0, -2.0, 0.0), lake);
    settle(&mut world);
    (world, id)
}

const BESIDE: Vec3 = Vec3::new(24.0, -4.0, 0.0);

fn breach(world: &mut World) {
    dig(world, Vec3::new(13.0, -3.0, 0.0), 4.5);
}

fn let_run(world: &mut World, seconds: f32) {
    for _ in 0..(seconds / super::TICK) as usize {
        world.sync_ground_features();
        world.sync_waters(0.0, super::TICK);
        world.waters_mut().wait();
    }
}

fn level(world: &World, id: InstanceId) -> f32 {
    world.waters().body(id).unwrap().surface.level
}

#[test]
fn breached_live_lake_drains() {
    let (mut world, id) = two_pits(true);
    let_run(&mut world, 1.0);
    assert_eq!(level(&world, id), -2.0);
    breach(&mut world);
    let_run(&mut world, 0.5);
    let early = level(&world, id);
    assert!((-2.5..=-2.0).contains(&early), "it takes time: {early}");
    let_run(&mut world, 60.0);
    assert!(level(&world, id) < -3.0, "{}", level(&world, id));
    let bottom = Vec3::new(BESIDE.x, -11.5, 0.0);
    let found = world
        .sample_water(bottom, 0.0)
        .expect("the other pit fills");
    assert_eq!(found.object, id);
    assert!(found.depth > 2.0, "{found:?}");
}

#[test]
fn breached_static_lake_preserves_level() {
    let (mut world, id) = two_pits(false);
    breach(&mut world);
    settle(&mut world);
    assert_eq!(level(&world, id), -2.0);
    assert_eq!(world.water_surface_at(BESIDE), Some(-2.0));
}

#[test]
fn live_water_settles_without_time_advance() {
    let (mut world, id) = two_pits(true);
    breach(&mut world);
    while {
        world.sync_waters(0.0, f32::INFINITY);
        world.waters().is_settling()
    } {}
    assert_eq!(level(&world, id), -2.0);
    assert_eq!(world.water_surface_at(BESIDE), Some(-2.0));
}

#[test]
fn replicated_live_water_matches_server_state() {
    let (mut server, id) = two_pits(true);
    breach(&mut server);
    let_run(&mut server, 20.0);
    let (mut client, same) = two_pits(true);
    breach(&mut client);
    client.sync_waters(0.0, super::TICK);
    client.waters_mut().wait();
    assert_eq!(id, same);
    let told = server
        .waters_mut()
        .told_whole(4096)
        .expect("none is on a thread");
    assert!(!told.is_empty());
    for (id, part) in told {
        assert!(client.waters_mut().take_news(id, part.into()));
    }
    let_run(&mut client, super::TICK * 2.0);
    let (there, here) = (level(&server, id), level(&client, id));
    assert!((there - here).abs() < 0.05, "{there} {here}");
    let over = Vec3::new(BESIDE.x, -11.5, 0.0);
    let [there, here] = [&server, &client].map(|world| world.sample_water(over, 0.0));
    let (there, here) = (there.unwrap(), here.unwrap());
    assert!((there.depth - here.depth).abs() < 0.3, "{there:?} {here:?}");
}

fn tellings(world: &mut World, seconds: f64) -> usize {
    let mut told = 0;
    let mut now = 0.0;
    while now < seconds {
        world.sync_waters(now, super::TICK);
        told += world.waters_mut().news(now, 0.1, 2048).len();
        world.waters_mut().wait();
        now += f64::from(super::TICK);
    }
    told
}

#[test]
fn flowing_water_updates_are_rate_limited() {
    let (mut world, _) = two_pits(true);
    breach(&mut world);
    let told = tellings(&mut world, 3.0);
    assert!((12..=31).contains(&told), "{told} times");
}

#[test]
fn late_joiner_receives_current_live_water() {
    let (mut world, _) = two_pits(true);
    breach(&mut world);
    let whole = (0..30).find_map(|_| {
        world.sync_waters(0.0, super::TICK);
        let whole = world.waters_mut().told_whole(4096);
        world.waters_mut().wait();
        whole
    });
    assert!(whole.is_some_and(|parts| !parts.is_empty()));
}

#[test]
fn live_lake_ignores_distant_terrain_edit() {
    let (mut world, id) = two_pits(true);
    breach(&mut world);
    let_run(&mut world, 20.0);
    let before = level(&world, id);
    assert!(before < -2.3, "{before}");
    let slab = Shape::Block {
        position: Vec3::new(2000.0, 0.0, 2000.0),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::new(140.0, 2.0, 140.0),
    };
    let _ = crate::terrain::edit::fill(
        &mut ground(&mut world).field,
        &slab,
        Some(TerrainMaterial::ROCK),
    );
    let_run(&mut world, 0.2);
    let after = level(&world, id);
    assert!((after - before).abs() < 0.1, "{before} {after}");
    assert!(
        world
            .water_surface_at(Vec3::new(BESIDE.x, -11.5, 0.0))
            .is_some()
    );
}

#[test]
fn click_reaches_button_under_lake() {
    let mut world = plain();
    dig(&mut world, Vec3::ZERO, 10.0);
    let water = lake(&mut world, Vec3::new(0.0, -2.0, 0.0));
    let button = world.spawn(Object::block().anchored().at(Vec3::new(0.0, -5.0, 0.0)));
    settle(&mut world);
    let clicked = |world: &World| {
        let hit = world.click_along(1, Vec3::Y * 20.0, Vec3::NEG_Y);
        hit.map(|(object, _)| object)
    };
    assert_eq!(clicked(&world), Some(button));
    world
        .add_builtin(
            water,
            BuiltinComponent::default_of(crate::instance::object::ComponentKind::Clickable),
        )
        .unwrap();
    settle(&mut world);
    assert_eq!(clicked(&world), Some(water));
}

#[test]
fn ray_stops_at_lake_unless_water_is_ignored() {
    use crate::enums::MATERIAL_WATER;
    use crate::world::{QueryFilterType, WorldQueryFilter};
    let mut world = plain();
    dig(&mut world, Vec3::ZERO, 10.0);
    let id = lake(&mut world, Vec3::new(0.0, -2.0, 0.0));
    settle(&mut world);
    let cast = |filter: WorldQueryFilter| {
        let hit = world.raycast(Vec3::new(1.0, 20.0, 0.0), Vec3::NEG_Y * 100.0, &filter);
        hit.expect("there is ground under it")
    };
    let hit = cast(WorldQueryFilter::default());
    assert_eq!((hit.instance, hit.material), (id, MATERIAL_WATER));
    assert!((hit.position.y + 2.0).abs() < 1e-3, "{hit:?}");
    let terrain = world.terrain_id().unwrap();
    for filter in [
        WorldQueryFilter {
            ignore_water: true,
            ..WorldQueryFilter::default()
        },
        WorldQueryFilter {
            filter_descendants: vec![id],
            ..WorldQueryFilter::default()
        },
        WorldQueryFilter {
            filter_descendants: vec![terrain],
            filter_type: QueryFilterType::Include,
            ..WorldQueryFilter::default()
        },
    ] {
        let hit = cast(filter.clone());
        assert_eq!(hit.instance, terrain, "{filter:?}");
        assert!((hit.position.y + 10.0).abs() < 0.3, "{hit:?}");
    }
}

#[test]
fn ray_down_to_river_meets_surface() {
    let mut world = plain();
    let id = river(&mut world);
    settle(&mut world);
    let slant = Vec3::new(0.6, -0.8, 0.0) * 40.0;
    let filter = crate::world::WorldQueryFilter::default();
    let hit = world
        .raycast(Vec3::new(-6.0, 9.0, 0.0), slant, &filter)
        .unwrap();
    assert_eq!(hit.instance, id);
    let surface = world
        .waters()
        .body(id)
        .unwrap()
        .surface
        .at(hit.position.x, 0.0);
    let off = hit.position.y - surface.unwrap().surface;
    assert!(off.abs() < 0.03, "{off}");
}

static PROJECT_ROOT: std::sync::Mutex<()> = std::sync::Mutex::new(());

static LATE: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

inventory::submit! {
    crate::assets::ImageGenerator {
        kind: crate::assets::AssetKind::VolumeTexture,
        generate: |_, _, _| {
            let made = LATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            made.clone().ok_or(crate::assets::AssetError::StillMaking)
        },
    }
}

#[test]
fn terrain_stamp_applies_loaded_image() {
    use crate::instance::object::TerrainStamp;
    use asterune_core_types::terrain::features::FeatureKind;
    let _root = PROJECT_ROOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let assets = asterune_testkit::scratch("late-terrain-stamp");
    std::fs::create_dir_all(assets.join("volumes")).unwrap();
    std::fs::write(assets.join("volumes/Late.ktx2"), b"volume").unwrap();
    crate::assets::set_project_root(Some(assets));
    let mut world = plain();
    let id = world.spawn(Object::empty());
    let hill = TerrainStamp {
        shape: TerrainStamp::IMAGE,
        image: "asset://volumes/Late.ktx2".into(),
        size: Vec3::new(8.0, 2.0, 8.0),
        ..TerrainStamp::default()
    };
    world
        .instances_mut()
        .add_builtin(id, BuiltinComponent::TerrainStamp(hill))
        .unwrap();
    let width = |world: &World| match &world.terrain().unwrap().field.features()[0].kind {
        FeatureKind::Stamp(stamp) => stamp.picture.width(),
        _ => panic!("not a stamp"),
    };
    world.sync_ground_features();
    assert_eq!(width(&world), 0);

    let mut made = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_fn(4, 4, |x, _| image::Luma([x as u8 * 50]))
        .write_to(&mut made, image::ImageFormat::Png)
        .unwrap();
    *LATE.lock().unwrap() = Some(made.into_inner());
    crate::assets::note_made();
    world.sync_ground_features();
    assert_eq!(width(&world), 4);
}

#[test]
fn many_terrain_stamps_settle() {
    let _root = PROJECT_ROOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    use crate::instance::object::TerrainStamp;
    use asterune_core_types::terrain::features::FeatureKind;
    let assets = asterune_testkit::scratch("many-terrain-stamps");
    std::fs::create_dir_all(assets.join("Images")).unwrap();
    crate::assets::set_project_root(Some(assets.clone()));
    let mut world = plain();
    for index in 0..40u8 {
        image::GrayImage::from_fn(4, 4, |x, _| image::Luma([index + x as u8 * 50]))
            .save(assets.join(format!("Images/hill{index}.png")))
            .unwrap();
        let id = world.spawn(Object::empty().at(Vec3::new(f32::from(index) * 3.0, 0.0, 0.0)));
        let hill = TerrainStamp {
            shape: TerrainStamp::IMAGE,
            image: format!("asset://Images/hill{index}.png"),
            size: Vec3::new(8.0, 2.0, 8.0),
            ..TerrainStamp::default()
        };
        world
            .instances_mut()
            .add_builtin(id, BuiltinComponent::TerrainStamp(hill))
            .unwrap();
    }
    world.sync_ground_features();
    let laid = |world: &World| world.terrain().unwrap().field.revision();
    let first = laid(&world);
    let features = world.terrain().unwrap().field.features();
    assert_eq!(features.len(), 40);
    let read = |kind: &FeatureKind| matches!(kind, FeatureKind::Stamp(stamp) if stamp.picture.width() == 4);
    assert!(features.iter().all(|feature| read(&feature.kind)));
    for _ in 0..2 {
        world.sync_ground_features();
        assert_eq!(laid(&world), first);
    }
}
