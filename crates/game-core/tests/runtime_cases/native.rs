use std::sync::{Arc, Mutex};

use glam::Vec3;

use crate::WorldRef;
use crate::instance::ClassId;
use crate::native::*;
use crate::schedule::{Frame, FrameHost, HostSystem, run_frame};
use crate::scripting::ScriptHost;
use crate::world::{SimulationAuthority, World};
use crate::world_api::{Handle, Instance, Object, Renderable, RigidBody, Transform};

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

type Log = Arc<Mutex<Vec<&'static str>>>;

struct Seen(Log);

fn note(name: &'static str) -> impl FnMut(Res<Seen>) + Send + 'static {
    move |seen: Res<Seen>| seen.0.lock().unwrap().push(name)
}

fn frame(host: &mut impl FrameHost, role: Role) {
    let mut frame =
        Frame::new(1.0 / 60.0, role).with_world_step(1.0 / 60.0, SimulationAuthority::Standalone);
    run_frame(host, &mut frame);
}

#[test]
fn systems_run_once_per_frame_in_dependency_order() {
    let log: Log = Arc::default();
    let mut app = App::new(Role::Solo);
    app.insert_resource(Seen(log.clone()));
    app.add_system("test.late", Stage::Render, note("late"))
        .unwrap();
    app.add_system_ordered(
        "test.second",
        Order::stage(Stage::BeforeSimulation).after("test.first"),
        note("second"),
    )
    .unwrap();
    app.add_system("test.first", Stage::BeforeSimulation, note("first"))
        .unwrap();
    app.add_system("test.input", Stage::Input, note("input"))
        .unwrap();
    app.add_system_ordered(
        "test.zeroth",
        Order::stage(Stage::BeforeSimulation).before("test.first"),
        note("zeroth"),
    )
    .unwrap();
    let runtime = app.finish().unwrap();
    assert_eq!(
        runtime
            .order()
            .iter()
            .map(|(_, id)| id.as_str())
            .collect::<Vec<_>>(),
        [
            "test.input",
            "test.zeroth",
            "test.first",
            "test.second",
            "test.late"
        ]
    );
    let world = WorldRef::new(World::new());
    world.borrow_mut().install_native(runtime);
    let mut host = Bare(world);
    frame(&mut host, Role::Solo);
    assert_eq!(
        *log.lock().unwrap(),
        ["input", "zeroth", "first", "second", "late"]
    );
    frame(&mut host, Role::Solo);
    assert_eq!(log.lock().unwrap().len(), 10, "each system once a frame");
}

#[test]
fn system_edits_scene_through_domain_operations() {
    fn spin(time: Res<Time>, mut scene: WorldEdit) -> Result {
        let turn = 2.0 * time.dt();
        for part in scene.get_descendants(scene.world_root()).of::<Object>() {
            let mut part = scene.object_mut(part)?;
            let turned = part.transform() * Transform::rotation_y(turn);
            part.set_transform(turned)?;
        }
        Ok(())
    }
    let world = WorldRef::new(World::new());
    let part = {
        let mut world = world.borrow_mut();
        let root: Handle<Instance> = WorldRead::new(&world).service(ClassId::World).unwrap();
        let mut scene = WorldEdit::new(&mut world);
        let part = scene.spawn(Object::block(), root).unwrap();
        scene
            .object_mut(part)
            .unwrap()
            .set_position(Vec3::new(0.0, 5.0, 0.0))
            .unwrap();
        let _ = scene
            .object_mut(part)
            .unwrap()
            .remove_component::<RigidBody>();
        part
    };
    let mut app = App::new(Role::Solo);
    app.add_system("spin.turn", Stage::BeforeSimulation, spin)
        .unwrap();
    world.borrow_mut().install_native(app.finish().unwrap());
    let mut host = Bare(world.clone());
    for _ in 0..30 {
        frame(&mut host, Role::Solo);
    }
    let world = world.borrow();
    let rotation = world.world_pose(part.id()).unwrap().rotation;
    let (axis, angle) = rotation.to_axis_angle();
    assert!(
        (angle - 1.0).abs() < 1e-3,
        "30 frames at 2 rad/s turn 1 rad: {angle}"
    );
    assert!(axis.abs_diff_eq(Vec3::Y, 1e-3));
    assert_eq!(
        world.world_pose(part.id()).unwrap().position,
        Vec3::new(0.0, 5.0, 0.0)
    );
}

#[test]
fn system_retries_after_reported_error() {
    fn fails() -> Result {
        Err("out of bananas".into())
    }
    let mut app = App::new(Role::Solo);
    app.add_system("test.fails", Stage::BeforeSimulation, fails)
        .unwrap();
    let world = WorldRef::new(World::new());
    world.borrow_mut().install_native(app.finish().unwrap());
    let mut host = Bare(world.clone());
    frame(&mut host, Role::Solo);
    frame(&mut host, Role::Solo);
    let errors = world.borrow_mut().native_mut().unwrap().take_errors();
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0].0.as_str(), "test.fails");
    let said = &errors[0].1;
    assert!(
        said.starts_with("test.fails failed at ") && said.ends_with(": out of bananas"),
        "{said}"
    );
    assert!(said.contains("runtime_cases/native.rs:"), "{said}");
}

