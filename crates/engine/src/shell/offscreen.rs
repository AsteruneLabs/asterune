use std::cell::RefCell;
use std::rc::Rc;

use anyhow::Result;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::{HostBridge, Payload, ScriptHost, World};

use super::{
    DocumentView, Hole, ShellBridge, ShellConfig, ShellWindowService, VIEWPORT_FRAME,
    install_interface_tree,
};
use crate::render::gui_input::{collect_gui_layout_layers, collect_gui_layouts};
use crate::render::{Gfx, UiGfx};

const ZERO_INSET: (f32, f32, f32, f32) = (0.0, 0.0, 0.0, 0.0);
const PROBE_STEP: f32 = 1.0 / 60.0;

#[derive(Clone, Debug)]
pub struct FocusStopView {
    pub id: u64,
    pub name: String,
    pub tab: bool,
    pub group: Option<u64>,
    pub region: Option<u64>,
    pub trap: Option<u64>,
}

pub struct ShellProbe {
    pub logs: Vec<String>,
    pub elements: Vec<(String, [f32; 4])>,
    pub rgba: Option<Vec<u8>>,
    pub occupied: bool,
    world: asterune_game_core::WorldRef,
    script: ScriptHost,
    document: Rc<RefCell<DocumentView>>,
    window: Rc<ShellWindowService>,
    bridge: Rc<dyn HostBridge>,
    gfx: Option<Gfx>,
    material_generation: u64,
    particles: Option<crate::render::ParticleBatcher>,
    viewport: (u32, u32),
    pointer: (f32, f32),
    focused: Option<u64>,
    router: crate::gui_host::GuiRouter,
    clipboard: ProbeClipboard,
    lighting: super::lighting::LightingBaker,
    hole_cache: Option<((u64, u64, (u32, u32)), Option<Hole>)>,
    window_gfx: Option<UiGfx>,
    drawn_layouts: u64,
}

/// What one frame of an interface-only window cost, in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowFrame {
    pub script: f32,
    pub layout: f32,
    pub build: f32,
    pub paint: f32,
    /// From the submission until the graphics device had nothing left to do.
    pub gpu: f32,
    pub drew: bool,
}

impl WindowFrame {
    pub fn cpu(&self) -> f32 {
        self.script + self.layout + self.build + self.paint
    }
}

#[derive(Default)]
struct ProbeClipboard(RefCell<Option<String>>);

impl crate::gui_host::TextClipboard for ProbeClipboard {
    fn read(&self) -> Option<String> {
        self.0.borrow().clone()
    }

    fn write(&self, value: &str) {
        *self.0.borrow_mut() = Some(value.to_owned());
    }
}

macro_rules! probe_frame {
    ($world:expr, $script:expr, $viewport:expr, $clipboard:expr) => {
        crate::gui_host::GuiFrame {
            world: $world,
            script: Some($script),
            viewport: $viewport,
            inset: ZERO_INSET,
            window: None,
            cursor_locked: false,
            clipboard: Some($clipboard),
        }
    };
}

impl ShellProbe {
    pub fn resize(&mut self, width: u32, height: u32, frames: usize) {
        if width == 0 || height == 0 {
            return;
        }
        self.viewport = (width, height);
        self.script.set_gui_viewport(self.viewport);
        if let Some(gfx) = &mut self.gfx {
            gfx.resize(width, height);
        }
        self.rgba = None;
        self.step(frames);
    }

    pub fn instance_id(&self, name: &str) -> Option<u64> {
        self.named(name)
    }

    pub fn counter(&self, name: &str) -> f64 {
        let world = self.world.borrow();
        let instances = world.instances();
        world
            .data_model
            .get_service(asterune_game_core::instance::ClassId::EngineUI)
            .and_then(|engine_ui| instances.find_first_child(engine_ui, "AstGui", false))
            .and_then(|screen| match instances.attribute(screen, name) {
                Some(asterune_game_core::reflection::Variant::Float(value)) => Some(*value),
                Some(asterune_game_core::reflection::Variant::Int(value)) => Some(*value as f64),
                _ => None,
            })
            .unwrap_or(0.0)
    }

