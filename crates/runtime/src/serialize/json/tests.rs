use std::collections::BTreeSet;

use super::schema::same_bits;
use super::*;
use crate::blobs::MemoryBlobs;
use crate::instance::{ClassId, InstanceComponent};

pub(crate) fn assert_same_subtree(
    a: &InstanceArena,
    a_root: InstanceId,
    b: &InstanceArena,
    b_root: InstanceId,
) {
    let unique_a = |id: InstanceId| a.unique_id(id);
    let unique_b = |id: InstanceId| b.unique_id(id);
    let mut stack = vec![(a_root, b_root)];
    while let Some((left, right)) = stack.pop() {
        let l = unique_prop_record(a, left, &unique_a).expect("left has an id");
        let r = unique_prop_record(b, right, &unique_b).expect("right has an id");
        assert_eq!(l.class, r.class);
        let name = a.full_name(left).unwrap_or_default();
        let keys: BTreeSet<_> = l.props.keys().chain(r.props.keys()).collect();
        for key in keys {
            match (l.props.get(key), r.props.get(key)) {
                (Some(x), Some(y)) => assert!(same_bits(x, y), "{name}.{key}: {x:?} != {y:?}"),
                (x, y) => panic!("{name}.{key}: {x:?} != {y:?}"),
            }
        }
        let kids = |arena: &InstanceArena, id: InstanceId| -> Vec<(u64, InstanceId)> {
            let mut kids: Vec<_> = arena
                .children(id)
                .into_iter()
                .filter(|child| {
                    arena
                        .get(*child)
                        .is_some_and(|node| node.archivable && node.class != ClassId::StatsItem)
                })
                .filter_map(|child| Some((arena.unique_id(child)?, child)))
                .collect();
            kids.sort();
            kids
        };
        let (lk, rk) = (kids(a, left), kids(b, right));
        assert_eq!(
            lk.iter().map(|k| k.0).collect::<Vec<_>>(),
            rk.iter().map(|k| k.0).collect::<Vec<_>>(),
            "children of {name}"
        );
        stack.extend(lk.into_iter().zip(rk).map(|(l, r)| (l.1, r.1)));
    }
}

fn as_loaded(arena: &mut InstanceArena, root: InstanceId) -> (InstanceArena, InstanceId) {
    let mut ids = vec![root];
    ids.extend(arena.descendants(root));
    for id in ids {
        arena.ensure_unique_id(id);
    }
    let unique = arena.unique_id(root).unwrap();
    let loaded =
        crate::serialize::load_astx(&crate::serialize::save_astx_subtree(arena, root).unwrap())
            .unwrap();
    let id = loaded.find_by_unique_id(unique).unwrap();
    (loaded, id)
}

fn round_trip(arena: &mut InstanceArena, root: InstanceId) -> (String, InstanceArena) {
    let (mut normal, root) = as_loaded(arena, root);
    let arena = &mut normal;
    let mut blobs = MemoryBlobs::default();
    let text = save_json_subtree(arena, root, &mut blobs).unwrap();
    let mut loaded = load_json(&text, &blobs).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let loaded_root = loaded.iter().find(|node| node.parent.is_none()).unwrap().id;
    assert_same_subtree(arena, root, &loaded, loaded_root);
    let mut again = MemoryBlobs::default();
    let text_again = save_json_subtree(&mut loaded, loaded_root, &mut again).unwrap();
    assert_eq!(text, text_again, "a loaded file saves back byte for byte");
    (text, loaded)
}

#[test]
fn sample_world_round_trips() {
    let (mut world, _) = crate::serialize::tests::sample_world();
    let root = world.world_root_id();
    let arena = world.instances_mut();
    let hero = arena.iter().find(|n| n.name == "Hero").unwrap().id;
    arena
        .set_attribute(hero, "Speed", crate::reflection::Variant::Float(0.1))
        .ok();
    let _ = arena.add_tag(hero, "Lamp");
    let (text, _) = round_trip(arena, root);
    assert!(text.contains("\"Size\": [4, 1.2, 8]"), "{text}");
    assert!(text.contains("\"tags\": [\"Lamp\"]"), "{text}");
    assert!(!text.contains("\"size\""));
    let lightings: Vec<_> = world
        .instances()
        .iter()
        .filter(|n| n.class == ClassId::Environment)
        .map(|n| n.id)
        .collect();
    for id in lightings {
        round_trip(world.instances_mut(), id);
    }
}

