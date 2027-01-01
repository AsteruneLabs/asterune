use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::Path;

use asterune_engine::web;
use asterune_game_core::enums::material_id;
use asterune_game_core::materials::library;
use asterune_platform::fs;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

pub(super) const FOLDER: &str = "/studio/materials";
const FIGURES: &str = "~library.astmat";
const TOGETHER: usize = 8;
const LOOK_AGAIN: u32 = 100;
pub(super) const TRY_AGAIN: u32 = 10_000;

#[wasm_bindgen(module = "/src/web/materials.js")]
extern "C" {
    pub(super) async fn pause(ms: u32);
}

thread_local! {
    static FOLLOWED: Cell<bool> = const { Cell::new(false) };
    static PICTURED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    static EXPORTED: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
    static EXPORT_WAITS: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn follow() {
    if FOLLOWED.replace(true) {
        return;
    }
    web::spawn(async {
        let folder = web::attribute("data-materials").unwrap_or_else(|| "materials/".into());
        let mut warned = false;
        loop {
            let done = match PICTURED.with_borrow(Option::is_some) {
                false => begin(&folder).await,
                true => fetch_wanted(&folder).await,
            };
            if let Err(why) = &done
                && !std::mem::replace(&mut warned, true)
            {
                tracing::warn!("Failed to load material textures: {why:?}");
            }
            pause(if done.is_ok() { LOOK_AGAIN } else { TRY_AGAIN }).await;
        }
    });
}

async fn begin(folder: &str) -> Result<(), JsValue> {
    let names = super::unpacked(&format!("{folder}files.json")).await?;
    let names = serde_json::from_slice(&js_sys::Uint8Array::new(&names).to_vec())
        .map_err(|error| JsValue::from(error.to_string()))?;
    if !fs::is_file(Path::new(FOLDER).join(FIGURES)) {
        fetch(folder, FIGURES).await?;
        library::files_came();
    }
    PICTURED.set(Some(names));
    Ok(())
}

async fn fetch_wanted(folder: &str) -> Result<(), JsValue> {
    let wanted = missing(|name| material_id(name).is_some_and(library::is_wanted));
    let wanted = wanted.into_iter().take(TOGETHER);
    let came = web::every(wanted.map(async |name| fetch(folder, &file(&name)).await)).await;
    if came.iter().any(Result::is_ok) {
        library::files_came();
    }
    came.into_iter().collect()
}

async fn fetch(folder: &str, name: &str) -> Result<(), JsValue> {
    let pack = super::unpacked(&format!("{folder}{name}.gz")).await?;
    let bytes = js_sys::Uint8Array::new(&pack).to_vec();
    fs::web::put(Path::new(FOLDER).join(name), bytes)
        .map_err(|error| JsValue::from(error.to_string()))
}

fn file(name: &str) -> String {
    format!("{name}.astmat")
}

fn missing(asked: impl Fn(&str) -> bool) -> Vec<String> {
    let is_here = |name: &str| fs::is_file(Path::new(FOLDER).join(file(name)));
    PICTURED.with_borrow(|names| {
        let names = names.iter().flatten();
        names
            .filter(|name| asked(name) && !is_here(name))
            .cloned()
            .collect()
    })
}

pub(crate) fn export_needs(used: BTreeSet<&'static str>) {
    used.iter()
        .filter_map(|name| material_id(name))
        .for_each(library::want);
    EXPORTED.set(used);
}

pub(crate) fn export_waits() -> bool {
    let waits = PICTURED.with_borrow(Option::is_none)
        || EXPORTED.with_borrow(|used| !missing(|name| used.contains(name)).is_empty());
    EXPORT_WAITS.set(waits);
    waits
}

pub(crate) fn export_pictures_came() -> bool {
    EXPORT_WAITS.get() && !export_waits()
}
