use asterune_mesh_import::scene::Primitive;
use asterune_mesh_import::{ImportOptions, SourceFormat, plan, read_bytes};

use super::*;
use asterune_runtime::animation;
use asterune_runtime::animation::{Clip, RigSkeleton};
use asterune_runtime::datamodel::{DataModel, RuntimeContext};
use asterune_runtime::enums::MATERIAL_PLASTIC;

const CUBE: &str = "\
o Crate
v -0.5 -0.5 -0.5
v 0.5 -0.5 -0.5
v 0.5 0.5 -0.5
v -0.5 0.5 -0.5
v -0.5 -0.5 0.5
v 0.5 -0.5 0.5
v 0.5 0.5 0.5
v -0.5 0.5 0.5
f 1 4 3 2
f 5 6 7 8
f 1 2 6 5
f 2 3 7 6
f 3 4 8 7
f 4 1 5 8
";

fn cube_plan() -> asterune_mesh_import::ImportPlan {
    let scene = read_bytes(CUBE.as_bytes(), SourceFormat::Obj, None, "Crate").expect("reads");
    plan::plan(&scene, &ImportOptions::default()).expect("plans")
}

fn only_child(arena: &InstanceArena, id: InstanceId) -> InstanceId {
    let [only] = arena.child_ids(id)[..] else {
        panic!("one thing in it");
    };
    only
}

#[test]
fn transmissive_imports_do_not_occlude_as_opaque_parts() {
    let mut plan = cube_plan();
    let part = plan.root.children[0].part.as_mut().unwrap();
    part.surface = Some(asterune_mesh_import::scene::ImportedMaterial {
        transmission: 1.0,
        ..Default::default()
    });
    let mut model = DataModel::new(RuntimeContext::Studio);
    let into = model.find_service("World").unwrap();
    let grafted = graft_plan(&mut model.instances, &plan, into, Pose::IDENTITY).unwrap();
    let look = model
        .instances
        .object(only_child(&model.instances, grafted.root))
        .and_then(|object| object.renderable.clone())
        .expect("a drawn Object");
    assert!(
        !look.cast_shadow,
        "the CPU sky grid must let light through glass"
    );
    assert_eq!(
        look.transparency, 0.0,
        "coverage and transmission are separate"
    );
}

#[test]
fn cube_grafts_as_geometry_part_in_group() {
    let mut model = DataModel::new(RuntimeContext::Studio);
    let world_root = model
        .find_service("World")
        .expect("a DataModel has a world");
    let grafted = graft(
        &mut model.instances,
        &cube_plan().root,
        world_root,
        Pose::IDENTITY,
    )
    .expect("grafts");
    assert_eq!(grafted.parts, 1);

    let group = model.instances.object(grafted.root).expect("the group");
    assert!(group.geometry.is_none() && group.collider.is_none());
    let node = model
        .instances
        .get(only_child(&model.instances, grafted.root))
        .expect("the part");
    assert_eq!(node.class, ClassId::Object);
    assert_eq!(node.name, "Crate");
    let InstanceComponent::Object(object) = &node.component else {
        panic!("the graft made something that is not an Object");
    };
    let geometry = object
        .geometry
        .as_ref()
        .and_then(|geometry| geometry.source.mesh())
        .expect("a mesh");
    assert_eq!(geometry.mesh().face_count(), 6);
    assert!(object.body.is_none(), "anchored");
    let collider = object.collider.as_ref().expect("it collides");
    assert!(!collider.sensor && collider.can_query);
    let look = object.renderable.as_ref().expect("it is drawn");
    assert!(look.cast_shadow);
    assert_eq!(look.material, MATERIAL_PLASTIC);
}

#[test]
fn graft_places_groups_at_file_origins() {
    let hung = CUBE.replace("v -0.5", "v 0.0").replace("v 0.5", "v 1.0");
    let mut scene = read_bytes(hung.as_bytes(), SourceFormat::Obj, None, "Door").expect("reads");
    scene.nodes[0].transform = glam::Mat4::from_translation(Vec3::X);
    let plan = plan::plan(&scene, &ImportOptions::default()).expect("plans");
    let mut model = DataModel::new(RuntimeContext::Studio);
    let arena = &mut model.instances;
    let world = arena.iter().find(|n| n.class == ClassId::World).unwrap().id;
    let room = arena.allocate(
        ClassId::Object,
        "Room",
        InstanceComponent::Object(ObjectComponent::default()),
    );
    arena.set_parent(room, Some(world)).unwrap();
    arena.set_world_frame(room, Pose::new(Vec3::new(0.0, 0.0, 9.0), Quat::IDENTITY));

    let up = Vec3::Y * 25.0;
    let top = graft(arena, &plan.root, room, Pose::at(up))
        .expect("grafts")
        .root;
    let hinge = only_child(arena, top);
    let door = only_child(arena, hinge);
    let at = |arena: &InstanceArena, id| arena.world_pose(id).unwrap().position;
    assert!(at(arena, top).abs_diff_eq(up, 1e-4), "{}", at(arena, top));
    assert!(at(arena, hinge).abs_diff_eq(up + Vec3::X, 1e-4));
    assert!(at(arena, door).abs_diff_eq(up + Vec3::X * 1.5, 1e-4));

    let half = Quat::from_rotation_y(std::f32::consts::PI);
    arena.set_world_frame(hinge, Pose::new(up + Vec3::X, half));
    assert!(at(arena, door).abs_diff_eq(up + Vec3::X * 0.5, 1e-4));
}

