use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::analysis::Analysis;
use crate::check::{ModuleHost, RequireFailure, check};
use crate::env::GlobalEnv;
use crate::instances::InstanceTree;
use crate::parser::{Parsed, parse};
use crate::types::{DocId, NodeId};

#[derive(Clone, Debug)]
pub struct Document {
    pub name: String,
    pub source: Arc<str>,
    pub revision: u64,
    pub package: Option<String>,
}

const MAX_DEPTH: usize = 32;

#[derive(Clone)]
struct Cached {
    revision: u64,
    tree_revision: u64,
    tree_clock: u64,
    tree_reads: Arc<[u32]>,
    dependencies: Vec<(DocId, u64)>,
    analysis: Arc<Analysis>,
    fresh_at: std::cell::Cell<u64>,
}

pub struct Workspace {
    env: Arc<GlobalEnv>,
    tree: Arc<InstanceTree>,
    tree_revision: u64,
    documents: BTreeMap<DocId, Document>,
    packages: HashMap<String, DocId>,
    parsed: RefCell<HashMap<DocId, (u64, Arc<Parsed>)>>,
    cache: RefCell<HashMap<DocId, Cached>>,
    deferred: RefCell<Vec<(DocId, Arc<HashSet<DocId>>)>>,
    next_revision: u64,
    files: bool,
    aliases: HashMap<String, NodeId>,
    closed: bool,
}

impl Workspace {
    pub fn new(env: Arc<GlobalEnv>) -> Self {
        Self {
            env,
            tree: Arc::new(InstanceTree::new()),
            tree_revision: 0,
            documents: BTreeMap::new(),
            packages: HashMap::new(),
            parsed: RefCell::new(HashMap::new()),
            cache: RefCell::new(HashMap::new()),
            deferred: RefCell::new(Vec::new()),
            next_revision: 1,
            files: false,
            aliases: HashMap::new(),
            closed: false,
        }
    }

    pub fn set_alias(&mut self, alias: &str, node: NodeId) {
        self.aliases.insert(alias.to_owned(), node);
        self.cache.borrow_mut().clear();
        self.bump();
    }

    pub fn set_closed(&mut self, closed: bool) {
        if self.closed != closed {
            self.closed = closed;
            self.cache.borrow_mut().clear();
            self.bump();
        }
    }

    fn walk(&self, start: NodeId, path: &str, spec: &str) -> Result<NodeId, RequireFailure> {
        let mut cursor = start;
        for name in path
            .split('/')
            .filter(|name| !name.is_empty() && *name != ".")
        {
            if name == ".." {
                cursor = self
                    .tree
                    .get(cursor)
                    .and_then(|node| node.parent)
                    .ok_or_else(|| {
                        RequireFailure::Missing(format!(
                            "require(\"{spec}\") goes up past the top of the tree"
                        ))
                    })?;
                continue;
            }
            cursor = self.tree.child(cursor, name).ok_or_else(|| {
                let at = self.tree.get(cursor).map_or("?", |node| node.name.as_str());
                RequireFailure::Missing(format!("require(\"{spec}\"): {at} has no {name}"))
            })?;
        }
        Ok(cursor)
    }

    fn tree_path(
        &self,
        from: Option<NodeId>,
        spec: &str,
    ) -> Option<Result<NodeId, RequireFailure>> {
        let relative = if let Some(rest) = spec.strip_prefix("@self/") {
            Some((false, rest))
        } else if spec.starts_with("./") || spec.starts_with("../") {
            Some((true, spec))
        } else {
            None
        };
        if let Some((beside, path)) = relative {
            let from = from?;
            let start = if beside {
                match self.tree.get(from).and_then(|node| node.parent) {
                    Some(parent) => parent,
                    None => {
                        return Some(Err(RequireFailure::Missing(format!(
                            "require(\"{spec}\"): this module is in nothing"
                        ))));
                    }
                }
            } else {
                from
            };
            return Some(self.walk(start, path, spec));
        }
        let (root, rest) = self
            .aliases
            .iter()
            .filter_map(|(alias, node)| {
                let rest = spec.strip_prefix(alias.as_str())?;
                let rest = if rest.is_empty() {
                    rest
                } else {
                    rest.strip_prefix('/')?
                };
                Some((alias.len(), *node, rest))
            })
            .max_by_key(|(length, _, _)| *length)
            .map(|(_, node, rest)| (node, rest))?;
        Some(self.walk(root, rest, spec))
    }

