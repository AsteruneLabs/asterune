pub mod authoring;
pub mod eject;
pub mod lock;
pub mod manifest;
pub mod preview;
pub mod resolve;
pub mod store;
pub mod switches;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

pub use lock::{LOCK_FILE, Lock, LockedPackage, LockedSource};
pub use manifest::{
    Dependency, GitRef, Language, PACKAGE_FILE, PackageManifest, PackageName, Permission, Role,
    Source,
};
pub use resolve::{Mode, Resolution, ResolvedPackage, resolve};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageError(pub String);

impl PackageError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PackageError {}

pub fn project_requirements(
    root: &Path,
) -> Result<BTreeMap<PackageName, Dependency>, PackageError> {
    let value = crate::layout::manifest::read_value(root)
        .map_err(|error| PackageError::new(error.to_string()))?;
    manifest::dependencies_from_json(value.get("packages"), crate::layout::MANIFEST_FILE)
}

pub fn project_language(root: &Path) -> Language {
    let rust = crate::layout::manifest::read_value(root)
        .ok()
        .and_then(|value| {
            value
                .get("runtime")?
                .get("language")?
                .as_str()
                .map(str::to_owned)
        })
        .is_some_and(|language| language == "rust");
    if rust {
        Language::Rust
    } else {
        Language::Astra
    }
}

pub fn write_requirements(
    root: &Path,
    requirements: &BTreeMap<PackageName, Dependency>,
) -> Result<(), PackageError> {
    let mut value = crate::layout::manifest::read_value(root)
        .map_err(|error| PackageError::new(error.to_string()))?;
    let object = value.as_object_mut().expect("a manifest is an object");
    if requirements.is_empty() {
        object.remove("packages");
    } else {
        object.insert(
            "packages".into(),
            serde_json::Value::Object(
                requirements
                    .iter()
                    .map(|(name, dependency)| (name.to_string(), dependency.to_json()))
                    .collect(),
            ),
        );
    }
    let path = root.join(crate::layout::MANIFEST_FILE);
    asterune_fs::atomic::write(
        &path,
        crate::layout::manifest::manifest_text(&value).as_bytes(),
    )
    .map_err(|error| PackageError::new(format!("{}: {error}", path.display())))
}

pub fn resolve_project(root: &Path) -> Result<Resolution, PackageError> {
    resolve(
        root,
        &project_requirements(root)?,
        Some(project_language(root)),
        Mode::Locked,
    )
}

