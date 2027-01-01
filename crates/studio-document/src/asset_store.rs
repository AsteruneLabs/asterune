use crate::text::{Policy, tr};
use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::assets::{self, AssetIndex, AssetKind, AssetPath, IndexEntry, sha256_hex};
use std::path::{Path, PathBuf};

pub fn check_folder<P: Policy>(folders: &[String]) -> Result<()> {
    if folders.len() > assets::MAX_FOLDER_DEPTH {
        bail!(
            "{}",
            tr!(
                P,
                "materials.messages.maximum_asset_folder_depth_value",
                value = assets::MAX_FOLDER_DEPTH
            )
        );
    }
    for folder in folders {
        assets::validate_name(folder).map_err(|error| anyhow!("{error}"))?;
    }
    Ok(())
}

pub fn ensure_folder<P: Policy>(root: &Path, folders: &[String]) -> Result<PathBuf> {
    check_folder::<P>(folders)?;
    let mut current = root.to_path_buf();
    let mut checks = vec![root.to_path_buf()];
    for folder in folders {
        current.push(folder);
        checks.push(current.clone());
    }
    for (depth, directory) in checks.iter().enumerate() {
        match asterune_platform::fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
                if depth > 0
                    && asterune_platform::fs::symlink_metadata(
                        directory.join(assets::MATERIAL_FILE),
                    )
                    .is_ok_and(|metadata| metadata.is_file())
                {
                    bail!(
                        "{}",
                        tr!(
                            P,
                            "materials.errors.directory_material_directory_cannot_contain_other_assets",
                            directory = directory.display().to_string()
                        )
                    );
                }
            }
            Ok(_) => bail!(
                "{}",
                tr!(
                    P,
                    "materials.errors.directory_not_plain_folder",
                    directory = directory.display().to_string()
                )
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                asterune_platform::fs::create_dir(directory).with_context(|| {
                    tr!(
                        P,
                        "materials.errors.failed_create_directory",
                        directory = directory.display().to_string()
                    )
                })?;
            }
            Err(error) => bail!(
                "{}",
                tr!(
                    P,
                    "materials.messages.directory_error",
                    directory = directory.display().to_string(),
                    error = error.to_string()
                )
            ),
        }
    }
    Ok(current)
}

pub fn import_model_textures<P: Policy>(
    root: &Path,
    plan: &asterune_mesh_import::ImportPlan,
) -> Result<()> {
    let textures: Vec<&asterune_mesh_import::texture::ImportedTexture> = plan
        .textures
        .iter()
        .chain(
            plan.environment
                .as_ref()
                .map(|environment| &environment.texture),
        )
        .collect();
    if textures.is_empty() {
        return Ok(());
    }
    ensure_folder::<P>(
        root,
        &[AssetKind::Image.directory().into(), "imported".into()],
    )?;
    let mut transaction = AssetIndex::begin(root).map_err(|e| anyhow!("{e}"))?;
    let mut created = Vec::new();
    let result = (|| -> Result<()> {
        for texture in textures {
            let path = AssetPath::parse(&texture.content_id).map_err(|e| anyhow!("{e}"))?;
            let destination = path.join(root);
            match asterune_platform::fs::symlink_metadata(&destination) {
                Ok(metadata) => {
                    if !metadata.is_file()
                        || sha256_hex(&asterune_platform::fs::read(&destination)?) != texture.sha256
                    {
                        bail!(
                            "imported texture asset {} has different contents",
                            destination.display()
                        );
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    P::write_asset(&destination, &texture.bytes).with_context(|| {
                        tr!(
                            P,
                            "materials.errors.failed_write_destination",
                            destination = destination.display().to_string()
                        )
                    })?;
                    created.push(destination);
                }
                Err(error) => return Err(error.into()),
            }
            let relative = path.relative();
            if !transaction.index().assets.contains_key(&relative) {
                transaction.index_mut().adopt(
                    relative,
                    IndexEntry {
                        source: texture.name.clone(),
                        remote: None,
                    },
                );
            }
        }
        transaction.commit().map_err(|e| anyhow!("{e}"))
    })();
    if result.is_err() {
        for file in created {
            let _ = asterune_platform::fs::remove_file(file);
        }
    } else {
        assets::bump_library_generation();
    }
    result
}
