use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::PackageError;
use super::lock::{Lock, LockedPackage, LockedSource};
use super::manifest::{Dependency, GitRef, Language, PackageManifest, PackageName, Source};
use super::store;

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPackage {
    pub manifest: PackageManifest,
    pub root: PathBuf,
    pub locked: LockedPackage,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolution {
    pub packages: Vec<ResolvedPackage>,
}

impl Resolution {
    pub fn get(&self, name: &PackageName) -> Option<&ResolvedPackage> {
        self.packages
            .iter()
            .find(|package| &package.manifest.name == name)
    }

    pub fn folders(&self) -> Vec<(String, std::path::PathBuf)> {
        self.packages
            .iter()
            .map(|package| (package.manifest.name.to_string(), package.root.clone()))
            .collect()
    }

    pub fn lock(&self) -> Lock {
        let mut packages: Vec<LockedPackage> = self
            .packages
            .iter()
            .map(|package| package.locked.clone())
            .collect();
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        Lock { packages }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Mode<'a> {
    Locked,
    Update {
        lock: Option<&'a Lock>,
        refresh: Option<&'a BTreeSet<PackageName>>,
        pins: Option<&'a BTreeMap<PackageName, semver::VersionReq>>,
    },
}

#[derive(Clone, Debug)]
struct Requirement {
    by: String,
    dependency: Dependency,
    base: PathBuf,
}

pub(super) fn relative_to(path: &Path, base: &Path) -> String {
    let path = asterune_fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let base = asterune_fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let mut common = 0;
    let path_parts: Vec<_> = path.components().collect();
    let base_parts: Vec<_> = base.components().collect();
    while common < path_parts.len()
        && common < base_parts.len()
        && path_parts[common] == base_parts[common]
    {
        common += 1;
    }
    if common == 0 {
        return path.to_string_lossy().replace('\\', "/");
    }
    let mut out: Vec<String> = base_parts[common..]
        .iter()
        .map(|_| "..".to_owned())
        .collect();
    out.extend(
        path_parts[common..]
            .iter()
            .map(|part| part.as_os_str().to_string_lossy().into_owned()),
    );
    if out.is_empty() {
        ".".into()
    } else {
        out.join("/")
    }
}

fn check_built_in(name: &PackageName, requirement: &Requirement) -> Result<(), PackageError> {
    if !matches!(requirement.dependency.source, Source::Bundled) {
        return Err(PackageError::new(format!(
            "{name} is built into the engine; {} cannot take it from {}",
            requirement.by,
            requirement.dependency.source.describe()
        )));
    }
    let version = super::manifest::built_in_version(name);
    if let Some(range) = &requirement.dependency.range
        && !range.matches(&version)
    {
        return Err(PackageError::new(format!(
            "{name}: {} wants {range}, and this engine has {version}",
            requirement.by
        )));
    }
    Ok(())
}

fn check_language(
    manifest: &PackageManifest,
    language: Option<Language>,
) -> Result<(), PackageError> {
    if language == Some(Language::Astra) && !manifest.ships(Language::Astra) {
        return Err(PackageError::new(format!(
            "{} ships only Rust: an Astra project cannot use it",
            manifest.name
        )));
    }
    Ok(())
}

fn range_text(range: &Option<semver::VersionReq>) -> String {
    range
        .as_ref()
        .map_or("any version".to_owned(), ToString::to_string)
}

pub fn resolve(
    project: &Path,
    requirements: &BTreeMap<PackageName, Dependency>,
    language: Option<Language>,
    mode: Mode<'_>,
) -> Result<Resolution, PackageError> {
    match mode {
        Mode::Locked => resolve_locked(project, requirements, language),
        Mode::Update {
            lock,
            refresh,
            pins,
        } => {
            let mut narrowed: BTreeMap<PackageName, Vec<semver::VersionReq>> = pins
                .into_iter()
                .flatten()
                .map(|(name, range)| (name.clone(), vec![range.clone()]))
                .collect();
            for _ in 0..32 {
                match resolve_once(project, requirements, language, lock, refresh, &narrowed)? {
                    Ok(resolution) => return Ok(resolution),
                    Err((name, range)) => narrowed.entry(name).or_default().push(range),
                }
            }
            Err(PackageError::new(
                "resolution did not settle: the ranges keep moving each other",
            ))
        }
    }
}

type Retry = (PackageName, semver::VersionReq);

fn resolve_once(
    project: &Path,
    requirements: &BTreeMap<PackageName, Dependency>,
    language: Option<Language>,
    lock: Option<&Lock>,
    refresh: Option<&BTreeSet<PackageName>>,
    narrowed: &BTreeMap<PackageName, Vec<semver::VersionReq>>,
) -> Result<Result<Resolution, Retry>, PackageError> {
    let mut chosen: BTreeMap<PackageName, (ResolvedPackage, Requirement)> = BTreeMap::new();
    let mut work: Vec<(PackageName, Requirement)> = requirements
        .iter()
        .rev()
        .map(|(name, dependency)| {
            (
                name.clone(),
                Requirement {
                    by: "the project".into(),
                    dependency: dependency.clone(),
                    base: project.to_path_buf(),
                },
            )
        })
        .collect();
    while let Some((name, requirement)) = work.pop() {
        if super::manifest::is_built_in(&name) {
            check_built_in(&name, &requirement)?;
            continue;
        }
        if let Some((package, first)) = chosen.get(&name) {
            let mut pinned = None;
            let same_source = match (&first.dependency.source, &requirement.dependency.source) {
                (Source::Bundled, Source::Bundled) => true,
                (Source::Path(a), Source::Path(b)) => {
                    let a = asterune_fs::canonicalize(first.base.join(a)).ok();
                    a.is_some() && a == asterune_fs::canonicalize(requirement.base.join(b)).ok()
                }
                (
                    Source::Git {
                        url: a,
                        reference: first_ref,
                    },
                    Source::Git { url: b, reference },
                ) if a == b => {
                    let LockedSource::Git { commit, .. } = &package.locked.source else {
                        unreachable!()
                    };
                    let agrees = matches!(reference, GitRef::Newest)
                        || reference == first_ref
                        || reference.admits(commit, None)
                        || match reference {
                            GitRef::Tag(name) | GitRef::Rev(name) => {
                                &store::fetch_git(b, name, None)?.0 == commit
                            }
                            GitRef::Newest => true,
                        };
                    if !agrees {
                        return Err(PackageError::new(format!(
                            "{name}: {} pins {b} at {}, and {} takes another commit of it",
                            requirement.by,
                            reference.pin().unwrap_or_default(),
                            first.by
                        )));
                    }
                    pinned = reference.pin();
                    true
                }
                _ => false,
            };
            if !same_source {
                return Err(PackageError::new(format!(
                    "{name} is asked for from {} by {} and from {} by {}: a project uses one",
                    first.dependency.source.describe(),
                    first.by,
                    requirement.dependency.source.describe(),
                    requirement.by
                )));
            }
            if let Some(range) = &requirement.dependency.range
                && !range.matches(&package.manifest.version)
            {
                if matches!(
                    &first.dependency.source,
                    Source::Git {
                        reference: GitRef::Newest,
                        ..
                    }
                ) {
                    return Ok(Err((name, range.clone())));
                }
                return Err(PackageError::new(format!(
                    "{name}: {} wants {}, {} wants {}, and {} has {}",
                    first.by,
                    range_text(&first.dependency.range),
                    requirement.by,
                    range,
                    requirement.dependency.source.describe(),
                    package.manifest.version
                )));
            }
            if let Some(pinned) = pinned
                && let Some((package, _)) = chosen.get_mut(&name)
                && let LockedSource::Git { pin, .. } = &mut package.locked.source
                && pin.is_none()
            {
                *pin = Some(pinned);
            }
            continue;
        }
        let keep_locked = refresh.is_some_and(|refresh| !refresh.contains(&name));
        let locked = lock
            .and_then(|lock| lock.get(&name))
            .filter(|_| keep_locked);
        let (root, source) = match &requirement.dependency.source {
            Source::Bundled => (store::bundled_dir(&name), LockedSource::Bundled),
            Source::Path(path) => {
                let root = requirement.base.join(path);
                let written = relative_to(&root, project);
                (root, LockedSource::Path(written))
            }
            Source::Git { url, reference } => {
                let ranges: Vec<&semver::VersionReq> = requirement
                    .dependency
                    .range
                    .iter()
                    .chain(narrowed.get(&name).into_iter().flatten())
                    .collect();
                let reuse = locked.filter(|locked| {
                    matches!(&locked.source, LockedSource::Git { url: locked_url, commit, pin }
                        if locked_url == url && reference.admits(commit, pin.as_deref()))
                        && ranges.iter().all(|range| range.matches(&locked.version))
                });
                let (commit, _, dir) = match (reuse, reference) {
                    (Some(locked), _) => {
                        let LockedSource::Git { commit, .. } = &locked.source else {
                            unreachable!()
                        };
                        store::fetch_git(url, commit, Some(&locked.hash))?
                    }
                    (None, GitRef::Tag(tag)) => store::fetch_git(url, tag, None)?,
                    (None, GitRef::Rev(rev)) => store::fetch_git(url, rev, None)?,
                    (None, GitRef::Newest) => {
                        let tag = store::version_tags(url)?
                            .into_iter()
                            .rev()
                            .find(|(version, _)| ranges.iter().all(|range| range.matches(version)))
                            .map(|(_, tag)| tag)
                            .ok_or_else(|| {
                                PackageError::new(format!(
                                    "{name}: {url} has no version tag in {}",
                                    ranges
                                        .iter()
                                        .map(ToString::to_string)
                                        .collect::<Vec<_>>()
                                        .join(" and ")
                                ))
                            })?;
                        store::fetch_git(url, &tag, None)?
                    }
                };
                (
                    dir,
                    LockedSource::Git {
                        url: url.clone(),
                        commit,
                        pin: reference.pin(),
                    },
                )
            }
        };
        if !asterune_platform::fs::is_file(root.join(super::manifest::PACKAGE_FILE)) {
            return Err(PackageError::new(format!(
                "{name} (asked for by {}) is not in {}",
                requirement.by,
                requirement.dependency.source.describe()
            )));
        }
        let manifest = PackageManifest::read(&root)?;
        if manifest.name != name {
            return Err(PackageError::new(format!(
                "{} holds {}, not {name}",
                requirement.dependency.source.describe(),
                manifest.name
            )));
        }
        if let Some(range) = &requirement.dependency.range
            && !range.matches(&manifest.version)
        {
            return Err(PackageError::new(format!(
                "{name}: {} wants {range}, and {} has {}",
                requirement.by,
                requirement.dependency.source.describe(),
                manifest.version
            )));
        }
        check_language(&manifest, language)?;
        let hash = store::content_hash(&root)?;
        for (dependency_name, dependency) in manifest.dependencies.iter().rev() {
            work.push((
                dependency_name.clone(),
                Requirement {
                    by: format!("{name} {}", manifest.version),
                    dependency: dependency.clone(),
                    base: root.clone(),
                },
            ));
        }
        let locked = LockedPackage {
            name: name.clone(),
            version: manifest.version.clone(),
            source,
            hash,
            dependencies: manifest.dependencies.keys().cloned().collect(),
        };
        chosen.insert(
            name,
            (
                ResolvedPackage {
                    manifest,
                    root,
                    locked,
                },
                requirement,
            ),
        );
    }
    let packages: BTreeMap<PackageName, ResolvedPackage> = chosen
        .into_iter()
        .map(|(name, (package, _))| (name, package))
        .collect();
    Ok(Ok(Resolution {
        packages: in_dependency_order(packages)?,
    }))
}

fn resolve_locked(
    project: &Path,
    requirements: &BTreeMap<PackageName, Dependency>,
    language: Option<Language>,
) -> Result<Resolution, PackageError> {
    let lock = match Lock::read(project)? {
        Some(lock) => lock,
        None if requirements.is_empty() => return Ok(Resolution::default()),
        None => {
            return Err(PackageError::new(format!(
                "{} lists packages and has no {}: run `asterune package update`",
                project.display(),
                super::lock::LOCK_FILE
            )));
        }
    };
    let mut work: Vec<(PackageName, Requirement)> = requirements
        .iter()
        .rev()
        .map(|(name, dependency)| {
            (
                name.clone(),
                Requirement {
                    by: "the project".into(),
                    dependency: dependency.clone(),
                    base: project.to_path_buf(),
                },
            )
        })
        .collect();
    let mut packages = BTreeMap::new();
    while let Some((name, requirement)) = work.pop() {
        if super::manifest::is_built_in(&name) {
            check_built_in(&name, &requirement)?;
            continue;
        }
        let stale =
            |why: String| PackageError::new(format!("{why}: run `asterune package update`"));
        let Some(locked) = lock.get(&name) else {
            return Err(stale(format!(
                "{name} (asked for by {}) is not in {}",
                requirement.by,
                super::lock::LOCK_FILE
            )));
        };
        if let Some(range) = &requirement.dependency.range
            && !range.matches(&locked.version)
        {
            return Err(stale(format!(
                "{name} is locked at {}, outside the {range} {} asks for",
                locked.version, requirement.by
            )));
        }
        if !locked_from(project, &requirement, &locked.source) {
            return Err(stale(format!(
                "{name} is locked from {}, and {} asks for it from {}",
                locked.source,
                requirement.by,
                requirement.dependency.source.describe()
            )));
        }
        if packages.contains_key(&name) {
            continue;
        }
        let root = match &locked.source {
            LockedSource::Bundled => store::bundled_dir(&locked.name),
            LockedSource::Path(path) => project.join(path),
            LockedSource::Git { url, commit, .. } => store::cached(&locked.hash).ok_or_else(|| {
                PackageError::new(format!(
                    "{} ({url} at {commit}) is not in this machine's package cache: run `asterune package fetch`",
                    locked.name
                ))
            })?,
        };
        let manifest = PackageManifest::read(&root)?;
        if manifest.name != locked.name || manifest.version != locked.version {
            return Err(PackageError::new(format!(
                "{} is locked at {}, and {} now holds {} {}: run `asterune package update`",
                locked.name,
                locked.version,
                root.display(),
                manifest.name,
                manifest.version
            )));
        }
        check_language(&manifest, language)?;
        for (dependency_name, dependency) in manifest.dependencies.iter().rev() {
            work.push((
                dependency_name.clone(),
                Requirement {
                    by: format!("{name} {}", manifest.version),
                    dependency: dependency.clone(),
                    base: root.clone(),
                },
            ));
        }
        packages.insert(
            locked.name.clone(),
            ResolvedPackage {
                manifest,
                root,
                locked: locked.clone(),
            },
        );
    }
    Ok(Resolution {
        packages: in_dependency_order(packages)?,
    })
}

fn locked_from(project: &Path, requirement: &Requirement, source: &LockedSource) -> bool {
    match (&requirement.dependency.source, source) {
        (Source::Bundled, LockedSource::Bundled) => true,
        (Source::Path(path), LockedSource::Path(locked)) => {
            let asked = requirement.base.join(path);
            let at = project.join(locked);
            asterune_fs::canonicalize(&asked)
                .ok()
                .zip(asterune_fs::canonicalize(&at).ok())
                .is_some_and(|(asked, at)| asked == at)
        }
        (
            Source::Git { url, reference },
            LockedSource::Git {
                url: locked,
                commit,
                pin,
            },
        ) => url == locked && reference.admits(commit, pin.as_deref()),
        _ => false,
    }
}

fn in_dependency_order(
    mut packages: BTreeMap<PackageName, ResolvedPackage>,
) -> Result<Vec<ResolvedPackage>, PackageError> {
    let mut out = Vec::new();
    let mut placed: BTreeSet<PackageName> = BTreeSet::new();
    while !packages.is_empty() {
        let ready: Vec<PackageName> = packages
            .iter()
            .filter(|(_, package)| {
                package.locked.dependencies.iter().all(|dependency| {
                    placed.contains(dependency) || !packages.contains_key(dependency)
                })
            })
            .map(|(name, _)| name.clone())
            .collect();
        if ready.is_empty() {
            let names: Vec<String> = packages.keys().map(ToString::to_string).collect();
            return Err(PackageError::new(format!(
                "these packages need each other: {}",
                names.join(", ")
            )));
        }
        for name in ready {
            if let Some(package) = packages.remove(&name) {
                placed.insert(name);
                out.push(package);
            }
        }
    }
    Ok(out)
}
