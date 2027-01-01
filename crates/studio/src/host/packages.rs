use std::path::Path;

use asterune_game_core::packages::{
    self, Dependency, Lock, PackageName, Source, eject::Piece, store,
};
use serde_json::{Value, json};

use super::packages_contract as contract;
use crate::i18n::tr;

fn ejected_files(root: &Path, name: &PackageName) -> Vec<Value> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if asterune_platform::fs::is_dir(&path) {
                walk(root, &path, out);
            } else {
                out.push(
                    path.strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut rows = Vec::new();
    for game_root in asterune_game_core::layout::GAME_ROOTS {
        for folder in [
            asterune_game_core::game::PACKAGES_FOLDER,
            asterune_game_core::world::features::FEATURES_FOLDER,
        ] {
            let prefix = format!("{game_root}/{folder}/@{}/{}/", name.scope, name.name);
            let mut files = Vec::new();
            walk(root, &root.join(&prefix), &mut files);
            for file in files {
                let inside = file.strip_prefix(&prefix).unwrap_or(&file).to_owned();
                let piece = if folder == asterune_game_core::game::PACKAGES_FOLDER {
                    format!("{name}/{game_root}/{inside}")
                } else {
                    let (feature, rest) = inside.split_once('/').unwrap_or((inside.as_str(), ""));
                    format!("{name}/features/{feature}/{game_root}/{rest}")
                };
                rows.push(json!({ "file": file, "piece": piece }));
            }
        }
    }
    rows
}

pub(super) fn packages_state(root: &Path) -> Value {
    let direct = packages::project_requirements(root).unwrap_or_default();
    let (resolution, problem) = match packages::resolve_project(root) {
        Ok(resolution) => (Some(resolution), None),
        Err(error) => (None, Some(error.to_string())),
    };
    let lock = Lock::read(root).ok().flatten().unwrap_or_default();
    let mut rows = Vec::new();
    for locked in &lock.packages {
        let resolved = resolution
            .as_ref()
            .and_then(|resolution| resolution.get(&locked.name));
        let manifest = resolved.map(|package| &package.manifest);
        let mut overridden = Vec::new();
        if let Some(package) = resolved
            && let Ok(keys) = asterune_game_core::layout::scene_keys(&package.root)
        {
            for key in keys {
                for (file, overrides) in
                    packages::eject::scene_overrides(root, &locked.name, &key).unwrap_or_default()
                {
                    if overrides != "{}" {
                        overridden.push(format!("{file} ({}:{key})", locked.name));
                    }
                }
            }
        }
        rows.push(json!({
            "name": locked.name.to_string(),
            "version": locked.version.to_string(),
            "source": locked.source.to_string(),
            "direct": direct.contains_key(&locked.name),
            "roles": manifest.map(|manifest| manifest.roles.iter().map(|role| role.key()).collect::<Vec<_>>()).unwrap_or_default(),
            "permissions": manifest
                .map(|manifest| manifest.permissions.iter().map(|permission| permission.key()).collect::<Vec<_>>())
                .unwrap_or_default(),
            "features": manifest
                .map(|manifest| {
                    manifest.features.keys().map(|feature| packages::manifest::feature_id(&locked.name, feature)).collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            "description": manifest.map(|manifest| manifest.description.clone()).unwrap_or_default(),
            "ejected": ejected_files(root, &locked.name),
            "overridden": overridden,
        }));
    }
    let available: Vec<String> = store::bundled_names()
        .into_iter()
        .filter(|name| lock.get(name).is_none())
        .map(|name| name.to_string())
        .collect();
    let mut value = json!({ "packages": rows, "available": available });
    if let Some(problem) = problem.filter(|_| !direct.is_empty() || !lock.packages.is_empty()) {
        value["problem"] = json!(problem);
    }
    value
}

pub(super) fn package_action(
    root: &Path,
    action: &str,
    name: &str,
    target: &str,
) -> Result<Value, String> {
    let fail = |error: packages::PackageError| error.to_string();
    let sync = || {
        asterune_build::native::packages::sync_gameplay_from_lock(root)
            .map_err(|error| error.to_string())
    };
    match action {
        "add" => {
            let name = PackageName::parse(name).map_err(fail)?;
            if !name.is_engine() {
                return Err(format!(
                    "{name} is not bundled with the engine. Add it with `asterune package add`"
                ));
            }
            let range = packages::bundled_caret(&name).map_err(fail)?;
            let resolution = packages::add_requirement(
                root,
                &name,
                Dependency {
                    source: Source::Bundled,
                    range: Some(range),
                    off: Vec::new(),
                },
            )
            .map_err(fail)?;
            sync()?;
            let version = resolution
                .get(&name)
                .map(|package| package.manifest.version.to_string())
                .unwrap_or_default();
            Ok(json!({ "message": format!("Added {name} {version}") }))
        }
        "remove" => {
            let name = PackageName::parse(name).map_err(fail)?;
            packages::remove_requirement(root, &name).map_err(fail)?;
            sync()?;
            Ok(json!({ "message": format!("Removed {name}") }))
        }
        "update" => {
            let refresh = if name.is_empty() {
                None
            } else {
                Some(std::collections::BTreeSet::from([
                    PackageName::parse(name).map_err(fail)?
                ]))
            };
            packages::update_project(root, refresh.as_ref()).map_err(fail)?;
            sync()?;
            let report = packages::eject::update_report(root).map_err(fail)?;
            Ok(json!({ "message": "Packages updated", "report": report }))
        }
        "eject" => {
            let piece = Piece::parse(target).map_err(fail)?;
            let ejected = packages::eject::eject(root, &piece, None).map_err(fail)?;
            Ok(json!({ "message": format!("Ejected {target}"), "report": ejected.written }))
        }
        "compare" => {
            let piece = Piece::parse(target).map_err(fail)?;
            let text = match &piece {
                Piece::File { package, path } => {
                    let (theirs, ours) =
                        packages::eject::compare_file(root, package, path).map_err(fail)?;
                    match ours {
                        None => format!(
                            "No project copy of {target}. The project uses the package version"
                        ),
                        Some(ours) => asterune_studio_services::core_scripts::unified_diff(
                            &format!("{target} (package)"),
                            &theirs,
                            &format!("{target} (project copy)"),
                            &ours,
                        ),
                    }
                }
                Piece::Scene { package, key } => {
                    packages::eject::scene_overrides(root, package, key)
                        .map_err(fail)?
                        .into_iter()
                        .map(|(file, overrides)| format!("{file}: {overrides}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            };
            Ok(
                json!({ "message": format!("The comparison for {target} is in Output"), "text": text }),
            )
        }
        other => Err(format!("no package action '{other}'")),
    }
}

pub(super) fn make(
    root: &Path,
    name: &str,
    scenes: &[String],
    code: &[String],
) -> Result<Value, String> {
    let name = PackageName::parse(name).map_err(|error| error.to_string())?;
    let made = packages::authoring::make_package(root, &name, scenes, code)
        .map_err(|error| error.to_string())?;
    asterune_build::native::packages::sync_gameplay_from_lock(root)
        .map_err(|error| error.to_string())?;
    Ok(json!({
        "message": format!("Created {name} in {}", made.folder),
        "moved": made.moved.iter().map(|(from, to)| json!({ "from": from, "to": to })).collect::<Vec<_>>(),
        "rewritten": made.rewritten,
        "requires": made.requires.iter().map(|rewrite| json!({ "file": rewrite.file, "line": rewrite.line, "from": rewrite.from, "to": rewrite.to })).collect::<Vec<_>>(),
        "checkByHand": made.by_hand.iter().map(|line| json!({ "file": line.file, "line": line.line, "text": line.text })).collect::<Vec<_>>(),
    }))
}

pub(super) fn add_from(
    root: &Path,
    url: Option<&str>,
    version: Option<&str>,
    path: Option<&str>,
) -> Result<Value, String> {
    use packages::preview::{Offer, git_versions, offer};
    let fail = |error: packages::PackageError| error.to_string();
    let wanted = match (url, path) {
        (Some(url), None) => {
            let version = match version {
                Some(version) => semver::Version::parse(version.trim_start_matches('v'))
                    .map_err(|error| error.to_string())?,
                None => git_versions(url)
                    .map_err(fail)?
                    .into_iter()
                    .next()
                    .ok_or_else(|| format!("{url} has no version tags (v1.2.0 or 1.2.0)"))?,
            };
            Offer::Git {
                url: url.to_owned(),
                version,
            }
        }
        (None, Some(path)) => Offer::Folder(path.into()),
        _ => {
            return Err(
                "Specify one package source, either a Git repository URL or a local folder path"
                    .into(),
            );
        }
    };
    let offered = offer(root, &wanted).map_err(fail)?;
    if let Some(refused) = &offered.refused {
        return Err(format!(
            "{} cannot be added: {refused}",
            offered.manifest.name
        ));
    }
    let name = offered.manifest.name.clone();
    let resolution = packages::add_offered(root, &offered).map_err(fail)?;
    asterune_build::native::packages::sync_gameplay_from_lock(root)
        .map_err(|error| error.to_string())?;
    let version = resolution
        .get(&name)
        .map(|package| package.manifest.version.to_string())
        .unwrap_or_default();
    Ok(json!({ "message": format!("Added {name} {version}") }))
}

pub(super) fn preview_json(
    root: &Path,
    name: Option<&str>,
    to: Option<&str>,
) -> Result<Value, String> {
    let fail = |error: packages::PackageError| error.to_string();
    let name = name
        .filter(|name| !name.is_empty())
        .map(PackageName::parse)
        .transpose()
        .map_err(fail)?;
    let to = to
        .map(|to| semver::Version::parse(to.trim_start_matches('v')))
        .transpose()
        .map_err(|error| error.to_string())?;
    if to.is_some() && name.is_none() {
        return Err("Specify a package to update beyond its version range".into());
    }
    let refresh = name
        .clone()
        .map(|name| std::collections::BTreeSet::from([name]));
    let worked =
        packages::preview::preview_update(root, refresh.as_ref(), name.as_ref().zip(to.as_ref()))
            .map_err(fail)?;
    let changes: Vec<Value> = worked
        .changes
        .iter()
        .map(|change| {
            json!({
                "name": change.name.to_string(),
                "from": change.from.as_ref().map(ToString::to_string),
                "to": change.to.as_ref().map(ToString::to_string),
                "source": change.source,
                "changelog": change.changelog,
                "newPermissions": change.new_permissions.iter().map(|permission| permission.key()).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({ "changes": changes, "lost": worked.lost }))
}

pub(super) fn switch_off(root: &Path, target: &str, off: bool) -> Result<Value, String> {
    let fail = |error: packages::PackageError| error.to_string();
    let Piece::File { package, path } = Piece::parse(target).map_err(fail)? else {
        return Err(format!(
            "{target} is a scene. To disable a script, specify its path (e.g. @scope/name/Client/Script)"
        ));
    };
    let path = path
        .trim_end_matches(".astra")
        .trim_end_matches(".client")
        .trim_end_matches(".server");
    packages::switches::set_off(root, &package, path, off).map_err(fail)?;
    asterune_build::native::packages::sync_gameplay_from_lock(root)
        .map_err(|error| error.to_string())?;
    Ok(json!({ "message": format!("{target} is {}", if off { "off" } else { "on" }) }))
}

#[derive(Default)]
pub(super) struct TreeCache {
    stamp: Option<u64>,
    packages: Vec<contract::Package>,
    problem: Option<String>,
    status: Option<contract::Status>,
    stale_off: Vec<(String, String)>,
    available: Vec<contract::Available>,
    checked: bool,
    language: String,
    ids: std::collections::HashMap<String, u64>,
    roots: std::collections::HashMap<String, std::path::PathBuf>,
    copies: std::collections::HashMap<u64, u64>,
}

pub(super) const ROW_BASE: u64 = 1 << 47;

pub(super) fn is_row(id: u64) -> bool {
    (ROW_BASE..asterune_studio_services::code::files::CODE_BASE).contains(&id)
}

impl TreeCache {
    pub(super) fn invalidate(&mut self) {
        self.stamp = None;
    }

    fn file(&self, id: u64) -> Option<(&contract::Package, &contract::File, &Path)> {
        self.packages.iter().find_map(|package| {
            let row = self.copies.get(&id).copied().unwrap_or(id);
            let file = package.files.iter().find(|file| file.id == row)?;
            Some((package, file, self.roots.get(&package.name)?.as_path()))
        })
    }

    pub(super) fn scenes(&self) -> impl Iterator<Item = (&str, bool, &contract::Scene)> {
        self.packages.iter().flat_map(|package| {
            package
                .scenes
                .iter()
                .map(move |scene| (package.name.as_str(), package.editable, scene))
        })
    }

    fn id(&mut self, key: String) -> u64 {
        let next = ROW_BASE + 1 + self.ids.len() as u64;
        *self.ids.entry(key).or_insert(next)
    }
}

fn stamp(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    fn walk(dir: &Path, hasher: &mut impl Hasher, depth: usize) {
        let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') || name == "target" || name == "blobs" {
                continue;
            }
            name.hash(hasher);
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if depth < 16 {
                    walk(&entry.path(), hasher, depth + 1);
                }
            } else {
                (meta.len(), meta.modified().ok()).hash(hasher);
            }
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for file in [
        asterune_game_core::layout::MANIFEST_FILE,
        packages::LOCK_FILE,
    ] {
        asterune_platform::fs::read(root.join(file))
            .ok()
            .hash(&mut hasher);
    }
    for locked in Lock::read(root).ok().flatten().unwrap_or_default().packages {
        if let packages::LockedSource::Path(path) = &locked.source {
            walk(&root.join(path), &mut hasher, 0);
        }
    }
    hasher.finish()
}

fn status(root: &Path, problem: Option<&str>) -> Option<contract::Status> {
    let lock = packages::lock_status(root);
    if !lock.stale.is_empty() {
        return Some(contract::Status {
            id: 0,
            kind: "stale".into(),
            title: tr!("packages.status.stale_title"),
            text: tr!("packages.status.stale", names = lock.stale.join(", ")),
            fix: Some("update".into()),
        });
    }
    if !lock.not_fetched.is_empty() {
        return Some(contract::Status {
            id: 0,
            kind: "not-fetched".into(),
            title: tr!("packages.status.not_fetched_title"),
            text: tr!(
                "packages.status.not_fetched",
                names = lock.not_fetched.join(", ")
            ),
            fix: Some("fetch".into()),
        });
    }
    problem.map(|problem| contract::Status {
        id: 0,
        kind: "unresolved".into(),
        title: tr!("packages.status.unresolved_title"),
        text: problem.to_owned(),
        fix: None,
    })
}

fn place_copies(
    arena: &asterune_game_core::instance::InstanceArena,
    top: asterune_game_core::instance::InstanceId,
) -> Vec<(String, String, u64)> {
    let mut found = Vec::new();
    for &root in arena.child_ids(top) {
        let Some(root_node) = arena.get(root) else {
            continue;
        };
        let Some(folder) =
            arena.find_first_child(root, asterune_game_core::game::PACKAGES_FOLDER, false)
        else {
            continue;
        };
        if !is_copies_folder(arena, top, folder) {
            continue;
        }
        for &scope in arena.child_ids(folder) {
            for &name in arena.child_ids(scope) {
                let (Some(scope_node), Some(name_node)) = (arena.get(scope), arena.get(name))
                else {
                    continue;
                };
                let package = format!("{}/{}", scope_node.name, name_node.name);
                let mut stack: Vec<(asterune_game_core::instance::InstanceId, String)> = arena
                    .child_ids(name)
                    .iter()
                    .map(|&child| (child, root_node.name.clone()))
                    .collect();
                while let Some((id, parent)) = stack.pop() {
                    let Some(node) = arena.get(id) else { continue };
                    let path = format!("{parent}/{}", node.name);
                    if matches!(
                        node.component,
                        asterune_game_core::instance::InstanceComponent::Script(_)
                    ) {
                        found.push((package.clone(), path.clone(), id));
                    }
                    stack.extend(
                        arena
                            .child_ids(id)
                            .iter()
                            .map(|&child| (child, path.clone())),
                    );
                }
            }
        }
    }
    found
}

fn code_files(
    cache: &mut TreeCache,
    package: &packages::PackageManifest,
    root: &Path,
    off: &[String],
) -> Vec<contract::File> {
    use asterune_game_core::layout::names::{Entry, ScriptKind, classify, unescape_stem};

    struct Walk<'a> {
        cache: &'a mut TreeCache,
        package: &'a packages::PackageManifest,
        root: &'a Path,
        off: &'a [String],
        out: Vec<contract::File>,
    }

    fn side(kind: ScriptKind) -> Option<String> {
        match kind {
            ScriptKind::Script(asterune_game_core::side::RUNS_ON_SERVER) => Some("server".into()),
            ScriptKind::Script(asterune_game_core::side::RUNS_ON_CLIENT) => Some("client".into()),
            _ => None,
        }
    }

    fn init_of(dir: &Path) -> Option<(String, ScriptKind)> {
        let entries = asterune_platform::fs::read_dir(dir).ok()?;
        entries.flatten().find_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_prefix("init")?;
            match classify(&format!("x{stem}"), false) {
                Entry::Script { kind, .. } if stem.ends_with(".astra") => Some((name, kind)),
                _ => None,
            }
        })
    }

    impl Walk<'_> {
        fn relative(&self, path: &Path) -> String {
            path.strip_prefix(self.root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/")
        }

        fn push(
            &mut self,
            name: String,
            path: String,
            file: Option<String>,
            kind: Option<ScriptKind>,
            depth: u64,
            children: bool,
        ) {
            let id = self.cache.id(format!("{}/{path}", self.package.name));
            let off = self
                .off
                .iter()
                .any(|piece| asterune_game_core::game::piece_covers(piece, &path));
            self.out.push(contract::File {
                id,
                name,
                native: self.package.native.get(&path).cloned(),
                class: kind.map_or("Folder", |kind| kind.class_name()).to_owned(),
                side: kind.and_then(side),
                file,
                path,
                depth,
                children,
                copy: None,
                off,
            });
        }

        fn folder(&mut self, dir: &Path, path: &str, depth: u64) {
            let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
                return;
            };
            let mut entries: Vec<_> = entries
                .flatten()
                .map(|entry| {
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        entry.path(),
                    )
                })
                .collect();
            entries.sort_by_key(|(name, _)| name.to_lowercase());
            for (file_name, at) in entries {
                match classify(&file_name, asterune_platform::fs::is_dir(&at)) {
                    Entry::Directory { stem } => {
                        let name = unescape_stem(&stem);
                        let inside = format!("{path}/{name}");
                        let init = init_of(&at);
                        let children = asterune_platform::fs::read_dir(&at)
                            .map(|mut entries| {
                                entries.any(|entry| {
                                    entry.is_ok_and(|entry| {
                                        !entry.file_name().to_string_lossy().starts_with("init")
                                    })
                                })
                            })
                            .unwrap_or(false);
                        let file = init.as_ref().map(|(init, _)| self.relative(&at.join(init)));
                        self.push(
                            name,
                            inside.clone(),
                            file,
                            init.map(|(_, kind)| kind),
                            depth,
                            children,
                        );
                        self.folder(&at, &inside, depth + 1);
                    }
                    Entry::Script { stem, kind } => {
                        let name = unescape_stem(&stem);
                        let file = Some(self.relative(&at));
                        self.push(
                            name.clone(),
                            format!("{path}/{name}"),
                            file,
                            Some(kind),
                            depth,
                            false,
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    let mut walk = Walk {
        cache,
        package,
        root,
        off,
        out: Vec::new(),
    };
    for game_root in asterune_game_core::layout::GAME_ROOTS {
        let dir = root.join(game_root);
        if !asterune_platform::fs::is_dir(&dir) {
            continue;
        }
        let entry = dir.join("init.astra");
        let children = asterune_platform::fs::read_dir(&dir)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false);
        walk.push(
            game_root.to_owned(),
            game_root.to_owned(),
            None,
            None,
            0,
            children,
        );
        if asterune_platform::fs::is_file(&entry) {
            let file = Some(walk.relative(&entry));
            walk.push(
                "init".to_owned(),
                format!("{game_root}/init"),
                file,
                Some(ScriptKind::Module),
                1,
                false,
            );
        }
        walk.folder(&dir, game_root, 1);
    }
    walk.out
}

pub(super) fn refresh(cache: &mut TreeCache, root: &Path) {
    let now = stamp(root);
    if cache.stamp == Some(now) {
        return;
    }
    cache.stamp = Some(now);
    cache.language = packages::project_language(root).key().to_owned();
    let direct = packages::project_requirements(root).unwrap_or_default();
    let lock = Lock::read(root).ok().flatten().unwrap_or_default();
    let (resolution, problem) = match packages::resolve_project(root) {
        Ok(resolution) => (Some(resolution), None),
        Err(error) => (None, Some(error.to_string())),
    };
    cache.problem = problem.filter(|_| !direct.is_empty() || !lock.packages.is_empty());
    cache.status = status(root, cache.problem.as_deref()).map(|mut status| {
        status.id = cache.id(format!("#status:{}", status.kind));
        status
    });
    cache.stale_off.clear();
    let mut rows = Vec::new();
    for locked in &lock.packages {
        let resolved = resolution
            .as_ref()
            .and_then(|resolution| resolution.get(&locked.name));
        let off = direct
            .get(&locked.name)
            .map(|dependency| dependency.off.clone())
            .unwrap_or_default();
        let name = locked.name.to_string();
        let id = cache.id(name.clone());
        let (source, editable) = match &locked.source {
            packages::LockedSource::Bundled => ("engine", false),
            packages::LockedSource::Path(_) => ("folder", true),
            packages::LockedSource::Git { .. } => ("git", false),
        };
        let needed_by = lock
            .packages
            .iter()
            .filter(|other| other.dependencies.contains(&locked.name))
            .map(|other| other.name.to_string())
            .collect();
        let mut package = contract::Package {
            id,
            name: name.clone(),
            version: locked.version.to_string(),
            source: source.to_owned(),
            origin: locked.source.to_string(),
            editable,
            direct: direct.contains_key(&locked.name),
            description: String::new(),
            roles: Vec::new(),
            languages: Vec::new(),
            permissions: Vec::new(),
            dependencies: locked
                .dependencies
                .iter()
                .map(ToString::to_string)
                .collect(),
            needed_by,
            update: None,
            features: Vec::new(),
            scenes: Vec::new(),
            files: Vec::new(),
            groups: contract::Groups {
                scenes: cache.id(format!("{name}#scenes")),
                features: cache.id(format!("{name}#features")),
                plugin: cache.id(format!("{name}#plugin")),
            },
        };
        if let Some(resolved) = resolved {
            cache.roots.insert(name.clone(), resolved.root.clone());
            let manifest = &resolved.manifest;
            package.description = manifest.description.clone();
            package.roles = manifest
                .roles
                .iter()
                .map(|role| role.key().to_owned())
                .collect();
            package.languages = manifest
                .languages
                .iter()
                .map(|language| language.key().to_owned())
                .collect();
            package.permissions = manifest
                .permissions
                .iter()
                .map(|permission| permission.key().to_owned())
                .collect();
            package.features = manifest
                .features
                .iter()
                .map(|(feature, spec)| contract::Feature {
                    id: cache.id(format!("{name}:feature:{feature}")),
                    name: feature.clone(),
                    key: packages::manifest::feature_id(&locked.name, feature),
                    description: spec.description.clone(),
                    slots: spec.slots.clone(),
                    project: false,
                    scene: None,
                    on: false,
                    reason: None,
                })
                .collect();
            package.scenes = asterune_game_core::layout::scene_keys(&resolved.root)
                .unwrap_or_default()
                .into_iter()
                .map(|key| {
                    let entry =
                        asterune_game_core::game::SceneEntry::read(&resolved.root, &key, "").ok();
                    contract::Scene {
                        id: cache.id(format!("{name}:{key}")),
                        name: key.rsplit('/').next().unwrap_or(&key).to_owned(),
                        title: entry
                            .as_ref()
                            .map(|entry| entry.title.clone())
                            .unwrap_or_default(),
                        class: entry.map_or_else(|| "Folder".to_owned(), |entry| entry.root_class),
                        key,
                    }
                })
                .collect();
            package.files = code_files(cache, manifest, &resolved.root, &off);
            for piece in &off {
                let covers = package
                    .files
                    .iter()
                    .any(|file| asterune_game_core::game::piece_covers(piece, &file.path));
                if !covers {
                    cache.stale_off.push((name.clone(), piece.clone()));
                }
            }
        }
        rows.push(package);
    }
    let updates = super::package_sheets::remembered_updates(root);
    cache.checked = updates.is_some();
    for package in &mut rows {
        package.update = updates
            .as_ref()
            .and_then(|updates| updates.get(&package.name).cloned());
    }
    rows.sort_by(|a, b| b.direct.cmp(&a.direct).then_with(|| a.name.cmp(&b.name)));
    cache.packages = rows;
    cache.available = store::bundled_names()
        .into_iter()
        .filter(|name| lock.get(name).is_none())
        .filter_map(|name| {
            let manifest = packages::PackageManifest::read(&store::bundled_dir(&name)).ok()?;
            Some(contract::Available {
                id: cache.id(format!("#available:{name}")),
                name: name.to_string(),
                version: manifest.version.to_string(),
                description: manifest.description.clone(),
                roles: manifest
                    .roles
                    .iter()
                    .map(|role| role.key().to_owned())
                    .collect(),
                permissions: manifest
                    .permissions
                    .iter()
                    .map(|permission| permission.key().to_owned())
                    .collect(),
            })
        })
        .collect();
}

pub(super) struct Settled {
    pub on: Vec<String>,
    pub lost: std::collections::HashMap<String, String>,
    pub problems: Vec<(Option<String>, String, String)>,
}

pub(super) fn settle(
    asked: &[(String, String)],
    slots: &std::collections::HashMap<String, Vec<String>>,
) -> Settled {
    let mut settled = Settled {
        on: Vec::new(),
        lost: Default::default(),
        problems: Vec::new(),
    };
    let mut holders: std::collections::BTreeMap<&str, (&str, &str)> = Default::default();
    for (feature, source) in asked {
        if settled.on.contains(feature) {
            continue;
        }
        let Some(claims) = slots.get(feature) else {
            settled.problems.push((
                None,
                tr!(
                    "packages.notes.unknown_feature_title",
                    feature = feature.clone()
                ),
                tr!(
                    "packages.problems.unknown_feature",
                    source = source.clone(),
                    feature = feature.clone()
                ),
            ));
            continue;
        };
        for slot in claims {
            if let Some((holder, holder_source)) = holders.insert(slot, (feature, source)) {
                let why = tr!(
                    "packages.problems.slot_taken",
                    slot = slot.clone(),
                    winner = feature.clone(),
                    source = source.clone()
                );
                settled.problems.push((
                    Some(feature.clone()),
                    tr!("packages.notes.slot_title", slot = slot.clone()),
                    tr!(
                        "packages.problems.slot_conflict",
                        slot = slot.clone(),
                        loser = holder.to_owned(),
                        loser_source = holder_source.to_owned(),
                        winner = feature.clone(),
                        source = source.clone()
                    ),
                ));
                settled.on.retain(|kept| kept != holder);
                settled.lost.insert(holder.to_owned(), why);
            }
        }
        settled.on.push(feature.clone());
    }
    settled
}

pub(super) struct FeatureLists {
    pub project: Vec<String>,
    pub scene: Option<(String, Vec<String>)>,
}

pub(super) fn tree(
    cache: &mut TreeCache,
    root: &Path,
    copy: &dyn Fn(&str, &str, &str) -> Option<u64>,
    place: Option<&str>,
    lists: &FeatureLists,
    copies: &[(String, String, u64)],
) -> contract::Tree {
    use std::hash::{Hash, Hasher};
    refresh(cache, root);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    cache.stamp.hash(&mut hasher);
    let mut packages = cache.packages.clone();
    cache.copies.clear();
    for package in &mut packages {
        let Some((scope, name)) = package
            .name
            .strip_prefix('@')
            .and_then(|name| name.split_once('/'))
        else {
            continue;
        };
        let scope = format!("@{scope}");
        for file in package.files.iter_mut().filter(|file| file.depth > 0) {
            file.copy = copy(&scope, name, &file.path);
            file.copy.hash(&mut hasher);
            if let Some(copy) = file.copy {
                cache.copies.insert(copy, file.id);
            }
        }
    }
    let slots: std::collections::HashMap<String, Vec<String>> = packages
        .iter()
        .flat_map(|package| {
            package
                .features
                .iter()
                .map(|feature| (feature.key.clone(), feature.slots.clone()))
        })
        .collect();
    let own = lists.scene.as_ref().filter(|(_, list)| !list.is_empty());
    let asked: Vec<(String, String)> = match own {
        Some((key, list)) => list
            .iter()
            .map(|feature| {
                (
                    feature.clone(),
                    tr!("packages.sources.scene", key = key.clone()),
                )
            })
            .collect(),
        None => lists
            .project
            .iter()
            .map(|feature| (feature.clone(), tr!("packages.sources.project")))
            .collect(),
    };
    let settled = settle(&asked, &slots);
    for feature in packages
        .iter_mut()
        .flat_map(|package| package.features.iter_mut())
    {
        feature.project = lists.project.contains(&feature.key);
        feature.scene = lists
            .scene
            .as_ref()
            .map(|(_, list)| list.contains(&feature.key));
        feature.on = settled.on.contains(&feature.key);
        feature.reason = if feature.on {
            None
        } else if let Some(why) = settled.lost.get(&feature.key) {
            Some(why.clone())
        } else if own.is_some() {
            Some(tr!("packages.reasons.scene_leaves_out"))
        } else {
            Some(tr!("packages.reasons.off_for_project"))
        };
        (feature.project, feature.scene, feature.on, &feature.reason).hash(&mut hasher);
    }
    let id_of = |name: &str| {
        packages
            .iter()
            .find(|package| package.name == name)
            .map(|package| package.id)
    };
    let mut notes: Vec<contract::Note> = Vec::new();
    for (feature, title, text) in &settled.problems {
        let package = feature
            .as_deref()
            .and_then(asterune_game_core::scene::split_package_key)
            .and_then(|(name, _)| id_of(name));
        notes.push(contract::Note {
            id: 0,
            kind: "feature".into(),
            title: title.clone(),
            text: text.clone(),
            package,
            copy: None,
        });
    }
    for (name, piece) in &cache.stale_off {
        notes.push(contract::Note {
            id: 0,
            kind: "stale-off".into(),
            title: tr!("packages.notes.stale_off_title", path = piece.clone()),
            text: tr!(
                "packages.notes.stale_off",
                package = name.clone(),
                path = piece.clone()
            ),
            package: id_of(name),
            copy: None,
        });
    }
    for (name, path, copy) in copies {
        let has = packages
            .iter()
            .find(|package| package.name == *name)
            .is_some_and(|package| package.files.iter().any(|file| file.path == *path));
        if !has {
            notes.push(contract::Note {
                id: 0,
                kind: "stale-copy".into(),
                title: tr!("packages.notes.stale_copy_title", path = path.clone()),
                text: tr!(
                    "packages.notes.stale_copy",
                    package = name.clone(),
                    path = path.clone()
                ),
                package: id_of(name),
                copy: Some(*copy),
            });
        }
    }
    for note in &mut notes {
        note.id = cache.id(format!("#note:{}", note.text));
        (&note.kind, &note.text, note.package, note.copy).hash(&mut hasher);
    }
    cache
        .status
        .as_ref()
        .map(|status| (&status.kind, &status.text))
        .hash(&mut hasher);
    (cache.checked, &cache.problem).hash(&mut hasher);
    for package in &packages {
        package
            .update
            .as_ref()
            .map(|update| (&update.version, update.in_range))
            .hash(&mut hasher);
    }
    let open = place.and_then(|key| cache.ids.get(key).copied());
    open.hash(&mut hasher);
    contract::Tree {
        key: format!("{:016x}", hasher.finish()),
        root: ROW_BASE,
        packages,
        problem: cache.problem.clone(),
        status: cache.status.clone(),
        notes,
        open,
        language: cache.language.clone(),
        available: cache.available.clone(),
        checked: cache.checked,
        sheet: None,
    }
}

pub(super) fn is_copies_folder(
    arena: &asterune_game_core::instance::InstanceArena,
    top: asterune_game_core::instance::InstanceId,
    id: asterune_game_core::instance::InstanceId,
) -> bool {
    let Some(node) = arena.get(id) else {
        return false;
    };
    node.name == asterune_game_core::game::PACKAGES_FOLDER
        && node.class == asterune_game_core::instance::ClassId::Folder
        && node.parent.is_some_and(|parent| {
            arena.get(parent).is_some_and(|holder| {
                holder.parent == Some(top)
                    && asterune_game_core::layout::GAME_ROOTS.contains(&holder.name.as_str())
            })
        })
        && arena.child_ids(id).iter().all(|child| {
            arena
                .get(*child)
                .is_some_and(|child| child.name.starts_with('@'))
        })
}

pub(super) fn shown_children(
    arena: &asterune_game_core::instance::InstanceArena,
    top: asterune_game_core::instance::InstanceId,
    id: asterune_game_core::instance::InstanceId,
) -> usize {
    let children = arena.child_ids(id);
    if arena.get(id).is_some_and(|node| node.parent == Some(top)) {
        children
            .iter()
            .filter(|child| !is_copies_folder(arena, top, **child))
            .count()
    } else {
        children.len()
    }
}

fn copy_scene(scope: &str, name: &str, piece: &str) -> Option<(String, Vec<String>)> {
    let mut parts = piece.split('/');
    let root = parts.next()?.to_owned();
    let below = [asterune_game_core::game::PACKAGES_FOLDER, scope, name]
        .into_iter()
        .map(str::to_owned)
        .chain(parts.map(str::to_owned))
        .collect();
    Some((root, below))
}

fn feature_lists(project: &crate::StudioProject) -> FeatureLists {
    FeatureLists {
        project: project
            .game()
            .map(|game| game.features.clone())
            .unwrap_or_default(),
        scene: project
            .package_scene()
            .is_none()
            .then(|| {
                Some((
                    project.scene_key()?.to_owned(),
                    project.files()?.about.features.clone().unwrap_or_default(),
                ))
            })
            .flatten(),
    }
}

fn split_name(name: &str) -> Option<(String, &str)> {
    let (scope, name) = name.strip_prefix('@')?.split_once('/')?;
    Some((format!("@{scope}"), name))
}

impl super::StudioHost {
    pub(super) fn packages_tree(&self) -> contract::Tree {
        let project = self.project.borrow();
        let root = project.root().to_path_buf();
        let document = project.document();
        let arena = document.arena();
        let top = document.root();
        let copy = |scope: &str, name: &str, path: &str| -> Option<u64> {
            let mut parts = path.split('/');
            let mut at = arena.find_first_child(top, parts.next()?, false)?;
            for part in [asterune_game_core::game::PACKAGES_FOLDER, scope, name]
                .into_iter()
                .chain(parts)
            {
                at = arena.find_first_child(at, part, false)?;
            }
            arena
                .get(at)
                .is_some_and(|node| {
                    matches!(
                        node.component,
                        asterune_game_core::instance::InstanceComponent::Script(_)
                    )
                })
                .then_some(at)
        };
        let place = project.package_scene().and_then(|_| project.scene_key());
        let lists = feature_lists(&project);
        let copies = place_copies(arena, top);
        let mut tree = tree(
            &mut self.packages_tree.borrow_mut(),
            &root,
            &copy,
            place,
            &lists,
            &copies,
        );
        let (sheet, revision) = self.package_sheet();
        tree.sheet = sheet;
        tree.key = format!("{}-{revision}", tree.key);
        tree
    }

    pub(super) fn package_fix(&self, fix: &str, background: bool) -> Result<Option<u64>, String> {
        let root = self.project.borrow().root().to_path_buf();
        let update = match fix {
            "fetch" => false,
            "update" => true,
            other => return Err(format!("no fix {other}")),
        };
        let title = if update {
            tr!("packages.tasks.updating")
        } else {
            tr!("packages.tasks.fetching")
        };
        let spec = self.task("packages.fix", title).icon("box");
        let begun = self.now_or_in_background(
            background,
            spec,
            move |_: &crate::tasks::TaskContext| -> Result<String, crate::tasks::TaskError> {
                if update {
                    packages::update_project(&root, Some(&Default::default()))
                        .map_err(|error| error.to_string())?;
                    Ok(tr!("packages.messages.lock_updated"))
                } else {
                    let fetched =
                        packages::fetch_project(&root).map_err(|error| error.to_string())?;
                    Ok(tr!("packages.messages.fetched", count = fetched))
                }
            },
            |host: &super::StudioHost, said: String| {
                let root = host.project.borrow().root().to_path_buf();
                asterune_studio_services::session::watch::note_own_write(
                    &root.join(packages::LOCK_FILE),
                );
                host.packages_tree.borrow_mut().invalidate();
                let _ = host.project.borrow_mut().refresh_game();
                host.announce_document();
                Ok(((), crate::tasks::Commit::said(said)))
            },
        )?;
        Ok(match begun {
            super::tasks::Begun::Done(()) => None,
            super::tasks::Begun::Pending(task) => Some(task),
        })
    }

    pub(super) fn package_set_feature(
        &self,
        key: &str,
        scope: &str,
        on: bool,
    ) -> Result<(), String> {
        let known = self
            .packages_tree()
            .packages
            .iter()
            .any(|package| package.features.iter().any(|feature| feature.key == key));
        if on && !known {
            return Err(tr!(
                "packages.problems.unknown_feature",
                source = tr!("packages.sources.project"),
                feature = key.to_owned()
            ));
        }
        let toggle = |list: &mut Vec<String>| {
            list.retain(|feature| feature != key);
            if on {
                list.push(key.to_owned());
            }
        };
        match scope {
            "project" => {
                let root = self.project.borrow().root().to_path_buf();
                packages::switches::set_feature(&root, key, on, None)
                    .map_err(|error| error.to_string())?;
                asterune_studio_services::session::watch::note_own_write(
                    &root.join(asterune_game_core::layout::MANIFEST_FILE),
                );
                self.project
                    .borrow_mut()
                    .refresh_game()
                    .map_err(|error| format!("{error:#}"))?;
            }
            "scene" => {
                let mut project = self.project.borrow_mut();
                let mut list = project
                    .files()
                    .and_then(|files| files.about.features.clone())
                    .unwrap_or_default();
                toggle(&mut list);
                project
                    .set_scene_features(list)
                    .map_err(|error| format!("{error:#}"))?;
            }
            other => {
                return Err(format!(
                    "Invalid feature scope {other}. Choose project or scene"
                ));
            }
        }
        self.announce_document();
        Ok(())
    }

    pub(super) fn package_problem_groups(&self) -> Vec<Value> {
        let tree = self.packages_tree();
        let project = self.project.borrow();
        let slots: std::collections::HashMap<String, Vec<String>> = tree
            .packages
            .iter()
            .flat_map(|package| {
                package
                    .features
                    .iter()
                    .map(|feature| (feature.key.clone(), feature.slots.clone()))
            })
            .collect();
        let mut found: Vec<(Option<String>, String, bool)> = Vec::new();
        let mut fixes: Vec<(String, &'static str)> = Vec::new();
        if let Some(status) = &tree.status {
            found.push((None, status.text.clone(), true));
            if let Some(fix) = &status.fix {
                fixes.push((
                    status.text.clone(),
                    if fix == "fetch" {
                        "packages-fetch"
                    } else {
                        "packages-update"
                    },
                ));
            }
        }
        for note in tree.notes.iter().filter(|note| note.kind != "feature") {
            let package = tree
                .packages
                .iter()
                .find(|package| Some(package.id) == note.package);
            found.push((
                package.map(|package| package.name.clone()),
                note.text.clone(),
                false,
            ));
        }
        let lists = feature_lists(&project);
        let mut asked = vec![(tr!("packages.sources.project"), lists.project.clone())];
        if let Some(game) = project.game() {
            for scene in &game.scenes {
                if let Some(list) = scene.features.clone().filter(|list| !list.is_empty()) {
                    asked.push((tr!("packages.sources.scene", key = scene.key.clone()), list));
                }
            }
        }
        for (source, list) in asked {
            let pairs: Vec<(String, String)> = list
                .into_iter()
                .map(|feature| (feature, source.clone()))
                .collect();
            for (feature, _, text) in settle(&pairs, &slots).problems {
                if !found.iter().any(|(_, seen, _)| *seen == text) {
                    let package = feature
                        .as_deref()
                        .and_then(asterune_game_core::scene::split_package_key)
                        .map(|(name, _)| name.to_owned());
                    found.push((package, text, false));
                }
            }
        }
        let package_of = |name: &str| tree.packages.iter().find(|package| package.name == name);
        let fixes_of = |text: &str| -> Value {
            let fix = fixes
                .iter()
                .find(|(seen, _)| seen == text)
                .map(|(_, fix)| *fix);
            match fix {
                Some("packages-fetch") => {
                    json!([{ "id": "packages-fetch", "label": tr!("packages.actions.fetch") }])
                }
                Some(_) => {
                    json!([{ "id": "packages-update", "label": tr!("packages.actions.update_lock") }])
                }
                None => json!([]),
            }
        };
        let mut groups: Vec<(u64, String, Vec<Value>, usize, usize)> = Vec::new();
        for (package, text, error) in found {
            let (id, name) = match package.as_deref().and_then(package_of) {
                Some(package) => (package.id, package.name.clone()),
                None => (tree.root, tr!("packages.labels.packages")),
            };
            let problem = json!({
                "line": 0, "column": 0, "endLine": 0, "endColumn": 0,
                "severity": if error { "error" } else { "warning" },
                "code": if error { "package-resolution" } else { "package-feature" },
                "fixes": fixes_of(&text),
                "text": text,
            });
            match groups.iter_mut().find(|group| group.0 == id) {
                Some(group) => {
                    group.2.push(problem);
                    if error { group.3 += 1 } else { group.4 += 1 }
                }
                None => groups.push((
                    id,
                    name,
                    vec![problem],
                    usize::from(error),
                    usize::from(!error),
                )),
            }
        }
        groups
            .into_iter()
            .map(|(id, name, problems, errors, warnings)| {
                json!({
                    "id": id,
                    "script": name,
                    "class": "Package",
                    "path": format!("Packages/{name}"),
                    "kind": "package",
                    "errors": errors,
                    "warnings": warnings,
                    "infos": 0,
                    "hints": 0,
                    "problems": problems,
                })
            })
            .collect()
    }

    pub(super) fn package_copy_scene(&self, id: u64) -> Result<String, String> {
        self.packages_tree();
        let key = {
            let cache = self.packages_tree.borrow();
            cache
                .packages
                .iter()
                .find_map(|package| {
                    let scene = package.scenes.iter().find(|scene| scene.id == id)?;
                    Some(format!("{}:{}", package.name, scene.key))
                })
                .ok_or_else(|| "No project package contains this scene".to_owned())?
        };
        let (_, scene) =
            asterune_game_core::scene::split_package_key(&key).expect("a package scene's key");
        let project = self.project.borrow();
        if (project.is_dirty() && project.package_scene().is_none())
            || self.parked.borrow().any_dirty()
        {
            return Err(tr!("packages.errors.save_before_copying_scene"));
        }
        let root = project.root().to_path_buf();
        drop(project);
        let to = std::iter::once(scene.to_owned())
            .chain((1..).map(|n| {
                if n == 1 {
                    format!("{scene}-copy")
                } else {
                    format!("{scene}-copy-{n}")
                }
            }))
            .find(|candidate| asterune_game_core::layout::scene_key_free(&root, candidate))
            .expect("a free key");
        let piece = packages::eject::Piece::parse(&key).map_err(|error| error.to_string())?;
        let ejected =
            packages::eject::eject(&root, &piece, Some(&to)).map_err(|error| error.to_string())?;
        for written in ejected.written.iter().chain(&ejected.rewritten) {
            asterune_studio_services::session::watch::note_own_write(&root.join(written));
        }
        if !ejected.rewritten.is_empty() {
            let mut project = self.project.borrow_mut();
            if project.package_scene().is_none() {
                project
                    .reload_from_disk()
                    .map_err(|error| format!("{error:#}"))?;
            }
            drop(project);
            self.parked.borrow_mut().forget_all();
            self.announce_document();
        }
        Ok(to)
    }

    fn package_file(
        &self,
        id: u64,
    ) -> Result<(String, String, bool, contract::File, std::path::PathBuf), String> {
        self.packages_tree();
        let cache = self.packages_tree.borrow();
        let (package, file, root) = cache
            .file(id)
            .ok_or_else(|| "No project package contains this script".to_owned())?;
        let on_disk = root.join(file.file.as_deref().unwrap_or(&file.path));
        let mut file = file.clone();
        file.copy = cache
            .copies
            .iter()
            .find(|(_, row)| **row == file.id)
            .map(|(copy, _)| *copy);
        Ok((
            package.name.clone(),
            package.version.clone(),
            package.editable,
            file,
            on_disk,
        ))
    }

    pub(super) fn package_source(&self, id: u64) -> Value {
        let Ok((package, _, editable, file, on_disk)) = self.package_file(id) else {
            return Value::Null;
        };
        let (Some(relative), Ok(text)) = (
            file.file.as_deref(),
            asterune_platform::fs::read_to_string(&on_disk),
        ) else {
            return Value::Null;
        };
        json!({
            "id": id,
            "name": file.name,
            "class": file.class,
            "source": text,
            "disk": text,
            "disabled": false,
            "language": "astra",
            "path": format!("{package}/{relative}"),
            "readOnly": !editable,
        })
    }

    pub(super) fn package_save(&self, id: u64, text: &str) -> Result<(), String> {
        let (package, _, editable, file, on_disk) = self.package_file(id)?;
        if !editable || file.file.is_none() {
            return Err(format!("{package} is read-only; edit a local copy instead"));
        }
        asterune_studio_services::atomic_file::write(&on_disk, text.as_bytes())
            .map_err(|error| format!("{error:#}"))
    }

    pub(super) fn package_copy(&self, id: u64) -> Result<u64, String> {
        use asterune_game_core::instance::{ClassId, InstanceComponent};
        let (package, _, _, file, _) = self.package_file(id)?;
        if let Some(copy) = file.copy {
            return Ok(copy);
        }
        if file.depth == 0 {
            return Err(format!("{} is a container folder, not a script", file.path));
        }
        let (scope, name) =
            split_name(&package).ok_or_else(|| format!("{package} is not a package name"))?;
        let root = self
            .packages_tree
            .borrow()
            .roots
            .get(&package)
            .cloned()
            .ok_or_else(|| format!("{package} is not fetched"))?;
        let world = asterune_game_core::layout::read_package_world(&root, &package)
            .map_err(|error| error.to_string())?;
        let source = world.instances();
        let mut parts = file.path.split('/');
        let service = parts
            .next()
            .and_then(ClassId::from_name)
            .and_then(|class| world.data_model.get_service(class))
            .ok_or_else(|| format!("{} is outside the game's root folders", file.path))?;
        let mut piece = service;
        for part in parts {
            piece = source
                .find_first_child(piece, part, false)
                .ok_or_else(|| format!("{package} has no {}", file.path))?;
        }
        let (game_root, below) =
            copy_scene(&scope, name, &file.path).ok_or_else(|| "a piece has a path".to_owned())?;
        let label = format!("Edit a copy of {}", file.name);
        let mut project = self.project.borrow_mut();
        let document = project.document_mut();
        let top = document.root();
        let copied = document
            .edit(label, |arena| {
                let mut at = arena
                    .find_first_child(top, &game_root, false)
                    .ok_or_else(|| anyhow::anyhow!("Scene has no {game_root}"))?;
                for folder in &below[..below.len() - 1] {
                    at = match arena.find_first_child(at, folder, false) {
                        Some(found) => found,
                        None => {
                            let made =
                                arena.allocate(ClassId::Folder, folder, InstanceComponent::None);
                            arena
                                .set_parent(made, Some(at))
                                .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                            made
                        }
                    };
                }
                let leaf = below.last().expect("a piece has a name");
                let held = arena.find_first_child(at, leaf, false).filter(|found| {
                    arena
                        .get(*found)
                        .is_some_and(|node| node.class == ClassId::Folder)
                });
                let copied = arena
                    .graft_subtree(source, piece, at)
                    .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                if let Some(held) = held {
                    for child in arena.child_ids(held).to_vec() {
                        let name = arena
                            .get(child)
                            .map(|node| node.name.clone())
                            .unwrap_or_default();
                        if let Some(theirs) = arena.find_first_child(copied, &name, false) {
                            arena
                                .destroy(theirs)
                                .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                        }
                        arena
                            .set_parent(child, Some(copied))
                            .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                    }
                    arena
                        .destroy(held)
                        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                }
                Ok(copied)
            })
            .map_err(|error| format!("{error:#}"))?;
        document.set_selection([copied]);
        drop(project);
        self.announce_document();
        Ok(copied)
    }

    pub(super) fn package_revert(&self, id: u64) -> Result<u64, String> {
        use asterune_game_core::instance::ClassId;
        let (_, _, _, file, _) = self.package_file(id)?;
        let copy = file
            .copy
            .ok_or_else(|| format!("No project copy of {}", file.path))?;
        let label = format!("Revert {}", file.name);
        let mut project = self.project.borrow_mut();
        let document = project.document_mut();
        let top = document.root();
        document
            .edit(label, |arena| {
                let mut parent = arena.get(copy).and_then(|node| node.parent);
                arena
                    .destroy(copy)
                    .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                while let Some(folder) = parent {
                    let Some(node) = arena.get(folder) else { break };
                    if node.parent == Some(top)
                        || node.class != ClassId::Folder
                        || !arena.child_ids(folder).is_empty()
                    {
                        break;
                    }
                    parent = node.parent;
                    arena
                        .destroy(folder)
                        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                }
                Ok(())
            })
            .map_err(|error| format!("{error:#}"))?;
        drop(project);
        self.announce_document();
        Ok(file.id)
    }

    pub(super) fn package_compare(
        &self,
        id: u64,
        unsaved: Option<String>,
    ) -> Result<(String, String), String> {
        use asterune_game_core::instance::InstanceComponent;
        let (package, version, _, file, on_disk) = self.package_file(id)?;
        let copy = file
            .copy
            .ok_or_else(|| format!("No project copy of {}", file.path))?;
        let theirs = asterune_platform::fs::read_to_string(&on_disk).unwrap_or_default();
        let project = self.project.borrow();
        let ours = match (
            unsaved,
            project
                .document()
                .arena()
                .get(copy)
                .map(|node| &node.component),
        ) {
            (Some(text), _) => text,
            (None, Some(InstanceComponent::Script(script))) => script.source.clone(),
            _ => String::new(),
        };
        let text = asterune_studio_services::core_scripts::unified_diff(
            &format!("{} ({package} {version})", file.path),
            &theirs,
            &format!("{} (project copy)", file.path),
            &ours,
        );
        Ok((file.name, text))
    }

    pub(super) fn package_set_off(&self, id: u64, off: bool) -> Result<(), String> {
        let (package, _, _, file, _) = self.package_file(id)?;
        if file.depth == 0 {
            return Err(format!("{} is a game root, not a script", file.path));
        }
        let root = self.project.borrow().root().to_path_buf();
        let name = PackageName::parse(&package).map_err(|error| error.to_string())?;
        packages::switches::set_off(&root, &name, &file.path, off)
            .map_err(|error| error.to_string())?;
        asterune_studio_services::session::watch::note_own_write(
            &root.join(asterune_game_core::layout::MANIFEST_FILE),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
        asterune_platform::fs::write(path, text).unwrap();
    }

    #[test]
    fn page_lists_packages_and_runs_operations() {
        let root = asterune_testkit::scratch("studio-packages");
        let game = root.join("game");
        write(
            &game.join("asterune.json"),
            r#"{ "format": 1, "projectId": "p-1", "name": "P", "runtime": { "language": "astra" },
                 "packages": { "@me/kit": { "path": "../kit" } } }"#,
        );
        write(&game.join("scenes/main.json"), r#"{ "class": "Folder" }"#);
        write(
            &root.join("kit/package.json"),
            r#"{ "name": "@me/kit", "version": "1.0.0", "asterune": "*", "permissions": ["http"], "features": { "hud": {} } }"#,
        );
        write(&root.join("kit/Shared/Thing.astra"), "return 1\n");
        packages::update_project(&game, None).unwrap();

        let state = packages_state(&game);
        let row = &state["packages"][0];
        assert_eq!(row["name"], "@me/kit");
        assert_eq!(row["permissions"], json!(["http"]));
        assert_eq!(row["features"], json!(["@me/kit:hud"]));
        assert_eq!(row["direct"], true);
        assert!(state.get("problem").is_none());

        let answer = package_action(&game, "eject", "", "@me/kit/Shared/Thing.astra").unwrap();
        assert_eq!(
            answer["report"],
            json!(["Shared/Packages/@me/kit/Thing.astra"])
        );
        let state = packages_state(&game);
        assert_eq!(
            state["packages"][0]["ejected"],
            json!([{ "file": "Shared/Packages/@me/kit/Thing.astra", "piece": "@me/kit/Shared/Thing.astra" }])
        );
        write(
            &game.join("Shared/Packages/@me/kit/Thing.astra"),
            "return 2\n",
        );
        let compared = package_action(&game, "compare", "", "@me/kit/Shared/Thing.astra").unwrap();
        assert!(
            compared["text"].as_str().unwrap().contains("+return 2"),
            "{compared}"
        );

        package_action(&game, "update", "", "").unwrap();
        assert!(
            package_action(&game, "add", "@me/other", "")
                .unwrap_err()
                .contains("not bundled with the engine")
        );
        package_action(&game, "remove", "@me/kit", "").unwrap();
        assert_eq!(packages_state(&game)["packages"], json!([]));
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tree_tracks_packages_and_project_copies() {
        let root = asterune_testkit::scratch("studio-packages-tree");
        let game = root.join("game");
        write(
            &game.join("asterune.json"),
            r#"{ "format": 1, "projectId": "p-1", "name": "P", "runtime": { "language": "astra" },
                 "packages": { "@me/kit": { "path": "../kit" },
                               "@asterune/character": { "version": "^0.1", "off": ["Client/CharacterSounds"] } } }"#,
        );
        write(&game.join("scenes/main.json"), r#"{ "class": "Folder" }"#);
        write(
            &root.join("kit/package.json"),
            r#"{ "name": "@me/kit", "version": "1.2.0", "asterune": "*", "features": { "hud": { "description": "A bar", "slots": ["hud"] } } }"#,
        );
        write(&root.join("kit/Shared/Thing.astra"), "return 1\n");
        write(
            &root.join("kit/Client/Boot/init.client.astra"),
            "print(1)\n",
        );
        write(&root.join("kit/Client/Boot/Part.astra"), "return 1\n");
        write(
            &root.join("kit/scenes/Spike.json"),
            r#"{ "class": "Folder" }"#,
        );
        packages::update_project(&game, None).unwrap();

        let mut cache = TreeCache::default();
        let none = |_: &str, _: &str, _: &str| None;
        let none_lists = FeatureLists {
            project: Vec::new(),
            scene: None,
        };
        let tree = tree(&mut cache, &game, &none, None, &none_lists, &[]);
        assert_eq!(tree.problem, None);
        assert_eq!(tree.language, "astra");
        let names: Vec<&str> = tree
            .packages
            .iter()
            .map(|package| package.name.as_str())
            .collect();
        assert_eq!(names, ["@asterune/character", "@me/kit"]);

        let kit = &tree.packages[1];
        assert_eq!(
            (kit.source.as_str(), kit.editable, kit.version.as_str()),
            ("folder", true, "1.2.0")
        );
        assert_eq!(kit.features[0].key, "@me/kit:hud");
        assert_eq!(kit.scenes[0].key, "Spike");
        let files: Vec<(&str, &str, u64, bool)> = kit
            .files
            .iter()
            .map(|file| {
                (
                    file.path.as_str(),
                    file.class.as_str(),
                    file.depth,
                    file.children,
                )
            })
            .collect();
        assert_eq!(
            files,
            [
                ("Client", "Folder", 0, true),
                ("Client/Boot", "Script", 1, true),
                ("Client/Boot/Part", "ModuleScript", 2, false),
                ("Shared", "Folder", 0, true),
                ("Shared/Thing", "ModuleScript", 1, false),
            ]
        );
        assert_eq!(kit.files[1].side.as_deref(), Some("client"));
        assert_eq!(
            kit.files[1].file.as_deref(),
            Some("Client/Boot/init.client.astra")
        );

        let character = &tree.packages[0];
        assert_eq!(
            (character.source.as_str(), character.editable),
            ("engine", false)
        );
        let file = |path: &str| {
            character
                .files
                .iter()
                .find(|file| file.path == path)
                .unwrap()
        };
        assert_eq!(
            file("Client/Animate").native.as_deref(),
            Some("character/Animate")
        );
        assert!(file("Client/CharacterSounds").off);
        assert!(!file("Client/Animate").off);
        assert!(character.scenes.iter().any(|scene| scene.key == "Body"));

        let animate = file("Client/Animate").id;
        let copies = |scope: &str, name: &str, path: &str| {
            (scope == "@asterune" && name == "character" && path == "Client/Animate").then_some(7)
        };
        let again = super::tree(&mut cache, &game, &copies, None, &none_lists, &[]);
        let found = again.packages[0]
            .files
            .iter()
            .find(|file| file.path == "Client/Animate")
            .unwrap();
        assert_eq!((found.id, found.copy), (animate, Some(7)));
        assert_ne!(again.key, tree.key);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
