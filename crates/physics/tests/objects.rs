use asterune_physics as _;
use asterune_runtime::World;
use asterune_runtime::world_api::{
    BuiltinComponent, Collider, ColliderShape, Geometry, Handle, Object, Renderable, RigidBody,
    Shape, WorldEdit,
};
use glam::Vec3;

fn world() -> World {
    let mut world = World::new();
    world.add_floor();
    world
}

fn step(world: &mut World, seconds: f32) {
    let steps = (seconds * 60.0).round() as usize;
    for _ in 0..steps {
        world.step(1.0 / 60.0);
    }
}

fn position(world: &World, object: Handle<Object>) -> Vec3 {
    world.world_pose(object.id()).expect("an Object").position
}

#[test]
fn compound_body_lands_on_invisible_floor() {
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();

    let floor = scene
        .spawn(
            Object::collider(Vec3::new(20.0, 1.0, 20.0)).named("Floor"),
            root,
        )
        .unwrap();
    let ghost = scene
        .spawn(
            Object::block()
                .named("Ghost")
                .size(Vec3::new(4.0, 0.2, 4.0))
                .at(Vec3::new(0.0, 2.0, 0.0))
                .visual_only(),
            root,
        )
        .unwrap();
    let body = scene
        .spawn(
            Object::body().named("Crate").at(Vec3::new(0.0, 4.0, 0.0)),
            root,
        )
        .unwrap();
    for (name, offset, sensor) in [
        ("Left", Vec3::new(-0.6, 0.0, 0.0), false),
        ("Right", Vec3::new(0.6, 0.0, 0.0), false),
        ("Hitbox", Vec3::new(0.0, 0.0, 0.0), true),
    ] {
        let child = scene.create_object(name, None).unwrap();
        let mut object = scene.object_mut(child).unwrap();
        let mut collider = Collider::primitive(ColliderShape::Box, Vec3::new(1.0, 1.0, 1.0));
        collider.sensor = sensor;
        object
            .add_builtin(BuiltinComponent::Collider(collider))
            .unwrap();
        scene.set_parent(child, Some(body)).unwrap();
        scene
            .object_mut(child)
            .unwrap()
            .set_local_position(offset)
            .unwrap();
    }

    let desc = world.body_of(body.id()).expect("the body is in the scene");
    assert_eq!(desc.colliders.len(), 3, "the body owns all three colliders");
    let plastic = asterune_runtime::enums::material_physical_properties(
        asterune_runtime::enums::MATERIAL_PLASTIC,
    )
    .density;
    assert!(
        (desc.mass - 2.0 * plastic).abs() < 1e-3,
        "two solid colliders weigh, the sensor adds nothing: {} vs {}",
        desc.mass,
        2.0 * plastic
    );
    assert!(world.body_of(ghost.id()).is_none(), "a visual has no body");

    step(&mut world, 3.0);

    let crate_at = position(&world, body);
    assert!(
        (crate_at.y - 1.0).abs() < 0.08,
        "the crate fell through the visual and rests on the invisible floor: {crate_at}"
    );
    let left = world
        .instances()
        .find_first_child(body.id(), "Left", false)
        .unwrap();
    let left_at = world.world_pose(left).unwrap().position;
    let body_pose = world.world_pose(body.id()).unwrap();
    let expected = body_pose.transform_point(Vec3::new(-0.6, 0.0, 0.0));
    assert!(
        (left_at - expected).length() < 1e-4,
        "a collider follows its body: {left_at} vs {expected}"
    );
    assert!(
        (position(&world, floor).y).abs() < 1e-5,
        "a collider with no body is static"
    );
    assert!(
        (position(&world, ghost).y - 2.0).abs() < 1e-5,
        "a visual-only Object never moves"
    );
}

#[test]
fn queries_include_invisible_floor_and_skip_visual() {
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let floor = scene
        .spawn(
            Object::collider(Vec3::new(20.0, 1.0, 20.0)).named("Floor"),
            root,
        )
        .unwrap();
    scene
        .spawn(
            Object::block()
                .named("Ghost")
                .size(Vec3::new(4.0, 0.2, 4.0))
                .at(Vec3::new(0.0, 2.0, 0.0))
                .visual_only(),
            root,
        )
        .unwrap();
    let hit = world
        .raycast(
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(0.0, -20.0, 0.0),
            &Default::default(),
        )
        .expect("the ray meets the floor");
    assert_eq!(
        hit.instance,
        floor.id(),
        "the visual has no collider to hit"
    );
    assert!((hit.position.y - 0.5).abs() < 1e-4);
}

