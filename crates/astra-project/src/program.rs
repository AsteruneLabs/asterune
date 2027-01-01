use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use asterune_luau_lang::{DocId, GlobalEnv, InstanceTree, NodeId, Workspace};

use crate::discover::Registry;
use crate::manifest::{self, Kind, Mode};
use crate::package::{self, Mount, Package};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramKind {
    Game,
    Package,
    Plugin,
    Folder,
}

#[derive(Clone, Debug)]
pub struct Document {
    pub doc: DocId,
    pub file: PathBuf,
    pub name: String,
    pub own: bool,
    pub package: String,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub kind: ProgramKind,
    pub name: String,
    pub root: PathBuf,
    pub mode: Option<Mode>,
    pub tree: InstanceTree,
    pub documents: Vec<Document>,
    pub aliases: Vec<(String, NodeId)>,
    pub closed: bool,
    pub inputs: Vec<PathBuf>,
    pub packages: Vec<String>,
}

pub trait Docs {
    fn doc(&mut self, file: &Path) -> DocId;
}

impl<F: FnMut(&Path) -> DocId> Docs for F {
    fn doc(&mut self, file: &Path) -> DocId {
        self(file)
    }
}

struct Builder<'a> {
    tree: InstanceTree,
    next: u64,
    nodes: HashMap<Vec<String>, NodeId>,
    documents: Vec<Document>,
    aliases: Vec<(String, NodeId)>,
    docs: &'a mut dyn Docs,
}

impl Builder<'_> {
    fn add(&mut self, path: &[String], class: &str) -> NodeId {
        if let Some(node) = self.nodes.get(path) {
            return *node;
        }
        let parent = match path.split_last() {
            Some((_, [])) => self.nodes[&Vec::new()],
            Some((_, parent)) => self.add(parent, "Folder"),
            None => unreachable!("the DataModel is made first"),
        };
        self.next += 1;
        let node = self.tree.add(
            self.next,
            path.last().expect("a step").clone(),
            class,
            Some(parent),
        );
        self.nodes.insert(path.to_vec(), node);
        node
    }

    fn mount(&mut self, package: &Package, mount: &Mount, own: bool) -> NodeId {
        let base: Vec<String> = mount
            .at
            .iter()
            .map(|segment| segment.name.clone())
            .collect();
        for depth in 1..base.len() {
            self.add(&base[..depth], &mount.at[depth - 1].class);
        }
        let mut top = None;
        for node in &mount.nodes {
            let mut path = base.clone();
            path.extend(node.path.iter().cloned());
            let id = self.add(&path, node.kind.class());
            if let Some(file) = &node.file {
                let doc = self.docs.doc(file);
                self.tree.set_document(id, doc);
                self.documents.push(Document {
                    doc,
                    file: file.clone(),
                    name: file.to_string_lossy().into_owned(),
                    own,
                    package: package.name().to_owned(),
                });
            }
            top.get_or_insert(id);
        }
        top.unwrap_or_else(|| {
            self.add(
                &base,
                &mount
                    .at
                    .last()
                    .map(|segment| segment.class.clone())
                    .unwrap_or_default(),
            )
        })
    }

    fn mount_package(&mut self, package: &Package, own: bool) {
        let mut first = None;
        for mount in &package.mounts {
            let node = self.mount(package, mount, own);
            first.get_or_insert(node);
        }
        if let Some(node) = first {
            self.aliases.push((package.name().to_owned(), node));
            if let Some(alias) = &package.manifest.astra.alias {
                self.aliases.push((alias.clone(), node));
            }
        }
    }
}

