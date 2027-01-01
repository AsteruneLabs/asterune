use std::cell::{Cell, RefCell};

use crate::ScriptHost;
use asterune_game_core::WorldRef;
use asterune_game_core::gui::{Caret, GuiLayoutRect, TextBoxProperties, TextEdit};
use asterune_game_core::instance::{ClassId, ComponentClass, InstanceComponent};
use asterune_game_core::reflection::Variant;
use asterune_game_core::{InputEvent, World, gui, text_metrics};
use glam::Vec3;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::render::GuiComposition;
use crate::render::gui_input::{
    GuiInputState, GuiPointerEvent, GuiSignal, collect_gui_layout_layers, state,
};
use crate::text_geometry::TextGeometry;
use crate::{remote, text_geometry};

mod focus;
pub(crate) use focus::FocusCause;

pub(crate) struct GuiFrame<'a> {
    pub world: &'a WorldRef,
    pub script: Option<&'a ScriptHost>,
    pub viewport: (u32, u32),
    pub inset: (f32, f32, f32, f32),
    pub window: Option<&'a winit::window::Window>,
    pub cursor_locked: bool,
    pub clipboard: Option<&'a dyn TextClipboard>,
}

#[derive(Default)]
pub(crate) struct ScreenLayouts(Vec<std::sync::Arc<Vec<GuiLayoutRect>>>);

#[derive(Default)]
struct HeldLayouts(Vec<std::sync::Weak<Vec<GuiLayoutRect>>>);

impl HeldLayouts {
    fn all_alive(&self) -> bool {
        self.0.iter().all(|layer| layer.strong_count() > 0)
    }

    fn get(&self) -> ScreenLayouts {
        ScreenLayouts(self.0.iter().filter_map(std::sync::Weak::upgrade).collect())
    }
}

impl ScreenLayouts {
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &GuiLayoutRect> + Clone {
        self.0.iter().flat_map(|layer| layer.iter())
    }

