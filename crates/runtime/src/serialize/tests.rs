use glam::{Quat, Vec3};

use super::{
    instance_ids, load_astx, load_astx_numbered, load_binary, save_astx, save_astx_subtree,
    save_binary, save_binary_filtered,
};
use crate::datamodel::RuntimeContext;
use crate::enums::{EXECUTION_MODE_PARALLEL, LIGHTING_STYLE_REALISTIC, MATERIALS};
use crate::gui::{GuiObjectComponent, GuiObjectKind};
use crate::instance::object::{
    Animator, BuiltinComponent, ComponentKind, ObjectComponent, Trigger,
};
use crate::instance::{
    CameraComponent, ClassId, DEFAULT_VIEW_DISTANCE, FaceAppearanceComponent, GuiLayerComponent,
    InstanceArena, InstanceComponent, InstanceNode, JointComponent, JointKind, PostEffectComponent,
    SaveFilter, ScriptComponent, SkyComponent,
};
use crate::place::PLACE_FORMAT_VERSION;
use crate::world::World;
use crate::world_api::{Color, Material, Object, Transform};
use crate::{PhysicalProperties, enums, place, serialize};

pub(super) fn sample_world() -> (World, u64) {
    let mut world = World::new();
    let world_root = world.world_root_id();

    let hero = world.spawn(
        Object::block()
            .named("Hero")
            .size(Vec3::new(4.0, 1.2, 8.0))
            .material(Material::from_index(5))
            .anchored()
            .ghost()
            .transparency(0.4)
            .reflectance(0.25)
            .color(Color::new(0.1, 0.2, 0.3))
            .transform(Transform::new(
                Vec3::new(1.5, 2.25, -3.75),
                Quat::from_rotation_y(0.9).normalize(),
            )),
    );

    let spawn = world.spawn(
        Object::block()
            .anchored()
            .with(BuiltinComponent::Trigger(Trigger::default()))
            .named("Checkpoint"),
    );
    world
        .edit_builtin(spawn, ComponentKind::Trigger, "Trigger.Below", |object| {
            object.trigger_mut().unwrap().below = true
        })
        .unwrap();
    world
        .edit_builtin(
            spawn,
            ComponentKind::Collider,
            "Collider.CustomPhysicalProperties",
            |object| {
                object.collider.as_mut().unwrap().custom_physical_properties =
                    Some(PhysicalProperties::custom(2500.0, 0.4, 0.3, 1.0, 2.0));
            },
        )
        .unwrap();

    let model = world.spawn(Object::empty().named("Stage"));
    world
        .add_builtin(
            model,
            BuiltinComponent::Animator(Animator {
                skeleton_root: Some(hero),
                ..Animator::default()
            }),
        )
        .unwrap();
    let arena = world.instances_mut();

    let mut joint = JointComponent::new(JointKind::Motor6D);
    joint.object0 = Some(hero);
    joint.object1 = Some(spawn);
    joint.c0_position = Vec3::new(0.0, 1.25, 0.0);
    joint.c1_rotation = Quat::from_rotation_x(0.35);
    joint.desired_angle = 0.75;
    joint.max_velocity = 2.5;
    joint.transform_position = Vec3::new(0.1, 0.2, 0.3);
    let motor = arena.allocate(
        ClassId::Motor6D,
        "StageMotor",
        InstanceComponent::Joint(joint),
    );
    arena.set_parent(motor, Some(model)).unwrap();

    let lift = arena.allocate(ClassId::AlignPosition, "Lift", InstanceComponent::None);
    arena.set_parent(lift, Some(hero)).unwrap();

    let rocket = arena.allocate(ClassId::LinearVelocity, "Homing", InstanceComponent::None);
    arena.set_parent(rocket, Some(hero)).unwrap();

    arena
        .set_attribute(model, "Speed", crate::reflection::Variant::Float(16.5))
        .unwrap();
    let object = arena.allocate(
        ClassId::Weld,
        "Target",
        InstanceComponent::PartLink(crate::instance::PartLinkComponent {
            kind: crate::instance::PartLinkKind::Weld,
            object0: Some(hero),
            object1: None,
            enabled: true,
            captured: None,
        }),
    );
    arena.set_parent(object, Some(model)).unwrap();

    let decal = arena.allocate(
        ClassId::Decal,
        "Face",
        InstanceComponent::FaceAppearance(FaceAppearanceComponent {
            texture: "astassetid://12345".into(),
            face: 2,
            transparency: 0.5,
            metres_per_tile_u: 2.0,
            metres_per_tile_v: 2.0,
            tiled: false,
        }),
    );
    arena.set_parent(decal, Some(hero)).unwrap();

    let arena = world.instances_mut();
    let lighting = arena.allocate(
        ClassId::Environment,
        "Environment",
        InstanceComponent::Environment(Default::default()),
    );
    arena.set_parent(lighting, Some(world_root)).unwrap();
    {
        use crate::instance::object::BuiltinComponent;
        use crate::instance::{Environment, EnvironmentComponent};
        let environment =
            |value| BuiltinComponent::Environment(Box::new(EnvironmentComponent::new(value)));
        arena
            .add_builtin(
                lighting,
                environment(Environment::Sky(SkyComponent {
                    star_count: 1234,
                    celestial_bodies_shown: false,
                    ..SkyComponent::default()
                })),
            )
            .unwrap();
        arena
            .add_builtin(
                lighting,
                environment(Environment::Post(PostEffectComponent::ColorCorrection {
                    enabled: true,
                    brightness: 0.1,
                    contrast: 0.4,
                    saturation: -0.25,
                    tint: [0.2, 0.3, 0.4],
                })),
            )
            .unwrap();
    }

    let gui = arena.allocate(
        ClassId::ScreenGui,
        "Hud",
        InstanceComponent::GuiLayer(GuiLayerComponent {
            enabled: false,
            ..GuiLayerComponent::default()
        }),
    );
    arena.set_parent(gui, Some(world_root)).unwrap();
    let mut button = GuiObjectComponent::new(GuiObjectKind::TextButton);
    button.z_index = 7;
    button.background_transparency = 0.2;
    if let Some(text) = button.text.as_mut() {
        text.text = "Play".into();
    }
    let btn = arena.allocate(
        ClassId::TextButton,
        "Play",
        InstanceComponent::GuiObject(button),
    );
    arena.set_parent(btn, Some(gui)).unwrap();

    (world, hero)
}

fn find<'a>(arena: &'a InstanceArena, name: &str) -> &'a InstanceNode {
    arena
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("instance {name} not found"))
}