#[test]
fn consecutive_panics_pause_system() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static RUNS: AtomicU32 = AtomicU32::new(0);
    static AFTER: AtomicU32 = AtomicU32::new(0);
    fn panics() -> Result {
        RUNS.fetch_add(1, Ordering::Relaxed);
        let empty: Vec<u32> = Vec::new();
        let _ = empty[std::hint::black_box(3)];
        Ok(())
    }
    fn after() -> Result {
        AFTER.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    let mut app = App::new(Role::Solo);
    app.add_system("test.panics", Stage::BeforeSimulation, panics)
        .unwrap();
    app.add_system("test.after", Stage::BeforeSimulation, after)
        .unwrap();
    let world = WorldRef::new(World::new());
    world.borrow_mut().install_native(app.finish().unwrap());
    let mut host = Bare(world.clone());
    for _ in 0..6 {
        frame(&mut host, Role::Solo);
    }
    assert_eq!(
        AFTER.load(Ordering::Relaxed),
        6,
        "the frame goes on past it"
    );
    assert_eq!(
        RUNS.load(Ordering::Relaxed),
        crate::native::PANICS_TO_PAUSE,
        "paused once it panicked that many times in a row"
    );
    let mut world = world.borrow_mut();
    let native = world.native_mut().unwrap();
    assert_eq!(native.paused_systems()[0].as_str(), "test.panics");
    let errors = native.take_errors();
    let said = &errors[0].1;
    assert!(
        said.starts_with("test.panics panicked at ") && said.contains("index out of bounds"),
        "{said}"
    );
    assert!(
        said.contains("runtime_cases/native.rs:"),
        "where it panicked: {said}"
    );
}

#[test]
fn successful_chunk_run_resets_panic_streak() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static RUNS: AtomicU32 = AtomicU32::new(0);
    static FLAKY: AtomicU32 = AtomicU32::new(0);
    let mut app = App::new(Role::Solo);
    app.add_chunk_system(
        "test.chunk_panics",
        Stage::BeforeSimulation,
        crate::native::Query::new().read::<crate::entities::Transform>(),
        |_, _, _| {
            RUNS.fetch_add(1, Ordering::Relaxed);
            panic!("always");
        },
    )
    .unwrap();
    app.add_chunk_system(
        "test.chunk_flaky",
        Stage::BeforeSimulation,
        crate::native::Query::new().read::<crate::entities::Transform>(),
        |_, _, _| {
            if FLAKY.fetch_add(1, Ordering::Relaxed).is_multiple_of(2) {
                panic!("sometimes");
            }
            Ok(())
        },
    )
    .unwrap();
    let mut world = World::new();
    world.install_native(app.finish().unwrap());
    let position = glam::Vec3::Y;
    world
        .entities_mut()
        .world_mut()
        .spawn((crate::entities::Transform::at(position),));
    let world = WorldRef::new(world);
    let mut host = Bare(world.clone());
    for _ in 0..8 {
        frame(&mut host, Role::Solo);
    }
    assert_eq!(
        RUNS.load(Ordering::Relaxed),
        crate::native::PANICS_TO_PAUSE,
        "paused once it panicked that many times in a row"
    );
    assert_eq!(
        FLAKY.load(Ordering::Relaxed),
        8,
        "a success ends the streak"
    );
    let paused: Vec<_> = world
        .borrow()
        .native()
        .unwrap()
        .paused_systems()
        .iter()
        .map(|id| id.as_str())
        .collect();
    assert_eq!(paused, ["test.chunk_panics"]);
}