    pub fn rect(&self, name: &str) -> Option<[f32; 4]> {
        self.elements
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, rect)| *rect)
    }

    pub fn scene_items(&self, name: &str) -> Option<usize> {
        let id = self.named(name)?;
        let world = self.world.borrow();
        Some(asterune_game_core::gui::scene_parts(world.instances(), id).len())
    }

    pub fn holds(&self, name: &str) -> bool {
        self.elements.iter().any(|(candidate, _)| candidate == name)
    }

    pub fn names_with_prefix(&self, prefix: &str) -> Vec<String> {
        self.elements
            .iter()
            .filter(|(candidate, _)| candidate.starts_with(prefix))
            .map(|(candidate, _)| candidate.clone())
            .collect()
    }

    pub fn opacity(&self, name: &str) -> Option<f32> {
        let world = self.world.borrow();
        let arena = world.instances();
        let mut opacity = 1.0;
        let mut cursor = Some(self.named(name)?);
        while let Some(node) = cursor.and_then(|id| arena.get(id)) {
            if let asterune_game_core::instance::InstanceComponent::GuiObject(gui) = &node.component
            {
                opacity *= gui.opacity;
            }
            cursor = node.parent;
        }
        Some(opacity)
    }

    pub fn shown(&self, name: &str) -> bool {
        let Some(id) = self.named(name) else {
            return false;
        };
        let world = self.world.borrow();
        let arena = world.instances();
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let Some(node) = arena.get(current) else {
                return false;
            };
            match &node.component {
                asterune_game_core::instance::InstanceComponent::GuiObject(gui) if !gui.visible => {
                    return false;
                }
                asterune_game_core::instance::InstanceComponent::GuiLayer(layer)
                    if !layer.enabled =>
                {
                    return false;
                }
                _ => {}
            }
            cursor = node.parent;
        }
        true
    }

    pub fn canvas_position(&self, name: &str) -> Option<[f32; 2]> {
        let id = self.named(name)?;
        let world = self.world.borrow();
        let node = world.node(id)?;
        match &node.component {
            asterune_game_core::instance::InstanceComponent::GuiObject(gui) => {
                gui.scrolling.as_ref().map(|scroll| scroll.canvas_position)
            }
            _ => None,
        }
    }

    pub fn draws_over(&self, over: &str, under: &str) -> bool {
        let index = |name: &str| {
            self.elements
                .iter()
                .position(|(candidate, _)| candidate == name)
        };
        match (index(over), index(under)) {
            (Some(above), Some(below)) => above > below,
            _ => false,
        }
    }

    pub fn pick(&self, x: f32, y: f32) -> Option<u64> {
        self.document.borrow().pick((x, y))
    }

    pub fn point_at(&mut self, x: f32, y: f32, frames: usize) {
        self.document.borrow_mut().note_pointer((x, y));
        self.step(frames);
    }

    pub fn grid_drawn(&self) -> bool {
        self.document.borrow().scene().floor_grid().is_some()
    }

    pub fn gizmo_shown(&self) -> bool {
        self.document.borrow().scene().gizmo().is_some()
    }

    pub fn gizmo_hovered(&self) -> Option<&'static str> {
        self.document.borrow().gizmo_hovered()
    }

    pub fn hovered(&self) -> Option<u64> {
        self.document.borrow().hovered_id()
    }

    pub fn asked_for_focus(&self, name: &str) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        if self.router.focused_text_box() == Some(target) {
            return true;
        }
        let world = self.world.borrow();
        world
            .node(target)
            .and_then(|node| match &node.component {
                asterune_game_core::instance::InstanceComponent::GuiObject(gui) => {
                    gui.text_box.as_ref()
                }
                _ => None,
            })
            .is_some_and(|text_box| text_box.focus_request > 0)
    }

    pub fn viewport(
        &mut self,
        method: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let rest = method.strip_prefix("viewport.").unwrap_or(method);
        self.document.borrow_mut().invoke(rest, &payload)
    }

    pub fn request_close(&mut self, frames: usize) -> bool {
        let handled = self
            .bridge
            .invoke("shell.closeRequested", &serde_json::Value::Null)
            .ok()
            .and_then(|answer| answer.boolean("handled"))
            == Some(true);
        if handled {
            self.window
                .ask_close(asterune_platform::time::Instant::now());
        }
        self.step(frames);
        handled
    }

    pub fn window_closed(&self) -> bool {
        self.window.close_requested()
    }

    pub fn window_requests(&self) -> Vec<String> {
        self.window.unanswered()
    }

    pub fn window_title(&self) -> String {
        self.window.title()
    }

    pub fn reveal_asked(&self) -> bool {
        self.window.reveal_asked()
    }

    pub fn close_pending(&self) -> bool {
        self.window.close_pending()
    }

    pub fn overlay_counts(&self) -> (usize, usize) {
        self.document.borrow().overlay_counts()
    }

    pub fn press(&mut self, name: &str, frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        self.script.fire_gui_signal(target, "Activated");
        self.step(frames);
        true
    }

    pub fn drag(&mut self, name: &str, from: (f32, f32), to: (f32, f32), frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        let at = |(x, y): (f32, f32)| (x.round() as i32, y.round() as i32);
        let (x, y) = at(from);
        self.script.fire_gui_pointer_signal(target, "Pressed", x, y);
        self.step(frames);
        let (x, y) = at(to);
        self.script
            .fire_gui_pointer_signal(target, "PointerMoved", x, y);
        self.step(frames);
        self.script
            .fire_gui_pointer_signal(target, "Released", x, y);
        self.step(frames);
        true
    }

    pub fn hold(&mut self, name: &str, from: (f32, f32), to: (f32, f32), frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        let at = |(x, y): (f32, f32)| (x.round() as i32, y.round() as i32);
        let (x, y) = at(from);
        self.script.fire_gui_pointer_signal(target, "Pressed", x, y);
        self.step(frames);
        let (x, y) = at(to);
        self.script
            .fire_gui_pointer_signal(target, "PointerMoved", x, y);
        self.pointer = to;
        self.step(frames);
        true
    }

    pub fn hover(&mut self, name: &str, at: (f32, f32), frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        let (x, y) = (at.0.round() as i32, at.1.round() as i32);
        self.script
            .fire_gui_pointer_signal(target, "PointerEntered", x, y);
        self.pointer = at;
        self.step(frames);
        true
    }

    pub fn wheel(&mut self, name: &str, notches: f32, frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        let (x, y) = self.pointer;
        let signal = if notches > 0.0 {
            "MouseWheelForward"
        } else {
            "MouseWheelBackward"
        };
        for _ in 0..(notches.abs().round() as usize).max(1) {
            self.script
                .fire_gui_pointer_signal(target, signal, x.round() as i32, y.round() as i32);
        }
        self.step(frames);
        true
    }

    pub fn unhover(&mut self, name: &str, frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        let (x, y) = self.pointer;
        self.script.fire_gui_pointer_signal(
            target,
            "PointerExited",
            x.round() as i32,
            y.round() as i32,
        );
        self.step(frames);
        true
    }

    pub fn mouse_move(&mut self, at: (f32, f32), frames: usize) {
        self.document.borrow_mut().note_pointer(at);
        self.route(crate::render::gui_input::GuiPointerEvent::Moved(at));
        self.pointer = at;
        self.step(frames);
    }

    pub fn mouse_down(&mut self, at: (f32, f32), frames: usize) {
        self.document.borrow_mut().note_pointer(at);
        self.route(crate::render::gui_input::GuiPointerEvent::Moved(at));
        self.pointer = at;
        let on_hole = self.document.borrow().is_hole(self.router.active_hovered());
        self.route(crate::render::gui_input::GuiPointerEvent::Button1Pressed);
        if on_hole && self.document.borrow().press_picks(at) {
            self.report_pick(at);
        }
        self.step(frames);
    }

    pub fn mouse_up(&mut self, frames: usize) {
        self.route(crate::render::gui_input::GuiPointerEvent::Button1Released);
        self.step(frames);
    }

    pub fn scroll_at(&mut self, at: (f32, f32), lines: f32, frames: usize) {
        self.route(crate::render::gui_input::GuiPointerEvent::Moved(at));
        self.pointer = at;
        let Self {
            router,
            world,
            script,
            viewport,
            clipboard,
            ..
        } = self;
        router.process_scroll(
            &probe_frame!(world, script, *viewport, clipboard),
            crate::gui_host::WheelDelta::lines(0.0, lines),
        );
        self.step(frames);
    }

    pub fn type_key(&mut self, name: &str, ctrl: bool, shift: bool, frames: usize) -> bool {
        use winit::keyboard::KeyCode;
        let code = match name {
            "Escape" => KeyCode::Escape,
            "Enter" => KeyCode::Enter,
            "Backspace" => KeyCode::Backspace,
            "Delete" => KeyCode::Delete,
            "ArrowLeft" => KeyCode::ArrowLeft,
            "ArrowRight" => KeyCode::ArrowRight,
            "ArrowUp" => KeyCode::ArrowUp,
            "ArrowDown" => KeyCode::ArrowDown,
            "Home" => KeyCode::Home,
            "End" => KeyCode::End,
            "KeyA" => KeyCode::KeyA,
            "KeyC" => KeyCode::KeyC,
            "KeyK" => KeyCode::KeyK,
            "KeyS" => KeyCode::KeyS,
            "KeyV" => KeyCode::KeyV,
            "KeyX" => KeyCode::KeyX,
            other => panic!("the probe does not know the key {other}"),
        };
        let modifiers = crate::gui_host::TextModifiers {
            control: ctrl,
            shift,
            alt: false,
        };
        let mut consumed = false;
        for pressed in [true, false] {
            let taken = self.route_key(Some(code), None, pressed, modifiers);
            consumed |= pressed && taken;
            let payload = serde_json::json!({
                "key": name,
                "pressed": pressed,
                "ctrl": ctrl,
                "shift": shift,
                "alt": false,
                "consumed": taken,
            });
            if let Err(error) = self.bridge.invoke("shell.key", &payload) {
                tracing::warn!("Host rejected key: {error}");
            }
        }
        self.step(frames);
        consumed
    }

    fn route_key(
        &mut self,
        code: Option<winit::keyboard::KeyCode>,
        text: Option<&str>,
        pressed: bool,
        modifiers: crate::gui_host::TextModifiers,
    ) -> bool {
        let Some(code) = code else {
            return false;
        };
        let Self {
            router,
            world,
            script,
            viewport,
            clipboard,
            ..
        } = self;
        router.set_modifiers(modifiers);
        let frame = probe_frame!(world, script, *viewport, clipboard);
        router.process_keyboard(
            &frame,
            winit::keyboard::PhysicalKey::Code(code),
            text,
            pressed,
            modifiers,
            &mut |_| false,
        )
    }

    pub fn press_key(
        &mut self,
        name: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        text: Option<&str>,
        frames: usize,
    ) {
        let code = key_code(name);
        let modifiers = crate::gui_host::TextModifiers {
            control: ctrl,
            shift,
            alt: false,
        };
        for pressed in [true, false] {
            let consumed = self.route_key(code, text.filter(|_| pressed), pressed, modifiers);
            let payload = serde_json::json!({
                "key": name,
                "pressed": pressed,
                "ctrl": ctrl,
                "shift": shift,
                "alt": alt,
                "consumed": consumed,
                "text": if pressed { text } else { None },
            });
            if let Err(error) = self.bridge.invoke("shell.key", &payload) {
                tracing::warn!("Host rejected key: {error}");
            }
        }
        self.step(frames);
    }

    pub fn type_text(&mut self, text: &str, frames: usize) {
        for character in text.chars() {
            let name = match character {
                'a'..='z' => format!("Key{}", character.to_ascii_uppercase()),
                'A'..='Z' => format!("Key{character}"),
                '0'..='9' => format!("Digit{character}"),
                ' ' => "Space".to_owned(),
                '\n' => "Enter".to_owned(),
                '\t' => "Tab".to_owned(),
                _ => "Unidentified".to_owned(),
            };
            let shift = character.is_ascii_uppercase();
            let typed = match character {
                '\n' | '\t' => None,
                other => Some(other.to_string()),
            };
            self.press_key(&name, false, shift, false, typed.as_deref(), 0);
        }
        self.step(frames);
    }

    pub fn clipboard(&self) -> Option<String> {
        self.clipboard.0.borrow().clone()
    }

    pub fn keyboard_focus(&self) -> Option<String> {
        let world = self.world.borrow();
        let id = world.gui_focus()?;
        world.node(id).map(|node| node.name.clone())
    }

    #[cfg(desktop)]
    pub fn reader_set_value(&mut self, name: &str, value: f64, frames: usize) -> bool {
        self.reader(
            name,
            |id| crate::screen_reader::ReaderAction::SetNumber(id, value),
            frames,
        )
    }

    #[cfg(desktop)]
    pub fn reader_set_text(&mut self, name: &str, text: &str, frames: usize) -> bool {
        let text = text.to_owned();
        self.reader(
            name,
            move |id| crate::screen_reader::ReaderAction::SetText(id, text),
            frames,
        )
    }

    pub fn set_screen_reader(&mut self, listening: bool, frames: usize) {
        self.world.borrow_mut().set_screen_reader(listening);
        self.step(frames);
    }

    #[cfg(desktop)]
    pub fn reader_place_caret(&mut self, name: &str, at: usize, frames: usize) -> bool {
        let Some(text) = self
            .accessibility()
            .named(name)
            .and_then(|node| node.text.clone())
        else {
            return false;
        };
        let runs = crate::screen_reader::Runs::of(&text);
        let place = runs.position(at);
        self.reader(
            name,
            |id| crate::screen_reader::ReaderAction::Select(id, [place, place]),
            frames,
        )
    }

    #[cfg(desktop)]
    fn reader(
        &mut self,
        name: &str,
        action: impl FnOnce(u64) -> crate::screen_reader::ReaderAction,
        frames: usize,
    ) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        {
            let Self {
                router,
                world,
                script,
                viewport,
                clipboard,
                ..
            } = self;
            router.reader_action(
                &probe_frame!(world, script, *viewport, clipboard),
                action(target),
            );
        }
        self.step(frames);
        true
    }

    pub fn focused_id(&self) -> Option<u64> {
        self.world.borrow().gui_focus()
    }

    pub fn focus_stops(&self) -> Vec<FocusStopView> {
        use asterune_game_core::gui::focus::{ArrowKeys, FocusScope};
        let Self {
            router,
            world,
            script,
            viewport,
            clipboard,
            ..
        } = self;
        let map = router.focus_map(&probe_frame!(world, script, *viewport, clipboard));
        let world = world.borrow();
        let innermost =
            |stop: &asterune_game_core::gui::focus::FocusStop,
             own: bool,
             wanted: &dyn Fn(&asterune_game_core::gui::focus::ScopeInfo) -> bool| {
                stop.scopes
                    .iter()
                    .map(|&index| map.scope_at(index))
                    .find(|scope| (own || scope.id != stop.id) && wanted(scope))
                    .map(|scope| scope.id)
            };
        map.stops()
            .iter()
            .map(|stop| FocusStopView {
                id: stop.id,
                name: world
                    .node(stop.id)
                    .map(|node| node.name.clone())
                    .unwrap_or_default(),
                tab: stop.order >= 0,
                group: innermost(stop, false, &|scope| {
                    scope.kind == FocusScope::Group && scope.arrow_keys != ArrowKeys::None
                }),
                region: innermost(stop, true, &|scope| scope.kind == FocusScope::Region),
                trap: innermost(stop, true, &|scope| scope.kind == FocusScope::Trap),
            })
            .collect()
    }

    pub fn accessibility(&self) -> asterune_game_core::gui::access::AccessTree {
        let Self {
            router,
            world,
            script,
            viewport,
            clipboard,
            ..
        } = self;
        router.access_tree(&probe_frame!(world, script, *viewport, clipboard))
    }

    pub fn accessibility_json(&self) -> serde_json::Value {
        self.accessibility().to_json()
    }

    pub fn announced(&self) -> Vec<String> {
        self.world
            .borrow()
            .announcements()
            .map(|said| said.text.clone())
            .collect()
    }

    pub fn ring_on(&self) -> Option<String> {
        let world = self.world.borrow();
        let ring = crate::render::GuiFocusRing::of(&world)?;
        let id = match world.node(ring.target).map(|node| &node.component) {
            Some(asterune_game_core::instance::InstanceComponent::GuiObject(gui)) => {
                gui.focus.active_descendant.unwrap_or(ring.target)
            }
            _ => ring.target,
        };
        world.node(id).map(|node| node.name.clone())
    }

    pub fn focused_box(&self) -> Option<String> {
        let id = self.router.focused_text_box()?;
        let world = self.world.borrow();
        world.node(id).map(|node| node.name.clone())
    }

    fn route(&mut self, event: crate::render::gui_input::GuiPointerEvent) {
        let Self {
            router,
            world,
            script,
            viewport,
            clipboard,
            ..
        } = self;
        router.process_pointer(&probe_frame!(world, script, *viewport, clipboard), event);
    }

    pub fn focus(&mut self, name: Option<&str>) -> bool {
        self.focused = name.and_then(|name| self.named(name));
        name.is_none() || self.focused.is_some()
    }

    pub fn release(&mut self, name: &str, frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        let (x, y) = self.pointer;
        self.script
            .fire_gui_pointer_signal(target, "Released", x.round() as i32, y.round() as i32);
        self.step(frames);
        true
    }

    pub fn key(&mut self, name: &str, ctrl: bool, shift: bool, frames: usize) {
        for pressed in [true, false] {
            let payload = serde_json::json!({
                "key": name,
                "pressed": pressed,
                "ctrl": ctrl,
                "shift": shift,
                "alt": false,
            });
            if let Err(error) = self.bridge.invoke("shell.key", &payload) {
                tracing::warn!("Host rejected key: {error}");
            }
        }
        self.step(frames);
    }

    pub fn set_text(&mut self, name: &str, text: &str, frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        {
            let mut world = self.world.borrow_mut();
            let changed = world
                .instances_mut()
                .edit_gui(target, |gui| {
                    let properties = gui.text.as_mut()?;
                    properties.text = text.to_owned();
                    if let Some(text_box) = &mut gui.text_box {
                        text_box.cursor_position = text.len();
                        text_box.selection_start = None;
                    }
                    Some(())
                })
                .flatten();
            if changed.is_none() {
                return false;
            }
        }
        self.step(frames);
        true
    }

    pub fn submit(&mut self, name: &str, text: &str, frames: usize) -> bool {
        if !self.set_text(name, text, 1) {
            return false;
        }
        let Some(target) = self.named(name) else {
            return false;
        };
        self.script.fire_gui_focus_lost(target, true);
        self.step(frames);
        true
    }

    pub fn right_click(&mut self, name: &str, frames: usize) -> bool {
        self.button_click(name, 1, frames)
    }

    pub fn middle_click(&mut self, name: &str, frames: usize) -> bool {
        self.button_click(name, 2, frames)
    }

    fn button_click(&mut self, name: &str, input_type: u32, frames: usize) -> bool {
        let Some(target) = self.named(name) else {
            return false;
        };
        let position = self.rect(name).map_or((0.0, 0.0), |rect| {
            (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
        });
        self.script.fire_gui_input_signal(
            target,
            "InputBegan",
            asterune_game_core::InputEvent {
                input_type,
                state: 0,
                key_code: 0,
                position: glam::Vec3::new(position.0, position.1, 0.0),
                delta: glam::Vec3::ZERO,
            },
        );
        self.step(frames);
        true
    }

    pub fn click_scene(&mut self, x: f32, y: f32, frames: usize) {
        self.report_pick((x, y));
        self.step(frames);
    }

    fn report_pick(&mut self, (x, y): (f32, f32)) {
        let (picked, target, entity) = {
            let mut document = self.document.borrow_mut();
            let entity = document.pick_entity((x, y));
            document.mark_entity(entity.as_ref());
            if entity.is_some() {
                (None, None, entity)
            } else {
                (document.pick((x, y)), document.pick_target((x, y)), None)
            }
        };
        let payload = serde_json::json!({
            "x": x,
            "y": y,
            "id": picked,
            "target": target,
            "entity": entity,
            "alt": false,
            "ctrl": false,
            "shift": false,
        });
        if let Err(error) = self.bridge.invoke("viewport.pick", &payload) {
            self.logs.push(format!("viewport.pick refused: {error}"));
        }
    }

    pub fn right_click_scene(&mut self, x: f32, y: f32, frames: usize) {
        let picked = self.document.borrow().pick((x, y));
        let payload = serde_json::json!({ "x": x, "y": y, "id": picked });
        if let Err(error) = self.bridge.invoke("viewport.context", &payload) {
            self.logs.push(format!("viewport.context refused: {error}"));
        }
        self.step(frames);
    }

    pub fn text_under(&self, name: &str) -> Vec<String> {
        let Some(root) = self.named(name) else {
            return Vec::new();
        };
        let world = self.world.borrow();
        let arena = world.instances();
        let mut texts = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if let Some(node) = arena.get(id) {
                if let asterune_game_core::instance::InstanceComponent::GuiObject(gui) =
                    &node.component
                    && let Some(text) = &gui.text
                    && !text.text.is_empty()
                {
                    texts.push(text.text.clone());
                }
                stack.extend(arena.children(id));
            }
        }
        texts
    }

    pub fn content(&self, name: &str) -> Option<String> {
        let id = self.named(name)?;
        let world = self.world.borrow();
        let node = world.node(id)?;
        let asterune_game_core::instance::InstanceComponent::GuiObject(gui) = &node.component
        else {
            return None;
        };
        gui.text
            .as_ref()
            .map(|text| text.content().as_str().to_owned())
    }

    pub fn select(&mut self, name: &str, from: usize, to: usize, frames: usize) -> bool {
        let Some(id) = self.named(name) else {
            return false;
        };
        {
            let mut world = self.world.borrow_mut();
            let edited = world.instances_mut().edit_gui(id, |gui| {
                let (Some(text), Some(properties)) = (gui.text.as_ref(), gui.text_box.as_mut())
                else {
                    return false;
                };
                let source = if text.caret_in_content(properties) {
                    text.content().as_str().to_owned()
                } else {
                    text.text.clone()
                };
                let byte = |index: usize| {
                    source
                        .char_indices()
                        .nth(index)
                        .map_or(source.len(), |(at, _)| at)
                };
                properties.selection_start = Some(byte(from));
                properties.cursor_position = byte(to);
                true
            });
            if edited != Some(true) {
                return false;
            }
        }
        self.step(frames);
        true
    }

    pub fn exists(&self, name: &str) -> bool {
        self.named(name).is_some()
    }

    pub fn press_within(&mut self, scope: &str, name: &str, frames: usize) -> bool {
        let Some(target) = self.named_within(scope, name) else {
            return false;
        };
        self.script.fire_gui_signal(target, "Activated");
        self.step(frames);
        true
    }

    fn named_within(&self, scope: &str, name: &str) -> Option<u64> {
        let root = self.named(scope)?;
        let world = self.world.borrow();
        let arena = world.instances();
        let mut queue = std::collections::VecDeque::from(arena.children(root));
        while let Some(id) = queue.pop_front() {
            let node = arena.get(id)?;
            if node.name == name {
                return Some(id);
            }
            queue.extend(arena.children(id));
        }
        None
    }

    fn named(&self, name: &str) -> Option<u64> {
        let world = self.world.borrow();
        let matches = || world.instances().iter().filter(|node| node.name == name);
        matches()
            .find(|node| {
                matches!(
                    node.component,
                    asterune_game_core::instance::InstanceComponent::GuiObject(_)
                )
            })
            .or_else(|| matches().next())
            .map(|node| node.id)
    }

    pub fn step_until(&mut self, seconds: f32, mut done: impl FnMut(&Self) -> bool) -> bool {
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs_f32(seconds);
        loop {
            if done(self) {
                return true;
            }
            if asterune_platform::time::Instant::now() >= deadline {
                return false;
            }
            self.step(1);
        }
    }

    pub fn step(&mut self, frames: usize) {
        for _ in 0..frames {
            if let Some(gfx) = &self.gfx {
                gfx.begin_model_updates();
            }
            self.document.borrow_mut().advance(1.0 / 60.0);
            self.script.step(1.0 / 60.0);
            self.script.compile_deferred_native(super::NATIVE_BUDGET);
            {
                let Self {
                    router,
                    world,
                    script,
                    viewport,
                    clipboard,
                    ..
                } = self;
                let frame = probe_frame!(world, script, *viewport, clipboard);
                router.flush_pending_pointer(&frame);
                router.service_focus_requests(&frame);
            }
            let hole = self.hole();
            self.document.borrow_mut().set_hole(hole);
            let generation = self.bridge.material_generation();
            if generation != self.material_generation {
                self.material_generation = generation;
                let library = match &mut self.gfx {
                    Some(gfx) => {
                        gfx.reload_materials();
                        gfx.material_library()
                    }
                    None => crate::render::material_library(),
                };
                self.script
                    .world_ref()
                    .borrow_mut()
                    .set_material_library(library);
            }
            if let Some(gfx) = &self.gfx
                && let Some(scene) = self.bridge.document_scene()
                && let Err(error) = self.document.borrow_mut().load(gfx, scene)
            {
                tracing::error!("Probe cannot read the document: {error:#}");
            }
            if let Some(gfx) = &self.gfx {
                self.document
                    .borrow_mut()
                    .update_transforms(gfx, self.bridge.document_transforms());
            }
            if let Some(terrain) = self.bridge.document_terrain() {
                self.document.borrow_mut().apply_terrain(terrain);
            }
            if let Some(gfx) = &mut self.gfx {
                let covered = self.bridge.play_view().is_some();
                let mut document = self.document.borrow_mut();
                document.set_covered(gfx, covered);
                document.sync_terrain(gfx, 1.0 / 60.0);
            }
            if let Some(ghosts) = self.bridge.document_ghosts() {
                self.document.borrow_mut().set_ghosts(ghosts);
            }
            if let Some(paths) = self.bridge.document_paths() {
                self.document.borrow_mut().set_paths(paths);
            }
            let _ = self
                .document
                .borrow_mut()
                .set_selected(self.bridge.document_selection());
            {
                let hovered = self.router.active_hovered();
                let mut document = self.document.borrow_mut();
                let on_hole = hovered.is_none() || document.is_hole(hovered);
                document.refresh_hover(on_hole);
                document.take_gizmo_dirty();
            }
        }
        self.logs
            .extend(self.script.drain_logs().into_iter().map(|log| log.message));
        self.elements = self.layouts();
        self.occupied = self.document.borrow().has_document();
    }

    pub fn hold_gui_clock(&self, seconds: Option<f32>) {
        crate::render::set_gui_clock(seconds);
    }

    pub fn capture(&mut self) {
        self.rgba = self.render().ok().flatten();
        if let Some(gfx) = &mut self.gfx
            && gfx.gui_animating()
        {
            gfx.finish_gui_effects();
            self.rgba = self.render().ok().flatten();
        }
    }

    pub fn accumulate(&self) {
        if let Some(gfx) = &self.gfx {
            gfx.set_temporal_accumulation(true);
        }
    }

    pub fn gpu_passes(&self) -> Vec<(&'static str, f32)> {
        self.gfx
            .as_ref()
            .and_then(Gfx::gpu_pass_timings)
            .map(|timings| timings.costliest())
            .unwrap_or_default()
    }

    pub fn submit_frame(&mut self) -> Result<()> {
        let gfx = self
            .gfx
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("probe has no GPU"))?;
        gfx.set_offscreen_readback(false);
        let result = self.render().map(|_| ());
        self.gfx.as_ref().unwrap().set_offscreen_readback(true);
        result
    }

    /// Draws the frames of [`Self::window_frame`] the way a window that shows only
    /// the interface does, to a texture of the viewport's size.
    pub fn open_window(&mut self) -> Result<()> {
        self.window_gfx = Some(UiGfx::new_offscreen(self.viewport)?);
        Ok(())
    }

    pub fn move_pointer(&mut self, at: (f32, f32)) {
        self.router.note_pointer_moved(at);
        self.pointer = at;
        if let Some(gfx) = &mut self.window_gfx {
            gfx.set_gui_pointer(Some([at.0, at.1]));
        }
    }

    pub fn activate(&mut self, name: &str) -> bool {
        let target = self.named(name);
        if let Some(target) = target {
            self.script.fire_gui_signal(target, "Activated");
        }
        target.is_some()
    }

    /// One frame as `ShellState::frame` runs it for a window without a world.
    pub fn window_frame(&mut self, dt: f32) -> Result<WindowFrame> {
        use asterune_platform::time::Instant;
        let mut cost = WindowFrame::default();
        let mut last = Instant::now();
        let mut lap = || {
            let now = Instant::now();
            let ms = now.duration_since(last).as_secs_f32() * 1000.0;
            last = now;
            ms
        };
        self.script.step(dt);
        self.script.compile_deferred_native(super::NATIVE_BUDGET);
        cost.script = lap();
        {
            let frame = probe_frame!(&self.world, &self.script, self.viewport, &self.clipboard);
            self.router.flush_pending_pointer(&frame);
            self.router.service_focus_requests(&frame);
            self.router.refresh_layouts(&frame);
        }
        cost.layout = lap();
        let Some(gfx) = &mut self.window_gfx else {
            return Ok(cost);
        };
        let layouts = self.router.layout_generation();
        if layouts == self.drawn_layouts && !gfx.gui_animating() {
            return Ok(cost);
        }
        self.drawn_layouts = layouts;
        let data = {
            let world = self.world.borrow();
            super::interface_picture(&world, &self.router, self.viewport, true)
        };
        cost.build = lap();
        cost.drew = gfx.render_gui(&data, self.window.background(), false)?;
        cost.paint = lap();
        gfx.wait_for_gpu(asterune_platform::time::Duration::from_secs(5));
        cost.gpu = lap();
        Ok(cost)
    }

    fn hole(&mut self) -> Option<Hole> {
        let world = self.world.borrow();
        let arena = world.instances();
        let key = (
            arena.global_mutation_revision(),
            arena.topology_revision(),
            self.viewport,
        );
        if let Some((cached_key, cached_hole)) = self.hole_cache
            && cached_key == key
        {
            return cached_hole;
        }
        let found = collect_gui_layout_layers(arena, self.viewport, ZERO_INSET)
            .iter()
            .flat_map(|layer| layer.iter())
            .find_map(|layout| {
                let node = world.node(layout.instance_id)?;
                (node.name == VIEWPORT_FRAME).then_some(Hole {
                    id: layout.instance_id,
                    rect: [layout.x, layout.y, layout.w, layout.h],
                })
            });
        self.hole_cache = Some((key, found));
        found
    }

    fn layouts(&self) -> Vec<(String, [f32; 4])> {
        let world = self.world.borrow();
        collect_gui_layout_layers(world.instances(), self.viewport, ZERO_INSET)
            .iter()
            .flat_map(|layer| layer.iter())
            .filter_map(|layout| {
                let node = world.node(layout.instance_id)?;
                Some((node.name.clone(), [layout.x, layout.y, layout.w, layout.h]))
            })
            .collect()
    }

    fn render(&mut self) -> Result<Option<Vec<u8>>> {
        use crate::render::{GuiInteraction, GuiRenderData};

        let Some(gfx) = &mut self.gfx else {
            return Ok(None);
        };
        let world = self.world.borrow();
        let data = GuiRenderData::from_screen_layouts_with_world_layers(
            world.instances(),
            &[&collect_gui_layouts(
                world.instances(),
                self.viewport,
                ZERO_INSET,
            )],
            self.viewport,
            GuiInteraction {
                focused: self.focused.or(self.router.focused_text_box()),
                caret_visible: self.focused.or(self.router.focused_text_box()).is_some(),
                hovered: self.router.active_hovered(),
                pressed: self.router.pressed(),
                focus_ring: crate::render::GuiFocusRing::of(&world),
                ..GuiInteraction::default()
            },
            glam::Mat4::IDENTITY,
            &crate::render::WorldLayerCamera::unobstructed(glam::Vec3::ZERO),
        );
        let frame = super::render_document(
            gfx,
            &self.document.borrow(),
            self.particles.as_mut().unwrap(),
            PROBE_STEP,
            &data,
            self.window.background(),
            self.bridge.play_view().is_some(),
        );
        self.lighting
            .step(gfx, &self.document.borrow(), self.bridge.as_ref());
        frame.map(|(pixels, _)| pixels)
    }
}

