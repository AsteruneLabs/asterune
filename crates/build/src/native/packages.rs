use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::{BuildError, NativeProject, Sdk, io, toml_string};

pub const RUST_FOLDER: &str = "rust";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageCrate {
    pub key: String,
    pub package: String,
    pub path: PathBuf,
}

pub fn crate_key(name: &str) -> String {
    format!(
        "pkg_{}",
        name.trim_start_matches('@')
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
    )
}

fn crate_name(manifest: &Path) -> Result<String, BuildError> {
    let text = asterune_platform::fs::read_to_string(manifest).map_err(io(manifest))?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package
            && let Some(value) = line.strip_prefix("name").map(str::trim_start)
            && let Some(value) = value.strip_prefix('=')
        {
            return Ok(value.trim().trim_matches('"').to_owned());
        }
    }
    Err(BuildError::Project(format!(
        "{} names no [package]",
        manifest.display()
    )))
}

pub fn package_crates(project: &NativeProject, sdk: &Sdk) -> Result<Vec<PackageCrate>, BuildError> {
    let lock_path = project.root.join("asterune.lock");
    let Ok(text) = asterune_platform::fs::read_to_string(&lock_path) else {
        return Ok(Vec::new());
    };
    let lock: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| BuildError::Project(format!("{}: {error}", lock_path.display())))?;
    let mut found: BTreeMap<String, (PackageCrate, Vec<String>)> = BTreeMap::new();
    for entry in lock["packages"].as_array().into_iter().flatten() {
        let name = entry["name"].as_str().unwrap_or_default().to_owned();
        let root = match &entry["source"] {
            serde_json::Value::String(word) if word == "bundled" => {
                let (scope, package) = name
                    .trim_start_matches('@')
                    .split_once('/')
                    .unwrap_or_default();
                asterune_env::BUNDLED_PACKAGES
                    .path()
                    .unwrap_or_else(|| sdk.root.join("engine/packages"))
                    .join(scope)
                    .join(package)
            }
            source => match (source["path"].as_str(), source["git"].as_str()) {
                (Some(path), _) => project.root.join(path),
                (None, Some(_)) => asterune_env::package_cache_root()
                    .map(|cache| {
                        cache.join(entry["hash"].as_str().unwrap_or_default().replace(':', "-"))
                    })
                    .unwrap_or_default(),
                _ => continue,
            },
        };
        let manifest = root.join(RUST_FOLDER).join("Cargo.toml");
        if !asterune_platform::fs::is_file(&manifest) {
            continue;
        }
        let dependencies = entry["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|dependency| dependency.as_str().map(str::to_owned))
            .collect();
        found.insert(
            name.clone(),
            (
                PackageCrate {
                    key: crate_key(&name),
                    package: crate_name(&manifest)?,
                    path: root.join(RUST_FOLDER),
                },
                dependencies,
            ),
        );
    }
    let mut out = Vec::new();
    let mut placed: BTreeSet<String> = BTreeSet::new();
    while !found.is_empty() {
        let ready: Vec<String> = found
            .iter()
            .filter(|(_, (_, needs))| {
                needs
                    .iter()
                    .all(|need| placed.contains(need) || !found.contains_key(need))
            })
            .map(|(name, _)| name.clone())
            .collect();
        if ready.is_empty() {
            return Err(BuildError::Project(
                "the packages' crates need each other".into(),
            ));
        }
        for name in ready {
            if let Some((package_crate, _)) = found.remove(&name) {
                out.push(package_crate);
                placed.insert(name);
            }
        }
    }
    Ok(out)
}

pub(super) fn root_dependencies(crates: &[PackageCrate], role: &str) -> String {
    crates
        .iter()
        .map(|package_crate| {
            format!(
                "{} = {{ package = {:?}, path = {}, default-features = false, features = [{role:?}] }}\n",
                package_crate.key,
                package_crate.package,
                toml_string(&package_crate.path)
            )
        })
        .collect()
}

pub(super) fn install_function(crates: &[PackageCrate]) -> String {
    let mut body = String::new();
    for package_crate in crates {
        body.push_str(&format!("    {}::install(app)?;\n", package_crate.key));
    }
    format!(
        "fn install(app: &mut asterune::App) -> asterune::Result {{\n{body}    game::install(app)\n}}\n"
    )
}

fn gameplay_path(project: &NativeProject, path: &Path) -> PathBuf {
    let (Ok(inside), Ok(from)) = (
        path.strip_prefix(&project.root),
        project.package_dir.strip_prefix(&project.root),
    ) else {
        return path.to_path_buf();
    };
    let mut out = PathBuf::new();
    for _ in from.components() {
        out.push("..");
    }
    out.join(inside)
}

const MARK: &str = "# asterune package";

pub fn sync_gameplay_dependencies(
    project: &NativeProject,
    crates: &[PackageCrate],
) -> Result<bool, BuildError> {
    let path = project.package_dir.join("Cargo.toml");
    let text = asterune_platform::fs::read_to_string(&path).map_err(io(&path))?;
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| !line.trim_end().ends_with(MARK))
        .map(str::to_owned)
        .collect();
    let wanted: Vec<String> = crates
        .iter()
        .map(|package_crate| {
            format!(
                "{} = {{ package = {:?}, path = {}, default-features = false }} {MARK}",
                package_crate.key,
                package_crate.package,
                toml_string(&gameplay_path(project, &package_crate.path))
            )
        })
        .collect();
    if !wanted.is_empty() {
        let at = match lines
            .iter()
            .position(|line| line.trim() == "[dependencies]")
        {
            Some(at) => at + 1,
            None => {
                lines.push(String::new());
                lines.push("[dependencies]".into());
                lines.len()
            }
        };
        for (offset, line) in wanted.into_iter().enumerate() {
            lines.insert(at + offset, line);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    if out == text {
        return Ok(false);
    }
    asterune_platform::fs::write(&path, out).map_err(io(&path))?;
    Ok(true)
}

pub fn sync_gameplay_from_lock(root: &Path) -> Result<Option<(bool, usize)>, BuildError> {
    let Ok(project) = NativeProject::open(root) else {
        return Ok(None);
    };
    if project.runtime.language != crate::runtime::Language::Rust {
        return Ok(None);
    }
    let sdk = Sdk::locate()?;
    let crates = package_crates(&project, &sdk)?;
    let changed = sync_gameplay_dependencies(&project, &crates)?;
    Ok(Some((changed, crates.len())))
}
