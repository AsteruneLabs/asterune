use std::collections::HashMap;

use asterune_game_core::gui::focus::{
    Direction, FocusMap, FocusScope, FocusTrail, GroupKey, GroupMove, KeyChord, press_focuses,
};
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::world::gui_input::GuiInputKind;
use asterune_game_core::world::{FocusChange, UiCommand};
use winit::keyboard::KeyCode;

use super::{GuiFrame, GuiRouter, TextModifiers};
use crate::remote;
#[cfg(desktop)]
use asterune_game_core::gui::{Caret, TextEdit};

#[derive(Default)]
pub(crate) struct FocusState {
    pub(super) focused: Option<u64>,
    pub(super) focused_is_text: bool,
    trail: Option<FocusTrail>,
    map: std::cell::RefCell<Option<(u64, std::rc::Rc<FocusMap>)>>,
    memory: HashMap<u64, u64>,
    traps: Vec<(u64, Option<u64>)>,
    traps_generation: Option<u64>,
    pub(super) held_keys: Vec<KeyCode>,
    pub(super) key_press: Option<u64>,
    active_seen: Option<u64>,
    unplaced: Option<(u64, u64)>,
    previous: Option<u64>,
    returning: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Handlers {
    Own,
    Ancestors,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FocusCause {
    Keyboard,
    Pointer,
    Kept,
}

fn pointer_shows_ring() -> bool {
    crate::settings::current().focus_ring_always
}

impl GuiRouter {
    pub(crate) fn focused_text_box(&self) -> Option<u64> {
        self.focus.focused.filter(|_| self.focus.focused_is_text)
    }

    pub(crate) fn key_pressed(&self) -> Option<u64> {
        self.focus.key_press
    }

    pub(crate) fn access_tree(
        &self,
        cx: &GuiFrame<'_>,
    ) -> asterune_game_core::gui::access::AccessTree {
        self.refresh_layouts(cx);
        let layouts = self.layouts();
        let layers = Self::input_layers(&self.world_layouts, &layouts);
        let world = cx.world.borrow();
        asterune_game_core::gui::access::build(world.instances(), &layers, world.gui_focus())
    }

    #[cfg(desktop)]
    pub(crate) fn reader_action(
        &mut self,
        cx: &GuiFrame<'_>,
        action: crate::screen_reader::ReaderAction,
    ) {
        use crate::screen_reader::ReaderAction;
        let holder = |target: u64| {
            let map = self.focus_map(cx);
            let world = cx.world.borrow();
            let mut cursor = Some(target);
            while let Some(id) = cursor {
                if map.stop(id).is_some() {
                    return Some(id);
                }
                cursor = world.node(id).and_then(|node| node.parent);
            }
            None
        };
        match action {
            ReaderAction::Focus(target) => {
                if let Some(holder) = holder(target) {
                    self.move_focus(cx, Some(holder), FocusCause::Keyboard, false, false);
                }
            }
            ReaderAction::Press(target) => self.activate(cx, target),
            ReaderAction::Key(target, code) => {
                let Some(stop) = holder(target) else { return };
                if stop != target && self.is_button(cx, target) {
                    self.activate(cx, target);
                }
                self.move_focus(cx, Some(stop), FocusCause::Keyboard, false, false);
                let key = winit::keyboard::PhysicalKey::Code(code);
                let modifiers = TextModifiers::default();
                self.process_keyboard(cx, key, None, true, modifiers, &mut |_| false);
                self.process_keyboard(cx, key, None, false, modifiers, &mut |_| false);
            }
            ReaderAction::SetText(target, text) => {
                if !self.is_text_box(cx, target) || !self.text_box_is_editable(cx, target) {
                    return;
                }
                self.move_focus(cx, Some(target), FocusCause::Keyboard, false, false);
                self.edit_text(cx, target, TextEdit::SelectAll, "");
                self.edit_text(cx, target, TextEdit::Insert, &text);
            }
            ReaderAction::Select(target, [(anchor_run, anchor), (focus_run, focus)]) => {
                let text = {
                    let world = cx.world.borrow();
                    world.node(target).and_then(|node| match &node.component {
                        InstanceComponent::GuiObject(gui) => gui
                            .focus
                            .access
                            .as_ref()
                            .filter(|access| !access.text.is_empty())
                            .map(|access| (access.text.clone(), true))
                            .or_else(|| gui.text.as_ref().map(|text| (text.text.clone(), false))),
                        _ => None,
                    })
                };
                let Some((text, own)) = text else { return };
                let runs = crate::screen_reader::Runs::of(&text);
                let (Some(anchor), Some(caret)) =
                    (runs.byte(anchor_run, anchor), runs.byte(focus_run, focus))
                else {
                    return;
                };
                let mut world = cx.world.borrow_mut();
                if own {
                    let moved = world
                        .instances_mut()
                        .edit_gui(target, |gui| {
                            let access = gui.focus.access.as_mut()?;
                            let caret = i32::try_from(caret).ok()?;
                            (access.caret != caret).then(|| access.caret = caret)
                        })
                        .flatten();
                    if moved.is_some() {
                        world
                            .instances_mut()
                            .notify_changed(target, "AccessibleCaret");
                    }
                    return;
                }
                drop(world);
                let moved = self.edit_caret(cx, target, |_, held| {
                    let before = *held;
                    *held = Caret {
                        position: caret,
                        anchor: (anchor != caret).then_some(anchor),
                    };
                    *held != before
                });
                if moved == Some(true) {
                    cx.world
                        .borrow_mut()
                        .instances_mut()
                        .notify_changed(target, "CursorPosition");
                }
            }
            ReaderAction::SetNumber(target, value) => {
                let mut world = cx.world.borrow_mut();
                let changed = world
                    .instances_mut()
                    .edit_gui(target, |gui| {
                        let access = gui.focus.access.as_mut()?;
                        if access.max <= access.min || !gui.interactable || !value.is_finite() {
                            return None;
                        }
                        let value = value.clamp(access.min, access.max);
                        (access.value != value).then(|| access.value = value)
                    })
                    .flatten();
                if changed.is_some() {
                    world
                        .instances_mut()
                        .notify_changed(target, "AccessibleValue");
                }
            }
        }
    }

    pub(crate) fn focus_map(&self, cx: &GuiFrame<'_>) -> std::rc::Rc<FocusMap> {
        self.refresh_layouts(cx);
        let generation = self.layout_generation();
        if let Some((built, map)) = &*self.focus.map.borrow()
            && *built == generation
        {
            return map.clone();
        }
        let layouts = self.layouts();
        let layers = Self::input_layers(&self.world_layouts, &layouts);
        let map = std::rc::Rc::new(FocusMap::build(cx.world.borrow().instances(), &layers));
        *self.focus.map.borrow_mut() = Some((generation, map.clone()));
        map
    }

    fn remembered(&self) -> impl Fn(u64) -> Option<u64> + '_ {
        |scope| self.focus.memory.get(&scope).copied()
    }

    pub(crate) fn move_focus(
        &mut self,
        cx: &GuiFrame<'_>,
        target: Option<u64>,
        cause: FocusCause,
        enter_pressed: bool,
        cancelled: bool,
    ) {
        let visible = match cause {
            FocusCause::Keyboard => true,
            FocusCause::Pointer => pointer_shows_ring(),
            FocusCause::Kept => cx.world.borrow().gui_focus_visible(),
        };
        let changed = cx.world.borrow_mut().set_gui_focus(
            target,
            FocusChange {
                visible,
                enter_pressed,
                cancelled,
            },
        );
        self.sync_focus(cx);
        if changed && let Some(script) = cx.script {
            script.dispatch_gui_input();
        }
        if cause == FocusCause::Keyboard
            && let Some(target) = target
        {
            self.scroll_into_view(cx, target);
        }
    }

    pub(crate) fn sync_focus(&mut self, cx: &GuiFrame<'_>) {
        let now = cx.world.borrow().gui_focus();
        if now == self.focus.focused {
            return;
        }
        let previous = std::mem::replace(&mut self.focus.focused, now);
        self.focus.previous = previous;
        let was_text = self.focus.focused_is_text;
        let is_text = now.is_some_and(|id| self.is_text_box(cx, id));
        self.focus.focused_is_text = is_text;
        self.composition = None;
        self.text_drag = None;
        if let Some(pressed) = self.focus.key_press.take() {
            self.set_gui_state(cx, pressed, 0);
        }
        if was_text != is_text || previous.is_some() != now.is_some() {
            if let Some(window) = cx.window {
                window.set_ime_allowed(is_text);
            }
            remote::want_keyboard(is_text);
        }
        let Some(target) = now else {
            self.focus.trail = None;
            return;
        };
        if is_text {
            let returning = self.focus.returning;
            crate::app::gameplay_input::Gameplay::of(cx.script, cx.world).release_all_inputs();
            let mut world = cx.world.borrow_mut();
            world.instances_mut().edit_gui(target, |gui| {
                let Some(text_box) = &mut gui.text_box else {
                    return;
                };
                if text_box.clear_text_on_focus
                    && !returning
                    && text_box.text_editable
                    && let Some(text) = &mut gui.text
                {
                    text.text.clear();
                }
                text_box.focus_request = 0;
                if text_box.text_editable {
                    text_box.cursor_position = gui.text.as_ref().map_or(0, |text| text.text.len());
                    text_box.selection_start = None;
                }
            });
        }
        {
            let world = cx.world.borrow();
            let mut cursor = world.node(target).and_then(|node| node.parent);
            while let Some(id) = cursor {
                let Some(node) = world.node(id) else { break };
                if let InstanceComponent::GuiObject(gui) = &node.component
                    && matches!(gui.focus.scope, FocusScope::Group | FocusScope::Region)
                {
                    self.focus.memory.insert(id, target);
                }
                cursor = node.parent;
            }
        }
        self.focus.trail = self.focus_map(cx).trail(target);
    }

    fn awaits_layout(&mut self, cx: &GuiFrame<'_>, id: u64) -> bool {
        let generation = self.layout_generation();
        match self.focus.unplaced {
            Some((held, seen)) if held == id => return seen == generation,
            _ => {}
        }
        let laid_out = self
            .layouts()
            .iter()
            .chain(self.world_layouts.iter())
            .any(|layout| layout.instance_id == id);
        if laid_out || !self.takes_focus(cx, id) {
            return false;
        }
        self.focus.unplaced = Some((id, generation));
        true
    }

    fn takes_focus(&self, cx: &GuiFrame<'_>, id: u64) -> bool {
        cx.world
            .borrow()
            .node(id)
            .is_some_and(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => gui.focus.focusable && gui.interactable,
                _ => false,
            })
    }

