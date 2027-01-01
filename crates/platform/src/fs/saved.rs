//! Files that outlive the page: what is under `/saved`, in the browser's
//! IndexedDB.

use std::cell::RefCell;
use std::time::Duration;

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_time::Instant;

use super::memory::{Change, not_kept, put, put_dir, take_changes};

const KEPT: &str = "/saved";
const FILES: &str = "files";

const FOLDER: &str = "folder";

const EVERY: Duration = Duration::from_secs(1);

const AGAIN: Duration = Duration::from_secs(10);

struct Saves {
    database: web_sys::IdbDatabase,
    written: Instant,
}

thread_local! {
    static SAVES: RefCell<Option<Saves>> = const { RefCell::new(None) };

    static REFUSED: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn refused() -> Option<String> {
    REFUSED.with_borrow(Clone::clone)
}

fn say(error: &JsValue) -> String {
    match error.dyn_ref::<web_sys::DomException>() {
        Some(error) => error.message(),
        None => format!("{error:?}"),
    }
}

async fn done(request: &web_sys::IdbRequest) -> Result<JsValue, String> {
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    });
    match JsFuture::from(promise).await {
        Ok(_) => request.result().map_err(|error| say(&error)),
        Err(_) => Err(match request.error() {
            Ok(Some(error)) => error.message(),
            _ => "the browser refused".to_owned(),
        }),
    }
}

pub async fn open_saves(name: &str) -> Result<(), String> {
    let factory = web_sys::window()
        .and_then(|window| window.indexed_db().ok().flatten())
        .ok_or("this page has no storage")?;
    let opening = factory
        .open_with_u32(name, 1)
        .map_err(|error| say(&error))?;
    let make = wasm_bindgen::closure::Closure::once({
        let opening = opening.clone();
        move || {
            if let Ok(database) = opening.result() {
                let database: web_sys::IdbDatabase = database.unchecked_into();
                let _ = database.create_object_store(FILES);
            }
        }
    });
    opening.set_onupgradeneeded(Some(make.as_ref().unchecked_ref()));
    let database: web_sys::IdbDatabase = done(&opening).await?.unchecked_into();
    let files = database
        .transaction_with_str(FILES)
        .and_then(|transaction| transaction.object_store(FILES))
        .map_err(|error| say(&error))?;
    let names = files.get_all_keys().map_err(|error| say(&error))?;
    let contents = files.get_all().map_err(|error| say(&error))?;
    let names = js_sys::Array::from(&done(&names).await?);
    let contents = js_sys::Array::from(&done(&contents).await?);
    for (name, bytes) in names.iter().zip(contents.iter()) {
        let Some(name) = name.as_string() else {
            continue;
        };
        let kept = match bytes.dyn_ref::<js_sys::Uint8Array>() {
            Some(bytes) => put(name, bytes.to_vec()),
            None => put_dir(name),
        };
        kept.map_err(|error| error.to_string())?;
    }
    SAVES.set(Some(Saves {
        database,
        written: Instant::now(),
    }));
    Ok(())
}

pub fn keep_changes(now: bool) {
    if let Some(writing) = write_changes(now) {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = writing.await;
        });
    }
}

pub async fn changes_kept() -> Result<(), String> {
    match write_changes(true) {
        Some(writing) => writing.await,
        None => Ok(()),
    }
}

fn write_changes(now: bool) -> Option<impl Future<Output = Result<(), String>> + 'static> {
    let (writing, paths) = SAVES.with_borrow_mut(|saves| {
        let saves = saves.as_mut()?;
        let refused = REFUSED.with_borrow(Option::is_some);
        if !now && saves.written.elapsed() < if refused { AGAIN } else { EVERY } {
            return None;
        }
        saves.written = Instant::now();
        let changes = take_changes(KEPT);
        if changes.is_empty() && !now {
            return None;
        }
        let writing = write(&saves.database, &changes).map_err(|error| say(&error));
        let paths = changes.iter().map(|change| change.path().to_owned());
        Some((writing, paths.collect::<Vec<_>>()))
    })?;
    Some(async move {
        let kept = match writing {
            Ok((writing, ended)) => JsFuture::from(ended).await.map(drop).map_err(|_| {
                let error = writing.error();
                error.map_or_else(|| "it stopped writing".into(), |error| error.message())
            }),
            Err(why) => Err(why),
        };
        match &kept {
            Ok(()) => REFUSED.set(None),
            Err(why) => {
                not_kept(paths);
                REFUSED.set(Some(why.clone()));
            }
        }
        kept
    })
}

fn write(
    database: &web_sys::IdbDatabase,
    changes: &[Change],
) -> Result<(web_sys::IdbTransaction, js_sys::Promise), JsValue> {
    let writing =
        database.transaction_with_str_and_mode(FILES, web_sys::IdbTransactionMode::Readwrite)?;
    let files = writing.object_store(FILES)?;
    for change in changes {
        let name = change.path().to_string_lossy().as_ref().into();
        let asked = match change {
            Change::Written(_, bytes) => {
                files.put_with_key(&js_sys::Uint8Array::from(bytes.as_slice()), &name)
            }
            Change::Made(_) => files.put_with_key(&FOLDER.into(), &name),
            Change::Removed(_) => files.delete(&name),
        };
        if let Err(error) = asked {
            let _ = writing.abort();
            return Err(error);
        }
    }
    let ended = js_sys::Promise::new(&mut |kept, stopped| {
        writing.set_oncomplete(Some(&kept));
        writing.set_onabort(Some(&stopped));
    });
    Ok((writing, ended))
}