#[test]
fn collider_reparent_rebinds_body() {
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let a = scene
        .spawn(
            Object::body().named("A").at(Vec3::new(-5.0, 10.0, 0.0)),
            root,
        )
        .unwrap();
    let b = scene
        .spawn(
            Object::body().named("B").at(Vec3::new(5.0, 10.0, 0.0)),
            root,
        )
        .unwrap();
    let piece = scene
        .spawn(
            Object::empty()
                .named("Piece")
                .with(BuiltinComponent::Geometry(Geometry::primitive(
                    Shape::Block,
                    Vec3::ONE,
                )))
                .with(BuiltinComponent::Renderable(Renderable::default()))
                .with(BuiltinComponent::Collider(Collider::default()))
                .at(Vec3::new(-5.0, 10.0, 0.0)),
            a,
        )
        .unwrap();
    assert_eq!(world.body_of(piece.id()).map(|body| body.id), Some(a.id()));
    let mass_a = world.body_of(a.id()).unwrap().mass;
    assert!(mass_a > 1.0, "A weighs its collider");

    assert!(world.set_instance_parent(piece.id(), Some(b.id())));
    assert_eq!(world.body_of(piece.id()).map(|body| body.id), Some(b.id()));
    let scene = world.physics_scene();
    assert!(scene.body(a.id()).unwrap().colliders.is_empty());
    assert_eq!(scene.body(b.id()).unwrap().colliders, vec![piece.id()]);
    let local = scene.collider(piece.id()).unwrap().local.position;
    assert!(
        (local - Vec3::new(-10.0, 0.0, 0.0)).length() < 1e-4,
        "its frame relative to B: {local}"
    );
    drop(scene);
    assert!(
        (world.world_pose(piece.id()).unwrap().position - Vec3::new(-5.0, 10.0, 0.0)).length()
            < 1e-4,
        "reparenting kept the world frame"
    );
    let _ = RigidBody::default();
}

#[test]
fn compound_touch_ends_on_last_contact() {
    use asterune_runtime::world::PartTouch;
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let floor = scene
        .spawn(
            Object::collider(Vec3::new(20.0, 1.0, 20.0)).named("Floor"),
            root,
        )
        .unwrap();
    let body = scene
        .spawn(
            Object::body().named("Crate").at(Vec3::new(0.0, 1.02, 0.0)),
            root,
        )
        .unwrap();
    for (name, offset) in [("Left", -0.6), ("Right", 0.6)] {
        let child = scene.create_object(name, None).unwrap();
        scene
            .object_mut(child)
            .unwrap()
            .add_builtin(BuiltinComponent::Collider(Collider::primitive(
                ColliderShape::Box,
                Vec3::ONE,
            )))
            .unwrap();
        scene.set_parent(child, Some(body)).unwrap();
        scene
            .object_mut(child)
            .unwrap()
            .set_local_position(Vec3::new(offset, 0.0, 0.0))
            .unwrap();
    }
    let mut began = Vec::new();
    let mut ended = Vec::new();
    fn record(world: &mut World, began: &mut Vec<(u64, u64)>, ended: &mut Vec<(u64, u64)>) {
        for touch in world.step_touches() {
            let PartTouch { contact, began: b } = touch;
            let pair = (
                contact.object0.min(contact.object1),
                contact.object0.max(contact.object1),
            );
            if b {
                began.push(pair)
            } else {
                ended.push(pair)
            }
        }
    }
    for _ in 0..120 {
        world.step(1.0 / 60.0);
        record(&mut world, &mut began, &mut ended);
    }
    let whole = (body.id().min(floor.id()), body.id().max(floor.id()));
    assert_eq!(
        began.iter().filter(|pair| **pair == whole).count(),
        1,
        "the body touches once: {began:?}"
    );
    assert_eq!(
        began
            .iter()
            .filter(|pair| pair.0 == floor.id() || pair.1 == floor.id())
            .count(),
        3,
        "each collider reports its own contact, and the body once: {began:?}"
    );
    assert!(ended.is_empty(), "nothing has stopped touching: {ended:?}");

    let mut scene = WorldEdit::new(&mut world);
    scene
        .object_mut(body)
        .unwrap()
        .set_position(Vec3::new(0.0, 10.0, 0.0))
        .unwrap();
    for _ in 0..2 {
        world.step(1.0 / 60.0);
        record(&mut world, &mut began, &mut ended);
    }
    assert_eq!(
        ended.iter().filter(|pair| **pair == whole).count(),
        1,
        "the body stops touching once: {ended:?}"
    );
}