fn needed(main: &Package, registry: &Registry, plugin: bool) -> Vec<Package> {
    fn visit(
        package: &Package,
        registry: &Registry,
        seen: &mut HashSet<String>,
        out: &mut Vec<Package>,
    ) {
        for dependency in &package.manifest.dependencies {
            if seen.contains(&dependency.name) {
                continue;
            }
            let found = match &dependency.path {
                Some(path) => manifest::read(&package.dir().join(path))
                    .ok()
                    .flatten()
                    .map(package::scan),
                None => registry.find(&dependency.name).cloned(),
            };
            if let Some(found) = found {
                seen.insert(found.name().to_owned());
                visit(&found, registry, seen, out);
                out.push(found);
            }
        }
    }
    let mut seen: HashSet<String> = HashSet::from([main.name().to_owned()]);
    let mut out = Vec::new();
    for implicit in registry.implicit() {
        if seen.insert(implicit.name().to_owned()) {
            visit(implicit, registry, &mut seen, &mut out);
            out.push(implicit.clone());
        }
    }
    if plugin
        && seen.insert(package::STUDIO_API.to_owned())
        && let Some(api) = registry.find(package::STUDIO_API)
    {
        visit(api, registry, &mut seen, &mut out);
        out.push(api.clone());
    }
    visit(main, registry, &mut seen, &mut out);
    out
}

pub fn program(main: &Package, registry: &Registry, docs: &mut dyn Docs) -> Program {
    build(main, registry, docs, main.editor.is_some())
}

fn build(main: &Package, registry: &Registry, docs: &mut dyn Docs, plugin: bool) -> Program {
    let mut tree = InstanceTree::new();
    let root = tree.add(1, "Game", "DataModel", None);
    let mut builder = Builder {
        tree,
        next: 1,
        nodes: HashMap::from([(Vec::new(), root)]),
        documents: Vec::new(),
        aliases: Vec::new(),
        docs,
    };
    let dependencies = needed(main, registry, plugin);
    for dependency in &dependencies {
        builder.mount_package(dependency, false);
    }
    builder.mount_package(main, true);
    let kind = match (main.manifest.kind, &main.editor) {
        (Kind::Game, _) => ProgramKind::Game,
        (Kind::Package, Some(_)) => ProgramKind::Plugin,
        (Kind::Package, None) => ProgramKind::Package,
    };
    if let Some(editor) = &main.editor {
        for file in &editor.files {
            let doc = builder.docs.doc(file);
            builder.documents.push(Document {
                doc,
                file: file.clone(),
                name: relative_name(main.dir(), file),
                own: true,
                package: main.name().to_owned(),
            });
        }
    }
    let mut packages = vec![main.name().to_owned()];
    packages.extend(dependencies.iter().map(|package| package.name().to_owned()));
    for package in std::iter::once(main).chain(&dependencies) {
        for (alias, target) in &package.manifest.astra.aliases {
            if let Some(node) = resolve_target(&builder, target) {
                builder.aliases.push((alias.clone(), node));
            }
        }
    }
    let mut inputs = vec![main.manifest.file()];
    inputs.extend(dependencies.iter().map(|package| package.manifest.file()));
    Program {
        kind,
        name: main.name().to_owned(),
        root: main.dir().to_path_buf(),
        mode: main.manifest.astra.mode,
        tree: builder.tree,
        documents: builder.documents,
        aliases: builder.aliases,
        closed: kind == ProgramKind::Package,
        inputs,
        packages,
    }
}

fn resolve_target(builder: &Builder<'_>, target: &str) -> Option<NodeId> {
    let (alias, node) = builder
        .aliases
        .iter()
        .filter(|(alias, _)| target == alias || target.starts_with(&format!("{alias}/")))
        .max_by_key(|(alias, _)| alias.len())?;
    let mut at = *node;
    for step in target[alias.len()..]
        .split('/')
        .filter(|step| !step.is_empty())
    {
        at = builder.tree.child(at, step)?;
    }
    Some(at)
}