    pub(crate) fn layers(&self) -> impl Iterator<Item = &[GuiLayoutRect]> {
        self.0.iter().map(|layer| layer.as_slice())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GuiLayoutKey {
    topology: u64,
    gui: u64,
    viewport: (u32, u32),
    inset: [u32; 4],
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PointerOutcome {
    pub sunk: bool,
}

#[derive(Default)]
pub(crate) struct GuiRouter {
    gui_input: GuiInputState,
    layouts: RefCell<HeldLayouts>,
    world_layouts: Vec<GuiLayoutRect>,
    layout_key: Cell<Option<GuiLayoutKey>>,
    layout_generation: Cell<u64>,
    pending_pointer: Option<(f32, f32)>,
    focus: focus::FocusState,
    cursor_icon: winit::window::CursorIcon,
    cursor_override: Option<winit::window::CursorIcon>,
    text_drag: Option<TextDrag>,
    composition: Option<GuiComposition>,
    last_text_press: Option<TextPress>,
    modifiers: TextModifiers,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TextGrain {
    Character,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug)]
struct TextDrag {
    target: u64,
    grain: TextGrain,
    origin: (usize, usize),
}

#[derive(Clone, Copy, Debug)]
struct TextPress {
    target: u64,
    at: asterune_platform::time::Instant,
    position: (f32, f32),
    count: u8,
}

const MULTI_CLICK_INTERVAL: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_millis(500);
const MULTI_CLICK_SLOP: f32 = 4.0;

impl GuiRouter {
    pub(crate) fn layouts(&self) -> ScreenLayouts {
        self.layouts.borrow().get()
    }

    fn input_layers<'a>(
        world_layouts: &'a [GuiLayoutRect],
        layouts: &'a ScreenLayouts,
    ) -> Vec<&'a [GuiLayoutRect]> {
        std::iter::once(world_layouts)
            .chain(layouts.layers())
            .collect()
    }

    pub(crate) fn set_world_layouts(&mut self, layouts: Vec<GuiLayoutRect>) {
        self.world_layouts = layouts;
    }

    fn scaled_size_range_of(&self, target: u64) -> [u8; 2] {
        self.layouts()
            .iter()
            .chain(self.world_layouts.iter())
            .find(|layout| layout.instance_id == target)
            .and_then(|layout| layout.component.text.as_ref())
            .map_or([1, 100], |text| text.scaled_size_range)
    }

    fn layout_rect_of(&self, target: u64) -> Option<[f32; 4]> {
        self.layouts()
            .iter()
            .chain(self.world_layouts.iter())
            .find(|layout| layout.instance_id == target)
            .map(|layout| [layout.x, layout.y, layout.w, layout.h])
    }

    fn text_rect_of(&self, target: u64) -> Option<[f32; 4]> {
        self.layouts()
            .iter()
            .chain(self.world_layouts.iter())
            .find(|layout| layout.instance_id == target)
            .map(GuiLayoutRect::text_rect)
    }

    pub(crate) fn takes_input_at(&self, cx: &GuiFrame<'_>, point: (f32, f32)) -> bool {
        self.refresh_layouts(cx);
        let layouts = self.layouts();
        state::takes_input_at(&Self::input_layers(&self.world_layouts, &layouts), point)
    }

    pub(crate) fn mouse_position(&self) -> Option<(f32, f32)> {
        self.gui_input.mouse_position()
    }

    pub(crate) fn active_hovered(&self) -> Option<u64> {
        self.gui_input.active_hovered()
    }

    pub(crate) fn pressed(&self) -> Option<u64> {
        self.gui_input.pressed().or(self.key_pressed())
    }

    pub(crate) fn release_weak_layouts(&self) {
        self.layouts.borrow_mut().0.clear();
        self.layout_key.set(None);
    }

    pub(crate) fn refresh_layouts(&self, cx: &GuiFrame<'_>) {
        let (inset, viewport) = (cx.inset, cx.viewport);
        let key = {
            let world = cx.world.borrow();
            let arena = world.instances();
            GuiLayoutKey {
                topology: arena.topology_revision(),
                gui: arena.class_revision(ComponentClass::Gui),
                viewport,
                inset: [
                    inset.0.to_bits(),
                    inset.1.to_bits(),
                    inset.2.to_bits(),
                    inset.3.to_bits(),
                ],
            }
        };
        if self.layout_key.get() == Some(key) && self.layouts.borrow().all_alive() {
            return;
        }
        let layouts = {
            let world = cx.world.borrow();
            collect_gui_layout_layers(world.instances(), viewport, inset)
        };
        *self.layouts.borrow_mut() =
            HeldLayouts(layouts.iter().map(std::sync::Arc::downgrade).collect());
        self.layout_key.set(Some(key));
        self.layout_generation
            .set(self.layout_generation.get().wrapping_add(1));
    }

    pub(crate) fn set_cursor_override(
        &mut self,
        window: Option<&winit::window::Window>,
        cursor: Option<&str>,
    ) {
        let cursor = cursor.and_then(named_cursor);
        if self.cursor_override == cursor {
            return;
        }
        self.cursor_override = cursor;
        let shown = cursor.unwrap_or_default();
        if self.cursor_icon != shown {
            self.cursor_icon = shown;
            if let Some(window) = window {
                window.set_cursor(shown);
            }
        }
    }

    pub(crate) fn layout_generation(&self) -> u64 {
        self.layout_generation.get()
    }

    pub(crate) fn reset_for_place(&mut self) {
        self.layouts.borrow_mut().0.clear();
        self.world_layouts.clear();
        self.layout_key.set(None);
        self.reset_focus();
        self.composition = None;
    }

    pub(crate) fn composition(&self) -> Option<GuiComposition> {
        self.composition.clone()
    }

    pub(crate) fn process_ime(&mut self, cx: &GuiFrame<'_>, event: &winit::event::Ime) -> bool {
        self.validate_focus(cx);
        let Some(target) = self.focused_text_box() else {
            self.composition = None;
            return false;
        };
        match event {
            winit::event::Ime::Enabled => {}
            winit::event::Ime::Preedit(text, cursor) => {
                self.composition = (!text.is_empty()).then(|| GuiComposition {
                    caret: cursor.map_or(text.len(), |(_, end)| end.min(text.len())),
                    text: text.clone(),
                });
            }
            winit::event::Ime::Commit(text) => {
                self.composition = None;
                if !text.is_empty() && self.text_box_is_editable(cx, target) {
                    self.edit_text(cx, target, TextEdit::Insert, text);
                }
            }
            winit::event::Ime::Disabled => self.composition = None,
        }
        true
    }

    pub(crate) fn note_pointer_moved(&mut self, position: (f32, f32)) {
        self.pending_pointer = Some(position);
    }

    pub(crate) fn flush_pending_pointer(&mut self, cx: &GuiFrame<'_>) {
        if let Some(position) = self.pending_pointer.take() {
            self.process_pointer(cx, GuiPointerEvent::Moved(position));
        }
        if self.text_drag.is_some() {
            self.drag_text_selection(cx);
        }
    }

    pub(crate) fn set_modifiers(&mut self, modifiers: TextModifiers) {
        self.modifiers = modifiers;
    }

    pub(crate) fn process_pointer(
        &mut self,
        cx: &GuiFrame<'_>,
        event: GuiPointerEvent,
    ) -> PointerOutcome {
        if matches!(
            event,
            GuiPointerEvent::Cancel | GuiPointerEvent::LeftViewport
        ) {
            self.pending_pointer = None;
        }
        self.validate_focus(cx);
        let captured = matches!(event, GuiPointerEvent::Moved(_))
            && self.gui_input.pointer_captured()
            && self.layout_key.get().is_some();
        if !captured {
            self.refresh_layouts(cx);
        }
        let result = {
            let layouts = self.layouts();
            let layers = Self::input_layers(&self.world_layouts, &layouts);
            self.gui_input.process_layered(&layers, event)
        };
        match event {
            GuiPointerEvent::Button1Pressed => {
                let pressed = result.signals.iter().find_map(|signal| match signal {
                    GuiSignal::MouseButton1Down { target, .. } => Some(*target),
                    _ => None,
                });
                match pressed.filter(|target| self.is_text_box(cx, *target)) {
                    Some(target) => self.press_text_box(cx, target),
                    None => self.focus_on_press(cx, pressed.or(self.gui_input.hovered())),
                }
            }
            GuiPointerEvent::Moved(_) if self.text_drag.is_some() => {
                self.drag_text_selection(cx);
            }
            GuiPointerEvent::Button1Released | GuiPointerEvent::Cancel => {
                self.text_drag = None;
            }
            _ => {}
        }
        {
            let hovered = self.gui_input.hovered();
            let mut world = cx.world.borrow_mut();
            for signal in &result.signals {
                let (target, state) = match signal {
                    GuiSignal::MouseEnter { target, .. } => (*target, 1),
                    GuiSignal::MouseLeave { target, .. } => (*target, 0),
                    GuiSignal::InputBegan { target, .. } => (*target, 2),
                    GuiSignal::InputBeganRight { target, .. } => (*target, 2),
                    GuiSignal::InputEnded { target, .. } => {
                        (*target, if hovered == Some(*target) { 1 } else { 0 })
                    }
                    GuiSignal::InputEndedRight { target, .. } => {
                        (*target, if hovered == Some(*target) { 1 } else { 0 })
                    }
                    GuiSignal::DragMoved { target, dx, dy } => {
                        if world
                            .instances_mut()
                            .edit_gui(*target, |gui| {
                                gui.position[0].offset = gui.position[0].offset.saturating_add(*dx);
                                gui.position[1].offset = gui.position[1].offset.saturating_add(*dy);
                            })
                            .is_some()
                        {
                            world.instances_mut().notify_changed(*target, "Position");
                        }
                        continue;
                    }
                    _ => continue,
                };
                if world.instances_mut().edit_gui(target, |gui| {
                    if !gui.interactable {
                        return false;
                    }
                    gui.gui_state = state;
                    true
                }) == Some(true)
                {
                    world.instances_mut().notify_changed(target, "GuiState");
                }
            }
        }
        let links: Vec<(u64, u16)> = result
            .signals
            .iter()
            .filter_map(|signal| match signal {
                GuiSignal::MouseButton1Click { target } => self
                    .link_at_pointer(cx, *target)
                    .map(|link| (*target, link)),
                _ => None,
            })
            .collect();
        {
            use asterune_game_core::world::gui_input::GuiInputKind as K;
            let input = |input_type: u32, state: u32, x: i32, y: i32, dx: i32, dy: i32| {
                K::Input(InputEvent {
                    input_type,
                    state,
                    key_code: 0,
                    position: Vec3::new(x as f32, y as f32, 0.0),
                    delta: Vec3::new(dx as f32, dy as f32, 0.0),
                })
            };
            let mut world = cx.world.borrow_mut();
            for signal in result.signals {
                let (target, kind) = match signal {
                    GuiSignal::MouseEnter { target, x, y } => (target, K::PointerEntered { x, y }),
                    GuiSignal::MouseLeave { target, x, y } => (target, K::PointerExited { x, y }),
                    GuiSignal::MouseButton1Down { target, x, y } => (target, K::Pressed { x, y }),
                    GuiSignal::MouseButton1Up { target, x, y } => (target, K::Released { x, y }),
                    GuiSignal::MouseButton1Click { target } => (target, K::Activated),
                    GuiSignal::MouseMoved { target, x, y } => (target, K::PointerMoved { x, y }),
                    GuiSignal::InputBegan { target, x, y } => (target, input(0, 0, x, y, 0, 0)),
                    GuiSignal::InputBeganRight { target, x, y } => {
                        (target, input(1, 0, x, y, 0, 0))
                    }
                    GuiSignal::InputChanged {
                        target,
                        x,
                        y,
                        dx,
                        dy,
                    } => (target, input(4, 1, x, y, dx, dy)),
                    GuiSignal::InputEnded { target, x, y } => (target, input(0, 2, x, y, 0, 0)),
                    GuiSignal::InputEndedRight { target, x, y } => {
                        (target, input(1, 2, x, y, 0, 0))
                    }
                    GuiSignal::DragBegin { target } => {
                        let Some(position) =
                            world.node(target).and_then(|node| match &node.component {
                                InstanceComponent::GuiObject(gui) => {
                                    Some(asterune_game_core::world::UDim2::new(
                                        gui.position[0].scale,
                                        gui.position[0].offset,
                                        gui.position[1].scale,
                                        gui.position[1].offset,
                                    ))
                                }
                                _ => None,
                            })
                        else {
                            continue;
                        };
                        (target, K::DragBegin { position })
                    }
                    GuiSignal::DragMoved { .. } => continue,
                    GuiSignal::DragStopped { target, x, y } => (target, K::DragStopped { x, y }),
                };
                world.record_gui_input(target, kind);
            }
            for (target, link) in links {
                world.record_gui_input(target, K::LinkActivated { link });
            }
        }
        if let Some(script) = cx.script {
            script.dispatch_gui_input();
        }
        if !cx.cursor_locked {
            let over_link = self.cursor_override.is_none()
                && self
                    .gui_input
                    .active_hovered()
                    .and_then(|id| self.link_at_pointer(cx, id))
                    .is_some();
            let cursor = self
                .cursor_override
                .or_else(|| {
                    self.gui_input.active_hovered().and_then(|id| {
                        let world = cx.world.borrow();
                        let node = world.node(id)?;
                        let named = match node.attributes.get("Cursor") {
                            Some(Variant::String(name)) => named_cursor(name),
                            _ => None,
                        };
                        Some(named.unwrap_or(match node.class {
                            _ if over_link => winit::window::CursorIcon::Pointer,
                            ClassId::TextButton => winit::window::CursorIcon::Pointer,
                            ClassId::TextBox => winit::window::CursorIcon::Text,
                            _ => winit::window::CursorIcon::Default,
                        }))
                    })
                })
                .unwrap_or(winit::window::CursorIcon::Default);
            if self.cursor_icon != cursor {
                self.cursor_icon = cursor;
                if let Some(window) = cx.window {
                    window.set_cursor(cursor);
                }
            }
        }
        PointerOutcome { sunk: result.sunk }
    }

    pub(crate) fn process_keyboard(
        &mut self,
        cx: &GuiFrame<'_>,
        key: PhysicalKey,
        text: Option<&str>,
        pressed: bool,
        modifiers: TextModifiers,
        on_submit: &mut dyn FnMut(u64) -> bool,
    ) -> bool {
        self.validate_focus(cx);
        let PhysicalKey::Code(code) = key else {
            return self.focus.focused_is_text;
        };
        if !pressed {
            let held = match self.focus.held_keys.iter().position(|held| *held == code) {
                Some(at) => {
                    self.focus.held_keys.swap_remove(at);
                    true
                }
                None => false,
            };
            if code == KeyCode::Space && self.focus.key_press.is_some() {
                self.release_key_press(cx);
            }
            return held || self.focus.focused_is_text;
        }
        let taken = self.press_key(cx, code, text, modifiers, on_submit);
        if taken && !self.focus.held_keys.contains(&code) {
            self.focus.held_keys.push(code);
        }
        taken
    }

    fn press_key(
        &mut self,
        cx: &GuiFrame<'_>,
        code: KeyCode,
        text: Option<&str>,
        modifiers: TextModifiers,
        on_submit: &mut dyn FnMut(u64) -> bool,
    ) -> bool {
        use focus::Handlers;
        if self.dispatch_key_handlers(cx, code, modifiers, Handlers::Own) {
            return true;
        }
        if let Some(target) = self.focused_text_box()
            && let Some(taken) = self.type_key(cx, target, code, text, modifiers, on_submit)
            && taken
        {
            return true;
        }
        if self.dispatch_key_handlers(cx, code, modifiers, Handlers::Ancestors) {
            return true;
        }
        self.navigation_key(cx, code, modifiers)
    }

    fn type_key(
        &mut self,
        cx: &GuiFrame<'_>,
        target: u64,
        code: KeyCode,
        text: Option<&str>,
        modifiers: TextModifiers,
        on_submit: &mut dyn FnMut(u64) -> bool,
    ) -> Option<bool> {
        let key = PhysicalKey::Code(code);
        let core_key = match key {
            PhysicalKey::Code(KeyCode::ArrowUp) => Some("Up"),
            PhysicalKey::Code(KeyCode::ArrowDown) => Some("Down"),
            PhysicalKey::Code(KeyCode::Tab) => Some("Tab"),
            PhysicalKey::Code(KeyCode::PageUp) => Some("PageUp"),
            PhysicalKey::Code(KeyCode::PageDown) => Some("PageDown"),
            PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => Some("Enter"),
            _ => None,
        };
        if let (Some(script), Some(key)) = (cx.script, core_key)
            && script.note_core_text_key(target, key, modifiers.shift, modifiers.control)
        {
            return Some(true);
        }
        if crate::app::keys::is_function_key(key)
            || (code == KeyCode::Tab && !modifiers.control && !modifiers.alt)
        {
            return None;
        }
        if !self.text_box_is_editable(cx, target) {
            let reads = matches!(
                key,
                PhysicalKey::Code(
                    KeyCode::Escape
                        | KeyCode::ArrowLeft
                        | KeyCode::ArrowRight
                        | KeyCode::ArrowUp
                        | KeyCode::ArrowDown
                        | KeyCode::Home
                        | KeyCode::End
                )
            ) || (modifiers.control
                && matches!(
                    key,
                    PhysicalKey::Code(KeyCode::KeyA | KeyCode::KeyC | KeyCode::KeyX)
                ));
            if !reads {
                return Some(false);
            }
        }
        Some(self.edit_key(cx, target, key, text, modifiers, on_submit))
    }

    fn edit_key(
        &mut self,
        cx: &GuiFrame<'_>,
        target: u64,
        key: PhysicalKey,
        text: Option<&str>,
        modifiers: TextModifiers,
        on_submit: &mut dyn FnMut(u64) -> bool,
    ) -> bool {
        let extend = modifiers.shift;
        let word = modifiers.word();
        let line = modifiers.line();
        if !self.text_box_is_editable(cx, target) {
            let reads = matches!(
                key,
                PhysicalKey::Code(
                    KeyCode::Escape
                        | KeyCode::ArrowLeft
                        | KeyCode::ArrowRight
                        | KeyCode::ArrowUp
                        | KeyCode::ArrowDown
                        | KeyCode::Home
                        | KeyCode::End
                )
            ) || (modifiers.control
                && matches!(
                    key,
                    PhysicalKey::Code(KeyCode::KeyA | KeyCode::KeyC | KeyCode::KeyX)
                ));
            if !reads {
                return false;
            }
        }
        let edit = match key {
            PhysicalKey::Code(KeyCode::Escape) => {
                self.cancel_text_focus(cx);
                return true;
            }
            PhysicalKey::Code(KeyCode::Enter) | PhysicalKey::Code(KeyCode::NumpadEnter) => {
                let multiline = self.text_box_is_multiline(cx, target);
                if on_submit(target) {
                    return true;
                }
                if !multiline {
                    self.set_text_focus(cx, None, true);
                    return true;
                }
                Some((TextEdit::Insert, "\n".to_owned()))
            }
            PhysicalKey::Code(KeyCode::Backspace) => {
                Some((TextEdit::Backspace { word }, String::new()))
            }
            PhysicalKey::Code(KeyCode::Delete) => Some((TextEdit::Delete { word }, String::new())),
            PhysicalKey::Code(KeyCode::ArrowLeft) if line => {
                Some((TextEdit::LineStart { extend }, String::new()))
            }
            PhysicalKey::Code(KeyCode::ArrowRight) if line => {
                Some((TextEdit::LineEnd { extend }, String::new()))
            }
            PhysicalKey::Code(KeyCode::ArrowUp) if line => {
                Some((TextEdit::DocumentStart { extend }, String::new()))
            }
            PhysicalKey::Code(KeyCode::ArrowDown) if line => {
                Some((TextEdit::DocumentEnd { extend }, String::new()))
            }
            PhysicalKey::Code(KeyCode::ArrowLeft) => {
                Some((TextEdit::Left { word, extend }, String::new()))
            }
            PhysicalKey::Code(KeyCode::ArrowRight) => {
                Some((TextEdit::Right { word, extend }, String::new()))
            }
            PhysicalKey::Code(KeyCode::ArrowUp) => match self.vertical_index(cx, target, -1) {
                Some(index) => {
                    self.move_caret(cx, target, index, extend);
                    return true;
                }
                None => Some((TextEdit::Up { extend }, String::new())),
            },
            PhysicalKey::Code(KeyCode::ArrowDown) => match self.vertical_index(cx, target, 1) {
                Some(index) => {
                    self.move_caret(cx, target, index, extend);
                    return true;
                }
                None => Some((TextEdit::Down { extend }, String::new())),
            },
            PhysicalKey::Code(KeyCode::Home) => Some((
                if modifiers.control {
                    TextEdit::DocumentStart { extend }
                } else {
                    TextEdit::LineStart { extend }
                },
                String::new(),
            )),
            PhysicalKey::Code(KeyCode::End) => Some((
                if modifiers.control {
                    TextEdit::DocumentEnd { extend }
                } else {
                    TextEdit::LineEnd { extend }
                },
                String::new(),
            )),
            PhysicalKey::Code(KeyCode::KeyA) if modifiers.control => {
                Some((TextEdit::SelectAll, String::new()))
            }
            PhysicalKey::Code(KeyCode::KeyC) if modifiers.control => {
                self.copy_selection(cx, target, false);
                return true;
            }
            PhysicalKey::Code(KeyCode::KeyX) if modifiers.control => {
                self.copy_selection(cx, target, true);
                return true;
            }
            PhysicalKey::Code(KeyCode::KeyV) if modifiers.control => {
                let pasted = cx.clipboard.and_then(|clipboard| clipboard.read());
                match pasted {
                    Some(value) => Some((TextEdit::Insert, value)),
                    None => return true,
                }
            }
            _ => {
                let filtered: String = text
                    .unwrap_or_default()
                    .chars()
                    .filter(|character| !character.is_control() || *character == '\n')
                    .collect();
                if filtered.is_empty() || modifiers.control {
                    return true;
                }
                Some((TextEdit::Insert, filtered))
            }
        };
        if let Some((edit, value)) = edit {
            self.edit_text(cx, target, edit, &value);
        }
        true
    }

    fn is_text_box(&self, cx: &GuiFrame<'_>, target: u64) -> bool {
        cx.world
            .borrow()
            .node(target)
            .is_some_and(|node| node.class == ClassId::TextBox)
    }

    fn with_text_geometry<T>(
        &self,
        cx: &GuiFrame<'_>,
        target: u64,
        answer: impl FnOnce(&TextGeometry<'_>) -> T,
    ) -> Option<T> {
        self.refresh_layouts(cx);
        let rect = self.text_rect_of(target)?;
        let world = cx.world.borrow();
        let node = world.node(target)?;
        let InstanceComponent::GuiObject(gui) = &node.component else {
            return None;
        };
        let Some(text) = &gui.text else {
            return None;
        };
        let properties = gui.text_box.as_ref();
        let focused = self.focused_text_box() == Some(target);
        let content = text_geometry::box_content(text, properties, focused);
        let point_size = if text.text_scaled {
            let [smallest, largest] = self.scaled_size_range_of(target);
            text_metrics::scaled_text_size(
                content.as_str(),
                text.font_weight,
                text.font_italic,
                rect[2],
                rect[3],
                text.text_wrapped,
            )
            .clamp(f32::from(smallest), f32::from(largest))
        } else {
            text.text_size
        };
        let mut geometry = TextGeometry::new(&content, text, point_size, rect);
        let truncates = text.text_truncate != 0 && !text.text_wrapped;
        if !text.text_wrapped && !truncates {
            geometry.scroll_single_line(
                properties
                    .filter(|_| focused)
                    .map(|properties| properties.cursor_position),
            );
        }
        Some(answer(&geometry))
    }

    fn vertical_index(&self, cx: &GuiFrame<'_>, target: u64, direction: i32) -> Option<usize> {
        let caret = {
            let world = cx.world.borrow();
            let node = world.node(target)?;
            let InstanceComponent::GuiObject(gui) = &node.component else {
                return None;
            };
            gui.text_box.as_ref()?.cursor_position
        };
        self.with_text_geometry(cx, target, |geometry| {
            let (x, line) = geometry.caret(caret);
            let count = geometry.line_count();
            if direction < 0 {
                if line == 0 {
                    return 0;
                }
                let y = geometry.line_y(line - 1) + geometry.pitch() * 0.5;
                geometry.index_at(x, y)
            } else {
                if line + 1 >= count {
                    return geometry.line_bytes(count - 1).end;
                }
                let y = geometry.line_y(line + 1) + geometry.pitch() * 0.5;
                geometry.index_at(x, y)
            }
        })
    }

    fn move_caret(&mut self, cx: &GuiFrame<'_>, target: u64, index: usize, extend: bool) {
        let moved = self.edit_caret(cx, target, |_, caret| {
            let before = *caret;
            caret.move_to(index, extend);
            *caret != before
        });
        if moved == Some(true) {
            cx.world
                .borrow_mut()
                .instances_mut()
                .notify_changed(target, "CursorPosition");
        }
    }

    fn link_at_pointer(&self, cx: &GuiFrame<'_>, target: u64) -> Option<u16> {
        let rich = {
            let world = cx.world.borrow();
            let node = world.node(target)?;
            let InstanceComponent::GuiObject(gui) = &node.component else {
                return None;
            };
            let text = gui.text.as_ref()?;
            if !text.rich_text || !text.text.contains("<a") {
                return None;
            }
            text.rich()?
        };
        if rich.links.is_empty() {
            return None;
        }
        let (x, y) = self.gui_input.mouse_position()?;
        self.with_text_geometry(cx, target, |geometry| {
            let index = geometry.index_at(x, y);
            let line = geometry.line_of(index);
            let top = geometry.line_y(line);
            if y < top || y >= top + geometry.pitch() {
                return None;
            }
            let left = geometry.line_x(line);
            if x < left || x > left + geometry.line_width(line) {
                return None;
            }
            let (caret_x, _) = geometry.caret(index);
            let under = if x < caret_x {
                rich.content[..index]
                    .char_indices()
                    .next_back()
                    .map_or(index, |(at, _)| at)
            } else {
                index
            };
            rich.link_at(under)
        })
        .flatten()
    }

    fn index_at_pointer(&self, cx: &GuiFrame<'_>, target: u64) -> Option<usize> {
        let (x, y) = self.gui_input.mouse_position()?;
        self.with_text_geometry(cx, target, |geometry| geometry.index_at(x, y))
    }

    fn press_text_box(&mut self, cx: &GuiFrame<'_>, target: u64) {
        let was_focused = self.focused_text_box() == Some(target);
        if self.focus.focused != Some(target) || cx.world.borrow().gui_focus_visible() {
            self.move_focus(cx, Some(target), FocusCause::Pointer, false, false);
        }
        if was_focused {
            remote::want_keyboard(true);
        }
        let Some(index) = self.index_at_pointer(cx, target) else {
            return;
        };
        let position = self.gui_input.mouse_position().unwrap_or_default();
        let now = asterune_platform::time::Instant::now();
        let count = match self.last_text_press {
            Some(last)
                if last.target == target
                    && now.duration_since(last.at) <= MULTI_CLICK_INTERVAL
                    && (last.position.0 - position.0).abs() <= MULTI_CLICK_SLOP
                    && (last.position.1 - position.1).abs() <= MULTI_CLICK_SLOP =>
            {
                if last.count >= 3 { 1 } else { last.count + 1 }
            }
            _ => 1,
        };
        self.last_text_press = Some(TextPress {
            target,
            at: now,
            position,
            count,
        });
        let extend = self.modifiers.shift && was_focused && count == 1;
        let drag = self.edit_caret(cx, target, |text, caret| {
            let (grain, origin) = match count {
                2 => (TextGrain::Word, gui::text_word_at(text, index)),
                3 => (TextGrain::Line, gui::text_line_at(text, index)),
                _ => (TextGrain::Character, (index, index)),
            };
            if extend {
                caret.anchor = Some(caret.anchor.unwrap_or(caret.position));
                caret.position = index;
            } else {
                caret.anchor = (origin.0 != origin.1).then_some(origin.0);
                caret.position = origin.1;
            }
            if caret.anchor == Some(caret.position) {
                caret.anchor = None;
            }
            let origin = if extend {
                (caret.anchor.unwrap_or(index), caret.anchor.unwrap_or(index))
            } else {
                origin
            };
            Some(TextDrag {
                target,
                grain,
                origin,
            })
        });
        self.text_drag = drag.flatten();
    }

    fn drag_text_selection(&mut self, cx: &GuiFrame<'_>) {
        let Some(drag) = self.text_drag else {
            return;
        };
        if self.focused_text_box() != Some(drag.target) {
            self.text_drag = None;
            return;
        }
        let Some(index) = self.index_at_pointer(cx, drag.target) else {
            return;
        };
        self.edit_caret(cx, drag.target, |text, caret| {
            let (start, end) = match drag.grain {
                TextGrain::Character => (index, index),
                TextGrain::Word => gui::text_word_at(text, index),
                TextGrain::Line => gui::text_line_at(text, index),
            };
            let (origin_start, origin_end) = drag.origin;
            if drag.grain == TextGrain::Character {
                caret.anchor = Some(origin_start);
                caret.position = index;
            } else if start < origin_start {
                caret.anchor = Some(origin_end);
                caret.position = start;
            } else {
                caret.anchor = Some(origin_start);
                caret.position = end.max(origin_end);
            }
            if caret.anchor == Some(caret.position) {
                caret.anchor = None;
            }
        });
    }

    fn edit_caret<T>(
        &self,
        cx: &GuiFrame<'_>,
        target: u64,
        act: impl FnOnce(&str, &mut Caret) -> T,
    ) -> Option<T> {
        let mut world = cx.world.borrow_mut();
        world
            .instances_mut()
            .edit_gui(target, |gui| {
                let (Some(properties), Some(text)) = (&mut gui.text_box, &gui.text) else {
                    return None;
                };
                let focused = self.focused_text_box() == Some(target);
                let content = text_geometry::box_content(text, Some(properties), focused);
                let source = content.as_str();
                let mut caret = Caret::read(properties, source);
                let answer = act(source, &mut caret);
                caret.position = gui::clamp_text_index(source, caret.position);
                caret.anchor = caret
                    .anchor
                    .map(|anchor| gui::clamp_text_index(source, anchor));
                caret.write(properties);
                Some(answer)
            })
            .flatten()
    }

    fn text_box_is_editable(&self, cx: &GuiFrame<'_>, target: u64) -> bool {
        cx.world
            .borrow()
            .node(target)
            .and_then(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => {
                    gui.text_box.as_ref().map(|value| value.text_editable)
                }
                _ => None,
            })
            .unwrap_or(true)
    }

    fn text_box_is_multiline(&self, cx: &GuiFrame<'_>, target: u64) -> bool {
        cx.world
            .borrow()
            .node(target)
            .and_then(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => {
                    gui.text_box.as_ref().map(|value| value.multi_line)
                }
                _ => None,
            })
            .unwrap_or(false)
    }

