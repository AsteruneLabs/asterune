use asterune_platform::time::{Duration, Instant};
use std::collections::HashMap;

use asterune_game_core::TouchEvent;
use glam::Vec2;

use super::EngineState;
use crate::render::gui_input::GuiPointerEvent;

const TAP_SLOP: f32 = 10.0;
const TAP_TIME: Duration = Duration::from_millis(300);
const LOOK_RATE: f32 = 0.55;
const PINCH_PER_NOTCH: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TouchPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    start: Vec2,
    last: Vec2,
    started_at: Instant,
    travelled: f32,
    gui: bool,
}

#[derive(Default)]
pub(crate) struct Touches {
    fingers: HashMap<u64, Finger>,
    next_id: u64,
    pointer: Option<u64>,
    pinch: Option<f32>,
}

impl Touches {
    fn camera_fingers(&self) -> Vec<Finger> {
        let mut fingers: Vec<Finger> = self
            .fingers
            .values()
            .filter(|finger| !finger.gui)
            .copied()
            .collect();
        fingers.sort_by_key(|finger| finger.id);
        fingers
    }
}

impl EngineState {
    pub(crate) fn process_touch(&mut self, finger: u64, phase: TouchPhase, at: (f32, f32)) {
        let scale = self.gfx.gui_scale();
        let position = Vec2::new(at.0 / scale, at.1 / scale);
        match phase {
            TouchPhase::Started => self.touch_started(finger, position),
            TouchPhase::Moved => self.touch_moved(finger, position),
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.touch_ended(finger, position, phase == TouchPhase::Cancelled)
            }
        }
    }

    fn touch_started(&mut self, finger: u64, position: Vec2) {
        if self.controls.touches.fingers.contains_key(&finger) {
            self.touch_ended(finger, position, true);
        }
        let point = (position.x, position.y);
        let gui = if self.controls.touches.pointer.is_none() {
            self.note_pointer_at(point);
            self.flush_pending_pointer();
            let sunk = self.process_gui_pointer(GuiPointerEvent::Button1Pressed);
            if sunk {
                self.controls.touches.pointer = Some(finger);
            } else {
                self.process_gui_pointer(GuiPointerEvent::Button1Released);
                self.process_gui_pointer(GuiPointerEvent::LeftViewport);
            }
            sunk
        } else {
            self.gui.takes_input_at(&gui_frame!(self), point)
        };
        self.controls.touches.next_id += 1;
        let id = self.controls.touches.next_id;
        self.controls.touches.fingers.insert(
            finger,
            Finger {
                id,
                start: position,
                last: position,
                started_at: Instant::now(),
                travelled: 0.0,
                gui,
            },
        );
        self.controls.touches.pinch = None;
        self.dispatch_touch(id, 0, position, Vec2::ZERO, gui);
    }

    fn touch_moved(&mut self, finger: u64, position: Vec2) {
        let Some(mut state) = self.controls.touches.fingers.get(&finger).copied() else {
            return;
        };
        let delta = position - state.last;
        if delta == Vec2::ZERO {
            return;
        }
        state.last = position;
        state.travelled = state.travelled.max(position.distance(state.start));
        self.controls.touches.fingers.insert(finger, state);
        if self.controls.touches.pointer == Some(finger) {
            self.note_pointer_at((position.x, position.y));
        } else if !state.gui {
            self.camera_gesture(finger, delta);
        }
        self.dispatch_touch(state.id, 1, position, delta, state.gui);
    }

    fn camera_gesture(&mut self, finger: u64, delta: Vec2) {
        let camera = self.controls.touches.camera_fingers();
        match camera.as_slice() {
            [only]
                if self
                    .controls
                    .touches
                    .fingers
                    .get(&finger)
                    .is_some_and(|f| f.id == only.id) =>
            {
                self.world
                    .borrow_mut()
                    .dispatch_gesture(delta * LOOK_RATE, 0.0);
            }
            [first, second, ..] => {
                let distance = first.last.distance(second.last);
                if let Some(previous) = self.controls.touches.pinch {
                    let notches = (distance - previous) / PINCH_PER_NOTCH;
                    if notches.abs() > f32::EPSILON {
                        self.world
                            .borrow_mut()
                            .dispatch_gesture(Vec2::ZERO, notches);
                    }
                }
                self.controls.touches.pinch = Some(distance);
            }
            _ => {}
        }
    }

    fn touch_ended(&mut self, finger: u64, position: Vec2, cancelled: bool) {
        let Some(state) = self.controls.touches.fingers.remove(&finger) else {
            return;
        };
        self.controls.touches.pinch = None;
        if self.controls.touches.pointer == Some(finger) {
            self.controls.touches.pointer = None;
            self.note_pointer_at((position.x, position.y));
            self.flush_pending_pointer();
            self.process_gui_pointer(if cancelled {
                GuiPointerEvent::Cancel
            } else {
                GuiPointerEvent::Button1Released
            });
            self.process_gui_pointer(GuiPointerEvent::LeftViewport);
            self.forget_pointer_position();
        }
        self.dispatch_touch(
            state.id,
            if cancelled { 3 } else { 2 },
            position,
            position - state.last,
            state.gui,
        );
        let tapped =
            !cancelled && state.travelled <= TAP_SLOP && state.started_at.elapsed() <= TAP_TIME;
        if tapped {
            if let Some(script) = &self.script {
                if !state.gui {
                    let viewport = self.gfx.gui_viewport();
                    script.set_mouse_position(
                        self.local_player_id,
                        position.x,
                        position.y,
                        viewport.0 as f32,
                        viewport.1 as f32,
                    );
                }
                script.dispatch_touch_tap(&[position], state.gui);
            } else {
                let viewport = self.gfx.gui_viewport();
                let mut world = self.world.borrow_mut();
                if !state.gui {
                    world.set_mouse_position(
                        self.local_player_id,
                        position.x,
                        position.y,
                        viewport.0 as f32,
                        viewport.1 as f32,
                    );
                }
                world.dispatch_touch_tap(position, state.gui);
            }
            if !state.gui {
                if self.controls.touches.pointer.is_some() {
                    self.fire_click_detector_at(Some((position.x, position.y)));
                } else {
                    self.note_pointer_at((position.x, position.y));
                    self.fire_click_detector_at_cursor();
                    self.process_gui_pointer(GuiPointerEvent::LeftViewport);
                    self.forget_pointer_position();
                }
            }
        }
    }

    fn dispatch_touch(&mut self, id: u64, state: u32, position: Vec2, delta: Vec2, gui: bool) {
        self.gameplay().dispatch_touch(
            TouchEvent {
                id,
                state,
                position,
                delta,
            },
            gui,
        );
    }

    pub(crate) fn cancel_touches(&mut self) {
        let fingers: Vec<(u64, Vec2)> = self
            .controls
            .touches
            .fingers
            .iter()
            .map(|(finger, state)| (*finger, state.last))
            .collect();
        for (finger, at) in fingers {
            self.touch_ended(finger, at, true);
        }
    }
}

pub(crate) fn input_devices() -> asterune_game_core::InputDevices {
    #[cfg(target_family = "wasm")]
    if !emulating_touch() {
        return crate::web::input_devices();
    }
    if cfg!(any(target_os = "android", target_os = "ios")) {
        asterune_game_core::InputDevices {
            ten_foot: false,
            touch: true,
            keyboard: false,
            mouse: false,
        }
    } else if emulating_touch() {
        asterune_game_core::InputDevices {
            ten_foot: false,
            touch: true,
            keyboard: true,
            mouse: false,
        }
    } else {
        asterune_game_core::InputDevices {
            ten_foot: ten_foot(),
            ..Default::default()
        }
    }
}

pub(crate) fn ten_foot() -> bool {
    let set = |name: &str| {
        std::env::var(name).is_ok_and(|value| matches!(value.trim(), "1" | "true" | "yes" | "on"))
    };
    asterune_env::TEN_FOOT.flag() || set("SteamTenfoot")
}

pub(crate) fn emulating_touch() -> bool {
    static EMULATING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *EMULATING.get_or_init(|| asterune_env::EMULATE_TOUCH.flag())
}