fn assert_tree_survives(loaded: &InstanceArena) {
    loaded
        .check_invariants()
        .expect("a loaded arena is consistent");
    let hero = find(loaded, "Hero");
    let InstanceComponent::Object(part) = &hero.component else {
        panic!("Hero is not an Object");
    };
    let frame = loaded.world_pose(hero.id).unwrap();
    approx3(frame.position.to_array(), [1.5, 2.25, -3.75]);
    approx3(part.size().to_array(), [4.0, 1.2, 8.0]);
    let q = Quat::from_rotation_y(0.9).normalize();
    approx4(frame.rotation.to_array(), q.to_array());
    let look = part.renderable.as_ref().unwrap();
    assert_eq!(look.material, 5);
    assert!(part.body.is_none(), "anchored: no body");
    assert!(part.collider.as_ref().unwrap().sensor);
    approx(look.transparency, 0.4);
    approx(look.reflectance, 0.25);
    approx3(
        [look.color[0], look.color[1], look.color[2]],
        [0.1, 0.2, 0.3].map(crate::color::srgb_channel_to_linear),
    );

    let spawn = find(loaded, "Checkpoint");
    let InstanceComponent::Object(spawn_part) = &spawn.component else {
        panic!("Checkpoint is not an Object");
    };
    let custom = spawn_part
        .collider
        .as_ref()
        .unwrap()
        .custom_physical_properties
        .expect("custom physical properties lost");
    approx(custom.density, 2500.0);
    approx(custom.elasticity_weight, 2.0);
    let trigger = spawn_part.trigger().unwrap();
    assert!(trigger.enabled && trigger.below);

    let model = find(loaded, "Stage");
    let InstanceComponent::Object(model_component) = &model.component else {
        panic!("Stage is not an Object");
    };
    let primary = model_component
        .animator()
        .and_then(|rig| rig.skeleton_root)
        .expect("Animator ref lost");
    assert_eq!(loaded.get(primary).unwrap().name, "Hero");

    let motor = find(loaded, "StageMotor");
    let InstanceComponent::Joint(joint) = &motor.component else {
        panic!("StageMotor joint component lost");
    };
    assert_eq!(joint.kind, JointKind::Motor6D);
    assert_eq!(loaded.get(joint.object0.unwrap()).unwrap().name, "Hero");
    assert_eq!(
        loaded.get(joint.object1.unwrap()).unwrap().name,
        "Checkpoint"
    );
    approx3(joint.c0_position.to_array(), [0.0, 1.25, 0.0]);
    approx(joint.desired_angle, 0.75);
    approx(joint.max_velocity, 2.5);
    approx3(joint.transform_position.to_array(), [0.1, 0.2, 0.3]);

    assert_eq!(find(loaded, "Lift").class, ClassId::AlignPosition);
    assert_eq!(find(loaded, "Homing").class, ClassId::LinearVelocity);

    let model_id = find(loaded, "Target").parent.unwrap();
    assert!(matches!(
        loaded.attribute(model_id, "Speed"),
        Some(crate::reflection::Variant::Float(v)) if (*v - 16.5).abs() < 1e-9
    ));

    let object = find(loaded, "Target");
    let InstanceComponent::PartLink(link) = &object.component else {
        panic!("Target weld ref lost");
    };
    assert_eq!(loaded.get(link.object0.unwrap()).unwrap().name, "Hero");

    let decal = find(loaded, "Face");
    let InstanceComponent::FaceAppearance(face) = &decal.component else {
        panic!("Face is not a decal");
    };
    assert_eq!(face.texture, "astassetid://12345");
    assert_eq!(face.face, 2);
    approx(face.transparency, 0.5);

    let lighting = loaded
        .iter()
        .find(|node| node.class == ClassId::Environment)
        .expect("Lighting");
    let components = loaded
        .environment_components(lighting.id)
        .expect("Lighting's components");
    let sky_component = components.sky().expect("the Sky survives the trip");
    assert_eq!(sky_component.star_count, 1234);
    assert!(!sky_component.celestial_bodies_shown);
    let Some(PostEffectComponent::ColorCorrection {
        brightness,
        contrast,
        saturation,
        tint,
        ..
    }) = components.post_effects().next()
    else {
        panic!("the colour correction is lost");
    };
    approx(*brightness, 0.1);
    approx(*contrast, 0.4);
    approx(*saturation, -0.25);
    approx3(*tint, [0.2, 0.3, 0.4]);

    let button = find(loaded, "Play");
    let InstanceComponent::GuiObject(gui) = &button.component else {
        panic!("Play is not a gui object");
    };
    assert_eq!(gui.z_index, 7);
    approx(gui.background_transparency, 0.2);
    assert_eq!(gui.text.as_ref().unwrap().text, "Play");

    let hud = find(loaded, "Hud");
    assert_eq!(loaded.get(button.parent.unwrap()).unwrap().name, "Hud");
    assert_eq!(hud.class, ClassId::ScreenGui);
    assert_eq!(loaded.get(decal.parent.unwrap()).unwrap().name, "Hero");
}

#[test]
fn part_properties_interned_and_round_trip() {
    let mut world = World::new();
    let world_root = world.world_root_id();
    let concrete = MATERIALS
        .iter()
        .position(|(name, _)| *name == "Concrete")
        .expect("Concrete") as u8;
    let wall = world.spawn(
        Object::block()
            .named("Wall")
            .material(Material::from_index(concrete)),
    );
    world.set_instance_parent(wall, Some(world_root));
    let object = world.object_mut(wall).unwrap();
    object.renderable.as_mut().unwrap().material_asset = Some("asset://Materials/Weathered".into());
    object.collider.as_mut().unwrap().collision_group = Some("Scenery".into());

    let loaded = load_binary(&save_binary(world.instances())).expect("binary load");
    let node = loaded
        .iter()
        .find(|node| node.name == "Wall")
        .expect("the wall came back");
    let InstanceComponent::Object(part) = &node.component else {
        panic!("still an Object");
    };
    let look = part.renderable.as_ref().unwrap();
    assert_eq!(
        look.material_asset(),
        "asset://Materials/Weathered",
        "the project material survived the round trip"
    );
    assert_eq!(
        part.collider.as_ref().unwrap().collision_group_name(),
        "Scenery"
    );
    assert_eq!(
        enums::material_name(look.material),
        "Concrete",
        "and so did the material it goes with"
    );
}

#[test]
fn adjacent_custom_mask_preserves_default_visibility() {
    let mut world = World::new();
    let world_root = world.world_root_id();
    for (name, mask) in [("Plain", 1), ("Marker", 2)] {
        let id = world.spawn(Object::block().named(name));
        world
            .object_mut(id)
            .unwrap()
            .renderable
            .as_mut()
            .unwrap()
            .visibility_mask = mask;
        world.set_instance_parent(id, Some(world_root));
        world.node_mut(id).unwrap().name = name.into();
    }
    let loaded = load_binary(&save_binary(world.instances())).expect("binary load");
    let mask = |name: &str| match &loaded
        .iter()
        .find(|node| node.name == name)
        .unwrap()
        .component
    {
        InstanceComponent::Object(part) => part.renderable.as_ref().unwrap().visibility_mask,
        _ => panic!("{name} is a part"),
    };
    assert_eq!(mask("Marker"), 2);
    assert_eq!(
        mask("Plain"),
        1,
        "a part saved without the property is not given the column's zero"
    );
}

#[test]
fn bare_object_round_trips_beside_shaped_object() {
    let mut world = World::new();
    let shaped = world.spawn(Object::block().named("Shaped"));
    assert!(world.instances_mut().scale_object_to(shaped, 2.0));
    let bare = world.spawn(Object::empty().named("Bare"));
    let arena = world.instances();
    let kinds = |loaded: &InstanceArena, name: &str| -> Vec<ComponentKind> {
        let node = loaded.iter().find(|node| node.name == name).unwrap();
        loaded.object(node.id).unwrap().kinds().collect()
    };
    let scale = |loaded: &InstanceArena, name: &str| {
        let node = loaded.iter().find(|node| node.name == name).unwrap();
        loaded.object(node.id).unwrap().scale
    };
    let expected = kinds(arena, "Shaped");
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        assert!(
            kinds(&loaded, "Bare").is_empty(),
            "{format}: the bare Object gained components"
        );
        assert_eq!(kinds(&loaded, "Shaped"), expected, "{format}");
        assert_eq!(scale(&loaded, "Bare"), 1.0, "{format}: an unscaled Object");
        assert_eq!(scale(&loaded, "Shaped"), 2.0, "{format}");
    }
    let _ = (shaped, bare);
}

#[test]
fn body_follower_round_trips_world_position() {
    let mut world = World::new();
    let body = world.spawn(Object::block().named("Body").at(Vec3::new(10.0, 0.0, 0.0)));
    let follower = world.spawn(Object::empty().named("Follower"));
    world.set_instance_parent(follower, Some(body));
    let local =
        crate::instance::object::Pose::new(Vec3::new(1.0, 2.0, 3.0), Quat::from_rotation_y(0.5));
    assert!(world.instances_mut().set_local_frame(follower, local));
    let arena = world.instances();
    let expected = arena.world_pose(follower).unwrap();
    assert!(
        expected
            .position
            .abs_diff_eq(Vec3::new(11.0, 2.0, 3.0), 1e-4)
    );
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let id = loaded
            .iter()
            .find(|node| node.name == "Follower")
            .unwrap()
            .id;
        let got = loaded.world_pose(id).unwrap();
        assert!(
            got.position.abs_diff_eq(expected.position, 1e-4)
                && got.rotation.abs_diff_eq(expected.rotation, 1e-4),
            "{format}: {got:?} vs {expected:?}"
        );
    }
}

#[test]
fn binary_round_trip_preserves_tree() {
    let (world, _) = sample_world();
    let bytes = save_binary(world.instances());
    let loaded = load_binary(&bytes).expect("binary load");
    assert_node_count(world.instances(), &loaded);
    assert_tree_survives(&loaded);
}

