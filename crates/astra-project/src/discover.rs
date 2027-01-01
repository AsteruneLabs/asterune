use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::manifest::{self, Error};
use crate::package::{self, Package, is_astra, skipped_dir};

pub const DERIVED_PACKAGES: &str = ".asterune/astra/packages";

#[derive(Debug, Default)]
pub struct Found {
    pub packages: Vec<Package>,
    pub loose: Vec<PathBuf>,
    pub errors: Vec<Error>,
}

pub fn discover(root: &Path) -> Found {
    let mut found = Found::default();
    let mut files = Vec::new();
    walk(root, &mut found, &mut files);
    let held: HashSet<&PathBuf> = found.packages.iter().flat_map(Package::files).collect();
    found.loose = files
        .into_iter()
        .filter(|file| !held.contains(file))
        .collect();
    found
}

fn walk(dir: &Path, found: &mut Found, files: &mut Vec<PathBuf>) {
    match manifest::read(dir) {
        Ok(Some(manifest)) => found.packages.push(package::scan(manifest)),
        Ok(None) => {}
        Err(error) => found.errors.push(error),
    }
    let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if !skipped_dir(&name) {
                walk(&path, found, files);
            }
        } else if is_astra(&name) {
            files.push(path);
        }
    }
}

pub fn derived_packages(game: &Path) -> Vec<Package> {
    let mut packages = Vec::new();
    let base = game.join(DERIVED_PACKAGES);
    for scope in asterune_platform::fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
    {
        for package in asterune_platform::fs::read_dir(scope.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Ok(Some(manifest)) = manifest::read(&package.path()) {
                packages.push(package::scan(manifest));
            }
        }
    }
    packages.sort_by(|a, b| a.name().cmp(b.name()));
    packages
}

#[derive(Debug, Default)]
pub struct Registry {
    packages: Vec<Package>,
}

impl Registry {
    pub fn new(packages: impl IntoIterator<Item = Package>) -> Self {
        let mut registry = Self::default();
        for package in packages {
            registry.add(package);
        }
        registry
    }

    pub fn add(&mut self, package: Package) {
        if self.find(package.name()).is_none() {
            self.packages.push(package);
        }
    }

    pub fn find(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|package| package.name() == name)
    }

    pub fn implicit(&self) -> impl Iterator<Item = &Package> {
        self.packages
            .iter()
            .filter(|package| package.manifest.astra.implicit)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Package> {
        self.packages.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::tests::{scratch, write};

    #[test]
    fn finds_nested_programs_and_loose_files() {
        let dir = scratch("discover");
        write(
            &dir,
            &[
                (
                    "studio/package.json",
                    r#"{ "name": "@asterune/studio", "asterune": "*", "astra": { "roots": { ".": "EngineUI/CoreScripts/Studio" } } }"#,
                ),
                ("studio/Main.astra", ""),
                (
                    "studio/plugins/types/package.json",
                    r#"{ "name": "@asterune/studio-api", "asterune": "*", "astra": { "roots": { ".": "Shared/Studio" } } }"#,
                ),
                ("studio/plugins/types/init.astra", ""),
                ("places/old.astra", ""),
                ("target/x.astra", ""),
                ("web/package.json", r#"{ "name": "web" }"#),
            ],
        );
        let found = discover(&dir);
        let names: Vec<&str> = found.packages.iter().map(Package::name).collect();
        assert_eq!(names, ["@asterune/studio", "@asterune/studio-api"]);
        assert_eq!(
            found.packages[0].mounts[0].nodes.len(),
            2,
            "the API's folder is its own program"
        );
        assert_eq!(found.loose, [dir.join("places/old.astra")]);
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }
}