    fn node_of_document(&self, doc: DocId) -> Option<NodeId> {
        self.tree.node_of_document(doc)
    }

    pub fn resolve_files(&mut self, enabled: bool) {
        if self.files != enabled {
            self.files = enabled;
            self.cache.borrow_mut().clear();
            self.bump();
        }
    }

    fn relative(&self, from: &str, spec: &str) -> Option<DocId> {
        let module = module_path(from);
        let mut base: Vec<&str> = module.split('/').filter(|part| !part.is_empty()).collect();
        let rest = if let Some(rest) = spec.strip_prefix("@self/") {
            rest
        } else if let Some(rest) = spec.strip_prefix("./") {
            base.pop();
            rest
        } else if spec.starts_with("../") {
            base.pop();
            spec
        } else {
            return None;
        };
        for part in rest.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    base.pop()?;
                }
                part => base.push(part),
            }
        }
        let path = base.join("/");
        let candidates = if path.is_empty() {
            vec!["init.astra".to_owned(), "init.lua".to_owned()]
        } else {
            vec![
                format!("{path}.astra"),
                format!("{path}.lua"),
                format!("{path}/init.astra"),
                format!("{path}/init.lua"),
            ]
        };
        candidates.iter().find_map(|candidate| {
            self.documents
                .iter()
                .find(|(_, document)| document.package.is_none() && &document.name == candidate)
                .map(|(doc, _)| *doc)
        })
    }

    fn home_path(&self, spec: &str) -> Option<NodeId> {
        let (class, path) = [
            ("@shared/", "Shared"),
            ("@server/", "Server"),
            ("@client/", "Client"),
        ]
        .into_iter()
        .find_map(|(alias, class)| Some((class, spec.strip_prefix(alias)?)))?;
        let root = self.tree.root()?;
        let mut cursor = *self.tree.children(root).iter().find(|child| {
            self.tree
                .get(**child)
                .is_some_and(|node| node.class == class)
        })?;
        for name in path.split('/').filter(|name| !name.is_empty()) {
            cursor = self.tree.child(cursor, name)?;
        }
        Some(cursor)
    }

    pub fn resolve_require(&self, from: DocId, spec: &str) -> Option<DocId> {
        if let Some(doc) = self.packages.get(spec) {
            return Some(*doc);
        }
        let node = match self.home_path(spec) {
            Some(node) => Some(node),
            None => match self.tree_path(self.node_of_document(from), spec) {
                Some(found) => Some(found.ok()?),
                None => None,
            },
        };
        if let Some(node) = node {
            return self.document_of_node(node);
        }
        if !self.files {
            return None;
        }
        let name = &self.documents.get(&from)?.name;
        self.relative(name, spec)
    }

    pub fn env(&self) -> &Arc<GlobalEnv> {
        &self.env
    }

    pub fn tree(&self) -> &Arc<InstanceTree> {
        &self.tree
    }

    pub fn revision(&self) -> u64 {
        self.next_revision
    }

    fn bump(&mut self) -> u64 {
        self.next_revision += 1;
        self.next_revision
    }

    pub fn set_document(&mut self, doc: DocId, name: impl Into<String>, source: &str) -> bool {
        let name = name.into();
        if let Some(existing) = self.documents.get(&doc)
            && &*existing.source == source
            && existing.name == name
        {
            return false;
        }
        let revision = self.bump();
        let package = self
            .documents
            .get(&doc)
            .and_then(|existing| existing.package.clone());
        self.documents.insert(
            doc,
            Document {
                name,
                source: Arc::from(source),
                revision,
                package,
            },
        );
        true
    }

    pub fn set_package(&mut self, doc: DocId, name: &str, source: &str) {
        self.set_document(doc, name, source);
        if let Some(document) = self.documents.get_mut(&doc) {
            document.package = Some(name.to_owned());
        }
        self.packages.insert(name.to_owned(), doc);
        self.bump();
    }

    pub fn mark_package(&mut self, doc: DocId, name: &str) {
        if let Some(document) = self.documents.get_mut(&doc) {
            document.package = Some(name.to_owned());
        }
        self.packages.insert(name.to_owned(), doc);
        self.cache.borrow_mut().clear();
        self.bump();
    }

    pub fn remove_package(&mut self, name: &str) {
        if let Some(doc) = self.packages.remove(name) {
            self.remove_document(doc);
            self.cache.borrow_mut().clear();
        }
    }

    pub fn remove_document(&mut self, doc: DocId) {
        self.bump();
        self.documents.remove(&doc);
        self.cache.borrow_mut().remove(&doc);
        self.parsed.borrow_mut().remove(&doc);
    }

    pub fn edit_tree(&mut self, edit: impl FnOnce(&mut InstanceTree)) {
        edit(Arc::make_mut(&mut self.tree));
        self.bump();
    }

    pub fn set_tree(&mut self, tree: InstanceTree) {
        self.tree = Arc::new(tree);
        self.tree_revision = self.bump();
    }

    pub fn package_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.packages.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    pub fn document(&self, doc: DocId) -> Option<&Document> {
        self.documents.get(&doc)
    }

    pub fn documents(&self) -> impl Iterator<Item = (DocId, &Document)> {
        self.documents.iter().map(|(id, doc)| (*id, doc))
    }

    pub fn parsed(&self, doc: DocId) -> Option<Arc<Parsed>> {
        let document = self.documents.get(&doc)?;
        if let Some((revision, parsed)) = self.parsed.borrow().get(&doc)
            && *revision == document.revision
        {
            return Some(parsed.clone());
        }
        let parsed = Arc::new(parse(&document.source));
        self.parsed
            .borrow_mut()
            .insert(doc, (document.revision, parsed.clone()));
        Some(parsed)
    }

    pub fn analysis(&self, doc: DocId) -> Option<Arc<Analysis>> {
        let none = Arc::new(HashSet::new());
        let first = self.analysis_inner(doc, &mut Vec::new(), &none);
        if self.deferred.borrow().is_empty() {
            return first.ok();
        }
        let mut rounds: Vec<Vec<DocId>> = Vec::new();
        loop {
            let mut round = std::mem::take(&mut *self.deferred.borrow_mut());
            round.sort_unstable_by_key(|(doc, _)| *doc);
            round.dedup_by_key(|(doc, _)| *doc);
            if round.is_empty() || rounds.len() > self.documents.len() {
                break;
            }
            for (deeper, above) in &round {
                let _ = self.analysis_inner(*deeper, &mut Vec::new(), above);
            }
            rounds.push(round.into_iter().map(|(doc, _)| doc).collect());
        }
        for round in rounds.iter().rev() {
            for &deeper in round {
                let _ = self.analysis_inner(deeper, &mut Vec::new(), &none);
            }
        }
        self.deferred.borrow_mut().clear();
        self.analysis_inner(doc, &mut Vec::new(), &none).ok()
    }

    pub fn analysis_is_fresh(&self, doc: DocId) -> bool {
        let fresh = self.is_fresh(doc);
        if fresh && let Some(cached) = self.cache.borrow().get(&doc) {
            cached.fresh_at.set(self.next_revision);
        }
        fresh
    }

    pub fn requires_fresh(&self, doc: DocId) -> bool {
        let required: Vec<DocId> = match self.cache.borrow().get(&doc) {
            Some(cached) => cached
                .dependencies
                .iter()
                .map(|(required, _)| *required)
                .collect(),
            None => return false,
        };
        required
            .into_iter()
            .all(|required| self.analysis_is_fresh(required))
    }

    pub fn last_analysis(&self, doc: DocId) -> Option<Arc<Analysis>> {
        let document = self.documents.get(&doc)?;
        self.cache
            .borrow()
            .get(&doc)
            .filter(|cached| cached.revision == document.revision)
            .map(|cached| cached.analysis.clone())
    }

    /// Whether the cached analysis of `doc` and of everything it requires
    /// still holds. Each document is looked at once: a module required along
    /// several paths, or through a cycle, is not walked again (walking every
    /// path took exponential time). A module met again on the way is taken
    /// as fresh, so `assumed` is set and what depends on that is not noted
    /// as fresh; anything else found fresh is, until the workspace changes.
    /// Walked with a stack of its own: a chain of thousands of requires
    /// would overflow the thread's.
    fn is_fresh(&self, doc: DocId) -> bool {
        struct Walk {
            doc: DocId,
            dependencies: Vec<(DocId, u64)>,
            next: usize,
            assumed: bool,
        }
        let mut visited = HashSet::new();
        let mut walks: Vec<Walk> = match self.freshness_of(doc, &mut visited) {
            Freshness::Fresh | Freshness::Assumed => return true,
            Freshness::Stale => return false,
            Freshness::Walk(dependencies) => vec![Walk {
                doc,
                dependencies,
                next: 0,
                assumed: false,
            }],
        };
        while let Some(walk) = walks.last_mut() {
            let Some(&(dependency, revision)) = walk.dependencies.get(walk.next) else {
                let done = walks.pop().expect("just looked at");
                if !done.assumed
                    && let Some(cached) = self.cache.borrow().get(&done.doc)
                {
                    cached.fresh_at.set(self.next_revision);
                }
                if let Some(up) = walks.last_mut() {
                    up.assumed |= done.assumed;
                    up.next += 1;
                }
                continue;
            };
            if self
                .documents
                .get(&dependency)
                .is_none_or(|document| document.revision != revision)
            {
                return false;
            }
            match self.freshness_of(dependency, &mut visited) {
                Freshness::Fresh => walk.next += 1,
                Freshness::Assumed => {
                    walk.assumed = true;
                    walk.next += 1;
                }
                Freshness::Stale => return false,
                Freshness::Walk(dependencies) => walks.push(Walk {
                    doc: dependency,
                    dependencies,
                    next: 0,
                    assumed: false,
                }),
            }
        }
        true
    }

    fn freshness_of(&self, doc: DocId, visited: &mut HashSet<DocId>) -> Freshness {
        let cache = self.cache.borrow();
        let Some(cached) = cache.get(&doc) else {
            return Freshness::Stale;
        };
        if cached.fresh_at.get() == self.next_revision {
            return Freshness::Fresh;
        }
        if !visited.insert(doc) {
            return Freshness::Assumed;
        }
        let Some(document) = self.documents.get(&doc) else {
            return Freshness::Stale;
        };
        if cached.revision != document.revision
            || cached.tree_revision != self.tree_revision
            || self
                .tree
                .changed_since(&cached.tree_reads, cached.tree_clock)
        {
            return Freshness::Stale;
        }
        Freshness::Walk(cached.dependencies.clone())
    }

    fn analysis_inner(
        &self,
        doc: DocId,
        stack: &mut Vec<DocId>,
        above: &Arc<HashSet<DocId>>,
    ) -> Result<Arc<Analysis>, RequireFailure> {
        let missing = || RequireFailure::Missing("the module has no document".into());
        if self.analysis_is_fresh(doc) {
            return self
                .cache
                .borrow()
                .get(&doc)
                .map(|cached| cached.analysis.clone())
                .ok_or_else(missing);
        }
        if stack.contains(&doc) || above.contains(&doc) {
            return Err(RequireFailure::Cycle);
        }
        if stack.len() > MAX_DEPTH {
            let mut chain = HashSet::clone(above);
            chain.extend(stack.iter().copied());
            self.deferred.borrow_mut().push((doc, Arc::new(chain)));
            return Err(RequireFailure::TooDeep);
        }
        let document = self.documents.get(&doc).ok_or_else(missing)?.clone();
        let parsed = self.parsed(doc).ok_or_else(missing)?;
        stack.push(doc);
        let host = Host {
            workspace: self,
            above: Arc::clone(above),
            stack: RefCell::new(std::mem::take(stack)),
            dependencies: RefCell::new(Vec::new()),
        };
        let tree_clock = self.tree.clock();
        let (analysis, tree_reads) = crate::instances::recording_reads(|| {
            Arc::new(check(
                &self.env,
                &self.tree,
                &host,
                doc,
                document.source.clone(),
                parsed,
            ))
        });
        *stack = host.stack.into_inner();
        stack.pop();
        let dependencies = host.dependencies.into_inner();
        self.cache.borrow_mut().insert(
            doc,
            Cached {
                revision: document.revision,
                tree_revision: self.tree_revision,
                tree_clock,
                tree_reads: tree_reads.into(),
                dependencies,
                analysis: analysis.clone(),
                fresh_at: std::cell::Cell::new(0),
            },
        );
        Ok(analysis)
    }

    pub fn all_analyses(&self) -> Vec<Arc<Analysis>> {
        let ids: Vec<DocId> = self.documents.keys().copied().collect();
        ids.into_iter()
            .filter_map(|doc| self.analysis(doc))
            .collect()
    }

    pub fn document_of_node(&self, node: NodeId) -> Option<DocId> {
        self.tree.get(node)?.document
    }
}

