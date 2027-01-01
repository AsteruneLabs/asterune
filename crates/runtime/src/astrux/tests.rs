use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::datamodel::RuntimeContext;
use crate::instance::InstanceId;
use crate::native::GuiEvent;
use crate::reflection::Variant;
use crate::world::World;
use crate::world_api::{Handle, Instance, Vec3, WorldEdit, WorldRead};

fn world() -> World {
    let mut world = World::new_with_context(RuntimeContext::Client);
    world.add_player_standing(1, "Player", Vec3::ZERO);
    world.set_local_player_id(Some(1));
    world
}

fn ui(world: &World) -> Handle<Instance> {
    WorldRead::new(world).player_ui(1).unwrap().upcast()
}

fn render(world: &mut World, root: &mut Root, element: El) {
    let parent = ui(world);
    root.render(&mut WorldEdit::new(world), parent, element)
        .unwrap();
}

fn property(world: &World, id: InstanceId, name: &str) -> Variant {
    let read = WorldRead::new(world);
    read.property(read.handle::<Instance>(id).unwrap(), name)
        .unwrap()
}

fn text(world: &World, id: InstanceId) -> String {
    match property(world, id, "Text") {
        Variant::String(text) => text,
        other => panic!("{other:?}"),
    }
}

fn activate(world: &mut World, root: &mut Root, target: InstanceId) -> Vec<String> {
    let mut events = GuiEvents::default();
    events.push(GuiEvent {
        target,
        kind: GuiEventKind::Activated,
    });
    root.dispatch(&mut WorldEdit::new(world), &events).unwrap()
}

fn layer(children: Vec<El>) -> El {
    screen_gui().key("Layer").children(children)
}

#[test]
fn mounts_instances_named_by_name_then_key_then_class() {
    let mut world = world();
    let mut root = Root::new();
    render(
        &mut world,
        &mut root,
        layer(vec![
            frame()
                .key("Panel")
                .child(text_label("hi").name("Greeting")),
            frame(),
        ]),
    );
    let panel = root.find(&["Layer", "Panel"]).unwrap();
    assert_eq!(world.node(panel).unwrap().name, "Panel");
    let greeting = world
        .instances()
        .find_first_child(panel, "Greeting", false)
        .unwrap();
    assert_eq!(text(&world, greeting), "hi");
    let layer = root.instance().unwrap();
    assert_eq!(world.node(layer).unwrap().name, "Layer");
    assert!(
        world
            .instances()
            .find_first_child(layer, "Frame", false)
            .is_some(),
        "an unkeyed, unnamed element is named for its class"
    );
}

#[test]
fn omitted_prop_restores_original_value() {
    let mut world = world();
    let mut root = Root::new();
    let original = {
        render(&mut world, &mut root, layer(vec![frame().key("F")]));
        let id = root.find(&["Layer", "F"]).unwrap();
        property(&world, id, "BackgroundTransparency")
    };
    render(
        &mut world,
        &mut root,
        layer(vec![
            frame()
                .key("F")
                .background_transparency(0.75)
                .set("Focusable", true),
        ]),
    );
    let id = root.find(&["Layer", "F"]).unwrap();
    assert_eq!(
        property(&world, id, "BackgroundTransparency"),
        Variant::Float(0.75)
    );
    assert_eq!(property(&world, id, "Focusable"), Variant::Bool(true));
    render(&mut world, &mut root, layer(vec![frame().key("F")]));
    assert_eq!(root.find(&["Layer", "F"]), Some(id), "the same instance");
    assert_eq!(property(&world, id, "BackgroundTransparency"), original);
    assert_eq!(property(&world, id, "Focusable"), Variant::Bool(false));
}

#[test]
fn child_reconciliation_uses_key_or_position() {
    let mut world = world();
    let mut root = Root::new();
    let row = |key: &str| text_label(key).key(key);
    render(
        &mut world,
        &mut root,
        layer(vec![row("a"), row("b"), row("c")]),
    );
    let ids: Vec<_> = ["a", "b", "c"]
        .iter()
        .map(|key| root.find(&["Layer", key]).unwrap())
        .collect();
    render(&mut world, &mut root, layer(vec![row("c"), row("a")]));
    assert_eq!(root.find(&["Layer", "c"]), Some(ids[2]));
    assert_eq!(root.find(&["Layer", "a"]), Some(ids[0]));
    assert!(world.node(ids[1]).is_none(), "b went");

    render(
        &mut world,
        &mut root,
        layer(vec![text_button("c").key("c")]),
    );
    let button = root.find(&["Layer", "c"]).unwrap();
    assert_ne!(button, ids[2]);
    assert!(world.node(ids[2]).is_none());
}

