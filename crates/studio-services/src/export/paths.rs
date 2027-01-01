use super::*;

pub fn file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| {
            !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                && !c.is_control()
                && !is_invisible(*c)
        })
        .collect();
    let cleaned = cleaned.trim();
    let cleaned = cleaned.trim_end_matches(['.', ' ']).trim().to_owned();
    let cleaned = truncate_to_bytes(&cleaned, MAX_NAME_BYTES);
    if cleaned.is_empty() {
        return "Game".to_owned();
    }
    if is_reserved_device_name(&cleaned) {
        return format!("{cleaned}_");
    }
    cleaned
}

pub(super) const MAX_NAME_BYTES: usize = 160;

pub(super) fn truncate_to_bytes(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end]
        .trim_end()
        .trim_end_matches(['.', ' '])
        .trim_end()
        .to_owned()
}

pub(super) fn is_invisible(character: char) -> bool {
    matches!(
        character,
        '\u{00ad}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

pub const RESERVED_DEVICE_NAMES: [&str; 24] = [
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

pub(super) fn is_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    RESERVED_DEVICE_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

pub(super) fn validate_paths(directory: &Path, assets: Option<&Path>) -> Result<()> {
    let Some(assets) = assets else {
        return Ok(());
    };
    let assets_real = resolve_as_far_as_it_exists(assets);
    let output_real = resolve_as_far_as_it_exists(directory);
    if output_real.starts_with(&assets_real) {
        bail!(
            "{}",
            tr!(
                "export.messages.export_folder_output_real_inside_project_assets",
                output_real = output_real.display().to_string(),
                assets_real = assets_real.display().to_string()
            )
        );
    }
    if assets_real.starts_with(&output_real) {
        bail!(
            "{}",
            tr!(
                "export.messages.project_assets_assets_real_inside_export_folder",
                assets_real = assets_real.display().to_string(),
                output_real = output_real.display().to_string()
            )
        );
    }
    Ok(())
}

pub(super) fn resolve_as_far_as_it_exists(path: &Path) -> PathBuf {
    let mut at = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    for _ in 0..16 {
        let next = resolve_once(&at);
        if next == at {
            break;
        }
        at = next;
    }
    at
}

pub(super) fn resolve_once(path: &Path) -> PathBuf {
    use std::path::Component;
    let parts: Vec<Component> = path.components().collect();
    let mut resolved = PathBuf::new();
    let mut probe = PathBuf::new();
    let mut split = 0;
    for (index, part) in parts.iter().enumerate() {
        probe.push(part.as_os_str());
        match asterune_fs::canonicalize(&probe) {
            Ok(real) => {
                resolved = real;
                split = index + 1;
            }
            Err(_) => break,
        }
    }
    if split == 0 {
        resolved = PathBuf::new();
    }
    for part in &parts[split..] {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    resolved
}

pub(super) fn find_symlinks(root: &Path) -> Result<Vec<PathBuf>> {
    use asterune_fs::tree::{Kind, Walk};
    let mut found = Vec::new();
    for entry in Walk::new(root) {
        let entry = entry.map_err(|error| {
            let message = tr!(
                "export.errors.failed_read_directory",
                directory = error.path().display().to_string()
            );
            anyhow::Error::new(error).context(message)
        })?;
        if entry.kind() == Kind::Symlink {
            found.push(entry.path().to_owned());
        }
    }
    found.sort();
    Ok(found)
}

/// Only an absent library means no assets. Invalid roots must not silently
/// turn an export into one without its project's content.
pub(super) fn asset_root(project: &super::ExportSource) -> Result<Option<PathBuf>> {
    let root = project.library();
    let metadata = match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => result
            .with_context(|| tr!("export.errors.failed_read", at = root.display().to_string()))?,
    };
    if metadata.file_type().is_symlink() {
        bail!(
            "{}",
            tr!(
                "export.errors.cannot_export_symlink_path",
                path = root.display().to_string()
            )
        );
    }
    if !metadata.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            root.display().to_string(),
        )
        .into());
    }
    Ok(Some(root))
}