enum Freshness {
    Fresh,
    Stale,
    Assumed,
    Walk(Vec<(DocId, u64)>),
}

struct Host<'a> {
    workspace: &'a Workspace,
    above: Arc<HashSet<DocId>>,
    stack: RefCell<Vec<DocId>>,
    dependencies: RefCell<Vec<(DocId, u64)>>,
}

impl Host<'_> {
    fn load(&self, doc: DocId) -> Result<Arc<Analysis>, RequireFailure> {
        let revision = self
            .workspace
            .documents
            .get(&doc)
            .ok_or_else(|| RequireFailure::Missing("the module has no document".into()))?
            .revision;
        let mut stack = self.stack.borrow_mut().clone();
        let analysis = self.workspace.analysis_inner(doc, &mut stack, &self.above);
        let revision = if matches!(analysis, Err(RequireFailure::TooDeep)) {
            u64::MAX
        } else {
            revision
        };
        self.dependencies.borrow_mut().push((doc, revision));
        analysis
    }

    fn from(&self) -> Option<DocId> {
        self.stack.borrow().last().copied()
    }
}

impl ModuleHost for Host<'_> {
    fn module(&self, node: NodeId) -> Result<Arc<Analysis>, RequireFailure> {
        let Some(found) = self.workspace.tree.get(node) else {
            return Err(RequireFailure::Unknown);
        };
        if found.class != "ModuleScript" {
            return Err(if self.workspace.closed {
                RequireFailure::Missing(format!(
                    "{} is a {}, not a ModuleScript",
                    found.name, found.class
                ))
            } else {
                RequireFailure::Unknown
            });
        }
        match self.workspace.document_of_node(node) {
            Some(doc) => self.load(doc),
            None => Err(RequireFailure::Unknown),
        }
    }

    fn package(&self, name: &str) -> Result<Arc<Analysis>, RequireFailure> {
        if let Some(doc) = self.workspace.packages.get(name) {
            return self.load(*doc);
        }
        if let Some(node) = self.workspace.home_path(name) {
            return self.module(node);
        }
        let from_node = self
            .from()
            .and_then(|doc| self.workspace.node_of_document(doc));
        if let Some(found) = self.workspace.tree_path(from_node, name) {
            return self.module(found?);
        }
        if let Some(native) = name.strip_prefix("@native/") {
            return Err(if self.workspace.closed {
                RequireFailure::Missing(format!(
                    "no native module '{native}' is built yet: Play or `asterune native build` builds native/{native}/"
                ))
            } else {
                RequireFailure::Unknown
            });
        }
        let unknown = || {
            if self.workspace.closed {
                RequireFailure::Missing(format!(
                    "require(\"{name}\") names no module: start a path with ./ or ../, or with an alias"
                ))
            } else {
                RequireFailure::Unknown
            }
        };
        if !self.workspace.files {
            return Err(unknown());
        }
        let Some(from) = self.from() else {
            return Err(unknown());
        };
        let from = self
            .workspace
            .documents
            .get(&from)
            .ok_or_else(unknown)?
            .name
            .clone();
        let doc = self.workspace.relative(&from, name).ok_or_else(unknown)?;
        self.load(doc)
    }

    fn closed(&self) -> bool {
        self.workspace.closed
    }
}