#[test]
fn sibling_keys_must_be_unique() {
    let mut world = world();
    let mut root = Root::new();
    let parent = ui(&world);
    let error = root
        .render(
            &mut WorldEdit::new(&mut world),
            parent,
            layer(vec![frame().key("x"), frame().key("x")]),
        )
        .unwrap_err();
    assert!(error.to_string().contains("unique"), "{error}");
}

fn counter(cx: &mut Cx) -> El {
    let (count, set_count) = cx.use_state(|| 0u32);
    text_button(format!("Count: {count}"))
        .key("Counter")
        .on_activated(move |event| event.update(set_count, |count| count + 1))
}

#[test]
fn handler_state_change_triggers_rerender() {
    let mut world = world();
    let mut root = Root::new();
    render(&mut world, &mut root, layer(vec![stateful(counter)]));
    let button = root.find(&["Layer", "Counter"]).unwrap();
    assert_eq!(text(&world, button), "Count: 0");
    activate(&mut world, &mut root, button);
    activate(&mut world, &mut root, button);
    assert!(root.is_dirty());
    root.update(&mut WorldEdit::new(&mut world)).unwrap();
    assert_eq!(text(&world, button), "Count: 2");
    render(&mut world, &mut root, layer(vec![stateful(counter)]));
    assert_eq!(text(&world, button), "Count: 2");
}

static RENDERS: AtomicUsize = AtomicUsize::new(0);

#[allow(clippy::ptr_arg)]
fn badge(_: &mut Cx, label: &String) -> El {
    RENDERS.fetch_add(1, Ordering::SeqCst);
    text_label(label.clone()).key("Badge")
}

#[test]
fn memo_component_renders_only_when_props_change() {
    let mut world = world();
    let mut root = Root::new();
    let tree = |label: &str| layer(vec![memo(badge, label.to_owned())]);
    let before = RENDERS.load(Ordering::SeqCst);
    render(&mut world, &mut root, tree("one"));
    render(&mut world, &mut root, tree("one"));
    render(&mut world, &mut root, tree("one"));
    assert_eq!(RENDERS.load(Ordering::SeqCst) - before, 1);
    render(&mut world, &mut root, tree("two"));
    assert_eq!(RENDERS.load(Ordering::SeqCst) - before, 2);
    let id = root.find(&["Layer", "Badge"]).unwrap();
    assert_eq!(text(&world, id), "two");
}