#[test]
fn class_defaults_round_trip_without_extra_fields() {
    let registry = crate::reflection::ReflectionRegistry::standard();
    let mut arena = InstanceArena::new();
    let folder = arena.allocate(ClassId::Folder, "All", InstanceComponent::None);
    let mut placed = 0;
    for descriptor in registry.classes() {
        if !descriptor.creatable
            || descriptor.service
            || !crate::api::must_parent(descriptor.name, "Folder").is_allowed()
        {
            continue;
        }
        let class = descriptor.id;
        let id = arena.allocate(class, class.name(), InstanceComponent::None);
        arena.get_mut(id).unwrap().component = super::schema::fresh_component(class, id);
        if arena.set_parent(id, Some(folder)).is_err() {
            let _ = arena.destroy(id);
            continue;
        }
        placed += 1;
    }
    assert!(placed > 60, "only {placed} classes placed");
    let mut blobs = MemoryBlobs::default();
    let text = save_json_subtree(&mut arena, folder, &mut blobs).unwrap();
    let parsed = parse(&text).unwrap();
    for child in parsed.get("children").unwrap().as_array().unwrap() {
        let class = child.get("class").unwrap().as_str().unwrap();
        if class == "Character" {
            continue;
        }
        assert!(
            child.get("properties").is_none(),
            "{class} at its defaults writes properties: {}",
            child.get("properties").unwrap().to_compact()
        );
    }
    round_trip(&mut arena, folder);
}

#[test]
fn meshes_are_blobs_and_shared() {
    let mut world = crate::world::World::new();
    let root = world.world_root_id();
    let mut mesh_bytes = None;
    for index in 0..3 {
        let id = world.spawn(crate::world_api::Object::block());
        world.set_instance_parent(id, Some(root));
        let arena = world.instances_mut();
        arena.get_mut(id).unwrap().name = format!("Shard{index}");
        if let Some(geometry) = arena.object_mut(id).and_then(|part| part.geometry.as_mut()) {
            let mesh = crate::instance::GeometryComponent::from_mesh(asterune_geometry::part_mesh(
                asterune_geometry::Shape::Ball,
                glam::Vec3::splat(2.0),
            ));
            mesh_bytes = Some(mesh.encoded_mesh());
            geometry.source = crate::instance::object::GeometrySource::Mesh(Box::new(mesh));
        }
    }
    let mut blobs = MemoryBlobs::default();
    let text = save_json_subtree(world.instances_mut(), root, &mut blobs).unwrap();
    let hash = crate::blobs::BlobHash::of(&mesh_bytes.unwrap());
    assert_eq!(text.matches(&hash.to_hex()).count(), 3, "{text}");
    assert_eq!(blobs.0.len(), 1);
    round_trip(world.instances_mut(), root);
}

#[test]
fn parser_accepts_hand_written_json() {
    let text = r##"{
	"class": "Object",
	"name": "Lamp",
	"properties": { "LocalTransform": { "position": [0, 2, 0] } },
	"attributes": { "Lit": true, "Count": { "Int": 3 } },
	"children": [
		{
			"class": "Object",
			"id": "a81c4d0e9pq2z",
			"name": "Shade",
			"properties": {
				"LocalTransform": { "position": [0, 0.5, 0], "rotation": [0, 90, 0] }
			},
			"components": {
				"@Geometry": { "Size": [1, 1, 2] },
				"@Renderable": { "Color": "#c08050", "Material": "Glass" },
				"@Collider": {}
			}
		}
	]
}
"##;
    let blobs = MemoryBlobs::default();
    check_lamp(&load_json(text, &blobs).unwrap());
    let wrong = text.replace("\"Size\": [1, 1, 2]", "\"Bulk\": [1, 1, 2]");
    let error = load_json(&wrong, &blobs)
        .err()
        .expect("Geometry has no Bulk");
    assert_eq!(error.line, 15, "{error}");
}

