use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::manifest::{Kind, Manifest, Root, Segment};
use crate::names::{self, Entry, ScriptKind};

pub const GAME_ROOTS: [&str; 6] = [
    "Server",
    "Client",
    "Shared",
    "Materials",
    "Audio",
    "EngineUI",
];
pub const PACKAGE_ROOTS: [&str; 3] = ["Shared", "Server", "Client"];
pub const PACKAGES_FOLDER: &str = "Packages";
pub const SCENES_FOLDER: &str = "scenes";
pub const EDITOR_FOLDER: &str = "editor";
pub const STUDIO_API: &str = "@asterune/studio-api";

pub const EDITOR_ROLE: &str = "editor";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Instance(String),
    Script(ScriptKind),
}

impl NodeKind {
    pub fn class(&self) -> &str {
        match self {
            Self::Instance(class) => class,
            Self::Script(kind) => kind.class_name(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub path: Vec<String>,
    pub kind: NodeKind,
    pub file: Option<PathBuf>,
}

impl Node {
    pub fn path_text(&self) -> String {
        self.path.join("/")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub folder: String,
    pub at: Vec<Segment>,
    pub nodes: Vec<Node>,
}

impl Mount {
    pub fn scripts(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(|node| node.file.is_some())
    }

    pub fn at_text(&self) -> String {
        self.at
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join("/")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub manifest: Manifest,
    pub mounts: Vec<Mount>,
    pub editor: Option<EditorCode>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorCode {
    pub dir: PathBuf,
    pub files: Vec<PathBuf>,
}

impl Package {
    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    pub fn dir(&self) -> &Path {
        &self.manifest.dir
    }

    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.mounts
            .iter()
            .flat_map(|mount| mount.nodes.iter().filter_map(|node| node.file.as_ref()))
            .chain(self.editor.iter().flat_map(|editor| editor.files.iter()))
    }

    pub fn id_of(&self, mount: &Mount, node: &Node) -> String {
        let mut id = self.name().to_owned();
        if mount.folder != "." {
            id.push('/');
            id.push_str(&mount.folder);
        }
        for step in &node.path {
            id.push('/');
            id.push_str(step);
        }
        id
    }
}

fn folder_of(dir: &Path, folder: &str) -> PathBuf {
    match folder {
        "." => dir.to_path_buf(),
        _ => dir.join(folder),
    }
}

pub fn scan(manifest: Manifest) -> Package {
    let roots = roots_of(&manifest);
    let dir = manifest.dir.clone();
    let classes = match manifest.kind {
        Kind::Game => sourcemap_classes(&dir),
        Kind::Package => HashMap::new(),
    };
    let skipped: Vec<PathBuf> = roots
        .iter()
        .map(|root| folder_of(&dir, &root.folder))
        .collect();
    let mounts = roots
        .into_iter()
        .map(|root| {
            let folder_dir = folder_of(&dir, &root.folder);
            let class = root
                .at
                .last()
                .map(|segment| segment.class.clone())
                .unwrap_or_default();
            let mut nodes = Vec::new();
            let scenes = manifest.kind == Kind::Game;
            read_folder(
                &folder_dir,
                Vec::new(),
                class,
                scenes,
                &skipped,
                &classes_under(&classes, &root.at),
                &mut nodes,
            );
            nodes.sort_by(|a, b| a.path.cmp(&b.path));
            if !scenes {
                prune_empty(&mut nodes);
            }
            Mount {
                folder: root.folder,
                at: root.at,
                nodes,
            }
        })
        .collect::<Vec<Mount>>();
    let mut mounts = mounts;
    mounts.sort_by_key(|mount| {
        mount
            .nodes
            .iter()
            .any(|node| matches!(node.kind, NodeKind::Script(ScriptKind::Script(_))))
    });
    let editor = (manifest.kind == Kind::Package && manifest.has_role(EDITOR_ROLE)).then(|| {
        let dir = dir.join(EDITOR_FOLDER);
        let mut files = Vec::new();
        astra_files(&dir, &mut files);
        EditorCode { dir, files }
    });
    Package {
        manifest,
        mounts,
        editor,
    }
}

fn roots_of(manifest: &Manifest) -> Vec<Root> {
    if !manifest.astra.roots.is_empty() {
        return manifest.astra.roots.clone();
    }
    let service = |name: &str| Segment {
        name: name.to_owned(),
        class: name.to_owned(),
    };
    let folder = |name: &str| Segment {
        name: name.to_owned(),
        class: "Folder".to_owned(),
    };
    let present = |folder: &str| asterune_platform::fs::is_dir(manifest.dir.join(folder));
    match manifest.kind {
        Kind::Game => {
            let mut roots: Vec<Root> = GAME_ROOTS
                .iter()
                .filter(|root| present(root))
                .map(|root| Root {
                    folder: (*root).to_owned(),
                    at: vec![service(root)],
                })
                .collect();
            if let Some(start) = &manifest.start {
                let scene = format!("{SCENES_FOLDER}/{start}");
                if present(&scene) {
                    roots.push(Root {
                        folder: scene,
                        at: vec![service("World")],
                    });
                }
            }
            roots
        }
        Kind::Package => {
            let (scope, name) = manifest
                .name
                .split_once('/')
                .unwrap_or(("", &manifest.name));
            PACKAGE_ROOTS
                .iter()
                .filter(|root| present(root))
                .map(|root| Root {
                    folder: (*root).to_owned(),
                    at: vec![
                        service(root),
                        folder(PACKAGES_FOLDER),
                        folder(scope),
                        folder(name),
                    ],
                })
                .collect()
        }
    }
}

pub fn is_program_dir(dir: &Path) -> bool {
    matches!(crate::manifest::read(dir), Ok(Some(_)) | Err(_))
}

pub fn skipped_dir(name: &str) -> bool {
    name.starts_with('.')
        || name == "node_modules"
        || name == "target"
        || name.starts_with("target-")
}

fn astra_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for (path, is_dir) in sorted_entries(dir) {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if is_dir {
            if !skipped_dir(name) && !is_program_dir(&path) {
                astra_files(&path, out);
            }
        } else if is_astra(name) {
            out.push(path);
        }
    }
}

pub fn is_astra(file_name: &str) -> bool {
    file_name.ends_with(".astra")
        && !file_name.ends_with(".d.astra")
        && !file_name.ends_with(".spec.astra")
}

fn sorted_entries(dir: &Path) -> Vec<(PathBuf, bool)> {
    let mut entries: Vec<(PathBuf, bool)> = asterune_platform::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| {
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (entry.path(), is_dir)
        })
        .collect();
    entries.sort();
    entries
}

fn read_folder(
    dir: &Path,
    path: Vec<String>,
    class: String,
    scenes: bool,
    skipped: &[PathBuf],
    classes: &HashMap<String, String>,
    nodes: &mut Vec<Node>,
) {
    let entries = sorted_entries(dir);
    let init = entries.iter().find_map(|(file, is_dir)| {
        let name = file.file_name()?.to_str()?;
        (!is_dir && name.starts_with("init.") && is_astra(name)).then(|| {
            let kind = match names::classify(&name.replacen("init", "x", 1), false) {
                Entry::Script { kind, .. } => kind,
                _ => ScriptKind::Module,
            };
            (file.clone(), kind)
        })
    });
    let key = path.join("/");
    let kind = match &init {
        Some((_, kind)) => NodeKind::Script(*kind),
        None => NodeKind::Instance(classes.get(&key).cloned().unwrap_or(class)),
    };
    nodes.push(Node {
        path: path.clone(),
        kind,
        file: init.map(|(file, _)| file),
    });
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (file, is_dir) in entries {
        let Some(file_name) = file
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        if is_dir {
            if skipped_dir(&file_name) || skipped.contains(&file) || is_program_dir(&file) {
                continue;
            }
            match names::classify(&file_name, true) {
                Entry::Directory { stem } => {
                    let name = names::unescape_stem(&stem);
                    if seen.contains_key(&name) {
                        continue;
                    }
                    let mut child = path.clone();
                    child.push(name.clone());
                    seen.insert(name, nodes.len());
                    read_folder(
                        &file,
                        child,
                        "Folder".to_owned(),
                        scenes,
                        skipped,
                        classes,
                        nodes,
                    );
                }
                _ => continue,
            }
            continue;
        }
        match names::classify(&file_name, false) {
            Entry::Script { stem, kind } if is_astra(&file_name) => {
                let name = names::unescape_stem(&stem);
                let mut child = path.clone();
                child.push(name.clone());
                if let Some(existing) = seen
                    .get(&name)
                    .copied()
                    .filter(|index| nodes[*index].file.is_none())
                {
                    nodes[existing].kind = NodeKind::Script(kind);
                    nodes[existing].file = Some(file);
                    continue;
                }
                seen.insert(name, nodes.len());
                nodes.push(Node {
                    path: child,
                    kind: NodeKind::Script(kind),
                    file: Some(file),
                });
            }
            Entry::Scene { stem } if scenes => {
                let name = names::unescape_stem(&stem);
                if seen.contains_key(&name) {
                    continue;
                }
                let mut child = path.clone();
                child.push(name.clone());
                let class = classes
                    .get(&child.join("/"))
                    .cloned()
                    .unwrap_or_else(|| "Folder".to_owned());
                seen.insert(name, nodes.len());
                nodes.push(Node {
                    path: child,
                    kind: NodeKind::Instance(class),
                    file: None,
                });
            }
            _ => {}
        }
    }
}

fn prune_empty(nodes: &mut Vec<Node>) {
    let mut kept = vec![false; nodes.len()];
    let mut last: Option<usize> = None;
    for index in (0..nodes.len()).rev() {
        let node = &nodes[index];
        kept[index] = node.path.is_empty()
            || node.file.is_some()
            || last.is_some_and(|last| nodes[last].path.starts_with(&node.path));
        if kept[index] {
            last = Some(index);
        }
    }
    let mut kept = kept.into_iter();
    nodes.retain(|_| kept.next().unwrap_or(true));
}

fn sourcemap_classes(dir: &Path) -> HashMap<String, String> {
    fn walk(node: &serde_json::Value, path: &str, out: &mut HashMap<String, String>) {
        for child in node
            .get("children")
            .and_then(|children| children.as_array())
            .into_iter()
            .flatten()
        {
            let (Some(name), Some(class)) = (
                child.get("name").and_then(|name| name.as_str()),
                child.get("className").and_then(|class| class.as_str()),
            ) else {
                continue;
            };
            let at = if path.is_empty() {
                name.to_owned()
            } else {
                format!("{path}/{name}")
            };
            out.insert(at.clone(), class.to_owned());
            walk(child, &at, out);
        }
    }
    let mut out = HashMap::new();
    if let Some(map) = asterune_platform::fs::read_to_string(dir.join("sourcemap.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    {
        walk(&map, "", &mut out);
    }
    out
}

fn classes_under(classes: &HashMap<String, String>, at: &[Segment]) -> HashMap<String, String> {
    let prefix: String = at
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join("/");
    classes
        .iter()
        .filter_map(|(path, class)| {
            let rest = path.strip_prefix(&prefix)?.strip_prefix('/')?;
            Some((rest.to_owned(), class.clone()))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::manifest;

    pub(crate) fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, text) in files {
            let path = root.join(path);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, text).unwrap();
        }
    }

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("astra-project-{name}-{}", std::process::id()));
        let _ = asterune_platform::fs::remove_dir_all(&dir);
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shape(mount: &Mount) -> Vec<String> {
        mount
            .nodes
            .iter()
            .map(|node| format!("{} {}", node.path_text(), node.kind.class()))
            .collect()
    }

    #[test]
    fn roots_mount_folders_init_modules_and_scripts() {
        let dir = scratch("roots");
        write(
            &dir,
            &[
                (
                    "package.json",
                    r#"{ "name": "@asterune/core", "asterune": "^26.1", "astra": { "roots": {
                        "CoreScripts": "EngineUI/CoreScripts", "AstGui": "EngineUI/AstGui:ScreenGui" } } }"#,
                ),
                ("CoreScripts/Engine.astra", ""),
                ("CoreScripts/ChatController/init.astra", ""),
                ("CoreScripts/ChatController/ChatBubbles.astra", ""),
                ("CoreScripts/Menus/Pages.astra", ""),
                ("CoreScripts/Types.d.astra", ""),
                ("CoreScripts/Engine.spec.astra", ""),
                ("CoreScripts/README.md", ""),
                ("AstGui/StarterScript.client.astra", ""),
                (
                    "CoreScripts/nested/package.json",
                    r#"{ "name": "@asterune/nested", "asterune": "*" }"#,
                ),
                ("CoreScripts/nested/Hidden.astra", ""),
            ],
        );
        let package = scan(manifest::read(&dir).unwrap().unwrap());
        assert_eq!(
            package.mounts[0].at_text(),
            "EngineUI/CoreScripts",
            "modules before starters"
        );
        assert_eq!(
            shape(&package.mounts[0]),
            [
                " Folder",
                "ChatController ModuleScript",
                "ChatController/ChatBubbles ModuleScript",
                "Engine ModuleScript",
                "Menus Folder",
                "Menus/Pages ModuleScript"
            ]
        );
        assert_eq!(package.mounts[1].at_text(), "EngineUI/AstGui");
        assert_eq!(
            shape(&package.mounts[1]),
            [" ScreenGui", "StarterScript Script"]
        );
        let chat = &package.mounts[0].nodes[1];
        assert_eq!(
            package.id_of(&package.mounts[0], chat),
            "@asterune/core/CoreScripts/ChatController"
        );
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn package_root_with_init_is_module() {
        let dir = scratch("ui");
        write(
            &dir,
            &[
                (
                    "package.json",
                    r#"{ "name": "@asterune/ui", "asterune": "*", "astra": { "roots": { ".": "EngineUI/CoreScripts/AsteruneUI" } } }"#,
                ),
                ("init.astra", ""),
                ("Button.astra", ""),
            ],
        );
        let package = scan(manifest::read(&dir).unwrap().unwrap());
        assert_eq!(
            shape(&package.mounts[0]),
            [" ModuleScript", "Button ModuleScript"]
        );
        assert_eq!(
            package.id_of(&package.mounts[0], &package.mounts[0].nodes[1]),
            "@asterune/ui/Button"
        );
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn game_and_package_conventions() {
        let dir = scratch("game");
        write(
            &dir,
            &[
                ("asterune.json", r#"{ "name": "Demo", "start": "main" }"#),
                ("Server/Boot.server.astra", ""),
                ("scenes/main/Door~k3f9q.client.astra", ""),
                ("scenes/main/Lamp.json", "{}"),
                ("scenes/other/Skip.client.astra", ""),
                (
                    "kit/package.json",
                    r#"{ "name": "@me/kit", "asterune": "*" }"#,
                ),
                ("kit/Client/Hud.client.astra", ""),
            ],
        );
        let game = scan(manifest::read(&dir).unwrap().unwrap());
        let mounted: Vec<String> = game
            .mounts
            .iter()
            .map(|mount| format!("{} {:?}", mount.at_text(), shape(mount)))
            .collect();
        assert_eq!(
            mounted,
            [
                r#"Server [" Server", "Boot Script"]"#,
                r#"World [" World", "Door Script", "Lamp Folder"]"#
            ]
        );
        let kit = scan(manifest::read(&dir.join("kit")).unwrap().unwrap());
        assert_eq!(kit.mounts[0].at_text(), "Client/Packages/@me/kit");
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn editor_package_is_files_by_path() {
        let dir = scratch("plugin");
        write(
            &dir,
            &[
                (
                    "package.json",
                    r#"{ "name": "@me/palette", "asterune": "*", "roles": ["editor"] }"#,
                ),
                ("editor/init.astra", ""),
                ("editor/util/Colors.astra", ""),
            ],
        );
        let package = scan(manifest::read(&dir).unwrap().unwrap());
        let editor = package.editor.unwrap();
        let files: Vec<_> = editor
            .files
            .iter()
            .map(|file| file.strip_prefix(&dir).unwrap().to_owned())
            .collect();
        assert_eq!(
            files,
            [
                PathBuf::from("editor/init.astra"),
                PathBuf::from("editor/util/Colors.astra")
            ]
        );
        assert!(package.mounts.is_empty());
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prune_keeps_only_folders_holding_scripts() {
        let node = |path: &str, script: bool| Node {
            path: path
                .split('/')
                .filter(|step| !step.is_empty())
                .map(str::to_owned)
                .collect(),
            kind: NodeKind::Instance("Folder".to_owned()),
            file: script.then(|| PathBuf::from(path)),
        };
        let mut nodes = vec![
            node("", false),
            node("A", false),
            node("A/Empty", false),
            node("A/Empty/Deeper", false),
            node("A/Full", false),
            node("A/Full/Inner", false),
            node("A/Full/Inner/Script", true),
            node("AB", false),
            node("Script", true),
            node("Script/Empty", false),
            node("Z", false),
        ];
        prune_empty(&mut nodes);
        let left: Vec<String> = nodes.iter().map(Node::path_text).collect();
        assert_eq!(
            left,
            [
                "",
                "A",
                "A/Full",
                "A/Full/Inner",
                "A/Full/Inner/Script",
                "Script"
            ]
        );
    }
}
