use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::gui::{
    GuiLayerComponent, GuiObjectComponent, GuiObjectKind, TextXAlignment, TextYAlignment,
};
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::reflection::UDimValue;
use asterune_game_core::text_metrics::GuiFontFace;
use asterune_game_core::{gui, text_metrics};

use super::*;
use crate::render::{GuiInteraction, GuiRenderData};
use crate::text_geometry::TextGeometry;

struct Field {
    world: WorldRef,
    router: GuiRouter,
    id: u64,
}

impl Field {
    fn new(text: &str) -> Self {
        let mut world = World::new_with_context(RuntimeContext::Studio);
        let arena = world.instances_mut();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        let mut component = GuiObjectComponent::new(GuiObjectKind::TextBox);
        component.size = [
            UDimValue {
                scale: 0.0,
                offset: 400,
            },
            UDimValue {
                scale: 0.0,
                offset: 60,
            },
        ];
        let properties = component.text.as_mut().unwrap();
        properties.text = text.to_owned();
        properties.text_size = 14.0;
        properties.font_mono = true;
        let text_box = component.text_box.as_mut().unwrap();
        text_box.multi_line = true;
        text_box.clear_text_on_focus = false;
        text_box.cursor_position = text.len();
        let id = arena.allocate(
            ClassId::TextBox,
            "Field",
            InstanceComponent::GuiObject(component),
        );
        arena.set_parent(id, Some(screen)).unwrap();
        world.set_gui_focus(Some(id), asterune_game_core::world::FocusChange::default());
        let world = WorldRef::new(world);
        let mut field = Self {
            world,
            router: GuiRouter::default(),
            id,
        };
        field.sync();
        field
    }