#[test]
fn play_on_remove_works_without_vm() {
    use crate::instance::{ClassId, InstanceComponent, SoundComponent};
    let mut world = World::new();
    let root = world.world_root_id();
    let sound = world.instances_mut().allocate(
        ClassId::Sound,
        "Bang",
        InstanceComponent::Sound(SoundComponent {
            sound_id: "astassetid://1".to_owned(),
            play_on_remove: true,
            ..SoundComponent::default()
        }),
    );
    world.instances_mut().set_parent(sound, Some(root)).unwrap();
    world.instances_mut().destroy(sound).unwrap();
    let world = WorldRef::new(world);
    let mut host = Bare(world.clone());
    frame(&mut host, Role::Solo);
    let playing = world
        .borrow()
        .instances()
        .iter()
        .filter(|node| {
            matches!(&node.component, InstanceComponent::Sound(sound)
                if sound.is_playing && sound.sound_id == "astassetid://1")
        })
        .count();
    assert_eq!(playing, 1);
}

#[test]
fn bad_app_is_rejected_with_reason() {
    fn none() {}
    let mut app = App::new(Role::Solo);
    assert_eq!(
        app.add_system("nodot", Stage::Input, none),
        Err(AppError::BadId("nodot"))
    );
    app.add_system("a.one", Stage::Input, none).unwrap();
    assert!(matches!(
        app.add_system("a.one", Stage::Input, none),
        Err(AppError::Duplicate(_))
    ));

    let mut app = App::new(Role::Solo);
    app.add_system_ordered("a.one", Order::stage(Stage::Input).after("a.two"), none)
        .unwrap();
    app.add_system_ordered("a.two", Order::stage(Stage::Input).after("a.one"), none)
        .unwrap();
    assert!(matches!(app.finish(), Err(AppError::Cycle(ids)) if ids.len() == 2));

    let mut app = App::new(Role::Solo);
    app.add_system_ordered("a.one", Order::stage(Stage::Input).after("a.missing"), none)
        .unwrap();
    assert!(matches!(app.finish(), Err(AppError::UnknownSystem { .. })));

    let mut app = App::new(Role::Solo);
    app.add_system("a.late", Stage::Render, none).unwrap();
    app.add_system_ordered("a.early", Order::stage(Stage::Input).after("a.late"), none)
        .unwrap();
    assert!(matches!(app.finish(), Err(AppError::CrossStage { .. })));

    fn both(_: WorldEdit, _: WorldRead) {}
    let mut app = App::new(Role::Solo);
    assert!(matches!(
        app.add_system("a.both", Stage::Input, both),
        Err(AppError::Conflict { .. })
    ));
    fn twice(_: ResMut<Seen>, _: Res<Seen>) {}
    assert!(matches!(
        app.add_system("a.twice", Stage::Input, twice),
        Err(AppError::Conflict { .. })
    ));

    let mut app = App::new(Role::Solo);
    app.add_system("a.reads", Stage::Input, |_: Res<Seen>| {})
        .unwrap();
    assert!(matches!(
        app.finish(),
        Err(AppError::MissingResource { .. })
    ));
}

