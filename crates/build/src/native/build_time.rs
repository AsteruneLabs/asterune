use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

const CACHE: &str = "build-time-crates.txt";

pub(super) fn section(
    dir: &Path,
    sdk_root: &Path,
    project_root: &Path,
    root_crate: &str,
    package_manifests: &[PathBuf],
    existing: &str,
) -> String {
    let names = names(
        dir,
        sdk_root,
        project_root,
        root_crate,
        package_manifests,
        existing,
    );
    let filtered: Vec<String> = names
        .into_iter()
        .filter(|name| {
            !existing.contains(&format!("[profile.dev.package.{name}]"))
                && !existing.contains(&format!("[profile.dev.package.{name:?}]"))
        })
        .collect();
    if filtered.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n# Crates only the build runs (proc macros, build scripts): not worth\n\
         # optimising (`native/build_time.rs`).\n",
    );
    for name in filtered {
        out.push_str(&format!("[profile.dev.package.{name:?}]\nopt-level = 0\n"));
    }
    out
}

fn names(
    dir: &Path,
    sdk_root: &Path,
    project_root: &Path,
    root_crate: &str,
    package_manifests: &[PathBuf],
    manifest: &str,
) -> Vec<String> {
    let Ok(lock) = asterune_platform::fs::read_to_string(dir.join("Cargo.lock")) else {
        return Vec::new();
    };
    let key = format!("{:016x}", hash(&lock));
    let cache = dir.join(CACHE);
    if let Ok(text) = asterune_platform::fs::read_to_string(&cache) {
        let mut lines = text.lines();
        if lines.next() == Some(key.as_str()) {
            return lines.map(str::to_owned).collect();
        }
    }
    let shared_key = {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        sdk_root.hash(&mut hasher);
        let root_str = project_root.to_string_lossy();
        let mut normalized = if root_str.is_empty() {
            manifest.to_owned()
        } else {
            let escaped = root_str.replace('\\', "\\\\");
            manifest
                .replace(&escaped, "<project>")
                .replace(root_str.as_ref(), "<project>")
        };
        if !root_crate.is_empty() {
            normalized = normalized.replace(root_crate, "<root>");
        }
        if let Some(dir_name) = project_root.file_name().and_then(|n| n.to_str())
            && !dir_name.is_empty()
        {
            normalized = normalized.replace(dir_name, "<project>");
        }
        normalized.hash(&mut hasher);
        sdk_manifests(sdk_root).hash(&mut hasher);
        for pkg_manifest in package_manifests {
            let content = asterune_platform::fs::read_to_string(pkg_manifest).unwrap_or_default();
            content.hash(&mut hasher);
        }
        lock.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    };
    let shared_dir = asterune_fs::cache::dir("build-time-crates");
    let shared_cache = shared_dir.join(&shared_key);
    if let Ok(text) = asterune_platform::fs::read_to_string(&shared_cache) {
        let names: Vec<String> = text
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        let local_text = std::iter::once(key)
            .chain(names.iter().cloned())
            .collect::<Vec<_>>()
            .join("\n");
        let _ = asterune_platform::fs::write(&cache, local_text + "\n");
        return names;
    }
    let Some(metadata) = metadata(dir, sdk_root) else {
        return Vec::new();
    };
    let names: Vec<String> = build_time_only(&metadata).into_iter().collect();
    let lock_after = asterune_platform::fs::read_to_string(dir.join("Cargo.lock"))
        .unwrap_or_else(|_| lock.clone());
    let text = std::iter::once(format!("{:016x}", hash(&lock_after)))
        .chain(names.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n");
    let _ = asterune_platform::fs::write(&cache, text + "\n");
    if asterune_platform::fs::create_dir_all(&shared_dir).is_ok() {
        let _ = asterune_fs::atomic::Options::default()
            .sync(false)
            .write(&shared_cache, (names.join("\n") + "\n").as_bytes());
        asterune_fs::cache::prune(&shared_dir, &shared_cache, 64);
    }
    names
}

fn sdk_manifests(sdk_root: &Path) -> Vec<(PathBuf, String)> {
    let mut paths: Vec<PathBuf> = asterune_platform::fs::read_dir(sdk_root.join("crates"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("Cargo.toml"))
        .chain([sdk_root.join("Cargo.toml")])
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let text = asterune_platform::fs::read_to_string(&path).ok()?;
            Some((path, text))
        })
        .collect()
}