    fn frame(&self) -> GuiFrame<'_> {
        GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        }
    }

    fn sync(&mut self) {
        let frame = GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        self.router.validate_focus(&frame);
    }

    fn service_focus(&mut self) {
        let frame = GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        self.router.service_focus_requests(&frame);
    }

    fn focus(&mut self, target: Option<u64>) {
        let frame = GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        self.router.set_text_focus(&frame, target, false);
    }

    fn ask_for_focus(&mut self) {
        let mut world = self.world.borrow_mut();
        let node = world.node_mut(self.id).unwrap();
        let InstanceComponent::GuiObject(gui) = &mut node.component else {
            unreachable!()
        };
        gui.text_box.as_mut().unwrap().focus_request = 1;
        let id = self.id;
        world.instances_mut().note_focus_request(id, 1);
    }

    fn key(&mut self, code: KeyCode, text: Option<&str>, modifiers: TextModifiers) {
        let frame = GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        self.router.process_keyboard(
            &frame,
            PhysicalKey::Code(code),
            text,
            true,
            modifiers,
            &mut |_| false,
        );
    }

    fn configure(&mut self, edit: impl FnOnce(&mut GuiObjectComponent)) {
        let mut world = self.world.borrow_mut();
        world
            .instances_mut()
            .edit_gui(self.id, |gui| edit(gui))
            .expect("the field is a GUI object");
    }

    fn pointer(&mut self, event: GuiPointerEvent) {
        let frame = GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        self.router.process_pointer(&frame, event);
    }

    fn press_at(&mut self, at: (f32, f32)) {
        self.pointer(GuiPointerEvent::Moved(at));
        self.pointer(GuiPointerEvent::Button1Pressed);
    }

    fn click_at(&mut self, at: (f32, f32)) {
        self.press_at(at);
        self.pointer(GuiPointerEvent::Button1Released);
    }

    fn point(&self, line: usize, column: usize) -> (f32, f32) {
        let cell = text_metrics::line_advance_width("M", 14.0, GuiFontFace::Mono, 0.0);
        let pitch = text_metrics::gui_line_step(14.0, 1.0);
        (
            column as f32 * cell + 1.0,
            line as f32 * pitch + pitch * 0.5,
        )
    }

    fn selected(&self) -> Option<String> {
        let world = self.world.borrow();
        let (text, properties) = text_box_of(&world, self.id, true)?;
        gui::text_edit_selection(&text, &properties).map(str::to_owned)
    }

    fn ime(&mut self, event: &winit::event::Ime) -> bool {
        let frame = GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        self.router.process_ime(&frame, event)
    }

    fn text(&self) -> String {
        let world = self.world.borrow();
        let node = world.node(self.id).unwrap();
        match &node.component {
            InstanceComponent::GuiObject(gui) => gui.text.as_ref().unwrap().text.clone(),
            _ => unreachable!(),
        }
    }

    fn caret(&self) -> (usize, Option<usize>) {
        let world = self.world.borrow();
        let node = world.node(self.id).unwrap();
        match &node.component {
            InstanceComponent::GuiObject(gui) => {
                let properties = gui.text_box.as_ref().unwrap();
                (properties.cursor_position, properties.selection_start)
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn capture_focus_request_serviced_by_host() {
    let mut field = Field::new("");
    field.focus(None);
    assert_eq!(field.router.focused_text_box(), None);

    field.ask_for_focus();
    assert_eq!(
        field.router.focused_text_box(),
        None,
        "a request alone moves nothing"
    );

    field.service_focus();
    assert_eq!(
        field.router.focused_text_box(),
        Some(field.id),
        "the host's frame hands the caret over"
    );

    field.key(KeyCode::KeyP, Some("p"), PLAIN);
    assert_eq!(field.text(), "p");

    field.focus(None);
    field.service_focus();
    assert_eq!(field.router.focused_text_box(), None);
}

const PLAIN: TextModifiers = TextModifiers {
    control: false,
    shift: false,
    alt: false,
};

#[test]
fn destroying_focused_box_dismisses_platform_keyboard() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let shown = Arc::new(AtomicBool::new(true));
    remote::on_keyboard({
        let shown = Arc::clone(&shown);
        move |visible| {
            shown.store(visible, Ordering::Relaxed);
        }
    });
    let mut field = Field::new("console draft");
    field
        .world
        .borrow_mut()
        .instances_mut()
        .destroy(field.id)
        .unwrap();
    field.service_focus();
    assert_eq!(field.router.focused_text_box(), None);
    assert!(
        !shown.load(Ordering::Relaxed),
        "a closed prompt hides the keyboard without another input event"
    );
}
const CTRL: TextModifiers = TextModifiers {
    control: true,
    shift: false,
    alt: false,
};
const SHIFT: TextModifiers = TextModifiers {
    control: false,
    shift: true,
    alt: false,
};

#[test]
fn arrow_keys_move_caret_and_insert_at_caret() {
    let mut field = Field::new("hello");
    field.key(KeyCode::ArrowLeft, None, PLAIN);
    field.key(KeyCode::ArrowLeft, None, PLAIN);
    assert_eq!(field.caret().0, 3);
    field.key(KeyCode::KeyX, Some("X"), PLAIN);
    assert_eq!(field.text(), "helXlo");
    assert_eq!(field.caret().0, 4);

    field.key(KeyCode::Backspace, None, PLAIN);
    assert_eq!(field.text(), "hello");

    field.key(KeyCode::Delete, None, PLAIN);
    assert_eq!(field.text(), "helo");
}

#[test]
fn shift_selects_and_typing_replaces() {
    let mut field = Field::new("hello");
    field.key(KeyCode::Home, None, PLAIN);
    for _ in 0..3 {
        field.key(KeyCode::ArrowRight, None, SHIFT);
    }
    assert_eq!(field.caret(), (3, Some(0)));
    field.key(KeyCode::KeyY, Some("y"), PLAIN);
    assert_eq!(field.text(), "ylo");
    assert_eq!(field.caret(), (1, None));

    field.key(KeyCode::KeyA, None, CTRL);
    assert_eq!(field.caret(), (3, Some(0)), "Ctrl+A takes the whole box");
    field.key(KeyCode::Backspace, None, PLAIN);
    assert_eq!(field.text(), "");
}

#[test]
fn multiline_box_enter_and_line_navigation() {
    let mut field = Field::new("alpha");
    field.key(KeyCode::Enter, None, PLAIN);
    field.key(KeyCode::KeyB, Some("beta"), PLAIN);
    assert_eq!(field.text(), "alpha\nbeta");

    field.key(KeyCode::ArrowUp, None, PLAIN);
    assert_eq!(field.caret().0, 4, "up keeps the column");
    field.key(KeyCode::Home, None, PLAIN);
    assert_eq!(field.caret().0, 0);
    field.key(KeyCode::End, None, CTRL);
    assert_eq!(
        field.caret().0,
        field.text().len(),
        "Ctrl+End is the whole text"
    );
}

#[test]
fn wrapped_box_navigates_visual_rows() {
    let text = "one two three four five six seven eight nine ten eleven twelve thirteen";
    let mut field = Field::new(text);
    {
        let mut world = field.world.borrow_mut();
        let node = world.node_mut(field.id).unwrap();
        if let InstanceComponent::GuiObject(gui) = &mut node.component {
            gui.text.as_mut().unwrap().text_wrapped = true;
            gui.size[0].offset = 160;
        }
    }
    let rows = {
        let world = field.world.borrow();
        let node = world.node(field.id).unwrap();
        let InstanceComponent::GuiObject(gui) = &node.component else {
            unreachable!()
        };
        let text = gui.text.as_ref().unwrap();
        let content = text.content();
        TextGeometry::new(&content, text, 14.0, [0.0, 0.0, 160.0, 60.0]).line_count()
    };
    assert!(rows >= 3, "the text wraps to several rows in 160px: {rows}");

    field.key(KeyCode::ArrowUp, None, PLAIN);
    let (after_up, _) = field.caret();
    assert!(
        after_up > 0 && after_up < text.len(),
        "up from the end lands on the row above, inside the text: {after_up}"
    );
    assert!(
        text[after_up..].len() < text.len() / 2,
        "and near the end, not at the top: {after_up}"
    );
    field.key(KeyCode::ArrowDown, None, PLAIN);
    assert_eq!(
        field.caret().0,
        text.len(),
        "down from the last row is the end"
    );
    for _ in 0..=rows {
        field.key(KeyCode::ArrowUp, None, PLAIN);
    }
    assert_eq!(field.caret().0, 0, "up past the first row is the start");
}

#[test]
fn read_only_box_selection() {
    let mut field = Field::new("hello");
    {
        let mut world = field.world.borrow_mut();
        let node = world.node_mut(field.id).unwrap();
        if let InstanceComponent::GuiObject(gui) = &mut node.component {
            gui.text_box.as_mut().unwrap().text_editable = false;
        }
    }
    field.key(KeyCode::ArrowLeft, None, SHIFT);
    assert_eq!(field.caret(), (4, Some(5)), "a movement still works");
    field.key(KeyCode::KeyZ, Some("z"), PLAIN);
    assert_eq!(field.text(), "hello", "and nothing typed into it lands");
}

#[test]
fn scrolling_frame_wheel_scrolls_both_axes() {
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let arena = world.instances_mut();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut frame = GuiObjectComponent::new(GuiObjectKind::ScrollingFrame);
    frame.size = [
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
    ];
    let scrolling = frame.scrolling.as_mut().unwrap();
    scrolling.canvas_size = [
        UDimValue {
            scale: 0.0,
            offset: 500,
        },
        UDimValue {
            scale: 0.0,
            offset: 300,
        },
    ];
    let id = arena.allocate(
        ClassId::ScrollingFrame,
        "Scroller",
        InstanceComponent::GuiObject(frame),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    let world = WorldRef::new(world);
    let mut router = GuiRouter::default();
    let frame = GuiFrame {
        world: &world,
        script: None,
        viewport: (1280, 720),
        inset: (0.0, 0.0, 0.0, 0.0),
        window: None,
        cursor_locked: false,
        clipboard: None,
    };
    router.process_pointer(&frame, GuiPointerEvent::Moved((50.0, 50.0)));
    let position = |world: &WorldRef| {
        let world = world.borrow();
        let node = world.node(id).unwrap();
        let InstanceComponent::GuiObject(gui) = &node.component else {
            unreachable!()
        };
        gui.scrolling.as_ref().unwrap().canvas_position
    };

    assert!(router.process_scroll(&frame, WheelDelta::lines(0.0, -1.0)));
    assert_eq!(position(&world), [0.0, 40.0], "one notch is forty pixels");
    for _ in 0..10 {
        router.process_scroll(&frame, WheelDelta::pixels(0.0, -4.0));
    }
    assert_eq!(
        position(&world),
        [0.0, 80.0],
        "ten four-pixel steps are one notch"
    );
    router.process_scroll(&frame, WheelDelta::pixels(-30.0, 0.0));
    assert_eq!(position(&world), [30.0, 80.0], "a sideways turn pans");
    router.process_scroll(&frame, WheelDelta::pixels(-1000.0, -1000.0));
    assert_eq!(position(&world), [300.0, 200.0], "clamped to the canvas");
    router.process_scroll(&frame, WheelDelta::lines(0.0, 100.0));
    assert_eq!(position(&world), [300.0, 0.0]);
}

#[test]
fn ime_composes_then_commits() {
    let mut field = Field::new("ab");
    field.key(KeyCode::ArrowLeft, None, PLAIN);
    assert!(field.ime(&winit::event::Ime::Enabled));
    assert!(field.ime(&winit::event::Ime::Preedit("日本".to_owned(), Some((3, 3)))));
    assert_eq!(field.text(), "ab", "composing changes nothing yet");
    let composition = field
        .router
        .composition()
        .expect("a composition in progress");
    assert_eq!((composition.text.as_str(), composition.caret), ("日本", 3));

    field.router.refresh_layouts(&field.frame());
    let data = {
        let world = field.world.borrow();
        let layouts = field.router.layouts();
        GuiRenderData::from_screen_layers_and_world_layouts(
            world.instances(),
            &layouts.layers().collect::<Vec<_>>(),
            &[],
            GuiInteraction {
                focused: Some(field.id),
                caret_visible: true,
                composition: Some(composition),
                ..Default::default()
            },
        )
    };
    assert_eq!(data.run_texts(), vec!["a日本b"]);

    assert!(field.ime(&winit::event::Ime::Commit("日本語".to_owned())));
    assert_eq!(field.text(), "a日本語b");
    assert_eq!(field.caret().0, 1 + "日本語".len());
    assert!(
        field.router.composition().is_none(),
        "the commit ends the composition"
    );

    field.ime(&winit::event::Ime::Preedit("x".to_owned(), None));
    field.ime(&winit::event::Ime::Disabled);
    assert!(
        field.router.composition().is_none(),
        "the method going away drops it"
    );
}

#[test]
fn escape_blurs_and_unfocused_router_ignores_keys() {
    let mut field = Field::new("hello");
    let _frame = field.frame();
    assert!(field.router.focused_text_box().is_some());
    field.key(KeyCode::Escape, None, PLAIN);
    assert!(field.router.focused_text_box().is_none());

    let frame = GuiFrame {
        world: &field.world,
        script: None,
        viewport: (1280, 720),
        inset: (0.0, 0.0, 0.0, 0.0),
        window: None,
        cursor_locked: false,
        clipboard: None,
    };
    assert!(!field.router.process_keyboard(
        &frame,
        PhysicalKey::Code(KeyCode::KeyA),
        Some("a"),
        true,
        PLAIN,
        &mut |_| false,
    ));
    assert_eq!(field.text(), "hello");
}

fn log(text: &str) -> Field {
    let mut field = Field::new(text);
    field.focus(None);
    field.configure(|gui| {
        gui.size[1].offset = 400;
        let properties = gui.text.as_mut().unwrap();
        properties.font_mono = true;
        properties.text_x_alignment = TextXAlignment::Left;
        properties.text_y_alignment = TextYAlignment::Top;
        gui.text_box.as_mut().unwrap().text_editable = false;
    });
    field
}

#[test]
fn drag_selects_across_lines() {
    let mut field = log("first line\nsecond line\nthird line");
    field.press_at(field.point(0, 6));
    assert_eq!(
        field.router.focused_text_box(),
        Some(field.id),
        "the press focuses"
    );
    assert_eq!(
        field.caret(),
        (6, None),
        "and puts the caret under the pointer"
    );

    field.pointer(GuiPointerEvent::Moved(field.point(2, 5)));
    assert_eq!(
        field.selected().as_deref(),
        Some("line\nsecond line\nthird")
    );
    field.pointer(GuiPointerEvent::Button1Released);
    field.pointer(GuiPointerEvent::Moved(field.point(1, 0)));
    assert_eq!(
        field.selected().as_deref(),
        Some("line\nsecond line\nthird")
    );

    field.press_at(field.point(2, 5));
    field.pointer(GuiPointerEvent::Moved(field.point(1, 7)));
    assert_eq!(field.selected().as_deref(), Some("line\nthird"));
    field.pointer(GuiPointerEvent::Button1Released);
}

#[test]
fn double_and_triple_click_select_word_and_line() {
    let mut field = log("ERROR: attempt to index nil\nWorld.Script:12");
    let on_attempt = field.point(0, 9);
    field.click_at(on_attempt);
    field.click_at(on_attempt);
    assert_eq!(field.selected().as_deref(), Some("attempt"));
    field.click_at(on_attempt);
    assert_eq!(
        field.selected().as_deref(),
        Some("ERROR: attempt to index nil\n")
    );

    let mut field = log("alpha beta gamma delta");
    field.click_at(field.point(0, 7));
    field.press_at(field.point(0, 7));
    field.pointer(GuiPointerEvent::Moved(field.point(0, 13)));
    assert_eq!(field.selected().as_deref(), Some("beta gamma"));
    field.pointer(GuiPointerEvent::Moved(field.point(0, 2)));
    assert_eq!(field.selected().as_deref(), Some("alpha beta"));
}

#[test]
fn shift_click_extends_selection() {
    let mut field = log("0123456789\nabcdefghij");
    field.click_at(field.point(0, 2));
    field.router.set_modifiers(SHIFT);
    field.router.last_text_press = None;
    field.click_at(field.point(1, 4));
    assert_eq!(field.selected().as_deref(), Some("23456789\nabcd"));
}

#[test]
fn rich_text_selection_excludes_markup() {
    let mut field = log("<b>ERROR:</b> nil &amp; more\nnext");
    field.configure(|gui| gui.text.as_mut().unwrap().rich_text = true);
    field.click_at(field.point(0, 0));
    field.key(KeyCode::End, None, SHIFT);
    assert_eq!(field.selected().as_deref(), Some("ERROR: nil & more"));
    field.key(KeyCode::KeyA, None, CTRL);
    assert_eq!(field.selected().as_deref(), Some("ERROR: nil & more\nnext"));
    assert_eq!(
        field.text(),
        "<b>ERROR:</b> nil &amp; more\nnext",
        "and nothing changed"
    );
}

#[test]
fn read_only_box_passes_unused_keys() {
    let mut field = log("hello");
    field.click_at(field.point(0, 2));
    let claimed = |field: &mut Field, code: KeyCode, text: Option<&str>, modifiers| {
        let frame = GuiFrame {
            world: &field.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        field.router.process_keyboard(
            &frame,
            PhysicalKey::Code(code),
            text,
            true,
            modifiers,
            &mut |_| false,
        )
    };
    assert!(claimed(&mut field, KeyCode::ArrowLeft, None, SHIFT));
    assert!(claimed(&mut field, KeyCode::KeyC, None, CTRL));
    assert!(claimed(&mut field, KeyCode::KeyA, None, CTRL));
    assert!(
        !claimed(&mut field, KeyCode::KeyS, None, CTRL),
        "Ctrl+S is the shell's"
    );
    assert!(
        !claimed(&mut field, KeyCode::KeyF, Some("f"), PLAIN),
        "a letter is the shell's"
    );
    assert!(!claimed(&mut field, KeyCode::Delete, None, PLAIN));
    assert!(!claimed(&mut field, KeyCode::Enter, None, PLAIN));
    assert_eq!(field.text(), "hello");
}

#[test]
fn click_hits_correct_line() {
    let text: String = (0..20).map(|index| format!("line {index:02}\n")).collect();
    let mut field = log(&text);
    field.click_at(field.point(17, 5));
    let (caret, _) = field.caret();
    assert_eq!(&text[caret..caret + 2], "17");
}

struct Panel {
    world: WorldRef,
    router: GuiRouter,
    screen: u64,
}

fn offsets(x: i32, y: i32) -> [UDimValue; 2] {
    [
        UDimValue {
            scale: 0.0,
            offset: x,
        },
        UDimValue {
            scale: 0.0,
            offset: y,
        },
    ]
}

impl Panel {
    fn new() -> Self {
        let mut world = World::new_with_context(RuntimeContext::Studio);
        let arena = world.instances_mut();
        let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        Self {
            world: WorldRef::new(world),
            router: GuiRouter::default(),
            screen,
        }
    }

    fn add(
        &mut self,
        kind: GuiObjectKind,
        class: ClassId,
        parent: Option<u64>,
        at: (i32, i32, i32, i32),
        edit: impl FnOnce(&mut GuiObjectComponent),
    ) -> u64 {
        let mut component = GuiObjectComponent::new(kind);
        component.position = offsets(at.0, at.1);
        component.size = offsets(at.2, at.3);
        edit(&mut component);
        let mut world = self.world.borrow_mut();
        let arena = world.instances_mut();
        let id = arena.allocate(class, "Element", InstanceComponent::GuiObject(component));
        arena
            .set_parent(id, Some(parent.unwrap_or(self.screen)))
            .unwrap();
        id
    }

    fn button(&mut self, parent: Option<u64>, x: i32, y: i32) -> u64 {
        self.add(
            GuiObjectKind::TextButton,
            ClassId::TextButton,
            parent,
            (x, y, 100, 30),
            |_| {},
        )
    }

    fn scope(
        &mut self,
        at: (i32, i32, i32, i32),
        scope: gui::focus::FocusScope,
        arrows: gui::focus::ArrowKeys,
    ) -> u64 {
        self.add(GuiObjectKind::Frame, ClassId::Frame, None, at, |gui| {
            gui.focus.scope = scope;
            gui.focus.arrow_keys = arrows;
        })
    }

    fn set_visible(&mut self, id: u64, visible: bool) {
        self.world
            .borrow_mut()
            .instances_mut()
            .edit_gui(id, |gui| gui.visible = visible);
    }

    fn with_frame<R>(&mut self, run: impl FnOnce(&mut GuiRouter, &GuiFrame<'_>) -> R) -> R {
        let frame = GuiFrame {
            world: &self.world,
            script: None,
            viewport: (1280, 720),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: None,
            cursor_locked: false,
            clipboard: None,
        };
        run(&mut self.router, &frame)
    }

    fn tap(&mut self, code: KeyCode, modifiers: TextModifiers) -> bool {
        let taken = self.down(code, modifiers);
        let released = self.up(code);
        assert_eq!(taken, released, "a release goes where its press went");
        taken
    }

    fn down(&mut self, code: KeyCode, modifiers: TextModifiers) -> bool {
        self.with_frame(|router, frame| {
            router.process_keyboard(
                frame,
                PhysicalKey::Code(code),
                None,
                true,
                modifiers,
                &mut |_| false,
            )
        })
    }

    fn up(&mut self, code: KeyCode) -> bool {
        self.with_frame(|router, frame| {
            router.process_keyboard(
                frame,
                PhysicalKey::Code(code),
                None,
                false,
                PLAIN,
                &mut |_| false,
            )
        })
    }

    fn click(&mut self, at: (f32, f32)) {
        for event in [
            GuiPointerEvent::Moved(at),
            GuiPointerEvent::Button1Pressed,
            GuiPointerEvent::Button1Released,
        ] {
            self.with_frame(|router, frame| router.process_pointer(frame, event));
        }
    }

    fn frame_tick(&mut self) {
        self.with_frame(|router, frame| {
            router.validate_focus(frame);
            router.service_focus_requests(frame);
        });
    }

    fn focused(&self) -> Option<u64> {
        self.world.borrow().gui_focus()
    }

    fn ring(&self) -> bool {
        self.world.borrow().gui_focus_visible()
    }

    fn activations(&self, id: u64) -> usize {
        self.world
            .borrow()
            .gui_input()
            .since(0)
            .filter(|event| {
                event.target == id
                    && event.kind == asterune_game_core::world::gui_input::GuiInputKind::Activated
            })
            .count()
    }
}

#[test]
fn tab_focuses_buttons_and_enter_or_space_activates() {
    let mut panel = Panel::new();
    let first = panel.button(None, 10, 10);
    let second = panel.button(None, 120, 10);
    let third = panel.button(None, 230, 10);
    assert!(panel.tap(KeyCode::Tab, PLAIN));
    assert_eq!(panel.focused(), Some(first));
    assert!(panel.ring(), "the keyboard shows where focus is");
    panel.tap(KeyCode::Tab, PLAIN);
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(third));
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(first), "Tab wraps");
    panel.tap(KeyCode::Tab, SHIFT);
    assert_eq!(panel.focused(), Some(third));
    panel.tap(KeyCode::ArrowLeft, PLAIN);
    assert_eq!(
        panel.focused(),
        Some(second),
        "an arrow goes to the nearest that way"
    );

    assert!(panel.tap(KeyCode::Enter, PLAIN));
    assert_eq!(panel.activations(second), 1);
    assert!(panel.down(KeyCode::Space, PLAIN));
    assert_eq!(panel.activations(second), 1, "Space presses on its release");
    assert_eq!(panel.router.pressed(), Some(second), "and shows it held");
    assert!(panel.up(KeyCode::Space));
    assert_eq!(panel.activations(second), 2);
    assert_eq!(panel.router.pressed(), None);
}

#[test]
fn button_click_releases_space_to_game() {
    let mut panel = Panel::new();
    let first = panel.button(None, 10, 10);
    let second = panel.button(None, 120, 10);
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(first));
    panel.click((150.0, 20.0));
    assert_eq!(panel.activations(second), 1, "the click pressed it");
    assert_eq!(
        panel.focused(),
        None,
        "a click does not give a button focus"
    );
    assert!(!panel.ring());
    assert!(
        !panel.tap(KeyCode::Space, PLAIN),
        "Space jumps; it does not press again"
    );
    assert!(
        !panel.tap(KeyCode::ArrowLeft, PLAIN),
        "nor do arrows move a focus no one has"
    );
    assert!(panel.tap(KeyCode::Tab, PLAIN), "Tab starts over");
    assert_eq!(panel.focused(), Some(first));
}

#[test]
fn text_box_click_hides_focus_ring_and_allows_tab() {
    let mut panel = Panel::new();
    let field = panel.add(
        GuiObjectKind::TextBox,
        ClassId::TextBox,
        None,
        (10, 10, 200, 30),
        |gui| {
            gui.text_box.as_mut().unwrap().clear_text_on_focus = false;
        },
    );
    let ok = panel.button(None, 10, 60);
    panel.click((50.0, 20.0));
    assert_eq!(panel.focused(), Some(field));
    assert_eq!(panel.router.focused_text_box(), Some(field));
    assert!(!panel.ring());
    assert!(panel.tap(KeyCode::Tab, PLAIN), "Tab leaves the box");
    assert_eq!(panel.focused(), Some(ok));
    assert_eq!(panel.router.focused_text_box(), None);
    assert!(panel.ring());
}

#[test]
fn toolbar_restores_focus_within_single_tab_stop() {
    use gui::focus::{ArrowKeys, FocusScope};
    let mut panel = Panel::new();
    let toolbar = panel.scope((0, 0, 400, 40), FocusScope::Group, ArrowKeys::Horizontal);
    let cut = panel.button(Some(toolbar), 0, 0);
    let copy = panel.button(Some(toolbar), 110, 0);
    let paste = panel.button(Some(toolbar), 220, 0);
    let after = panel.button(None, 0, 100);
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(cut));
    panel.tap(KeyCode::ArrowRight, PLAIN);
    panel.tap(KeyCode::ArrowRight, PLAIN);
    assert_eq!(panel.focused(), Some(paste));
    panel.tap(KeyCode::ArrowRight, PLAIN);
    assert_eq!(panel.focused(), Some(cut), "a toolbar wraps");
    panel.tap(KeyCode::End, PLAIN);
    assert_eq!(panel.focused(), Some(paste));
    panel.tap(KeyCode::ArrowLeft, PLAIN);
    assert_eq!(panel.focused(), Some(copy));
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(
        panel.focused(),
        Some(after),
        "Tab leaves the group in one step"
    );
    panel.tap(KeyCode::Tab, SHIFT);
    assert_eq!(
        panel.focused(),
        Some(copy),
        "and comes back to where it was"
    );
}

#[test]
fn dialog_traps_then_restores_focus() {
    use gui::focus::{ArrowKeys, FocusScope};
    let mut panel = Panel::new();
    let behind = panel.button(None, 10, 10);
    let other = panel.button(None, 120, 10);
    panel.tap(KeyCode::Tab, PLAIN);
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(other));
    let dialog = panel.scope((300, 200, 400, 200), FocusScope::Trap, ArrowKeys::None);
    let ok = panel.button(Some(dialog), 20, 150);
    let cancel = panel.button(Some(dialog), 130, 150);
    panel.frame_tick();
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(
        panel.focused(),
        Some(cancel),
        "opening it focused its first; Tab stays inside"
    );
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(ok));
    panel.click((15.0, 15.0));
    assert_eq!(panel.activations(behind), 1);
    assert_eq!(panel.focused(), None);
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(ok));
    panel.set_visible(dialog, false);
    panel.frame_tick();
    assert_eq!(panel.focused(), Some(other), "closing it gives focus back");
}

