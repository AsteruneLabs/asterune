use winit::window::CursorGrabMode;

use crate::app::state::EngineState;
use crate::render::gui_input::GuiPointerEvent;

impl EngineState {
    pub(crate) fn lock_cursor(&mut self) {
        if self.is_embedded() {
            self.controls.cursor_locked = true;
            self.controls.pointer.forget();
            return;
        }
        let result = self
            .window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined));
        if result.is_ok() {
            self.window.set_cursor_visible(false);
            self.controls.cursor_locked = true;
            self.controls.pointer.forget();
        }
    }

    pub(crate) fn unlock_cursor(&mut self) {
        if self.is_embedded() {
            self.controls.cursor_locked = false;
            self.controls.pointer.forget();
            return;
        }
        let _ = self.window.set_cursor_grab(CursorGrabMode::None);
        self.window.set_cursor_visible(true);
        self.controls.cursor_locked = false;
        self.controls.pointer.forget();
    }

    pub(super) fn apply_pointer_policy(&mut self, menu_open: bool) {
        let mouse = self.world.borrow().input().mouse();

        if menu_open || !self.input_focused() {
            if self.controls.cursor_locked {
                self.unlock_cursor();
            }
            return;
        }

        let should_lock = mouse.is_locked();
        match (should_lock, self.controls.cursor_locked) {
            (true, false) => self.lock_cursor(),
            (false, true) => self.unlock_cursor(),
            _ => {}
        }
        self.window.set_cursor_visible(
            mouse.icon_enabled && (mouse.is_locked() || !self.controls.cursor_locked),
        );
    }

    pub(crate) fn is_networked(&self) -> bool {
        self.session.networked
    }

    pub(super) fn report_gui_writers(&self) {
        let Some(period) = self.automation.gui_trace_frames else {
            return;
        };
        let writers = {
            let mut world = self.world.borrow_mut();
            world.instances_mut().drain_gui_write_trace()
        };
        if !self.clock.frame_index.is_multiple_of(period) || writers.is_empty() {
            return;
        }
        let world = self.world.borrow();
        let arena = world.instances();
        let total: u32 = writers.iter().map(|(_, count)| count).sum();
        tracing::info!(
            "Frame {}: {total} interface writes by {} instances",
            self.clock.frame_index,
            writers.len()
        );
        for (id, count) in writers.iter().take(12) {
            let mut path = Vec::new();
            let mut cursor = Some(*id);
            while let Some(current) = cursor {
                let Some(node) = arena.get_including_destroyed(current) else {
                    break;
                };
                path.push(node.name.clone());
                cursor = node.parent;
            }
            path.reverse();
            tracing::info!("{count:>4}x {}", path.join("."));
        }
    }

    pub(super) fn refresh_gui_layouts(&self) {
        self.gui.refresh_layouts(&gui_frame!(self));
    }

    #[cfg(feature = "xr")]
    pub(crate) fn gui_catches_pointer_at(&self, point: (f32, f32)) -> bool {
        self.gui.pressed().is_some() || self.gui.takes_input_at(&gui_frame!(self), point)
    }

    pub(crate) fn note_pointer_moved(&mut self, position: (f32, f32)) {
        self.gui.note_pointer_moved(position);
    }

    pub(crate) fn flush_pending_pointer(&mut self) {
        self.gui.flush_pending_pointer(&gui_frame!(self));
        self.flush_pointer_motion();
    }

    pub(crate) fn process_gui_pointer(&mut self, event: GuiPointerEvent) -> bool {
        self.gui.process_pointer(&gui_frame!(self), event).sunk
    }

    pub(crate) fn forget_held_gui_keys(&mut self) {
        self.gui.forget_held_keys(&gui_frame!(self));
    }
}