fn module_path(file: &str) -> String {
    let path = file
        .strip_suffix(".astra")
        .or_else(|| file.strip_suffix(".lua"))
        .unwrap_or(file);
    if path == "init" {
        return String::new();
    }
    path.strip_suffix("/init").unwrap_or(path).to_owned()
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

    #[test]
    fn resolve_require_finds_packages_tree_paths_and_files() {
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        let shared = tree.add(2, "Shared", "Shared", Some(game));
        let util = tree.add(3, "Util", "ModuleScript", Some(shared));
        let main = tree.add(4, "Main", "ModuleScript", Some(shared));
        tree.set_document(util, DocId(10));
        tree.set_document(main, DocId(11));
        workspace.set_tree(tree);
        workspace.set_document(DocId(10), "Util", "return 1");
        workspace.set_document(DocId(11), "Main", "return 2");
        workspace.set_package(DocId(12), "@pkg/kit", "return 3");
        workspace.set_alias("@shared-root", shared);
        assert_eq!(
            workspace.resolve_require(DocId(11), "@pkg/kit"),
            Some(DocId(12))
        );
        assert_eq!(
            workspace.resolve_require(DocId(11), "@shared/Util"),
            Some(DocId(10))
        );
        assert_eq!(
            workspace.resolve_require(DocId(11), "./Util"),
            Some(DocId(10))
        );
        assert_eq!(
            workspace.resolve_require(DocId(11), "@shared-root/Util"),
            Some(DocId(10))
        );
        assert_eq!(workspace.resolve_require(DocId(11), "./Nope"), None);

        let mut files = Workspace::new(env());
        files.resolve_files(true);
        files.set_document(DocId(20), "src/init.astra", "return 1");
        files.set_document(DocId(21), "src/Util.astra", "return 2");
        assert_eq!(
            files.resolve_require(DocId(20), "@self/Util"),
            Some(DocId(21))
        );
        assert_eq!(files.resolve_require(DocId(21), "./init"), Some(DocId(20)));
        assert_eq!(files.resolve_require(DocId(21), "./Nope"), None);
    }

    #[test]
    fn requires_resolve_through_tree_and_invalidate() {
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        let folder = tree.add(2, "Shared", "Folder", Some(game));
        let module = tree.add(3, "Util", "ModuleScript", Some(folder));
        let main = tree.add(4, "Main", "ModuleScript", Some(folder));
        tree.set_document(module, DocId(10));
        tree.set_document(main, DocId(11));
        workspace.set_tree(tree);
        workspace.set_document(DocId(10), "Util", "local M = {}\nfunction M.double(x: number): number return x * 2 end\nexport type Shape = { sides: number }\nreturn M");
        workspace.set_document(
            DocId(11),
            "Main",
            "local Util = require(script.Parent.Util)\nlocal n = Util.double(2)\nlocal s: Util.Shape = { sides = 3 }\nreturn n, s",
        );
        let analysis = workspace.analysis(DocId(11)).expect("checked");
        let show = |analysis: &Analysis, name: &str| {
            let decl = analysis
                .decls
                .iter()
                .find(|decl| decl.name == name)
                .unwrap();
            crate::display::display(&analysis.store, workspace.env(), workspace.tree(), decl.ty)
        };
        assert_eq!(show(&analysis, "n"), "number");
        assert_eq!(show(&analysis, "s"), "Shape");
        assert!(
            analysis
                .diagnostics
                .iter()
                .all(|d| d.severity == crate::analysis::Severity::Hint),
            "{:?}",
            analysis.diagnostics
        );
        let again = workspace.analysis(DocId(11)).unwrap();
        assert!(
            Arc::ptr_eq(&analysis, &again),
            "cached while nothing changed"
        );

        workspace.set_document(
            DocId(10),
            "Util",
            "local M = {}\nfunction M.double(x: number): string return tostring(x) end\nreturn M",
        );
        let changed = workspace.analysis(DocId(11)).unwrap();
        assert!(
            !Arc::ptr_eq(&analysis, &changed),
            "a changed module re-checks its users"
        );
    }

    #[test]
    fn home_aliases_require_by_path() {
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        let shared = tree.add(2, "Shared", "Shared", Some(game));
        let combat = tree.add(3, "Combat", "Folder", Some(shared));
        let weapons = tree.add(4, "Weapons", "ModuleScript", Some(combat));
        let server = tree.add(5, "Server", "Server", Some(game));
        let main = tree.add(6, "Main", "ModuleScript", Some(server));
        tree.set_document(weapons, DocId(10));
        tree.set_document(main, DocId(11));
        workspace.set_tree(tree);
        workspace.set_document(DocId(10), "Weapons", "return { damage = 10 }");
        workspace.set_document(
            DocId(11),
            "Main",
            "local Weapons = require(\"@shared/Combat/Weapons\")\nlocal d = Weapons.damage\nreturn d",
        );
        let analysis = workspace.analysis(DocId(11)).expect("checked");
        let decl = analysis.decls.iter().find(|decl| decl.name == "d").unwrap();
        assert_eq!(
            crate::display::display(&analysis.store, workspace.env(), workspace.tree(), decl.ty),
            "number"
        );
    }

    #[test]
    fn string_require_resolves_relative_to_caller() {
        let mut workspace = Workspace::new(env());
        workspace.resolve_files(true);
        workspace.set_document(
            DocId(1),
            "src/Util.astra",
            "local M = {}\nfunction M.double(x: number): number return x * 2 end\nreturn M",
        );
        workspace.set_document(
            DocId(2),
            "src/init.astra",
            "local Util = require(\"@self/Util\")\nlocal a = Util.double(2)\nreturn a",
        );
        workspace.set_document(
            DocId(3),
            "src/Tools/Brush.astra",
            "local Util = require(\"../Util\")\nlocal b = Util.double(3)\nreturn b",
        );
        workspace.set_document(DocId(4), "tests/brush.spec.astra", "local Util = require(\"../src/Util\")\nlocal Same = require(\"./helpers\")\nlocal c = Util.double(4)\nlocal d: string = Same.name\nreturn c, d");
        workspace.set_document(
            DocId(5),
            "tests/helpers.astra",
            "return { name = \"helper\" }",
        );
        let show = |workspace: &Workspace, doc: DocId, name: &str| {
            let analysis = workspace.analysis(doc).expect("checked");
            let decl = analysis
                .decls
                .iter()
                .find(|decl| decl.name == name)
                .unwrap();
            crate::display::display(&analysis.store, workspace.env(), workspace.tree(), decl.ty)
        };
        assert_eq!(show(&workspace, DocId(2), "a"), "number");
        assert_eq!(show(&workspace, DocId(3), "b"), "number");
        assert_eq!(show(&workspace, DocId(4), "c"), "number");
        assert_eq!(show(&workspace, DocId(4), "d"), "string");

        workspace.resolve_files(false);
        assert_ne!(
            show(&workspace, DocId(2), "a"),
            "number",
            "off, a path names nothing"
        );
    }

    #[test]
    fn deep_require_chain_resolves_and_stays_fresh() {
        const LENGTH: u32 = 80;
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        for index in 0..LENGTH {
            let module = tree.add(
                10 + u64::from(index),
                format!("M{index}"),
                "ModuleScript",
                Some(game),
            );
            tree.set_document(module, DocId(index));
        }
        let main = tree.add(9, "Main", "ModuleScript", Some(game));
        tree.set_document(main, DocId(LENGTH));
        workspace.set_tree(tree);
        for index in 0..LENGTH {
            let source = if index + 1 == LENGTH {
                "return { value = 1 }".to_owned()
            } else {
                format!("return require(script.Parent.M{})", index + 1)
            };
            workspace.set_document(DocId(index), format!("M{index}"), &source);
        }
        workspace.set_document(
            DocId(LENGTH),
            "Main",
            "--!strict\nlocal s: string = require(script.Parent.M0).value\nreturn s",
        );

        let analysis = workspace.analysis(DocId(LENGTH)).expect("checked");
        let codes: Vec<&str> = analysis.diagnostics.iter().map(|d| d.code).collect();
        assert!(!codes.contains(&"unresolved-require"), "{codes:?}");
        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.severity == crate::analysis::Severity::Error),
            "the number at the chain's end reaches Main: {codes:?}"
        );
        for index in 0..=LENGTH {
            assert!(
                workspace.analysis_is_fresh(DocId(index)),
                "M{index} is fresh"
            );
            let codes: Vec<&str> = workspace
                .analysis(DocId(index))
                .unwrap()
                .diagnostics
                .iter()
                .map(|d| d.code)
                .collect();
            assert!(
                !codes.contains(&"unresolved-require"),
                "M{index}: {codes:?}"
            );
        }
    }

    #[test]
    fn tree_edit_invalidates_only_dependent_checks() {
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        let shared = tree.add(2, "Shared", "Folder", Some(game));
        let util = tree.add(3, "Util", "ModuleScript", Some(shared));
        tree.set_document(util, DocId(0));
        let main = tree.add(4, "Main", "ModuleScript", Some(shared));
        tree.set_document(main, DocId(1));
        let world = tree.add(5, "World", "Folder", Some(game));
        let part = tree.add(6, "Part", "Object", Some(world));
        let other = tree.add(7, "Other", "Folder", Some(game));
        let lone = tree.add(8, "Lone", "ModuleScript", Some(other));
        tree.set_document(lone, DocId(2));
        workspace.set_tree(tree);
        workspace.set_document(DocId(0), "Util", "return { value = 1 }");
        workspace.set_document(
            DocId(1),
            "Main",
            "--!strict\nlocal s: string = require(script.Parent.Util).value\nreturn s",
        );
        workspace.set_document(DocId(2), "Lone", "return 2");
        let mismatch = |workspace: &Workspace| {
            workspace
                .analysis(DocId(1))
                .unwrap()
                .diagnostics
                .iter()
                .any(|d| d.code == "type-mismatch")
        };
        assert!(mismatch(&workspace), "Util's number is no string");
        assert!(workspace.analysis(DocId(2)).is_some());

        workspace.edit_tree(|tree| tree.set_name(part, "Renamed"));
        for doc in 0..3 {
            assert!(
                workspace.analysis_is_fresh(DocId(doc)),
                "a part no script reads"
            );
        }

        workspace.edit_tree(|tree| tree.set_name(util, "Tools"));
        assert!(
            !workspace.analysis_is_fresh(DocId(1)),
            "Main looked Util up by name"
        );
        assert!(workspace.analysis_is_fresh(DocId(2)), "Lone never looked");
        assert!(
            !mismatch(&workspace),
            "nothing is known of a module not found"
        );

        workspace.edit_tree(|tree| tree.set_name(util, "Util"));
        assert!(mismatch(&workspace), "found again");
        let extra = workspace.tree().len() as u32;
        workspace.edit_tree(|tree| {
            let added = tree.add_loose(9, "Extra", "Folder");
            tree.set_parent(added, Some(shared));
            let mut children = tree.children(shared).to_vec();
            children.push(crate::NodeId(extra));
            tree.set_children(shared, children);
        });
        assert!(
            !workspace.analysis_is_fresh(DocId(1)),
            "a sibling came beside what Main looked in"
        );
        assert!(workspace.analysis_is_fresh(DocId(2)));
    }

    #[test]
    fn require_cycles_do_not_hang() {
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        let a = tree.add(2, "A", "ModuleScript", Some(game));
        let b = tree.add(3, "B", "ModuleScript", Some(game));
        tree.set_document(a, DocId(1));
        tree.set_document(b, DocId(2));
        workspace.set_tree(tree);
        workspace.set_document(DocId(1), "A", "return require(script.Parent.B)");
        workspace.set_document(DocId(2), "B", "return require(script.Parent.A)");
        assert!(workspace.analysis(DocId(1)).is_some());
    }

    fn chain(length: u32, last: Option<u32>) -> Workspace {
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        for index in 0..length {
            let module = tree.add(
                10 + u64::from(index),
                format!("M{index}"),
                "ModuleScript",
                Some(game),
            );
            tree.set_document(module, DocId(index));
        }
        workspace.set_tree(tree);
        for index in 0..length {
            let next = if index + 1 == length {
                last
            } else {
                Some(index + 1)
            };
            let source = match next {
                Some(next) => format!("return require(script.Parent.M{next})"),
                None => "return { value = 1 }".to_owned(),
            };
            workspace.set_document(DocId(index), format!("M{index}"), &source);
        }
        workspace
    }

    #[test]
    fn long_require_cycle_is_reported_and_stays_fresh() {
        const LENGTH: u32 = 40;
        let workspace = chain(LENGTH, Some(0));
        let analysis = workspace.analysis(DocId(0)).expect("checked");
        let found: Vec<&str> = analysis
            .diagnostics
            .iter()
            .map(|d| d.message.as_ref())
            .collect();
        assert!(
            (0..LENGTH).any(|index| {
                workspace
                    .analysis(DocId(index))
                    .unwrap()
                    .diagnostics
                    .iter()
                    .any(|d| d.message.contains("requires itself"))
            }),
            "some module closes the cycle: {found:?}"
        );
        for index in 0..LENGTH {
            assert!(
                workspace.analysis_is_fresh(DocId(index)),
                "M{index} is fresh"
            );
        }
    }

    #[test]
    fn deep_chain_freshness_uses_bounded_stack() {
        const LENGTH: u32 = 6000;
        let mut workspace = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(|| {
                let workspace = chain(LENGTH, None);
                assert!(workspace.analysis(DocId(0)).is_some());
                workspace
            })
            .unwrap()
            .join()
            .unwrap();
        workspace.set_document(DocId(LENGTH), "Lone", "return 2");
        let fresh = std::thread::Builder::new()
            .stack_size(128 << 10)
            .spawn(move || workspace.analysis_is_fresh(DocId(0)))
            .unwrap()
            .join()
            .expect("walked without overflowing");
        assert!(fresh);
    }

    #[test]
    fn new_module_invalidates_missing_require() {
        let mut workspace = Workspace::new(env());
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        let shared = tree.add(2, "Shared", "Folder", Some(game));
        let main = tree.add(3, "Main", "ModuleScript", Some(shared));
        tree.set_document(main, DocId(0));
        workspace.set_tree(tree);
        workspace.set_document(DocId(0), "Main", "return require(script.Parent.Util)");
        workspace.set_document(DocId(1), "Util", "return { value = 1 }");
        let unknown = |workspace: &Workspace| {
            workspace
                .analysis(DocId(0))
                .unwrap()
                .diagnostics
                .iter()
                .any(|d| d.code == "unknown-member")
        };
        assert!(unknown(&workspace), "no Util yet");
        workspace.edit_tree(|tree| {
            let util = tree.add(4, "Util", "ModuleScript", Some(shared));
            tree.set_document(util, DocId(1));
        });
        assert!(!workspace.analysis_is_fresh(DocId(0)));
        assert!(!unknown(&workspace), "Util is found");
    }
}