#[test]
fn menu_close_restores_opener_focus() {
    use gui::focus::{ArrowKeys, FocusScope};
    let mut panel = Panel::new();
    let opener = panel.button(None, 10, 10);
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(opener));
    let menu = panel.scope((10, 50, 200, 200), FocusScope::Trap, ArrowKeys::Vertical);
    let _first = panel.button(Some(menu), 0, 0);
    let chosen = panel.button(Some(menu), 0, 40);
    panel.world.borrow_mut().set_gui_focus(
        Some(chosen),
        asterune_game_core::world::FocusChange {
            visible: true,
            ..Default::default()
        },
    );
    panel.frame_tick();
    assert_eq!(
        panel.focused(),
        Some(chosen),
        "the trap keeps the row it opened on"
    );
    panel.set_visible(menu, false);
    panel.frame_tick();
    assert_eq!(
        panel.focused(),
        Some(opener),
        "closing it gives focus to what opened it, not to the row"
    );
}

#[test]
fn f6_moves_between_regions() {
    use gui::focus::{ArrowKeys, FocusScope};
    let mut panel = Panel::new();
    let ribbon = panel.scope((0, 0, 1280, 40), FocusScope::Region, ArrowKeys::None);
    let save = panel.button(Some(ribbon), 0, 0);
    let tree = panel.scope((0, 50, 300, 600), FocusScope::Region, ArrowKeys::None);
    let first = panel.button(Some(tree), 0, 0);
    let second = panel.button(Some(tree), 0, 40);
    assert!(panel.tap(KeyCode::F6, PLAIN));
    assert_eq!(panel.focused(), Some(save));
    panel.tap(KeyCode::F6, PLAIN);
    assert_eq!(panel.focused(), Some(first));
    panel.tap(KeyCode::ArrowDown, PLAIN);
    assert_eq!(panel.focused(), Some(second));
    panel.tap(KeyCode::F6, PLAIN);
    assert_eq!(panel.focused(), Some(save));
    panel.tap(KeyCode::F6, SHIFT);
    assert_eq!(panel.focused(), Some(second), "a region keeps its place");
}