#[test]
fn binary_rejects_other_format_versions() {
    let (world, _) = sample_world();
    let bytes = save_binary(world.instances());
    assert_eq!(&bytes[bytes.len() - 8..], b"DONE\0\0\0\0");
    let mut other = bytes.clone();
    other[0] = other[0].wrapping_add(1);
    assert!(matches!(
        load_binary(&other),
        Err(super::BinaryError::UnsupportedVersion(_))
    ));
}

#[test]
fn save_filter_excludes_services() {
    let (world, _) = sample_world();
    let arena = world.instances();

    let all = load_binary(&save_binary_filtered(arena, SaveFilter::SaveAll)).unwrap();
    let world_only = load_binary(&save_binary_filtered(arena, SaveFilter::SaveWorld)).unwrap();
    assert!(count_class(&all, ClassId::Audio) >= count_class(&world_only, ClassId::Audio));
    assert_eq!(count_class(&world_only, ClassId::World), 0);
    assert!(count_class(&all, ClassId::World) >= 1);

    assert_eq!(
        count_class(&world_only, ClassId::Object),
        count_class(&all, ClassId::Object)
    );
}

#[test]
fn prompt_service_settings_are_editable_and_survive_every_format() {
    use crate::datamodel::DataModel;
    use crate::reflection::{Variant, slots, write};

    let mut model = DataModel::new(RuntimeContext::Studio);
    let service = model.get_service(ClassId::Prompts).unwrap();
    for name in ["Enabled", "MaxPromptsVisible"] {
        assert!(
            slots(&model.instances, service)
                .iter()
                .any(|slot| slot.name == name && slot.writable()),
            "the service exposes an editable {name}"
        );
    }
    write(
        &mut model.instances,
        service,
        "Enabled",
        Variant::Bool(false),
    )
    .unwrap();
    write(
        &mut model.instances,
        service,
        "MaxPromptsVisible",
        Variant::Int(9),
    )
    .unwrap();

    let arena = &model.instances;
    for (format, loaded) in [
        ("astx", load_astx(&save_astx(arena).unwrap()).unwrap()),
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let node = loaded
            .iter()
            .find(|node| node.class == ClassId::Prompts)
            .expect("the service survives");
        let InstanceComponent::Prompts(settings) = &node.component else {
            panic!("{format} did not restore the service's component");
        };
        assert!(!settings.enabled, "{format} reset Enabled");
        assert_eq!(settings.max_prompts_visible, 9, "{format} reset the limit");
    }
}

#[test]
fn prompt_service_reads_keep_defaults_and_normalize_negative_limits() {
    use crate::serialize::props::{PropRecord, PropVal, from_prop_record};
    let registry = crate::reflection::ReflectionRegistry::standard();
    for (props, enabled, limit) in [
        (vec![], true, 4),
        (
            vec![
                ("Enabled", PropVal::Bool(false)),
                ("MaxPromptsVisible", PropVal::Int(-5)),
            ],
            false,
            0,
        ),
    ] {
        let record = PropRecord {
            id: 1,
            class: "Prompts".to_owned(),
            parent: None,
            props: props.into_iter().collect(),
        };
        let record = from_prop_record(record, registry).unwrap();
        let loaded = place::arena_from_records(vec![record]).unwrap();
        let node = loaded
            .iter()
            .find(|node| node.class == ClassId::Prompts)
            .unwrap();
        let InstanceComponent::Prompts(settings) = &node.component else {
            panic!("the read did not restore the service's component");
        };
        assert_eq!(settings.enabled, enabled);
        assert_eq!(settings.max_prompts_visible, limit);
    }
}

#[test]
fn subtree_saves_as_container() {
    let (world, _) = sample_world();
    let arena = world.instances();
    let hero = find(arena, "Hero").id;

    let loaded = load_astx(&save_astx_subtree(arena, hero).unwrap()).expect("subtree loads");

    let hero_again = find(&loaded, "Hero");
    assert_eq!(hero_again.parent, None, "the saved root is unparented");
    assert_eq!(
        count_class(&loaded, ClassId::World),
        0,
        "nothing above the root comes with it"
    );
    assert_eq!(
        count_class(&loaded, ClassId::Object),
        1,
        "and nothing beside it either"
    );
    let saved = world.object(hero).unwrap();
    let reloaded = match &hero_again.component {
        InstanceComponent::Object(part) => part,
        other => panic!("Hero came back as {other:?}"),
    };
    approx3(reloaded.size().to_array(), saved.size().to_array());
    approx3(
        loaded
            .world_pose(hero_again.id)
            .unwrap()
            .position
            .to_array(),
        world.world_pose(hero).unwrap().position.to_array(),
    );
}

#[test]
fn subtree_save_includes_children() {
    let (mut world, _) = sample_world();
    let world_root = world.world_root_id();
    let model = world.instances_mut().allocate(
        ClassId::Object,
        "Crate",
        InstanceComponent::Object(Default::default()),
    );
    world.set_instance_parent(model, Some(world_root));
    let lid = world.spawn(crate::world_api::Object::block());
    world.node_mut(lid).unwrap().name = "Lid".into();
    world.set_instance_parent(lid, Some(model));

    let arena = world.instances();
    let loaded = load_astx(&save_astx_subtree(arena, model).unwrap()).expect("subtree loads");

    assert_eq!(loaded.iter().count(), 2, "the model and its one child");
    let root = find(&loaded, "Crate");
    let child = find(&loaded, "Lid");
    assert_eq!(root.parent, None);
    assert_eq!(
        child.parent,
        Some(root.id),
        "the child stays under the root"
    );
}

#[test]
fn nested_follower_saved_alone_keeps_world_frame() {
    use crate::instance::object::{ObjectComponent, Pose};
    let (mut world, _) = sample_world();
    let world_root = world.world_root_id();
    let parent = world.instances_mut().allocate(
        ClassId::Object,
        "Group",
        InstanceComponent::Object(ObjectComponent::at(Pose::at(glam::Vec3::new(
            100.0, 0.0, 0.0,
        )))),
    );
    world.set_instance_parent(parent, Some(world_root));
    let child = world.instances_mut().allocate(
        ClassId::Object,
        "Marker",
        InstanceComponent::Object(Default::default()),
    );
    world.set_instance_parent(child, Some(parent));
    world
        .instances_mut()
        .set_world_frame(child, Pose::at(glam::Vec3::new(103.0, 0.0, 0.0)));
    let loaded = load_astx(&save_astx_subtree(world.instances(), child).unwrap()).unwrap();
    let marker = find(&loaded, "Marker");
    let at = loaded.world_pose(marker.id).unwrap().position;
    assert!((at.x - 103.0).abs() < 1e-4, "reloaded at {at}");
}

#[test]
fn read_only_properties_not_serialized() {
    let (world, _) = sample_world();
    let bytes = save_binary(world.instances());
    let holds = |name: &[u8]| bytes.windows(name.len()).any(|window| window == name);
    assert!(!holds(b"AbsolutePosition"));
    assert!(!holds(b"AbsoluteSize"));
    assert!(holds(b"ZIndex"));
}

fn assert_node_count(original: &InstanceArena, loaded: &InstanceArena) {
    assert_eq!(
        original.iter().count(),
        loaded.iter().count(),
        "node count changed across round-trip"
    );
}

fn count_class(arena: &InstanceArena, class: ClassId) -> usize {
    arena.iter().filter(|n| n.class == class).count()
}

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-4, "expected {b}, got {a}");
}
fn approx3(a: [f32; 3], b: [f32; 3]) {
    for i in 0..3 {
        approx(a[i], b[i]);
    }
}
fn approx4(a: [f32; 4], b: [f32; 4]) {
    for i in 0..4 {
        approx(a[i], b[i]);
    }
}

