use std::path::Path;

use asterune_engine::shaders::project::{self, Standing};
use serde_json::{Value, json};

use crate::project::application;

pub(crate) fn rendering_state(root: &Path) -> Value {
    let manifest = application::read(root).ok();
    let built: Vec<String> = manifest
        .as_ref()
        .map(|manifest| {
            manifest
                .runtime
                .modules_for(Some(asterune_build::Target::Client))
                .iter()
                .map(|module| module.id().to_owned())
                .collect()
        })
        .unwrap_or_default();
    let passes: Vec<Value> = asterune_engine::frame_passes()
        .into_iter()
        .map(|pass| {
            json!({
                "id": pass.id,
                "label": pass.label,
                "reads": pass.reads,
                "writes": pass.writes,
                "stage": pass.stage,
                "module": pass.module,
                "inBuild": pass.module.is_none_or(|module| built.iter().any(|id| id == module)),
                "replaceable": pass.replaceable,
            })
        })
        .collect();
    let shaders = manifest
        .as_ref()
        .map(|manifest| manifest.runtime.shaders.clone())
        .unwrap_or_default();
    let overrides: Vec<Value> = shaders
        .iter()
        .map(|(id, file)| {
            let (standing, sdk) = match project::standing(root, id, file) {
                Ok(Standing::Current) => ("current", None),
                Ok(Standing::UpstreamChanged { base, .. }) => ("upstream", Some(base.sdk)),
                Ok(Standing::Unrecorded) => ("unrecorded", None),
                Ok(Standing::Gone) => ("gone", None),
                Err(_) => ("missing", None),
            };
            json!({ "id": id, "file": file, "standing": standing, "sdk": sdk })
        })
        .collect();
    let builtins: Vec<String> = asterune_engine::shaders::builtins()
        .iter()
        .map(|(id, _)| project::full(id))
        .filter(|id| !shaders.contains_key(id))
        .collect();
    json!({
        "passes": passes,
        "overrides": overrides,
        "builtins": builtins,
    })
}

pub(crate) fn shader_action(root: &Path, action: &str, id: &str) -> Result<Value, String> {
    let id = project::full(id);
    let mut manifest = application::read(root).map_err(|error| format!("{error:#}"))?;
    let failed = |error: anyhow::Error| format!("{error:#}");
    match action {
        "override" => {
            if manifest.runtime.shaders.contains_key(&id) {
                return Err(format!("{id} is already overridden"));
            }
            let file =
                project::create_override(root, &id, &manifest.runtime.sdk).map_err(failed)?;
            manifest.runtime.shaders.insert(id, file.clone());
            application::write(root, &manifest).map_err(failed)?;
            Ok(json!({ "file": file }))
        }
        "remove" => {
            if manifest.runtime.shaders.remove(&id).is_none() {
                return Err(format!("{id} is not overridden"));
            }
            project::forget_base(root, &id).map_err(failed)?;
            application::write(root, &manifest).map_err(failed)?;
            Ok(json!(true))
        }
        "rebase" => {
            project::rebase(root, &id, &manifest.runtime.sdk).map_err(failed)?;
            Ok(json!(true))
        }
        "compare" => {
            let file = manifest
                .runtime
                .shaders
                .get(&id)
                .ok_or_else(|| format!("{id} is not overridden"))?;
            let text = match project::standing(root, &id, file).map_err(failed)? {
                Standing::UpstreamChanged {
                    base_text: Some(base),
                    upstream,
                    ours,
                    ..
                } => project::three_way(&base, &upstream, &ours),
                Standing::UpstreamChanged { upstream, ours, .. } => {
                    project::diff(&upstream, &ours, 2)
                }
                Standing::Current | Standing::Unrecorded => {
                    let upstream = asterune_engine::shaders::builtin(&id).unwrap_or_default();
                    let ours = asterune_platform::fs::read_to_string(root.join(file))
                        .map_err(|error| error.to_string())?;
                    format!(
                        "--- the built-in → the project's file\n{}",
                        project::diff(upstream, &ours, 2)
                    )
                }
                Standing::Gone => format!("{id}: this engine has no such built-in"),
            };
            Ok(json!({ "text": text }))
        }
        other => Err(format!("unknown shader action {other:?}")),
    }
}
