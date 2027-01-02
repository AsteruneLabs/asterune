use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub use asterune_render::screenshots::{
    Pixels, encode_png, request_screenshot, request_view_picture,
};

static EXIT: AtomicBool = AtomicBool::new(false);
static FPS: AtomicU32 = AtomicU32::new(0);
static FRAME_MS: AtomicU32 = AtomicU32::new(0);

pub fn request_exit() {
    EXIT.store(true, Ordering::SeqCst);
}

pub(crate) fn exit_requested() -> bool {
    EXIT.swap(false, Ordering::SeqCst)
}

pub fn frame_stats() -> (f32, f32) {
    (
        f32::from_bits(FPS.load(Ordering::Relaxed)),
        f32::from_bits(FRAME_MS.load(Ordering::Relaxed)),
    )
}

pub(crate) fn note_frame(seconds: f32) {
    if !(seconds > 0.0 && seconds.is_finite()) {
        return;
    }
    let previous = f32::from_bits(FRAME_MS.load(Ordering::Relaxed));
    let ms = seconds * 1000.0;
    let smoothed = if previous > 0.0 {
        previous + (ms - previous) * 0.1
    } else {
        ms
    };
    FRAME_MS.store(smoothed.to_bits(), Ordering::Relaxed);
    FPS.store((1000.0 / smoothed.max(0.001)).to_bits(), Ordering::Relaxed);
}

type KeyboardHandler = Box<dyn Fn(bool) + Send>;

static KEYBOARD: Mutex<Option<KeyboardHandler>> = Mutex::new(None);
static TYPED: Mutex<Vec<Typed>> = Mutex::new(Vec::new());
static KEYBOARD_HEIGHT: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Composing(String),
    Commit(String),
    Key(EditKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Backspace,
    Delete,
    Enter,
}

pub fn on_keyboard(handler: impl Fn(bool) + Send + 'static) {
    if let Ok(mut slot) = KEYBOARD.lock() {
        *slot = Some(Box::new(handler));
    }
}

pub(crate) fn want_keyboard(shown: bool) {
    if let Ok(slot) = KEYBOARD.lock()
        && let Some(handler) = slot.as_ref()
    {
        handler(shown);
    }
}

pub fn type_text(typed: Typed) {
    if let Ok(mut queue) = TYPED.lock() {
        queue.push(typed);
    }
}

pub fn set_keyboard_height(pixels: u32) {
    KEYBOARD_HEIGHT.store(pixels, Ordering::Relaxed);
}

pub(crate) fn keyboard_height() -> u32 {
    KEYBOARD_HEIGHT.load(Ordering::Relaxed)
}

pub(crate) fn take_typed() -> Vec<Typed> {
    TYPED
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}
