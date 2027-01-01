use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::instance::{ClassId, InstanceComponent, InstanceId, InstanceOrigin, ScriptComponent};
use crate::world::World;

#[derive(Clone, Copy, Debug)]
pub enum BundledPackage {
    Embedded(PackageTree),
    Live {
        checkout: &'static str,
        dir: &'static str,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct PackageTree {
    pub name: &'static str,
    pub alias: Option<&'static str>,
    pub dir: &'static str,
    pub manifest: &'static str,
    pub roots: &'static [BundledRoot],
}

#[derive(Clone, Copy, Debug)]
pub struct BundledRoot {
    pub folder: &'static str,
    pub at: &'static [(&'static str, &'static str)],
    pub nodes: &'static [BundledNode],
}

#[derive(Clone, Copy, Debug)]
pub struct BundledNode {
    pub path: &'static str,
    pub class: &'static str,
    pub runs_on: u8,
    pub file: &'static str,
    pub source: BundledText,
    pub id: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub enum BundledText {
    Embedded(&'static str),
    Live(&'static str),
}

impl BundledText {
    pub fn get(self) -> &'static str {
        static READ: Mutex<Option<HashMap<&'static str, &'static str>>> = Mutex::new(None);
        let path = match self {
            Self::Embedded(text) => return text,
            Self::Live(path) => path,
        };
        let mut read = READ.lock().unwrap_or_else(|held| held.into_inner());
        read.get_or_insert_default().entry(path).or_insert_with(|| {
            asterune_platform::fs::read_to_string(path)
                .unwrap_or_else(|error| panic!("reading {path}: {error}"))
                .leak()
        })
    }
}

impl Deref for BundledPackage {
    type Target = PackageTree;

    fn deref(&self) -> &PackageTree {
        match self {
            Self::Embedded(tree) => tree,
            Self::Live { checkout, dir } => PackageTree::live(checkout, dir),
        }
    }
}

impl PackageTree {
    fn live(checkout: &'static str, dir: &'static str) -> &'static Self {
        type Read = HashMap<(&'static str, &'static str), &'static PackageTree>;
        static READ: Mutex<Option<Read>> = Mutex::new(None);
        let mut read = READ.lock().unwrap_or_else(|held| held.into_inner());
        read.get_or_insert_default()
            .entry((checkout, dir))
            .or_insert_with(|| Box::leak(Box::new(Self::read(Path::new(checkout), dir))))
    }

    fn read(checkout: &Path, dir: &'static str) -> Self {
        use asterune_astra_project::bundled::{class_and_side, load, relative};
        let folder = checkout.join(dir);
        assert!(
            asterune_platform::fs::is_dir(&folder),
            "this development build reads its bundled scripts from the source tree, and {} is \
             gone (build with `--profile dist` or ASTERUNE_EMBED_SCRIPTS=1 to embed them)",
            folder.display()
        );
        let package = load(&folder);
        let manifest = package.manifest.file();
        let roots = package.mounts.iter().map(|mount| BundledRoot {
            folder: leak(mount.folder.clone()),
            at: mount
                .at
                .iter()
                .map(|step| (leak(step.name.clone()), leak(step.class.clone())))
                .collect::<Vec<_>>()
                .leak(),
            nodes: mount
                .nodes
                .iter()
                .map(|node| {
                    let (class, runs_on) = class_and_side(&node.kind);
                    let (file, source) = match &node.file {
                        Some(file) => (
                            leak(relative(file, checkout)),
                            BundledText::Live(leak(file.display().to_string())),
                        ),
                        None => ("", BundledText::Embedded("")),
                    };
                    BundledNode {
                        path: leak(node.path_text()),
                        class: leak(class.to_owned()),
                        runs_on,
                        file,
                        source,
                        id: leak(package.id_of(mount, node)),
                    }
                })
                .collect::<Vec<_>>()
                .leak(),
        });
        Self {
            name: leak(package.name().to_owned()),
            alias: package.manifest.astra.alias.clone().map(leak),
            dir,
            manifest: BundledText::Live(leak(manifest.display().to_string())).get(),
            roots: roots.collect::<Vec<_>>().leak(),
        }
    }
}

fn leak(text: String) -> &'static str {
    text.leak()
}

pub fn live_scripts_root() -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let value = asterune_env::LIVE_SCRIPTS.os()?;
    match value.to_str() {
        Some("" | "0") => None,
        Some("1") => Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))),
        _ => Some(PathBuf::from(value)),
    }
}