    fn copy_selection(&mut self, cx: &GuiFrame<'_>, target: u64, cut: bool) {
        let Some(clipboard) = cx.clipboard else {
            return;
        };
        let selected = {
            let world = cx.world.borrow();
            let Some((text, properties)) = text_box_of(&world, target, true) else {
                return;
            };
            let rich = rich_box_of(&world, target);
            match (gui::text_edit_selected_range(&text, &properties), rich) {
                (Some((start, end)), Some(rich)) if rich.content == text => {
                    Some(rich.plain_between(start, end))
                }
                _ => gui::text_edit_selection(&text, &properties).map(str::to_owned),
            }
        };
        let Some(selected) = selected else {
            return;
        };
        clipboard.write(&selected);
        if cut {
            self.edit_text(cx, target, TextEdit::Backspace { word: false }, "");
        }
    }

    fn edit_text(&mut self, cx: &GuiFrame<'_>, target: u64, edit: TextEdit, value: &str) {
        let mut world = cx.world.borrow_mut();
        let changes = world
            .instances_mut()
            .edit_gui(target, |gui| {
                let properties = gui.text_box.as_mut()?;
                let editable = properties.text_editable;
                let mutates = matches!(
                    edit,
                    TextEdit::Insert | TextEdit::Backspace { .. } | TextEdit::Delete { .. }
                );
                if mutates && !editable {
                    return None;
                }
                let text = gui.text.as_mut()?;
                if text.caret_in_content(properties) {
                    let mut content = text.content().as_str().to_owned();
                    let caret = Caret::read(properties, &content);
                    gui::apply_text_edit(&mut content, caret, edit, value).write(properties);
                    return None;
                }
                let before = text.text.len();
                let caret = Caret::read(properties, &text.text);
                let moved = caret;
                let caret = gui::apply_text_edit(&mut text.text, caret, edit, value);
                caret.write(properties);
                let typed = mutates && (text.text.len() != before || !value.is_empty());
                Some((typed, caret != moved))
            })
            .flatten();
        let Some((typed, moved)) = changes else {
            return;
        };
        if typed {
            world.instances_mut().notify_changed(target, "Text");
        }
        if moved {
            world
                .instances_mut()
                .notify_changed(target, "CursorPosition");
        }
    }

