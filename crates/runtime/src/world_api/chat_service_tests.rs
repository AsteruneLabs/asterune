use glam::Vec3;

use crate::instance::object::Pose;
use crate::instance::{CameraComponent, ClassId, InstanceId};
use crate::world::World;
use crate::world_api::Object;

fn block(world: &mut World, parent: InstanceId, name: &str, at: Vec3, size: Vec3) -> InstanceId {
    let id = world.spawn(Object::block());
    world.node_mut(id).unwrap().name = name.into();
    world
        .object_mut(id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = size;
    world
        .set_object_world_frame(id, "Transform", Pose::at(at))
        .unwrap();
    assert!(world.set_instance_parent(id, Some(parent)));
    id
}

#[test]
fn chat_anchor_falls_back_to_head_then_top() {
    let mut world = World::new();
    let root = world.world_root_id();
    let speaker = world.create_instance(ClassId::Object).unwrap();
    assert!(world.set_instance_parent(speaker, Some(root)));
    block(
        &mut world,
        speaker,
        "Torso",
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(2.0, 2.0, 1.0),
    );
    let head = block(
        &mut world,
        speaker,
        "Head",
        Vec3::new(0.0, 2.5, 0.0),
        Vec3::ONE,
    );
    assert_eq!(
        world.bubble_anchor(speaker),
        Some((head, 0.5)),
        "over the head's top"
    );

    let anchor = world.create_instance(ClassId::Object).unwrap();
    world.node_mut(anchor).unwrap().name = crate::world_api::BUBBLE_ANCHOR.into();
    assert!(world.set_instance_parent(anchor, Some(head)));
    assert_eq!(
        world.bubble_anchor(speaker),
        Some((anchor, 0.0)),
        "the game's anchor first"
    );

    let crate_ = block(
        &mut world,
        root,
        "Crate",
        Vec3::new(5.0, 2.0, 0.0),
        Vec3::new(2.0, 4.0, 2.0),
    );
    let (at, lift) = world.bubble_anchor(crate_).unwrap();
    assert_eq!(at, crate_);
    assert!((lift - 2.0).abs() < 1e-4, "{lift}");
}

#[test]
fn missing_player_body_uses_camera_for_prompts() {
    let mut world = World::new_with_context(crate::datamodel::RuntimeContext::Client);
    world.add_player(1, "Player");
    world.set_local_player_id(Some(1));
    let camera = world.current_camera().expect("a World has a camera");
    world
        .instances_mut()
        .component_mut::<CameraComponent>(camera)
        .unwrap()
        .position = Vec3::new(3.0, 4.0, 5.0);
    assert_eq!(world.prompt_eye(1), Some(Vec3::new(3.0, 4.0, 5.0)));
    assert_eq!(
        world.prompt_eye(2),
        None,
        "another player's camera is not here"
    );

    let body = world
        .add_player_with_body(3, "Ada", Vec3::new(10.0, 0.0, 0.0))
        .unwrap();
    let eye = world.prompt_eye(3).unwrap();
    assert_eq!(
        Some(eye),
        world.object_position(body),
        "a body reaches from itself"
    );
}