    fn can_hold_focus(&self, cx: &GuiFrame<'_>, id: u64) -> bool {
        self.focus_map(cx).contains(id)
    }

    pub(crate) fn validate_focus(&mut self, cx: &GuiFrame<'_>) {
        let focus_first = cx.world.borrow_mut().take_focus_first();
        if let Some((within, guessed)) = focus_first {
            self.settle_focus_first(cx, within, guessed);
        }
        self.sync_focus(cx);
        self.refresh_layouts(cx);
        self.settle_traps(cx);
        let Some(focused) = self.focus.focused else {
            self.focus.active_seen = None;
            return;
        };
        let active = {
            let world = cx.world.borrow();
            match world.node(focused).map(|node| &node.component) {
                Some(InstanceComponent::GuiObject(gui)) => gui.focus.active_descendant,
                _ => None,
            }
        };
        if active != self.focus.active_seen {
            self.focus.active_seen = active;
            if let Some(active) = active {
                self.scroll_into_view(cx, active);
            }
        }
        if self.can_hold_focus(cx, focused) {
            if self.focus.unplaced.take().is_some() {
                self.focus.trail = self.focus_map(cx).trail(focused);
            }
            return;
        }
        if self.awaits_layout(cx, focused) {
            return;
        }
        self.text_drag = None;
        let visible = cx.world.borrow().gui_focus_visible();
        let next = if visible {
            let map = self.focus_map(cx);
            self.focus
                .trail
                .as_ref()
                .and_then(|trail| map.repair(trail, &self.remembered()))
                .filter(|next| *next != focused)
        } else {
            None
        };
        self.move_focus(cx, next, FocusCause::Kept, false, false);
    }