#[test]
fn gamepad_moves_focus_through_ui_commands() {
    use asterune_game_core::gui::focus::Direction;
    use asterune_game_core::world::UiCommand;
    let mut panel = Panel::new();
    let left = panel.button(None, 10, 10);
    let right = panel.button(None, 300, 10);
    panel
        .world
        .borrow_mut()
        .push_ui_command(UiCommand::Move(Direction::Right));
    panel.frame_tick();
    assert_eq!(
        panel.focused(),
        Some(left),
        "the first move finds the first"
    );
    assert!(panel.ring());
    panel
        .world
        .borrow_mut()
        .push_ui_command(UiCommand::Move(Direction::Right));
    panel.frame_tick();
    assert_eq!(panel.focused(), Some(right));
    panel.world.borrow_mut().push_ui_command(UiCommand::Accept);
    panel.frame_tick();
    assert_eq!(panel.activations(right), 1);
}

#[test]
fn initial_focus_waits_for_layout() {
    use asterune_game_core::world::FocusChange;
    let mut panel = Panel::new();
    let unseen = panel.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        None,
        (10, 10, 0, 0),
        |_| {},
    );
    let shown = panel.button(None, 10, 50);
    let within = panel.screen;
    {
        let mut world = panel.world.borrow_mut();
        let guessed = gui::focus::first_in_tree(world.instances(), within);
        assert_eq!(guessed, Some(unseen), "the tree alone guesses the first");
        world.set_gui_focus(
            guessed,
            FocusChange {
                visible: true,
                ..Default::default()
            },
        );
        world.note_focus_first(within, unseen);
    }
    panel.frame_tick();
    assert_eq!(
        panel.focused(),
        Some(shown),
        "the laid-out first takes over"
    );
    assert!(panel.ring());
}

