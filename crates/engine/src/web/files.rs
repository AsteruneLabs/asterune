use std::cell::{Cell, RefCell};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use asterune_platform::fs::web::{Change, take_changes, take_finished};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use super::window;

pub const DOWNLOADS: &str = "/downloads";

const CHOSEN: &str = "/chosen";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    File,
    Files,
    Folder,
}

type Chosen = Result<Vec<PathBuf>, String>;

pub fn choose(pick: Pick, extensions: &[String], answer: impl FnOnce(Chosen) + 'static) {
    if !just_used() {
        return answer(Err(
            "a browser asks for files only right after a click or a key press".into(),
        ));
    }
    match input(pick, extensions) {
        Ok(input) => ask(input, pick, Box::new(answer)),
        Err(error) => answer(Err(format!("the browser cannot ask for files: {error:?}"))),
    }
}

fn just_used() -> bool {
    let get = |from: &JsValue, name: &str| js_sys::Reflect::get(from, &name.into()).ok();
    get(&window().navigator(), "userActivation")
        .and_then(|activation| get(&activation, "isActive"))
        .is_none_or(|active| active != JsValue::FALSE)
}

pub fn place(name: &str) -> std::io::Result<PathBuf> {
    let folder = next_choice();
    asterune_platform::fs::create_dir_all(&folder)?;
    let name = Path::new(name).file_name().unwrap_or("download".as_ref());
    Ok(folder.join(name))
}

fn next_choice() -> PathBuf {
    thread_local! {
        static CHOICES: Cell<u32> = const { Cell::new(0) };
    }
    Path::new(CHOSEN).join(CHOICES.replace(CHOICES.get() + 1).to_string())
}

fn ask(input: web_sys::HtmlInputElement, pick: Pick, answer: Box<dyn FnOnce(Chosen)>) {
    let answer = Rc::new(Cell::new(Some(answer)));
    let settled: Rc<RefCell<Option<Closure<dyn FnMut()>>>> = Rc::default();
    let listener = Closure::<dyn FnMut()>::new({
        let (input, settled) = (input.clone(), Rc::clone(&settled));
        move || {
            let Some(answer) = answer.take() else { return };
            let settled = Rc::clone(&settled);
            let files = input.files();
            wasm_bindgen_futures::spawn_local(async move {
                let chosen = match files {
                    Some(files) => read(&files, pick).await,
                    None => Ok(Vec::new()),
                };
                answer(chosen);
                settled.take();
            });
        }
    });
    for event in ["change", "cancel"] {
        let _ = input.add_event_listener_with_callback(event, listener.as_ref().unchecked_ref());
    }
    *settled.borrow_mut() = Some(listener);
    input.click();
}

fn input(pick: Pick, extensions: &[String]) -> Result<web_sys::HtmlInputElement, JsValue> {
    let document = window().document().ok_or("the page has no document")?;
    let input: web_sys::HtmlInputElement = document.create_element("input")?.dyn_into()?;
    input.set_type("file");
    input.set_multiple(pick == Pick::Files);
    if pick == Pick::Folder {
        input.set_attribute("webkitdirectory", "")?;
    }
    let accept: Vec<String> = extensions.iter().map(|ext| format!(".{ext}")).collect();
    input.set_accept(&accept.join(","));
    Ok(input)
}

async fn read(files: &web_sys::FileList, pick: Pick) -> Chosen {
    let folder = next_choice();
    let mut found = Vec::new();
    for index in 0..files.length() {
        let Some(file) = files.get(index) else {
            continue;
        };
        let within = js_sys::Reflect::get(&file, &"webkitRelativePath".into())
            .ok()
            .and_then(|within| within.as_string())
            .filter(|within| !within.is_empty())
            .unwrap_or_else(|| file.name());
        let within = Path::new(&within);
        if !within
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            continue;
        }
        let bytes = JsFuture::from(file.array_buffer())
            .await
            .map_err(|error| format!("{}: {error:?}", file.name()))?;
        let bytes = js_sys::Uint8Array::new(&bytes).to_vec();
        asterune_platform::fs::web::put(folder.join(within), bytes)
            .map_err(|error| format!("{}: {error}", file.name()))?;
        let path = match (pick, within.components().next()) {
            (Pick::Folder, Some(top)) => folder.join(top),
            _ => folder.join(within),
        };
        if !found.contains(&path) {
            found.push(path);
        }
    }
    Ok(found)
}

pub(super) fn offer_downloads() {
    for (folder, stays) in [(DOWNLOADS, false), (CHOSEN, true)] {
        for change in take_finished(folder) {
            let Change::Written(path, bytes) = change else {
                continue;
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if let Err(error) = offer(&name, &bytes) {
                tracing::warn!("{name} could not be downloaded: {error:?}");
            }
            if !stays {
                let _ = asterune_platform::fs::remove_file(&path);
                take_changes(&path);
            }
        }
    }
}

fn offer(name: &str, bytes: &[u8]) -> Result<(), JsValue> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let document = window().document().ok_or("the page has no document")?;
    let link: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    link.set_href(&url);
    link.set_download(name);
    link.click();
    let done = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    window().set_timeout_with_callback_and_timeout_and_arguments_0(done.unchecked_ref(), 60_000)?;
    Ok(())
}