    fn settle_traps(&mut self, cx: &GuiFrame<'_>) {
        let generation = self.layout_generation();
        if self.focus.traps_generation == Some(generation) {
            return;
        }
        self.focus.traps_generation = Some(generation);
        let any_trap = self
            .layouts()
            .iter()
            .any(|layout| layout.component.focus.scope == FocusScope::Trap);
        if !any_trap && self.focus.traps.is_empty() {
            return;
        }
        let map = self.focus_map(cx);
        let shown = map.traps();
        while let Some(&(trap, before)) = self.focus.traps.last() {
            if shown.contains(&trap) {
                break;
            }
            self.focus.traps.pop();
            let inside = self.focus.focused.is_none_or(|focused| {
                focused == trap
                    || cx
                        .world
                        .borrow()
                        .instances()
                        .is_descendant_of(focused, trap)
                    || !self.can_hold_focus(cx, focused)
            });
            if inside {
                let back = before.filter(|before| map.may_focus(*before));
                self.focus.returning = true;
                self.move_focus(cx, back, FocusCause::Kept, false, false);
                self.focus.returning = false;
            }
        }
        for trap in shown {
            if self.focus.traps.iter().any(|(held, _)| *held == trap) {
                continue;
            }
            let inside =
                |id: u64| id == trap || cx.world.borrow().instances().is_descendant_of(id, trap);
            let before = match self.focus.focused {
                Some(focused) if inside(focused) => self.focus.previous.filter(|id| !inside(*id)),
                focused => focused,
            };
            self.focus.traps.push((trap, before));
            if map.top_trap() != Some(trap) {
                continue;
            }
            let already = self
                .focus
                .focused
                .is_some_and(|focused| map.may_focus(focused));
            if !already {
                let first =
                    map.first_under(cx.world.borrow().instances(), trap, &self.remembered());
                self.move_focus(cx, first, FocusCause::Kept, false, false);
            }
        }
    }

