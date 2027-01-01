use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::assets_module::{asset_path, rust_item_path, scene_path};
use super::{LayoutError, relative_path as relative};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Reference {
    /// The file, from the project's root.
    pub file: String,
    /// Its line, from 1.
    pub line: usize,
    pub how: &'static str,
}

pub(crate) fn project_files(root: &Path) -> Vec<PathBuf> {
    fn walk(path: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = asterune_platform::fs::read_dir(path) else {
            return;
        };
        let mut entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        entries.sort();
        for entry in entries {
            let name = entry.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with('.')
                || name == "target"
                || name == "blobs"
                || name == "node_modules"
            {
                continue;
            }
            if asterune_platform::fs::is_dir(&entry) {
                walk(&entry, out);
            } else if entry.extension().is_some_and(|extension| {
                matches!(extension.to_str(), Some("json" | "astra" | "rs"))
            }) {
                out.push(entry);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

pub(super) fn generated(root: &Path, path: &Path) -> bool {
    path == root.join(super::assets_module::ASTRA_MODULE)
        || super::assets_module::rust_module_path(root).is_some_and(|module| module == path)
}

fn whole(text: &str, at: usize, needle: &str) -> bool {
    let end = at + needle.len();
    let before = text[..at].chars().next_back();
    let after = text[end..].chars().next();
    let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    before.is_none_or(|c| !name(c) && c != '.' && c != ':') && after.is_none_or(|c| !name(c))
}

pub fn json_string_fields<'a>(text: &'a str, key: &str) -> Vec<(std::ops::Range<usize>, &'a str)> {
    let quoted = format!("\"{key}\"");
    let mut out = Vec::new();
    for (at, _) in text.match_indices(quoted.as_str()) {
        let rest = &text[at + quoted.len()..];
        let after_colon = rest.trim_start();
        let Some(after_colon) = after_colon.strip_prefix(':') else {
            continue;
        };
        let value = after_colon.trim_start();
        let Some(body) = value.strip_prefix('"') else {
            continue;
        };
        let mut end = None;
        let mut escaped = false;
        for (index, c) in body.char_indices() {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    end = Some(index);
                    break;
                }
                _ => escaped = false,
            }
        }
        let Some(end) = end else { continue };
        let start = text.len() - body.len();
        out.push((start..start + end, &text[start..start + end]));
    }
    out
}

fn has_field(text: &str, key: &str, value: &str) -> bool {
    json_string_fields(text, key)
        .iter()
        .any(|(_, found)| *found == value)
}

pub fn scene_links(text: &str) -> Vec<String> {
    fn walk(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(source) = fields
                    .get("scene")
                    .and_then(|scene| scene.get("source"))
                    .and_then(|source| source.as_str())
                {
                    out.push(source.to_owned());
                }
                for (key, child) in fields {
                    if key != "about" {
                        walk(child, out);
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(text) {
        walk(&json, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

pub fn swap_json_field(text: &str, key: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (span, value) in json_string_fields(text, key) {
        if value == from {
            out.push_str(&text[last..span.start]);
            out.push_str(to);
            last = span.end;
        }
    }
    out.push_str(&text[last..]);
    out
}

struct Needles {
    instance: Option<String>,
    text: String,
    astra: String,
    rust: String,
}

fn find(root: &Path, needles: &Needles, start: Option<&str>) -> Vec<Reference> {
    let mut found = Vec::new();
    for path in project_files(root) {
        if generated(root, &path) {
            continue;
        }
        let Ok(text) = asterune_platform::fs::read_to_string(&path) else {
            continue;
        };
        let file = relative(root, &path);
        let is_manifest = file == super::MANIFEST_FILE;
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        for (index, line) in text.lines().enumerate() {
            let line_no = index + 1;
            let mut push = |how: &'static str| {
                found.push(Reference {
                    file: file.clone(),
                    line: line_no,
                    how,
                })
            };
            if is_manifest {
                if let Some(start) = start
                    && has_field(line, "start", start)
                {
                    push("start");
                }
                continue;
            }
            if extension == "json" {
                if let Some(instance) = &needles.instance
                    && has_field(line, "source", instance)
                {
                    push("instance");
                } else if line.contains(&needles.text) {
                    push("text");
                }
                continue;
            }
            let module = if extension == "rs" {
                &needles.rust
            } else {
                &needles.astra
            };
            if line
                .match_indices(module.as_str())
                .any(|(at, _)| whole(line, at, module))
            {
                push("module");
            } else if line.contains(&needles.text) {
                push("text");
            }
        }
    }
    found
}

pub fn scene_references(root: &Path, key: &str) -> Result<Vec<Reference>, LayoutError> {
    let path = scene_path(key);
    let needles = Needles {
        instance: Some(key.to_owned()),
        text: format!("{key:?}"),
        astra: format!("Assets.{}", path.join(".")),
        rust: rust_item_path(&path),
    };
    Ok(find(root, &needles, Some(key)))
}

pub fn asset_references(root: &Path, reference: &str) -> Result<Vec<Reference>, LayoutError> {
    let relative = reference
        .strip_prefix(crate::assets::SCHEME)
        .unwrap_or(reference);
    let path = asset_path(relative);
    let reference = format!("{}{relative}", crate::assets::SCHEME);
    let needles = Needles {
        instance: None,
        text: format!("{reference:?}"),
        astra: format!("Assets.{}", path.join(".")),
        rust: rust_item_path(&path),
    };
    Ok(find(root, &needles, None))
}

pub fn package_references(root: &Path, name: &str, own: Option<&Path>) -> Vec<Reference> {
    let instance = format!("{name}:");
    let feature = format!("\"{name}:");
    let required = [
        format!("\"{name}\""),
        format!("\"{name}/"),
        format!("'{name}'"),
        format!("'{name}/"),
    ];
    let copies = format!("/Packages/{name}/");
    let own = own.map(|own| asterune_fs::canonicalize(own).unwrap_or_else(|_| own.to_path_buf()));
    let mut found = Vec::new();
    for path in project_files(root) {
        if generated(root, &path)
            || own.as_ref().is_some_and(|own| {
                asterune_fs::canonicalize(&path).is_ok_and(|path| path.starts_with(own))
            })
        {
            continue;
        }
        let file = relative(root, &path);
        if format!("/{file}").contains(&copies) {
            continue;
        }
        let Ok(text) = asterune_platform::fs::read_to_string(&path) else {
            continue;
        };
        let json = path
            .extension()
            .is_some_and(|extension| extension == "json");
        for (index, line) in text.lines().enumerate() {
            let how = if json
                && json_string_fields(line, "source")
                    .iter()
                    .any(|(_, value)| value.starts_with(&instance))
            {
                "instance"
            } else if json && line.contains(&feature) {
                "feature"
            } else if !json && required.iter().any(|needle| line.contains(needle.as_str())) {
                "require"
            } else {
                continue;
            };
            found.push(Reference {
                file: file.clone(),
                line: index + 1,
                how,
            });
        }
    }
    found
}

fn swap_scene_key(
    path: &Path,
    from: &str,
    to: &str,
    swaps: &[(String, String)],
) -> Result<bool, LayoutError> {
    let Ok(text) = asterune_platform::fs::read_to_string(path) else {
        return Ok(false);
    };
    let next = swap_json_field(
        &swap_json_field(&text, "source", from, to),
        "start",
        from,
        to,
    );
    if next != text {
        asterune_platform::fs::write(path, &next)
            .map_err(|error| LayoutError::Io(path.to_path_buf(), error))?;
    }
    Ok(swap_in_file(path, swaps)? || next != text)
}

fn files_to_rewrite(references: &[Reference]) -> Vec<String> {
    let mut files: Vec<String> = references
        .iter()
        .filter(|reference| reference.how != "text")
        .map(|reference| reference.file.clone())
        .collect();
    files.sort();
    files.dedup();
    files
}

fn swap_in_file(path: &Path, swaps: &[(String, String)]) -> Result<bool, LayoutError> {
    let Ok(text) = asterune_platform::fs::read_to_string(path) else {
        return Ok(false);
    };
    let mut next = text.clone();
    for (old, new) in swaps {
        let mut out = String::with_capacity(next.len());
        let mut last = 0;
        for (at, _) in next.match_indices(old.as_str()) {
            if old.starts_with('"') || whole(&next, at, old) {
                out.push_str(&next[last..at]);
                out.push_str(new);
                last = at + old.len();
            }
        }
        out.push_str(&next[last..]);
        next = out;
    }
    if next == text {
        return Ok(false);
    }
    asterune_platform::fs::write(path, next)
        .map_err(|error| LayoutError::Io(path.to_path_buf(), error))?;
    Ok(true)
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Renamed {
    pub moved: Vec<(String, String)>,
    pub rewritten: Vec<String>,
    pub strings: Vec<Reference>,
}

/// Deletes the scene `key`'s files: refused while anything outside them
/// places it, starts the game in it or names it in code (strings that spell
/// it do not hold it). Answers the paths removed.
pub fn delete_scene(root: &Path, key: &str) -> Result<Vec<String>, LayoutError> {
    if !super::scene_keys(root)?.iter().any(|known| known == key) {
        return Err(LayoutError::Layout(format!("there is no scene '{key}'")));
    }
    let scenes = root.join(super::SCENES_DIRECTORY);
    let file = scenes.join(format!("{key}.json"));
    let own = if asterune_platform::fs::is_file(&file) {
        file
    } else {
        scenes.join(key)
    };
    let own_relative = relative(root, &own);
    let holding: Vec<Reference> = scene_references(root, key)?
        .into_iter()
        .filter(|reference| reference.how != "text")
        .filter(|reference| {
            reference.file != own_relative
                && !reference.file.starts_with(&format!("{own_relative}/"))
        })
        .collect();
    if let Some(first) = holding.first() {
        return Err(LayoutError::Layout(format!(
            "'{key}' is still used ({} in {}:{}{}): take those out first",
            first.how,
            first.file,
            first.line,
            if holding.len() > 1 {
                format!(", and {} more", holding.len() - 1)
            } else {
                String::new()
            },
        )));
    }
    let removed = if asterune_platform::fs::is_dir(&own) {
        asterune_platform::fs::remove_dir_all(&own)
    } else {
        asterune_platform::fs::remove_file(&own)
    };
    removed.map_err(|error| LayoutError::Io(own.clone(), error))?;
    prune_emptied(&scenes, &own);
    Ok(vec![own_relative])
}

fn prune_emptied(scenes: &Path, moved: &Path) {
    let mut at = moved.parent();
    while let Some(directory) = at {
        if directory == scenes
            || !directory.starts_with(scenes)
            || asterune_platform::fs::remove_dir(directory).is_err()
        {
            return;
        }
        at = directory.parent();
    }
}

pub fn rename_scene(root: &Path, from: &str, to: &str) -> Result<Renamed, LayoutError> {
    if !crate::scene::is_scene_key(to) {
        return Err(LayoutError::Layout(format!("'{to}' is not a scene key")));
    }
    let keys = super::scene_keys(root)?;
    if !keys.iter().any(|key| key == from) {
        return Err(LayoutError::Layout(format!("there is no scene '{from}'")));
    }
    if keys.iter().any(|key| key == to) || !super::scene_key_free(root, to) {
        return Err(LayoutError::Layout(format!(
            "the game has a scene '{to}' already"
        )));
    }
    let references = scene_references(root, from)?;
    let options = super::ReadOptions {
        cache: false,
        ..Default::default()
    };
    let before = super::read_scene_world_with(root, from, &options).ok();
    let scenes = root.join(super::SCENES_DIRECTORY);
    let mut renamed = Renamed::default();
    let (old, new) = if asterune_platform::fs::is_file(scenes.join(format!("{from}.json"))) {
        (
            scenes.join(format!("{from}.json")),
            scenes.join(format!("{to}.json")),
        )
    } else {
        (scenes.join(from), scenes.join(to))
    };
    if let Some(parent) = new.parent() {
        asterune_platform::fs::create_dir_all(parent)
            .map_err(|error| LayoutError::Io(parent.to_path_buf(), error))?;
    }
    asterune_platform::fs::rename(&old, &new)
        .map_err(|error| LayoutError::Io(old.clone(), error))?;
    prune_emptied(&scenes, &old);
    renamed
        .moved
        .push((relative(root, &old), relative(root, &new)));

    let from_path = scene_path(from);
    let to_path = scene_path(to);
    let mut swaps = Vec::new();
    swaps.push((
        format!("Assets.{}", from_path.join(".")),
        format!("Assets.{}", to_path.join(".")),
    ));
    swaps.push((rust_item_path(&from_path), rust_item_path(&to_path)));
    for file in files_to_rewrite(&references) {
        let path = match root.join(&file).strip_prefix(&old) {
            Ok(rest) if rest.as_os_str().is_empty() => new.clone(),
            Ok(rest) => new.join(rest),
            Err(_) => root.join(&file),
        };
        if swap_scene_key(&path, from, to, &swaps)? {
            renamed.rewritten.push(relative(root, &path));
        }
    }
    if let (Some((_, before, _)), Ok((_, after, _))) =
        (before, super::read_scene_world_with(root, to, &options))
    {
        let ids = moved_ids(&before, &after);
        let own = json_files(root, &relative(root, &new));
        let mut files: Vec<String> = files_to_rewrite(&references)
            .iter()
            .map(|file| match root.join(file).strip_prefix(&old) {
                Ok(rest) if rest.as_os_str().is_empty() => relative(root, &new),
                Ok(rest) => relative(root, &new.join(rest)),
                Err(_) => file.clone(),
            })
            .collect();
        files.extend(own.iter().cloned());
        files.sort();
        files.dedup();
        let swapped = swap_ids(root, &files, &ids)?;
        renamed
            .rewritten
            .extend(swapped.into_iter().filter(|file| !own.contains(file)));
        renamed.rewritten.sort();
        renamed.rewritten.dedup();
    }
    renamed.strings = references
        .into_iter()
        .filter(|reference| reference.how == "text")
        .collect();
    Ok(renamed)
}

pub fn rewrite_scene_key(
    root: &Path,
    references: &[Reference],
    from: &str,
    to: &str,
) -> Result<Vec<String>, LayoutError> {
    let mut rewritten = Vec::new();
    for file in files_to_rewrite(references) {
        if swap_scene_key(&root.join(&file), from, to, &[])? {
            rewritten.push(file);
        }
    }
    Ok(rewritten)
}

pub fn moved_ids(before: &super::SceneFiles, after: &super::SceneFiles) -> Vec<(u64, u64)> {
    fn under_scene(files: &super::SceneFiles) -> HashMap<String, Vec<u64>> {
        let folder = format!("{}/{}/", crate::scene::SCENES_DIRECTORY, files.key);
        let mut out: HashMap<String, Vec<u64>> = HashMap::new();
        for (&id, stored) in &files.stored {
            if let Some(rest) = stored.path.strip_prefix(&folder) {
                out.entry(rest.to_owned()).or_default().push(id);
            }
        }
        out
    }
    let mut pairs = Vec::new();
    if let (Some(old), Some(new)) = (before.root_uid, after.root_uid)
        && old != new
    {
        pairs.push((old, new));
    }
    let (old, new) = (under_scene(before), under_scene(after));
    for (path, old_ids) in &old {
        let Some(new_ids) = new.get(path) else {
            continue;
        };
        let gone: Vec<u64> = old_ids
            .iter()
            .copied()
            .filter(|id| !new_ids.contains(id))
            .collect();
        let came: Vec<u64> = new_ids
            .iter()
            .copied()
            .filter(|id| !old_ids.contains(id))
            .collect();
        if let ([old], [new]) = (gone.as_slice(), came.as_slice()) {
            pairs.push((*old, *new));
        }
    }
    pairs.sort_unstable();
    pairs
}

pub fn swap_ids(
    root: &Path,
    files: &[String],
    ids: &[(u64, u64)],
) -> Result<Vec<String>, LayoutError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let swaps: Vec<(String, String)> = ids
        .iter()
        .map(|&(old, new)| {
            (
                format!("\"{}\"", crate::serialize::json::encode_id(old)),
                format!("\"{}\"", crate::serialize::json::encode_id(new)),
            )
        })
        .collect();
    let mut changed = Vec::new();
    for file in files {
        if file.ends_with(".json") && swap_in_file(&root.join(file), &swaps)? {
            changed.push(file.clone());
        }
    }
    Ok(changed)
}

pub fn json_files(root: &Path, path: &str) -> Vec<String> {
    let full = root.join(path);
    if asterune_platform::fs::is_dir(&full) {
        let mut out = Vec::new();
        for entry in asterune_platform::fs::read_dir(&full)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            out.extend(json_files(root, &format!("{path}/{name}")));
        }
        out.sort();
        out
    } else if path.ends_with(".json") && asterune_platform::fs::is_file(&full) {
        vec![path.to_owned()]
    } else {
        Vec::new()
    }
}