    pub(crate) fn process_scroll(&mut self, cx: &GuiFrame<'_>, wheel: WheelDelta) -> bool {
        let Some(mut target) = self.gui_input.hovered() else {
            return false;
        };
        let delta = wheel.lines;
        let sinks_world_input =
            cx.world
                .borrow()
                .node(target)
                .is_some_and(|node| match &node.component {
                    InstanceComponent::GuiObject(gui) => gui.active || gui.input_sink == 100,
                    _ => false,
                });
        {
            use asterune_game_core::world::gui_input::GuiInputKind as K;
            let (x, y) = self.gui_input.mouse_position().unwrap_or_default();
            let (px, py) = (x as i32, y as i32);
            let mut world = cx.world.borrow_mut();
            world.record_gui_input(
                target,
                if delta > 0.0 {
                    K::WheelForward { x: px, y: py }
                } else {
                    K::WheelBackward { x: px, y: py }
                },
            );
            world.record_gui_input(
                target,
                K::Input(InputEvent {
                    input_type: 3,
                    state: 1,
                    key_code: 0,
                    position: Vec3::new(x, y, delta),
                    delta: Vec3::ZERO,
                }),
            );
        }
        if let Some(script) = cx.script {
            script.dispatch_gui_input();
        }
        let scroll_id = {
            let world = cx.world.borrow();
            loop {
                let Some(node) = world.node(target) else {
                    break None;
                };
                if node.class == ClassId::ScrollingFrame {
                    break Some(target);
                }
                let Some(parent) = node.parent else {
                    break None;
                };
                target = parent;
            }
        };
        let Some(scroll_id) = scroll_id else {
            return sinks_world_input;
        };
        self.refresh_layouts(cx);
        let viewport = self
            .layout_rect_of(scroll_id)
            .map_or([0.0; 2], |rect| [rect[2].max(0.0), rect[3].max(0.0)]);
        let mut world = cx.world.borrow_mut();
        let scrolled = world.instances_mut().edit_gui(scroll_id, |gui| {
            let Some(scrolling) = &mut gui.scrolling else {
                return false;
            };
            if !scrolling.scrolling_enabled {
                return false;
            }
            scrolling.scroll_by([-wheel.pixels[0], -wheel.pixels[1]], viewport);
            true
        });
        scrolled == Some(true) || sinks_world_input
    }
}

