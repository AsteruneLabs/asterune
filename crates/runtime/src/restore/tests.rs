use serde::{Deserialize, Serialize};

use super::*;
use crate::WorldRef;
use crate::animation::player::AnimationTarget;
use crate::instance::{ClassId, InstanceComponent};
use crate::native::{Res, ResMut, Stage, WorldEdit};
use crate::schedule::{Frame, FrameHost, HostSystem, run_frame};
use crate::world::SimulationAuthority;
use crate::world_api::{Color, Handle};

#[derive(Serialize, Deserialize)]
struct Score {
    points: u32,
    favourite: Option<Handle<crate::world_api::Object>>,
    track: Option<TrackId>,
    mote: Option<u64>,
}

struct Session(u32);

struct Scratch(u32);

fn score(mut score: ResMut<Score>, session: Res<Session>, mut scratch: ResMut<Scratch>) {
    score.points += 1;
    scratch.0 += session.0;
}

fn install(app: &mut App) -> crate::native::Result {
    app.insert_snapshot_resource(
        "test.Score",
        Score {
            points: 0,
            favourite: None,
            track: None,
            mote: None,
        },
    );
    app.insert_transient_resource(Session(1), "a session's handshake is made again");
    app.insert_resource(Scratch(0));
    app.add_system("test.score", Stage::BeforeSimulation, score)?;
    Ok(())
}

struct Bare(WorldRef);

impl FrameHost for Bare {
    fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
        None
    }

    fn world(&self) -> &WorldRef {
        &self.0
    }

    fn run(&mut self, _: HostSystem, _: &mut Frame) {}
}

fn frames(host: &mut Bare, count: usize) {
    for _ in 0..count {
        let mut frame = Frame::new(1.0 / 60.0, Role::Solo)
            .with_world_step(1.0 / 60.0, SimulationAuthority::Standalone);
        run_frame(host, &mut frame);
    }
}

fn points(world: &World) -> u32 {
    world
        .native()
        .unwrap()
        .resources()
        .get::<Score>()
        .unwrap()
        .points
}