    pub(super) fn focus_on_press(&mut self, cx: &GuiFrame<'_>, target: Option<u64>) {
        let taker = {
            let world = cx.world.borrow();
            let mut cursor = target;
            let mut found = None;
            while let Some(id) = cursor {
                let Some(node) = world.node(id) else { break };
                if let InstanceComponent::GuiObject(gui) = &node.component
                    && gui.focus.focusable
                    && gui.interactable
                {
                    let holds_keys = !gui.focus.keys.is_empty()
                        || cx.script.is_some_and(|script| script.has_key_handler(id));
                    found = Some((id, holds_keys || press_focuses(node.class)));
                    break;
                }
                cursor = node.parent;
            }
            found
        };
        match taker {
            Some((id, _)) if Some(id) == self.focus.focused => {
                cx.world
                    .borrow_mut()
                    .set_gui_focus_visible(pointer_shows_ring());
            }
            Some((id, true)) => {
                self.move_focus(cx, Some(id), FocusCause::Pointer, false, false);
            }
            _ => {
                if self.focus.focused.is_some() {
                    self.move_focus(cx, None, FocusCause::Pointer, false, false);
                }
            }
        }
    }

    pub(crate) fn service_focus_requests(&mut self, cx: &GuiFrame<'_>) {
        self.validate_focus(cx);
        let requests = cx.world.borrow_mut().instances_mut().take_focus_requests();
        if !requests.is_empty() {
            let mut target = self.focus.focused;
            {
                let mut world = cx.world.borrow_mut();
                for &(id, request) in &requests {
                    if world
                        .instances_mut()
                        .edit_gui(id, |gui| {
                            let text_box = gui.text_box.as_mut()?;
                            text_box.focus_request = 0;
                            Some(())
                        })
                        .flatten()
                        .is_none()
                    {
                        continue;
                    }
                    if request > 0 {
                        target = Some(id);
                    } else if target == Some(id) {
                        target = None;
                    }
                }
            }
            self.move_focus(cx, target, FocusCause::Kept, false, false);
        }
        let commands = cx.world.borrow_mut().take_ui_commands();
        for command in commands {
            match command {
                UiCommand::Move(direction) => {
                    self.navigate(cx, direction, true);
                }
                UiCommand::Accept => {
                    if let Some(focused) = self.focus.focused
                        && self.is_button(cx, focused)
                    {
                        self.activate(cx, focused);
                    }
                }
            }
        }
    }

    fn settle_focus_first(&mut self, cx: &GuiFrame<'_>, within: u64, guessed: u64) {
        if cx.world.borrow().gui_focus() != Some(guessed) {
            return;
        }
        let map = self.focus_map(cx);
        let first = map.first_under(cx.world.borrow().instances(), within, &self.remembered());
        if let Some(first) = first.filter(|first| *first != guessed) {
            self.move_focus(cx, Some(first), FocusCause::Kept, false, false);
        }
    }

    pub(crate) fn release_text_focus(&mut self, cx: &GuiFrame<'_>) {
        if self.focus.focused_is_text {
            self.move_focus(cx, None, FocusCause::Kept, false, false);
        }
    }

    pub(crate) fn cancel_text_focus(&mut self, cx: &GuiFrame<'_>) {
        if self.focus.focused_is_text {
            self.move_focus(cx, None, FocusCause::Kept, false, true);
        }
    }

    pub(crate) fn set_text_focus(
        &mut self,
        cx: &GuiFrame<'_>,
        target: Option<u64>,
        enter_pressed: bool,
    ) {
        self.move_focus(cx, target, FocusCause::Kept, enter_pressed, false);
    }

