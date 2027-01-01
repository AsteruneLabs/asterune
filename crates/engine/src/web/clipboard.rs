use std::cell::{Cell, RefCell};

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use super::{canvas, window};
use crate::gui_host::TextClipboard;

thread_local! {
    static TEXT: RefCell<String> = RefCell::default();
    static SENDING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn text() -> String {
    TEXT.with_borrow(Clone::clone)
}

pub(super) fn set_text(text: &str) {
    TEXT.set(text.to_owned());
    let writing = window().navigator().clipboard().write_text(text);
    wasm_bindgen_futures::spawn_local(async move {
        let _ = wasm_bindgen_futures::JsFuture::from(writing).await;
    });
}

fn has_focus() -> bool {
    let focused = window()
        .document()
        .and_then(|document| document.active_element());
    focused.is_some_and(|focused| canvas().is_some_and(|canvas| **canvas == focused))
}

pub(super) fn listen() {
    let keys =
        Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(|event: web_sys::KeyboardEvent| {
            let pastes = (event.ctrl_key() || event.meta_key()) && event.code() == "KeyV";
            if pastes && !SENDING.get() && has_focus() {
                event.stop_immediate_propagation();
            }
        });
    let pasted =
        Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(|event: web_sys::ClipboardEvent| {
            if !has_focus() {
                return;
            }
            if let Some(text) = event
                .clipboard_data()
                .and_then(|data| data.get_data("text/plain").ok())
            {
                TEXT.set(text);
            }
            event.prevent_default();
            send_paste_keys();
        });
    let window = window();
    for (kind, listener) in [
        ("keydown", keys.as_ref().unchecked_ref()),
        ("paste", pasted.as_ref().unchecked_ref()),
    ] {
        let _ = window.add_event_listener_with_callback_and_bool(kind, listener, true);
    }
    keys.forget();
    pasted.forget();
}

fn send_paste_keys() {
    let Some(canvas) = canvas() else { return };
    let mac = window()
        .navigator()
        .platform()
        .is_ok_and(|platform| platform.starts_with("Mac"));
    let keys = web_sys::KeyboardEventInit::new();
    keys.set_key("v");
    keys.set_code("KeyV");
    keys.set_ctrl_key(!mac);
    keys.set_meta_key(mac);
    SENDING.set(true);
    for kind in ["keydown", "keyup"] {
        if let Ok(event) = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(kind, &keys) {
            let _ = canvas.dispatch_event(&event);
        }
    }
    SENDING.set(false);
}

pub(crate) struct SystemClipboard;

impl SystemClipboard {
    pub(crate) fn new() -> Self {
        Self
    }
}

impl TextClipboard for SystemClipboard {
    fn read(&self) -> Option<String> {
        Some(text()).filter(|text| !text.is_empty())
    }

    fn write(&self, value: &str) {
        set_text(value);
    }
}
