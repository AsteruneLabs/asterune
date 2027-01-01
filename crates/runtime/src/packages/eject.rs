use std::path::{Path, PathBuf};

use super::{PackageError, PackageName, resolve_project};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Scene { package: PackageName, key: String },
    File { package: PackageName, path: String },
}

impl Piece {
    pub fn parse(text: &str) -> Result<Self, PackageError> {
        if let Some((package, key)) = crate::scene::split_package_key(text) {
            let package = PackageName::parse(package)?;
            if !crate::scene::is_scene_key(key) {
                return Err(PackageError::new(format!("'{key}' is not a scene key")));
            }
            return Ok(Self::Scene {
                package,
                key: key.to_owned(),
            });
        }
        let rest = text.strip_prefix('@').ok_or_else(|| {
            PackageError::new(format!(
                "'{text}' names neither @scope/name:scene nor @scope/name/path"
            ))
        })?;
        let mut parts = rest.splitn(3, '/');
        let (Some(scope), Some(name), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(PackageError::new(format!(
                "'{text}' names no file of the package"
            )));
        };
        if path
            .split('/')
            .any(|part| part.is_empty() || part == ".." || part.starts_with('.'))
        {
            return Err(PackageError::new(format!(
                "'{path}' is not a path inside the package"
            )));
        }
        Ok(Self::File {
            package: PackageName::parse(&format!("@{scope}/{name}"))?,
            path: path.to_owned(),
        })
    }

