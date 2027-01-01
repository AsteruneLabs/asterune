use std::sync::Arc;

use crate::env::GlobalEnv;
use crate::instances::InstanceTree;
use crate::types::{DocId, NodeId};
use crate::workspace::Workspace;

pub struct ProgramBuilder {
    tree: InstanceTree,
    root: NodeId,
    next: u64,
    documents: Vec<(DocId, String, String)>,
    packages: Vec<(String, DocId)>,
    aliases: Vec<(String, NodeId)>,
}

impl Default for ProgramBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ProgramBuilder {
    pub fn new() -> Self {
        let mut tree = InstanceTree::new();
        let root = tree.add(1, "Game", "DataModel", None);
        Self {
            tree,
            root,
            next: 2,
            documents: Vec::new(),
            packages: Vec::new(),
            aliases: Vec::new(),
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn folder(&mut self, parent: NodeId, name: &str, class: &str) -> NodeId {
        if let Some(found) = self.tree.child(parent, name) {
            return found;
        }
        self.next += 1;
        self.tree.add(self.next, name, class, Some(parent))
    }

    pub fn script(
        &mut self,
        parent: NodeId,
        name: &str,
        class: &str,
        display: &str,
        source: &str,
    ) -> DocId {
        self.next += 1;
        let node = self.tree.add(self.next, name, class, Some(parent));
        let doc = DocId(u32::try_from(self.next).expect("fewer than 4 billion scripts"));
        self.tree.set_document(node, doc);
        self.documents
            .push((doc, display.to_owned(), source.to_owned()));
        doc
    }

    pub fn program<'a>(
        &mut self,
        parent: NodeId,
        name: &str,
        alias: &str,
        display_base: &str,
        modules: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Vec<DocId> {
        let top = self.folder(parent, name, "Folder");
        self.aliases.push((alias.to_owned(), top));
        modules
            .into_iter()
            .map(|(path, source)| {
                let (directory, leaf) = match path.rsplit_once('/') {
                    Some((directory, leaf)) => (Some(directory), leaf),
                    None => (None, path),
                };
                let mut at = top;
                for part in directory
                    .into_iter()
                    .flat_map(|directory| directory.split('/'))
                {
                    at = self.folder(at, part, "Folder");
                }
                self.script(
                    at,
                    leaf,
                    "ModuleScript",
                    &format!("{display_base}{path}.astra"),
                    source,
                )
            })
            .collect()
    }

    pub fn node_of(&self, doc: DocId) -> NodeId {
        self.tree
            .node_of_document(doc)
            .expect("a script this builder made")
    }

    pub fn child(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.tree.child(parent, name)
    }

    pub fn package(&mut self, name: &str, doc: DocId) {
        self.packages.push((name.to_owned(), doc));
    }

    pub fn alias(&mut self, alias: &str, node: NodeId) {
        self.aliases.push((alias.to_owned(), node));
    }

    pub fn build(self, env: Arc<GlobalEnv>) -> Workspace {
        let mut workspace = Workspace::new(env);
        workspace.set_tree(self.tree);
        for (doc, name, source) in &self.documents {
            workspace.set_document(*doc, name.as_str(), source);
        }
        for (name, doc) in &self.packages {
            workspace.mark_package(*doc, name);
        }
        for (alias, node) in &self.aliases {
            workspace.set_alias(alias, *node);
        }
        workspace.set_closed(true);
        workspace
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Arc<GlobalEnv> {
        Arc::new(crate::check::build_env(&[(
            "test.d.astra",
            "--- @magic require\ndeclare function require(module: any): any\ndeclare class Instance\n    Name: string\n    Parent: Instance?\nend\ndeclare class ModuleScript extends Instance end\ndeclare class Folder extends Instance end\ndeclare class DataModel extends Instance end\ndeclare script: Instance\ndeclare game: DataModel\n",
        )]))
    }

    fn diagnostics(workspace: &Workspace, doc: DocId) -> Vec<String> {
        workspace
            .analysis(doc)
            .expect("checked")
            .diagnostics
            .iter()
            .filter(|d| d.severity != crate::analysis::Severity::Hint)
            .map(|d| format!("{}: {}", d.code, d.message))
            .collect()
    }

    #[test]
    fn program_links_by_relative_path_and_alias() {
        let mut builder = ProgramBuilder::new();
        let root = builder.root();
        let docs = builder.program(
            root,
            "App",
            "@app",
            "app/",
            [
                ("ui/Tokens", "return { gap = 8 }"),
                ("ui/View", "local Tokens = require(\"./Tokens\")\nlocal gap: number = Tokens.gap\nreturn { gap = gap }"),
                ("main/Main", "local View = require(\"@app/ui/View\")\nlocal Again = require(\"../ui/View\")\nlocal g: number = View.gap + Again.gap\nreturn g"),
                ("main/Broken", "local Nope = require(\"./Nope\")\nlocal Name = \"Tokens\"\nlocal Built = require(\"../ui/\" .. Name)\nlocal Chosen = require(script :: any)\nreturn 1"),
                ("cycle/A", "return require(\"./B\")"),
                ("cycle/B", "return require(\"./A\")"),
            ],
        );
        let workspace = builder.build(env());
        assert_eq!(diagnostics(&workspace, docs[1]), Vec::<String>::new());
        assert_eq!(diagnostics(&workspace, docs[2]), Vec::<String>::new());
        let broken = diagnostics(&workspace, docs[3]);
        assert!(
            broken
                .iter()
                .any(|d| d.contains("unresolved-require") && d.contains("main has no Nope")),
            "{broken:?}"
        );
        assert_eq!(
            broken
                .iter()
                .filter(|d| d.starts_with("dynamic-require"))
                .count(),
            1,
            "a built path is refused and an explicit `:: any` is not: {broken:?}"
        );
        let cycle = [
            diagnostics(&workspace, docs[4]),
            diagnostics(&workspace, docs[5]),
        ]
        .concat();
        assert!(
            cycle.iter().any(|d| d.contains("requires itself")),
            "{cycle:?}"
        );
    }
}