impl BundledNode {
    pub fn is_script(&self) -> bool {
        !self.file.is_empty()
    }

    pub fn name(&self) -> &'static str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    pub fn parent_path(&self) -> Option<&'static str> {
        if self.path.is_empty() {
            return None;
        }
        Some(self.path.rsplit_once('/').map_or("", |(parent, _)| parent))
    }

    pub fn class_id(&self) -> ClassId {
        ClassId::from_name(self.class).unwrap_or(ClassId::Folder)
    }

    pub fn is_within(&self, other: &BundledNode) -> bool {
        other.path.is_empty()
            || self.path == other.path
            || self
                .path
                .strip_prefix(other.path)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    pub fn source_for(&self, origin: InstanceOrigin) -> Cow<'static, str> {
        if origin != InstanceOrigin::ToolTrusted
            && let Some(root) = live_scripts_root()
            && let Ok(source) = asterune_platform::fs::read_to_string(root.join(self.file))
        {
            return Cow::Owned(source);
        }
        Cow::Borrowed(self.source.get())
    }
}

impl BundledRoot {
    pub fn name(&self) -> &'static str {
        self.at.last().map_or("", |(name, _)| name)
    }

    pub fn scripts(&self) -> impl Iterator<Item = &'static BundledNode> {
        self.nodes.iter().filter(|node| node.is_script())
    }
}

impl PackageTree {
    pub fn nodes(&self) -> impl Iterator<Item = (&'static BundledRoot, &'static BundledNode)> {
        self.roots
            .iter()
            .flat_map(|root| root.nodes.iter().map(move |node| (root, node)))
    }