#[test]
fn solver_rebuild_alone_fires_no_touch_events() {
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    scene
        .spawn(
            Object::collider(Vec3::new(20.0, 1.0, 20.0)).named("Floor"),
            root,
        )
        .unwrap();
    let block = scene
        .spawn(
            Object::block().named("Block").at(Vec3::new(0.0, 1.5, 0.0)),
            root,
        )
        .unwrap();
    for _ in 0..90 {
        world.step(1.0 / 60.0);
        world.step_touches();
    }
    world
        .edit_builtin(
            block.id(),
            asterune_runtime::instance::object::ComponentKind::Collider,
            "Collider.Material",
            |object| {
                object.collider.as_mut().unwrap().material =
                    asterune_runtime::enums::MATERIAL_PLASTIC + 1;
            },
        )
        .unwrap();
    for _ in 0..10 {
        world.step(1.0 / 60.0);
        let touches = world.step_touches();
        assert!(
            touches.is_empty(),
            "a rebuild alone changes no contact: {touches:?}"
        );
    }
}

#[test]
fn body_without_solid_collider_defaults_to_unit_mass() {
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let body = scene
        .spawn(
            Object::body().named("Ghost").at(Vec3::new(0.0, 10.0, 0.0)),
            root,
        )
        .unwrap();
    let sensor = scene.create_object("Sensor", None).unwrap();
    let mut collider = Collider::primitive(ColliderShape::Box, Vec3::ONE);
    collider.sensor = true;
    scene
        .object_mut(sensor)
        .unwrap()
        .add_builtin(BuiltinComponent::Collider(collider))
        .unwrap();
    scene.set_parent(sensor, Some(body)).unwrap();
    assert_eq!(world.body_of(body.id()).unwrap().mass, 1.0, "unit mass");
    step(&mut world, 0.5);
    assert!(
        position(&world, body).y < 9.0,
        "it falls: {}",
        position(&world, body)
    );
}