fn arm_scene() -> asterune_mesh_import::scene::ImportedScene {
    use asterune_mesh_import::scene::{ImportedMesh, ImportedNode, ImportedScene, ImportedSkin};

    let mut positions = Vec::new();
    let mut indices = Vec::new();
    let mut joints = Vec::new();
    let mut weights = Vec::new();
    for (slot, offset) in [(0u16, 0.0f32), (1, 1.0)] {
        let corners = [
            [0.0, -0.5, -0.5],
            [1.0, -0.5, -0.5],
            [1.0, 0.5, -0.5],
            [0.0, 0.5, -0.5],
            [0.0, -0.5, 0.5],
            [1.0, -0.5, 0.5],
            [1.0, 0.5, 0.5],
            [0.0, 0.5, 0.5],
        ];
        let base = positions.len() as u32;
        for corner in corners {
            positions.push(glam::Vec3::new(corner[0] + offset, corner[1], corner[2]));
            joints.push([slot, 0, 0, 0]);
            weights.push([1.0f32, 0.0, 0.0, 0.0]);
        }
        for quad in [
            [0u32, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ] {
            for triangle in [[quad[0], quad[1], quad[2]], [quad[0], quad[2], quad[3]]] {
                indices.extend(triangle.iter().map(|index| base + index));
            }
        }
    }

    let mut scene = ImportedScene::new("Arm", SourceFormat::Glb);
    scene.meshes.push(ImportedMesh {
        name: "Arm".to_owned(),
        primitives: vec![Primitive {
            positions,
            indices,
            joints,
            weights,
            ..Default::default()
        }],
    });
    scene.nodes.push(ImportedNode {
        name: "Arm".to_owned(),
        transform: glam::Mat4::IDENTITY,
        mesh: Some(0),
        skin: Some(0),
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.nodes.push(ImportedNode {
        name: "Upper".to_owned(),
        transform: glam::Mat4::IDENTITY,
        mesh: None,
        skin: None,
        morph_weights: Vec::new(),
        children: vec![2],
    });
    scene.nodes.push(ImportedNode {
        name: "Lower".to_owned(),
        transform: glam::Mat4::from_translation(glam::Vec3::X),
        mesh: None,
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.roots = vec![0, 1];
    scene.skins.push(ImportedSkin {
        name: "Armature".to_owned(),
        joints: vec![1, 2],
        inverse_bind: vec![
            glam::Mat4::IDENTITY,
            glam::Mat4::from_translation(-glam::Vec3::X),
        ],
    });
    scene
}

#[test]
fn rigged_model_grafts_as_readable_rig() {
    let scene = arm_scene();
    let plan = plan::plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(plan.report.bones, 2);

    let mut model = DataModel::new(RuntimeContext::Studio);
    let world_root = model.find_service("World").expect("World");
    let grafted =
        graft_plan(&mut model.instances, &plan, world_root, Pose::IDENTITY).expect("grafts");

    let skeleton = RigSkeleton::from_arena(&model.instances, grafted.root);
    assert_eq!(skeleton.joints.len(), 1, "one bone hangs off another");
    assert_eq!(skeleton.root_name, "Upper");
    let joint = skeleton.joint_by_track("Lower").expect("the second bone");
    assert_eq!(joint.part0_name, "Upper");

    for (id, position, rotation) in skeleton.pose(&std::collections::BTreeMap::new(), None) {
        let authored = skeleton.parts.get(&id).expect("a part of the rig");
        assert!(
            (position - authored.position).length() < 1e-3,
            "{} rests at {position:?} rather than {:?}",
            authored.name,
            authored.position
        );
        assert!(rotation.angle_between(authored.rotation).abs() < 1e-3);
    }

    let elbow = joint.c0.0 + skeleton.parts[&joint.object0].position;
    assert!(
        (elbow.x - 1.0).abs() < 1e-2,
        "the joint pivots at {elbow:?}"
    );
}

#[test]
fn imported_skin_follows_bones() {
    let plan = plan::plan(&arm_scene(), &ImportOptions::default()).expect("plans");
    let mut world = asterune_runtime::World::new();
    let world_root = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .expect("World");
    let offset = Vec3::new(3.0, 1.0, -2.0);
    let grafted =
        graft_plan(world.instances_mut(), &plan, world_root, Pose::at(offset)).expect("grafts");
    let named = |arena: &InstanceArena, name: &str| {
        arena
            .descendants(grafted.root)
            .into_iter()
            .find(|id| arena.object(*id).is_some() && arena.get(*id).unwrap().name == name)
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let mesh = named(world.instances(), "Arm");
    let lower = named(world.instances(), "Lower");
    for bone in [named(world.instances(), "Upper"), lower] {
        let object = world.object(bone).unwrap();
        assert!(object.renderable.is_none() && object.collider.is_some());
    }

    let frame = world.world_pose(mesh).unwrap();
    let points = |world: &asterune_runtime::World| -> Vec<Vec3> {
        let count = world
            .object(mesh)
            .and_then(|object| object.geometry.as_ref()?.source.mesh())
            .unwrap()
            .mesh()
            .positions
            .len();
        (0..count)
            .map(|slot| frame.position + world.posed_vertex(mesh, slot).unwrap() - offset)
            .collect()
    };
    let rest = points(&world);
    let (low, high) = rest.iter().fold((Vec3::MAX, Vec3::MIN), |(low, high), at| {
        (low.min(*at), high.max(*at))
    });
    assert!(low.abs_diff_eq(Vec3::new(0.0, -0.5, -0.5), 1e-3), "{low}");
    assert!(high.abs_diff_eq(Vec3::new(2.0, 0.5, 0.5), 1e-3), "{high}");

    let mut pose = world.world_pose(lower).unwrap();
    pose.position.y += 2.0;
    world.instances_mut().set_world_frame(lower, pose);
    for (now, was) in points(&world).iter().zip(&rest) {
        let lifted = *now - *was;
        let wanted = if was.x > 1.5 {
            Vec3::Y * 2.0
        } else {
            Vec3::ZERO
        };
        if (was.x - 1.0).abs() > 0.5 {
            assert!(lifted.abs_diff_eq(wanted, 1e-3), "{was}: {lifted}");
        }
    }
}

#[test]
fn animated_rigs_import_clips() {
    use asterune_mesh_import::scene::{
        ChannelPath, ImportedAnimation, ImportedChannel, Interpolation,
    };
    let mut scene = arm_scene();
    let quarter = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    scene.animations.push(ImportedAnimation {
        name: "Reach".to_owned(),
        channels: vec![
            ImportedChannel {
                node: 1,
                path: ChannelPath::Translation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 1.0],
                values: vec![[0.0; 4], [0.0, 1.0, 0.0, 0.0]],
            },
            ImportedChannel {
                node: 2,
                path: ChannelPath::Rotation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 1.0],
                values: vec![[0.0, 0.0, 0.0, 1.0], quarter.to_array()],
            },
        ],
    });
    let plan = plan::plan(&scene, &ImportOptions::default()).expect("plans");
    let mut model = DataModel::new(RuntimeContext::Studio);
    let world_root = model.find_service("World").expect("World");
    let grafted =
        graft_plan(&mut model.instances, &plan, world_root, Pose::IDENTITY).expect("grafts");
    assert_eq!(grafted.clips.len(), 1);

    let skeleton = RigSkeleton::from_arena(&model.instances, grafted.root);
    assert_eq!(skeleton.root_name, IMPORTED_ROOT);
    assert_eq!(skeleton.joints.len(), 2);
    let clip = Clip::from_arena(&model.instances, grafted.clips[0]).expect("a clip");
    assert_eq!(clip.name, "Reach");
    assert!((clip.length() - 1.0).abs() < 1e-4);
    assert!(clip.track("Upper").is_some() && clip.track("Lower").is_some());

    let rest: std::collections::BTreeMap<_, _> = skeleton
        .pose(&Default::default(), None)
        .into_iter()
        .map(|(id, position, rotation)| (skeleton.parts[&id].name.clone(), (position, rotation)))
        .collect();
    let posed: std::collections::BTreeMap<_, _> = skeleton
        .pose(&animation::joint_transforms(&clip, 1.0), None)
        .into_iter()
        .map(|(id, position, rotation)| (skeleton.parts[&id].name.clone(), (position, rotation)))
        .collect();
    let metre = 1.0;
    let rise = posed["Upper"].0 - rest["Upper"].0;
    assert!(
        (rise - Vec3::Y * metre).length() < 1e-2,
        "the upper bone rose a metre: {rise:?}"
    );
    let turn = posed["Lower"].1 * rest["Lower"].1.inverse();
    assert!(
        (turn.to_axis_angle().1 - std::f32::consts::FRAC_PI_2).abs() < 1e-2,
        "the lower bone turned a quarter: {:?}",
        turn.to_axis_angle()
    );
}

#[test]
fn multi_material_import_creates_model_of_parts() {
    let text = format!("{CUBE}usemtl Glass\nv 2 2 2\nv 3 2 2\nv 3 3 2\nv 2 3 2\nf 9 10 11 12\n");
    let scene = read_bytes(text.as_bytes(), SourceFormat::Obj, None, "Crate").expect("reads");
    let plan = plan::plan(&scene, &ImportOptions::default()).expect("plans");
    let mut model = DataModel::new(RuntimeContext::Studio);
    let world_root = model.find_service("World").expect("World");
    let grafted =
        graft(&mut model.instances, &plan.root, world_root, Pose::IDENTITY).expect("grafts");

    assert_eq!(grafted.parts, 2);
    assert_eq!(
        model.instances.get(grafted.root).expect("root").class,
        ClassId::Object
    );
    let children = model.instances.child_ids(grafted.root).to_vec();
    assert_eq!(children.len(), 2);
    for child in children {
        let node = model.instances.get(child).expect("a child");
        assert_eq!(node.class, ClassId::Object);
    }
}

#[test]
fn sun_clock_matches_requested_direction() {
    for toward in [
        Vec3::new(0.0, 0.876, 0.482),
        Vec3::new(0.52, 0.48, -0.71),
        Vec3::new(-0.3, 0.2, 0.1),
    ] {
        let (clock, latitude) = super::sun_clock(toward).expect("a valid direction");
        let back = asterune_runtime::world::sun_direction(clock, latitude);
        assert!(
            (back - toward.normalize()).length() < 1e-4,
            "{toward} -> {clock} h, {latitude}° -> {back}"
        );
    }
    for clock in 0..24 {
        for latitude in [-90.0, -45.0, 0.0, 45.0, 90.0] {
            let toward = asterune_runtime::world::sun_direction(clock as f32, latitude);
            let (solved_clock, solved_latitude) = super::sun_clock(toward).unwrap();
            let solved = asterune_runtime::world::sun_direction(solved_clock, solved_latitude);
            assert!(
                (solved - toward).length() < 1e-5,
                "{clock}, {latitude}: {solved} vs {toward}"
            );
        }
    }
    assert!(super::sun_clock(Vec3::ZERO).is_none());
    assert!(super::sun_clock(Vec3::splat(f32::NAN)).is_none());
}

#[test]
fn imported_sun_keeps_shadow_setting() {
    let mut plan = cube_plan();
    let mut model = DataModel::new(RuntimeContext::Studio);
    let world = model.find_service("World").unwrap();
    let id = model.instances.allocate(
        asterune_runtime::instance::ClassId::Environment,
        "Environment",
        InstanceComponent::Environment(Default::default()),
    );
    model.instances.set_parent(id, Some(world)).unwrap();
    for shadows in [false, true] {
        plan.sun = Some(asterune_mesh_import::PlanSun {
            direction: Vec3::new(0.3, 0.8, -0.5).normalize(),
            color: [1.0; 3],
            shadows,
        });
        assert!(apply_scene_lighting(&mut model.instances, &plan));
        let InstanceComponent::Environment(service) = &model.instances.get(id).unwrap().component
        else {
            panic!("Lighting");
        };
        assert_eq!(service.record.global_shadows, shadows);
    }
}

#[test]
fn morph_targets_deform_imported_object() {
    let mut scene = read_bytes(CUBE.as_bytes(), SourceFormat::Obj, None, "Crate").expect("reads");
    let primitive = &mut scene.meshes[0].primitives[0];
    let deltas = primitive
        .positions
        .iter()
        .map(|at| if at.y > 0.0 { Vec3::Y } else { Vec3::ZERO })
        .collect();
    primitive.morphs = vec![asterune_mesh_import::scene::ImportedMorph {
        name: "Tall".to_owned(),
        deltas,
        weight: 0.5,
    }];
    let options = ImportOptions {
        up: Some(asterune_mesh_import::UpAxis::Y),
        ..Default::default()
    };
    let plan = plan::plan(&scene, &options).expect("plans");
    let mut world = asterune_runtime::World::new();
    let root = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .expect("World");
    let grafted = graft_plan(world.instances_mut(), &plan, root, Pose::IDENTITY).expect("grafts");
    let drawn = only_child(world.instances(), grafted.root);
    let count = plan.root.children[0]
        .part
        .as_ref()
        .unwrap()
        .mesh
        .positions
        .len();
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for slot in 0..count {
        let y = world.posed_vertex(drawn, slot).unwrap().y;
        (low, high) = (low.min(y), high.max(y));
    }
    assert!(
        (high - low - 1.5).abs() < 1e-4,
        "half of a metre taller: {low}..{high}"
    );
}
