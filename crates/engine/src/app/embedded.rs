use asterune_platform::time::{Duration, Instant};

use asterune_game_core::embed::{EmbedConfig, EmbedInput, fit_frame, take_inputs};
use winit::event::MouseButton;
use winit::keyboard::{ModifiersState, PhysicalKey};

use crate::app::keys::key_code_named;
use crate::app::state::EngineState;
use crate::gui_host::WheelDelta;
use crate::render::FrameSink;

#[cfg(not(target_family = "wasm"))]
mod channel;
#[cfg(target_family = "wasm")]
mod page;

#[cfg(not(target_family = "wasm"))]
use channel::Frames;
#[cfg(target_family = "wasm")]
use page::Frames;

pub(crate) struct Embedded {
    frames: Frames,
    pub(crate) focused: bool,
    pub(crate) scale: f32,
    reported_lock: Option<bool>,
    reported_text: Option<bool>,
}

impl Embedded {
    pub(crate) const OFFSCREEN: bool = Frames::OFFSCREEN;

    pub(crate) fn from_environment() -> Option<(Self, EmbedConfig, Option<FrameSink>)> {
        let config = EmbedConfig::from_environment()?;
        match Frames::open(&config) {
            Ok((frames, sink)) => Some((
                Self {
                    frames,
                    focused: false,
                    scale: config.scale.max(0.25),
                    reported_lock: None,
                    reported_text: None,
                },
                config,
                sink,
            )),
            Err(error) => {
                tracing::warn!(
                    "Embedding refused ({}): playing in a window: {error}",
                    config.frames.display()
                );
                None
            }
        }
    }
}

impl Embedded {
    pub(crate) fn fit(&self, width: u32, height: u32) -> (u32, u32) {
        fit_frame(width, height, self.frames.max_pixels())
    }
}

impl EngineState {
    pub(crate) fn is_embedded(&self) -> bool {
        self.embedded.is_some()
    }

    pub(crate) fn input_focused(&self) -> bool {
        match &self.embedded {
            Some(embedded) => embedded.focused,
            None => self.window.has_focus(),
        }
    }

    pub(crate) fn embedded_gui_scale(&self) -> Option<f32> {
        self.embedded
            .as_ref()
            .map(|embedded| embedded.scale * crate::settings::current().ui_scale.max(0.1))
    }

    pub(crate) fn embedded_input(&mut self) {
        if self.embedded.is_none() {
            return;
        }
        for event in take_inputs() {
            match event {
                EmbedInput::Key {
                    code,
                    pressed,
                    repeat,
                    text,
                } => match key_code_named(&code) {
                    Some(code) => {
                        self.on_key(PhysicalKey::Code(code), text.as_deref(), pressed, repeat);
                    }
                    None => tracing::debug!("Studio forwarded an unknown key {code}"),
                },
                EmbedInput::Modifiers {
                    shift,
                    ctrl,
                    alt,
                    meta,
                } => {
                    let mut modifiers = ModifiersState::empty();
                    modifiers.set(ModifiersState::SHIFT, shift);
                    modifiers.set(ModifiersState::CONTROL, ctrl);
                    modifiers.set(ModifiersState::ALT, alt);
                    modifiers.set(ModifiersState::SUPER, meta);
                    self.on_modifiers(modifiers);
                }
                EmbedInput::PointerMove { x, y } => self.on_cursor_moved(x, y),
                EmbedInput::PointerLeft => self.on_cursor_left(),
                EmbedInput::Button { button, pressed } => {
                    let button = match button {
                        0 => MouseButton::Left,
                        1 => MouseButton::Right,
                        _ => MouseButton::Middle,
                    };
                    self.on_mouse_button(button, pressed);
                }
                EmbedInput::Wheel { x, y, pixels } => self.on_wheel(if pixels {
                    WheelDelta::pixels(x, y)
                } else {
                    WheelDelta::lines(x, y)
                }),
                EmbedInput::Motion { dx, dy } => self.on_mouse_motion(dx, dy),
                EmbedInput::Text { .. } | EmbedInput::Preedit { .. } if self.world_held() => {
                    self.input_held_back();
                }
                EmbedInput::Text { text } => {
                    self.process_gui_ime(&winit::event::Ime::Commit(text));
                }
                EmbedInput::Preedit { text, cursor } => {
                    self.process_gui_ime(&winit::event::Ime::Preedit(text, cursor));
                }
                EmbedInput::Focus { focused } => {
                    if let Some(embedded) = &mut self.embedded {
                        embedded.focused = focused;
                    }
                    self.on_focus(focused);
                }
                EmbedInput::Resize {
                    width,
                    height,
                    scale,
                } => {
                    let Some(embedded) = &mut self.embedded else {
                        continue;
                    };
                    let (width, height) = embedded.fit(width, height);
                    embedded.scale = scale.max(0.25);
                    self.gfx.resize(width, height);
                    self.apply_gui_scale();
                }
            }
        }
        self.embedded_cursor();
    }

    fn embedded_cursor(&mut self) {
        let locked = self.controls.cursor_locked;
        let text = self.gui.focused_text_box().is_some();
        let Some(embedded) = &mut self.embedded else {
            return;
        };
        let mut report = serde_json::Map::new();
        if embedded.reported_lock != Some(locked) {
            embedded.reported_lock = Some(locked);
            report.insert(
                "cursor".into(),
                (if locked { "locked" } else { "free" }).into(),
            );
        }
        if embedded.reported_text != Some(text) {
            embedded.reported_text = Some(text);
            report.insert("text".into(), text.into());
        }
        if report.is_empty() {
            return;
        }
        if let Some(prefix) = crate::log_pipe() {
            asterune_log::pipe_line(prefix, serde_json::json!({ "embed": report }));
        }
    }

    pub(crate) fn embedded_interval(&self) -> Option<Duration> {
        self.embedded.as_ref()?.frames.interval()
    }

    pub(crate) fn embedded_next_frame(
        &self,
        frame_start: Instant,
        interval: Duration,
    ) -> Option<Instant> {
        self.embedded
            .as_ref()?
            .frames
            .next_frame(frame_start, interval)
    }
}
