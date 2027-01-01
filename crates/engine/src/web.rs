use std::cell::Cell;
use std::time::Duration;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};
use winit::platform::web::WindowAttributesExtWebSys;
use winit::window::WindowAttributes;

pub(crate) mod clipboard;
pub mod files;
pub mod frame;
#[cfg(feature = "net-udp")]
pub(crate) mod received;
pub(crate) mod system;

pub use crate::render::open_page_device;

#[wasm_bindgen(module = "/src/web/sound.js")]
extern "C" {
    #[wasm_bindgen(js_name = startSoundOnInput)]
    fn start_sound_on_input();
}

#[wasm_bindgen(module = "/src/web/claim.js")]
extern "C" {
    #[wasm_bindgen(js_name = claim)]
    async fn claim_name(name: &str) -> JsValue;
}

thread_local! {
    static DRAWING: Cell<bool> = const { Cell::new(false) };

    static REFUSAL_SAID: Cell<bool> = const { Cell::new(false) };

    static AT_END: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
}

pub fn at_end(then: impl FnOnce() + 'static) {
    AT_END.set(Some(Box::new(then)));
}

pub(crate) fn ended(error: Option<anyhow::Error>) {
    if let Some(error) = error {
        return tell_failure(&error);
    }
    match AT_END.take() {
        Some(then) => then(),
        None => tell("asterune:ended", &[]),
    }
}

const CANVAS: &str = "asterune";

const CATCH_UP: Duration = Duration::from_millis(3);
const CATCH_UP_BEFORE: Duration = Duration::from_millis(12);
const LARGEST_FONT: u64 = 16 << 20;
const FONT_AGAIN: Duration = Duration::from_secs(5);

fn window() -> web_sys::Window {
    web_sys::window().expect("the game runs in a window")
}

fn canvas() -> Option<web_sys::HtmlCanvasElement> {
    let found = window().document()?.get_element_by_id(CANVAS)?;
    found.dyn_into().ok()
}

pub fn start() {
    std::panic::set_hook(Box::new(|panic| {
        let said = js_sys::Error::new(&panic.to_string());
        web_sys::console::error_1(&said);
    }));
    wasm_bindgen::handler::set_on_abort(|| {
        let why =
            JsValue::from("The game stopped unexpectedly. Reload the page to start it again.");
        tell("asterune:failed", &[("why", why)]);
    });
    asterune_platform::pool::shared();
    crate::render::page_pipelines::compile_aside();
    start_sound_on_input();
    clipboard::listen();
    let leaving = Closure::<dyn FnMut()>::new(|| asterune_platform::fs::web::keep_changes(true));
    let _ = window().add_event_listener_with_callback("pagehide", leaving.as_ref().unchecked_ref());
    leaving.forget();
}

pub fn spawn(work: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(work);
}

pub async fn both<A, B>(one: impl Future<Output = A>, other: impl Future<Output = B>) -> (A, B) {
    futures_util::future::join(one, other).await
}

pub async fn every<W: Future>(work: impl IntoIterator<Item = W>) -> Vec<W::Output> {
    futures_util::future::join_all(work).await
}

pub async fn claim(name: &str) -> bool {
    claim_name(name).await.is_truthy()
}

pub fn attribute(name: &str) -> Option<String> {
    canvas()?
        .get_attribute(name)
        .filter(|value| !value.is_empty())
}

pub fn visitor_name() -> String {
    const KEPT: &str = "asterune.visitor";
    let storage = web_sys::window().and_then(|window| window.local_storage().ok().flatten());
    if let Some(name) = storage
        .as_ref()
        .and_then(|storage| storage.get_item(KEPT).ok().flatten())
    {
        return name;
    }
    let name = format!("Player{:06}", (js_sys::Math::random() * 1e6) as u32);
    if let Some(storage) = storage {
        let _ = storage.set_item(KEPT, &name);
    }
    name
}

pub(crate) fn open_link(url: &str) -> Result<(), String> {
    window()
        .open_with_url_and_target_and_features(url, "_blank", "noopener")
        .map(drop)
        .map_err(|error| format!("the browser did not open it: {error:?}"))
}

pub fn asked(name: &str) -> Option<String> {
    let query = window().location().search().ok()?;
    web_sys::UrlSearchParams::new_with_str(&query)
        .ok()?
        .get(name)
}

fn address(query: &str) -> String {
    let path = window().location().pathname().unwrap_or_default();
    if query.is_empty() {
        path
    } else {
        format!("{path}?{query}")
    }
}

pub fn note_address(query: &str) {
    if let Ok(history) = window().history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&address(query)));
    }
}