fn named_cursor(name: &str) -> Option<winit::window::CursorIcon> {
    use winit::window::CursorIcon;
    Some(match name {
        "Default" | "Arrow" => CursorIcon::Default,
        "Text" | "IBeam" => CursorIcon::Text,
        "Pointer" | "Hand" => CursorIcon::Pointer,
        "Move" => CursorIcon::Move,
        "Grab" => CursorIcon::Grab,
        "Grabbing" => CursorIcon::Grabbing,
        "ColumnResize" | "EwResize" => CursorIcon::EwResize,
        "RowResize" | "NsResize" => CursorIcon::NsResize,
        "NwseResize" => CursorIcon::NwseResize,
        "NeswResize" => CursorIcon::NeswResize,
        "Crosshair" => CursorIcon::Crosshair,
        "NotAllowed" => CursorIcon::NotAllowed,
        "Help" => CursorIcon::Help,
        _ => return None,
    })
}

fn rich_box_of(world: &World, target: u64) -> Option<std::sync::Arc<gui::rich_text::RichText>> {
    let InstanceComponent::GuiObject(gui) = &world.node(target)?.component else {
        return None;
    };
    let text = gui.text.as_ref()?;
    match text_geometry::box_content(text, gui.text_box.as_ref(), true) {
        gui::TextContent::Rich(rich) => Some(rich),
        gui::TextContent::Plain(_) => None,
    }
}