#[test]
fn group_focus_starts_at_selected_member() {
    use gui::focus::{ArrowKeys, FocusScope};
    let mut panel = Panel::new();
    let tabs = panel.scope((0, 0, 400, 40), FocusScope::Group, ArrowKeys::Horizontal);
    panel.button(Some(tabs), 0, 0);
    let open = panel.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        Some(tabs),
        (110, 0, 100, 30),
        |gui| {
            gui.focus.access = Some(Box::new(gui::access::GuiAccess {
                selected: true,
                ..Default::default()
            }))
        },
    );
    let world = panel.world.borrow();
    assert_eq!(
        gui::focus::first_in_tree(world.instances(), panel.screen),
        Some(open),
        "the open tab, as Tab would enter the group"
    );
}

#[test]
fn window_blur_releases_held_keys() {
    let mut panel = Panel::new();
    let button = panel.button(None, 10, 10);
    panel.tap(KeyCode::Tab, PLAIN);
    assert!(
        panel.down(KeyCode::Space, PLAIN),
        "Space holds the button down"
    );
    let state = |panel: &Panel| match &panel.world.borrow().node(button).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui.gui_state,
        _ => unreachable!(),
    };
    assert_eq!(state(&panel), 2);
    panel.with_frame(|router, frame| router.forget_held_keys(frame));
    assert_eq!(state(&panel), 0, "shown let go");
    assert!(
        !panel.up(KeyCode::Space),
        "its release is not the interface's"
    );
    assert_eq!(panel.activations(button), 0, "and nothing was pressed");
}