#[test]
fn roles_choose_systems() {
    fn none() {}
    let build = |role| {
        let mut app = App::new(role);
        app.add_system_ordered(
            "game.server",
            Order::stage(Stage::Input).on(&[Role::Server]),
            none,
        )
        .unwrap();
        app.add_system_ordered(
            "game.client",
            Order::stage(Stage::Input).on(&[Role::Client]),
            none,
        )
        .unwrap();
        app.finish()
            .unwrap()
            .order()
            .into_iter()
            .map(|(_, id)| id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(build(Role::Server), ["game.server"]);
    assert_eq!(build(Role::Client), ["game.client"]);
    assert_eq!(
        build(Role::Solo),
        ["game.server", "game.client"],
        "offline is both"
    );
}

#[test]
fn native_systems_run_between_entity_systems_and_astra() {
    use crate::instance::{InstanceComponent, ScriptComponent};
    fn mark(time: Res<Time>, mut scene: WorldEdit) -> Result {
        let frame = time.frame() as f32;
        for part in scene.get_descendants(scene.world_root()).of::<Object>() {
            if scene.object(part)?.has_component::<Renderable>() {
                scene
                    .component_mut::<Renderable>(part)?
                    .set_transparency(frame / 100.0)?;
            }
        }
        Ok(())
    }
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "NativeOrder").unwrap();
    host.run(
        "local p = Object.block() p.Name = 'P' p:RemoveComponent(RigidBody) p.Parent = world",
        "setup",
    )
    .unwrap();
    {
        let mut world = world.borrow_mut();
        let server = world.data_model.get_service(ClassId::Server).unwrap();
        let system = world.instances_mut().allocate(
            ClassId::System,
            "Reads",
            InstanceComponent::Script(ScriptComponent {
                source: "return System.define({ phase = 'BeforeSimulation' }, function() \
                         local p = world.P p:SetAttribute('Seen', p:GetComponent(Renderable).Transparency) end)"
                    .to_owned(),
                disabled: false,
                ..Default::default()
            }),
        );
        world
            .instances_mut()
            .set_parent(system, Some(server))
            .unwrap();
    }
    let mut app = App::new(Role::Solo);
    app.add_system("test.mark", Stage::BeforeSimulation, mark)
        .unwrap();
    world.borrow_mut().install_native(app.finish().unwrap());
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    let world = world.borrow();
    let part = world
        .drawables()
        .find(|part| world.node(part.id).unwrap().name == "P")
        .unwrap();
    assert_eq!(part.renderable.transparency, 0.03, "three frames");
    let seen = world
        .instances()
        .attribute(part.id, "Seen")
        .map(|value| format!("{value:?}"));
    let value = seen.as_deref().and_then(|seen| {
        seen.strip_prefix("Float(")?
            .strip_suffix(')')?
            .parse::<f64>()
            .ok()
    });
    assert!(
        value.is_some_and(|value| (value - 0.03).abs() < 1e-6),
        "the Astra system read this frame's native write: {seen:?}"
    );
}

mod chunk_systems {
    use asterune_entities::glam::Vec3 as EVec3;
    use asterune_entities::{OwnerId, component};

    use super::*;

    component! {
        pub struct Spot { pub position: EVec3 }
    }
    component! {
        pub struct Drift { pub velocity: EVec3, pub label: u32 }
    }

    fn drift(
        time: ChunkTime,
        chunk: Chunk<'_>,
        _: &mut asterune_entities::CommandBuffer,
    ) -> Result {
        let (position, velocity) = chunk.columns((Write(Spot::position), Read(Drift::velocity)))?;
        for (p, v) in position.iter_mut().zip(velocity) {
            *p += *v * time.dt();
        }
        Ok(())
    }

    fn world_with(count: usize) -> WorldRef {
        let mut world = World::new();
        let entities = world.entities_mut().world_mut();
        entities.spawn_batch(
            OwnerId::NONE,
            (0..count).map(|index| {
                (
                    Spot {
                        position: EVec3::ZERO,
                    },
                    Drift {
                        velocity: EVec3::new(1.0, 0.0, index as f32 % 3.0),
                        label: index as u32,
                    },
                )
            }),
            None,
        );
        WorldRef::new(world)
    }

    #[test]
    fn native_system_moves_100k_entities_without_vm() {
        let world = world_with(100_000);
        let mut app = App::new(Role::Solo);
        app.add_chunk_system(
            "game.drift",
            Stage::BeforeSimulation,
            Query::new().write::<Spot>().read::<Drift>(),
            drift,
        )
        .unwrap();
        world.borrow_mut().install_native(app.finish().unwrap());
        let mut host = Bare(world.clone());
        for _ in 0..60 {
            frame(&mut host, Role::Solo);
        }
        let mut world = world.borrow_mut();
        assert!(world.native_mut().unwrap().take_errors().is_empty());
        let entities = world.entities_mut().world_mut();
        let position = entities.field(Spot::position);
        let velocity = entities.field(Drift::velocity);
        let mut query = entities.query().read::<Spot>().read::<Drift>().build();
        let mut checked = 0;
        query.for_each_chunk_ref(entities, |chunk| {
            for (p, v) in chunk.read(position).iter().zip(chunk.read(velocity)) {
                assert!((*p - *v).length() < 1e-3, "{p} after a second at {v}");
                checked += 1;
            }
        });
        assert_eq!(checked, 100_000);
    }

    #[test]
    fn query_rejects_undeclared_column() {
        let world = world_with(10);
        let mut app = App::new(Role::Solo);
        app.add_chunk_system(
            "game.sneaky",
            Stage::BeforeSimulation,
            Query::new().read::<Spot>().read::<Drift>(),
            drift,
        )
        .unwrap();
        world.borrow_mut().install_native(app.finish().unwrap());
        let mut host = Bare(world.clone());
        frame(&mut host, Role::Solo);
        let errors = world.borrow_mut().native_mut().unwrap().take_errors();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0]
                .1
                .ends_with("the query does not write Spot: add .write::<Spot>()"),
            "{}",
            errors[0].1
        );
    }

    #[test]
    fn chunk_systems_require_entity_phase() {
        let mut app = App::new(Role::Solo);
        let refused = app.add_chunk_system(
            "game.input",
            Stage::Input,
            Query::new().read::<Spot>(),
            drift,
        );
        assert!(matches!(refused, Err(AppError::ChunkStage { .. })));
    }
}