#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl Log {
    fn push(&self, line: impl Into<String>) {
        self.0.lock().unwrap().push(line.into());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

#[test]
fn effects_clean_up_before_rerun_and_on_unmount() {
    let mut world = world();
    let mut root = Root::new();
    let log = Log::default();
    let watcher = |log: Log, round: u32| {
        stateful(move |cx: &mut Cx| {
            let field = cx.use_element();
            let (log_a, log_b) = (log.clone(), log.clone());
            cx.use_effect(round, move |event| {
                let found = event.element(field).is_some();
                log_a.push(format!("run {round} element={found}"));
                Cleanup::new(move |_| log_b.push(format!("undo {round}")))
            });
            text_box().key("Field").element_ref(field)
        })
    };
    render(&mut world, &mut root, layer(vec![watcher(log.clone(), 1)]));
    assert_eq!(log.take(), ["run 1 element=true"]);
    render(&mut world, &mut root, layer(vec![watcher(log.clone(), 1)]));
    assert!(log.take().is_empty(), "same deps: no run");
    render(&mut world, &mut root, layer(vec![watcher(log.clone(), 2)]));
    assert_eq!(log.take(), ["undo 1", "run 2 element=true"]);
    render(&mut world, &mut root, layer(vec![]));
    assert_eq!(log.take(), ["undo 2"]);
    root.unmount(&mut WorldEdit::new(&mut world));
    assert!(root.instance().is_none());
}

#[test]
fn effect_state_change_rerenders_synchronously() {
    let mut world = world();
    let mut root = Root::new();
    let loader = |cx: &mut Cx| {
        let (loaded, set_loaded) = cx.use_state(|| false);
        cx.use_effect((), move |event| event.set(set_loaded, true));
        text_label(if loaded { "ready" } else { "loading" }).key("Status")
    };
    render(&mut world, &mut root, layer(vec![stateful(loader)]));
    let id = root.find(&["Layer", "Status"]).unwrap();
    assert_eq!(text(&world, id), "ready");
}

#[derive(Clone, PartialEq)]
struct Theme {
    ink: Color,
}

fn themed(cx: &mut Cx) -> El {
    let theme = cx.use_context::<Theme>().expect("a theme above");
    text_label("x").key("Themed").text_color(theme.ink)
}

#[test]
fn context_reaches_components_below_provider() {
    let mut world = world();
    let mut root = Root::new();
    let ink = Color::new(1.0, 0.0, 0.0);
    render(
        &mut world,
        &mut root,
        layer(vec![provide(Theme { ink }, [stateful(themed)])]),
    );
    let id = root.find(&["Layer", "Themed"]).unwrap();
    assert_eq!(
        property(&world, id, "TextColor"),
        Variant::Color(ink.to_array())
    );
}

#[test]
fn actions_and_observers_reach_system() {
    let mut world = world();
    let mut root = Root::new();
    let typed = Log::default();
    let typed_in = typed.clone();
    render(
        &mut world,
        &mut root,
        layer(vec![
            text_button("Leave").key("Leave").action("leave"),
            text_box()
                .key("Box")
                .on_change("Text", move |event| typed_in.push(event.text())),
        ]),
    );
    let leave = root.find(&["Layer", "Leave"]).unwrap();
    assert_eq!(activate(&mut world, &mut root, leave), ["leave"]);

    let field = root.find(&["Layer", "Box"]).unwrap();
    let handle = WorldRead::new(&world)
        .handle::<crate::world_api::TextBox>(field)
        .unwrap();
    WorldEdit::new(&mut world)
        .gui_mut(handle)
        .unwrap()
        .set_text("hello".into())
        .unwrap();
    world.drain_instance_events();
    root.dispatch(&mut WorldEdit::new(&mut world), &GuiEvents::default())
        .unwrap();
    assert_eq!(typed.take(), ["hello"]);
}

#[test]
fn reconciliation_recreates_destroyed_instance() {
    let mut world = world();
    let mut root = Root::new();
    let tree = || layer(vec![frame().key("F")]);
    render(&mut world, &mut root, tree());
    let first = root.find(&["Layer", "F"]).unwrap();
    world.instances_mut().destroy(first).unwrap();
    render(&mut world, &mut root, tree());
    let second = root.find(&["Layer", "F"]).unwrap();
    assert_ne!(first, second);
    assert!(world.node(second).is_some());
}

#[test]
fn restart_keeps_instances_and_saved_state() {
    let mut world = world();
    let mut root = Root::new();
    render(&mut world, &mut root, layer(vec![stateful(counter)]));
    let button = root.find(&["Layer", "Counter"]).unwrap();
    for _ in 0..3 {
        activate(&mut world, &mut root, button);
    }
    root.update(&mut WorldEdit::new(&mut world)).unwrap();
    let saved = serde_json::to_value(&root).unwrap();

    let mut restored: Root = serde_json::from_value(saved).unwrap();
    render(&mut world, &mut restored, layer(vec![stateful(counter)]));
    assert_eq!(restored.find(&["Layer", "Counter"]), Some(button));
    assert_eq!(text(&world, button), "Count: 3");
    assert!(restored.take_resets().is_empty());

    let mut again: Root = serde_json::from_value(serde_json::to_value(&restored).unwrap()).unwrap();
    render(&mut world, &mut again, layer(vec![frame().key("Other")]));
    assert!(world.node(button).is_none());
}

#[test]
fn layouts_and_decorations_are_components_of_element() {
    use crate::instance::object::ComponentKind;
    let mut world = world();
    let mut root = Root::new();
    let tree = |with_stroke: bool, radius: f32| {
        let list = frame()
            .key("List")
            .child(column(4).key("Layout"))
            .child(padding(8).key("Padding"))
            .child(corner(radius).key("Corner"))
            .child(scrolling_frame().key("Scroll"));
        layer(vec![if with_stroke {
            list.child(stroke(Color::new(1.0, 1.0, 1.0), 2.0).key("Stroke"))
        } else {
            list
        }])
    };
    render(&mut world, &mut root, tree(true, 6.0));
    let list = root.find(&["Layer", "List"]).unwrap();
    assert!(
        root.find(&["Layer", "List", "Scroll"]).is_some(),
        "children stay instances"
    );
    let kinds = world.instances().builtin_kinds(list);
    for kind in [
        ComponentKind::Layout,
        ComponentKind::Padding,
        ComponentKind::Corner,
        ComponentKind::Stroke,
    ] {
        assert!(kinds.contains(&kind), "{kind:?} on the frame: {kinds:?}");
    }
    assert_eq!(
        world.instances().child_ids(list).len(),
        1,
        "only the scroller is a child"
    );
    assert!(matches!(
        property(&world, list, "Layout.Flow"),
        Variant::Enum(_)
    ));

    render(&mut world, &mut root, tree(false, 12.0));
    assert!(
        !world.instances().has_builtin(list, ComponentKind::Stroke),
        "no longer rendered"
    );
    match property(&world, list, "Corner.Radius") {
        Variant::UDim(radius) => assert_eq!(radius.offset, 12),
        other => panic!("{other:?}"),
    }
}

#[test]
fn reconciliation_skips_unchanged_props() {
    use crate::instance::InstanceEventKind;
    let journal = |world: &mut World| -> Vec<String> {
        world
            .instances_mut()
            .drain_events()
            .into_iter()
            .filter_map(|event| match event.kind {
                InstanceEventKind::Changed(name) => Some(name.into_owned()),
                _ => None,
            })
            .collect()
    };
    let mut world = world();
    let mut root = Root::new();
    let tree = |score: u32| {
        layer(vec![
            frame()
                .key("Panel")
                .size(UDim2::from_offset(200, 80))
                .child(text_label(format!("Score: {score}")).key("score"))
                .child(text_button("Again").key("again")),
        ])
    };
    render(&mut world, &mut root, tree(3));
    journal(&mut world);
    render(&mut world, &mut root, tree(3));
    assert!(
        journal(&mut world).is_empty(),
        "nothing changed, nothing set"
    );
    render(&mut world, &mut root, tree(4));
    assert_eq!(journal(&mut world), ["Text"]);
}

#[test]
fn on_key_registers_and_dispatches_element_handler() {
    use crate::gui::focus::KeyChord;
    use crate::world_api::KeyCode;
    let mut world = world();
    let mut root = Root::new();
    let heard = std::sync::Arc::new(AtomicUsize::new(0));
    let list = |keys: bool, heard: std::sync::Arc<AtomicUsize>| {
        let element = frame().key("List");
        let element = if keys {
            element
                .on_key(KeyCode(274), {
                    let heard = heard.clone();
                    move |_| {
                        heard.fetch_add(1, Ordering::SeqCst);
                    }
                })
                .on_key(KeyChord::key(27).shift(), |_| {})
        } else {
            element
        };
        layer(vec![element])
    };
    render(&mut world, &mut root, list(true, heard.clone()));
    let id = root.find(&["Layer", "List"]).unwrap();
    let claims = |world: &World| match &world.node(id).unwrap().component {
        crate::instance::InstanceComponent::GuiObject(gui) => gui.focus.keys.to_vec(),
        _ => unreachable!(),
    };
    assert_eq!(
        claims(&world),
        vec![KeyChord::key(274), KeyChord::key(27).shift()]
    );
    let mut events = GuiEvents::default();
    for chord in [KeyChord::key(274), KeyChord::key(273)] {
        events.push(GuiEvent {
            target: id,
            kind: GuiEventKind::Key(chord),
        });
    }
    root.dispatch(&mut WorldEdit::new(&mut world), &events)
        .unwrap();
    assert_eq!(heard.load(Ordering::SeqCst), 1, "its own key alone");
    render(&mut world, &mut root, list(false, heard));
    assert!(
        claims(&world).is_empty(),
        "a handler gone lets go of its key"
    );
}