#[test]
fn restart_keeps_declared_state_references_and_playback() {
    let mut world = World::new();
    world.install_game(Role::Solo, &[], install).unwrap();
    let (part, track) = {
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root();
        let part = scene
            .spawn(
                crate::world_api::Object::block().color(Color::new(0.9, 0.1, 0.2)),
                root,
            )
            .unwrap();
        let animation: Handle<crate::world_api::Animation> = scene.create_detached().unwrap();
        let track = scene
            .load_track(AnimationTarget::Model(root.id()), animation)
            .unwrap();
        scene.play_track(track, 0.0, 0.8, 1.5).unwrap();
        (part, track)
    };
    let pointer = world.create_instance(ClassId::Weld).unwrap();
    world.node_mut(pointer).unwrap().component =
        InstanceComponent::PartLink(crate::instance::PartLinkComponent {
            kind: crate::instance::PartLinkKind::Weld,
            object0: Some(part.id()),
            object1: None,
            enabled: true,
            captured: None,
        });
    let root = world.world_root_id();
    world.set_instance_parent(pointer, Some(root));
    {
        let resources = world.native_mut().unwrap().resources_mut();
        let score = resources.get_mut::<Score>().unwrap();
        score.favourite = Some(part);
        score.track = Some(track);
    }
    let mote = {
        let entities = world.entities_mut();
        let owner = entities.owner_for(part.id());
        entities.world_mut().spawn_owned(
            owner,
            (crate::entities::Transform {
                position: glam::Vec3::new(1.0, 2.0, 3.0),
                rotation: glam::Quat::IDENTITY,
                scale: 1.0,
            },),
        )
    };
    world
        .native_mut()
        .unwrap()
        .resources_mut()
        .get_mut::<Score>()
        .unwrap()
        .mote = Some(mote.to_bits());
    world.set_default_controls_enabled(false);
    let mut host = Bare(WorldRef::new(world));
    frames(&mut host, 10);
    let before = points(&host.0.borrow());
    assert_eq!(before, 10);

    let bytes = host.0.borrow().capture().unwrap().to_bytes().unwrap();
    let snapshot = WorldSnapshot::from_bytes(&bytes).unwrap();
    let (restored, report) = World::restore(snapshot, Role::Solo, &[], install).unwrap();

    assert_eq!(points(&restored), before, "declared state is restored");
    let score = restored
        .native()
        .unwrap()
        .resources()
        .get::<Score>()
        .unwrap();
    let favourite = score.favourite.expect("the handle is restored");
    let scene = crate::world_api::WorldRead::new(&restored);
    let colour = scene
        .component::<crate::world_api::Renderable>(favourite)
        .expect("a kept handle resolves after the restart")
        .color3();
    assert!(
        (colour.r - 0.9).abs() <= 1.0 / 255.0,
        "non-default values are kept: {colour:?}"
    );
    match &restored.node(pointer).unwrap().component {
        InstanceComponent::PartLink(link) => {
            assert_eq!(
                link.object0,
                Some(part.id()),
                "instance references are kept"
            );
        }
        other => panic!("the weld came back as {other:?}"),
    }
    let track_state = restored
        .animations()
        .track(track)
        .expect("the track keeps its ID");
    assert!(track_state.is_playing() && (track_state.speed() - 1.5).abs() < 1e-6);
    assert!(
        !restored.default_controls_enabled(),
        "the controls switch is kept"
    );
    let mote = asterune_entities::Entity::from_bits(score.mote.unwrap());
    let transform = restored
        .entities()
        .world()
        .get::<crate::entities::Transform>(mote)
        .expect("an entity comes back under its handle");
    assert_eq!(transform.position, glam::Vec3::new(1.0, 2.0, 3.0));
    let owner = restored.entities().world().owner_of(mote).unwrap();
    assert_eq!(
        restored.entities().instance_of(owner),
        Some(part.id()),
        "and its owner is still the part"
    );
    assert_eq!(
        report.restored,
        ["asterune.Time", "test.Score", "1 entities"]
    );
    assert!(
        report
            .resets
            .iter()
            .any(|(what, why)| what.ends_with("Session")
                && why == "a session's handshake is made again"),
        "transient state is reported with its reason: {report:?}"
    );
    assert!(
        report
            .resets
            .iter()
            .any(|(what, why)| what.ends_with("Scratch") && why.contains("not declared")),
        "undeclared state is reported: {report:?}"
    );

    let mut host = Bare(WorldRef::new(restored));
    frames(&mut host, 5);
    assert_eq!(points(&host.0.borrow()), before + 5);
}

#[test]
fn snapshot_of_another_format_is_rejected() {
    let mut snapshot = World::new().capture().unwrap();
    snapshot.format = SNAPSHOT_FORMAT + 1;
    let bytes = snapshot.to_bytes().unwrap();
    assert_eq!(
        WorldSnapshot::from_bytes(&bytes).unwrap_err(),
        RestoreError::Format(SNAPSHOT_FORMAT + 1)
    );
}

#[derive(Serialize, Deserialize)]
struct Progress {
    level: u32,
    coins: u32,
    name: String,
}

#[derive(Serialize, Deserialize)]
struct ProgressNext {
    level: u32,
    combo: u32,
    coins: String,
}

#[test]
fn changed_resource_restores_field_by_field() {
    let mut world = World::new();
    world
        .install_game(Role::Solo, &[], |app| {
            app.insert_snapshot_resource(
                "test.Progress",
                Progress {
                    level: 7,
                    coins: 30,
                    name: "Ada".to_owned(),
                },
            );
            Ok(())
        })
        .unwrap();
    let bytes = world.capture().unwrap().to_bytes().unwrap();
    let snapshot = WorldSnapshot::from_bytes(&bytes).unwrap();
    let (restored, report) = World::restore(snapshot, Role::Solo, &[], |app| {
        app.insert_snapshot_resource(
            "test.Progress",
            ProgressNext {
                level: 1,
                combo: 5,
                coins: "none".to_owned(),
            },
        );
        Ok(())
    })
    .unwrap();
    let progress = restored
        .native()
        .unwrap()
        .resources()
        .get::<ProgressNext>()
        .unwrap();
    assert_eq!(progress.level, 7, "a field both builds have comes back");
    assert_eq!(progress.combo, 5, "a new field keeps its new value");
    assert_eq!(progress.coins, "none", "a field that changed type is reset");
    assert!(report.restored.contains(&"test.Progress".to_owned()));
    assert!(report.resets.contains(&(
        "test.Progress.combo".to_owned(),
        "the field is new in this build".to_owned()
    )));
    assert!(report.resets.contains(&(
        "test.Progress.coins".to_owned(),
        "its saved value no longer fits its type".to_owned()
    )));
    assert!(report.incompatible.contains(&(
        "test.Progress.name".to_owned(),
        "the field is not in this build".to_owned()
    )));
}

