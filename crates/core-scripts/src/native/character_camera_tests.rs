use asterune_game_core::WorldRef;
use asterune_game_core::input::InputEvent;
use asterune_game_core::input_actions::InputAssets;
use asterune_game_core::instance::object::{
    BuiltinComponent, CameraRig, ImpulseSource, Orbit, PanTilt,
};
use asterune_game_core::native::Role;
use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, run_frame};
use asterune_game_core::world::World;
use asterune_game_core::world_api::{Handle, Object, Vec3, WorldEdit, WorldRead};

use super::character_camera::{LOOK_CONTEXT, RIG_NAME};
use crate::test_support::no_game;

const INPUT: &str = include_str!("../../../../engine/packages/asterune/character/input.json");
const WHEEL: u32 = 3;
const RIGHT_BUTTON: u32 = 1;

struct Solo(WorldRef);

impl FrameHost for Solo {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        None
    }

    fn world(&self) -> &WorldRef {
        &self.0
    }

    fn run(&mut self, system: HostSystem, frame: &mut Frame) {
        if system == HostSystem::CameraBrain {
            self.0.borrow_mut().step_camera_brain(frame.dt(), Some(1));
        }
    }
}

impl Solo {
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            let mut frame = Frame::new(1.0 / 60.0, Role::Solo);
            run_frame(self, &mut frame);
        }
    }

    fn input(&self, input_type: u32, state: u32, scroll: f32) {
        self.0.borrow_mut().dispatch_input(
            InputEvent {
                input_type,
                state,
                key_code: 0,
                position: Vec3::new(0.0, 0.0, scroll),
                delta: Vec3::new(0.0, 0.0, scroll),
            },
            false,
        );
    }

    fn rig(&self) -> Handle<Object> {
        let world = self.0.borrow();
        let read = WorldRead::new(&world);
        let id = world
            .instances()
            .find_first_child(world.world_root_id(), RIG_NAME, true)
            .expect("the package made its rig");
        read.handle::<Object>(id).unwrap()
    }

    fn orbit(&self) -> Orbit {
        let rig = self.rig();
        let world = self.0.borrow();
        WorldRead::new(&world)
            .component::<Orbit>(rig)
            .unwrap()
            .data()
            .clone()
    }

    fn camera(&self) -> (Vec3, asterune_game_core::world_api::Quat) {
        let world = self.0.borrow();
        let id = world.current_camera().unwrap();
        let camera = world
            .instances()
            .component::<asterune_game_core::instance::CameraComponent>(id)
            .unwrap();
        (camera.position, camera.rotation)
    }

    fn head(&self) -> Vec3 {
        let world = self.0.borrow();
        let head = world.body_child(1, "Head").expect("a head");
        world.object_position(head).unwrap()
    }

    fn body_drawn(&self) -> bool {
        let world = self.0.borrow();
        body_drawn_by(&world, world.current_camera().unwrap())
    }

    fn facing(&self) -> bool {
        let world = self.0.borrow();
        let read = WorldRead::new(&world);
        let body = read.player(1).unwrap().controlled().expect("a body");
        read.movement(body).unwrap().face_camera()
    }

    fn looking(&self) -> bool {
        self.0
            .borrow()
            .input_bindings()
            .active_contexts()
            .contains(&LOOK_CONTEXT)
    }
}

fn solo(native: bool) -> (Solo, Option<asterune_game_core::scripting::ScriptHost>) {
    let world = WorldRef::new(World::new_with_context(
        asterune_game_core::datamodel::RuntimeContext::Client,
    ));
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.read().world_root();
        scene
            .spawn(
                Object::block()
                    .size(Vec3::new(200.0, 1.0, 200.0))
                    .anchored()
                    .at(Vec3::new(0.0, -0.5, 0.0)),
                root,
            )
            .unwrap();
        world.add_player_with_body(1, "Walker", Vec3::ZERO);
        world.set_local_player_id(Some(1));
        world.set_input_assets(
            InputAssets::from_json(INPUT, Some("@asterune/character"), "input.json").unwrap(),
        );
        let scripts: &[asterune_game_core::native::CoreScript] = if native {
            &[super::character_camera::SCRIPT]
        } else {
            &[]
        };
        world.install_game(Role::Solo, scripts, no_game).unwrap();
    }
    let host = (!native).then(|| {
        let host =
            asterune_game_core::scripting::ScriptHost::new_client(world.clone(), "Twin").unwrap();
        host.set_local_player_id(1);
        host.run_internal(super::character_camera::ASTRA_TWIN, "Client.Camera")
            .unwrap();
        host
    });
    (Solo(world), host)
}