#[test]
fn effects_on_object_need_volume() {
    let text = r##"{
	"class": "Object",
	"name": "Cave",
	"components": {
		"@Geometry": { "Size": [10, 6, 8] },
		"@Volume": { "Weight": 0.5 },
		"@Atmosphere": { "Density": 0.75 },
		"@Bloom": { "Intensity": 2.5 }
	}
}
"##;
    let blobs = MemoryBlobs::default();
    let mut arena = load_json(text, &blobs).unwrap();
    let cave = arena.iter().find(|n| n.name == "Cave").unwrap().id;
    let object = arena.object(cave).unwrap();
    assert_eq!(object.volume().unwrap().weight, 0.5);
    let carried = object.environment().unwrap();
    assert_eq!(carried.atmosphere().unwrap().density, 0.75);
    assert_eq!(carried.post_effects().count(), 1);
    let (saved, _) = round_trip(&mut arena, cave);
    for field in ["\"Weight\": 0.5", "\"Density\": 0.75", "\"Intensity\": 2.5"] {
        assert!(saved.contains(field), "{field} in {saved}");
    }

    let bare = text.replace("\t\t\"@Volume\": { \"Weight\": 0.5 },\n", "");
    let error = load_json(&bare, &blobs).err().expect("no Volume");
    assert_eq!(error.line, 6, "{error}");
    let sky = text.replace("@Bloom\": { \"Intensity\": 2.5 }", "@Sky\": {}");
    let error = load_json(&sky, &blobs).err().expect("a Sky");
    assert_eq!(error.line, 8, "{error}");
}

#[test]
fn authored_world_frame_places_follower() {
    let text = r##"{
	"class": "Object",
	"name": "Group",
	"properties": { "LocalTransform": { "position": [100, 0, 0] } },
	"children": [
		{
			"class": "Object",
			"name": "Marker",
			"properties": { "Transform": { "position": [103, 0, 0] } }
		}
	]
}
"##;
    let blobs = MemoryBlobs::default();
    let arena = load_json(text, &blobs).unwrap();
    let marker = arena.iter().find(|n| n.name == "Marker").unwrap();
    let at = arena.world_pose(marker.id).unwrap().position;
    assert!(
        at.abs_diff_eq(glam::Vec3::new(103.0, 0.0, 0.0), 1e-4),
        "{at}"
    );
}

fn check_lamp(arena: &InstanceArena) {
    let shade = arena.iter().find(|n| n.name == "Shade").unwrap();
    assert_eq!(arena.unique_id(shade.id), decode_id("a81c4d0e9pq2z"));
    let InstanceComponent::Object(part) = &shade.component else {
        panic!("not an Object")
    };
    assert!(part.body.is_none(), "no RigidBody: it holds still");
    assert!(part.collider.is_some());
    assert_eq!(
        part.geometry.as_ref().unwrap().size.to_array(),
        [1.0, 1.0, 2.0]
    );
    assert!(
        (part.color()[0] - 0.5271).abs() < 1e-4,
        "{:?}",
        part.color()
    );
    let material = part.renderable.as_ref().unwrap().material;
    assert_eq!(crate::enums::material_name(material), "Glass");
    let at = arena.world_pose(shade.id).unwrap();
    assert!(
        at.position
            .abs_diff_eq(glam::Vec3::new(0.0, 2.5, 0.0), 1e-5),
        "{at:?}"
    );
    let lamp = arena.iter().find(|n| n.name == "Lamp").unwrap();
    assert!(arena.unique_id(lamp.id).is_some(), "a missing id is minted");
    assert!(lamp.attributes.contains_key("Lit"));
}

