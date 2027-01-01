use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

use super::memory::{self, Change, Metadata};
use crate::time::UNIX_EPOCH;

#[wasm_bindgen(module = "/src/fs/shared.js")]
extern "C" {
    fn offer(look: &JsValue, read: &JsValue, list: &JsValue, write: &JsValue, remove: &JsValue);
    #[wasm_bindgen(js_name = borrow)]
    fn borrow_files() -> bool;
    fn look(path: &str) -> JsValue;
    fn read(path: &str) -> JsValue;
    fn list(path: &str) -> JsValue;
    fn write(path: &str, bytes: &[u8]);
    fn remove(path: &str);
}

thread_local! {
    static BORROWED: Cell<bool> = const { Cell::new(false) };
}

pub fn share() {
    let look = Closure::<dyn Fn(String) -> JsValue>::new(|path: String| {
        memory::metadata(path).map_or(JsValue::UNDEFINED, |found| told(&found))
    });
    let read = Closure::<dyn Fn(String) -> JsValue>::new(|path: String| {
        memory::read(path).map_or(JsValue::UNDEFINED, |bytes| {
            js_sys::Uint8Array::from(bytes.as_slice()).into()
        })
    });
    let list = Closure::<dyn Fn(String) -> JsValue>::new(|path: String| {
        let Ok(entries) = memory::read_dir(path) else {
            return JsValue::UNDEFINED;
        };
        entries
            .flatten()
            .map(|entry| JsValue::from(entry.file_name().to_string_lossy().as_ref()))
            .collect::<js_sys::Array>()
            .into()
    });
    let write = Closure::<dyn Fn(String, js_sys::Uint8Array)>::new(
        |path: String, bytes: js_sys::Uint8Array| {
            let _ = memory::put(path, bytes.to_vec());
        },
    );
    let remove = Closure::<dyn Fn(String)>::new(|path: String| {
        let _ = memory::remove_file(path);
    });
    offer(
        look.as_ref(),
        read.as_ref(),
        list.as_ref(),
        write.as_ref(),
        remove.as_ref(),
    );
    look.forget();
    read.forget();
    list.forget();
    write.forget();
    remove.forget();
}

pub fn borrow() -> bool {
    BORROWED.set(borrow_files());
    BORROWED.get()
}

pub fn hand_over() {
    if !BORROWED.get() {
        return;
    }
    for change in memory::take_changes(super::temp_dir()) {
        match change {
            Change::Written(path, bytes) => write(&path.to_string_lossy(), &bytes),
            Change::Removed(path) => remove(&path.to_string_lossy()),
            Change::Made(_) => {}
        }
    }
}

fn told(found: &Metadata) -> JsValue {
    let modified = found
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    js_sys::Array::of3(
        &found.is_dir().into(),
        &(found.len() as f64).into(),
        &modified.into(),
    )
    .into()
}

fn name(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(super) fn metadata(path: &Path) -> Option<Metadata> {
    if !BORROWED.get() {
        return None;
    }
    let told = look(&name(path));
    if told.is_undefined() {
        return None;
    }
    let told = js_sys::Array::from(&told);
    let modified = UNIX_EPOCH + Duration::from_secs_f64(told.get(2).as_f64()? / 1000.0);
    Some(Metadata::new(
        told.get(0).is_truthy(),
        told.get(1).as_f64()? as u64,
        modified,
    ))
}

pub(super) fn contents(path: &Path) -> Option<Vec<u8>> {
    if !BORROWED.get() {
        return None;
    }
    let bytes = read(&name(path));
    (!bytes.is_undefined()).then(|| js_sys::Uint8Array::new(&bytes).to_vec())
}

pub(super) fn names(path: &Path) -> Vec<PathBuf> {
    if !BORROWED.get() {
        return Vec::new();
    }
    let names = list(&name(path));
    if names.is_undefined() {
        return Vec::new();
    }
    js_sys::Array::from(&names)
        .iter()
        .filter_map(|name| name.as_string())
        .map(PathBuf::from)
        .collect()
}

pub(super) fn gone(path: &Path) {
    remove(&name(path));
}