mod gui {
    use super::*;
    use crate::world_api::{Color, Folder, ScreenGui, TextButton, TextLabel, UDim2};

    struct Made {
        button: Handle<TextButton>,
        label: Handle<TextLabel>,
    }

    fn build(world: &mut World) -> Made {
        let root: Handle<Instance> = WorldRead::new(world).service(ClassId::World).unwrap();
        let mut scene = WorldEdit::new(world);
        let folder: Handle<Folder> = scene.create(root).unwrap();
        let screen: Handle<ScreenGui> = scene.create(folder).unwrap();
        let button: Handle<TextButton> = scene.create(screen).unwrap();
        let label: Handle<TextLabel> = scene.create(screen).unwrap();
        let mut edit = scene.gui_mut(button).unwrap();
        edit.set_size(UDim2::from_offset(200, 50)).unwrap();
        edit.set_position(UDim2::from_scale(0.5, 0.9)).unwrap();
        edit.set_anchor_point(Vec2::new(0.5, 2.0)).unwrap();
        edit.set_text("Jump".into()).unwrap();
        edit.set_text_size(400.0).unwrap();
        edit.set_background_color(Color::from_rgb(40, 120, 255))
            .unwrap();
        edit.set_z_index(0).unwrap();
        Made { button, label }
    }

    use glam::Vec2;

