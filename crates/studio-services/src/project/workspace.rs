use std::path::Path;

use anyhow::Result;
use asterune_astra_project::discover::DERIVED_PACKAGES;
use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::layout::{self, SceneFiles};
use serde_json::json;

const ASTRA_EXTENSION: &str = "asterune.astra";

fn still_there(root: &Path) -> bool {
    asterune_platform::fs::is_file(root.join(layout::MANIFEST_FILE))
}

fn write_if_changed(root: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    if !still_there(root) || asterune_platform::fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent)?;
    }
    asterune_fs::atomic::Options::default()
        .sync(false)
        .write(path, bytes)?;
    Ok(())
}

pub fn scaffold(root: &Path) -> Result<()> {
    let derived = root.join(DERIVED_PACKAGES);
    let mut kept = std::collections::HashSet::new();
    for package in asterune_game_core::scripting::ASTERUNE_PACKAGES {
        let dir = derived.join(package.name);
        write_if_changed(root, &dir.join("package.json"), package.manifest.as_bytes())?;
        for (file, source) in package.files() {
            write_if_changed(root, &dir.join(file), source.as_bytes())?;
        }
        kept.insert(dir);
    }
    for scope in asterune_platform::fs::read_dir(&derived)
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = scope.path();
        if !asterune_platform::fs::is_dir(&path)
            || !scope.file_name().to_string_lossy().starts_with('@')
        {
            let _ = asterune_platform::fs::remove_file(&path)
                .or_else(|_| asterune_platform::fs::remove_dir_all(&path));
            continue;
        }
        for package in asterune_platform::fs::read_dir(&path)
            .into_iter()
            .flatten()
            .flatten()
        {
            if !kept.contains(&package.path()) {
                let _ = asterune_platform::fs::remove_dir_all(package.path());
            }
        }
    }
    let extensions = root.join(".vscode/extensions.json");
    if !asterune_platform::fs::exists(&extensions) {
        let recommended = json!({ "recommendations": [ASTRA_EXTENSION] });
        write_if_changed(
            root,
            &extensions,
            (serde_json::to_string_pretty(&recommended)? + "\n").as_bytes(),
        )?;
    }
    Ok(())
}

const SOURCEMAP_IN_BACKGROUND: usize = 50_000;

pub fn write_sourcemap(
    root: &Path,
    name: &str,
    arena: InstanceArena,
    data_model: InstanceId,
    files: SceneFiles,
) {
    if arena.len() <= SOURCEMAP_IN_BACKGROUND {
        if let Err(error) =
            layout::check::write_sourcemap_of(root, name, &arena, data_model, &files)
        {
            tracing::warn!(%error, "Failed to write sourcemap.json");
        }
        return;
    }
    let (root, name) = (root.to_path_buf(), name.to_owned());
    asterune_game_core::blobs::background(move || {
        if !still_there(&root) {
            return;
        }
        if let Err(error) =
            layout::check::write_sourcemap_of(&root, &name, &arena, data_model, &files)
        {
            tracing::warn!(%error, "Failed to write sourcemap.json");
        }
    });
}