fn text_box_of(world: &World, target: u64, focused: bool) -> Option<(String, TextBoxProperties)> {
    let node = world.node(target)?;
    let InstanceComponent::GuiObject(gui) = &node.component else {
        return None;
    };
    let text = gui.text.as_ref()?;
    let properties = gui.text_box.clone()?;
    let content = text_geometry::box_content(text, Some(&properties), focused);
    Some((content.as_str().to_owned(), properties))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WheelDelta {
    pub lines: f32,
    pub pixels: [f32; 2],
}

impl WheelDelta {
    pub const NOTCH_PIXELS: f32 = 40.0;
    const PIXELS_PER_LINE: f32 = 50.0;

    pub fn lines(x: f32, y: f32) -> Self {
        Self {
            lines: y,
            pixels: [x * Self::NOTCH_PIXELS, y * Self::NOTCH_PIXELS],
        }
    }

    pub fn pixels(x: f32, y: f32) -> Self {
        Self {
            lines: y / Self::PIXELS_PER_LINE,
            pixels: [x, y],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct TextModifiers {
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
}

impl TextModifiers {
    pub(crate) fn of(keys: winit::keyboard::ModifiersState) -> Self {
        Self {
            control: crate::app::keys::command_held(keys),
            shift: keys.shift_key(),
            alt: keys.alt_key(),
        }
    }

    fn word(self) -> bool {
        if cfg!(target_os = "macos") {
            self.alt
        } else {
            self.control
        }
    }

    fn line(self) -> bool {
        cfg!(target_os = "macos") && self.control
    }
}

pub(crate) trait TextClipboard {
    fn read(&self) -> Option<String>;
    fn write(&self, value: &str);
}

#[cfg(desktop)]
pub(crate) struct SystemClipboard {
    inner: RefCell<Option<arboard::Clipboard>>,
    unavailable: Cell<bool>,
}

#[cfg(desktop)]
impl SystemClipboard {
    pub(crate) fn new() -> Self {
        Self {
            inner: RefCell::new(None),
            unavailable: Cell::new(false),
        }
    }

    fn with<T>(&self, act: impl FnOnce(&mut arboard::Clipboard) -> T) -> Option<T> {
        if self.unavailable.get() {
            return None;
        }
        let mut slot = self.inner.borrow_mut();
        if slot.is_none() {
            match arboard::Clipboard::new() {
                Ok(clipboard) => *slot = Some(clipboard),
                Err(_) => {
                    self.unavailable.set(true);
                    return None;
                }
            }
        }
        slot.as_mut().map(act)
    }
}

#[cfg(desktop)]
impl TextClipboard for SystemClipboard {
    fn read(&self) -> Option<String> {
        self.with(|clipboard| clipboard.get_text().ok()).flatten()
    }

    fn write(&self, value: &str) {
        let value = value.to_owned();
        self.with(move |clipboard| {
            let _ = clipboard.set_text(value);
        });
    }
}

#[cfg(target_os = "android")]
pub(crate) struct SystemClipboard {
    text: RefCell<Option<String>>,
}

#[cfg(target_os = "android")]
impl SystemClipboard {
    pub(crate) fn new() -> Self {
        Self {
            text: RefCell::new(None),
        }
    }
}

#[cfg(target_os = "android")]
impl TextClipboard for SystemClipboard {
    fn read(&self) -> Option<String> {
        self.text.borrow().clone()
    }

    fn write(&self, value: &str) {
        *self.text.borrow_mut() = Some(value.to_owned());
    }
}

#[cfg(target_family = "wasm")]
pub(crate) use crate::web::clipboard::SystemClipboard;

#[cfg(test)]
mod tests;