    #[test]
    fn gui_setters_are_astra_assignments() {
        let mut native = World::new();
        let made = build(&mut native);
        let scene = WorldEdit::new(&mut native);
        let gui = scene.gui(made.button).unwrap();
        assert_eq!(gui.text(), Some("Jump"));
        assert_eq!(gui.size(), UDim2::from_offset(200, 50));
        assert_eq!(gui.z_index(), 1, "clamped as Astra clamps it");

        let astra = WorldRef::new(World::new());
        let host = ScriptHost::new(astra.clone(), "GuiParity").unwrap();
        host.run(
            "local f = Instance.new('Folder') f.Parent = world \
             local s = Instance.new('ScreenGui') s.Parent = f \
             local b = Instance.new('TextButton') b.Name = 'B' b.Parent = s \
             b.Size = UDim2.fromOffset(200, 50) b.Position = UDim2.fromScale(0.5, 0.9) \
             b.AnchorPoint = Vector2.new(0.5, 2) b.Text = 'Jump' b.TextSize = 400 \
             b.BackgroundColor = Color.fromRGB(40, 120, 255) b.ZIndex = 0",
            "astra",
        )
        .unwrap();
        let astra = astra.borrow();
        let from_astra = astra
            .instances()
            .iter()
            .find(|node| node.name == "B")
            .map(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => gui.clone(),
                _ => panic!("a GUI element"),
            })
            .unwrap();
        let from_rust = match &native.node(made.button.id()).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.clone(),
            _ => panic!("a GUI element"),
        };
        assert_eq!(from_rust.size, from_astra.size);
        assert_eq!(from_rust.position, from_astra.position);
        assert_eq!(from_rust.anchor_point, from_astra.anchor_point);
        assert_eq!(from_rust.background_color, from_astra.background_color);
        assert_eq!(from_rust.z_index, from_astra.z_index);
        let (text, astra_text) = (from_rust.text.unwrap(), from_astra.text.unwrap());
        assert_eq!(text.text, astra_text.text);
        assert_eq!(text.text_size, astra_text.text_size);
        assert_eq!(text.font_size, astra_text.font_size);
    }

    use crate::instance::InstanceComponent;

    #[test]
    fn frame_lacks_text_property() {
        let mut world = World::new();
        let root: Handle<Instance> = WorldRead::new(&world).service(ClassId::World).unwrap();
        let mut scene = WorldEdit::new(&mut world);
        let folder: Handle<Folder> = scene.create(root).unwrap();
        let screen: Handle<ScreenGui> = scene.create(folder).unwrap();
        let frame: Handle<crate::world_api::Frame> = scene.create(screen).unwrap();
        assert!(matches!(
            scene.gui_mut(frame).unwrap().set_text("no".into()),
            Err(crate::world_api::WorldError::Invalid {
                property: "Text",
                ..
            })
        ));
    }

    struct Buttons(Option<Made>);

    #[test]
    fn event_connection_expires_with_element() {
        fn setup(mut made: ResMut<Buttons>, mut ui: ResMut<Ui>, mut scene: WorldEdit) -> Result {
            if made.0.is_none() {
                let built = build(scene.world());
                let label = built.label;
                ui.on_activated(built.button, move |scene| {
                    scene.gui_mut(label)?.set_text("pressed".into())?;
                    Ok(())
                });
                made.0 = Some(built);
            }
            Ok(())
        }
        let mut app = App::new(Role::Solo);
        app.insert_resource(Buttons(None));
        app.add_system("test.setup", Stage::Input, setup).unwrap();
        let world = WorldRef::new(World::new());
        world.borrow_mut().install_native(app.finish().unwrap());
        let mut host = Bare(world.clone());
        frame(&mut host, Role::Solo);
        let (button, label) = {
            let world = world.borrow();
            let made = world
                .native()
                .unwrap()
                .resources()
                .get::<Buttons>()
                .unwrap()
                .0
                .as_ref()
                .unwrap();
            (made.button, made.label)
        };
        assert_eq!(
            world
                .borrow()
                .native()
                .unwrap()
                .resources()
                .get::<Ui>()
                .unwrap()
                .len(),
            1
        );
        struct Clicking(WorldRef, InstanceId);
        impl FrameHost for Clicking {
            fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
                None
            }
            fn world(&self) -> &WorldRef {
                &self.0
            }
            fn run(&mut self, system: HostSystem, _: &mut Frame) {
                if system == HostSystem::ClientInput
                    && let Some(native) = self.0.borrow_mut().native_mut()
                {
                    native.push_gui_event(GuiEvent {
                        target: self.1,
                        kind: GuiEventKind::Activated,
                    });
                }
            }
        }
        let mut clicking = Clicking(world.clone(), button.id());
        frame(&mut clicking, Role::Client);
        {
            let mut world = world.borrow_mut();
            let scene = WorldEdit::new(&mut world);
            assert_eq!(scene.gui(label).unwrap().text(), Some("pressed"));
        }
        assert!(
            !world
                .borrow()
                .native()
                .unwrap()
                .resources()
                .get::<GuiEvents>()
                .unwrap()
                .activated(button),
            "a frame's events end with it (its systems read them during it)"
        );
        WorldEdit::new(&mut world.borrow_mut())
            .instance_mut(button)
            .unwrap()
            .destroy()
            .unwrap();
        frame(&mut host, Role::Solo);
        assert_eq!(
            world
                .borrow()
                .native()
                .unwrap()
                .resources()
                .get::<Ui>()
                .unwrap()
                .len(),
            0,
            "the connection ended with its button"
        );
    }

    use crate::instance::InstanceId;
}

