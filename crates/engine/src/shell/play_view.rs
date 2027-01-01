use asterune_platform::time::{Duration, Instant};

use asterune_game_core::PlayView;
use asterune_game_core::embed::EmbedInput;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::CursorGrabMode;

use super::ShellState;

pub const PLAY_VIEW: &str = "EnginePlayView";

const SETTLE: Duration = Duration::from_millis(120);

const REFRESH_CHECK: Duration = Duration::from_secs(1);

const DEFAULT_REFRESH: Duration = Duration::from_nanos(16_666_667);

#[derive(Default)]
pub(super) struct PlayRouting {
    view: Option<PlayView>,
    element: Option<(u64, [f32; 4])>,
    captured: bool,
    pressed: [bool; 3],
    grabbed: bool,
    motion: Option<(f32, f32)>,
    ime: bool,
    sent_size: Option<(u32, u32, u32)>,
    size_seen: Option<((u32, u32, u32), Instant)>,
    occluded: bool,
    refresh: Option<(Option<Duration>, Instant)>,
    sent_pace: Option<Option<Duration>>,
    process: Option<u32>,
    inside: bool,
    cursor: Option<(f32, f32)>,
}

impl PlayRouting {
    pub(super) fn showing(&self) -> bool {
        self.view.is_some() && self.element.is_some()
    }
}

fn studio_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::F5 | KeyCode::F6 | KeyCode::F10 | KeyCode::F11
    )
}

fn button_index(button: MouseButton) -> Option<usize> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Right => Some(1),
        MouseButton::Middle => Some(2),
        _ => None,
    }
}

impl ShellState {
    pub(super) fn sync_play_view(&mut self) {
        let view = self.bridge.play_view();
        let element = view.and_then(|_| {
            let world = self.world.borrow();
            self.gui.layouts().iter().find_map(|layout| {
                let node = world.node(layout.instance_id)?;
                (node.name == PLAY_VIEW && layout.w >= 1.0 && layout.h >= 1.0)
                    .then_some((layout.instance_id, [layout.x, layout.y, layout.w, layout.h]))
            })
        });
        self.play.view = view;
        self.play.element = element;
        self.report_play_pace();
        if !self.play.showing() {
            if self.play.captured {
                self.give_keyboard(false);
            }
            self.play.sent_size = None;
            self.play.size_seen = None;
            self.play.process = None;
            self.play.inside = false;
            self.hold_cursor(false);
            return;
        }
        let process = view.map(|view| view.process);
        if self.play.process != process {
            self.play.process = process;
            self.play.sent_size = None;
            self.play.pressed = [false; 3];
            self.play.inside = false;
            if self.play.captured {
                let events = vec![EmbedInput::Focus { focused: true }, self.modifiers_event()];
                self.bridge.play_input(events);
            }
        }
        if let Some((_, [_, _, w, h])) = element {
            let pixels = self.gfx.gui_scale();
            let scale = crate::app::window_chrome::interface_scale(&self.window);
            let size = (
                (w * pixels).round().max(16.0) as u32,
                (h * pixels).round().max(16.0) as u32,
                scale.to_bits(),
            );
            let now = Instant::now();
            let settled = match self.play.size_seen {
                Some((seen, since)) if seen == size => now.duration_since(since) >= SETTLE,
                _ => {
                    self.play.size_seen = Some((size, now));
                    self.play.sent_size.is_none()
                }
            };
            if settled && self.play.sent_size != Some(size) {
                self.play.sent_size = Some(size);
                self.bridge.play_input(vec![EmbedInput::Resize {
                    width: size.0,
                    height: size.1,
                    scale,
                }]);
            }
        }
        let hold = self.play.captured && view.is_some_and(|view| view.cursor_locked);
        self.hold_cursor(hold);
        let text = self.play.captured && view.is_some_and(|view| view.text_input);
        if text != self.play.ime {
            self.play.ime = text;
            self.window.set_ime_allowed(text);
        }
    }

    pub(super) fn game_covers_view(&self) -> Option<bool> {
        let elsewhere = self.play.view.is_some() && self.document.borrow().hole().is_none();
        (self.play.showing() || !elsewhere).then(|| self.play.showing())
    }

