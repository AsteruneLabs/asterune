use std::cell::Cell;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use asterune_engine::web;
use asterune_platform::fs;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

use super::materials::{TRY_AGAIN, pause};
use crate::export::{ExportTarget, archive};

pub(crate) const FOLDER: &str = "/tmp/export";
pub(super) const TEMPLATES: &str = "/studio/player-templates";

#[wasm_bindgen(module = "/src/web/unpacked.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = unpackedFolder)]
    async fn unpacked_folder(folder: &str) -> Result<JsValue, JsValue>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    Unasked,
    Coming,
    Here,
}

thread_local! {
    static PLAYER: Cell<Player> = const { Cell::new(Player::Unasked) };
    static CHANGED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn player_missing() -> Option<String> {
    match PLAYER.get() {
        Player::Here => return None,
        Player::Coming => {}
        Player::Unasked => {
            PLAYER.set(Player::Coming);
            web::spawn(async {
                let mut warned = false;
                while let Err(why) = fetch().await {
                    if !std::mem::replace(&mut warned, true) {
                        tracing::warn!("Failed to download the web player: {why:?}");
                    }
                    pause(TRY_AGAIN).await;
                }
                PLAYER.set(Player::Here);
                CHANGED.set(true);
            });
        }
    }
    Some(crate::i18n::tr!("export.messages.player_downloading"))
}

pub(crate) fn player_came() -> bool {
    CHANGED.take()
}

async fn fetch() -> Result<(), JsValue> {
    let folder = web::attribute("data-player").unwrap_or_else(|| "player/".into());
    let files = js_sys::Array::from(&unpacked_folder(&folder).await?);
    let into = Path::new(TEMPLATES).join(ExportTarget::Web.key());
    for file in files.iter() {
        let file = js_sys::Array::from(&file);
        let name = file.get(0).as_string().unwrap_or_default();
        let bytes = js_sys::Uint8Array::new(&file.get(1)).to_vec();
        fs::web::put(into.join(name), bytes).map_err(|error| JsValue::from(error.to_string()))?;
    }
    Ok(())
}

pub(crate) fn download(path: &Path) -> Result<()> {
    let is_site = |folder: &Path| fs::is_file(folder.join("index.html"));
    let path = if path == Path::new(FOLDER) {
        fs::read_dir(path)
            .ok()
            .and_then(|folders| {
                folders
                    .filter_map(|entry| Some(entry.ok()?.path()))
                    .find(|folder| is_site(folder))
            })
            .ok_or_else(|| anyhow!("Export a web build first"))?
    } else {
        path.to_owned()
    };
    let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
        bail!("{} has no name", path.display());
    };
    let downloads = Path::new(web::files::DOWNLOADS);
    fs::create_dir_all(downloads)?;
    if fs::is_file(&path) {
        fs::copy(&path, downloads.join(&*name))?;
        return Ok(());
    }
    let site = is_site(&path);
    let mut entries = archive::entries_under(&path, if site { "" } else { &*name })?;
    if !site {
        entries.extend(archive::empty_folders_under(&path, &name)?);
    }
    archive::write_zip(&downloads.join(format!("{name}.zip")), &entries)
}