#[test]
fn removal_advances_visible_focus() {
    let mut panel = Panel::new();
    let one = panel.button(None, 10, 10);
    let two = panel.button(None, 10, 50);
    let three = panel.button(None, 10, 90);
    panel.tap(KeyCode::Tab, PLAIN);
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(two));
    panel.set_visible(two, false);
    panel.frame_tick();
    assert_eq!(panel.focused(), Some(three), "the next in its scope");
    let _ = one;
}

#[test]
fn focus_scrolls_minimum_distance_into_view() {
    let mut panel = Panel::new();
    let list = panel.add(
        GuiObjectKind::ScrollingFrame,
        ClassId::ScrollingFrame,
        None,
        (0, 0, 200, 100),
        |gui| {
            let scrolling = gui.scrolling.as_mut().unwrap();
            scrolling.canvas_size = offsets(0, 1000);
        },
    );
    let top = panel.button(Some(list), 0, 0);
    let _ = panel.button(Some(list), 0, 40);
    let far = panel.button(Some(list), 0, 300);
    let canvas = |panel: &Panel| {
        let world = panel.world.borrow();
        let Some(InstanceComponent::GuiObject(gui)) = world.node(list).map(|node| &node.component)
        else {
            unreachable!()
        };
        gui.scrolling.as_ref().unwrap().canvas_position
    };
    for _ in 0..3 {
        panel.tap(KeyCode::Tab, PLAIN);
    }
    assert_eq!(panel.focused(), Some(far), "out of sight is still in reach");
    assert_eq!(
        canvas(&panel),
        [0.0, 230.0],
        "its bottom edge meets the frame's"
    );
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(top));
    assert_eq!(canvas(&panel), [0.0, 0.0], "and back up for the first");
}