#[test]
fn kinematic_body_follows_parent_motion() {
    use asterune_runtime::instance::object::{BodyMode, ComponentKind, KinematicTarget, Pose};
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let cart = scene
        .spawn(
            Object::empty().named("Cart").at(Vec3::new(0.0, 5.0, 0.0)),
            root,
        )
        .unwrap();
    let car = scene
        .spawn(
            Object::block().named("Car").at(Vec3::new(0.0, 6.0, 0.0)),
            cart,
        )
        .unwrap();
    world
        .edit_builtin(
            car.id(),
            ComponentKind::RigidBody,
            "RigidBody.Mode",
            |object| {
                let body = object.body.as_deref_mut().unwrap();
                body.mode = BodyMode::Kinematic;
                body.target = KinematicTarget::Parent;
            },
        )
        .unwrap();
    let offset = world
        .object(car.id())
        .unwrap()
        .body
        .as_ref()
        .unwrap()
        .parent_offset;
    assert!(
        (offset.position - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5,
        "it keeps its place: {offset:?}"
    );
    for frame in 1..=60 {
        let x = frame as f32 * 0.1;
        world
            .instances_mut()
            .set_world_frame(cart.id(), Pose::at(Vec3::new(x, 5.0, 0.0)));
        world.step(1.0 / 60.0);
    }
    let at = position(&world, car);
    assert!(
        (at - Vec3::new(6.0, 6.0, 0.0)).length() < 1e-3,
        "it rode the cart: {at}"
    );
    let motion = world.collider_motion(car.id()).unwrap();
    assert!(
        (motion.linear.x - 6.0).abs() < 0.5,
        "it moves at the cart's speed: {:?}",
        motion.linear
    );
}

#[test]
fn hinged_body_of_child_colliders_settles_and_sleeps() {
    use asterune_runtime::instance::{ClassId, InstanceComponent};
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    scene
        .spawn(
            Object::collider(Vec3::new(40.0, 1.0, 40.0))
                .named("Floor")
                .at(Vec3::new(0.0, -0.5, 0.0)),
            root,
        )
        .unwrap();
    let cart = scene
        .spawn(
            Object::body().named("Cart").at(Vec3::new(0.0, 2.0, 0.0)),
            root,
        )
        .unwrap();
    for (name, x) in [("Left", -0.6), ("Right", 0.6)] {
        let half = scene.create_object(name, None).unwrap();
        scene
            .object_mut(half)
            .unwrap()
            .add_builtin(BuiltinComponent::Collider(Collider::primitive(
                ColliderShape::Box,
                Vec3::ONE,
            )))
            .unwrap();
        scene.set_parent(half, Some(cart)).unwrap();
        scene
            .object_mut(half)
            .unwrap()
            .set_local_position(Vec3::new(x, 0.0, 0.0))
            .unwrap();
    }
    let wheel = scene
        .spawn(
            Object::ball(1.0)
                .named("Wheel")
                .at(Vec3::new(1.6, 1.8, 0.0)),
            root,
        )
        .unwrap();
    let on_cart = scene.create_object("Axle", None).unwrap();
    scene.set_parent(on_cart, Some(cart)).unwrap();
    scene
        .object_mut(on_cart)
        .unwrap()
        .set_local_position(Vec3::new(1.6, -0.2, 0.0))
        .unwrap();
    let on_wheel = scene.create_object("Hub", None).unwrap();
    scene.set_parent(on_wheel, Some(wheel)).unwrap();
    let hinge = world.create_instance(ClassId::HingeConstraint).unwrap();
    if let Some(node) = world.instances_mut().get_mut(hinge)
        && let InstanceComponent::Constraint(constraint) = &mut node.component
    {
        constraint.base.attachment0 = Some(on_cart.id());
        constraint.base.attachment1 = Some(on_wheel.id());
    }
    world.set_instance_parent(hinge, Some(cart.id()));
    step(&mut world, 8.0);
    assert_eq!(
        world.sleeping_body_count(),
        2,
        "the cart and its wheel are at rest"
    );
}

#[test]
fn limb_contacts_exclude_same_body() {
    use asterune_runtime::world_api::PartTouch;
    let mut world = world();
    let body = world.add_body("Npc", Vec3::ZERO, true).unwrap();
    let post = world.spawn(
        Object::block()
            .anchored()
            .size(Vec3::new(0.5, 4.0, 0.5))
            .at(Vec3::new(0.0, 2.0, 0.0)),
    );
    let limbs: Vec<u64> = world.instances().descendants(body);
    let mut own = 0;
    let mut post_touched = false;
    for _ in 0..30 {
        world.step(1.0 / 60.0);
        for PartTouch { contact, began } in world.step_touches() {
            if !began {
                continue;
            }
            let (a, b) = (contact.object0, contact.object1);
            if limbs.contains(&a) && limbs.contains(&b) {
                own += 1;
            }
            if (a == post && limbs.contains(&b)) || (b == post && limbs.contains(&a)) {
                post_touched = true;
            }
        }
    }
    assert_eq!(own, 0, "limbs of one body never touch each other");
    assert!(post_touched, "the post through the body touches its limbs");
}

#[test]
fn movement_command_wakes_resting_body() {
    use asterune_runtime::world_api::MovementIntent;
    let mut world = world();
    let body = world
        .add_body("Npc", Vec3::new(0.0, 0.5, 0.0), true)
        .unwrap();
    step(&mut world, 2.0);
    let root = world.controller_root(body).unwrap();
    let settled = world.world_pose(root).unwrap().position;
    step(&mut world, 1.0);
    assert!(
        world.world_pose(root).unwrap().position.distance(settled) < 1e-4,
        "at rest it stays put"
    );
    let handle = Handle::<Object>::new(world.scene_id(), body);
    WorldEdit::new(&mut world)
        .movement_mut(handle)
        .unwrap()
        .set_intent(MovementIntent {
            direction: Vec3::X,
            jump: false,
            relative: false,
        })
        .unwrap();
    step(&mut world, 1.0);
    let walked = world.world_pose(root).unwrap().position;
    assert!(
        walked.x - settled.x > 2.0,
        "told to walk, it walks: {settled} -> {walked}"
    );
}

#[test]
fn gravity_scale_change_wakes_sleeping_body() {
    let mut world = world();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let ball = scene
        .spawn(Object::ball(1.0).at(Vec3::new(0.0, 100.0, 0.0)), root)
        .unwrap();
    scene
        .component_mut::<RigidBody>(ball)
        .unwrap()
        .set_gravity_scale(0.0)
        .unwrap();
    step(&mut world, 2.0);
    assert_eq!(world.sleeping_body_count(), 1);
    assert_eq!(position(&world, ball).y, 100.0);

    WorldEdit::new(&mut world)
        .component_mut::<RigidBody>(ball)
        .unwrap()
        .set_gravity_scale(1.0)
        .unwrap();
    step(&mut world, 1.0);
    let y = position(&world, ball).y;
    assert!(y < 97.0, "still at {y}");
}
