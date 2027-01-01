use std::collections::HashMap;
use std::sync::Arc;

use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::{Payload, scripting};
use asterune_luau_lang::features::{
    Target, completion, folding, highlight, hover, navigation, signature, symbols,
};
use asterune_luau_lang::text::{LineIndex, Position};
use asterune_luau_lang::{DocId, GlobalEnv, InstanceTree, Severity, Workspace, api};
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;

pub(crate) fn engine_env() -> Arc<GlobalEnv> {
    api::shared_engine_env()
}

const PACKAGE_BASE: u64 = u64::MAX - 1024;
const NATIVE_BASE: u64 = PACKAGE_BASE + 512;

pub(super) type ProblemScenes = (HashMap<u64, (String, String)>, HashMap<u64, &'static str>);
pub(super) type ProblemScenesKey = (u64, (u64, u64, usize));

pub(crate) struct Language {
    workspace: std::cell::LazyCell<Workspace, fn() -> Workspace>,
    documents: HashMap<u64, DocId>,
    instances: HashMap<DocId, u64>,
    next: u32,
    live: HashMap<u64, String>,
    built: Option<(u64, usize, String)>,
    shape: Option<u64>,
    seen: Option<InstanceArena>,
    problems: Option<((u64, ProblemScenesKey), std::rc::Rc<ScriptProblems>, u64)>,
    pending_sent: Option<asterune_platform::time::Instant>,
    pending_digest: Option<(String, ProblemScenesKey)>,
    natives: Vec<String>,
    natives_read: Option<(
        std::path::PathBuf,
        Option<asterune_platform::time::SystemTime>,
    )>,
}

const PENDING_LIST_EVERY: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_millis(500);

type ScriptProblems = (Vec<Value>, usize, usize, usize, usize, usize, bool);

fn hash_json(value: &impl serde::Serialize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(value)
        .unwrap_or_default()
        .hash(&mut hasher);
    hasher.finish()
}

impl Default for Language {
    fn default() -> Self {
        Self {
            workspace: std::cell::LazyCell::new(|| Workspace::new(engine_env())),
            documents: HashMap::new(),
            instances: HashMap::new(),
            next: 1,
            live: HashMap::new(),
            built: None,
            shape: None,
            seen: None,
            problems: None,
            pending_sent: None,
            pending_digest: None,
            natives: Vec::new(),
            natives_read: None,
        }
    }
}

fn is_script(component: &InstanceComponent) -> Option<&str> {
    match component {
        InstanceComponent::Script(script) => Some(script.source.as_str()),
        _ => None,
    }
}

impl Language {
    fn doc_for(&mut self, id: u64) -> DocId {
        if let Some(doc) = self.documents.get(&id) {
            return *doc;
        }
        let doc = DocId(self.next);
        self.next += 1;
        self.documents.insert(id, doc);
        self.instances.insert(doc, id);
        doc
    }

    fn refresh_natives(&mut self, root: &std::path::Path) {
        use asterune_build::native::astra_modules;
        let list = root
            .join(astra_modules::OUTPUT_DIR)
            .join(astra_modules::LIST_FILE);
        let stamp = Some((
            root.to_path_buf(),
            asterune_platform::fs::metadata(&list)
                .and_then(|meta| meta.modified())
                .ok(),
        ));
        if self.natives_read == stamp {
            return;
        }
        self.natives_read = stamp;
        for name in std::mem::take(&mut self.natives) {
            self.workspace.remove_package(&name);
        }
        for (index, module) in astra_modules::read_list(root).into_iter().enumerate() {
            let Some(astra_type) = module.astra_type else {
                continue;
            };
            let alias = format!("@native/{}", module.name);
            let doc = self.doc_for(NATIVE_BASE + index as u64);
            self.workspace.set_package(
                doc,
                &alias,
                &astra_modules::astra_declaration(&module.name, &astra_type),
            );
            self.natives.push(alias);
        }
    }

    fn refresh(&mut self, arena: &InstanceArena, root: InstanceId, revision: u64, place: &str) {
        let key = (revision, arena.len(), place.to_owned());
        if self.built.as_ref() == Some(&key) {
            return;
        }
        let same_place = self.built.as_ref().is_some_and(|built| built.2 == key.2);
        self.built = Some(key);
        let seen = self.seen.replace(arena.share());
        if let Some(seen) = seen
            && same_place
            && self.shape.is_some()
            && (self.refresh_sources(&seen, arena) || self.refresh_structure(&seen, arena))
        {
            return;
        }
        let mut scripts: Vec<(u64, String, String)> = Vec::new();
        let mut shape = std::collections::hash_map::DefaultHasher::new();
        {
            use std::hash::{Hash, Hasher};
            place.hash(&mut shape);
            let mut stack = vec![(root, 0_u64)];
            while let Some((id, parent)) = stack.pop() {
                let Some(node) = arena.get(id) else { continue };
                (id, parent, &node.name, node.class.name()).hash(&mut shape);
                if let Some(source) = is_script(&node.component) {
                    scripts.push((id, node.name.clone(), source.to_owned()));
                }
                for child in node.children.iter().rev() {
                    stack.push((*child, id));
                }
            }
            shape.write_usize(scripts.len());
        }
        let shape = std::hash::Hasher::finish(&shape);
        if self.shape == Some(shape) {
            for (id, name, source) in scripts {
                let doc = self.doc_for(id);
                let text = self.live.get(&id).cloned().unwrap_or(source);
                self.workspace.set_document(doc, name, &text);
            }
            return;
        }
        self.shape = Some(shape);
        scripts.clear();
        let mut tree = InstanceTree::new();
        let mut nodes = HashMap::new();
        let mut stack = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            let Some(node) = arena.get(id) else { continue };
            let class = node.class.name();
            let at = tree.add(id, node.name.clone(), class, parent);
            nodes.insert(id, at);
            if let Some(source) = is_script(&node.component) {
                scripts.push((id, node.name.clone(), source.to_owned()));
            }
            for child in node.children.iter().rev() {
                stack.push((*child, Some(at)));
            }
        }
        let mut external = PACKAGE_BASE;
        for package in scripting::ASTERUNE_PACKAGES {
            for root in package.roots {
                let Some((service, steps)) = root.at.split_first() else {
                    continue;
                };
                let Some(mut at) = tree.root().and_then(|top| tree.child(top, service.0)) else {
                    continue;
                };
                for (name, class) in steps {
                    at = match tree.child(at, name) {
                        Some(node) => node,
                        None => {
                            external += 1;
                            tree.add(external, *name, *class, Some(at))
                        }
                    };
                }
                let mut placed: HashMap<&str, asterune_luau_lang::NodeId> =
                    HashMap::from([("", at)]);
                for node in root.nodes {
                    let parent = placed[node.parent_path().unwrap_or("")];
                    let id = if node.path.is_empty() {
                        tree.set_class(at, node.class);
                        at
                    } else {
                        external += 1;
                        tree.add(external, node.name(), node.class, Some(parent))
                    };
                    placed.insert(node.path, id);
                    if !node.is_script() {
                        continue;
                    }
                    let doc = self.doc_for(tree.external(id).expect("a node of the tree"));
                    tree.set_document(id, doc);
                    if node.path.is_empty() {
                        self.workspace
                            .set_package(doc, package.name, node.source.get());
                    } else {
                        self.workspace
                            .set_document(doc, node.name(), node.source.get());
                    }
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        for (id, name, source) in scripts {
            let doc = self.doc_for(id);
            seen.insert(doc);
            if let Some(node) = nodes.get(&id) {
                tree.set_document(*node, doc);
            }
            let text = self.live.get(&id).cloned().unwrap_or(source);
            self.workspace.set_document(doc, name, &text);
        }
        let gone: Vec<DocId> = self
            .workspace
            .documents()
            .filter(|(doc, document)| {
                document.package.is_none()
                    && !seen.contains(doc)
                    && self.instances.get(doc).is_some_and(|id| *id < PACKAGE_BASE)
            })
            .map(|(doc, _)| doc)
            .collect();
        for doc in gone {
            self.workspace.remove_document(doc);
        }
        self.workspace.set_tree(tree);
    }

    fn advance(
        &mut self,
        places: &HashMap<u64, (String, String)>,
        budget: asterune_platform::time::Duration,
        started: asterune_platform::time::Instant,
    ) -> bool {
        let mut stale: Vec<DocId> = self
            .documents
            .iter()
            .filter(|(id, _)| places.contains_key(id))
            .map(|(_, doc)| *doc)
            .filter(|doc| !self.workspace.analysis_is_fresh(*doc))
            .collect();
        let mut analysed = false;
        while !stale.is_empty() {
            let ready = stale
                .iter()
                .position(|doc| self.workspace.requires_fresh(*doc))
                .unwrap_or(0);
            if analysed && started.elapsed() >= budget {
                return true;
            }
            let doc = stale.swap_remove(ready);
            self.workspace.analysis(doc);
            analysed = true;
            stale.retain(|doc| !self.workspace.analysis_is_fresh(*doc));
        }
        false
    }

    fn script_problems(
        &mut self,
        places: &HashMap<u64, (String, String)>,
        inert: &HashMap<u64, &'static str>,
        budget: Option<asterune_platform::time::Duration>,
        started: asterune_platform::time::Instant,
    ) -> ScriptProblems {
        let docs: Vec<(u64, DocId)> = self
            .documents
            .iter()
            .filter(|(id, _)| places.contains_key(id))
            .map(|(id, doc)| (*id, *doc))
            .collect();
        let mut scripts = Vec::new();
        let (mut errors, mut warnings, mut infos, mut hints) = (0, 0, 0, 0);
        let checked = docs.len();
        let pending = budget.is_some_and(|budget| self.advance(places, budget, started));
        for (id, doc) in docs {
            let analysis = if pending && !self.workspace.analysis_is_fresh(doc) {
                self.workspace.last_analysis(doc)
            } else {
                self.workspace.analysis(doc)
            };
            let Some(analysis) = analysis else {
                continue;
            };
            let Some(document) = self.workspace.document(doc) else {
                continue;
            };
            let lines = &analysis.parsed.lines;
            let mut problems = Vec::new();
            let (mut own_errors, mut own_warnings, mut own_infos, mut own_hints) = (0, 0, 0, 0);
            for diagnostic in &analysis.diagnostics {
                match diagnostic.severity {
                    Severity::Hint => own_hints += 1,
                    Severity::Error => own_errors += 1,
                    Severity::Warning => own_warnings += 1,
                    Severity::Information => own_infos += 1,
                }
                let line = lines.position(diagnostic.span.start).line;
                problems.push(merge(
                    range_json(lines, diagnostic.span.start, diagnostic.span.end),
                    json!({
                        "severity": severity(diagnostic.severity),
                        "code": diagnostic.code,
                        "text": diagnostic.message,
                        "tag": tag_name(diagnostic.tag),
                        "lineText": line_text(&document.source, lines, line),
                    }),
                ));
            }
            if let Some(why) = inert.get(&id) {
                own_warnings += 1;
                problems.insert(
                    0,
                    merge(
                        range_json(lines, 0, 0),
                        json!({
                            "severity": severity(Severity::Warning),
                            "code": "inert-script",
                            "text": why,
                            "tag": Value::Null,
                            "lineText": line_text(&document.source, lines, 0),
                        }),
                    ),
                );
            }
            if problems.is_empty() {
                continue;
            }
            errors += own_errors;
            warnings += own_warnings;
            infos += own_infos;
            hints += own_hints;
            let (class, path) = places.get(&id).cloned().unwrap_or_default();
            scripts.push(json!({
                "id": id,
                "script": document.name,
                "class": class,
                "path": path,
                "mode": analysis.mode.name(),
                "errors": own_errors,
                "warnings": own_warnings,
                "infos": own_infos,
                "hints": own_hints,
                "problems": problems,
            }));
        }
        scripts.sort_by(|a, b| a.text("path").cmp(&b.text("path")));
        (scripts, errors, warnings, infos, hints, checked, pending)
    }

    fn refresh_structure(&mut self, seen: &InstanceArena, arena: &InstanceArena) -> bool {
        let differences = arena.differences(seen);
        let left = self.workspace.tree().detached() + differences.only_there.len();
        if left > 2 * arena.len().max(seen.len()).max(4096) {
            return false;
        }
        let shared = |arena: &InstanceArena, id: &InstanceId| {
            arena
                .get(*id)
                .is_some_and(|node| node.class == ClassId::Shared)
        };
        let packages_folder = |arena: &InstanceArena, id: &InstanceId| {
            arena.get(*id).is_some_and(|node| {
                node.name == "Asterune" && node.parent.is_some_and(|parent| shared(arena, &parent))
            })
        };
        if differences.only_here.iter().any(|id| shared(arena, id))
            || differences.only_there.iter().any(|id| shared(seen, id))
            || differences
                .written
                .iter()
                .chain(&differences.only_here)
                .chain(&differences.only_there)
                .any(|id| packages_folder(seen, id) || packages_folder(arena, id))
        {
            return false;
        }
        let touched: Vec<InstanceId> = differences
            .written
            .iter()
            .chain(&differences.only_here)
            .copied()
            .collect();
        let mut scripts: Vec<(InstanceId, DocId, String, String)> = Vec::new();
        for &id in &touched {
            if let Some(node) = arena.get(id)
                && let Some(source) = is_script(&node.component)
            {
                let doc = self.doc_for(id);
                scripts.push((id, doc, node.name.clone(), source.to_owned()));
            }
        }
        let mut removed_scripts = Vec::new();
        self.workspace.edit_tree(|tree| {
            for &id in &differences.only_there {
                if let Some(document) = tree
                    .by_external(id)
                    .and_then(|node| tree.get(node))
                    .and_then(|node| node.document)
                {
                    removed_scripts.push(document);
                }
                tree.detach(id);
            }
            for &id in &differences.only_here {
                if let Some(node) = arena.get(id) {
                    tree.add_loose(id, node.name.clone(), node.class.name());
                }
            }
            for &id in &touched {
                let (Some(node), Some(at)) = (arena.get(id), tree.by_external(id)) else {
                    continue;
                };
                tree.set_name(at, &node.name);
                tree.set_class(at, node.class.name());
                tree.set_parent(at, node.parent.and_then(|parent| tree.by_external(parent)));
                let own: Vec<asterune_luau_lang::NodeId> = tree
                    .children(at)
                    .iter()
                    .copied()
                    .filter(|child| {
                        tree.external(*child)
                            .is_some_and(|external| external >= PACKAGE_BASE)
                    })
                    .collect();
                let mut children: Vec<asterune_luau_lang::NodeId> = node
                    .children
                    .iter()
                    .filter_map(|child| tree.by_external(*child))
                    .collect();
                children.extend(own);
                tree.set_children(at, children);
            }
            for (id, doc, _, _) in &scripts {
                if let Some(at) = tree.by_external(*id) {
                    tree.set_document(at, *doc);
                }
            }
        });
        for doc in removed_scripts {
            self.workspace.remove_document(doc);
        }
        for (id, doc, name, source) in scripts {
            let text = self.live.get(&id).cloned().unwrap_or(source);
            self.workspace.set_document(doc, name, &text);
        }
        self.shape = Some(u64::MAX);
        true
    }

    fn refresh_sources(&mut self, seen: &InstanceArena, arena: &InstanceArena) -> bool {
        let differences = arena.differences(seen);
        if !differences.only_here.is_empty() || !differences.only_there.is_empty() {
            return false;
        }
        let same_shape =
            differences
                .written
                .iter()
                .all(|id| match (seen.get(*id), arena.get(*id)) {
                    (Some(was), Some(now)) => {
                        was.name == now.name
                            && was.class == now.class
                            && was.parent == now.parent
                            && was.children == now.children
                    }
                    _ => false,
                });
        if !same_shape {
            return false;
        }
        for id in differences.written {
            let Some(node) = arena.get(id) else { continue };
            let Some(source) = is_script(&node.component) else {
                continue;
            };
            if seen.get(id).and_then(|was| is_script(&was.component)) == Some(source) {
                continue;
            }
            let doc = self.doc_for(id);
            let text = self
                .live
                .get(&id)
                .cloned()
                .unwrap_or_else(|| source.to_owned());
            self.workspace.set_document(doc, node.name.clone(), &text);
        }
        true
    }

    fn position(&self, doc: DocId, payload: &Value) -> Option<u32> {
        let line = payload.uint("line")?.max(1) as u32;
        let column = payload.uint("column")?.max(1) as u32;
        let parsed = self.workspace.parsed(doc)?;
        Some(parsed.lines.offset(Position::new(line - 1, column - 1)))
    }

    fn lines(&self, doc: DocId) -> Option<LineIndex> {
        self.workspace
            .parsed(doc)
            .map(|parsed| parsed.lines.clone())
    }
}

fn range_json(lines: &LineIndex, start: u32, end: u32) -> Value {
    let from = lines.position(start);
    let to = lines.position(end);
    json!({
        "line": from.line + 1,
        "column": from.column + 1,
        "endLine": to.line + 1,
        "endColumn": to.column + 1,
    })
}

fn merge(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            base.insert(key.clone(), value.clone());
        }
    }
    base
}

fn severity(severity: Severity) -> &'static str {
    severity.name()
}