mod ergonomics {
    use super::*;
    use crate::world_api::{Folder, Material, NamedClass, PlayerEvent, RemoteValue};

    #[derive(Default)]
    struct Heard(Vec<(i64, bool)>);

    fn listen(players: Events<PlayerEvent>, mut heard: ResMut<Heard>) {
        for event in &players {
            heard.0.push((event.player_id, event.joined));
        }
    }

    fn count(mut runs: Local<u32>, mut seen: ResMut<Runs>) {
        *runs += 1;
        seen.0 = *runs;
    }

    #[derive(Default)]
    struct Runs(u32);

    fn build(mut scene: WorldEdit) -> Result {
        let world = scene.world_root();
        scene.spawn(
            Object::block()
                .named("Floor")
                .size(Vec3::new(10.0, 1.0, 10.0))
                .at(Vec3::new(0.0, -0.5, 0.0))
                .material(Material::SLATE)
                .anchored(),
            world,
        )?;
        let shared = scene.shared()?;
        scene.spawn(Folder::named("Scores"), shared)?;
        Ok(())
    }

    #[test]
    fn systems_are_named_after_functions() {
        let mut app = App::new(Role::Solo);
        app.insert_resource(Heard::default());
        app.insert_resource(Runs::default());
        app.add_systems(Stage::Events, (listen, count)).unwrap();
        let runtime = app.finish().unwrap();
        let ids: Vec<&str> = runtime.order().iter().map(|(_, id)| id.as_str()).collect();
        let module = module_path!().replace("::", ".");
        assert!(
            ids.contains(&format!("{module}.listen").as_str()),
            "{ids:?}"
        );
        assert!(ids.contains(&format!("{module}.count").as_str()), "{ids:?}");
        let closure = || {};
        assert!(
            matches!(derived_id_of(&closure), Err(AppError::BadId(_))),
            "a closure has no name to give its system"
        );
    }

    #[test]
    fn system_event_reader_resumes_from_cursor() {
        let world = WorldRef::new(World::new());
        let mut app = App::new(Role::Solo);
        app.insert_resource(Heard::default());
        app.insert_resource(Runs::default());
        app.add_systems(Stage::Events, (listen, count)).unwrap();
        world.borrow_mut().install_native(app.finish().unwrap());
        let mut host = Bare(world.clone());
        world.borrow_mut().note_player_joined(7);
        frame(&mut host, Role::Solo);
        frame(&mut host, Role::Solo);
        world.borrow_mut().note_player_leaving(7);
        world.borrow_mut().note_player_joined(9);
        frame(&mut host, Role::Solo);
        let world = world.borrow();
        let resources = world.native().unwrap().resources();
        assert_eq!(
            resources.get::<Heard>().unwrap().0,
            [(7, true), (7, false), (9, true)],
            "each event once, in order"
        );
        assert_eq!(
            resources.get::<Runs>().unwrap().0,
            3,
            "a Local is kept between runs"
        );
    }

    #[test]
    fn startup_systems_run_once_per_world() {
        let world = WorldRef::new(World::new());
        let install = |app: &mut App| -> Result {
            app.add_startup_systems(build)?;
            Ok(())
        };
        let mut app = App::new(Role::Solo);
        install(&mut app).unwrap();
        world.borrow_mut().install_native(app.finish().unwrap());
        let mut host = Bare(world.clone());
        for _ in 0..3 {
            frame(&mut host, Role::Solo);
        }
        let floors = |world: &World| {
            world
                .instances()
                .iter()
                .filter(|node| node.name == "Floor")
                .count()
        };
        assert_eq!(floors(&world.borrow()), 1, "built once, not each frame");
        let floor = world
            .borrow()
            .instances()
            .iter()
            .find(|node| node.name == "Floor")
            .map(|node| node.id)
            .unwrap();
        {
            let world = world.borrow();
            let part = world.object(floor).unwrap();
            assert!(part.body.is_none());
            assert_eq!(part.size(), Vec3::new(10.0, 1.0, 10.0));
            assert_eq!(
                world.world_pose(floor).unwrap().position,
                Vec3::new(0.0, -0.5, 0.0)
            );
        }
        let bytes = world.borrow().capture().unwrap().to_bytes().unwrap();
        let snapshot = crate::restore::WorldSnapshot::from_bytes(&bytes).unwrap();
        let (restored, _) = World::restore(snapshot, Role::Solo, &[], install).unwrap();
        let restored = WorldRef::new(restored);
        let mut host = Bare(restored.clone());
        for _ in 0..3 {
            frame(&mut host, Role::Solo);
        }
        assert_eq!(
            floors(&restored.borrow()),
            1,
            "not built again after a restore"
        );
    }