fn relative_name(dir: &Path, file: &Path) -> String {
    file.strip_prefix(dir)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn folder(root: &Path, files: &[PathBuf], registry: &Registry, docs: &mut dyn Docs) -> Program {
    let main = Package {
        manifest: manifest::Manifest {
            kind: Kind::Package,
            dir: root.to_path_buf(),
            name: String::new(),
            roles: Vec::new(),
            dependencies: Vec::new(),
            start: None,
            astra: Default::default(),
        },
        mounts: Vec::new(),
        editor: Some(package::EditorCode {
            dir: root.to_path_buf(),
            files: files.to_vec(),
        }),
    };
    let mut program = build(&main, registry, docs, false);
    program.kind = ProgramKind::Folder;
    program.name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    program.inputs.clear();
    program.packages.remove(0);
    program
}

impl Program {
    pub fn workspace(&self, env: Arc<GlobalEnv>, read: &dyn Fn(&Path) -> String) -> Workspace {
        let mut workspace = Workspace::new(env);
        workspace.set_tree(self.tree.clone());
        workspace.resolve_files(matches!(
            self.kind,
            ProgramKind::Plugin | ProgramKind::Folder
        ));
        for document in &self.documents {
            workspace.set_document(document.doc, document.name.as_str(), &read(&document.file));
        }
        for (alias, node) in &self.aliases {
            workspace.set_alias(alias, *node);
        }
        workspace.set_closed(self.closed);
        workspace
    }

    pub fn own(&self) -> impl Iterator<Item = &Document> {
        self.documents.iter().filter(|document| document.own)
    }

    pub fn document(&self, file: &Path) -> Option<&Document> {
        self.documents.iter().find(|document| document.file == file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discover::{Registry, discover};
    use crate::package::tests::{scratch, write};

    fn check(program: &Program) -> Vec<String> {
        let workspace = program
            .workspace(Arc::new(asterune_luau_lang::api::engine_env()), &|file| {
                asterune_platform::fs::read_to_string(file).unwrap_or_default()
            });
        let mut problems = Vec::new();
        for document in program.own() {
            for diagnostic in &workspace.analysis(document.doc).unwrap().diagnostics {
                if diagnostic.severity != asterune_luau_lang::Severity::Hint {
                    problems.push(format!("{}: {}", diagnostic.code, diagnostic.message));
                }
            }
        }
        problems
    }

    fn docs() -> impl FnMut(&Path) -> DocId {
        let mut seen: HashMap<PathBuf, DocId> = HashMap::new();
        move |file: &Path| {
            let next = DocId(seen.len() as u32 + 1);
            *seen.entry(file.to_path_buf()).or_insert(next)
        }
    }

    #[test]
    fn interface_requires_dependencies_by_name_and_alias() {
        let dir = scratch("program");
        write(
            &dir,
            &[
                (
                    "runtime/package.json",
                    r#"{ "name": "@asterune/runtime", "asterune": "*", "astra": { "implicit": true, "roots": { ".": "Shared/Asterune/Runtime" } } }"#,
                ),
                ("runtime/init.astra", "--!strict\nreturn { signal = 1 }\n"),
                (
                    "ui/package.json",
                    r#"{ "name": "@asterune/ui", "asterune": "*", "astra": { "roots": { ".": "EngineUI/CoreScripts/AsteruneUI" } } }"#,
                ),
                (
                    "ui/init.astra",
                    "--!strict\nreturn { Button = require(\"@self/Button\") }\n",
                ),
                ("ui/Button.astra", "--!strict\nreturn { label = \"ok\" }\n"),
                (
                    "studio/package.json",
                    r#"{ "name": "@asterune/studio", "asterune": "*", "dependencies": { "@asterune/ui": "*" },
                        "astra": { "alias": "@studio-internal", "aliases": { "@button": "@asterune/ui/Button" },
                                   "roots": { ".": "EngineUI/CoreScripts/Studio", "AstGui": "EngineUI/AstGui:ScreenGui" } } }"#,
                ),
                (
                    "studio/features/Theme.astra",
                    "--!strict\nlocal UI = require(\"@asterune/ui\")\nlocal Button = require(\"@button\")\nlocal Runtime = require(\"@asterune/runtime\")\nlocal n: number = Runtime.signal\nlocal s: string = UI.Button.label .. Button.label\nreturn { n = n, s = s }\n",
                ),
                (
                    "studio/AstGui/Main.client.astra",
                    "--!strict\nlocal Theme = require(\"@studio-internal/features/Theme\")\nlocal wrong: number = Theme.s\n",
                ),
            ],
        );
        let found = discover(&dir);
        let registry = Registry::new(found.packages.iter().cloned());
        let studio = registry.find("@asterune/studio").unwrap();
        let program = program(studio, &registry, &mut docs());
        assert_eq!(
            program.packages,
            ["@asterune/studio", "@asterune/runtime", "@asterune/ui"]
        );
        assert_eq!(
            program.tree.path(
                program
                    .tree
                    .node_of_document(
                        program
                            .document(&dir.join("studio/AstGui/Main.client.astra"))
                            .unwrap()
                            .doc
                    )
                    .unwrap()
            ),
            "game.EngineUI.AstGui.Main"
        );
        assert_eq!(
            check(&program),
            ["type-mismatch: Type 'string' could not be converted into 'number'"]
        );
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugin_has_api_and_requires_by_path() {
        let dir = scratch("plugin-program");
        write(
            &dir,
            &[
                (
                    "api/package.json",
                    r#"{ "name": "@asterune/studio-api", "asterune": "*", "dependencies": { "@asterune/math": "*" },
                        "astra": { "alias": "@studio", "roots": { ".": "Shared/StudioApi" } } }"#,
                ),
                (
                    "api/init.astra",
                    "--!strict\nreturn { ui = require(\"@self/ui\") }\n",
                ),
                (
                    "api/ui.astra",
                    "--!strict\nreturn { width = require(\"@asterune/math\").one }\n",
                ),
                (
                    "math/package.json",
                    r#"{ "name": "@asterune/math", "asterune": "*", "astra": { "roots": { ".": "Shared/Math" } } }"#,
                ),
                ("math/init.astra", "--!strict\nreturn { one = 1 }\n"),
                (
                    "plugin/package.json",
                    r#"{ "name": "@me/palette", "asterune": "*", "roles": ["editor"] }"#,
                ),
                (
                    "plugin/editor/init.astra",
                    "--!strict\nlocal Util = require(\"@self/Util\")\nlocal ui = require(\"@studio/ui\")\nlocal s: string = ui.width + Util.n\n",
                ),
                ("plugin/editor/Util.astra", "--!strict\nreturn { n = 2 }\n"),
            ],
        );
        let found = discover(&dir);
        let registry = Registry::new(found.packages.iter().cloned());
        let plugin = registry.find("@me/palette").unwrap();
        let program = program(plugin, &registry, &mut docs());
        assert_eq!(program.kind, ProgramKind::Plugin);
        assert_eq!(
            program.packages,
            ["@me/palette", "@asterune/math", "@asterune/studio-api"]
        );
        assert_eq!(
            check(&program),
            ["type-mismatch: Type 'number' could not be converted into 'string'"]
        );
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn loose_files_lack_plugin_api() {
        let dir = scratch("loose-program");
        write(
            &dir,
            &[
                (
                    "api/package.json",
                    r#"{ "name": "@asterune/studio-api", "asterune": "*", "astra": { "alias": "@studio", "roots": { ".": "Shared/StudioApi" } } }"#,
                ),
                ("api/init.astra", "--!strict\nreturn { name = \"api\" }\n"),
                (
                    "places/old.astra",
                    "--!strict\nlocal n: number = require(\"@studio\").name\n",
                ),
            ],
        );
        let found = discover(&dir);
        let registry = Registry::new(found.packages.iter().cloned());
        let file = dir.join("places/old.astra");
        let program = folder(&dir.join("places"), &[file], &registry, &mut docs());
        assert_eq!(program.kind, ProgramKind::Folder);
        assert!(program.packages.is_empty(), "{:?}", program.packages);
        assert_eq!(check(&program), Vec::<String>::new());
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }
}