#[test]
fn builtin_materials_are_written_by_name() {
    let mut world = crate::world::World::new();
    let root = world.world_root_id();
    let id = world.spawn(crate::world_api::Object::block());
    world.set_instance_parent(id, Some(root));
    let glow = crate::enums::MATERIALS
        .iter()
        .position(|(name, _)| *name == "Glow")
        .unwrap() as u8;
    let arena = world.instances_mut();
    let object = arena.object_mut(id).unwrap();
    object.renderable.as_mut().unwrap().material = glow;
    object.collider.as_mut().unwrap().material = glow;
    let (text, back) = round_trip(arena, root);
    assert!(text.contains("\"Material\": \"Glow\""), "{text}");
    let object = back.iter().find_map(|node| match &node.component {
        InstanceComponent::Object(object) if object.renderable.is_some() => Some(object.clone()),
        _ => None,
    });
    let object = object.expect("the block came back");
    assert_eq!(object.renderable.unwrap().material, glow);
    assert_eq!(object.collider.unwrap().material, glow);
}

#[test]
fn unknown_properties_name_line() {
    let text = "{\n\t\"class\": \"Object\",\n\t\"properties\": {\n\t\t\"Bogus\": 1\n\t}\n}\n";
    let Err(error) = load_json(text, &MemoryBlobs::default()) else {
        panic!("Bogus is not a property")
    };
    assert_eq!(error.line, 4);
    assert!(error.message.contains("Bogus"), "{error}");
}

#[test]
fn file_root_derives_name_from_stem() {
    let mut arena = InstanceArena::new();
    let plain = arena.allocate(ClassId::Folder, "Lamp", InstanceComponent::None);
    let odd = arena.allocate(ClassId::Folder, "A/B", InstanceComponent::None);
    let name_of = |text: &str| {
        parse(text)
            .unwrap()
            .get("name")
            .and_then(|name| name.as_str().map(str::to_owned))
    };
    let mut blobs = MemoryBlobs::default();
    let text = save_json_file(&mut arena, plain, "Lamp", &mut blobs).unwrap();
    assert_eq!(name_of(&text), None, "{text}");
    let stem = crate::layout::names::escape_name("A/B");
    assert_ne!(stem, "A/B");
    let text = save_json_file(&mut arena, odd, &stem, &mut blobs).unwrap();
    assert_eq!(
        name_of(&text),
        None,
        "an escaped stem still says it: {text}"
    );
}

#[test]
fn movement_numbers_are_written_at_defaults() {
    let text = r#"{
	"class": "Object",
	"components": {
		"@WalkMode": {}, "@FallMode": {}, "@SwimMode": {}, "@ClimbMode": {}, "@FlyMode": {},
		"@Movement": {}
	}
}"#;
    let mut arena = load_json(text, &MemoryBlobs::default()).unwrap();
    let root = arena.iter().find(|node| node.class == ClassId::Object);
    let root = root.unwrap().id;
    let saved = save_json_file(&mut arena, root, "Walker", &mut MemoryBlobs::default()).unwrap();
    let saved = parse(&saved).unwrap();
    let written = |kind: &str| -> Vec<String> {
        let components = saved.get("components").unwrap();
        let Json::Object(fields) = components.get(kind).unwrap() else {
            panic!("{kind} is not an object");
        };
        fields.iter().map(|field| field.key.clone()).collect()
    };
    for (kind, fields) in [
        (
            "@WalkMode",
            "WalkSpeed Acceleration Deceleration Responsiveness StepHeight MaxSlopeAngle \
             FloorSnapDistance CoyoteTime AutoJump RootMotion",
        ),
        (
            "@FallMode",
            "JumpHeight AirAcceleration AirJumps JumpBufferTime GravityScale",
        ),
        (
            "@SwimMode",
            "Speed Acceleration VerticalAcceleration Responsiveness Depth",
        ),
        ("@ClimbMode", "Speed Reach Engage"),
        ("@FlyMode", "Active Speed Acceleration"),
        (
            "@Movement",
            "HitboxSize HipHeight TurnSpeed Mass PushStrength",
        ),
    ] {
        let mut expected: Vec<&str> = fields.split_whitespace().collect();
        let mut written = written(kind);
        expected.sort_unstable();
        written.sort_unstable();
        assert_eq!(written, expected, "{kind}");
    }
}