    #[test]
    fn remote_arguments_are_tuples_in_both_directions() {
        let sent = (String::from("Ada"), 3_u32, true).into_remote_args();
        assert_eq!(sent[1], RemoteValue::Number(3.0));
        let event = crate::world::RemoteEventReceived {
            remote: 1,
            player: None,
            arguments: sent,
        };
        assert_eq!(
            event.args::<(String, u32, bool)>(),
            Some(("Ada".to_owned(), 3, true))
        );
        assert_eq!(
            event.args::<(String, u32, bool, Option<f64>)>(),
            Some(("Ada".to_owned(), 3, true, None)),
            "a missing trailing argument is nil"
        );
        assert_eq!(event.args::<(bool,)>(), None, "a misfit reads as nothing");
    }

    #[test]
    fn bytes_encode_as_buffer_and_vectors_as_numbers() {
        use crate::world_api::Bytes;
        let sent = (Bytes(vec![1, 2, 255]), vec![1_u8, 255], -3_i8, 40_000_u16).into_remote_args();
        assert_eq!(sent[0], RemoteValue::Buffer(vec![1, 2, 255]));
        assert_eq!(
            sent[1],
            RemoteValue::Array(vec![RemoteValue::Number(1.0), RemoteValue::Number(255.0)])
        );
        let event = crate::world::RemoteEventReceived {
            remote: 1,
            player: None,
            arguments: sent,
        };
        assert_eq!(
            event.args::<(Bytes, Vec<u8>, i8, u16)>(),
            Some((Bytes(vec![1, 2, 255]), vec![1, 255], -3, 40_000))
        );
        assert_eq!(event.args::<(String,)>(), None, "a buffer is not text");
        assert_eq!(
            event.args::<(Bytes, Vec<u8>, u8)>(),
            None,
            "a number the type cannot hold"
        );
        assert_eq!(
            event.args::<(Bytes, Vec<u8>, i8, i16)>(),
            None,
            "40000 is out of an i16's range"
        );
    }

    #[test]
    fn wide_integer_conversion_rejects_precision_loss() {
        use asterune_game_protocol::replication::MAX_EXACT_INTEGER;
        assert_eq!(
            RemoteValue::try_from(MAX_EXACT_INTEGER),
            Ok(RemoteValue::Number(MAX_EXACT_INTEGER as f64))
        );
        assert!(RemoteValue::try_from(9_007_199_254_740_993_u64).is_err());
        assert!(RemoteValue::try_from(-(MAX_EXACT_INTEGER as i64) - 1).is_err());
        assert!(RemoteValue::try_from(-(MAX_EXACT_INTEGER as i64)).is_ok());
        let read = |number: f64| {
            crate::world::RemoteEventReceived {
                remote: 1,
                player: None,
                arguments: vec![RemoteValue::Number(number)],
            }
            .args::<(u64,)>()
        };
        assert_eq!(read(MAX_EXACT_INTEGER as f64), Some((MAX_EXACT_INTEGER,)));
        assert_eq!(read(2f64.powi(64)), None, "never saturated to u64::MAX");
        assert_eq!(read(2f64.powi(53)), None, "no longer exact");
        assert_eq!(read(-1.0), None);
    }

    use crate::world_api::IntoRemoteArgs;

    fn derived_id_of<S>(_: &S) -> std::result::Result<SystemId, AppError> {
        derived_id::<S>()
    }
}
