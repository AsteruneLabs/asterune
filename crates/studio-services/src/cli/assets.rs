use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::assets::{ASSETS_DIRECTORY, AssetKind, AssetPath, MaterialTuning};

use super::required_path;

pub fn assets(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    use crate::library;

    let project = required_path(args.next(), "project path")?;
    if !asterune_game_core::game::is_game_project(&project) {
        bail!(
            "{} is not a valid project (missing {})",
            project.display(),
            asterune_game_core::layout::MANIFEST_FILE
        );
    }
    let root = project.join(ASSETS_DIRECTORY);
    let verb = args
        .next()
        .and_then(|value| value.into_string().ok())
        .unwrap_or_else(|| "list".to_owned());
    let mut files: Vec<PathBuf> = Vec::new();
    let mut folder = String::new();
    let mut conflict = library::Conflict::KeepBoth;
    let mut dry_run = false;
    let mut kind: Option<String> = None;
    let mut base: Option<String> = None;
    let mut name: Option<String> = None;
    let mut maps = std::collections::BTreeMap::new();
    let mut tuning = MaterialTuning::default();
    while let Some(argument) = args.next().and_then(|value| value.into_string().ok()) {
        let mut value = || {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow!("{argument} requires a value"))
        };
        match argument.as_str() {
            "--folder" => folder = value()?,
            "--replace" => conflict = library::Conflict::Replace,
            "--dry-run" => dry_run = true,
            "--kind" => kind = Some(value()?),
            "--base" => base = Some(value()?),
            "--tiling" => tuning.tiling = value()?.parse()?,
            "--color" | "--normal" | "--roughness" | "--metalness" | "--occlusion" | "--height" => {
                let role = argument.trim_start_matches("--").to_owned();
                maps.insert(role, PathBuf::from(value()?));
            }
            flag if flag.starts_with("--") => bail!("unknown flag {flag:?}"),
            _ if verb == "material" && name.is_none() => name = Some(argument),
            _ => files.push(PathBuf::from(argument)),
        }
    }
    match verb.as_str() {
        "list" => {
            let listing = library::list(&root);
            for asset in &listing.assets {
                let kind_name = serde_json::to_value(asset.kind)?;
                if kind.as_deref().is_some_and(|wanted| kind_name != wanted) {
                    continue;
                }
                let detail = match (asset.width, asset.height, &asset.base) {
                    (Some(width), Some(height), _) => format!("{width}x{height}"),
                    (_, _, Some(base)) => base.clone(),
                    _ => format!("{} bytes", asset.bytes),
                };
                println!("{}\t{detail}", asset.content_id);
            }
            for (path, reason) in &listing.skipped {
                eprintln!("skipped {path}: {reason}");
            }
            if let Some(problem) = &listing.index_problem {
                eprintln!("Failed to read asset index: {}", problem.reason);
            }
        }
        "import" => {
            if files.is_empty() {
                bail!("expected at least one image, audio, .ies, or .cube file to import");
            }
            let mut failed = 0;
            for file in &files {
                match library::prepare(file).and_then(|prepared| {
                    for note in &prepared.notes {
                        eprintln!("{}: {note}", file.display());
                    }
                    let folder = library::home_folder(&root, prepared.kind, &folder);
                    if dry_run {
                        let folders: Vec<&str> = folder.iter().map(String::as_str).collect();
                        let path = AssetPath::new(
                            prepared.kind,
                            &folders,
                            &format!("{}.{}", prepared.suggested_name, prepared.extension),
                        )
                        .map_err(|error| anyhow!("{error}"))?;
                        Ok(format!(
                            "{} (dry run, {} bytes)",
                            path.content_id(),
                            prepared.bytes.len()
                        ))
                    } else {
                        library::write(&root, &prepared, &folder, None, conflict)
                            .map(|done| done.path.content_id())
                    }
                }) {
                    Ok(reference) => println!("{reference}"),
                    Err(error) => {
                        failed += 1;
                        eprintln!("{}: {error:#}", file.display());
                    }
                }
            }
            if failed > 0 {
                bail!("failed to import {failed} of {} files", files.len());
            }
        }
        "material" => {
            let mut prepared = std::collections::BTreeMap::new();
            for (role, source) in &maps {
                prepared.insert(
                    role.clone(),
                    library::prepare_map(source)
                        .with_context(|| format!("failed to prepare {role} map"))?,
                );
            }
            let request = library::MaterialRequest {
                name: name.ok_or_else(|| anyhow!("material name is required"))?,
                folder: library::home_folder(&root, AssetKind::Material, &folder),
                base: base
                    .ok_or_else(|| anyhow!("--base is required (must specify an Enum.Material)"))?,
                maps: prepared,
                tuning,
            };
            if dry_run {
                bail!(
                    "--dry-run is not supported for materials (materials require compilation to validate)"
                );
            }
            let done = library::import_material(&root, &request, conflict)?;
            for note in &done.notes {
                eprintln!("{note}");
            }
            println!("{}", done.path.content_id());
        }
        other => bail!("invalid assets command {other:?}: expected list, import, or material"),
    }
    Ok(())
}
