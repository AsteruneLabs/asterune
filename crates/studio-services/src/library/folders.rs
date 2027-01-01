use super::*;

pub fn home_folder(root: &Path, kind: AssetKind, folder: &str) -> Vec<String> {
    let mut segments: Vec<String> = folder
        .split('/')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect();
    match segments
        .first()
        .and_then(|first| AssetKind::from_directory(first))
    {
        Some(_) => segments[0] = existing_case(root, &segments[0]),
        None => segments.insert(0, existing_case(root, kind.directory())),
    }
    segments
}

fn existing_case(root: &Path, name: &str) -> String {
    let Ok(entries) = asterune_platform::fs::read_dir(root) else {
        return name.to_owned();
    };
    let mut found: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|entry| entry.eq_ignore_ascii_case(name))
        .collect();
    if found.iter().any(|entry| entry == name) {
        return name.to_owned();
    }
    found.sort();
    found.into_iter().next().unwrap_or_else(|| name.to_owned())
}

pub fn create_folder(root: &Path, folder: &str) -> Result<String> {
    let segments = assets::parse_folder(folder).map_err(|error| anyhow!("{error}"))?;
    if segments.is_empty() {
        bail!("{}", tr!("materials.actions.choose_name_folder"));
    }
    ensure_folder(root, &segments)?;
    Ok(segments.join("/"))
}

pub fn relocate(root: &Path, from: &str, to: &str) -> Result<()> {
    let from_segments = split(from)?;
    let to_segments = split(to)?;
    if from_segments.is_empty() || to_segments.is_empty() {
        bail!("{}", tr!("materials.errors.cannot_move_library_root"));
    }
    let from = from_segments.join("/");
    let to = to_segments.join("/");
    if to == from {
        return Ok(());
    }
    if to.starts_with(&format!("{from}/")) {
        bail!(
            "{}",
            tr!("materials.errors.cannot_move_folder_inside_itself")
        );
    }
    let source = checked_existing(root, &from_segments)?;
    let source_metadata = asterune_platform::fs::symlink_metadata(&source)?;
    let is_material = source_metadata.is_dir()
        && asterune_platform::fs::symlink_metadata(source.join(assets::MATERIAL_FILE))
            .is_ok_and(|metadata| metadata.is_file());
    let is_asset = source_metadata.is_file() || is_material;
    let (parent_segments, name) = to_segments.split_at(to_segments.len() - 1);
    if is_asset {
        let kind = if is_material {
            AssetKind::Material
        } else {
            AssetKind::of_name(&from_segments[from_segments.len() - 1])
        };
        let folders: Vec<&str> = parent_segments.iter().map(String::as_str).collect();
        AssetPath::new(kind, &folders, &name[0]).map_err(|error| anyhow!("{error}"))?;
    } else {
        check_folder(&to_segments)?;
        let moved = assets::scan(root);
        for found in &moved.assets {
            let relative = found.path.relative();
            let Some(rest) = relative.strip_prefix(&format!("{from}/")) else {
                continue;
            };
            let rebased = format!("{to}/{rest}");
            AssetPath::parse(&format!("{}{rebased}", assets::SCHEME)).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        "materials.errors.cannot_place_relative_rebased_error",
                        relative = relative.to_string(),
                        rebased = rebased.to_string(),
                        error = error.to_string()
                    )
                )
            })?;
        }
        for folder in &moved.folders {
            let Some(rest) = folder.strip_prefix(&format!("{from}/")) else {
                continue;
            };
            assets::parse_folder(&format!("{to}/{rest}")).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        "materials.errors.cannot_move_folder_error",
                        folder = folder.to_string(),
                        to = to.to_string(),
                        error = error.to_string()
                    )
                )
            })?;
        }
    }
    let parent = ensure_folder(root, parent_segments)?;
    let destination = parent.join(&name[0]);
    let case_only = assets::canonical_key(&from) == assets::canonical_key(&to);
    if !case_only && taken(&parent, &name[0]).is_some() {
        bail!(
            "{}",
            tr!("materials.messages.already_exists", to = to.to_string())
        );
    }
    let mut transaction = AssetIndex::begin(root).map_err(|error| anyhow!("{error}"))?;
    asterune_platform::fs::rename(&source, &destination)
        .with_context(|| tr!("materials.errors.failed_move", from = from, to = to))?;
    transaction.index_mut().rename(&from, &to);
    if let Err(error) = transaction.commit() {
        let _ = asterune_platform::fs::rename(&destination, &source);
        return Err(anyhow!("{error}"));
    }
    assets::bump_library_generation();
    Ok(())
}