pub fn component_definitions(
    root: &Path,
) -> Result<Vec<(String, crate::instance::ecs::ComponentDef)>, PackageError> {
    const SUFFIX: &str = ".component.astra";
    let mut found = Vec::new();
    for (package, folder) in resolve_project(root)?.folders() {
        let mut pending: Vec<std::path::PathBuf> = crate::layout::GAME_ROOTS
            .iter()
            .map(|home| folder.join(home))
            .collect();
        let mut files = Vec::new();
        while let Some(directory) = pending.pop() {
            for entry in asterune_platform::fs::read_dir(directory)
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = entry.path();
                if asterune_platform::fs::is_dir(&path) {
                    pending.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files.sort();
        for file in files {
            let name = file
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(SUFFIX));
            if let Some(name) = name
                && let Ok(source) = asterune_platform::fs::read_to_string(&file)
                && let Ok(schema) = crate::instance::ecs::definition::evaluate_with(&source, None)
            {
                found.push((package.clone(), schema.named(name)));
            }
        }
    }
    Ok(found)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LockStatus {
    pub stale: Vec<String>,
    pub not_fetched: Vec<String>,
}

impl LockStatus {
    pub fn is_clear(&self) -> bool {
        self.stale.is_empty() && self.not_fetched.is_empty()
    }
}

pub fn lock_status(root: &Path) -> LockStatus {
    let mut status = LockStatus::default();
    let requirements = project_requirements(root).unwrap_or_default();
    let lock = Lock::read(root).ok().flatten().unwrap_or_default();
    for (name, dependency) in &requirements {
        match lock.get(name) {
            None => status.stale.push(name.to_string()),
            Some(locked)
                if dependency
                    .range
                    .as_ref()
                    .is_some_and(|range| !range.matches(&locked.version)) =>
            {
                status.stale.push(name.to_string())
            }
            Some(_) => {}
        }
    }
    for locked in &lock.packages {
        match &locked.source {
            LockedSource::Git { .. } if store::cached(&locked.hash).is_none() => {
                status.not_fetched.push(locked.name.to_string())
            }
            LockedSource::Path(path) => {
                let moved = PackageManifest::read(&root.join(path)).is_ok_and(|manifest| {
                    manifest.name != locked.name || manifest.version != locked.version
                });
                if moved {
                    status.stale.push(locked.name.to_string());
                }
            }
            _ => {}
        }
    }
    status
}

pub fn project_folders(root: &Path) -> Vec<(String, std::path::PathBuf)> {
    resolve_project(root)
        .map(|resolution| resolution.folders())
        .unwrap_or_default()
}

pub fn update_project(
    root: &Path,
    refresh: Option<&BTreeSet<PackageName>>,
) -> Result<Resolution, PackageError> {
    let lock = Lock::read(root)?;
    let resolution = resolve(
        root,
        &project_requirements(root)?,
        Some(project_language(root)),
        Mode::Update {
            lock: lock.as_ref(),
            refresh,
            pins: None,
        },
    )?;
    resolution.lock().write(root)?;
    Ok(resolution)
}

pub fn fetch_project(root: &Path) -> Result<usize, PackageError> {
    let Some(lock) = Lock::read(root)? else {
        return Ok(0);
    };
    let mut fetched = 0;
    for package in &lock.packages {
        if let LockedSource::Git { url, commit, .. } = &package.source
            && store::cached(&package.hash).is_none()
        {
            store::fetch_git(url, commit, Some(&package.hash))?;
            fetched += 1;
        }
    }
    Ok(fetched)
}

pub fn add_requirement(
    root: &Path,
    name: &PackageName,
    dependency: Dependency,
) -> Result<Resolution, PackageError> {
    let mut requirements = project_requirements(root)?;
    let previous = requirements.insert(name.clone(), dependency);
    write_requirements(root, &requirements)?;
    match update_project(root, Some(&BTreeSet::from([name.clone()]))) {
        Ok(resolution) => Ok(resolution),
        Err(error) => {
            match previous {
                Some(previous) => requirements.insert(name.clone(), previous),
                None => requirements.remove(name),
            };
            write_requirements(root, &requirements)?;
            Err(error)
        }
    }
}

pub fn add_offered(root: &Path, offered: &preview::Offered) -> Result<Resolution, PackageError> {
    let name = &offered.manifest.name;
    let mut requirements = project_requirements(root)?;
    let previous = requirements.insert(name.clone(), offered.dependency.clone());
    write_requirements(root, &requirements)?;
    let exact = semver::VersionReq::parse(&format!("={}", offered.manifest.version))
        .map_err(|error| PackageError::new(error.to_string()))?;
    let pins = BTreeMap::from([(name.clone(), exact)]);
    let outcome = (|| {
        let lock = Lock::read(root)?;
        let resolution = resolve(
            root,
            &requirements,
            Some(project_language(root)),
            Mode::Update {
                lock: lock.as_ref(),
                refresh: Some(&BTreeSet::from([name.clone()])),
                pins: Some(&pins),
            },
        )?;
        let added = resolution.get(name).expect("the added package resolved");
        let commit = match &added.locked.source {
            LockedSource::Git { commit, .. } => Some(commit),
            _ => None,
        };
        if added.manifest != offered.manifest
            || (offered.commit.is_some() && commit != offered.commit.as_ref())
        {
            return Err(PackageError::new(format!(
                "{name} changed since it was read: check it again before adding it"
            )));
        }
        resolution.lock().write(root)?;
        Ok(resolution)
    })();
    if outcome.is_err() {
        match previous {
            Some(previous) => requirements.insert(name.clone(), previous),
            None => requirements.remove(name),
        };
        write_requirements(root, &requirements)?;
    }
    outcome
}

pub fn remove_requirement(root: &Path, name: &PackageName) -> Result<Resolution, PackageError> {
    let mut requirements = project_requirements(root)?;
    if requirements.remove(name).is_none() {
        return Err(PackageError::new(format!(
            "the project does not list {name}"
        )));
    }
    write_requirements(root, &requirements)?;
    update_project(root, Some(&BTreeSet::new()))
}

pub fn bundled_caret(name: &PackageName) -> Result<semver::VersionReq, PackageError> {
    let manifest = PackageManifest::read(&store::bundled_dir(name))?;
    semver::VersionReq::parse(&format!("^{}", manifest.version))
        .map_err(|error| PackageError::new(error.to_string()))
}
