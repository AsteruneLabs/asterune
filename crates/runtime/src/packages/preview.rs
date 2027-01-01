use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::lock::{Lock, LockedSource};
use super::manifest::{
    Dependency, GitRef, Language, PackageManifest, PackageName, Permission, Source,
};
use super::resolve::{Mode, Resolution, resolve};
use super::{
    PackageError, project_language, project_requirements, resolve_project, store,
    write_requirements,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub name: PackageName,
    pub from: Option<semver::Version>,
    pub to: Option<semver::Version>,
    pub source: String,
    pub changelog: Option<String>,
    pub new_permissions: Vec<Permission>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdatePreview {
    pub resolution: Resolution,
    pub requirement: Option<(PackageName, Dependency)>,
    pub changes: Vec<Change>,
    pub lost: Vec<String>,
    based_on: (BTreeMap<PackageName, Dependency>, Option<Lock>),
}

pub fn preview_update(
    root: &Path,
    refresh: Option<&BTreeSet<PackageName>>,
    to: Option<(&PackageName, &semver::Version)>,
) -> Result<UpdatePreview, PackageError> {
    let mut requirements = project_requirements(root)?;
    let listed = requirements.clone();
    let mut requirement = None;
    if let Some((name, version)) = to {
        let dependency = requirements
            .get_mut(name)
            .ok_or_else(|| PackageError::new(format!("the project does not list {name}")))?;
        dependency.range = Some(caret(version)?);
        requirement = Some((name.clone(), dependency.clone()));
    }
    let lock = Lock::read(root)?;
    let based_on = (listed, lock.clone());
    let before = lock.clone().unwrap_or_default();
    let now = resolve_project(root).ok();
    let resolution = resolve(
        root,
        &requirements,
        Some(project_language(root)),
        Mode::Update {
            lock: lock.as_ref(),
            refresh,
            pins: None,
        },
    )?;
    let after = resolution.lock();
    let mut changes = Vec::new();
    for package in &after.packages {
        let old = before.get(&package.name);
        if old.is_some_and(|old| old.version == package.version && old.hash == package.hash) {
            continue;
        }
        let resolved = resolution
            .get(&package.name)
            .expect("a locked package resolved");
        let had: Vec<Permission> = now
            .as_ref()
            .and_then(|now| now.get(&package.name))
            .map(|old| old.manifest.permissions.clone())
            .unwrap_or_default();
        changes.push(Change {
            name: package.name.clone(),
            from: old.map(|old| old.version.clone()),
            to: Some(package.version.clone()),
            source: package.source.to_string(),
            changelog: changelog_between(
                &resolved.root,
                old.map(|old| &old.version),
                &package.version,
            ),
            new_permissions: resolved
                .manifest
                .permissions
                .iter()
                .copied()
                .filter(|permission| !had.contains(permission))
                .collect(),
        });
    }
    for package in &before.packages {
        if after.get(&package.name).is_none() {
            changes.push(Change {
                name: package.name.clone(),
                from: Some(package.version.clone()),
                to: None,
                source: package.source.to_string(),
                changelog: None,
                new_permissions: Vec::new(),
            });
        }
    }
    let lost = if changes.is_empty() {
        Vec::new()
    } else {
        let folders: BTreeMap<String, PathBuf> = resolution.folders().into_iter().collect();
        let already: BTreeSet<String> = super::eject::update_report(root)?.into_iter().collect();
        lost_overrides(root, Some(&folders))?
            .into_iter()
            .filter(|line| !already.contains(line))
            .collect()
    };
    Ok(UpdatePreview {
        resolution,
        requirement,
        changes,
        lost,
        based_on,
    })
}

pub fn apply_update(root: &Path, preview: &UpdatePreview) -> Result<(), PackageError> {
    let mut requirements = project_requirements(root)?;
    if (&requirements, &Lock::read(root)?) != (&preview.based_on.0, &preview.based_on.1) {
        return Err(PackageError::new(
            "the project's packages changed since this update was worked out: check for it again",
        ));
    }
    if let Some((name, dependency)) = &preview.requirement
        && let Some(listed) = requirements.get_mut(name)
    {
        listed.range = dependency.range.clone();
        write_requirements(root, &requirements)?;
    }
    preview.resolution.lock().write(root)
}

pub(super) fn lost_overrides(
    root: &Path,
    packages: Option<&BTreeMap<String, PathBuf>>,
) -> Result<Vec<String>, PackageError> {
    let mut report = Vec::new();
    let keys =
        crate::layout::scene_keys(root).map_err(|error| PackageError::new(error.to_string()))?;
    let options = crate::layout::ReadOptions {
        cache: false,
        packages,
        ..Default::default()
    };
    for key in keys {
        match crate::layout::read_scene_world_with(root, &key, &options) {
            Ok((_, files, _)) => report.extend(files.warnings.into_iter().filter(|warning| {
                warning.contains("an override names") && warning.contains(", which @")
            })),
            Err(error) => report.push(format!("scene '{key}': {error}")),
        }
    }
    report.sort();
    report.dedup();
    Ok(report)
}

fn caret(version: &semver::Version) -> Result<semver::VersionReq, PackageError> {
    semver::VersionReq::parse(&format!("^{version}"))
        .map_err(|error| PackageError::new(error.to_string()))
}

fn heading_version(line: &str) -> Option<semver::Version> {
    let rest = line.strip_prefix("## ")?.trim();
    let word = rest.split_whitespace().next()?;
    let word = word.trim_start_matches('[').trim_end_matches(']');
    semver::Version::parse(word.strip_prefix('v').unwrap_or(word)).ok()
}

pub fn changelog_between(
    folder: &Path,
    from: Option<&semver::Version>,
    to: &semver::Version,
) -> Option<String> {
    let text = asterune_platform::fs::read_to_string(folder.join("CHANGELOG.md")).ok()?;
    let mut out: Vec<&str> = Vec::new();
    let mut taking = false;
    for line in text.lines() {
        if line.starts_with("## ") {
            taking = heading_version(line)
                .is_some_and(|version| version <= *to && from.is_none_or(|from| version > *from));
        }
        if taking {
            out.push(line);
        }
    }
    let joined = out.join("\n").trim().to_owned();
    (!joined.is_empty()).then_some(joined)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newer {
    pub name: PackageName,
    pub locked: semver::Version,
    pub newest: semver::Version,
    pub in_range: bool,
}

pub fn newer_versions(root: &Path) -> Result<Vec<Newer>, PackageError> {
    let Some(lock) = Lock::read(root)? else {
        return Ok(Vec::new());
    };
    let requirements = project_requirements(root)?;
    let mut out = Vec::new();
    for package in &lock.packages {
        let newest = match &package.source {
            LockedSource::Bundled => PackageManifest::read(&store::bundled_dir(&package.name))
                .ok()
                .map(|manifest| manifest.version),
            LockedSource::Path(path) => PackageManifest::read(&root.join(path))
                .ok()
                .map(|manifest| manifest.version),
            LockedSource::Git { url, .. } => store::version_tags(url)?
                .into_iter()
                .map(|(version, _)| version)
                .max(),
        };
        if let Some(newest) = newest.filter(|newest| *newest > package.version) {
            let in_range = requirements
                .get(&package.name)
                .and_then(|dependency| dependency.range.as_ref())
                .is_none_or(|range| range.matches(&newest));
            out.push(Newer {
                name: package.name.clone(),
                locked: package.version.clone(),
                newest,
                in_range,
            });
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    pub references: Vec<crate::layout::Reference>,
    pub packages: Vec<PackageName>,
    pub copies: Vec<String>,
}

pub fn uses(root: &Path, name: &PackageName) -> Result<Uses, PackageError> {
    let lock = Lock::read(root)?.unwrap_or_default();
    let own = lock.get(name).and_then(|locked| match &locked.source {
        LockedSource::Bundled => Some(store::bundled_dir(name)),
        LockedSource::Path(path) => Some(root.join(path)),
        LockedSource::Git { .. } => store::cached(&locked.hash),
    });
    let references = crate::layout::package_references(root, &name.to_string(), own.as_deref());
    let packages = lock
        .packages
        .iter()
        .filter(|package| package.dependencies.contains(name))
        .map(|package| package.name.clone())
        .collect();
    let mut copies = Vec::new();
    for game_root in crate::layout::GAME_ROOTS {
        let folder = root
            .join(game_root)
            .join("Packages")
            .join(format!("@{}", name.scope))
            .join(&name.name);
        if asterune_platform::fs::is_dir(&folder) {
            copies.push(crate::layout::relative_path(root, &folder));
        }
    }
    Ok(Uses {
        references,
        packages,
        copies,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    Engine(PackageName),
    Git {
        url: String,
        version: semver::Version,
    },
    Folder(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub manifest: PackageManifest,
    pub dependency: Dependency,
    pub refused: Option<String>,
    pub commit: Option<String>,
}

pub fn offer(root: &Path, offer: &Offer) -> Result<Offered, PackageError> {
    let mut commit = None;
    let (manifest, dependency) = match offer {
        Offer::Engine(name) => {
            let manifest = PackageManifest::read(&store::bundled_dir(name))?;
            let range = caret(&manifest.version)?;
            (
                manifest,
                Dependency {
                    source: Source::Bundled,
                    range: Some(range),
                    off: Vec::new(),
                },
            )
        }
        Offer::Git { url, version } => {
            let tag = store::version_tags(url)?
                .into_iter()
                .find(|(tagged, _)| tagged == version)
                .map(|(_, tag)| tag)
                .ok_or_else(|| PackageError::new(format!("{url} has no tag for {version}")))?;
            let (fetched, _, folder) = store::fetch_git(url, &tag, None)?;
            commit = Some(fetched);
            let manifest = PackageManifest::read(&folder)?;
            let source = Source::Git {
                url: url.clone(),
                reference: GitRef::Newest,
            };
            (
                manifest,
                Dependency {
                    source,
                    range: Some(caret(version)?),
                    off: Vec::new(),
                },
            )
        }
        Offer::Folder(path) => {
            let folder = if path.is_absolute() {
                path.clone()
            } else {
                root.join(path)
            };
            let manifest = PackageManifest::read(&folder)?;
            let relative = super::resolve::relative_to(&folder, root);
            (
                manifest,
                Dependency {
                    source: Source::Path(PathBuf::from(relative)),
                    range: None,
                    off: Vec::new(),
                },
            )
        }
    };
    let language = project_language(root);
    let refused = if project_requirements(root)?.contains_key(&manifest.name) {
        Some(format!("the project uses {} already", manifest.name))
    } else if manifest.name.is_engine() && !matches!(offer, Offer::Engine(_)) {
        Some(format!(
            "{} is in the engine's scope: only the engine ships @asterune packages",
            manifest.name
        ))
    } else if language == Language::Astra && !manifest.ships(Language::Astra) {
        Some(format!(
            "{} ships only Rust: an Astra project cannot use it",
            manifest.name
        ))
    } else {
        None
    };
    Ok(Offered {
        manifest,
        dependency,
        refused,
        commit,
    })
}

pub fn git_versions(url: &str) -> Result<Vec<semver::Version>, PackageError> {
    let mut versions: Vec<semver::Version> = store::version_tags(url)?
        .into_iter()
        .map(|(version, _)| version)
        .collect();
    versions.reverse();
    if versions.is_empty() {
        return Err(PackageError::new(format!(
            "{url} has no version tags (v1.2.0 or 1.2.0)"
        )));
    }
    Ok(versions)
}