    fn report_play_pace(&mut self) {
        let pace = if self.play.view.is_some() && self.play.element.is_some() && !self.play.occluded
        {
            let now = Instant::now();
            let refresh = match self.play.refresh {
                Some((refresh, at)) if now.duration_since(at) < REFRESH_CHECK => refresh,
                _ => {
                    let rate = |monitor: winit::monitor::MonitorHandle| {
                        monitor
                            .refresh_rate_millihertz()
                            .filter(|millihertz| *millihertz >= 10_000)
                    };
                    let millihertz = self
                        .window
                        .current_monitor()
                        .and_then(rate)
                        .or_else(|| self.window.primary_monitor().and_then(rate))
                        .or_else(|| self.window.available_monitors().filter_map(rate).max());
                    let refresh = millihertz
                        .map(|millihertz| Duration::from_secs_f64(1000.0 / f64::from(millihertz)));
                    self.play.refresh = Some((refresh, now));
                    refresh
                }
            };
            let refresh = refresh.unwrap_or(DEFAULT_REFRESH);
            Some(match self.settings.frame_interval() {
                Some(cap) => cap.max(refresh),
                None => refresh,
            })
        } else {
            None
        };
        if self.play.sent_pace != Some(pace) {
            self.play.sent_pace = Some(pace);
            self.bridge.play_pace(pace);
        }
    }

