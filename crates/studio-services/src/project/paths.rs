use super::*;

pub(super) fn resolve_path(
    arena: &InstanceArena,
    root: InstanceId,
    path: &str,
) -> Option<InstanceId> {
    let mut parts = path.split('/');
    let service = parts.next()?;
    let mut id = arena
        .children(root)
        .into_iter()
        .find(|id| arena.get(*id).is_some_and(|node| node.name == service))?;
    for part in parts {
        id = arena.find_first_child(id, part, false)?;
    }
    Some(id)
}

#[allow(dead_code)]
pub(super) fn check_segment(segment: &str) -> std::result::Result<(), String> {
    if segment.is_empty() {
        return Err(tr!("project.labels.name_required"));
    }
    if segment == "." || segment == ".." {
        return Err(tr!(
            "project.errors.invalid_filename_segment",
            segment = segment
        ));
    }
    if segment.starts_with('.') {
        return Err(tr!(
            "project.messages.filename_segment_starts_dot_hidden_files_excluded",
            segment = segment
        ));
    }
    if segment.ends_with('.') || segment.ends_with(' ') {
        return Err(tr!(
            "project.errors.invalid_filename_segment_trailing_dots_spaces_removed",
            segment = segment
        ));
    }
    if let Some(bad) = segment.chars().find(|c| {
        matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
    }) {
        return Err(tr!(
            "project.errors.invalid_filename_segment_contains_bad",
            segment = segment,
            bad = format!("{:?}", bad)
        ));
    }
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(tr!(
            "project.messages.segment_reserved_device_name_windows",
            segment = segment
        ));
    }
    Ok(())
}