fn tag_name(tag: Option<asterune_luau_lang::DiagnosticTag>) -> Option<&'static str> {
    tag.map(|tag| match tag {
        asterune_luau_lang::DiagnosticTag::Unnecessary => "unnecessary",
        asterune_luau_lang::DiagnosticTag::Deprecated => "deprecated",
    })
}

fn line_text(source: &str, lines: &LineIndex, line: u32) -> String {
    const LONGEST: usize = 400;
    let text = source
        .get(lines.line_start(line) as usize..lines.line_end(line) as usize)
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n']);
    if text.len() <= LONGEST {
        return text.to_owned();
    }
    let mut end = LONGEST;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

impl StudioHost {
    fn with_language<T>(&self, run: impl FnOnce(&mut Language) -> T) -> T {
        let project = self.project.borrow();
        let document = project.document();
        let place = project.scene_key().unwrap_or_default().to_owned();
        let mut language = self.language.borrow_mut();
        language.refresh(
            document.arena(),
            document.root(),
            document.revision(),
            &place,
        );
        language.refresh_natives(project.root());
        run(&mut language)
    }

    #[cfg(test)]
    pub(super) fn held_analysis(
        &self,
        id: u64,
    ) -> Option<std::sync::Arc<asterune_luau_lang::Analysis>> {
        self.with_language(|language| {
            let doc = language.doc_for(id);
            language.workspace.last_analysis(doc)
        })
    }

    pub(super) fn lang_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        if let Some(id) = payload.uint("id")
            && crate::code::is_code(id)
        {
            return self.code_lang(method, id, payload);
        }
        match method {
            "lang.sync" => {
                let id = payload.require().id("id")?;
                let source = payload.text("source");
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    match source {
                        Some(source) => {
                            language.live.insert(id, source.to_owned());
                            let name = language
                                .workspace
                                .document(doc)
                                .map(|document| document.name.clone())
                                .unwrap_or_default();
                            language.workspace.set_document(doc, name, source);
                        }
                        None => {
                            language.live.remove(&id);
                            language.built = None;
                            language.seen = None;
                        }
                    }
                    Ok(json!({ "ok": true }))
                })
            }
            "lang.close" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    language.live.remove(&id);
                    language.built = None;
                    language.seen = None;
                    Ok(Value::Null)
                })
            }
            "lang.diagnostics" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(analysis) = language.workspace.analysis(doc) else {
                        return Ok(json!({ "diagnostics": [] }));
                    };
                    let lines = &analysis.parsed.lines;
                    let rows: Vec<Value> = analysis
                        .diagnostics
                        .iter()
                        .map(|diagnostic| {
                            merge(
                                range_json(lines, diagnostic.span.start, diagnostic.span.end),
                                json!({
                                    "severity": severity(diagnostic.severity),
                                    "code": diagnostic.code,
                                    "message": diagnostic.message,
                                    "tag": tag_name(diagnostic.tag),
                                }),
                            )
                        })
                        .collect();
                    Ok(json!({ "mode": analysis.mode.name(), "diagnostics": rows }))
                })
            }
            "lang.highlights" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(lines) = language.lines(doc) else {
                        return Ok(json!({ "lines": {} }));
                    };
                    let count = lines.line_count() as u64;
                    let (from, to) = match (payload.uint("from"), payload.uint("to")) {
                        (Some(from), Some(to)) => {
                            (from.saturating_sub(1).min(count), to.min(count))
                        }
                        _ => (0, count),
                    };
                    let highlights = highlight::highlights(&language.workspace, doc);
                    let window: serde_json::Map<String, Value> =
                        per_line(&lines, &highlights, from as u32, to as u32)
                            .into_iter()
                            .enumerate()
                            .map(|(index, row)| {
                                ((from + index as u64 + 1).to_string(), Value::Array(row))
                            })
                            .collect();
                    Ok(json!({ "lines": window }))
                })
            }
            "lang.complete" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(offset) = language.position(doc, payload) else {
                        return Ok(Value::Null);
                    };
                    let Some(found) = completion::complete(&language.workspace, doc, offset) else {
                        return Ok(Value::Null);
                    };
                    let lines = language.lines(doc).unwrap_or_default();
                    let items: Vec<Value> = found
                        .items
                        .iter()
                        .map(|item| {
                            let mut value = serde_json::to_value(item).unwrap_or(Value::Null);
                            if !item.edits.is_empty() {
                                value["edits"] = json!(
                                    item.edits
                                        .iter()
                                        .map(|edit| merge(
                                            range_json(&lines, edit.start, edit.end),
                                            json!({ "text": edit.text })
                                        ))
                                        .collect::<Vec<_>>()
                                );
                            }
                            value
                        })
                        .collect();
                    Ok(merge(
                        range_json(&lines, found.start, found.end),
                        json!({ "items": items, "context": found.context }),
                    ))
                })
            }
            "lang.hover" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(offset) = language.position(doc, payload) else {
                        return Ok(Value::Null);
                    };
                    let Some(found) = hover::hover(&language.workspace, doc, offset) else {
                        return Ok(Value::Null);
                    };
                    let lines = language.lines(doc).unwrap_or_default();
                    let value = serde_json::to_value(&found).unwrap_or(Value::Null);
                    Ok(merge(value, range_json(&lines, found.start, found.end)))
                })
            }
            "lang.signature" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(offset) = language.position(doc, payload) else {
                        return Ok(Value::Null);
                    };
                    let Some(help) = signature::signature_help(&language.workspace, doc, offset)
                    else {
                        return Ok(Value::Null);
                    };
                    let lines = language.lines(doc).unwrap_or_default();
                    let anchor = lines.position(help.anchor);
                    let mut value = serde_json::to_value(&help).unwrap_or(Value::Null);
                    value["anchorLine"] = json!(anchor.line + 1);
                    value["anchorColumn"] = json!(anchor.column + 1);
                    Ok(value)
                })
            }
            "lang.definition" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(offset) = language.position(doc, payload) else {
                        return Ok(json!([]));
                    };
                    let targets = navigation::definition(&language.workspace, doc, offset);
                    Ok(json!(
                        targets
                            .into_iter()
                            .filter_map(|target| language.target_json(target))
                            .collect::<Vec<_>>()
                    ))
                })
            }
            "lang.references" | "lang.occurrences" => {
                let id = payload.require().id("id")?;
                let everywhere = method == "lang.references";
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(offset) = language.position(doc, payload) else {
                        return Ok(json!([]));
                    };
                    let found = if everywhere {
                        navigation::references(&language.workspace, doc, offset, true)
                    } else {
                        navigation::highlights(&language.workspace, doc, offset)
                    };
                    let rows: Vec<Value> = found
                        .into_iter()
                        .filter_map(|reference| {
                            let doc = DocId(reference.doc);
                            let instance = *language.instances.get(&doc)?;
                            let lines = language.lines(doc)?;
                            let document = language.workspace.document(doc)?;
                            let position = lines.position(reference.start);
                            let line_text = document
                                .source
                                .get(
                                    lines.line_start(position.line) as usize
                                        ..lines.line_end(position.line) as usize,
                                )
                                .unwrap_or_default()
                                .to_owned();
                            Some(merge(
                                range_json(&lines, reference.start, reference.end),
                                json!({
                                    "id": instance,
                                    "script": document.name,
                                    "write": reference.write,
                                    "declaration": reference.declaration,
                                    "text": line_text,
                                }),
                            ))
                        })
                        .collect();
                    Ok(json!(rows))
                })
            }
            "lang.prepareRename" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(offset) = language.position(doc, payload) else {
                        return Ok(json!({ "error": tr!("shell.labels.no_renamable_selection") }));
                    };
                    let lines = language.lines(doc).unwrap_or_default();
                    Ok(
                        match navigation::prepare_rename(&language.workspace, doc, offset) {
                            Ok(target) => merge(
                                range_json(&lines, target.start, target.end),
                                json!({ "text": target.text }),
                            ),
                            Err(error) => json!({ "error": error }),
                        },
                    )
                })
            }
            "lang.rename" => {
                let id = payload.require().id("id")?;
                let name = payload.text("name").unwrap_or_default().to_owned();
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(offset) = language.position(doc, payload) else {
                        return Ok(json!({ "error": tr!("shell.labels.no_renamable_selection") }));
                    };
                    let edits = match navigation::rename(&language.workspace, doc, offset, &name) {
                        Ok(edits) => edits,
                        Err(error) => return Ok(json!({ "error": error })),
                    };
                    let mut scripts = Vec::new();
                    for document_edits in edits {
                        let doc = DocId(document_edits.doc);
                        let (Some(instance), Some(lines), Some(document)) = (
                            language.instances.get(&doc).copied(),
                            language.lines(doc),
                            language.workspace.document(doc),
                        ) else {
                            continue;
                        };
                        let mut source = document.source.to_string();
                        for edit in document_edits.edits.iter().rev() {
                            source.replace_range(edit.start as usize..edit.end as usize, &edit.text);
                        }
                        scripts.push(json!({
                            "id": instance,
                            "script": document.name,
                            "edits": document_edits
                                .edits
                                .iter()
                                .map(|edit| merge(range_json(&lines, edit.start, edit.end), json!({ "text": edit.text })))
                                .collect::<Vec<_>>(),
                            "source": source,
                        }));
                    }
                    Ok(json!({ "scripts": scripts }))
                })
            }
            "lang.symbols" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let lines = language.lines(doc).unwrap_or_default();
                    let found = symbols::document_symbols(&language.workspace, doc);
                    Ok(json!(
                        found
                            .iter()
                            .map(|symbol| symbol_json(&lines, symbol))
                            .collect::<Vec<_>>()
                    ))
                })
            }
            "lang.folds" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(document) = language.workspace.document(doc) else {
                        return Ok(json!([]));
                    };
                    let source = document.source.clone();
                    let Some(parsed) = language.workspace.parsed(doc) else {
                        return Ok(json!([]));
                    };
                    let folds = folding::folding_ranges(&source, &parsed);
                    Ok(json!(folds
                        .iter()
                        .map(|fold| json!({ "start": fold.start + 1, "endLine": fold.end + 1, "kind": fold.kind }))
                        .collect::<Vec<_>>()))
                })
            }
            "lang.format" => {
                let id = payload.require().id("id")?;
                let unit = payload.text("indent").unwrap_or("\t").to_owned();
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(document) = language.workspace.document(doc) else {
                        return Ok(Value::Null);
                    };
                    Ok(json!({ "text": asterune_luau_lang::edits::reindent(&document.source, &unit) }))
                })
            }
            "lang.organizeImports" => {
                let id = payload.require().id("id")?;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(document) = language.workspace.document(doc) else {
                        return Ok(Value::Null);
                    };
                    Ok(json!({ "text": asterune_luau_lang::edits::organize_imports(&document.source) }))
                })
            }
            "lang.actions" => {
                let id = payload.require().id("id")?;
                let line = payload.uint("line").unwrap_or(1);
                let end_line = payload.uint("endLine").unwrap_or(line);
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let (Some(analysis), Some(document)) =
                        (language.workspace.analysis(doc), language.workspace.document(doc))
                    else {
                        return Ok(json!([]));
                    };
                    let lines = &analysis.parsed.lines;
                    let ranges: Vec<(Value, &asterune_luau_lang::analysis::Diagnostic)> = analysis
                        .diagnostics
                        .iter()
                        .map(|diagnostic| {
                            (range_json(lines, diagnostic.span.start, diagnostic.span.end), diagnostic)
                        })
                        .filter(|(range, _)| {
                            let from = range["line"].as_u64().unwrap_or(0);
                            let to = range["endLine"].as_u64().unwrap_or(from);
                            from <= end_line && to >= line
                        })
                        .collect();
                    let env = language.workspace.env().clone();
                    let fixes: Vec<Value> = ranges
                        .iter()
                        .flat_map(|(_, diagnostic)| {
                            asterune_luau_lang::edits::quick_fixes(&document.source, &env, diagnostic)
                        })
                        .map(|fix| {
                            let edits: Vec<Value> = fix
                                .edits
                                .iter()
                                .map(|(span, text)| merge(range_json(lines, span.start, span.end), json!({ "text": text })))
                                .collect();
                            json!({ "title": fix.title, "category": "quickfix", "kind": "edits", "edits": edits })
                        })
                        .collect();
                    Ok(json!(fixes))
                })
            }
            "lang.inlays" => {
                let id = payload.require().id("id")?;
                let from = payload.uint("from").unwrap_or(1);
                let to = payload.uint("to").unwrap_or(u64::MAX);
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let Some(analysis) = language.workspace.analysis(doc) else {
                        return Ok(json!({ "lines": {} }));
                    };
                    let lines = &analysis.parsed.lines;
                    let env = language.workspace.env().clone();
                    let tree = language.workspace.tree().clone();
                    let mut by_line: std::collections::BTreeMap<u64, Vec<String>> =
                        Default::default();
                    for decl in &analysis.decls {
                        if decl.annotated
                            || decl.name.starts_with('_')
                            || !matches!(
                                decl.kind,
                                asterune_luau_lang::analysis::DeclKind::Local
                                    | asterune_luau_lang::analysis::DeclKind::LoopVariable
                            )
                        {
                            continue;
                        }
                        let line = range_json(lines, decl.span.start, decl.span.end)["line"]
                            .as_u64()
                            .unwrap_or(0);
                        if line < from || line > to {
                            continue;
                        }
                        let shown = asterune_luau_lang::display::display(
                            &analysis.store,
                            &env,
                            &tree,
                            decl.ty,
                        );
                        if matches!(shown.as_str(), "any" | "unknown" | "*error-type*" | "nil")
                            || shown.len() > 60
                        {
                            continue;
                        }
                        by_line
                            .entry(line)
                            .or_default()
                            .push(format!("{}: {shown}", decl.name));
                    }
                    let mut out = serde_json::Map::new();
                    for (line, hints) in by_line {
                        out.insert(line.to_string(), json!(hints.join("  ")));
                    }
                    Ok(json!({ "lines": out }))
                })
            }
            "lang.fixProblem" => {
                let id = payload.require().id("id")?;
                let fix = payload.require().text("fix")?;
                let answer = self.fix_problem(id, fix)?;
                self.announce_document();
                Ok(answer)
            }
            "lang.problems" => self.problems(
                payload.number("budget").map(|ms| {
                    asterune_platform::time::Duration::from_secs_f64(ms.max(0.0) / 1000.0)
                }),
                payload.text("since"),
            ),
            "lang.excerpt" => {
                let id = payload.require().id("id")?;
                let line = payload.uint("line").unwrap_or(1).max(1) as u32 - 1;
                let before = payload.uint("before").unwrap_or(2).min(40) as u32;
                let after = payload.uint("after").unwrap_or(2).min(40) as u32;
                self.with_language(|language| {
                    let doc = language.doc_for(id);
                    let (Some(document), Some(lines)) = (language.workspace.document(doc), language.lines(doc)) else {
                        return Ok(Value::Null);
                    };
                    let count = lines.line_count() as u32;
                    let from = line.saturating_sub(before);
                    let to = (line + after).min(count.saturating_sub(1));
                    let rows: Vec<Value> = (from..=to)
                        .map(|at| json!({ "line": at + 1, "text": line_text(&document.source, &lines, at) }))
                        .collect();
                    Ok(json!({ "lines": rows, "count": count }))
                })
            }
            "lang.builtin" => {
                let file = payload.text("file").unwrap_or_default();
                let env = engine_env();
                let found = env.files.iter().find(|candidate| candidate.name == file);
                Ok(match found {
                    Some(found) => json!({ "name": found.name, "source": &*found.source }),
                    None => Value::Null,
                })
            }
            other => Err(super::unknown_method(other)),
        }
    }

    fn problem_scenes(&self) -> (ProblemScenesKey, std::rc::Rc<ProblemScenes>) {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let key = (document.load_token(), super::document_key(document));
        if let Some((known, places)) = &*self.problem_scenes.borrow()
            && *known == key
        {
            return (key, std::rc::Rc::clone(places));
        }
        let places: HashMap<u64, (String, String)> = arena
            .iter()
            .filter(|node| is_script(&node.component).is_some())
            .map(|node| {
                let path = arena
                    .full_name(node.id)
                    .unwrap_or_else(|| node.name.clone());
                (node.id, (node.class.name().to_owned(), path))
            })
            .filter(|(_, (_, path))| !path.starts_with("EngineUI."))
            .collect();
        let inert: HashMap<u64, &'static str> = {
            use asterune_game_core::side::{Inert, script_side};
            places
                .keys()
                .filter_map(|&id| match script_side(arena, id) {
                    Err(why @ (Inert::Contradicts { .. } | Inert::Shared)) => {
                        Some((id, why.explain()))
                    }
                    _ => None,
                })
                .collect()
        };
        let made = std::rc::Rc::new((places, inert));
        *self.problem_scenes.borrow_mut() = Some((key, std::rc::Rc::clone(&made)));
        (key, made)
    }

    fn problems(
        &self,
        budget: Option<asterune_platform::time::Duration>,
        since: Option<&str>,
    ) -> Result<Value, String> {
        let started = asterune_platform::time::Instant::now();
        let references = self.reference_problem_groups();
        let (scenes_key, places) = self.problem_scenes();
        let (places, inert) = &*places;
        let mut scripts = Vec::new();
        let mut script_groups: Option<std::rc::Rc<ScriptProblems>> = None;
        let mut script_hash = 0u64;
        let (mut errors, mut warnings, mut infos, mut hints) = (0, 0, 0, 0);
        let mut checked = 0;
        let mut pending = false;
        if !places.is_empty() {
            if let (Some(since), Some(budget)) = (since, budget) {
                let throttled = self.with_language(|language| {
                    let recent = language
                        .pending_sent
                        .is_some_and(|sent| sent.elapsed() < PENDING_LIST_EVERY);
                    let held = language
                        .pending_digest
                        .as_ref()
                        .is_some_and(|(digest, key)| digest == since && *key == scenes_key);
                    recent && held && language.advance(places, budget, started)
                });
                if throttled {
                    return Ok(json!({
                        "scripts": [],
                        "errors": 0,
                        "warnings": 0,
                        "infos": 0,
                        "hints": 0,
                        "checked": places.len(),
                        "pending": true,
                        "ms": started.elapsed().as_secs_f64() * 1000.0,
                        "digest": since,
                        "same": true,
                    }));
                }
            }
            let (found, hashed) = self.with_language(|language| {
                let key = (language.workspace.revision(), scenes_key);
                if let Some((known, found, hashed)) = &language.problems
                    && *known == key
                {
                    return (found.clone(), *hashed);
                }
                let found =
                    std::rc::Rc::new(language.script_problems(places, inert, budget, started));
                let hashed = hash_json(&found.0);
                if found.6 {
                    language.pending_sent = Some(asterune_platform::time::Instant::now());
                } else {
                    language.pending_sent = None;
                    language.problems = Some((key, found.clone(), hashed));
                }
                (found, hashed)
            });
            script_hash = hashed;
            let (_, se, sw, si, sh, sc, sp) = &*found;
            let (se, sw, si, sh, sc, sp) = (*se, *sw, *si, *sh, *sc, *sp);
            script_groups = Some(found);
            errors = se;
            warnings = sw;
            infos = si;
            hints = sh;
            checked = sc;
            pending = sp;
        }
        for group in &references {
            warnings += group.uint("warnings").unwrap_or_default() as usize;
        }
        scripts.extend(references);
        for group in self.package_problem_groups() {
            errors += group.uint("errors").unwrap_or_default() as usize;
            warnings += group.uint("warnings").unwrap_or_default() as usize;
            scripts.push(group);
        }
        let native = self
            .code_problem_groups()
            .unwrap_or_else(|| self.native_problem_groups());
        for group in &native {
            errors += group.uint("errors").unwrap_or_default() as usize;
            warnings += group.uint("warnings").unwrap_or_default() as usize;
        }
        scripts.extend(native);
        let checked = checked + self.rust_files_checked();
        let digest = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (errors, warnings, infos, hints, checked, script_hash).hash(&mut hasher);
            serde_json::to_string(&scripts)
                .unwrap_or_default()
                .hash(&mut hasher);
            format!("{:016x}", hasher.finish())
        };
        self.language.borrow_mut().pending_digest = pending.then(|| (digest.clone(), scenes_key));
        if since == Some(digest.as_str()) {
            return Ok(json!({
                "scripts": [],
                "errors": errors,
                "warnings": warnings,
                "infos": infos,
                "hints": hints,
                "checked": checked,
                "pending": pending,
                "ms": started.elapsed().as_secs_f64() * 1000.0,
                "digest": digest,
                "same": true,
            }));
        }
        if let Some(found) = script_groups {
            let mut all = found.0.clone();
            all.append(&mut scripts);
            scripts = all;
        }
        Ok(json!({
            "digest": digest,
            "scripts": scripts,
            "errors": errors,
            "warnings": warnings,
            "infos": infos,
            "hints": hints,
            "checked": checked,
            "pending": pending,
            "ms": started.elapsed().as_secs_f64() * 1000.0,
        }))
    }
}