    pub(super) fn is_button(&self, cx: &GuiFrame<'_>, id: u64) -> bool {
        cx.world.borrow().node(id).is_some_and(|node| {
            matches!(node.class, ClassId::TextButton | ClassId::ImageButton)
                && !matches!(&node.component, InstanceComponent::GuiObject(gui)
                    if gui.focus.scope == FocusScope::Region)
        })
    }

    pub(super) fn activate(&mut self, cx: &GuiFrame<'_>, target: u64) {
        cx.world.borrow_mut().record_gui_input(
            target,
            asterune_game_core::world::gui_input::GuiInputKind::Activated,
        );
        if let Some(script) = cx.script {
            script.dispatch_gui_input();
        }
    }

    pub(super) fn set_gui_state(&self, cx: &GuiFrame<'_>, target: u64, state: u8) {
        let mut world = cx.world.borrow_mut();
        if world.instances_mut().edit_gui(target, |gui| {
            if !gui.interactable || gui.gui_state == state {
                return false;
            }
            gui.gui_state = state;
            true
        }) == Some(true)
        {
            world.instances_mut().notify_changed(target, "GuiState");
        }
    }

    pub(super) fn navigate(
        &mut self,
        cx: &GuiFrame<'_>,
        direction: Direction,
        gamepad: bool,
    ) -> bool {
        if !cx.world.borrow().keyboard_navigation() {
            return false;
        }
        let map = self.focus_map(cx);
        let Some(focused) = self.focus.focused.filter(|focused| map.contains(*focused)) else {
            if !gamepad {
                return false;
            }
            let first = map.next_tab(None, false, &self.remembered());
            if first.is_some() {
                self.move_focus(cx, first, FocusCause::Keyboard, false, false);
            }
            return first.is_some();
        };
        let next = match map.group_move(focused, GroupKey::Arrow(direction)) {
            GroupMove::To(next) => Some(next),
            GroupMove::Stayed => return true,
            GroupMove::NotInGroup => map.spatial(focused, direction, &self.remembered()),
        };
        match next {
            Some(next) => {
                self.move_focus(cx, Some(next), FocusCause::Keyboard, false, false);
                true
            }
            None => false,
        }
    }

    pub(super) fn navigation_key(
        &mut self,
        cx: &GuiFrame<'_>,
        code: KeyCode,
        modifiers: TextModifiers,
    ) -> bool {
        let focused = self.focus.focused;
        let plain = !modifiers.control && !modifiers.alt;
        if plain
            && !modifiers.shift
            && let Some(focused) = focused
            && self.is_button(cx, focused)
        {
            match code {
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    self.activate(cx, focused);
                    return true;
                }
                KeyCode::Space => {
                    self.focus.key_press = Some(focused);
                    self.set_gui_state(cx, focused, 2);
                    return true;
                }
                _ => {}
            }
        }
        if let Some(focused) = focused
            && !modifiers.control
            && !modifiers.alt
            && (code == KeyCode::ContextMenu || (code == KeyCode::F10 && modifiers.shift))
        {
            self.refresh_layouts(cx);
            let [x, y, width, height] = self.layout_rect_of(focused).unwrap_or([0.0; 4]);
            cx.world.borrow_mut().record_gui_input(
                focused,
                asterune_game_core::world::gui_input::GuiInputKind::ContextRequested {
                    x: (x + width * 0.5) as i32,
                    y: (y + height * 0.5) as i32,
                },
            );
            if let Some(script) = cx.script {
                script.dispatch_gui_input();
            }
            return true;
        }
        if !cx.world.borrow().keyboard_navigation() {
            return false;
        }
        match code {
            KeyCode::Tab if plain => {
                let map = self.focus_map(cx);
                let next = map.next_tab(focused, modifiers.shift, &self.remembered());
                match next {
                    Some(next) => {
                        self.move_focus(cx, Some(next), FocusCause::Keyboard, false, false);
                        true
                    }
                    None => false,
                }
            }
            KeyCode::F6 if plain => {
                let map = self.focus_map(cx);
                let next = map.next_region(focused, modifiers.shift, &self.remembered());
                match next {
                    Some(next) => {
                        self.move_focus(cx, Some(next), FocusCause::Keyboard, false, false);
                        true
                    }
                    None => false,
                }
            }
            KeyCode::Home | KeyCode::End if plain && !modifiers.shift => {
                let Some(focused) = focused else { return false };
                let map = self.focus_map(cx);
                let key = if code == KeyCode::Home {
                    GroupKey::First
                } else {
                    GroupKey::Last
                };
                match map.group_move(focused, key) {
                    GroupMove::To(next) => {
                        self.move_focus(cx, Some(next), FocusCause::Keyboard, false, false);
                        true
                    }
                    GroupMove::Stayed => true,
                    GroupMove::NotInGroup => false,
                }
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown
                if plain && !modifiers.shift && focused.is_some() =>
            {
                let direction = match code {
                    KeyCode::ArrowLeft => Direction::Left,
                    KeyCode::ArrowRight => Direction::Right,
                    KeyCode::ArrowUp => Direction::Up,
                    _ => Direction::Down,
                };
                self.navigate(cx, direction, false)
            }
            _ => false,
        }
    }