pub fn delete(root: &Path, path: &str) -> Result<()> {
    let segments = split(path)?;
    if segments.is_empty() {
        bail!("{}", tr!("materials.errors.cannot_delete_library_root"));
    }
    let path = segments.join("/");
    let target = checked_existing(root, &segments)?;
    let mut transaction = AssetIndex::begin(root).map_err(|error| anyhow!("{error}"))?;
    let backup = Backup::take(&target)
        .with_context(|| tr!("materials.errors.failed_delete_path", path = path))?;
    transaction.index_mut().remove(&path);
    if let Err(error) = transaction.commit() {
        return Err(failed(anyhow!("{error}"), backup));
    }
    backup.forget();
    assets::bump_library_generation();
    Ok(())
}

pub(super) fn split(path: &str) -> Result<Vec<String>> {
    assets::parse_entry(path).map_err(|error| anyhow!("{error}"))
}

pub(super) fn checked_existing(root: &Path, segments: &[String]) -> Result<PathBuf> {
    let mut walk = root.to_path_buf();
    for component in segments {
        walk.push(component);
        let metadata = asterune_platform::fs::symlink_metadata(&walk).map_err(|_| {
            anyhow!(
                "{}",
                tr!(
                    "materials.errors.path_walk_not_found",
                    walk = walk.display().to_string()
                )
            )
        })?;
        if metadata.file_type().is_symlink() {
            bail!(
                "{}",
                tr!(
                    "materials.messages.symlink_walk_excluded_library_scan",
                    walk = walk.display().to_string()
                )
            );
        }
    }
    Ok(walk)
}

pub const FOLDER_STYLE_FILE: &str = ".asterune-folder.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl FolderStyle {
    fn is_plain(&self) -> bool {
        self.icon.is_none() && self.color.is_none()
    }
}

pub(super) fn style_word(value: Option<&str>) -> Result<Option<String>> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let fits = value.len() <= 40
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/'));
    if !fits {
        bail!(
            "{}",
            tr!("materials.errors.invalid_icon_colour_value", value = value)
        );
    }
    Ok(Some(value.to_owned()))
}

pub(super) fn folder_directory(root: &Path, folder: &str) -> Result<PathBuf> {
    let segments = assets::parse_folder(folder).map_err(|error| anyhow!("{error}"))?;
    if segments.is_empty() {
        bail!(
            "{}",
            tr!("materials.messages.library_root_not_support_styling")
        );
    }
    let directory = checked_existing(root, &segments)?;
    if !asterune_platform::fs::is_dir(&directory)
        || asterune_platform::fs::is_file(directory.join(assets::MATERIAL_FILE))
    {
        bail!(
            "{}",
            tr!("materials.errors.folder_not_folder", folder = folder)
        );
    }
    Ok(directory)
}

pub fn folder_style(directory: &Path) -> Option<FolderStyle> {
    let file = directory.join(FOLDER_STYLE_FILE);
    let bytes = assets::read_limited(&file, 4 * 1024).ok()?;
    let style: FolderStyle = serde_json::from_slice(&bytes).ok()?;
    Some(FolderStyle {
        icon: style_word(style.icon.as_deref()).ok().flatten(),
        color: style_word(style.color.as_deref()).ok().flatten(),
    })
    .filter(|style| !style.is_plain())
}

pub fn set_folder_style(
    root: &Path,
    folder: &str,
    icon: Option<&str>,
    color: Option<&str>,
) -> Result<()> {
    let directory = folder_directory(root, folder)?;
    let style = FolderStyle {
        icon: style_word(icon)?,
        color: style_word(color)?,
    };
    let file = directory.join(FOLDER_STYLE_FILE);
    if style.is_plain() {
        match asterune_platform::fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => bail!(
                "{}",
                tr!(
                    "materials.messages.file_error",
                    file = file.display().to_string(),
                    error = error.to_string()
                )
            ),
        }
        return Ok(());
    }
    let mut json = serde_json::to_string_pretty(&style)?;
    json.push('\n');
    write_atomically(&file, json.as_bytes())
}

pub const DEFAULT_FOLDERS: [(AssetKind, &str, &str); 5] = [
    (AssetKind::Image, "folder/images", "sky"),
    (AssetKind::Material, "folder/materials", "orange"),
    (AssetKind::Audio, "folder/audio", "pink"),
    (AssetKind::Video, "folder/videos", "teal"),
    (AssetKind::Font, "folder/fonts", "indigo"),
];

pub fn seed_default_folders(root: &Path) -> Result<Vec<String>> {
    let empty = match asterune_platform::fs::read_dir(root) {
        Ok(entries) => entries.filter_map(Result::ok).all(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with('.') || assets::is_meta_name(&name)
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => bail!(
            "{}",
            tr!(
                "materials.messages.root_error",
                root = root.display().to_string(),
                error = error.to_string()
            )
        ),
    };
    if !empty {
        return Ok(Vec::new());
    }
    let mut made = Vec::new();
    for (kind, icon, color) in DEFAULT_FOLDERS {
        let name = kind.directory();
        ensure_folder(root, &[name.to_owned()])?;
        set_folder_style(root, name, Some(icon), Some(color))?;
        made.push(name.to_owned());
    }
    Ok(made)
}
