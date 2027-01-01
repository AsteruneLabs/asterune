use std::path::Path;

use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::files::{contents_of, file_payload};
use super::method::AssetMethod as Method;
use crate::host::StudioHost;
use crate::library::{self, Conflict};

impl StudioHost {
    pub(super) fn plugin_asset(
        &self,
        plugin: &str,
        method: Method,
        payload: &Value,
    ) -> Result<Value, String> {
        match method {
            Method::List => Ok(self.plugin_assets(payload)),
            Method::Read => {
                let path = payload.text("path").ok_or("Asset path required")?;
                let root = library::root(&self.project.borrow());
                let listed = library::list(&root)
                    .assets
                    .into_iter()
                    .any(|asset| asset.path == path);
                if !listed {
                    return Err(format!("Asset not found in this project: {path}"));
                }
                file_payload(&root.join(path))
            }
            Method::Import => self.plugin_import_asset(plugin, payload),
        }
    }

    fn plugin_assets(&self, payload: &Value) -> Value {
        let root = library::root(&self.project.borrow());
        let kind = payload.text("kind");
        let folder = payload
            .text("folder")
            .map(|folder| folder.trim_matches('/'));
        let listing = library::list(&root);
        Value::Array(
            listing
                .assets
                .iter()
                .filter(|asset| {
                    kind.is_none_or(|kind| {
                        serde_json::to_value(asset.kind)
                            .ok()
                            .and_then(|value| value.as_str().map(str::to_owned))
                            .is_some_and(|name| name.eq_ignore_ascii_case(kind))
                    })
                })
                .filter(|asset| {
                    folder.is_none_or(|folder| asset.folder.trim_matches('/') == folder)
                })
                .map(|asset| {
                    json!({
                        "path": asset.path,
                        "name": asset.name,
                        "kind": asset.kind,
                        "folder": asset.folder,
                        "contentId": asset.content_id,
                        "bytes": asset.bytes,
                        "width": asset.width,
                        "height": asset.height,
                    })
                })
                .collect(),
        )
    }

    fn plugin_import_asset(&self, plugin: &str, payload: &Value) -> Result<Value, String> {
        let name = payload
            .text("name")
            .ok_or("Enter a filename with an extension (e.g. Rock.png)")?;
        let extension = Path::new(name)
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .ok_or_else(|| {
                format!("Add a file extension to {name} so Studio can identify the asset type")
            })?;
        let stem = Path::new(name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = contents_of(payload)?;
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let staging = asterune_platform::fs::temp_dir().join(format!(
            "asterune-plugin-asset-{}-{}.{extension}",
            asterune_platform::process_id(),
            SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        asterune_platform::fs::write(&staging, &bytes).map_err(|error| error.to_string())?;
        let prepared = library::prepare(&staging);
        let _ = asterune_platform::fs::remove_file(&staging);
        let mut prepared = prepared.map_err(|error| format!("{name}: {error:#}"))?;
        prepared.source = format!("plugin {plugin}");
        let folder: Vec<String> = payload
            .text("folder")
            .map(|folder| {
                folder
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let conflict = if payload.flag("replace") {
            Conflict::Replace
        } else {
            Conflict::KeepBoth
        };
        let root = library::root(&self.project.borrow());
        let imported = library::write(&root, &prepared, &folder, Some(&stem), conflict)
            .map_err(|error| format!("{error:#}"))?;
        Ok(json!({
            "path": imported.path.relative(),
            "contentId": imported.path.content_id(),
            "replaced": imported.replaced,
        }))
    }
}