pub fn probe(
    config: &ShellConfig,
    bridge: Rc<dyn HostBridge>,
    viewport: (u32, u32),
    frames: usize,
    capture: bool,
) -> Result<ShellProbe> {
    let world = asterune_game_core::WorldRef::new(World::new_with_context(RuntimeContext::Studio));
    install_interface_tree(&mut world.borrow_mut(), config)?;

    let gfx = if capture {
        Gfx::new_offscreen(viewport.0, viewport.1).ok()
    } else {
        None
    };

    let document = Rc::new(RefCell::new(DocumentView::new()));
    let window = Rc::new(ShellWindowService::new(None));
    let script = ScriptHost::new_client(world.clone(), &config.title)?;
    script.allow_local_scripts();
    script.set_gui_viewport(viewport);
    script.set_host_bridge(Rc::new(ShellBridge::offscreen(
        Rc::clone(&window),
        Rc::clone(&document),
        Rc::clone(&bridge),
    )))?;
    script
        .world_ref()
        .borrow_mut()
        .set_material_library(crate::render::material_library());
    super::prepare_interface_scripts(&script);

    let particles = gfx.as_ref().map(crate::app::particle_batcher);

    let mut probe = ShellProbe {
        logs: Vec::new(),
        elements: Vec::new(),
        rgba: None,
        occupied: false,
        world,
        script,
        document,
        window,
        bridge,
        gfx,
        material_generation: 0,
        particles,
        viewport,
        pointer: (0.0, 0.0),
        focused: None,
        router: crate::gui_host::GuiRouter::default(),
        clipboard: ProbeClipboard::default(),
        lighting: Default::default(),
        hole_cache: None,
        window_gfx: None,
        drawn_layouts: 0,
    };
    probe.step(frames);
    if capture {
        probe.capture();
    }
    Ok(probe)
}