fn hash(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn metadata(dir: &Path, sdk_root: &Path) -> Option<Value> {
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .arg("metadata")
        .arg("--format-version=1")
        .arg("--offline")
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .current_dir(sdk_root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

type Deps<'a> = HashMap<&'a str, Vec<(&'a str, Vec<Option<&'a str>>)>>;

fn walk<'a>(
    deps: &Deps<'a>,
    starts: Vec<&'a str>,
    follow: &dyn Fn(&str, &[Option<&str>]) -> bool,
) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut stack = starts;
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        for (dep, kinds) in deps.get(id).into_iter().flatten() {
            if follow(dep, kinds) {
                stack.push(dep);
            }
        }
    }
    seen
}

fn build_time_only(metadata: &Value) -> BTreeSet<String> {
    let packages: HashMap<&str, &Value> = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|package| Some((package["id"].as_str()?, package)))
        .collect();
    let nodes: HashMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| Some((node["id"].as_str()?, node)))
        .collect();
    let proc_macro = |id: &str| {
        packages.get(id).is_some_and(|package| {
            package["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|target| {
                    target["kind"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|kind| kind == "proc-macro")
                })
        })
    };
    let deps: Deps = nodes
        .iter()
        .map(|(id, node)| {
            let list = node["deps"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|dep| {
                    let kinds = dep["dep_kinds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|kind| kind["kind"].as_str())
                        .collect();
                    Some((dep["pkg"].as_str()?, kinds))
                })
                .collect();
            (*id, list)
        })
        .collect();
    let root = metadata["resolve"]["root"].as_str().unwrap_or_default();
    let runtime = walk(&deps, vec![root], &|dep, kinds| {
        kinds.contains(&None) && !proc_macro(dep)
    });
    let starts: Vec<&str> = deps
        .values()
        .flatten()
        .filter(|(dep, kinds)| kinds.contains(&Some("build")) || proc_macro(dep))
        .map(|(dep, _)| *dep)
        .collect();
    let build = walk(&deps, starts, &|_, kinds| {
        kinds.contains(&None) || kinds.contains(&Some("build"))
    });
    let name = |id: &str| {
        packages
            .get(id)
            .and_then(|package| package["name"].as_str())
    };
    let registry = |id: &str| {
        packages
            .get(id)
            .is_some_and(|package| !package["source"].is_null())
    };
    let running: BTreeSet<&str> = runtime.iter().filter_map(|id| name(id)).collect();
    build
        .iter()
        .filter(|id| registry(id) && !runtime.contains(*id))
        .filter_map(|id| name(id))
        .filter(|name| !running.contains(name))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn package(id: &str, kind: &str, registry: bool) -> Value {
        json!({
            "id": id,
            "name": id.split('@').next().unwrap(),
            "source": if registry { json!("registry+https://github.com/rust-lang/crates.io-index") } else { Value::Null },
            "targets": [{ "kind": [kind] }],
        })
    }

    fn dep(pkg: &str, kind: Option<&str>) -> Value {
        json!({ "pkg": pkg, "dep_kinds": [{ "kind": kind }] })
    }

    #[test]
    fn only_build_dependencies_skip_optimization() {
        let metadata = json!({
            "packages": [
                package("game-offline", "bin", false),
                package("engine", "lib", false),
                package("macros", "proc-macro", false),
                package("serde_derive@1", "proc-macro", true),
                package("syn@2", "lib", true),
                package("unicode-ident@1", "lib", true),
                package("cc@1", "lib", true),
                package("glam@1", "lib", true),
            ],
            "resolve": {
                "root": "game-offline",
                "nodes": [
                    { "id": "game-offline", "deps": [dep("engine", None)] },
                    { "id": "engine", "deps": [
                        dep("serde_derive@1", None),
                        dep("macros", None),
                        dep("glam@1", None),
                        dep("unicode-ident@1", None),
                        dep("cc@1", Some("build")),
                    ] },
                    { "id": "macros", "deps": [dep("syn@2", None)] },
                    { "id": "serde_derive@1", "deps": [dep("syn@2", None)] },
                    { "id": "syn@2", "deps": [dep("unicode-ident@1", None)] },
                    { "id": "unicode-ident@1", "deps": [] },
                    { "id": "cc@1", "deps": [] },
                    { "id": "glam@1", "deps": [] },
                ],
            },
        });
        let names: Vec<String> = build_time_only(&metadata).into_iter().collect();
        assert_eq!(names, ["cc", "serde_derive", "syn"]);
    }
}