fn plays_as_the_package_camera(mut game: Solo, step: &dyn Fn(&mut Solo, usize)) {
    step(&mut game, 2);
    let rig = game.rig();
    {
        let world = game.0.borrow();
        let read = WorldRead::new(&world);
        assert!(
            read.component::<CameraRig>(rig).unwrap().enabled,
            "on behind the body"
        );
        assert_eq!(world.live_camera_rig(), Some(rig.id()));
        assert!(
            !world.instances().get(rig.id()).unwrap().archivable,
            "never saved"
        );
    }
    let (eye, rotation) = game.camera();
    let head = game.head();
    assert!((eye.distance(head) - 12.5).abs() < 0.1, "{eye}");
    assert!(eye.y > head.y + 2.0);
    let forward = rotation * -Vec3::Z;
    assert!(forward.dot((head - eye).normalize()) > 0.999, "{forward}");
    assert!(!game.looking());

    let source = {
        let mut world = game.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.read().world_root();
        scene
            .spawn(
                Object::empty().with(BuiltinComponent::ImpulseSource(ImpulseSource {
                    strength: 1.0,
                    duration: 0.5,
                    radius: 0.0,
                    ..Default::default()
                })),
                root,
            )
            .unwrap()
    };
    let above = |game: &Solo| game.camera().0.y - game.head().y;
    let resting = above(&game);
    assert!(game.0.borrow_mut().generate_impulse(source.id(), 1.0));
    step(&mut game, 15);
    let shaken = above(&game);
    assert!(
        (resting - shaken - 1.0).abs() < 0.1,
        "a bump down: {resting} -> {shaken}"
    );
    step(&mut game, 20);

    game.input(WHEEL, 1, 1.0);
    step(&mut game, 1);
    assert!(
        (game.orbit().distance - 10.0).abs() < 1e-3,
        "{}",
        game.orbit().distance
    );
    let drawn_as_seen = |game: &Solo| {
        let at_head = game.camera().0.distance(game.head()) < 0.05;
        assert_eq!(
            game.body_drawn(),
            !at_head,
            "the body is drawn just when the camera is out of the head"
        );
    };
    for _ in 0..20 {
        game.input(WHEEL, 1, 1.0);
        step(&mut game, 1);
        drawn_as_seen(&game);
    }
    step(&mut game, 1);
    assert!(game.orbit().distance < 1.26);
    let (eye, _) = game.camera();
    let head = game.head();
    assert!(
        eye.distance(head) < 0.05,
        "first person: at the head {eye} {head}"
    );
    assert!(game.looking(), "first person: the mouse looks");
    assert!(
        game.facing(),
        "first person: the body turns with the camera"
    );
    assert!(!game.body_drawn(), "first person: the body is not drawn");
    assert!(
        game.0.borrow().input().mouse().is_locked(),
        "and the cursor is locked"
    );

    game.input(WHEEL, 1, -1.0);
    step(&mut game, 1);
    drawn_as_seen(&game);
    step(&mut game, 1);
    drawn_as_seen(&game);
    assert!(
        game.orbit().distance >= 1.26,
        "one notch out: {}",
        game.orbit().distance
    );
    assert!(game.body_drawn(), "one notch out: the body is drawn");
    for _ in 0..19 {
        game.input(WHEEL, 1, -1.0);
        step(&mut game, 1);
        drawn_as_seen(&game);
    }
    step(&mut game, 1);
    assert!(game.orbit().distance > 5.0);
    assert!(!game.looking());
    assert!(
        !game.facing(),
        "out of first person, the body faces the way it walks"
    );
    assert!(game.body_drawn(), "and is drawn again");
    assert!(
        !game.0.borrow().input().mouse().is_locked(),
        "the cursor is free again"
    );
    game.input(RIGHT_BUTTON, 0, 0.0);
    step(&mut game, 2);
    assert!(game.looking(), "the right button held turns with the mouse");
    let yaw = {
        let world = game.0.borrow();
        WorldRead::new(&world)
            .component::<PanTilt>(rig)
            .unwrap()
            .yaw
    };
    game.0.borrow_mut().dispatch_input(
        InputEvent {
            input_type: asterune_game_core::enums::USER_INPUT_TYPE_MOUSE_MOVEMENT,
            state: 1,
            key_code: 0,
            position: Vec3::ZERO,
            delta: Vec3::new(100.0, 0.0, 0.0),
        },
        false,
    );
    step(&mut game, 1);
    let turned = {
        let world = game.0.borrow();
        WorldRead::new(&world)
            .component::<PanTilt>(rig)
            .unwrap()
            .yaw
    };
    let by = (yaw - turned).rem_euclid(360.0);
    assert!(
        (by - 40.0).abs() < 0.5,
        "100 pixels right turn it 40° right: {yaw} -> {turned}"
    );
    game.input(RIGHT_BUTTON, 2, 0.0);
    step(&mut game, 2);
    assert!(!game.looking());

    game.0.borrow_mut().control(1, None).unwrap();
    step(&mut game, 2);
    let world = game.0.borrow();
    assert!(
        !WorldRead::new(&world)
            .component::<CameraRig>(rig)
            .unwrap()
            .enabled
    );
    assert_eq!(world.live_camera_rig(), None);
}