    fn hold_cursor(&mut self, hold: bool) {
        if hold == self.play.grabbed {
            return;
        }
        if hold {
            let grabbed = self
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined));
            if grabbed.is_err() {
                return;
            }
            self.window.set_cursor_visible(false);
        } else {
            let _ = self.window.set_cursor_grab(CursorGrabMode::None);
            self.window.set_cursor_visible(true);
        }
        self.play.grabbed = hold;
    }

    fn over_game(&self) -> bool {
        match self.play.element {
            Some((id, _)) => self.gui.active_hovered() == Some(id),
            None => false,
        }
    }

    fn frame_point(&self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        let (_, [left, top, width, height]) = self.play.element?;
        let view = self.play.view?;
        let (frame_w, frame_h) = match view.frame {
            (0, _) | (_, 0) => {
                let scale = self.gfx.gui_scale();
                (width * scale, height * scale)
            }
            (w, h) => (w as f32, h as f32),
        };
        Some(((x - left) / width * frame_w, (y - top) / height * frame_h))
    }

    fn give_keyboard(&mut self, captured: bool) {
        if self.play.captured == captured {
            return;
        }
        self.play.captured = captured;
        if captured {
            self.release_studio_text_focus();
        } else {
            self.play.pressed = [false; 3];
        }
        self.window.set_ime_allowed(false);
        self.play.ime = false;
        let _ = self.bridge.invoke(
            "shell.playFocus",
            &serde_json::json!({ "captured": captured }),
        );
        let mut events = vec![EmbedInput::Focus { focused: captured }];
        if captured {
            events.push(self.modifiers_event());
        }
        self.bridge.play_input(events);
    }

    fn modifiers_event(&self) -> EmbedInput {
        EmbedInput::Modifiers {
            shift: self.modifiers.shift_key(),
            ctrl: self.modifiers.control_key(),
            alt: self.modifiers.alt_key(),
            meta: self.modifiers.super_key(),
        }
    }

    pub(super) fn play_motion(&mut self, dx: f64, dy: f64) {
        if self.play.grabbed {
            let (x, y) = self.play.motion.unwrap_or_default();
            self.play.motion = Some((x + dx as f32, y + dy as f32));
        }
    }

    pub(super) fn send_play_motion(&mut self) {
        if let Some((dx, dy)) = self.play.motion.take() {
            self.bridge.play_input(vec![EmbedInput::Motion { dx, dy }]);
        }
    }

    pub(super) fn route_to_game(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::Occluded(occluded) => self.play.occluded = *occluded,
            WindowEvent::CursorMoved { position, .. } => {
                self.play.cursor = Some(self.interface_point(position.x, position.y));
            }
            WindowEvent::CursorLeft { .. } => self.play.cursor = None,
            _ => {}
        }
        if !self.play.showing() {
            return false;
        }
        self.send_play_motion();
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                if self.play.grabbed {
                    return true;
                }
                let point = self.interface_point(position.x, position.y);
                let dragging = self.play.pressed.iter().any(|held| *held);
                if (self.over_game() || dragging)
                    && let Some((x, y)) = self.frame_point(point)
                {
                    self.play.inside = true;
                    self.bridge
                        .play_input(vec![EmbedInput::PointerMove { x, y }]);
                } else if self.play.inside {
                    self.play.inside = false;
                    self.bridge.play_input(vec![EmbedInput::PointerLeft]);
                }
                false
            }
            WindowEvent::CursorLeft { .. } => {
                self.play.inside = false;
                self.bridge.play_input(vec![EmbedInput::PointerLeft]);
                false
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let Some(index) = button_index(*button) else {
                    return false;
                };
                let pressed = *state == ElementState::Pressed;
                if pressed {
                    self.flush_pointer();
                    if !self.over_game() {
                        self.give_keyboard(false);
                        return false;
                    }
                    self.give_keyboard(true);
                    self.play.pressed[index] = true;
                    let mut events = Vec::with_capacity(2);
                    if !self.play.grabbed
                        && let Some((x, y)) = self.play.cursor.and_then(|at| self.frame_point(at))
                    {
                        self.play.inside = true;
                        events.push(EmbedInput::PointerMove { x, y });
                    }
                    events.push(EmbedInput::Button {
                        button: index as u8,
                        pressed: true,
                    });
                    self.bridge.play_input(events);
                    return true;
                }
                if self.play.pressed[index] {
                    self.play.pressed[index] = false;
                    self.bridge.play_input(vec![EmbedInput::Button {
                        button: index as u8,
                        pressed: false,
                    }]);
                    return true;
                }
                false
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.flush_pointer();
                if !self.over_game() {
                    return false;
                }
                let event = match delta {
                    MouseScrollDelta::LineDelta(x, y) => EmbedInput::Wheel {
                        x: *x,
                        y: *y,
                        pixels: false,
                    },
                    MouseScrollDelta::PixelDelta(position) => EmbedInput::Wheel {
                        x: position.x as f32,
                        y: position.y as f32,
                        pixels: true,
                    },
                };
                self.bridge.play_input(vec![event]);
                true
            }
            WindowEvent::KeyboardInput { event, .. } if self.play.captured => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return false;
                };
                let pressed = event.state == ElementState::Pressed;
                if code == KeyCode::Escape && self.modifiers.shift_key() {
                    if pressed {
                        self.give_keyboard(false);
                    }
                    return true;
                }
                if studio_key(code) {
                    return false;
                }
                self.bridge.play_input(vec![EmbedInput::Key {
                    code: format!("{code:?}"),
                    pressed,
                    repeat: event.repeat,
                    text: if pressed {
                        event.text.as_ref().map(|text| text.to_string())
                    } else {
                        None
                    },
                }]);
                true
            }
            WindowEvent::ModifiersChanged(modifiers) if self.play.captured => {
                let state: ModifiersState = modifiers.state();
                self.bridge.play_input(vec![EmbedInput::Modifiers {
                    shift: state.shift_key(),
                    ctrl: state.control_key(),
                    alt: state.alt_key(),
                    meta: state.super_key(),
                }]);
                false
            }
            WindowEvent::Ime(ime) if self.play.captured => {
                match ime {
                    winit::event::Ime::Commit(text) => self
                        .bridge
                        .play_input(vec![EmbedInput::Text { text: text.clone() }]),
                    winit::event::Ime::Preedit(text, cursor) => {
                        self.bridge.play_input(vec![EmbedInput::Preedit {
                            text: text.clone(),
                            cursor: *cursor,
                        }]);
                    }
                    winit::event::Ime::Enabled | winit::event::Ime::Disabled => {}
                }
                true
            }
            WindowEvent::Focused(false) => {
                self.give_keyboard(false);
                false
            }
            _ => false,
        }
    }
}
