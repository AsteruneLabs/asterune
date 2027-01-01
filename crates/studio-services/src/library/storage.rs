use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Conflict {
    #[default]
    KeepBoth,
    Replace,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub path: AssetPath,
    pub id: String,
    pub bytes: u64,
    pub replaced: bool,
    pub notes: Vec<String>,
}

pub(super) fn taken(directory: &Path, name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    asterune_platform::fs::read_dir(directory)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|existing| existing.to_lowercase() == lower)
}

pub(super) fn bounded_name(stem: &str, suffix: &str, extension: Option<&str>) -> String {
    let tail = match extension {
        Some(extension) => format!("{suffix}.{extension}"),
        None => suffix.to_owned(),
    };
    let room = MAX_NAME_CHARS.saturating_sub(tail.chars().count());
    let mut kept: String = stem.chars().take(room).collect();
    while kept.ends_with([' ', '-', '.']) {
        kept.pop();
    }
    let name = format!("{kept}{tail}");
    if assets::validate_name(&name).is_ok() {
        name
    } else {
        format!("asset{tail}")
    }
}

pub(super) fn free_name(directory: &Path, stem: &str, extension: Option<&str>) -> String {
    let first = bounded_name(stem, "", extension);
    if taken(directory, &first).is_none() {
        return first;
    }
    (2..10_000)
        .map(|index| bounded_name(stem, &format!(" ({index})"), extension))
        .find(|candidate| taken(directory, candidate).is_none())
        .unwrap_or_else(|| bounded_name(stem, &format!(" ({})", new_id()), extension))
}

pub(super) fn check_folder(folders: &[String]) -> Result<()> {
    asterune_studio_document::asset_store::check_folder::<crate::i18n::StudioPolicy>(folders)
}

pub(super) fn ensure_folder(root: &Path, folders: &[String]) -> Result<PathBuf> {
    asterune_studio_document::asset_store::ensure_folder::<crate::i18n::StudioPolicy>(root, folders)
}

pub(super) fn write_atomically(destination: &Path, bytes: &[u8]) -> Result<()> {
    atomic_file::write(destination, bytes).with_context(|| {
        tr!(
            "materials.errors.failed_write_destination",
            destination = destination.display().to_string()
        )
    })
}

pub(super) struct Backup {
    destination: PathBuf,
    held: Option<PathBuf>,
}

impl Backup {
    pub(super) fn take(destination: &Path) -> Result<Self> {
        let held = match asterune_platform::fs::symlink_metadata(destination) {
            Ok(_) => {
                let directory = destination.parent().ok_or_else(|| {
                    anyhow!(
                        "{}",
                        tr!(
                            "materials.messages.parent_folder_missing_destination",
                            destination = destination.display().to_string()
                        )
                    )
                })?;
                let held = directory.join(format!(".replaced-{}.tmp", new_id()));
                asterune_platform::fs::rename(destination, &held).with_context(|| {
                    tr!(
                        "materials.errors.failed_move_aside_destination",
                        destination = destination.display().to_string()
                    )
                })?;
                Some(held)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        "materials.errors.failed_inspect_destination_before_replacement_error",
                        destination = destination.display().to_string(),
                        error = error.to_string()
                    )
                ));
            }
        };
        Ok(Self {
            destination: destination.to_path_buf(),
            held,
        })
    }

    pub(super) fn restore(self) -> Result<()> {
        discard(&self.destination);
        let Some(held) = &self.held else {
            return Ok(());
        };
        asterune_platform::fs::rename(held, &self.destination).with_context(|| {
            tr!(
                "materials.errors.failed_restore_original_value_original_remains_held",
                value = self.destination.display().to_string(),
                held = held.display().to_string()
            )
        })
    }

    pub(super) fn forget(self) {
        if let Some(held) = &self.held {
            discard(held);
        }
    }
}

pub(super) fn failed(error: anyhow::Error, backup: Backup) -> anyhow::Error {
    match backup.restore() {
        Ok(()) => error,
        Err(rollback) => anyhow!(
            "{}",
            tr!(
                "materials.messages.error_rollback",
                error = format!("{:#}", error),
                rollback = format!("{:#}", rollback)
            )
        ),
    }
}