    fn package(&self) -> &PackageName {
        match self {
            Self::Scene { package, .. } | Self::File { package, .. } => package,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ejected {
    pub written: Vec<String>,
    pub rewritten: Vec<String>,
}

fn package_root(root: &Path, package: &PackageName) -> Result<PathBuf, PackageError> {
    resolve_project(root)?
        .get(package)
        .map(|resolved| resolved.root.clone())
        .ok_or_else(|| PackageError::new(format!("the project does not use {package}")))
}

pub fn project_path(package: &PackageName, path: &str) -> Result<String, PackageError> {
    let mut parts: Vec<&str> = path.split('/').collect();
    let (folder, feature) = if parts.first() == Some(&"features") && parts.len() >= 3 {
        let feature = parts[1].to_owned();
        parts.drain(..2);
        (crate::world::features::FEATURES_FOLDER, Some(feature))
    } else {
        (crate::game::PACKAGES_FOLDER, None)
    };
    let root = parts.first().copied().unwrap_or_default();
    if !crate::layout::GAME_ROOTS.contains(&root) || parts.len() < 2 {
        return Err(PackageError::new(format!(
            "'{path}' is not code under one of the package's roots ({})",
            crate::layout::GAME_ROOTS.join(", ")
        )));
    }
    let mut out = format!("{root}/{folder}/@{}/{}", package.scope, package.name);
    if let Some(feature) = feature {
        out.push('/');
        out.push_str(&feature);
    }
    for part in &parts[1..] {
        out.push('/');
        out.push_str(part);
    }
    Ok(out)
}

fn copy_tree(from: &Path, to: &Path, written: &mut Vec<PathBuf>) -> Result<(), PackageError> {
    let fail = |path: &Path, error: std::io::Error| {
        PackageError::new(format!("{}: {error}", path.display()))
    };
    if asterune_platform::fs::is_dir(from) {
        asterune_platform::fs::create_dir_all(to).map_err(|error| fail(to, error))?;
        for entry in asterune_platform::fs::read_dir(from)
            .map_err(|error| fail(from, error))?
            .flatten()
        {
            copy_tree(&entry.path(), &to.join(entry.file_name()), written)?;
        }
    } else {
        if let Some(parent) = to.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(|error| fail(parent, error))?;
        }
        asterune_platform::fs::copy(from, to).map_err(|error| fail(from, error))?;
        written.push(to.to_path_buf());
    }
    Ok(())
}

fn keep_package_sources(file: &Path, package: &PackageName) -> Result<(), PackageError> {
    let Ok(text) = asterune_platform::fs::read_to_string(file) else {
        return Ok(());
    };
    let mut out = text.clone();
    for link in crate::layout::references::scene_links(&text) {
        if !link.starts_with('@') {
            out = crate::layout::references::swap_json_field(
                &out,
                "source",
                &link,
                &format!("{package}:{link}"),
            );
        }
    }
    if out != text {
        asterune_platform::fs::write(file, out)
            .map_err(|error| PackageError::new(format!("{}: {error}", file.display())))?;
    }
    Ok(())
}

pub(super) fn copy_named_blobs(
    from: &Path,
    to: &Path,
    texts: &[String],
) -> Result<Vec<PathBuf>, PackageError> {
    let theirs = crate::blobs::BlobStore::of_project(from);
    let ours = crate::blobs::BlobStore::of_project(to);
    let mut made = Vec::new();
    for (kind, hash, path) in theirs.list() {
        let named = format!("\"{}\"", hash.to_hex());
        if ours.contains(kind, hash) || !texts.iter().any(|text| text.contains(&named)) {
            continue;
        }
        let target = ours.path(kind, hash);
        if let Some(parent) = target.parent() {
            asterune_platform::fs::create_dir_all(parent)
                .map_err(|error| PackageError::new(format!("{}: {error}", parent.display())))?;
        }
        asterune_platform::fs::copy(&path, &target)
            .map_err(|error| PackageError::new(format!("{}: {error}", target.display())))?;
        made.push(target);
    }
    Ok(made)
}

pub fn eject(root: &Path, piece: &Piece, as_key: Option<&str>) -> Result<Ejected, PackageError> {
    let package = piece.package();
    let package_root = package_root(root, package)?;
    let relative = |path: &Path| crate::layout::relative_path(root, path);
    let mut ejected = Ejected::default();
    match piece {
        Piece::Scene { key, .. } => {
            let to_key = as_key.unwrap_or(key);
            if !crate::scene::is_scene_key(to_key) || to_key.starts_with('@') {
                return Err(PackageError::new(format!(
                    "'{to_key}' is not a key for the project's scene"
                )));
            }
            if !crate::layout::scene_key_free(root, to_key) {
                return Err(PackageError::new(format!(
                    "the project has a scene '{to_key}' already: eject it as another (--as)"
                )));
            }
            let scenes = package_root.join(crate::scene::SCENES_DIRECTORY);
            let (from, to) = if asterune_platform::fs::is_file(scenes.join(format!("{key}.json"))) {
                (
                    scenes.join(format!("{key}.json")),
                    root.join(crate::scene::SCENES_DIRECTORY)
                        .join(format!("{to_key}.json")),
                )
            } else if asterune_platform::fs::is_file(
                scenes.join(key).join(crate::scene::SCENE_FILE),
            ) {
                (
                    scenes.join(key),
                    root.join(crate::scene::SCENES_DIRECTORY).join(to_key),
                )
            } else {
                return Err(PackageError::new(format!("{package} has no scene '{key}'")));
            };
            let from_key = crate::scene::package_key(package, key);
            let references = crate::layout::references::scene_references(root, &from_key)
                .map_err(|error| PackageError::new(error.to_string()))?;
            let options = crate::layout::ReadOptions {
                cache: false,
                ..Default::default()
            };
            let before = crate::layout::read_package_scene_world(
                &package_root,
                &package.to_string(),
                key,
                &options,
            )
            .map(|(_, files, _)| files)
            .map_err(|error| PackageError::new(format!("{package}'s scene '{key}': {error}")))?;
            let mut written = Vec::new();
            copy_tree(&from, &to, &mut written)?;
            let data = scenes.join(format!("{key}.data"));
            if asterune_platform::fs::is_file(&from) && asterune_platform::fs::is_dir(&data) {
                copy_tree(
                    &data,
                    &root
                        .join(crate::scene::SCENES_DIRECTORY)
                        .join(format!("{to_key}.data")),
                    &mut written,
                )?;
            }
            let mut texts = Vec::new();
            for file in &written {
                if file
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    keep_package_sources(file, package)?;
                    texts.push(asterune_platform::fs::read_to_string(file).unwrap_or_default());
                }
            }
            written.extend(copy_named_blobs(&package_root, root, &texts)?);
            ejected.written = written.iter().map(|path| relative(path)).collect();
            ejected.rewritten =
                crate::layout::references::rewrite_scene_key(root, &references, &from_key, to_key)
                    .map_err(|error| PackageError::new(error.to_string()))?;
            let after = crate::layout::read_scene_world_with(root, to_key, &options)
                .map(|(_, files, _)| files)
                .map_err(|error| PackageError::new(format!("the copy '{to_key}': {error}")))?;
            let ids = crate::layout::references::moved_ids(&before, &after);
            let mut files: Vec<String> = references
                .iter()
                .filter(|reference| reference.how != "text")
                .map(|reference| reference.file.clone())
                .collect();
            files.extend(ejected.written.iter().cloned());
            files.sort();
            files.dedup();
            let swapped = crate::layout::references::swap_ids(root, &files, &ids)
                .map_err(|error| PackageError::new(error.to_string()))?;
            ejected.rewritten.extend(
                swapped
                    .into_iter()
                    .filter(|file| !ejected.written.contains(file)),
            );
            ejected.rewritten.sort();
            ejected.rewritten.dedup();
        }
        Piece::File { path, .. } => {
            let from = package_root.join(path);
            if !asterune_platform::fs::exists(&from) {
                return Err(PackageError::new(format!("{package} has no '{path}'")));
            }
            let to = root.join(project_path(package, path)?);
            if asterune_platform::fs::exists(&to) {
                return Err(PackageError::new(format!(
                    "{} is the project's already",
                    relative(&to)
                )));
            }
            let mut written = Vec::new();
            copy_tree(&from, &to, &mut written)?;
            ejected.written = written.iter().map(|path| relative(path)).collect();
        }
    }
    Ok(ejected)
}

pub fn compare_file(
    root: &Path,
    package: &PackageName,
    path: &str,
) -> Result<(String, Option<String>), PackageError> {
    let package_root = package_root(root, package)?;
    let theirs = asterune_platform::fs::read_to_string(package_root.join(path))
        .map_err(|error| PackageError::new(format!("{package}/{path}: {error}")))?;
    let ours = asterune_platform::fs::read_to_string(root.join(project_path(package, path)?)).ok();
    Ok((theirs, ours))
}

pub fn scene_overrides(
    root: &Path,
    package: &PackageName,
    key: &str,
) -> Result<Vec<(String, String)>, PackageError> {
    let from_key = crate::scene::package_key(package, key);
    let references = crate::layout::references::scene_references(root, &from_key)
        .map_err(|error| PackageError::new(error.to_string()))?;
    let mut out = Vec::new();
    for reference in references
        .iter()
        .filter(|reference| reference.how == "instance")
    {
        let text =
            asterune_platform::fs::read_to_string(root.join(&reference.file)).unwrap_or_default();
        let overrides = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|json| {
                json.get("scene")
                    .and_then(|link| link.get("overrides"))
                    .cloned()
            })
            .map_or_else(|| "{}".to_owned(), |overrides| overrides.to_string());
        out.push((reference.file.clone(), overrides));
    }
    Ok(out)
}

pub fn update_report(root: &Path) -> Result<Vec<String>, PackageError> {
    super::preview::lost_overrides(root, None)
}