    pub(super) fn release_key_press(&mut self, cx: &GuiFrame<'_>) {
        let Some(target) = self.focus.key_press.take() else {
            return;
        };
        let hovered = self.gui_input.hovered() == Some(target);
        self.set_gui_state(cx, target, u8::from(hovered));
        if self.focus.focused == Some(target) {
            self.activate(cx, target);
        }
    }

    fn scroll_into_view(&mut self, cx: &GuiFrame<'_>, target: u64) {
        self.refresh_layouts(cx);
        let Some(rect) = self.layout_rect_of(target) else {
            return;
        };
        let moves = {
            let layouts = self.layouts();
            let layers = Self::input_layers(&self.world_layouts, &layouts);
            let world = cx.world.borrow();
            let frames = FocusMap::scroll_chain(world.instances(), &layers, target);
            asterune_game_core::gui::focus::scroll_into_view(rect, &frames)
        };
        if moves.is_empty() {
            return;
        }
        let mut world = cx.world.borrow_mut();
        for (frame, [dx, dy]) in moves {
            let viewport = self.layout_rect_of(frame).unwrap_or([0.0; 4]);
            let moved = world.instances_mut().edit_gui(frame, |gui| {
                let Some(scrolling) = &mut gui.scrolling else {
                    return false;
                };
                scrolling.scroll_by([dx, dy], [viewport[2], viewport[3]]);
                true
            });
            if moved == Some(true) {
                world
                    .instances_mut()
                    .notify_changed(frame, "CanvasPosition");
            }
        }
    }

    pub(super) fn dispatch_key_handlers(
        &mut self,
        cx: &GuiFrame<'_>,
        code: KeyCode,
        modifiers: TextModifiers,
        which: Handlers,
    ) -> bool {
        let Some(key) = crate::app::keys::script_key_code(code) else {
            return false;
        };
        let start = match (which, self.focus.focused) {
            (Handlers::Own, focused) => focused,
            (Handlers::Ancestors, Some(focused)) => {
                cx.world.borrow().node(focused).and_then(|node| node.parent)
            }
            (Handlers::Ancestors, None) => self.focus_map(cx).top_trap(),
        };
        let chord = KeyChord {
            key,
            modifiers: KeyChord::modifiers_of(modifiers.control, modifiers.shift, modifiers.alt),
        };
        let script = cx.script.filter(|script| script.has_key_handlers());
        let mut cursor = start;
        while let Some(id) = cursor {
            let (claimed, parent) = {
                let world = cx.world.borrow();
                let Some(node) = world.node(id) else { break };
                let InstanceComponent::GuiObject(gui) = &node.component else {
                    break;
                };
                (gui.focus.keys.contains(&chord), node.parent)
            };
            if let Some(script) = script
                && script.handle_gui_key(id, key, modifiers.control, modifiers.shift, modifiers.alt)
                    == Some(true)
            {
                self.sync_focus(cx);
                return true;
            }
            if claimed {
                cx.world
                    .borrow_mut()
                    .record_gui_input(id, GuiInputKind::Key(chord));
                if let Some(script) = cx.script {
                    script.dispatch_gui_input();
                }
                return true;
            }
            if which == Handlers::Own {
                break;
            }
            cursor = parent;
        }
        self.sync_focus(cx);
        false
    }

    pub(crate) fn forget_held_keys(&mut self, cx: &GuiFrame<'_>) {
        self.focus.held_keys.clear();
        if let Some(pressed) = self.focus.key_press.take() {
            self.set_gui_state(cx, pressed, 0);
        }
    }

    pub(super) fn reset_focus(&mut self) {
        self.focus = FocusState::default();
    }
}