#[test]
fn attributes_and_tags_round_trip_all_formats() {
    use crate::reflection::Variant;

    let mut arena = InstanceArena::new();
    let root = arena.allocate(ClassId::Folder, "Root", InstanceComponent::None);
    let tagged = arena.allocate(ClassId::Folder, "Tagged", InstanceComponent::None);
    arena.set_parent(tagged, Some(root)).unwrap();
    let bare = arena.allocate(ClassId::Folder, "Bare", InstanceComponent::None);
    arena.set_parent(bare, Some(root)).unwrap();

    arena
        .set_attribute(tagged, "Damage", Variant::Int(25))
        .unwrap();
    arena
        .set_attribute(tagged, "Label", Variant::String("spike".into()))
        .unwrap();
    arena
        .set_attribute(tagged, "Anchor", Variant::Vector3([1.0, 2.0, 3.0]))
        .unwrap();
    arena
        .set_attribute(tagged, "Lethal", Variant::Bool(true))
        .unwrap();
    arena.add_tag(tagged, "Lava").unwrap();
    arena.add_tag(tagged, "Hazard").unwrap();

    for reloaded in [
        load_binary(&save_binary(&arena)).unwrap(),
        place::load_place(&place::save_place(&arena).unwrap()).unwrap(),
    ] {
        let found = reloaded
            .iter()
            .find(|node| node.name == "Tagged")
            .expect("Tagged survived");
        assert_eq!(found.attributes.get("Damage"), Some(&Variant::Int(25)));
        assert_eq!(
            found.attributes.get("Label"),
            Some(&Variant::String("spike".into()))
        );
        assert_eq!(
            found.attributes.get("Anchor"),
            Some(&Variant::Vector3([1.0, 2.0, 3.0]))
        );
        assert_eq!(found.attributes.get("Lethal"), Some(&Variant::Bool(true)));
        assert_eq!(reloaded.tags(found.id), vec!["Hazard", "Lava"]);
        assert_eq!(reloaded.tagged("Lava"), vec![found.id]);

        let bare = reloaded
            .iter()
            .find(|node| node.name == "Bare")
            .expect("Bare survived");
        assert!(bare.attributes.is_empty());
        assert!(bare.tags.is_empty());
    }

    let json = place::save_place(&arena).unwrap();
    let reloaded = place::load_place(&json).unwrap();
    let found = reloaded.iter().find(|node| node.name == "Tagged").unwrap();
    assert_eq!(found.attributes.get("Damage"), Some(&Variant::Int(25)));
    assert_eq!(reloaded.tags(found.id), vec!["Hazard", "Lava"]);
}

#[test]
fn unique_id_round_trip() {
    use crate::serialize::save_astx;
    let mut arena = InstanceArena::new();
    let folder = arena.allocate(ClassId::Folder, "Code", InstanceComponent::None);
    let script = arena.allocate(
        ClassId::ModuleScript,
        "Config",
        InstanceComponent::Script(ScriptComponent {
            source: "return 1".into(),
            disabled: false,
            ..Default::default()
        }),
    );
    arena.set_parent(script, Some(folder)).unwrap();
    let identity = arena.ensure_unique_id(script).unwrap();
    assert_eq!(
        arena.ensure_unique_id(script),
        Some(identity),
        "asking twice is one identity"
    );

    let loaded = load_astx(&save_astx(&arena).unwrap()).unwrap();
    let config = find(&loaded, "Config");
    assert_eq!(config.unique_id, Some(identity));
    assert_eq!(find(&loaded, "Code").unique_id, None);
    assert_eq!(loaded.find_by_unique_id(identity), Some(config.id));

    let json = place::load_place(&place::save_place(&arena).unwrap()).unwrap();
    assert_eq!(
        find(&json, "Config").unique_id,
        Some(identity),
        "the JSON format carries it too"
    );

    let mut place = InstanceArena::new();
    let parent = place.allocate(ClassId::Folder, "Place", InstanceComponent::None);
    let kept = place
        .graft_subtree_keeping_identity(&loaded, find(&loaded, "Code").id, parent)
        .unwrap();
    let kept_script = place.find_first_child(kept, "Config", false).unwrap();
    assert_eq!(place.unique_id(kept_script), Some(identity));
    let pasted = place
        .graft_subtree(&loaded, find(&loaded, "Code").id, parent)
        .unwrap();
    let pasted_script = place.find_first_child(pasted, "Config", false).unwrap();
    assert_eq!(place.unique_id(pasted_script), None);
}

#[test]
fn numbered_load_keeps_client_ids() {
    let mut arena = InstanceArena::new();
    let folder = arena.allocate(ClassId::Folder, "Replicated", InstanceComponent::None);
    arena.use_client_ids();
    let local = arena.allocate(ClassId::Folder, "Local", InstanceComponent::None);
    arena.set_parent(local, Some(folder)).unwrap();
    assert_eq!(local, 1 << 52);

    let bytes = save_astx(&arena).unwrap();
    let kept = load_astx_numbered(&bytes, &instance_ids(&arena)).unwrap();
    assert_eq!(kept.get(local).unwrap().name, "Local");
    assert_eq!(kept.get(local).unwrap().parent, Some(folder));
    assert_eq!(kept.get(folder).unwrap().parent, None);
}

#[test]
fn place_load_rejects_parent_cycle() {
    let mut arena = InstanceArena::new();
    let outer = arena.allocate(ClassId::Folder, "Outer", InstanceComponent::None);
    arena.use_client_ids();
    let inner = arena.allocate(ClassId::Folder, "Inner", InstanceComponent::None);
    arena.set_parent(inner, Some(outer)).unwrap();
    let mut document: serde_json::Value =
        serde_json::from_str(&place::save_place(&arena).unwrap()).unwrap();
    for record in document["instances"].as_array_mut().unwrap() {
        if record["id"] == outer {
            record["parent"] = inner.into();
        }
    }

    let error = place::load_place(&document.to_string()).err();
    assert!(
        matches!(error, Some(place::PlaceError::InvalidParent { .. })),
        "{error:?}"
    );
}

#[test]
fn numbered_load_preserves_ids() {
    let mut arena = InstanceArena::new();
    let folder = arena.allocate(ClassId::Folder, "Room", InstanceComponent::None);
    let doomed = arena.allocate(ClassId::Folder, "Doomed", InstanceComponent::None);
    arena.set_parent(doomed, Some(folder)).unwrap();
    let target = arena.allocate(ClassId::Object, "Target", InstanceComponent::None);
    arena.set_parent(target, Some(folder)).unwrap();
    let pointer = arena.allocate(
        ClassId::Weld,
        "Pointer",
        InstanceComponent::PartLink(crate::instance::PartLinkComponent {
            kind: crate::instance::PartLinkKind::Weld,
            object0: Some(target),
            object1: None,
            enabled: true,
            captured: None,
        }),
    );
    arena.set_parent(pointer, Some(folder)).unwrap();
    arena.destroy(doomed).unwrap();
    let later = arena.allocate(ClassId::Folder, "Later", InstanceComponent::None);
    arena.set_parent(later, Some(folder)).unwrap();

    let before: Vec<(u64, String)> = arena
        .iter()
        .map(|node| (node.id, node.name.clone()))
        .collect();
    assert!(
        before.iter().any(|(id, _)| *id == later),
        "the arena has a gap where Doomed was: {before:?}"
    );

    let bytes = save_astx(&arena).unwrap();
    let renumbered = load_astx(&bytes).unwrap();
    assert_ne!(
        renumbered.iter().map(|node| node.id).collect::<Vec<_>>(),
        before.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
    );

    let kept = load_astx_numbered(&bytes, &instance_ids(&arena)).unwrap();
    assert_eq!(
        kept.iter()
            .map(|node| (node.id, node.name.clone()))
            .collect::<Vec<_>>(),
        before
    );
    assert_eq!(kept.get(later).unwrap().parent, Some(folder));
    assert_eq!(kept.get(target).unwrap().parent, Some(folder));
    assert!(
        matches!(
            &kept.get(pointer).unwrap().component,
            InstanceComponent::PartLink(link) if link.object0 == Some(target)
        ),
        "a Ref property follows the same numbering: {:?}",
        kept.get(pointer).unwrap().component
    );
}

