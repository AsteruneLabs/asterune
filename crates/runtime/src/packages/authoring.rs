use std::path::{Path, PathBuf};

use super::manifest::{Dependency, Language, PackageManifest, PackageName, Role, Source};
use super::{
    PackageError, project_language, project_requirements, update_project, write_requirements,
};
use crate::layout::relative_path as relative;

pub const LOCAL_PACKAGES: &str = "packages";

mod requires;

pub use requires::{ByHand, Requires, Rewrite};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Made {
    pub folder: String,
    pub moved: Vec<(String, String)>,
    pub rewritten: Vec<String>,
    pub requires: Vec<Rewrite>,
    pub by_hand: Vec<ByHand>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakePlan {
    pub name: PackageName,
    pub folder: String,
    pub moves: Vec<(String, String)>,
    pub instances: Vec<crate::layout::Reference>,
    pub requires: Requires,
    pub scenes: Vec<String>,
    pub code: Vec<String>,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> PackageError + '_ {
    move |error| PackageError::new(format!("{}: {error}", path.display()))
}

pub fn plan_make(
    root: &Path,
    name: &PackageName,
    scenes: &[String],
    code: &[String],
) -> Result<MakePlan, PackageError> {
    if scenes.is_empty() && code.is_empty() {
        return Err(PackageError::new(
            "a package needs at least one scene or folder of code",
        ));
    }
    if name.is_engine() {
        return Err(PackageError::new(format!(
            "{name} is in the engine's scope: choose a scope of your own"
        )));
    }
    let requirements = project_requirements(root)?;
    if requirements.contains_key(name) {
        return Err(PackageError::new(format!(
            "the project lists {name} already"
        )));
    }
    let relative_folder = format!("{LOCAL_PACKAGES}/{}/{}", name.scope, name.name);
    let folder = root.join(&relative_folder);
    if asterune_platform::fs::exists(&folder) {
        return Err(PackageError::new(format!(
            "{relative_folder} exists already"
        )));
    }
    let scenes = distinct(scenes);
    let code: Vec<String> = distinct(
        &code
            .iter()
            .map(|path| logical_code_path(path))
            .collect::<Vec<_>>(),
    );
    let (scenes, code) = (scenes.as_slice(), code.as_slice());
    let keys =
        crate::layout::scene_keys(root).map_err(|error| PackageError::new(error.to_string()))?;
    let start = crate::layout::read_manifest(root)
        .map(|manifest| manifest.start)
        .ok();
    for key in scenes {
        if !keys.contains(key) {
            return Err(PackageError::new(format!(
                "the project has no scene '{key}'"
            )));
        }
        if start.as_deref() == Some(key.as_str()) {
            return Err(PackageError::new(format!(
                "'{key}' is the scene the game starts in: it stays the project's"
            )));
        }
    }
    for path in code {
        let first = path.split('/').next().unwrap_or_default();
        if !crate::layout::GAME_ROOTS.contains(&first)
            || path.split('/').count() < 2
            || path.contains("..")
        {
            return Err(PackageError::new(format!(
                "'{path}' is not code under one of the game's roots ({})",
                crate::layout::GAME_ROOTS.join(", ")
            )));
        }
    }
    let mut moves = Vec::new();
    let mut instances = Vec::new();
    for key in scenes {
        let base = crate::scene::SCENES_DIRECTORY;
        let from = if asterune_platform::fs::is_file(root.join(base).join(format!("{key}.json"))) {
            let data = format!("{base}/{key}.data");
            if asterune_platform::fs::is_dir(root.join(&data)) {
                moves.push((data.clone(), format!("{relative_folder}/{data}")));
            }
            format!("{base}/{key}.json")
        } else {
            format!("{base}/{key}")
        };
        for text in json_texts(&root.join(&from)) {
            for link in crate::layout::references::scene_links(&text) {
                if !link.starts_with('@') && !scenes.contains(&link) {
                    return Err(PackageError::new(format!(
                        "'{key}' instances the project's scene '{link}': move that too, or it stays the project's"
                    )));
                }
            }
        }
        moves.push((from.clone(), format!("{relative_folder}/{from}")));
        instances.extend(
            crate::layout::references::scene_references(root, key)
                .map_err(|error| PackageError::new(error.to_string()))?
                .into_iter()
                .filter(|reference| reference.how == "instance"),
        );
    }
    for path in code {
        let before = moves.len();
        let scripts = ["", ".script", ".server", ".client", ".component", ".system"];
        let candidates = std::iter::once(path.clone())
            .chain([format!("{path}.json"), format!("{path}.data")])
            .chain(scripts.iter().flat_map(|kind| {
                [
                    format!("{path}{kind}.astra"),
                    format!("{path}{kind}.meta.json"),
                ]
            }));
        for candidate in candidates {
            if asterune_platform::fs::exists(root.join(&candidate)) {
                moves.push((candidate.clone(), format!("{relative_folder}/{candidate}")));
            }
        }
        if moves.len() == before {
            return Err(PackageError::new(format!("the project has no '{path}'")));
        }
    }
    let code_moves: Vec<(String, String)> = moves
        .iter()
        .filter(|(from, _)| !from.starts_with(crate::scene::SCENES_DIRECTORY))
        .cloned()
        .collect();
    let moved_to = |file: &str| landing(&code_moves, file);
    let requires = requires::plan(root, &name.to_string(), code, &moved_to);
    Ok(MakePlan {
        name: name.clone(),
        folder: relative_folder,
        moves,
        instances,
        requires,
        scenes: scenes.to_vec(),
        code: code.to_vec(),
    })
}

pub fn make_package(
    root: &Path,
    name: &PackageName,
    scenes: &[String],
    code: &[String],
) -> Result<Made, PackageError> {
    make_planned(root, &plan_make(root, name, scenes, code)?)
}

pub fn make_planned(root: &Path, plan: &MakePlan) -> Result<Made, PackageError> {
    let folder = root.join(&plan.folder);
    if asterune_platform::fs::exists(&folder) {
        return Err(PackageError::new(format!("{} exists already", plan.folder)));
    }
    for (from, to) in &plan.moves {
        if !asterune_platform::fs::exists(root.join(from)) {
            return Err(PackageError::new(format!(
                "{from} is gone since the move was worked out"
            )));
        }
        if asterune_platform::fs::exists(root.join(to)) {
            return Err(PackageError::new(format!("{to} exists already")));
        }
    }
    let mut journal = Journal::default();
    match make_journaled(root, plan, &folder, &mut journal) {
        Ok(made) => Ok(made),
        Err(error) => {
            journal.undo(&folder);
            Err(error)
        }
    }
}

fn make_journaled(
    root: &Path,
    plan: &MakePlan,
    folder: &Path,
    journal: &mut Journal,
) -> Result<Made, PackageError> {
    let name = &plan.name;
    asterune_platform::fs::create_dir_all(folder).map_err(io(folder))?;
    let languages = if project_language(root) == Language::Rust {
        vec![Language::Astra, Language::Rust]
    } else {
        vec![Language::Astra]
    };
    let manifest = PackageManifest::new(name.clone(), vec![Role::Runtime], languages);
    let text = serde_json::to_string_pretty(&manifest.to_json()).unwrap_or_default() + "\n";
    let manifest_path = folder.join(super::PACKAGE_FILE);
    asterune_platform::fs::write(&manifest_path, text).map_err(io(&manifest_path))?;
    let mut made = Made {
        folder: plan.folder.clone(),
        requires: plan.requires.rewrites.clone(),
        by_hand: plan.requires.by_hand.clone(),
        ..Made::default()
    };
    let scene_texts: Vec<String> = plan
        .moves
        .iter()
        .filter(|(from, _)| from.starts_with(crate::scene::SCENES_DIRECTORY))
        .flat_map(|(from, _)| json_texts(&root.join(from)))
        .collect();
    journal
        .made
        .extend(super::eject::copy_named_blobs(root, folder, &scene_texts)?);
    let options = crate::layout::ReadOptions {
        cache: false,
        ..Default::default()
    };
    let mut before = Vec::new();
    for key in &plan.scenes {
        let (_, files, _) = crate::layout::read_scene_world_with(root, key, &options)
            .map_err(|error| PackageError::new(format!("scene '{key}': {error}")))?;
        before.push(files);
    }
    for (from, to) in &plan.moves {
        let (from_path, to_path) = (root.join(from), root.join(to));
        if let Some(parent) = to_path.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        asterune_platform::fs::rename(&from_path, &to_path).map_err(io(&from_path))?;
        journal.renames.push((from_path, to_path));
        made.moved.push((from.clone(), to.clone()));
    }
    journal.keep(root.join(crate::layout::MANIFEST_FILE));
    journal.keep(root.join(super::LOCK_FILE));
    let mut requirements = project_requirements(root)?;
    requirements.insert(
        name.clone(),
        Dependency {
            source: Source::Path(PathBuf::from(&plan.folder)),
            range: None,
            off: Vec::new(),
        },
    );
    write_requirements(root, &requirements)?;
    update_project(
        root,
        Some(&std::collections::BTreeSet::from([name.clone()])),
    )?;
    for rewrite in &plan.requires.rewrites {
        journal.keep(root.join(&rewrite.file));
    }
    requires::apply(root, &plan.requires.rewrites)
        .map_err(|error| PackageError::new(error.to_string()))?;
    let references: Vec<crate::layout::Reference> = plan
        .instances
        .iter()
        .map(|reference| crate::layout::Reference {
            file: landing(&plan.moves, &reference.file).unwrap_or_else(|| reference.file.clone()),
            ..reference.clone()
        })
        .collect();
    for reference in &references {
        journal.keep(root.join(&reference.file));
    }
    for key in &plan.scenes {
        let rewritten = crate::layout::references::rewrite_scene_key(
            root,
            &references,
            key,
            &crate::scene::package_key(name, key),
        )
        .map_err(|error| PackageError::new(error.to_string()))?;
        made.rewritten.extend(rewritten);
    }
    let package_scenes = format!("{}/{}", plan.folder, crate::scene::SCENES_DIRECTORY);
    let scene_files = crate::layout::references::json_files(root, &package_scenes);
    let mut files: Vec<String> = references
        .iter()
        .map(|reference| reference.file.clone())
        .collect();
    files.extend(scene_files.iter().cloned());
    files.sort();
    files.dedup();
    for file in &files {
        journal.keep(root.join(file));
    }
    let mut ids = Vec::new();
    for (key, before) in plan.scenes.iter().zip(&before) {
        let (_, after, _) =
            crate::layout::read_package_scene_world(folder, &name.to_string(), key, &options)
                .map_err(|error| PackageError::new(format!("{name}'s scene '{key}': {error}")))?;
        ids.extend(crate::layout::references::moved_ids(before, &after));
    }
    let swapped = crate::layout::references::swap_ids(root, &files, &ids)
        .map_err(|error| PackageError::new(error.to_string()))?;
    made.rewritten.extend(
        swapped
            .into_iter()
            .filter(|file| !scene_files.contains(file)),
    );
    made.rewritten.sort();
    made.rewritten.dedup();
    Ok(made)
}

fn distinct(paths: &[String]) -> Vec<String> {
    let mut out: Vec<String> = paths.to_vec();
    out.sort();
    out.dedup();
    let all = out.clone();
    out.retain(|path| {
        !all.iter()
            .any(|other| other != path && path.starts_with(&format!("{other}/")))
    });
    out
}

fn logical_code_path(path: &str) -> String {
    let path = path.trim_end_matches('/');
    if let Some(stem) = path.strip_suffix(".astra") {
        for kind in [".script", ".server", ".client", ".component", ".system"] {
            if let Some(stem) = stem.strip_suffix(kind) {
                return stem.to_owned();
            }
        }
        return stem.to_owned();
    }
    path.strip_suffix(".json").unwrap_or(path).to_owned()
}

fn json_texts(path: &Path) -> Vec<String> {
    if asterune_platform::fs::is_dir(path) {
        let mut out = Vec::new();
        for entry in asterune_platform::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
        {
            out.extend(json_texts(&entry.path()));
        }
        out
    } else if path
        .extension()
        .is_some_and(|extension| extension == "json")
    {
        asterune_platform::fs::read_to_string(path)
            .into_iter()
            .collect()
    } else {
        Vec::new()
    }
}

#[derive(Default)]
struct Journal {
    renames: Vec<(PathBuf, PathBuf)>,
    kept: Vec<(PathBuf, Option<Vec<u8>>)>,
    made: Vec<PathBuf>,
}

impl Journal {
    fn keep(&mut self, path: PathBuf) {
        if !self.kept.iter().any(|(kept, _)| *kept == path) {
            let bytes = asterune_platform::fs::read(&path).ok();
            self.kept.push((path, bytes));
        }
    }

    fn undo(self, folder: &Path) {
        for (path, bytes) in self.kept.into_iter().rev() {
            let _ = match bytes {
                Some(bytes) => asterune_platform::fs::write(&path, bytes),
                None => asterune_platform::fs::remove_file(&path),
            };
        }
        for path in self.made.into_iter().rev() {
            let _ = asterune_platform::fs::remove_file(path);
        }
        for (from, to) in self.renames.into_iter().rev() {
            let _ = asterune_platform::fs::rename(to, from);
        }
        let _ = asterune_platform::fs::remove_dir_all(folder);
    }
}

fn landing(moves: &[(String, String)], file: &str) -> Option<String> {
    moves.iter().find_map(|(from, to)| {
        if file == from {
            Some(to.clone())
        } else {
            file.strip_prefix(from.as_str())
                .and_then(|rest| rest.strip_prefix('/'))
                .map(|rest| format!("{to}/{rest}"))
        }
    })
}

pub fn new_package(
    root: &Path,
    name: &PackageName,
    description: &str,
    roles: &[Role],
    languages: &[Language],
) -> Result<Made, PackageError> {
    if roles.is_empty() || languages.is_empty() {
        return Err(PackageError::new("a package needs a role and a language"));
    }
    if name.is_engine() {
        return Err(PackageError::new(format!(
            "{name} is in the engine's scope: choose a scope of your own"
        )));
    }
    if project_requirements(root)?.contains_key(name) {
        return Err(PackageError::new(format!(
            "the project lists {name} already"
        )));
    }
    let relative_folder = format!("{LOCAL_PACKAGES}/{}/{}", name.scope, name.name);
    let folder = root.join(&relative_folder);
    if asterune_platform::fs::exists(&folder) {
        return Err(PackageError::new(format!(
            "{relative_folder} exists already"
        )));
    }
    asterune_platform::fs::create_dir_all(&folder).map_err(io(&folder))?;
    let mut manifest = PackageManifest::new(name.clone(), roles.to_vec(), languages.to_vec());
    manifest.description = description.trim().to_owned();
    let text = serde_json::to_string_pretty(&manifest.to_json()).unwrap_or_default() + "\n";
    let manifest_path = folder.join(super::PACKAGE_FILE);
    asterune_platform::fs::write(&manifest_path, text).map_err(io(&manifest_path))?;
    let mut made = Made {
        folder: relative_folder.clone(),
        ..Made::default()
    };
    if roles.contains(&Role::Runtime) && languages.contains(&Language::Astra) {
        let entry = folder.join("Shared").join("init.astra");
        asterune_platform::fs::create_dir_all(entry.parent().expect("a file has a folder"))
            .map_err(io(&folder))?;
        let module = format!(
            "--!strict\n\n-- {name}: what `require(\"{name}\")` gives.\n\nlocal {} = {{}}\n\nreturn {}\n",
            module_name(name),
            module_name(name)
        );
        asterune_platform::fs::write(&entry, module).map_err(io(&entry))?;
        made.moved.push((String::new(), relative(root, &entry)));
    }
    let mut requirements = project_requirements(root)?;
    requirements.insert(
        name.clone(),
        Dependency {
            source: Source::Path(PathBuf::from(&relative_folder)),
            range: None,
            off: Vec::new(),
        },
    );
    write_requirements(root, &requirements)?;
    update_project(
        root,
        Some(&std::collections::BTreeSet::from([name.clone()])),
    )?;
    Ok(made)
}

fn module_name(name: &PackageName) -> String {
    name.name
        .split('-')
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

pub fn check_package(root: &Path) -> Result<PackageManifest, PackageError> {
    let manifest = PackageManifest::read(root)?;
    let name = manifest.name.to_string();
    crate::layout::read_package_world(root, &name)
        .map_err(|error| PackageError::new(format!("{name}: {error}")))?;
    for feature in manifest.features.keys() {
        let dir = root.join("features").join(feature);
        if asterune_platform::fs::is_dir(&dir) {
            crate::layout::read_package_world(&dir, &format!("{name}:{feature}"))
                .map_err(|error| PackageError::new(format!("{name}:{feature}: {error}")))?;
        }
    }
    if asterune_platform::fs::is_dir(root.join(crate::scene::SCENES_DIRECTORY)) {
        for key in
            crate::layout::scene_keys(root).map_err(|error| PackageError::new(error.to_string()))?
        {
            crate::layout::read_package_scene(root, &name, &key)
                .map_err(|error| PackageError::new(format!("{name}:{key}: {error}")))?;
        }
        for (feature, spec) in &manifest.features {
            for scene in &spec.ui {
                if !asterune_platform::fs::is_file(
                    root.join(crate::scene::SCENES_DIRECTORY)
                        .join(format!("{scene}.json")),
                ) && !asterune_platform::fs::is_file(
                    root.join(crate::scene::SCENES_DIRECTORY)
                        .join(scene)
                        .join(crate::scene::SCENE_FILE),
                ) {
                    return Err(PackageError::new(format!(
                        "{name}: feature {feature} shows the scene '{scene}', which the package does not have"
                    )));
                }
            }
        }
    }
    Ok(manifest)
}

pub type Run<'a> = &'a dyn Fn(&mut std::process::Command) -> std::io::Result<std::process::Output>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishPlan {
    pub name: PackageName,
    pub version: semver::Version,
    pub tag: String,
    pub tests: bool,
    pub refused: Option<String>,
}

fn git(dir: &Path, args: &[&str], run: Run) -> Result<String, PackageError> {
    let output = run(std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0"))
    .map_err(|error| PackageError::new(format!("git could not run: {error}")))?;
    if !output.status.success() {
        return Err(PackageError::new(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn plan_publish(dir: &Path, run: Run) -> Result<PublishPlan, PackageError> {
    let manifest = PackageManifest::read(dir)?;
    let tag = format!("v{}", manifest.version);
    let top = git(dir, &["rev-parse", "--show-toplevel"], run).ok();
    let at_root = top.as_deref().is_some_and(|top| {
        let top = Path::new(top.trim());
        asterune_fs::canonicalize(top)
            .ok()
            .zip(asterune_fs::canonicalize(dir).ok())
            .is_some_and(|(top, dir)| top == dir)
    });
    let refused = if top.is_none() {
        Some("It is not in a git repository: publishing tags its version there".to_owned())
    } else if !at_root {
        Some(format!(
            "It is inside the git repository at {}, not at its root: a package is published from a repository of its own (git init in its folder)",
            top.as_deref().unwrap_or_default().trim()
        ))
    } else if !git(dir, &["status", "--porcelain", "--", "."], run)?
        .trim()
        .is_empty()
    {
        Some("It has changes not committed: commit them first".to_owned())
    } else if !git(dir, &["tag", "--list", &tag], run)?.trim().is_empty() {
        Some(format!(
            "{tag} is tagged already: raise the version in package.json"
        ))
    } else {
        None
    };
    Ok(PublishPlan {
        name: manifest.name,
        version: manifest.version,
        tag,
        tests: asterune_platform::fs::is_file(dir.join("rust/Cargo.toml")),
        refused,
    })
}

pub fn publish(dir: &Path, verify: bool, run: Run) -> Result<String, PackageError> {
    check_package(dir)?;
    let plan = plan_publish(dir, run)?;
    if let Some(refused) = plan.refused {
        return Err(PackageError::new(format!(
            "{} cannot be published: {refused}",
            plan.name
        )));
    }
    if verify && plan.tests {
        let output = run(std::process::Command::new("cargo")
            .arg("test")
            .arg("--manifest-path")
            .arg(dir.join("rust/Cargo.toml")))
        .map_err(|error| PackageError::new(format!("cargo could not run: {error}")))?;
        if !output.status.success() {
            let said =
                String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
            let tail: Vec<&str> = said.lines().rev().take(20).collect();
            return Err(PackageError::new(format!(
                "{}'s crate does not pass its tests:\n{}",
                plan.name,
                tail.into_iter().rev().collect::<Vec<_>>().join("\n")
            )));
        }
    }
    git(
        dir,
        &[
            "tag",
            "-a",
            &plan.tag,
            "-m",
            &format!("{} {}", plan.name, plan.version),
        ],
        run,
    )?;
    Ok(plan.tag)
}