pub fn load_again(query: &str) {
    let address = address(query);
    spawn(async move {
        while let Err(why) = asterune_platform::fs::web::changes_kept().await {
            let question = format!(
                "The browser could not store your latest changes: {why}\n\n\
                 Choose OK to try again, or Cancel to go on without them."
            );
            if !window().confirm_with_message(&question).unwrap_or(false) {
                break;
            }
        }
        let _ = window().location().assign(&address);
    });
}

pub async fn download(url: &str, most: u64) -> Result<Vec<u8>, String> {
    let progress = |loaded: u64, total: Option<u64>| {
        let mut facts = vec![
            ("part", JsValue::from("game")),
            ("loaded", JsValue::from(loaded as f64)),
        ];
        facts.extend(total.map(|total| ("total", JsValue::from(total as f64))));
        tell("asterune:progress", &facts);
    };
    asterune_http::page::download(url, most, progress)
        .await
        .map_err(|error| error.why)
}

pub fn tell(event: &str, facts: &[(&str, JsValue)]) {
    let detail = js_sys::Object::new();
    for (name, value) in facts {
        let _ = js_sys::Reflect::set(&detail, &(*name).into(), value);
    }
    let options = web_sys::CustomEventInit::new();
    options.set_detail(&detail);
    options.set_bubbles(true);
    if let Some(canvas) = canvas()
        && let Ok(event) = web_sys::CustomEvent::new_with_event_init_dict(event, &options)
    {
        let _ = canvas.dispatch_event(&event);
    }
}

pub(crate) fn in_page(mut attributes: WindowAttributes) -> WindowAttributes {
    attributes.inner_size = None;
    attributes
        .with_canvas(canvas())
        .with_prevent_default(true)
        .with_focusable(true)
}

pub(crate) fn input_devices() -> asterune_game_core::InputDevices {
    let fine = window()
        .match_media("(any-pointer: fine)")
        .is_ok_and(|query| query.is_some_and(|query| query.matches()));
    asterune_game_core::InputDevices {
        ten_foot: false,
        touch: window().navigator().max_touch_points() > 0,
        keyboard: fine,
        mouse: fine,
    }
}

pub(crate) fn ready_to_draw() -> bool {
    use crate::render::page_pipelines::{asked, compiled};
    if DRAWING.get() {
        return true;
    }
    let (loaded, total) = (compiled(), asked());
    let facts = [
        ("part", JsValue::from("graphics")),
        ("loaded", JsValue::from(loaded)),
        ("total", JsValue::from(total)),
    ];
    tell("asterune:progress", &facts);
    if loaded == total {
        DRAWING.set(true);
        tell("asterune:started", &[]);
    }
    loaded == total
}

pub(crate) fn between_frames() {
    let budget = if DRAWING.get() {
        CATCH_UP
    } else {
        CATCH_UP_BEFORE
    };
    asterune_platform::thread::catch_up(budget);
    asterune_platform::pool::catch_up(budget);
    asterune_platform::fs::web::keep_changes(false);
    if let Some(why) = REFUSAL_SAID.with(newly_refused) {
        tracing::error!("The browser refused to keep what is saved, and is asked again: {why}");
    }
    asterune_platform::fs::web::hand_over();
    files::offer_downloads();
    fetch_fonts();
}

pub fn newly_refused(said: &Cell<bool>) -> Option<String> {
    let refused = asterune_platform::fs::web::refused();
    let said = said.replace(refused.is_some());
    refused.filter(|_| !said)
}

fn fetch_fonts() {
    for (font, file) in asterune_text::page_fonts::wanted() {
        let folder = attribute("data-fonts").unwrap_or_else(|| "player/fonts/".into());
        spawn(async move {
            let url = format!("{folder}{file}");
            let mut wait = FONT_AGAIN;
            loop {
                let packed = asterune_http::page::download(&url, LARGEST_FONT, |_, _| {}).await;
                let set = packed
                    .map_err(|error| error.why)
                    .and_then(|packed| asterune_text::page_fonts::arrived(font, &packed));
                let Err(why) = set else { return };
                tracing::warn!("The font {url} could not be loaded: {why}");
                asterune_http::page::sleep(wait).await;
                wait *= 2;
            }
        });
    }
}

pub fn tell_failure(error: &anyhow::Error) {
    let why = format!("{error:#}");
    web_sys::console::error_1(&why.as_str().into());
    tell("asterune:failed", &[("why", why.into())]);
    if frame::given("run").is_some() {
        frame::over(Some(&format!("{error:#}")));
    }
}