fn key_code(name: &str) -> Option<winit::keyboard::KeyCode> {
    use winit::keyboard::KeyCode::*;
    Some(match name {
        "Escape" => Escape,
        "Enter" => Enter,
        "Tab" => Tab,
        "Space" => Space,
        "Backspace" => Backspace,
        "Delete" => Delete,
        "ArrowLeft" => ArrowLeft,
        "ArrowRight" => ArrowRight,
        "ArrowUp" => ArrowUp,
        "ArrowDown" => ArrowDown,
        "Home" => Home,
        "End" => End,
        "PageUp" => PageUp,
        "PageDown" => PageDown,
        "Slash" => Slash,
        "BracketLeft" => BracketLeft,
        "BracketRight" => BracketRight,
        "Period" => Period,
        "Comma" => Comma,
        "Minus" => Minus,
        "Equal" => Equal,
        "F1" => F1,
        "F2" => F2,
        "F3" => F3,
        "F4" => F4,
        "F5" => F5,
        "F6" => F6,
        "F7" => F7,
        "F8" => F8,
        "F9" => F9,
        "F10" => F10,
        "F11" => F11,
        "F12" => F12,
        other => {
            let rest = other
                .strip_prefix("Key")
                .or_else(|| other.strip_prefix("Digit"))?;
            let letter = rest.chars().next()?;
            match (other.starts_with("Key"), letter) {
                (true, 'A') => KeyA,
                (true, 'B') => KeyB,
                (true, 'C') => KeyC,
                (true, 'D') => KeyD,
                (true, 'E') => KeyE,
                (true, 'F') => KeyF,
                (true, 'G') => KeyG,
                (true, 'H') => KeyH,
                (true, 'I') => KeyI,
                (true, 'J') => KeyJ,
                (true, 'K') => KeyK,
                (true, 'L') => KeyL,
                (true, 'M') => KeyM,
                (true, 'N') => KeyN,
                (true, 'O') => KeyO,
                (true, 'P') => KeyP,
                (true, 'Q') => KeyQ,
                (true, 'R') => KeyR,
                (true, 'S') => KeyS,
                (true, 'T') => KeyT,
                (true, 'U') => KeyU,
                (true, 'V') => KeyV,
                (true, 'W') => KeyW,
                (true, 'X') => KeyX,
                (true, 'Y') => KeyY,
                (true, 'Z') => KeyZ,
                (false, '0') => Digit0,
                (false, '1') => Digit1,
                (false, '2') => Digit2,
                (false, '3') => Digit3,
                (false, '4') => Digit4,
                (false, '5') => Digit5,
                (false, '6') => Digit6,
                (false, '7') => Digit7,
                (false, '8') => Digit8,
                (false, '9') => Digit9,
                _ => return None,
            }
        }
    })
}