impl StudioHost {
    fn native_problem_groups(&self) -> Vec<Value> {
        use asterune_build::native::Level;
        let root = self.project.borrow().root().to_path_buf();
        let root = asterune_fs::canonicalize(&root).unwrap_or(root);
        let diagnostics = self.playtest.borrow().native_diagnostics();
        let mut files: std::collections::BTreeMap<
            String,
            Vec<&asterune_build::native::Diagnostic>,
        > = std::collections::BTreeMap::new();
        for diagnostic in &diagnostics {
            if !matches!(diagnostic.level, Level::Error | Level::Warning) {
                continue;
            }
            let file = diagnostic
                .location
                .as_ref()
                .map_or_else(String::new, |(file, ..)| {
                    let absolute = if file.is_absolute() {
                        file.clone()
                    } else {
                        root.join(file)
                    };
                    absolute
                        .strip_prefix(&root)
                        .unwrap_or(&absolute)
                        .display()
                        .to_string()
                });
            files.entry(file).or_default().push(diagnostic);
        }
        files
            .into_iter()
            .map(|(file, diagnostics)| {
                let errors = diagnostics.iter().filter(|d| d.level == Level::Error).count();
                let warnings = diagnostics.len() - errors;
                let problems: Vec<Value> = diagnostics
                    .iter()
                    .map(|diagnostic| {
                        let (line, column) = diagnostic
                            .location
                            .as_ref()
                            .map_or((0, 0), |(_, line, column)| (*line, *column));
                        json!({
                            "line": line,
                            "column": column,
                            "endLine": line,
                            "endColumn": column,
                            "severity": if diagnostic.level == Level::Error { "error" } else { "warning" },
                            "code": diagnostic.code.clone().unwrap_or_else(|| "rustc".to_owned()),
                            "text": diagnostic.message,
                            "tag": Value::Null,
                        })
                    })
                    .collect();
                let name = super::code::display_name(std::path::Path::new(&file));
                json!({
                    "id": 0,
                    "script": name,
                    "class": super::code::code_class(std::path::Path::new(&file)),
                    "path": file,
                    "mode": "rust",
                    "errors": errors,
                    "warnings": warnings,
                    "infos": 0,
                    "hints": 0,
                    "problems": problems,
                })
            })
            .collect()
    }
}