#[test]
fn execution_group_mode_round_trips() {
    let mut world = World::new();
    let world_root = world.world_root_id();
    let group = world
        .create_instance(ClassId::ExecutionGroup)
        .expect("ExecutionGroup is creatable");
    {
        let node = world.node_mut(group).unwrap();
        node.name = "Workers".into();
        let InstanceComponent::ExecutionGroup(component) = &mut node.component else {
            panic!("an ExecutionGroup carries its own component");
        };
        component.mode = EXECUTION_MODE_PARALLEL;
    }
    world.set_instance_parent(group, Some(world_root));

    let mode_of = |arena: &InstanceArena| {
        let node = arena
            .iter()
            .find(|node| node.name == "Workers")
            .expect("the group survived the round trip");
        assert_eq!(node.class, ClassId::ExecutionGroup);
        match &node.component {
            InstanceComponent::ExecutionGroup(component) => component.mode,
            other => panic!("expected an ExecutionGroup component, got {other:?}"),
        }
    };

    let binary = load_binary(&save_binary(world.instances())).expect("binary load");
    assert_eq!(mode_of(&binary), EXECUTION_MODE_PARALLEL);

    let json =
        place::load_place(&place::save_place(world.instances()).unwrap()).expect("json load");
    assert_eq!(mode_of(&json), EXECUTION_MODE_PARALLEL);

    let astx = load_astx(&save_astx(world.instances()).unwrap()).expect("astx load");
    assert_eq!(mode_of(&astx), EXECUTION_MODE_PARALLEL);
}