pub(super) fn discard(path: &Path) {
    match asterune_platform::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            let _ = asterune_platform::fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = asterune_platform::fs::remove_file(path);
        }
        Err(_) => {}
    }
}

pub fn hash_asset(root: &Path, path: &AssetPath) -> Result<String> {
    let resolved = assets::resolve(root, path).map_err(|error| anyhow!("{error}"))?;
    if path.kind() != AssetKind::Material {
        let bytes = assets::read_limited(&resolved, path.kind().max_bytes())
            .map_err(|error| anyhow!("{error}"))?;
        return Ok(sha256_hex(&bytes));
    }
    let asset = MaterialAsset::read(&resolved).map_err(|error| anyhow!("{error}"))?;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    files.insert(
        assets::MATERIAL_FILE.to_owned(),
        assets::read_limited(&resolved.join(assets::MATERIAL_FILE), 64 * 1024)
            .map_err(|error| anyhow!("{error}"))?,
    );
    for (_, file) in asset.maps.files() {
        if files.contains_key(file) {
            continue;
        }
        let map = MaterialAsset::map_file(&resolved, file).map_err(|error| anyhow!("{error}"))?;
        let bytes = assets::read_limited(&map, AssetKind::Material.max_bytes())
            .map_err(|error| anyhow!("{error}"))?;
        files.insert(file.to_owned(), bytes);
    }
    let mut hasher = Sha256::new();
    for (name, bytes) in &files {
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub fn write(
    root: &Path,
    prepared: &Prepared,
    folder: &[String],
    name: Option<&str>,
    conflict: Conflict,
) -> Result<Imported> {
    let stem = name
        .map(assets::sanitize_name)
        .unwrap_or_else(|| prepared.suggested_name.clone());
    let wanted = bounded_name(&stem, "", Some(prepared.extension));
    let folder_refs: Vec<&str> = folder.iter().map(String::as_str).collect();
    AssetPath::new(prepared.kind, &folder_refs, &wanted).map_err(|error| anyhow!("{error}"))?;
    let directory = ensure_folder(root, folder)?;
    let (file_name, replaced) = match (conflict, taken(&directory, &wanted)) {
        (Conflict::Replace, Some(existing)) => (existing, true),
        _ => (
            free_name(&directory, &stem, Some(prepared.extension)),
            false,
        ),
    };
    let path = AssetPath::new(prepared.kind, &folder_refs, &file_name)
        .map_err(|error| anyhow!("{error}"))?;
    let destination = path.join(root);
    if replaced
        && asterune_platform::fs::symlink_metadata(&destination)
            .is_ok_and(|metadata| !metadata.is_file())
    {
        bail!(
            "{}",
            tr!(
                "materials.errors.path_not_file_replaced",
                path = path.to_string()
            )
        );
    }
    let mut transaction = AssetIndex::begin(root).map_err(|error| anyhow!("{error}"))?;
    let relative = path.relative();
    let previous = transaction
        .index()
        .assets
        .get(&relative)
        .cloned()
        .filter(|_| replaced);
    let id = relative.clone();
    transaction.index_mut().adopt(
        relative,
        IndexEntry {
            source: prepared.source.clone(),
            remote: previous.and_then(|entry| entry.remote),
        },
    );
    let backup = Backup::take(&destination)?;
    let written = match &prepared.copy_from {
        Some(file) => crate::atomic_file::copy(&destination, file),
        None => write_atomically(&destination, &prepared.bytes),
    };
    let committed = written.and_then(|()| transaction.commit().map_err(|error| anyhow!("{error}")));
    if let Err(error) = committed {
        return Err(failed(error, backup));
    }
    backup.forget();
    assets::bump_library_generation();
    Ok(Imported {
        path,
        id,
        bytes: if prepared.copy_from.is_some() {
            prepared.source_bytes
        } else {
            prepared.bytes.len() as u64
        },
        replaced,
        notes: prepared.notes.clone(),
    })
}
