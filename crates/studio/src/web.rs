use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use asterune_engine::web;
use asterune_platform::fs;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

use crate::home::launch::{self, Launch};

pub const PROJECTS: &str = "/saved/projects";
const STATE: &str = "/saved/studio";
const SETTINGS: &str = "/saved/studio.json";
const PACKAGES: &str = "/studio/packages";

pub(crate) mod export;
pub(crate) mod materials;

mod shipped {
    include!(concat!(env!("OUT_DIR"), "/page_files.rs"));
}

#[wasm_bindgen(module = "/src/web/unpacked.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn unpacked(url: &str) -> Result<JsValue, JsValue>;
}

#[wasm_bindgen(module = "/src/web/play.js")]
extern "C" {
    #[wasm_bindgen(js_name = shareProgram)]
    fn share_program(module: &JsValue);
}

const NOTICE: &str = "/saved/studio/notice";

const STORAGE: &str = "asterune-studio";

pub fn start() {
    web::start();
    web::spawn(async {
        if let Err(error) = open().await {
            web::tell_failure(&error);
        }
    });
}

async fn open() -> Result<()> {
    if web::asked("play").is_some() && web::frame::given("run").is_some() {
        return play().await;
    }
    if !web::claim(STORAGE).await {
        bail!("Studio is open in another tab. Close it and reload this page.");
    }
    let (device, storage) = web::both(web::open_page_device(), fs::web::open_saves(STORAGE)).await;
    device?;
    storage.map_err(|error| anyhow!("Studio cannot access browser storage: {error}"))?;
    asterune_env::page::set(asterune_env::STUDIO_STATE_DIR.name(), STATE);
    asterune_env::page::set(asterune_env::STUDIO_SETTINGS_PATH.name(), SETTINGS);
    asterune_env::page::set(asterune_env::BUNDLED_PACKAGES.name(), PACKAGES);
    asterune_env::page::set(asterune_env::MATERIAL_LIBRARY.name(), materials::FOLDER);
    asterune_env::page::set(asterune_env::PLAYER_TEMPLATES.name(), export::TEMPLATES);
    fs::web::share();
    share_program(&wasm_bindgen::module());
    for (path, bytes) in shipped::PACKAGES {
        fs::web::put(format!("{PACKAGES}/{path}"), bytes.to_vec())?;
    }
    fs::create_dir_all(PROJECTS)?;
    fs::create_dir_all(STATE)?;
    web::at_end(|| {
        if let Err(error) = launch::run_next() {
            web::tell_failure(&error);
        }
    });
    crate::cli::run(arguments().into_iter())
}

async fn play() -> Result<()> {
    if !fs::web::borrow() {
        bail!("Start this playtest from the Studio tab");
    }
    let given = |name| {
        web::frame::given(name).ok_or_else(|| anyhow!("Missing playtest data from Studio: {name}"))
    };
    let arguments: Vec<OsString> = serde_json::from_str::<Vec<String>>(&given("arguments")?)?
        .into_iter()
        .map(Into::into)
        .collect();
    let environment: BTreeMap<String, String> = serde_json::from_str(&given("environment")?)?;
    for (name, value) in environment {
        asterune_env::page::set(&name, &value);
    }
    asterune_env::page::set(asterune_env::BUNDLED_PACKAGES.name(), PACKAGES);
    asterune_env::page::set(asterune_env::MATERIAL_LIBRARY.name(), materials::FOLDER);
    asterune_env::page::set(asterune_env::STUDIO_SETTINGS_PATH.name(), SETTINGS);
    web::frame::join();
    web::open_page_device().await?;
    materials::follow();
    web::at_end(|| web::frame::over(None));
    crate::cli::run(arguments.into_iter())
}

fn arguments() -> Vec<OsString> {
    if let Some(project) = web::asked("project") {
        return launch::opening(&Path::new(PROJECTS).join(project));
    }
    if let Some(project) = web::asked("upgrade") {
        let path = Path::new(PROJECTS).join(project);
        return Launch::Upgrade { path }.arguments();
    }
    let mut arguments = vec!["home".into(), launch::NO_SPLASH.into()];
    if web::asked("new").is_some() {
        arguments.push("--new".into());
    }
    if let Ok(notice) = fs::read_to_string(NOTICE) {
        let _ = fs::remove_file(NOTICE);
        arguments.extend([launch::NOTICE.into(), notice.into()]);
    }
    arguments
}

pub(crate) fn keep_project(chosen: PathBuf) -> PathBuf {
    let name = chosen.file_name().unwrap_or_default().to_string_lossy();
    if crate::home::projects::kind_of(&chosen).is_none() {
        return chosen;
    }
    let kept = std::iter::once(name.to_string())
        .chain((2..).map(|number| format!("{name} {number}")))
        .map(|name| Path::new(PROJECTS).join(name))
        .find(|path| !fs::exists(path))
        .expect("a name that is free");
    match fs::rename(&chosen, &kept) {
        Ok(()) => kept,
        Err(error) => {
            tracing::warn!(
                "Could not move {} to the projects folder: {error}",
                chosen.display()
            );
            chosen
        }
    }
}

fn query(ask: &str, project: &Path) -> String {
    let name = project.strip_prefix(PROJECTS).unwrap_or(project);
    let name = String::from(js_sys::encode_uri_component(&name.to_string_lossy()));
    format!("{ask}={name}")
}

pub(crate) fn opened(project: &Path) {
    web::note_address(&query("project", project));
    materials::follow();
}

pub(crate) fn go(launch: &Launch) {
    match launch {
        Launch::Open { path } => web::load_again(&query("project", path)),
        Launch::Upgrade { path } => web::load_again(&query("upgrade", path)),
        Launch::Home {
            new_project,
            notice,
        } => {
            if let Some(notice) = notice {
                let _ = fs::write(NOTICE, notice);
            }
            web::load_again(if *new_project { "new" } else { "" });
        }
    }
}