#[test]
fn native_camera_orbits_and_enters_first_person() {
    let (game, _) = solo(true);
    plays_as_the_package_camera(game, &|game, count| game.frames(count));
}

#[test]
fn astra_camera_orbits_and_enters_first_person() {
    let (game, host) = solo(false);
    let host = host.unwrap();
    plays_as_the_package_camera(game, &|game, count| {
        let _ = game;
        for _ in 0..count {
            host.step_with_world(1.0 / 60.0);
        }
        for log in host.drain_logs() {
            assert!(
                log.level != asterune_game_core::ScriptLogLevel::Error,
                "{}",
                log.message
            );
        }
    });
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn plays_split_screen(mut game: Solo, step: &dyn Fn(&mut Solo, usize)) {
    step(&mut game, 2);
    let two = game
        .0
        .borrow_mut()
        .add_local_player(1, Some("Two"))
        .unwrap();
    {
        let mut world = game.0.borrow_mut();
        let body = world
            .add_body("Two", Vec3::new(20.0, 0.0, 0.0), false)
            .unwrap();
        world.control(two, Some(body)).unwrap();
    }
    step(&mut game, 3);
    {
        let world = game.0.borrow();
        let rig = |name: &str| {
            world
                .instances()
                .find_first_child(world.world_root_id(), name, false)
                .unwrap_or_else(|| panic!("{name}"))
        };
        let (first, second) = (rig(RIG_NAME), rig(&format!("{RIG_NAME}2")));
        let channels = |id| {
            WorldRead::new(&world)
                .component::<CameraRig>(WorldRead::new(&world).handle::<Object>(id).unwrap())
                .unwrap()
                .channels
        };
        assert_eq!((channels(first), channels(second)), (1, 2));
        let camera = world.player_camera(two).expect("their own camera");
        assert_eq!(mask(&world, world.current_camera().unwrap()), 1);
        assert_eq!(mask(&world, camera), 2);
        assert_eq!(world.live_camera_rig(), Some(first));
        assert_eq!(world.camera_live_rig(camera), Some(second));
        let eye = match &world.node(camera).unwrap().component {
            asterune_game_core::instance::InstanceComponent::Camera(camera) => camera.position,
            _ => unreachable!(),
        };
        assert!(eye.x > 10.0, "behind their own body: {eye}");
    }
    assert!(game.0.borrow_mut().remove_local_player(two));
    step(&mut game, 2);
    let world = game.0.borrow();
    assert!(
        world
            .instances()
            .find_first_child(world.world_root_id(), &format!("{RIG_NAME}2"), false)
            .is_none(),
        "their rig went with them"
    );
    assert_eq!(
        mask(&world, world.current_camera().unwrap()),
        u32::MAX,
        "the channels whole again"
    );
}

fn mask(world: &World, id: u64) -> u32 {
    match &world.node(id).unwrap().component {
        asterune_game_core::instance::InstanceComponent::Camera(camera) => camera.channel_mask,
        _ => unreachable!(),
    }
}

#[test]
fn package_camera_splits_screen() {
    let (game, _) = solo(true);
    plays_split_screen(game, &|game, count| game.frames(count));
}

#[test]
fn astra_camera_splits_screen() {
    let (game, host) = solo(false);
    let host = host.unwrap();
    plays_split_screen(game, &|game, count| {
        let _ = game;
        for _ in 0..count {
            host.step_with_world(1.0 / 60.0);
        }
        for log in host.drain_logs() {
            assert!(
                log.level != asterune_game_core::ScriptLogLevel::Error,
                "{}",
                log.message
            );
        }
    });
}

fn adopts_the_scenes_rig(mut game: Solo, step: &dyn Fn(&mut Solo, usize)) {
    let placed = {
        let mut world = game.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let world_root = scene.read().world_root();
        let root = scene
            .spawn(Object::empty().named("main"), world_root)
            .unwrap();
        let spec = Object::empty()
            .named(RIG_NAME)
            .with(BuiltinComponent::CameraRig(CameraRig {
                priority: 10,
                ..Default::default()
            }))
            .with(BuiltinComponent::Orbit(Orbit {
                max_distance: 0.0,
                first_person_below: super::character_camera::FIRST_PERSON_BELOW,
                ..Default::default()
            }));
        scene.spawn(spec, root).unwrap()
    };
    step(&mut game, 3);
    assert_eq!(game.rig(), placed, "the scene's rig is the package's");
    let body = game.0.borrow().controlled_by(1).expect("a body");
    assert_eq!(game.orbit().target, Some(body));
    assert_eq!(game.orbit().max_distance, 0.0, "the scene's distances stay");
    let world = game.0.borrow();
    let read = WorldRead::new(&world);
    assert_eq!(
        read.component::<PanTilt>(placed).unwrap().data().action,
        super::character_camera::LOOK,
        "it looks with the package's action"
    );
    assert!(read.component::<CameraRig>(placed).unwrap().enabled);
    drop(world);
    assert!(
        game.looking(),
        "first person: the mouse looks, the cursor locks"
    );
    let world = game.0.borrow();
    let made = world
        .instances()
        .find_first_child(world.world_root_id(), RIG_NAME, false);
    assert_eq!(made, None, "no second rig");
}

#[test]
fn native_camera_adopts_scene_rig() {
    let (game, _) = solo(true);
    adopts_the_scenes_rig(game, &|game, count| game.frames(count));
}

#[test]
fn astra_camera_adopts_scene_rig() {
    let (game, host) = solo(false);
    let host = host.unwrap();
    adopts_the_scenes_rig(game, &|game, count| {
        let _ = game;
        for _ in 0..count {
            host.step_with_world(1.0 / 60.0);
        }
        for log in host.drain_logs() {
            assert!(
                log.level != asterune_game_core::ScriptLogLevel::Error,
                "{}",
                log.message
            );
        }
    });
    let module = include_str!("../../../../engine/packages/asterune/character/Shared/init.astra");
    host.run_internal(
        &format!(
            "local Character = (function()\n{module}\nend)()\n\
             _G.cameraParent = Character.Camera().Parent.Name"
        ),
        "Character.Camera",
    )
    .unwrap();
    host.step_with_world(1.0 / 60.0);
    host.run_internal(
        "assert(_G.cameraParent == 'main', tostring(_G.cameraParent))",
        "check",
    )
    .unwrap();
    for log in host.drain_logs() {
        assert!(
            log.level != asterune_game_core::ScriptLogLevel::Error,
            "{}",
            log.message
        );
    }
}

fn body_drawn_by(world: &World, camera: u64) -> bool {
    let culling = world
        .instances()
        .component::<asterune_game_core::instance::CameraComponent>(camera)
        .unwrap()
        .culling_mask;
    let root = world.body_child(1, "RootPart").unwrap();
    let [shell, joints] = ["Shell", "Joints"].map(|name| {
        let part = world
            .instances()
            .find_first_child(root, name, false)
            .unwrap();
        let look = world.object(part).unwrap().renderable.as_ref().unwrap();
        assert!(look.visible);
        look.visibility_mask & culling != 0
    });
    assert_eq!(shell, joints, "both surfaces share camera visibility");
    shell
}

fn hides_the_body_from_its_own_camera_alone(mut game: Solo, step: &dyn Fn(&mut Solo, usize)) {
    step(&mut game, 2);
    let two = game
        .0
        .borrow_mut()
        .add_local_player(1, Some("Two"))
        .unwrap();
    {
        let mut world = game.0.borrow_mut();
        let body = world
            .add_body("Two", Vec3::new(20.0, 0.0, 0.0), false)
            .unwrap();
        world.control(two, Some(body)).unwrap();
    }
    step(&mut game, 2);
    let rig = game.rig();
    {
        let mut world = game.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .component_mut::<Orbit>(rig)
            .unwrap()
            .edit("Orbit.Distance", |orbit| orbit.distance = 0.0)
            .unwrap();
    }
    step(&mut game, 3);
    let (one_camera, two_camera) = {
        let world = game.0.borrow();
        (
            world.current_camera().unwrap(),
            world.player_camera(two).unwrap(),
        )
    };
    assert!(game.facing(), "first person");
    assert!(!game.body_drawn(), "not drawn by their own camera");
    assert!(
        body_drawn_by(&game.0.borrow(), two_camera),
        "but by the other player's"
    );

    let cutscene = {
        let mut world = game.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.read().world_root();
        scene
            .spawn(
                Object::empty()
                    .named("Cutscene")
                    .with(BuiltinComponent::CameraRig(CameraRig {
                        priority: 100,
                        channels: 1,
                        enabled: true,
                        ..Default::default()
                    })),
                root,
            )
            .unwrap()
    };
    step(&mut game, 3);
    assert_eq!(
        game.0.borrow().camera_live_rig(one_camera),
        Some(cutscene.id())
    );
    assert!(game.body_drawn(), "the cutscene shows the body");
    game.0
        .borrow_mut()
        .instances_mut()
        .destroy(cutscene.id())
        .unwrap();
    step(&mut game, 3);
    assert!(!game.body_drawn(), "back in the head");

    let second = {
        let world = game.0.borrow();
        let id = world
            .instances()
            .find_first_child(world.world_root_id(), &format!("{RIG_NAME}2"), false)
            .unwrap();
        WorldRead::new(&world).handle::<Object>(id).unwrap()
    };
    {
        let mut world = game.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .component_mut::<Orbit>(second)
            .unwrap()
            .edit("Orbit.Distance", |orbit| orbit.distance = 0.0)
            .unwrap();
    }
    step(&mut game, 3);
    let their_shell = {
        let world = game.0.borrow();
        let root = world.body_child(two, "RootPart").unwrap();
        world
            .instances()
            .find_first_child(root, "Shell", false)
            .unwrap()
    };
    let layers = |game: &Solo| {
        game.0
            .borrow()
            .object(their_shell)
            .unwrap()
            .renderable
            .as_ref()
            .unwrap()
            .visibility_mask
    };
    assert_ne!(layers(&game), 1, "hidden from their camera");
    assert!(game.0.borrow_mut().remove_local_player(two));
    step(&mut game, 2);
    assert_eq!(layers(&game), 1, "back on its own layer");
}

#[test]
fn native_camera_hides_only_local_body() {
    let (game, _) = solo(true);
    hides_the_body_from_its_own_camera_alone(game, &|game, count| game.frames(count));
}

#[test]
fn astra_camera_hides_only_local_body() {
    let (game, host) = solo(false);
    let host = host.unwrap();
    hides_the_body_from_its_own_camera_alone(game, &|game, count| {
        let _ = game;
        for _ in 0..count {
            host.step_with_world(1.0 / 60.0);
        }
        for log in host.drain_logs() {
            assert!(
                log.level != asterune_game_core::ScriptLogLevel::Error,
                "{}",
                log.message
            );
        }
    });
}

fn own_body(game: &Solo, fields: &[(&str, bool)]) {
    use super::character_spawn::{FIRST_PERSON_BODY, components};
    let rig = game.rig();
    let mut world = game.0.borrow_mut();
    for component in components() {
        world.instances_mut().define_component(component).unwrap();
    }
    let mut scene = WorldEdit::new(&mut world);
    scene.add_component(rig, FIRST_PERSON_BODY, &[]).unwrap();
    for (field, on) in fields {
        scene
            .set_component_field(
                rig,
                FIRST_PERSON_BODY,
                field,
                asterune_game_core::world_api::FieldValue::Bool(*on),
            )
            .unwrap();
    }
}

fn shows_a_body_below_its_own_camera(mut game: Solo, step: &dyn Fn(&mut Solo, usize)) {
    use asterune_game_core::instance::object::Renderable;
    use asterune_game_core::instance::{InstanceId, JointComponent};
    let zoom = |game: &Solo, distance: f32| {
        let rig = game.rig();
        let mut world = game.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let mut orbit = scene.component_mut::<Orbit>(rig).unwrap();
        orbit
            .edit("Orbit.Distance", |orbit| orbit.distance = distance)
            .unwrap();
    };
    let look = |game: &Solo, part: InstanceId| -> Renderable {
        let world = game.0.borrow();
        world.object(part).unwrap().renderable.clone().unwrap()
    };
    let shell = {
        let world = game.0.borrow();
        let root = world.body_child(1, "RootPart").unwrap();
        world.instances().find_first_child(root, "Shell", false)
    }
    .unwrap();
    let under = |game: &Solo, name: &str| {
        let world = game.0.borrow();
        world.instances().find_first_child(shell, name, false)
    };
    let copy = |game: &Solo| under(game, "FirstPerson");
    let shade = |game: &Solo| under(game, "FirstPersonShadow");
    let reach = |game: &Solo, part: InstanceId| {
        let world = game.0.borrow();
        let root = world.body_child(1, "RootPart").unwrap();
        let root = world.world_pose(root).unwrap();
        let hand = world.body_child(1, "RightHand").unwrap();
        let hand = world.world_pose(hand).unwrap().position;
        let pose = world.world_pose(part).unwrap();
        let posed = world.posed_geometry(part).unwrap();
        let (mut top, mut near) = (f32::MIN, f32::MAX);
        for vertex in posed.iter() {
            let at = pose.position + pose.rotation * Vec3::from_array(vertex.position);
            top = top.max(at.y - root.position.y);
            near = near.min(at.distance(hand));
        }
        (top, near)
    };
    let hangs = |game: &Solo| {
        let world = game.0.borrow();
        let joint = world
            .instances()
            .walk_descendants(world.player_body(1).unwrap())
            .find(|id| world.instances().get(*id).unwrap().name == "RootJoint")
            .unwrap();
        let joint = world
            .instances()
            .component::<JointComponent>(joint)
            .unwrap();
        (joint.c0_position, joint.c0_rotation)
    };
    step(&mut game, 2);
    let (before, hung) = (look(&game, shell), hangs(&game));
    let (whole_top, whole_near) = reach(&game, shell);
    assert!(whole_near < 0.06, "{whole_near}");
    zoom(&game, 0.0);
    step(&mut game, 3);
    assert!(look(&game, shell).cast_shadow, "unseen, but it casts");
    assert_eq!(copy(&game), None);

    own_body(&game, &[("Visible", true)]);
    step(&mut game, 60);
    let seen = copy(&game).expect("the body its player sees");
    let camera = game.0.borrow().current_camera().unwrap();
    let culling = {
        let world = game.0.borrow();
        world
            .instances()
            .component::<asterune_game_core::instance::CameraComponent>(camera)
            .unwrap()
            .culling_mask
    };
    let drawn = look(&game, seen);
    assert!(drawn.visibility_mask & culling != 0 && !drawn.cast_shadow);
    let cast = look(&game, shell);
    assert!(cast.visibility_mask & culling == 0 && cast.cast_shadow);
    let (top, near) = reach(&game, seen);
    assert!(top < whole_top - 0.15, "no head: {top} of {whole_top}");
    assert!(near < 0.06, "its arms: {near}");
    let neck = {
        let world = game.0.borrow();
        let root = world
            .world_pose(world.body_child(1, "RootPart").unwrap())
            .unwrap();
        let neck = world
            .world_pose(world.body_child(1, "Neck_01").unwrap())
            .unwrap();
        root.rotation.inverse() * (neck.position - root.position)
    };
    assert!((neck.z - 0.16).abs() < 0.03, "behind the camera: {neck}");

    own_body(&game, &[("Arms", false)]);
    step(&mut game, 2);
    let casts = shade(&game).expect("what casts");
    let (_, near) = reach(&game, seen);
    let (cast_top, cast_near) = reach(&game, casts);
    assert!(near > 0.1 && cast_near > 0.1, "no arms: {near} {cast_near}");
    assert!((cast_top - whole_top).abs() < 0.1, "the head does");
    let cast = look(&game, casts);
    assert!(cast.cast_shadow && cast.visibility_mask == 0);
    let others = look(&game, shell);
    assert!(!others.cast_shadow && others.visibility_mask & !culling != 0);
    let (_, near) = reach(&game, shell);
    assert!(near < 0.06, "another camera sees the arms: {near}");

    own_body(&game, &[("Shadow", false)]);
    step(&mut game, 2);
    assert!(!look(&game, shell).cast_shadow && shade(&game).is_none());

    own_body(&game, &[("Shadow", true)]);
    step(&mut game, 2);
    assert!(shade(&game).is_some());

    zoom(&game, 10.0);
    step(&mut game, 60);
    assert_eq!(look(&game, shell), before, "as it was out of first person");
    assert_eq!((copy(&game), shade(&game)), (None, None));
    assert_eq!(hangs(&game), hung, "the body hangs where it did");
}

#[test]
fn first_person_body_excludes_head() {
    for native in [true, false] {
        let (game, host) = solo(native);
        let host = host.unwrap_or_else(|| {
            let host =
                asterune_game_core::scripting::ScriptHost::new_client(game.0.clone(), "Pose")
                    .unwrap();
            host.set_local_player_id(1);
            host
        });
        shows_a_body_below_its_own_camera(game, &|_, count| {
            for _ in 0..count {
                host.step_with_world(1.0 / 60.0);
            }
            for log in host.drain_logs() {
                assert!(
                    log.level != asterune_game_core::ScriptLogLevel::Error,
                    "{}",
                    log.message
                );
            }
        });
    }
}

#[test]
fn first_person_copy_survives_unarchivable_parts_and_respawns() {
    for native in [true, false] {
        let (mut game, host) = solo(native);
        let shell = |game: &Solo| {
            let world = game.0.borrow();
            let root = world.body_child(1, "RootPart").unwrap();
            let shell = world.instances().find_first_child(root, "Shell", false);
            shell.unwrap()
        };
        let step = |game: &mut Solo, count: usize| {
            game.frames(count);
            let Some(host) = &host else { return };
            for _ in 0..count {
                host.step(1.0 / 60.0);
            }
            crate::test_support::no_errors(host);
        };
        let copied = |game: &Solo| {
            let world = game.0.borrow();
            let copy = world
                .instances()
                .find_first_child(shell(game), "FirstPerson", false);
            copy.is_some()
        };
        let unarchivable = |game: &Solo| {
            let shell = shell(game);
            let mut world = game.0.borrow_mut();
            world.instances_mut().get_mut(shell).unwrap().archivable = false;
        };
        step(&mut game, 2);
        unarchivable(&game);
        own_body(&game, &[("Visible", true)]);
        {
            let rig = game.rig();
            let mut world = game.0.borrow_mut();
            let mut scene = WorldEdit::new(&mut world);
            let mut orbit = scene.component_mut::<Orbit>(rig).unwrap();
            orbit
                .edit("Orbit.Distance", |orbit| orbit.distance = 0.0)
                .unwrap();
        }
        step(&mut game, 60);
        assert!(copied(&game), "native {native}");
        {
            let world = game.0.borrow();
            let shell = world.instances().get(shell(&game)).unwrap();
            assert!(!shell.archivable, "native {native}: left as it was");
        }

        {
            let mut world = game.0.borrow_mut();
            let body = world.player_body(1).unwrap();
            world.instances_mut().destroy(body).unwrap();
        }
        step(&mut game, 2);
        {
            let mut world = game.0.borrow_mut();
            let body = world.add_body("Walker", Vec3::ZERO, false).unwrap();
            world.control(1, Some(body)).unwrap();
        }
        unarchivable(&game);
        step(&mut game, 60);
        assert!(copied(&game), "native {native}: on the fresh body");
    }
}