    pub fn scripts(&self) -> impl Iterator<Item = &'static BundledNode> {
        self.roots.iter().flat_map(BundledRoot::scripts)
    }

    pub fn script(&self, root: &str, name: &str) -> Option<&'static BundledNode> {
        let root = self
            .roots
            .iter()
            .find(|candidate| candidate.name() == root)?;
        root.scripts().find(|node| node.path == name)
    }

    pub fn root(&self, name: &str) -> Option<&'static BundledRoot> {
        self.roots.iter().find(|root| root.name() == name)
    }

    pub fn dependencies(&self) -> Vec<String> {
        let manifest: serde_json::Value = serde_json::from_str(self.manifest).unwrap_or_default();
        manifest
            .get("dependencies")
            .and_then(serde_json::Value::as_object)
            .map(|dependencies| dependencies.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn files(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let dir = self.dir;
        self.scripts().map(move |node| {
            let file = node.file.strip_prefix(dir).unwrap_or(node.file);
            (file.trim_start_matches('/'), node.source.get())
        })
    }
}

pub fn install(
    world: &mut World,
    package: &BundledPackage,
    origin: InstanceOrigin,
    skip: impl Fn(&BundledNode) -> bool,
) -> Option<InstanceId> {
    let mut first = None;
    for root in package.roots {
        let Some(parent) = mount_parent(world, root, origin) else {
            continue;
        };
        let fresh = origin == InstanceOrigin::ToolTrusted
            && root.folder == "."
            && root.nodes.first().is_some_and(|top| !top.is_script());
        if fresh {
            let instances = world.instances_mut();
            for id in instances.children(parent) {
                if instances
                    .get(id)
                    .is_some_and(|node| node.name == root.name())
                {
                    let _ = instances.destroy(id);
                }
            }
        }
        let mut placed: HashMap<&'static str, InstanceId> =
            HashMap::with_capacity(root.nodes.len());
        let mut skipped: Vec<&BundledNode> = Vec::new();
        for node in root.nodes {
            if skipped.iter().any(|gone| node.is_within(gone)) {
                continue;
            }
            if skip(node) {
                skipped.push(node);
                continue;
            }
            let under = match node.parent_path() {
                None => parent,
                Some(path) => match placed.get(path) {
                    Some(id) => *id,
                    None => continue,
                },
            };
            let name = if node.path.is_empty() {
                root.name()
            } else {
                node.name()
            };
            let id = if node.is_script() {
                install_script(world, under, name, node, origin)
            } else {
                ensure_child(world, under, name, node.class_id(), origin)
            };
            placed.insert(node.path, id);
        }
        if let Some(top) = placed.get("") {
            first.get_or_insert(*top);
        }
    }
    if let Some(top) = first {
        world.set_require_alias(package.name, top);
        if let Some(alias) = package.alias {
            world.set_require_alias(alias, top);
        }
    }
    first
}

fn mount_parent(
    world: &mut World,
    root: &BundledRoot,
    origin: InstanceOrigin,
) -> Option<InstanceId> {
    let (service, rest) = root.at.split_first()?;
    let data_model = world.data_model.root;
    let mut at = world
        .instances()
        .find_first_child(data_model, service.0, false)?;
    for (name, class) in &rest[..rest.len().saturating_sub(1)] {
        at = ensure_child(
            world,
            at,
            name,
            ClassId::from_name(class).unwrap_or(ClassId::Folder),
            origin,
        );
    }
    Some(at)
}

fn ensure_child(
    world: &mut World,
    parent: InstanceId,
    name: &str,
    class: ClassId,
    origin: InstanceOrigin,
) -> InstanceId {
    let instances = world.instances_mut();
    if let Some(existing) = instances.find_first_child(parent, name, false) {
        return existing;
    }
    let component = match class {
        ClassId::ScreenGui => InstanceComponent::GuiLayer(Default::default()),
        _ => InstanceComponent::None,
    };
    let id = instances.allocate(class, name, component);
    let _ = instances.set_origin(id, origin);
    let _ = instances.set_parent(id, Some(parent));
    id
}

fn install_script(
    world: &mut World,
    under: InstanceId,
    name: &str,
    node: &BundledNode,
    origin: InstanceOrigin,
) -> InstanceId {
    let instances = world.instances_mut();
    let existing = if origin == InstanceOrigin::ToolTrusted {
        let mut trusted = None;
        for id in instances.children(under) {
            if !instances
                .get(id)
                .is_some_and(|candidate| candidate.name == name)
            {
                continue;
            }
            if trusted.is_none()
                && instances.origin(id) == origin
                && instances
                    .get(id)
                    .is_some_and(|candidate| candidate.class == node.class_id())
            {
                trusted = Some(id);
            } else {
                let _ = instances.destroy(id);
            }
        }
        trusted
    } else {
        instances.find_first_child(under, name, false)
    };
    existing.unwrap_or_else(|| {
        let id = instances.allocate(
            node.class_id(),
            name,
            InstanceComponent::Script(ScriptComponent {
                source: node.source_for(origin).into_owned(),
                disabled: false,
                runs_on: node.runs_on,
                starts_early: false,
                cooked: None,
            }),
        );
        let _ = instances.set_origin(id, origin);
        let _ = instances.set_parent(id, Some(under));
        id
    })
}

impl World {
    pub fn set_require_alias(&mut self, alias: &str, target: InstanceId) {
        self.require_aliases.insert(alias.to_owned(), target);
    }

    pub fn require_alias<'a>(&self, specifier: &'a str) -> Option<(InstanceId, &'a str)> {
        self.require_aliases
            .iter()
            .filter_map(|(alias, target)| {
                let rest = specifier.strip_prefix(alias.as_str())?;
                let rest = if rest.is_empty() {
                    rest
                } else {
                    rest.strip_prefix('/')?
                };
                Some((alias.len(), *target, rest))
            })
            .max_by_key(|(length, _, _)| *length)
            .map(|(_, target, rest)| (target, rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: BundledPackage = BundledPackage::Embedded(PackageTree {
        name: "@asterune/runtime",
        alias: Some("@runtime"),
        dir: "engine/assets/scripts/runtime",
        manifest: "{}",
        roots: &[BundledRoot {
            folder: ".",
            at: &[
                ("Shared", "Shared"),
                ("Asterune", "Folder"),
                ("Runtime", "Folder"),
            ],
            nodes: &[
                BundledNode {
                    path: "",
                    class: "ModuleScript",
                    runs_on: 0,
                    file: "engine/assets/scripts/runtime/init.astra",
                    source: BundledText::Embedded("return 'runtime'"),
                    id: "@asterune/runtime",
                },
                BundledNode {
                    path: "Signal",
                    class: "ModuleScript",
                    runs_on: 0,
                    file: "engine/assets/scripts/runtime/Signal.astra",
                    source: BundledText::Embedded("return 'signal'"),
                    id: "@asterune/runtime/Signal",
                },
                BundledNode {
                    path: "Inner",
                    class: "Folder",
                    runs_on: 0,
                    file: "",
                    source: BundledText::Embedded(""),
                    id: "@asterune/runtime/Inner",
                },
                BundledNode {
                    path: "Inner/Deep",
                    class: "ModuleScript",
                    runs_on: 0,
                    file: "engine/assets/scripts/runtime/Inner/Deep.astra",
                    source: BundledText::Embedded("return 'deep'"),
                    id: "@asterune/runtime/Inner/Deep",
                },
            ],
        }],
    });

    fn shared(world: &World) -> InstanceId {
        world
            .data_model
            .get_service(ClassId::Shared)
            .expect("a Shared service")
    }

    fn source_of(world: &World, id: InstanceId) -> String {
        match &world.instances().get(id).unwrap().component {
            InstanceComponent::Script(script) => script.source.clone(),
            other => panic!("not a script: {other:?}"),
        }
    }

    #[test]
    fn package_install_respects_root_path() {
        let mut world = World::new();
        let top = install(&mut world, &PACKAGE, InstanceOrigin::ToolTrusted, |_| false).unwrap();
        let instances = world.instances();
        let asterune = instances
            .find_first_child(shared(&world), "Asterune", false)
            .unwrap();
        assert_eq!(
            instances.find_first_child(asterune, "Runtime", false),
            Some(top)
        );
        assert_eq!(instances.get(top).unwrap().class, ClassId::ModuleScript);
        let inner = instances.find_first_child(top, "Inner", false).unwrap();
        assert_eq!(instances.get(inner).unwrap().class, ClassId::Folder);
        let deep = instances.find_first_child(inner, "Deep", false).unwrap();
        assert_eq!(source_of(&world, deep), "return 'deep'");
        assert_eq!(
            world.require_alias("@asterune/runtime/Signal"),
            Some((top, "Signal"))
        );
        assert_eq!(world.require_alias("@runtime"), Some((top, "")));
        assert_eq!(
            world.require_alias("@runtimes/x"),
            None,
            "an alias is a whole path segment"
        );
    }

    #[test]
    fn skipped_nodes_exclude_descendants() {
        let mut world = World::new();
        let top = install(
            &mut world,
            &PACKAGE,
            InstanceOrigin::EngineDefault,
            |node| node.id == "@asterune/runtime/Inner",
        )
        .unwrap();
        let instances = world.instances();
        assert!(instances.find_first_child(top, "Inner", false).is_none());
        assert!(instances.find_first_child(top, "Signal", false).is_some());
        assert!(PACKAGE.roots[0].nodes[3].is_within(&PACKAGE.roots[0].nodes[2]));
        assert!(!PACKAGE.roots[0].nodes[1].is_within(&PACKAGE.roots[0].nodes[2]));
    }

    #[test]
    fn live_scripts_preserve_editor_scripts() {
        let directory = asterune_testkit::scratch("bundled-live");
        let node = &PACKAGE.roots[0].nodes[1];
        let path = directory.join(node.file);
        asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
        asterune_platform::fs::write(&path, "return 'live'").unwrap();
        // SAFETY: each test runs in a process of its own (nextest).
        unsafe { std::env::set_var(asterune_env::LIVE_SCRIPTS.name(), &directory) };
        let live = node.source_for(InstanceOrigin::EngineDefault);
        let trusted = node.source_for(InstanceOrigin::ToolTrusted);
        unsafe { std::env::remove_var(asterune_env::LIVE_SCRIPTS.name()) };
        assert_eq!(live, "return 'live'");
        assert_eq!(trusted, node.source.get());
    }

    #[test]
    fn trusted_install_replaces_existing_script_by_name() {
        let mut world = World::new();
        let home = shared(&world);
        let asterune = ensure_child(
            &mut world,
            home,
            "Asterune",
            ClassId::Folder,
            InstanceOrigin::EngineDefault,
        );
        let impostor = world.instances_mut().allocate(
            ClassId::ModuleScript,
            "Runtime",
            InstanceComponent::Script(ScriptComponent {
                source: "return 'the place''s own'".into(),
                disabled: false,
                ..Default::default()
            }),
        );
        world
            .instances_mut()
            .set_parent(impostor, Some(asterune))
            .unwrap();

        let adopted = install(&mut world, &PACKAGE, InstanceOrigin::EngineDefault, |_| {
            false
        })
        .unwrap();
        assert_eq!(
            adopted, impostor,
            "a core script a place overrides stays the place's"
        );

        let twin =
            world
                .instances_mut()
                .allocate(ClassId::Folder, "Runtime", InstanceComponent::None);
        world
            .instances_mut()
            .set_parent(twin, Some(asterune))
            .unwrap();

        let installed =
            install(&mut world, &PACKAGE, InstanceOrigin::ToolTrusted, |_| false).unwrap();
        assert_ne!(installed, impostor, "an engine tool is never stood in for");
        assert!(
            world.instances().get(twin).is_none(),
            "nor is a second namesake kept"
        );
        assert_eq!(
            world.instances().origin(installed),
            InstanceOrigin::ToolTrusted
        );
        assert_eq!(source_of(&world, installed), "return 'runtime'");

        let again = install(&mut world, &PACKAGE, InstanceOrigin::ToolTrusted, |_| false).unwrap();
        assert_eq!(again, installed, "and installing again keeps it");
    }

    #[test]
    fn trusted_folder_package_is_recreated() {
        const PROGRAM: BundledPackage = BundledPackage::Embedded(PackageTree {
            name: "@asterune/studio",
            alias: None,
            dir: "engine/assets/studio",
            manifest: "{}",
            roots: &[BundledRoot {
                folder: ".",
                at: &[("Shared", "Shared"), ("Studio", "Folder")],
                nodes: &[
                    BundledNode {
                        path: "",
                        class: "Folder",
                        runs_on: 0,
                        file: "",
                        source: BundledText::Embedded(""),
                        id: "@asterune/studio",
                    },
                    BundledNode {
                        path: "App",
                        class: "ModuleScript",
                        runs_on: 0,
                        file: "engine/assets/studio/App.astra",
                        source: BundledText::Embedded("return 1"),
                        id: "@asterune/studio/App",
                    },
                ],
            }],
        });
        let mut world = World::new();
        let first = install(&mut world, &PROGRAM, InstanceOrigin::ToolTrusted, |_| false).unwrap();
        let again = install(&mut world, &PROGRAM, InstanceOrigin::ToolTrusted, |_| false).unwrap();
        assert_ne!(first, again);
        assert!(
            world.instances().get(first).is_none(),
            "no stale copy is kept"
        );
        assert_eq!(world.require_alias("@asterune/studio"), Some((again, "")));
        assert_eq!(
            PROGRAM.files().collect::<Vec<_>>(),
            [("App.astra", "return 1")]
        );
    }

    #[test]
    fn live_package_is_read_from_folder() {
        let checkout = asterune_testkit::scratch("bundled-live-package");
        let write = |file: &str, text: &str| {
            let path = checkout.join("tools/panel").join(file);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, text).unwrap();
        };
        write(
            "package.json",
            r#"{ "name": "@asterune/panel", "asterune": "*",
                "astra": { "roots": { "AstGui": "EngineUI/AstGui:ScreenGui" } } }"#,
        );
        write("AstGui/Main.client.astra", "print('main')");
        write("AstGui/Parts/Row.astra", "return 'row'");
        let package = BundledPackage::Live {
            checkout: checkout.display().to_string().leak(),
            dir: "tools/panel",
        };
        assert_eq!(package.name, "@asterune/panel");
        let mut found: Vec<_> = package
            .scripts()
            .map(|node| {
                (
                    node.path,
                    node.class,
                    node.runs_on,
                    node.file,
                    node.source.get(),
                )
            })
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                (
                    "Main",
                    "Script",
                    crate::side::RUNS_ON_CLIENT,
                    "tools/panel/AstGui/Main.client.astra",
                    "print('main')"
                ),
                (
                    "Parts/Row",
                    "ModuleScript",
                    0,
                    "tools/panel/AstGui/Parts/Row.astra",
                    "return 'row'"
                ),
            ]
        );
    }
}