#[test]
fn binary_header_counts_bounded_by_size() {
    let (world, _) = sample_world();
    let mut payload = save_binary(world.instances());
    payload[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    let error = load_binary(&payload)
        .err()
        .expect("four billion objects in a few hundred bytes");
    assert!(error.to_string().contains("object count"), "{error}");

    let mut payload = save_binary(world.instances());
    payload[2..6].copy_from_slice(&u32::MAX.to_le_bytes());
    let error = load_binary(&payload).err().expect("four billion types");
    assert!(error.to_string().contains("type count"), "{error}");
}

#[test]
fn oversized_astx_returns_error() {
    let mut arena = InstanceArena::new();
    let id = arena.allocate(ClassId::Folder, "Big", InstanceComponent::None);
    arena
        .set_attribute(
            id,
            "Big",
            crate::reflection::Variant::String("x".repeat(super::astx::MAX_UNCOMPRESSED_BYTES + 1)),
        )
        .unwrap();
    assert!(matches!(save_astx(&arena), Err(super::AstxError::TooLarge)));
}

#[test]
fn place_document_rejects_bad_ids_and_version() {
    let (world, _) = sample_world();
    let json = place::save_place(world.instances()).unwrap();
    assert!(place::load_place(&json).is_ok());

    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let first = value["instances"][0]["id"].clone();
    value["instances"][1]["id"] = first;
    let doubled = serde_json::to_string(&value).unwrap();
    let error = place::load_place(&doubled)
        .err()
        .expect("two records, one id");
    assert!(error.to_string().contains("share the id"), "{error}");

    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value["instances"][0]["id"] = serde_json::json!(u64::MAX);
    let ceiling = serde_json::to_string(&value).unwrap();
    assert!(
        place::load_place(&ceiling).is_err(),
        "the last id has no successor"
    );

    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value["version"] = serde_json::json!(PLACE_FORMAT_VERSION + 1);
    let future = serde_json::to_string(&value).unwrap();
    let error = place::load_place(&future).err().expect("a newer format");
    assert!(error.to_string().contains("version"), "{error}");
}

#[test]
fn place_load_enforces_containment() {
    let mut world = World::new();
    let world_root = world.world_root_id();
    let audio = world.data_model.get_service(ClassId::Audio).unwrap();
    let holder = world.spawn(Object::empty());
    let attachment = world.create_instance(ClassId::PointLight).unwrap();
    let arena = world.instances_mut();
    arena.set_parent(attachment, Some(holder)).unwrap();
    let folder = arena.allocate(ClassId::Folder, "Folder", InstanceComponent::None);
    arena.set_parent(folder, Some(world_root)).unwrap();
    let parked = arena.allocate(
        ClassId::ScreenGui,
        "Parked",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(parked, Some(world_root)).unwrap();
    let json = place::save_place(arena).unwrap();
    place::load_place(&json).expect("an untidy placement loads");

    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    for record in value["instances"].as_array_mut().unwrap() {
        if record["id"] == serde_json::json!(attachment) {
            record["parent"] = serde_json::json!(folder);
        }
    }
    let broken = serde_json::to_string(&value).unwrap();
    let error = place::load_place(&broken)
        .err()
        .expect("a component out of place");
    let message = error.to_string();
    assert!(
        message.contains(&format!("PointLight {attachment}")) && message.contains("Folder"),
        "{message}"
    );

    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    for record in value["instances"].as_array_mut().unwrap() {
        if record["id"] == serde_json::json!(audio) {
            record["parent"] = serde_json::json!(folder);
        }
    }
    let error = place::load_place(&serde_json::to_string(&value).unwrap())
        .err()
        .expect("a service away from the root");
    assert!(error.to_string().contains("Audio"), "{error}");
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let root = value["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["class"] == "DataModel")
        .map(|record| record["id"].clone())
        .unwrap();
    for record in value["instances"].as_array_mut().unwrap() {
        if record["id"] == serde_json::json!(folder) {
            record["parent"] = root.clone();
        }
    }
    let error = place::load_place(&serde_json::to_string(&value).unwrap())
        .err()
        .expect("a folder at the root");
    assert!(error.to_string().contains("Folder"), "{error}");

    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    for record in value["instances"].as_array_mut().unwrap() {
        if record["id"] == serde_json::json!(folder) {
            record["parent"] = serde_json::json!(999_999);
        }
    }
    let error = place::load_place(&serde_json::to_string(&value).unwrap())
        .err()
        .expect("a parent that is not there");
    assert!(error.to_string().contains("999999"), "{error}");
}

#[test]
fn lighting_properties_round_trip() {
    let mut world = World::new();
    world.lighting.style = LIGHTING_STYLE_REALISTIC;
    world.lighting.exposure_compensation = 0.75;
    world.lighting.exposure_mode = 1;
    world.lighting.min_exposure = -1.25;
    world.lighting.max_exposure = 3.5;
    world.lighting.adaptation_speed = 2.25;
    world.lighting.environment_diffuse_scale = 0.4;
    world.lighting.environment_specular_scale = 0.6;
    world.lighting.shadow_softness = 0.3;
    world.lighting.tonemapper = 1;
    world.sync_environment_records();
    let arena = load_astx(&save_astx(world.instances()).unwrap()).unwrap();
    let mut loaded = World::from_instance_arena(RuntimeContext::Studio, arena).unwrap();
    loaded.apply_environment_records();
    let (saved, loaded) = (world.lighting, loaded.lighting);
    assert_eq!(loaded.style, saved.style, "Style");
    approx(loaded.exposure_compensation, saved.exposure_compensation);
    assert_eq!(loaded.exposure_mode, saved.exposure_mode, "ExposureMode");
    approx(loaded.min_exposure, saved.min_exposure);
    approx(loaded.max_exposure, saved.max_exposure);
    approx(loaded.adaptation_speed, saved.adaptation_speed);
    approx(
        loaded.environment_diffuse_scale,
        saved.environment_diffuse_scale,
    );
    approx(
        loaded.environment_specular_scale,
        saved.environment_specular_scale,
    );
    approx(loaded.shadow_softness, saved.shadow_softness);
    assert_eq!(loaded.tonemapper, saved.tonemapper, "Tonemapper");
}

#[test]
fn view_distance_saved_only_when_set() {
    let (mut world, _) = sample_world();
    let world_root = world.world_root_id();
    let arena = world.instances_mut();
    for (name, distance) in [("Near", DEFAULT_VIEW_DISTANCE), ("Far", 150_000.0)] {
        let camera = arena.allocate(
            ClassId::Camera,
            name,
            InstanceComponent::Camera(CameraComponent {
                view_distance: distance,
                ..Default::default()
            }),
        );
        arena.set_parent(camera, Some(world_root)).unwrap();
    }
    let distance = |arena: &InstanceArena, name: &str| match &find(arena, name).component {
        InstanceComponent::Camera(camera) => camera.view_distance,
        _ => panic!("{name} is not a Camera"),
    };
    let binary = load_binary(&save_binary(arena)).unwrap();
    let json = place::load_place(&place::save_place(arena).unwrap()).unwrap();
    for (format, loaded) in [("binary", &binary), ("json", &json)] {
        assert_eq!(
            distance(loaded, "Near"),
            DEFAULT_VIEW_DISTANCE,
            "{format}: the default"
        );
        assert_eq!(
            distance(loaded, "Far"),
            150_000.0,
            "{format}: a set distance"
        );
    }
    let mut near_only = load_binary(&save_binary(arena)).unwrap();
    let far = find(&near_only, "Far").id;
    near_only.destroy(far).unwrap();
    let saved = save_binary(&near_only);
    assert!(
        !saved
            .windows(b"ViewDistance".len())
            .any(|w| w == b"ViewDistance")
    );
    assert!(
        !place::save_place(&near_only)
            .unwrap()
            .contains("view_distance")
    );
}

#[test]
fn locked_object_stays_locked_through_every_format() {
    let mut world = World::new();
    let part = world.spawn(crate::world_api::Object::block());
    world.instances_mut().set_editor_locked(part, true).unwrap();
    let arena = world.instances();
    let binary = load_binary(&save_binary(arena)).expect("binary load");
    assert!(
        binary.get(part).unwrap().editor_locked,
        "binary keeps the lock"
    );
    let json = place::load_place(&place::save_place(arena).unwrap()).expect("json load");
    assert!(json.get(part).unwrap().editor_locked, "json keeps the lock");
    let astx = serialize::load_astx(&serialize::save_astx(arena).unwrap()).expect("astx load");
    assert!(astx.get(part).unwrap().editor_locked, "astx keeps the lock");
}

#[test]
fn repeated_geometry_blobs_are_stored_once() {
    use crate::instance::GeometryComponent;
    let mut world = World::new();
    let mesh = asterune_geometry::part_mesh(asterune_geometry::Shape::Ball, Vec3::splat(2.0));
    let mesh_bytes = asterune_geometry::encode_mesh(&mesh).len();
    for _ in 0..40 {
        let id = world.spawn(Object::block());
        world
            .object_mut(id)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .source = crate::instance::object::GeometrySource::Mesh(Box::new(
            GeometryComponent::from_mesh(mesh.clone()),
        ));
    }
    let bytes = save_binary(world.instances());
    assert!(
        bytes.len() < mesh_bytes * 40 / 2,
        "repeated meshes inflated the payload: {} vs {mesh_bytes} per mesh",
        bytes.len()
    );
    let restored = load_binary(&bytes).unwrap();
    assert_eq!(
        restored
            .iter()
            .filter(|n| n.class == ClassId::Object)
            .count(),
        40
    );
    let shared: Vec<_> = restored
        .iter()
        .filter_map(|node| match &node.component {
            crate::instance::InstanceComponent::Object(part) => part
                .geometry
                .as_ref()
                .and_then(|geometry| geometry.source.mesh()),
            _ => None,
        })
        .map(|geometry| {
            (
                geometry.encoded_mesh(),
                std::sync::Arc::clone(geometry.baked()),
            )
        })
        .collect();
    assert_eq!(shared.len(), 40);
    for (encoded, baked) in &shared[1..] {
        assert!(std::sync::Arc::ptr_eq(encoded, &shared[0].0));
        assert!(std::sync::Arc::ptr_eq(baked, &shared[0].1));
    }
}

#[test]
fn mesh_objects_with_operands_survive_every_format() {
    use crate::instance::GeometryComponent;
    use crate::instance::object::{GeometrySource, Pose};
    let mut world = World::new();
    let id = world.spawn(Object::block().named("Solid"));
    let operand = crate::instance::geometry::record_operand(
        world.object(id).unwrap(),
        Pose::IDENTITY,
        Pose::IDENTITY,
        "Operand",
    );
    let mut mesh = GeometryComponent::from_shape(crate::instance::object::Shape::Block, Vec3::ONE);
    mesh.operands = vec![operand];
    world
        .object_mut(id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = GeometrySource::Mesh(Box::new(mesh));
    let arena = world.instances();
    let loads = [
        ("astx", load_astx(&save_astx(arena).unwrap()).unwrap()),
        ("binary", load_binary(&save_binary(arena)).unwrap()),
    ];
    for (format, loaded) in loads {
        let node = find(&loaded, "Solid");
        let InstanceComponent::Object(object) = &node.component else {
            panic!("{format}: the solid is not an Object");
        };
        let held = object
            .geometry
            .as_ref()
            .and_then(|geometry| geometry.source.mesh())
            .unwrap_or_else(|| panic!("{format}: the mesh was lost"));
        assert!(held.can_separate(), "{format}: the operands were lost");
    }
}

#[test]
fn collision_groups_survive_save() {
    let mut world = World::new();
    world
        .collision_groups_mut()
        .create_group("Ghosts".into())
        .unwrap();
    world
        .collision_groups_mut()
        .create_group("Walls".into())
        .unwrap();
    world
        .collision_groups_mut()
        .set_collidable("Ghosts".into(), "Walls".into(), false)
        .unwrap();
    world.sync_collision_groups();
    let arena = load_astx(&save_astx(world.instances()).unwrap()).unwrap();
    let loaded = World::from_instance_arena(RuntimeContext::Server, arena).unwrap();
    let groups = loaded.collision_groups();
    assert!(groups.has_group("Ghosts") && groups.has_group("Walls"));
    assert!(!groups.are_collidable("Ghosts", "Walls"));
    assert!(groups.are_collidable("Ghosts", "Default"));
}

#[test]
fn missing_scale_defaults_to_one() {
    let mut arena = InstanceArena::new();
    let scaled = arena.allocate(
        ClassId::Object,
        "Scaled",
        crate::instance::InstanceComponent::Object(ObjectComponent {
            scale: 2.0,
            ..ObjectComponent::default()
        }),
    );
    let bare = arena.allocate(
        ClassId::Object,
        "Bare",
        crate::instance::InstanceComponent::Object(ObjectComponent::default()),
    );
    let restored = load_binary(&save_binary(&arena)).unwrap();
    let scale = |name: &str| {
        let id = restored.iter().find(|node| node.name == name).unwrap().id;
        restored.object(id).unwrap().scale
    };
    assert_eq!(scale("Scaled"), 2.0);
    assert_eq!(scale("Bare"), 1.0);
    let _ = (scaled, bare);
}

#[test]
fn missing_binary_fields_preserve_builtin_defaults() {
    use super::props::objects::{COLLIDER_CAN_TOUCH, object_record_from_props, presence};
    use super::props::{PropMap, PropRecord, PropVal};
    let collider = presence(ComponentKind::Collider);
    let record = |id: u64, touch: Option<bool>| {
        let mut props = PropMap::new();
        props.insert(collider, PropVal::Bool(true));
        if let Some(touch) = touch {
            props.insert(COLLIDER_CAN_TOUCH, PropVal::Bool(touch));
        }
        PropRecord {
            id,
            class: "Object".into(),
            parent: None,
            props,
        }
    };
    let (bytes, ids) = super::save_prop_records(&[record(1, Some(false)), record(2, None)]);
    let loaded = super::load_prop_records(&bytes, &ids).unwrap();
    let touch = |at: usize| {
        object_record_from_props(&loaded[at].props)
            .object
            .collider
            .unwrap()
            .can_touch
    };
    assert!(!touch(0));
    assert!(touch(1), "a collider saved without CanTouch can be touched");
}

#[test]
fn primitive_round_trips_beside_mesh() {
    use crate::instance::object::Shape;
    let mut world = World::new();
    let primitive = world.spawn(Object::cylinder(1.0, 4.0).named("Top"));
    let meshed = world.spawn(Object::mesh().named("Sheet"));
    world
        .set_object_mesh(
            meshed,
            asterune_geometry::part_mesh(asterune_geometry::Shape::Block, Vec3::ONE),
        )
        .unwrap();
    let _ = primitive;
    let arena = world.instances();
    let shape = |loaded: &InstanceArena, name: &str| {
        let node = loaded.iter().find(|node| node.name == name).unwrap();
        let geometry = loaded.object(node.id).unwrap().geometry.clone().unwrap();
        (geometry.shape(), geometry.source.mesh().is_some())
    };
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        assert_eq!(
            shape(&loaded, "Top"),
            (Some(Shape::Cylinder), false),
            "{format}"
        );
        assert!(shape(&loaded, "Sheet").1, "{format}: the mesh stays a mesh");
    }
}

#[test]
fn binary_record_of_withdrawn_class_fails_load() {
    use super::props::{PropMap, PropRecord, PropVal};
    let record = |id: u64, class: &str, parent: Option<u64>| {
        let mut props = PropMap::new();
        props.insert("Name", PropVal::String(class.into()));
        PropRecord {
            id,
            class: class.into(),
            parent,
            props,
        }
    };
    let (bytes, ids) = super::save_prop_records(&[
        record(1, "Folder", None),
        record(2, "Part", Some(1)),
        record(3, "Folder", Some(2)),
    ]);
    let Err(error) = super::load_binary_numbered(&bytes, &ids) else {
        panic!("a file holding a Part loaded");
    };
    assert!(
        matches!(
            &error,
            super::BinaryError::Place(
                place::PlaceError::UnknownClass(class)
            ) if class == "Part"
        ),
        "{error}"
    );
}

#[test]
fn curves_and_riders_survive_every_format() {
    use crate::instance::object::{BuiltinComponent, Curve, FollowCurve};
    use asterune_geometry::{CurveKind, CurvePoint};
    let mut world = World::new();
    let road = world.spawn(Object::empty().named("Road"));
    let mut shape = asterune_geometry::Curve::new(
        CurveKind::Bezier,
        true,
        vec![
            CurvePoint::at(glam::Vec3::ZERO),
            CurvePoint::at(glam::Vec3::new(5.0, 1.0, 0.0)),
            CurvePoint::at(glam::Vec3::new(0.0, 0.0, 5.0)),
        ],
    );
    shape.points[1].roll = 30.0;
    shape.points[1].scale = 2.5;
    shape.points[2].data = 7.0;
    shape.smooth_handles();
    world
        .add_builtin(road, BuiltinComponent::Curve(Curve::of(shape.clone())))
        .unwrap();
    let cart = world.spawn(Object::empty().named("Cart"));
    let rider = FollowCurve {
        curve: Some(road),
        speed: -3.0,
        end: 2,
        align: false,
        offset: glam::Vec3::Y,
        ..FollowCurve::default()
    };
    world
        .add_builtin(cart, BuiltinComponent::FollowCurve(rider.clone()))
        .unwrap();
    let arena = world.instances();
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let named = |name: &str| loaded.iter().find(|node| node.name == name).unwrap().id;
        let curve = loaded
            .object(named("Road"))
            .unwrap()
            .curve()
            .expect(format)
            .shape()
            .clone();
        assert_eq!(
            curve, shape,
            "{format}: the curve's points, handles, roll, scale and data"
        );
        let follow = loaded
            .object(named("Cart"))
            .unwrap()
            .follow_curve()
            .expect(format)
            .clone();
        assert_eq!(
            follow.curve,
            Some(named("Road")),
            "{format}: the ride's curve"
        );
        assert_eq!(
            (follow.speed, follow.end, follow.align, follow.offset),
            (rider.speed, rider.end, rider.align, rider.offset),
            "{format}"
        );
    }
}

#[test]
fn destructibles_survive_every_format() {
    use crate::instance::object::{BuiltinComponent, Destructible};
    let mut world = World::new();
    let wall = world.spawn(Object::empty().named("Wall"));
    let settings = Destructible {
        pattern: 2,
        pieces: 40,
        seed: 9,
        inside_color: [0.1, 0.2, 0.3],
        inside_material: 5,
        inside_texture: Some("asset://Graphs/Stone.texgraph#Color".into()),
        strength: 250.0,
        damage_radius: 3.5,
        break_on_impact: false,
        collapse: false,
        debris_lifetime: 0.0,
        max_debris: 7,
        ..Destructible::default()
    };
    world
        .add_builtin(wall, BuiltinComponent::Destructible(settings.clone()))
        .unwrap();
    let arena = world.instances();
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let id = loaded.iter().find(|node| node.name == "Wall").unwrap().id;
        let mut read = loaded
            .object(id)
            .unwrap()
            .destructible()
            .expect(format)
            .clone();
        read.stamp = settings.stamp;
        assert_eq!(read, settings, "{format}");
    }
}

#[test]
fn far_looks_survive_every_format() {
    use crate::instance::object::{BuiltinComponent, FarLook};
    let mut world = World::new();
    let rock = world.spawn(Object::block().named("Rock"));
    let look = FarLook {
        from_level: 3,
        color_map: Some("asset://Images/Bakes/Rock/Rock_Color.png".into()),
        roughness_map: Some("asset://Images/Bakes/Rock/Rock_Roughness.png".into()),
        ..FarLook::default()
    };
    world
        .add_builtin(rock, BuiltinComponent::FarLook(look.clone()))
        .unwrap();
    let arena = world.instances();
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let id = loaded.iter().find(|node| node.name == "Rock").unwrap().id;
        let mut read = loaded.object(id).unwrap().far_look().expect(format).clone();
        read.stamp = look.stamp;
        assert_eq!(read, look, "{format}");
    }
}