#[test]
fn map_resource_keeps_entries() {
    use std::collections::HashMap;
    let mut world = World::new();
    world
        .install_game(Role::Solo, &[], |app| {
            app.insert_snapshot_resource("test.Scores", HashMap::from([(7u64, 89u32)]));
            Ok(())
        })
        .unwrap();
    let snapshot = world.capture().unwrap();
    let (restored, report) = World::restore(snapshot, Role::Solo, &[], |app| {
        app.insert_snapshot_resource("test.Scores", HashMap::from([(1u64, 0u32)]));
        Ok(())
    })
    .unwrap();
    let scores = restored
        .native()
        .unwrap()
        .resources()
        .get::<HashMap<u64, u32>>()
        .unwrap();
    assert_eq!(scores, &HashMap::from([(7, 89)]));
    assert!(report.restored.contains(&"test.Scores".to_owned()));
    assert!(report.incompatible.is_empty(), "{:?}", report.incompatible);
}

#[test]
fn restore_recreates_entities_meshes_and_ui_once() {
    use crate::astrux::{Root, frame, text_label};

    #[derive(Default, Serialize, Deserialize)]
    struct Made {
        done: bool,
        root: Root,
        mesh: u32,
        frames: u32,
    }

    fn make(mut scene: WorldEdit, mut made: ResMut<Made>) -> crate::native::Result {
        made.frames += 1;
        if !made.done {
            made.done = true;
            let mut entities = scene.entities();
            let first = entities.mesh(
                crate::instance::object::Shape::Block,
                crate::world_api::Vec3::new(1.0, 1.0, 1.0),
                Color::new(1.0, 0.0, 0.0),
            );
            made.mesh = entities.mesh(
                crate::instance::object::Shape::Ball,
                crate::world_api::Vec3::new(0.3, 0.3, 0.3),
                Color::new(0.2, 0.9, 1.0),
            );
            assert_ne!(first, made.mesh);
            let mesh = made.mesh;
            entities.spawn_batch((0..3).map(|index| {
                (
                    crate::entities::Transform {
                        position: glam::Vec3::new(index as f32, 0.0, 0.0),
                        rotation: glam::Quat::IDENTITY,
                        scale: 1.0,
                    },
                    crate::entities::Mesh {
                        asset: mesh,
                        variant: 0,
                    },
                )
            }));
        }
        let shared = scene.read().service(ClassId::Shared).unwrap();
        let tree = frame()
            .name("Hud")
            .child(text_label(format!("frame {}", made.frames)).key("count"));
        made.root.render(&mut scene, shared, tree)
    }

    fn install(app: &mut App) -> crate::native::Result {
        app.insert_snapshot_resource("test.Made", Made::default());
        app.add_system("test.make", Stage::BeforeSimulation, make)?;
        Ok(())
    }

    let huds = |world: &World| {
        let shared = world.data_model.get_service(ClassId::Shared).unwrap();
        world
            .instances()
            .children(shared)
            .into_iter()
            .filter(|id| world.node(*id).unwrap().name == "Hud")
            .count()
    };
    let mut world = World::new();
    world.install_game(Role::Solo, &[], install).unwrap();
    let mut host = Bare(WorldRef::new(world));
    frames(&mut host, 3);
    let (mesh, root) = {
        let world = host.0.borrow();
        let made = world.native().unwrap().resources().get::<Made>().unwrap();
        assert_eq!(world.entities().len(), 3);
        assert_eq!(huds(&world), 1);
        (made.mesh, made.root.instance().unwrap())
    };

    let bytes = host.0.borrow().capture().unwrap().to_bytes().unwrap();
    let snapshot = WorldSnapshot::from_bytes(&bytes).unwrap();
    let (restored, report) = World::restore(snapshot, Role::Solo, &[], install).unwrap();
    assert!(
        !report
            .resets
            .iter()
            .any(|(what, _)| what.starts_with("entity mesh")),
        "shape meshes are kept whole: {report:?}"
    );
    let asset = restored
        .entities()
        .meshes()
        .get(mesh)
        .expect("the handle is back");
    assert_eq!(
        asset.source,
        crate::entities::MeshSource::Shape(crate::instance::object::Shape::Ball),
        "under the same number"
    );
    let mut host = Bare(WorldRef::new(restored));
    frames(&mut host, 2);
    let world = host.0.borrow();
    assert_eq!(world.entities().len(), 3, "no second batch");
    assert_eq!(huds(&world), 1, "the interface is not made twice");
    let made = world.native().unwrap().resources().get::<Made>().unwrap();
    assert_eq!(made.root.instance(), Some(root), "the same elements");
    let label = world.instances().children(root)[0];
    match &world.node(label).unwrap().component {
        InstanceComponent::GuiObject(gui) => {
            assert_eq!(
                gui.text.as_ref().unwrap().text,
                "frame 5",
                "and it goes on updating them"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn astra_session_restores_with_edited_scripts() {
    use crate::instance::ScriptComponent;
    let script = |source: &str| {
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            ..Default::default()
        })
    };
    let mut world = World::new();
    let server = world.data_model.get_service(ClassId::Server).unwrap();
    let named = world
        .instances_mut()
        .allocate(ClassId::Script, "Boot", script("print(1)"));
    world
        .instances_mut()
        .set_parent(named, Some(server))
        .unwrap();
    let identified = world
        .instances_mut()
        .allocate(ClassId::Script, "Other", script("print(2)"));
    world
        .instances_mut()
        .set_parent(identified, Some(server))
        .unwrap();
    let identity = world.instances_mut().ensure_unique_id(identified).unwrap();
    let made = world
        .instances_mut()
        .allocate(ClassId::Folder, "Made", InstanceComponent::None);
    world
        .instances_mut()
        .set_parent(made, Some(server))
        .unwrap();
    let snapshot = world.capture().unwrap();

    let mut place = World::new();
    let server = place.data_model.get_service(ClassId::Server).unwrap();
    let boot = place
        .instances_mut()
        .allocate(ClassId::Script, "Boot", script("print(10)"));
    place
        .instances_mut()
        .set_parent(boot, Some(server))
        .unwrap();
    let renamed = place
        .instances_mut()
        .allocate(ClassId::Script, "Renamed", script("print(20)"));
    place
        .instances_mut()
        .set_parent(renamed, Some(server))
        .unwrap();
    place
        .instances_mut()
        .set_unique_id(renamed, Some(identity))
        .unwrap();

    let (restored, updated) = World::restore_scripted(snapshot, place.instances()).unwrap();
    assert_eq!(updated, 2);
    let source = |id| match &restored.node(id).unwrap().component {
        InstanceComponent::Script(script) => script.source.clone(),
        _ => panic!("a script"),
    };
    assert_eq!(source(named), "print(10)");
    assert_eq!(source(identified), "print(20)");
    assert!(
        restored.node(made).is_some(),
        "what the session made is kept"
    );
}

#[test]
fn restore_preserves_player_ownership() {
    let mut world = World::new();
    world
        .data_model
        .on_player_join(7, "Ada")
        .expect("Ada joins");
    world.note_player_joined(7);
    let body = world.spawn(crate::world_api::Object::block().anchored());
    let ada = world.data_model.player_component_mut(7).unwrap();
    ada.display_name = "Countess".to_owned();
    ada.controlled = Some(body);
    let snapshot = world.capture().unwrap();
    let (restored, _) =
        World::restore(snapshot.clone(), crate::schedule::Role::Solo, &[], install).unwrap();
    let player = restored
        .data_model
        .player_instance(7)
        .expect("Ada's Player");
    assert_eq!(
        restored
            .instances()
            .get(player)
            .map(|node| node.name.as_str()),
        Some("Ada")
    );
    assert!(
        restored.has_joined(7),
        "a Rust game's systems heard Ada join before the restart"
    );
    let (scripted, _) =
        World::restore_scripted(snapshot, &crate::instance::InstanceArena::default()).unwrap();
    for world in [&restored, &scripted] {
        let ada = world.data_model.player_component(7).expect("a Player");
        assert_eq!(ada.display_name, "Countess");
        assert_eq!(world.controlled_by(7), Some(body));
    }
    assert!(
        !scripted.has_joined(7),
        "an Astra game's scripts run afresh, and hear Ada join again"
    );
}

#[test]
fn restore_keeps_hovers_for_systems_but_not_scripts() {
    let mut world = World::new();
    let button = world.spawn(crate::world_api::Object::block().anchored());
    world.set_click_hover(7, Some(button));
    let snapshot = world.capture().unwrap();
    let (mut restored, _) =
        World::restore(snapshot.clone(), crate::schedule::Role::Solo, &[], install).unwrap();
    assert!(
        !restored.set_click_hover(7, Some(button)),
        "entered before the restart"
    );
    assert!(restored.set_click_hover(7, None));
    let (mut scripted, _) =
        World::restore_scripted(snapshot, &crate::instance::InstanceArena::default()).unwrap();
    assert!(scripted.set_click_hover(7, Some(button)));
}

#[test]
fn restore_selects_core_scripts_from_place_overlay() {
    let mut world = World::new();
    let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
    world
        .instances_mut()
        .set_attribute(
            engine_ui,
            "CoreOverlay",
            crate::reflection::Variant::String("{}".to_owned()),
        )
        .unwrap();
    let ast_gui =
        world
            .instances_mut()
            .allocate(ClassId::Folder, "AstGui", InstanceComponent::None);
    world
        .instances_mut()
        .set_parent(ast_gui, Some(engine_ui))
        .unwrap();
    let snapshot = world.capture().unwrap();
    let mut saw_overlay = false;
    let (restored, _) = World::restore_with(
        snapshot,
        Role::Solo,
        |world| {
            let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
            saw_overlay = world
                .instances()
                .attribute(engine_ui, "CoreOverlay")
                .is_some();
            Vec::new()
        },
        install,
    )
    .unwrap();
    assert!(
        saw_overlay,
        "the core scripts are chosen by the restored overlay"
    );
    assert!(
        restored.node(ast_gui).is_none(),
        "the engine's interface is made again"
    );
}

#[test]
fn restart_preserves_remote_handlers_and_types() {
    let mut world = World::new();
    let shared = world.data_model.get_service(ClassId::Shared).unwrap();
    let remote =
        world
            .instances_mut()
            .allocate(ClassId::RemoteFunction, "Score", InstanceComponent::None);
    world
        .instances_mut()
        .set_parent(remote, Some(shared))
        .unwrap();
    world.answer_invocations(remote);
    world
        .set_remote_types(remote, Some(vec!["number".to_owned()]))
        .unwrap();
    let snapshot = world.capture().unwrap();
    let (mut restored, _) = World::restore(snapshot, Role::Solo, &[], install).unwrap();
    assert!(restored.answers_invocations(remote));
    assert_eq!(
        restored.remote_types(remote),
        Some(vec!["number".to_owned()])
    );
    restored.invoke_server(
        remote,
        vec![asterune_game_protocol::RemoteValue::Number(1.0)],
    );
    restored.deliver_local_remotes(Some(1));
    assert_eq!(
        restored.invocations().since(0).count(),
        1,
        "the call reaches the game"
    );
}

#[test]
fn astra_restart_preserves_only_script_disabled_flag() {
    let script = |source: &str, disabled: bool| {
        InstanceComponent::Script(crate::instance::ScriptComponent {
            source: source.to_owned(),
            disabled,
            ..Default::default()
        })
    };
    let mut world = World::new();
    let server = world.data_model.get_service(ClassId::Server).unwrap();
    let id = world
        .instances_mut()
        .allocate(ClassId::Script, "Boot", script("print(1)", false));
    world.instances_mut().set_parent(id, Some(server)).unwrap();
    let snapshot = world.capture().unwrap();
    let mut place = World::new();
    let server = place.data_model.get_service(ClassId::Server).unwrap();
    let edited = place
        .instances_mut()
        .allocate(ClassId::Script, "Boot", script("print(1)", true));
    place
        .instances_mut()
        .set_parent(edited, Some(server))
        .unwrap();
    let (restored, updated) = World::restore_scripted(snapshot, place.instances()).unwrap();
    assert_eq!(updated, 1);
    assert!(matches!(
        &restored.node(id).unwrap().component,
        InstanceComponent::Script(script) if script.disabled
    ));
}