impl Panel {
    fn claim(&mut self, id: u64, chord: gui::focus::KeyChord) {
        self.world.borrow_mut().instances_mut().edit_gui(id, |gui| {
            let mut keys = gui.focus.keys.to_vec();
            keys.push(chord);
            gui.focus.keys = keys.into();
        });
    }

    fn keys_heard(&self, id: u64) -> Vec<gui::focus::KeyChord> {
        self.world
            .borrow()
            .gui_input()
            .since(0)
            .filter(|event| event.target == id)
            .filter_map(|event| match event.kind {
                asterune_game_core::world::gui_input::GuiInputKind::Key(chord) => Some(chord),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn focused_key_handler_runs_first() {
    use gui::focus::{ArrowKeys, FocusScope, KeyChord};
    const DOWN: u32 = 274;
    const ESCAPE: u32 = 27;
    let mut panel = Panel::new();
    let list = panel.scope((0, 0, 300, 300), FocusScope::None, ArrowKeys::None);
    let first = panel.button(Some(list), 0, 0);
    let second = panel.button(Some(list), 0, 40);
    panel.claim(list, KeyChord::key(DOWN));
    panel.claim(list, KeyChord::key(ESCAPE).shift());
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(first));
    assert!(panel.tap(KeyCode::ArrowDown, PLAIN), "the list takes Down");
    assert_eq!(panel.focused(), Some(first), "so it does not move focus");
    assert_eq!(panel.keys_heard(list), vec![KeyChord::key(DOWN)]);
    assert!(
        !panel.tap(KeyCode::Escape, PLAIN),
        "Escape alone is not its"
    );
    assert!(panel.tap(KeyCode::Escape, SHIFT), "Shift+Escape is");
    assert!(
        !panel.tap(KeyCode::Space, CTRL),
        "a key nothing takes goes on to the game"
    );
    panel.tap(KeyCode::Tab, PLAIN);
    assert_eq!(panel.focused(), Some(second), "Tab is still the router's");
}

#[test]
fn text_box_processes_input_before_parent_handlers() {
    use gui::focus::{ArrowKeys, FocusScope, KeyChord};
    const KEY_A: u32 = 97;
    const F2: u32 = 283;
    let mut panel = Panel::new();
    let form = panel.scope((0, 0, 300, 300), FocusScope::None, ArrowKeys::None);
    let field = panel.add(
        GuiObjectKind::TextBox,
        ClassId::TextBox,
        Some(form),
        (0, 0, 200, 30),
        |gui| {
            gui.text_box.as_mut().unwrap().clear_text_on_focus = false;
        },
    );
    panel.claim(form, KeyChord::key(KEY_A));
    panel.claim(form, KeyChord::key(F2));
    panel.click((20.0, 10.0));
    assert_eq!(panel.router.focused_text_box(), Some(field));
    let typed = panel.with_frame(|router, frame| {
        router.process_keyboard(
            frame,
            PhysicalKey::Code(KeyCode::KeyA),
            Some("a"),
            true,
            PLAIN,
            &mut |_| false,
        )
    });
    assert!(typed);
    assert!(panel.keys_heard(form).is_empty(), "the box typed it");
    assert!(
        panel.tap(KeyCode::F2, PLAIN),
        "a key the box passes on reaches the form"
    );
    assert_eq!(panel.keys_heard(form), vec![KeyChord::key(F2)]);
}

#[test]
fn dialog_consumes_unfocused_key_events() {
    use gui::focus::{ArrowKeys, FocusScope, KeyChord};
    const ESCAPE: u32 = 27;
    let mut panel = Panel::new();
    let dialog = panel.scope((100, 100, 300, 200), FocusScope::Trap, ArrowKeys::None);
    panel.claim(dialog, KeyChord::key(ESCAPE));
    panel.frame_tick();
    assert_eq!(panel.focused(), None, "nothing in it takes focus");
    assert!(panel.down(KeyCode::Escape, PLAIN));
    assert!(
        panel.up(KeyCode::Escape),
        "its release is not the game's either"
    );
    assert_eq!(panel.keys_heard(dialog), vec![KeyChord::key(ESCAPE)]);
}

#[test]
fn screen_reader_actions_match_keyboard() {
    use crate::screen_reader::ReaderAction;
    use gui::focus::{ArrowKeys, FocusScope};
    let mut panel = Panel::new();
    let lone = panel.button(None, 10, 100);
    let toolbar = panel.scope((0, 0, 400, 40), FocusScope::Group, ArrowKeys::Horizontal);
    let first = panel.button(Some(toolbar), 10, 10);
    let second = panel.button(Some(toolbar), 120, 10);
    let label = panel.add(
        GuiObjectKind::TextLabel,
        ClassId::TextLabel,
        Some(lone),
        (0, 0, 20, 20),
        |_| {},
    );
    panel.frame_tick();

    panel.with_frame(|router, frame| router.reader_action(frame, ReaderAction::Focus(label)));
    assert_eq!(panel.focused(), Some(lone));
    assert!(panel.ring());
    panel.with_frame(|router, frame| router.reader_action(frame, ReaderAction::Press(second)));
    assert_eq!(panel.activations(second), 1);
    assert_eq!(panel.focused(), Some(lone));
    panel.with_frame(|router, frame| {
        router.reader_action(frame, ReaderAction::Key(first, KeyCode::ArrowRight))
    });
    assert_eq!(
        panel.focused(),
        Some(second),
        "the arrow moved along the group"
    );
}

#[test]
fn screen_reader_edits_text_and_announces_slider_value() {
    use crate::screen_reader::ReaderAction;
    let mut field = Field::new("old words");
    field.focus(None);
    let id = field.id;
    let frame = GuiFrame {
        world: &field.world,
        script: None,
        viewport: (1280, 720),
        inset: (0.0, 0.0, 0.0, 0.0),
        window: None,
        cursor_locked: false,
        clipboard: None,
    };
    field
        .router
        .reader_action(&frame, ReaderAction::SetText(id, "new words".into()));
    assert_eq!(field.text(), "new words", "the text is replaced");
    assert_eq!(
        field.world.borrow().gui_focus(),
        Some(id),
        "and the field has focus"
    );

    let mut panel = Panel::new();
    let slider = panel.button(None, 10, 10);
    panel
        .world
        .borrow_mut()
        .instances_mut()
        .edit_gui(slider, |gui| {
            gui.focus.access = Some(Box::new(gui::access::GuiAccess {
                role: gui::access::AccessibleRole::Slider,
                value: 2.0,
                min: 0.0,
                max: 10.0,
                ..Default::default()
            }));
        });
    panel.frame_tick();
    let value = |panel: &Panel| {
        panel
            .world
            .borrow()
            .node(slider)
            .and_then(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => {
                    gui.focus.access.as_ref().map(|access| access.value)
                }
                _ => None,
            })
    };
    panel.with_frame(|router, frame| {
        router.reader_action(frame, ReaderAction::SetNumber(slider, 7.5))
    });
    assert_eq!(value(&panel), Some(7.5));
    panel.with_frame(|router, frame| {
        router.reader_action(frame, ReaderAction::SetNumber(slider, 40.0))
    });
    assert_eq!(value(&panel), Some(10.0), "kept within its range");
}