#[test]
fn curve_terrain_survives_every_format() {
    use crate::instance::object::{BuiltinComponent, CurveTerrain};
    let mut world = World::new();
    let road = world.spawn(Object::block().named("RoadBed"));
    let shaper = CurveTerrain {
        enabled: false,
        mode: 4,
        width: 9.0,
        depth: 3.5,
        shoulder: 0.0,
        softness: 0.25,
        breakup: 0.75,
        material: 7,
        layer: "Worn path".into(),
        order: -2,
        ..CurveTerrain::default()
    };
    world
        .add_builtin(road, BuiltinComponent::CurveTerrain(shaper.clone()))
        .unwrap();
    let arena = world.instances();
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let id = loaded
            .iter()
            .find(|node| node.name == "RoadBed")
            .unwrap()
            .id;
        let mut read = loaded
            .object(id)
            .unwrap()
            .curve_terrain()
            .expect(format)
            .clone();
        read.stamp = shaper.stamp;
        assert_eq!(read, shaper, "{format}");
    }
}

#[test]
fn terrain_stamp_survives_every_format() {
    use crate::instance::object::{BuiltinComponent, TerrainStamp};
    let mut world = World::new();
    let hill = world.spawn(Object::block().named("Hill"));
    let stamp = TerrainStamp {
        stamp: 0,
        enabled: false,
        shape: TerrainStamp::IMAGE,
        image: "asset://Images/peak.png".into(),
        size: Vec3::new(140.0, 35.5, 90.0),
        mode: 3,
        falloff: 0.75,
        seed: 41,
        material: 7,
        layer: "Scree".into(),
        bare_slope: 12.5,
        order: -2,
    };
    world
        .add_builtin(hill, BuiltinComponent::TerrainStamp(stamp.clone()))
        .unwrap();
    let arena = world.instances();
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let id = loaded.iter().find(|node| node.name == "Hill").unwrap().id;
        let mut read = loaded
            .object(id)
            .unwrap()
            .terrain_stamp()
            .expect(format)
            .clone();
        read.stamp = 0;
        assert_eq!(read, stamp, "{format}");
    }
}

#[test]
fn shaping_components_read_within_limits() {
    use crate::instance::object::{BuiltinComponent, CurveTerrain, TerrainStamp, Water};
    let mut world = World::new();
    let id = world.spawn(Object::block().named("Shaped"));
    let mut water = Water::default();
    water.look.wave_direction = [f32::NAN, 0.0, 1.0];
    water.bed_layer = "Shingle".into();
    for component in [
        BuiltinComponent::CurveTerrain(CurveTerrain {
            width: 1e30,
            depth: 1e30,
            shoulder: 1e30,
            softness: 9.0,
            breakup: f32::NAN,
            ..CurveTerrain::default()
        }),
        BuiltinComponent::TerrainStamp(TerrainStamp {
            size: Vec3::new(1e30, 40.0, 1e30),
            ..TerrainStamp::default()
        }),
        BuiltinComponent::Water(water),
    ] {
        world.add_builtin(id, component).unwrap();
    }
    let loaded = load_binary(&save_binary(world.instances())).unwrap();
    let id = loaded.iter().find(|node| node.name == "Shaped").unwrap().id;
    let read = loaded.object(id).unwrap();
    let curve = read.curve_terrain().unwrap();
    assert_eq!(
        (curve.width, curve.depth, curve.shoulder),
        (1000.0, 1000.0, 1000.0)
    );
    assert_eq!((curve.softness, curve.breakup), (1.0, 0.0));
    let size = read.terrain_stamp().unwrap().size;
    assert_eq!(size, Vec3::new(16_384.0, 40.0, 16_384.0));
    let water = read.water().unwrap();
    assert_eq!(water.look.wave_direction, [0.0; 3]);
    assert_eq!(water.bed_layer, "Shingle");
}

