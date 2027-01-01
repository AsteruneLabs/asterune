use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use asterune_build::Runtime;
use asterune_game_core::layout::MANIFEST_FILE;
use asterune_game_core::live_settings::{self, SessionInfo};

pub fn find_root() -> PathBuf {
    let here = PathBuf::from(".");
    let Ok(start) = std::env::current_dir() else {
        return here;
    };
    for dir in start.ancestors() {
        if dir.join(MANIFEST_FILE).is_file() {
            return if dir == start {
                here
            } else {
                dir.to_path_buf()
            };
        }
    }
    here
}

pub fn is_project(dir: &Path) -> bool {
    dir.join(MANIFEST_FILE).is_file()
}

pub fn manifest_json(dir: &Path) -> Result<serde_json::Value> {
    let path = dir.join(MANIFEST_FILE);
    let bytes = std::fs::read(&path).with_context(|| {
        if dir.is_dir() {
            format!(
                "{} is not an Asterune game (no {MANIFEST_FILE}): `asterune new` makes one",
                shown(dir)
            )
        } else {
            format!("{} does not exist", shown(dir))
        }
    })?;
    serde_json::from_slice(&bytes).with_context(|| path.display().to_string())
}

pub fn runtime_in(path: &Path, json: &serde_json::Value) -> Result<Runtime> {
    let runtime = json.get("runtime").ok_or_else(|| {
        anyhow!(
            "{} {}",
            path.display(),
            asterune_build::runtime::missing_message()
        )
    })?;
    serde_json::from_value(runtime.clone()).with_context(|| format!("{}: runtime", path.display()))
}

pub fn manifest(dir: &Path) -> Result<(PathBuf, serde_json::Value, Runtime)> {
    let json = manifest_json(dir)?;
    let path = dir.join(MANIFEST_FILE);
    let runtime = runtime_in(&path, &json)?;
    Ok((path, json, runtime))
}

pub fn runtime_of(dir: &Path) -> Result<Runtime> {
    manifest(dir).map(|(_, _, runtime)| runtime)
}

pub fn is_rust_game(dir: &Path) -> bool {
    manifest_json(dir).is_ok_and(|manifest| manifest["runtime"]["language"] == "rust")
}

pub fn run_dir(root: &Path) -> PathBuf {
    root.join(asterune_game_core::blobs::PRIVATE_DIRECTORY)
        .join("run")
}

pub fn name(dir: &Path) -> String {
    manifest_json(dir)
        .ok()
        .and_then(|manifest| manifest["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| {
            asterune_fs::canonicalize(dir)
                .ok()
                .and_then(|dir| {
                    dir.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "the game".to_owned())
        })
}

pub fn sessions(dir: &Path) -> Vec<SessionInfo> {
    let root = asterune_fs::canonicalize(dir).ok();
    live_settings::sessions()
        .into_iter()
        .filter(|session| match (&session.project, &root) {
            (Some(project), Some(root)) => {
                asterune_fs::canonicalize(project).ok().as_ref() == Some(root)
            }
            _ => true,
        })
        .collect()
}

fn under_home(path: &Path) -> Option<String> {
    let home = std::env::home_dir().filter(|home| !home.as_os_str().is_empty())?;
    let relative = path.strip_prefix(home).ok()?;
    Some(format!(
        "~{}{}",
        std::path::MAIN_SEPARATOR,
        relative.display()
    ))
}

pub fn shown_full(path: &Path) -> String {
    let path = asterune_fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    under_home(&path).unwrap_or_else(|| path.display().to_string())
}

pub fn shown(path: &Path) -> String {
    if path == Path::new(".") {
        return ".".into();
    }
    if let Ok(here) = std::env::current_dir()
        && let Ok(relative) = path.strip_prefix(&here)
    {
        let text = relative.display().to_string();
        return if text.is_empty() { ".".into() } else { text };
    }
    under_home(path).unwrap_or_else(|| path.display().to_string())
}