impl Language {
    fn target_json(&self, target: Target) -> Option<Value> {
        Some(match target {
            Target::Source { doc, start, end } => {
                let doc = DocId(doc);
                let instance = *self.instances.get(&doc)?;
                let lines = self.lines(doc)?;
                let name = self
                    .workspace
                    .document(doc)
                    .map(|document| document.name.clone());
                let package = instance >= PACKAGE_BASE;
                merge(
                    range_json(&lines, start, end),
                    json!({ "kind": "source", "id": instance, "script": name, "readOnly": package }),
                )
            }
            Target::Builtin { file, start, end } => {
                let env = engine_env();
                let source = env
                    .files
                    .iter()
                    .find(|candidate| candidate.name == file)?
                    .source
                    .clone();
                let lines = LineIndex::new(&source);
                merge(
                    range_json(&lines, start, end),
                    json!({ "kind": "builtin", "file": file }),
                )
            }
            Target::Instance { id } => json!({ "kind": "instance", "id": id }),
        })
    }
}

fn symbol_json(lines: &LineIndex, symbol: &symbols::DocumentSymbol) -> Value {
    merge(
        range_json(lines, symbol.name_start, symbol.name_end),
        json!({
            "name": symbol.name,
            "kind": symbol.kind,
            "detail": symbol.detail,
            "startLine": lines.position(symbol.start).line + 1,
            "endLine": lines.position(symbol.end).line + 1,
            "children": symbol.children.iter().map(|child| symbol_json(lines, child)).collect::<Vec<_>>(),
        }),
    )
}

fn per_line(
    lines: &LineIndex,
    highlights: &[highlight::Highlight],
    from: u32,
    to: u32,
) -> Vec<Vec<Value>> {
    let mut out: Vec<Vec<Value>> = vec![Vec::new(); to.saturating_sub(from) as usize];
    let window_start = lines.line_start(from);
    let window_end = lines.line_start(to);
    for highlight in highlights {
        let mut start = highlight.start.max(window_start);
        let stop = highlight.end.min(window_end);
        while start < stop {
            let position = lines.position(start);
            let line_end = lines.line_end(position.line);
            let end = stop.min(line_end.max(start));
            if end > start
                && let Some(row) = out.get_mut((position.line - from) as usize)
            {
                row.push(json!({
                    "column": position.column + 1,
                    "length": end - start,
                    "kind": highlight.kind,
                    "modifiers": highlight.modifiers,
                }));
            }
            if end >= stop {
                break;
            }
            start = lines.line_start(position.line + 1);
            if start <= end {
                break;
            }
        }
    }
    out
}