#[test]
fn lines_survive_every_format() {
    use crate::gui::{ColorStop, GuiLayoutComponent, GuiLayoutKind};
    let mut world = World::new();
    let ui = world.world_root_id();
    let arena = world.instances_mut();
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "Sketches",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(ui)).unwrap();
    let frame = arena.allocate(
        ClassId::Frame,
        "Sketch",
        InstanceComponent::GuiObject(GuiObjectComponent::new(GuiObjectKind::Frame)),
    );
    arena.set_parent(frame, Some(screen)).unwrap();
    let mut line = GuiLayoutComponent::new(GuiLayoutKind::Line);
    line.line_points = vec![[0.0, 0.0], [12.5, 4.0], [30.0, -8.25], [40.0, 10.0]];
    line.line_curved = true;
    line.line_closed = true;
    line.stroke_thickness = 3.5;
    line.stroke_color = [0.25, 0.5, 0.75];
    line.stroke_transparency = 0.25;
    line.gradient_stops = vec![
        ColorStop::new(0.0, [1.0, 0.0, 0.0]),
        ColorStop::new(1.0, [0.0, 0.0, 1.0]),
    ];
    line.stroke_dash = [6.0, 3.0];
    line.glow = 5.0;
    line.glow_transparency = 0.375;
    line.fill_color = [0.875, 0.75, 0.625];
    line.fill_transparency = 0.5;
    arena.add_gui_component(frame, line).unwrap();
    let saved = arena
        .gui_components(frame)
        .unwrap()
        .get(GuiLayoutKind::Line)
        .unwrap()
        .clone();
    let arena = world.instances();
    for (format, loaded) in [
        ("binary", load_binary(&save_binary(arena)).unwrap()),
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(arena).unwrap()).unwrap(),
        ),
    ] {
        let id = loaded
            .iter()
            .find(|node| node.name == "Sketch")
            .expect(format)
            .id;
        let mut read = loaded
            .gui_components(id)
            .and_then(|components| components.get(GuiLayoutKind::Line))
            .expect(format)
            .clone();
        read.stamp = saved.stamp;
        assert_eq!(read, saved, "{format}");
    }
}

#[test]
fn orphaned_light_loads_as_root() {
    use crate::serialize::json::{arena_of_objects, instance_object_of};
    let mut world = World::new();
    let holder = world.spawn(Object::empty());
    let light = world.create_instance(ClassId::PointLight).unwrap();
    let arena = world.instances_mut();
    arena.set_parent(light, Some(holder)).unwrap();
    let holder_uid = arena.ensure_unique_id(holder).unwrap();
    let light_uid = arena.ensure_unique_id(light).unwrap();
    let mut blobs = crate::blobs::MemoryBlobs::default();
    let (object, parent) = instance_object_of(arena, light, &mut |kind, bytes| {
        blobs.insert(kind, bytes.clone())
    })
    .unwrap()
    .expect("the light is saved");
    assert_eq!(parent, Some(holder_uid));
    let made = arena_of_objects(&[(object, parent)], &blobs).expect("the light is made");
    let there = made.find_by_unique_id(light_uid).unwrap();
    assert_eq!(made.get(there).unwrap().class, ClassId::PointLight);
    assert_eq!(made.get(there).unwrap().parent, None);
}

#[test]
fn unreadable_graph_data_warns() {
    let scene = r#"{ "class": "AnimationGraph", "properties": { "GraphData": "{\"version\":1,\"parameters\":[{\"name\":\"Walk\",\"kind\":\"Float\"}]}" } }"#;
    let blobs = crate::blobs::MemoryBlobs::default();
    let (template, warnings) = crate::test_warnings::capture(|| {
        crate::scene::SceneTemplate::from_json("graphs/Bad", scene, &blobs).unwrap()
    });
    assert!(template.arena.get(template.root).is_some());
    assert!(
        warnings.iter().any(|w| w.contains("GraphData")),
        "{warnings:?}"
    );
}

#[test]
fn scale_skew_mesh_round_trip() {
    let mut arena = InstanceArena::new();
    let pose = arena.allocate(
        ClassId::Pose,
        "Arm",
        InstanceComponent::Pose(crate::instance::PoseComponent {
            scale: glam::Vec3::new(2.0, 0.5, 1.0),
            ..Default::default()
        }),
    );
    let mut gui = crate::gui::GuiObjectComponent::new(crate::gui::GuiObjectKind::Frame);
    gui.skew = [0.25, -0.1];
    let frame = arena.allocate(ClassId::Frame, "Slant", InstanceComponent::GuiObject(gui));
    let mut particle =
        crate::instance::ParticleComponent::for_class(ClassId::ParticleEmitter).unwrap();
    particle.mesh = Some(Box::new("asset://meshes/shell.glb".into()));
    let emitter = arena.allocate(
        ClassId::ParticleEmitter,
        "Shells",
        InstanceComponent::Particle(particle),
    );
    let plain = arena.allocate(
        ClassId::Pose,
        "Plain",
        InstanceComponent::Pose(crate::instance::PoseComponent::default()),
    );

    let saved = save_astx(&arena).unwrap();
    let loaded = load_astx(&saved).unwrap();
    let find = |name: &str| {
        loaded
            .iter()
            .find(|node| node.name == name)
            .map(|node| &node.component)
    };
    let _ = (pose, frame, emitter, plain);
    let Some(InstanceComponent::Pose(pose)) = find("Arm") else {
        panic!("the pose")
    };
    assert_eq!(pose.scale, glam::Vec3::new(2.0, 0.5, 1.0));
    let Some(InstanceComponent::GuiObject(gui)) = find("Slant") else {
        panic!("the frame")
    };
    assert_eq!(gui.skew, [0.25, -0.1]);
    let Some(InstanceComponent::Particle(particle)) = find("Shells") else {
        panic!("the emitter")
    };
    assert_eq!(
        particle.mesh.as_deref().map(String::as_str),
        Some("asset://meshes/shell.glb")
    );
    let Some(InstanceComponent::Pose(plain)) = find("Plain") else {
        panic!("the plain pose")
    };
    assert_eq!(plain.scale, glam::Vec3::ONE);
}

#[test]
fn save_clears_effect_shader_left_unsaved() {
    use crate::gui::{GuiLayoutComponent, GuiLayoutKind};
    let mut arena = InstanceArena::new();
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "Screen",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    let kept = arena.allocate(ClassId::GuiShader, "Kept", InstanceComponent::None);
    let skipped = arena.allocate(ClassId::GuiShader, "Skipped", InstanceComponent::None);
    arena.get_mut(skipped).unwrap().archivable = false;
    let mut frames = Vec::new();
    for shader in [kept, skipped] {
        let frame = arena.allocate(
            ClassId::Frame,
            "Frame",
            InstanceComponent::GuiObject(GuiObjectComponent::new(GuiObjectKind::Frame)),
        );
        arena.set_parent(frame, Some(screen)).unwrap();
        let mut effect = GuiLayoutComponent::new(GuiLayoutKind::Effect);
        effect.effect.shader = Some(shader);
        arena.add_gui_component(frame, effect).unwrap();
        frames.push(frame);
    }
    let loaded = place::load_place(&place::save_place(&arena).unwrap()).unwrap();
    let effect_shader = |id| {
        loaded
            .gui_components(id)
            .unwrap()
            .get(GuiLayoutKind::Effect)
            .unwrap()
            .effect
            .shader
    };
    assert_eq!(effect_shader(frames[0]), Some(kept));
    assert_eq!(effect_shader(frames[1]), None);
}
