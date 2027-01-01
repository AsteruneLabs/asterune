use std::collections::HashSet;

use serde::Serialize;

use super::*;
use crate::analysis::DeclKind;
use crate::display::{display, is_identifier, signature};
use crate::lexer::KEYWORDS;
use crate::types::*;
use crate::workspace::Workspace;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CompletionKind {
    Local,
    Parameter,
    Function,
    Global,
    Library,
    Keyword,
    Snippet,
    Property,
    Method,
    Event,
    Callback,
    Field,
    Class,
    Enum,
    EnumItem,
    Type,
    Module,
    Child,
    Service,
    Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEdit {
    pub start: u32,
    pub end: u32,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<String>,
    pub insert: String,
    pub sort: String,
    pub deprecated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<TextEdit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Completions {
    pub items: Vec<CompletionItem>,
    pub start: u32,
    pub end: u32,
    pub context: &'static str,
}

struct Builder<'a> {
    workspace: &'a Workspace,
    analysis: &'a Analysis,
    items: Vec<CompletionItem>,
    seen: HashSet<String>,
}

impl<'a> Builder<'a> {
    fn show(&self, ty: TypeId) -> String {
        display(
            &self.analysis.store,
            self.workspace.env(),
            self.workspace.tree(),
            ty,
        )
    }

    fn push(&mut self, item: CompletionItem) {
        if self.seen.insert(item.label.clone()) {
            self.items.push(item);
        }
    }

    fn item(&self, label: &str, kind: CompletionKind, rank: u8) -> CompletionItem {
        CompletionItem {
            label: label.to_owned(),
            kind,
            detail: None,
            documentation: None,
            insert: label.to_owned(),
            sort: format!("{rank}{}", label.to_lowercase()),
            deprecated: false,
            class: None,
            edits: Vec::new(),
            filter: None,
        }
    }

    fn call_insert(&self, name: &str, function: &FunctionType, as_method: bool) -> String {
        let skip = usize::from(as_method);
        let takes = function.params.len() > skip
            || function.vararg.is_some()
            || function.vararg_pack.is_some();
        if takes {
            format!("{name}($0)")
        } else {
            format!("{name}()$0")
        }
    }

    fn function_of(&self, ty: TypeId) -> Option<std::sync::Arc<FunctionType>> {
        match self.analysis.store.get(ty) {
            Type::Function(function) => Some(function.clone()),
            Type::Intersection(parts) => parts
                .iter()
                .find_map(|part| self.analysis.store.function_arc(*part)),
            Type::Union(parts) => {
                let functions: Vec<std::sync::Arc<FunctionType>> = parts
                    .iter()
                    .filter_map(|part| self.analysis.store.function_arc(*part))
                    .collect();
                (functions.len() == 1).then(|| functions[0].clone())
            }
            _ => None,
        }
    }

    fn members(&mut self, ty: TypeId, methods: bool, depth: u32) {
        if depth > 8 {
            return;
        }
        let env = self.workspace.env().clone();
        match self.analysis.store.get(ty).clone() {
            Type::Class(class) => self.class_members(class, methods),
            Type::Instance(node) => {
                let tree = self.workspace.tree().clone();
                if let Some(entry) = tree.get(node) {
                    if !methods {
                        for child in tree.children(node) {
                            let Some(child_entry) = tree.get(*child) else {
                                continue;
                            };
                            if !is_identifier(&child_entry.name) {
                                continue;
                            }
                            let mut item = self.item(&child_entry.name, CompletionKind::Child, 0);
                            item.detail = Some(child_entry.class.clone());
                            item.class = Some(child_entry.class.clone());
                            item.documentation = Some(format!(
                                "A {} in the place, at `{}`.",
                                child_entry.class,
                                tree.path(*child)
                            ));
                            self.push(item);
                        }
                    }
                    let class = env
                        .class_named(&entry.class)
                        .or_else(|| env.class_named("Instance"));
                    if let Some(class) = class {
                        self.class_members(class, methods);
                    }
                }
            }
            Type::Table(table) => {
                for (name, prop) in &table.props {
                    if name.starts_with("__") || !is_identifier(name) {
                        continue;
                    }
                    let function = self.function_of(prop.ty);
                    if methods
                        && function
                            .as_ref()
                            .is_none_or(|function| !function.method && function.params.is_empty())
                        && function.is_none()
                    {
                        continue;
                    }
                    let kind = match (&function, methods) {
                        (Some(_), true) => CompletionKind::Method,
                        (Some(_), false) => CompletionKind::Function,
                        (None, _) => CompletionKind::Field,
                    };
                    let mut item = self.item(name, kind, if prop.deprecated { 8 } else { 2 });
                    item.detail = Some(match &function {
                        Some(function) => signature(
                            &self.analysis.store,
                            &env,
                            self.workspace.tree(),
                            name,
                            function,
                            methods,
                        ),
                        None => self.show(prop.ty),
                    });
                    item.documentation = doc_text(prop.doc.as_deref());
                    item.deprecated = prop.deprecated;
                    if let Some(function) = &function {
                        item.insert = self.call_insert(name, function, methods);
                    }
                    if let Some(class) = self.class_of(prop.ty) {
                        item.class = Some(class);
                    }
                    self.push(item);
                }
                if let Some(metatable) = table.metatable
                    && let Some(index) = self
                        .analysis
                        .store
                        .table_ref(metatable)
                        .and_then(|meta| meta.props.get("__index"))
                        .map(|prop| prop.ty)
                    && index != ty
                {
                    self.members(index, methods, depth + 1);
                }
            }
            Type::String | Type::StringLiteral(_) if methods => {
                if let Some(library) = env.globals.get("string").map(|global| global.ty) {
                    self.members(library, true, depth + 1);
                }
            }
            Type::Union(parts) => {
                let parts: Vec<TypeId> =
                    parts.iter().copied().filter(|part| *part != NIL).collect();
                if parts.len() == 1 {
                    self.members(parts[0], methods, depth + 1);
                } else if let Some(first) = parts.first() {
                    let mut first_builder = Builder {
                        workspace: self.workspace,
                        analysis: self.analysis,
                        items: Vec::new(),
                        seen: HashSet::new(),
                    };
                    first_builder.members(*first, methods, depth + 1);
                    let mut common = first_builder.items;
                    for part in &parts[1..] {
                        let mut other = Builder {
                            workspace: self.workspace,
                            analysis: self.analysis,
                            items: Vec::new(),
                            seen: HashSet::new(),
                        };
                        other.members(*part, methods, depth + 1);
                        let names: HashSet<String> =
                            other.items.into_iter().map(|item| item.label).collect();
                        common.retain(|item| names.contains(&item.label));
                    }
                    for item in common {
                        self.push(item);
                    }
                }
            }
            Type::Intersection(parts) => {
                for &part in parts.iter() {
                    self.members(part, methods, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn class_of(&self, ty: TypeId) -> Option<String> {
        match self.analysis.store.get(ty) {
            Type::Class(class) => {
                let def = self.workspace.env().class(*class);
                (def.kind == ClassKind::Instance).then(|| def.name.clone())
            }
            Type::Instance(node) => self
                .workspace
                .tree()
                .get(*node)
                .map(|entry| entry.class.clone()),
            _ => None,
        }
    }

    fn table_keys(&mut self, class: ClassId, extra: &[&str]) {
        let env = self.workspace.env().clone();
        for (_, name, member) in env.members(class) {
            if !is_identifier(name)
                || member.read_only
                || member.deprecated
                || member.kind != MemberKind::Property
            {
                continue;
            }
            let mut item = self.item(name, CompletionKind::Property, 0);
            item.detail = Some(self.show(member.ty));
            item.documentation = doc_text(member.doc.as_deref());
            item.insert = format!("{name} = ");
            self.push(item);
        }
        for name in extra {
            let mut item = self.item(name, CompletionKind::Property, 1);
            item.insert = format!("{name} = ");
            self.push(item);
        }
    }

    fn class_members(&mut self, class: ClassId, methods: bool) {
        let env = self.workspace.env().clone();
        let tree = self.workspace.tree().clone();
        for (owner, name, member) in env.members(class) {
            if !is_identifier(name) {
                continue;
            }
            let is_method = member.kind == MemberKind::Method
                || (member.kind == MemberKind::Function
                    && self.function_of(member.ty).is_some_and(|f| f.method));
            if methods != is_method {
                continue;
            }
            let kind = match member.kind {
                MemberKind::Method | MemberKind::Function => {
                    if methods {
                        CompletionKind::Method
                    } else {
                        CompletionKind::Function
                    }
                }
                MemberKind::Event => CompletionKind::Event,
                MemberKind::Callback => CompletionKind::Callback,
                MemberKind::Constant => CompletionKind::Value,
                MemberKind::Property => {
                    if env.class(owner).kind == ClassKind::EnumType {
                        CompletionKind::EnumItem
                    } else {
                        CompletionKind::Property
                    }
                }
            };
            let rank = if member.deprecated { 8 } else { 3 };
            let mut item = self.item(name, kind, rank);
            let owner_name = &env.class(owner).name;
            item.detail = Some(match self.function_of(member.ty) {
                Some(function) if is_method => {
                    signature(&self.analysis.store, &env, &tree, name, &function, true)
                }
                _ if member.kind == MemberKind::Event => {
                    match crate::display::event_parameters(
                        &self.analysis.store,
                        &env,
                        &tree,
                        member.ty,
                    ) {
                        Some(params) => format!("event ({params})"),
                        None => self.show(member.ty),
                    }
                }
                _ if env.class(owner).kind == ClassKind::EnumType => format!(
                    "Enum.{}",
                    env.class(owner).enum_name.clone().unwrap_or_default()
                ),
                _ => self.show(member.ty),
            });
            let mut doc = doc_text(member.doc.as_deref()).unwrap_or_default();
            if env.class(owner).kind == ClassKind::Instance && owner != class {
                if !doc.is_empty() {
                    doc.push_str("\n\n");
                }
                doc.push_str(&format!("Inherited from {owner_name}."));
            }
            item.documentation = (!doc.is_empty()).then_some(doc);
            item.deprecated = member.deprecated;
            if is_method && let Some(function) = self.function_of(member.ty) {
                item.insert = self.call_insert(name, &function, true);
            }
            if let Some(class) = self.class_of(member.ty) {
                item.class = Some(class);
            }
            self.push(item);
        }
    }

    fn names(&mut self, offset: u32, source: &str) {
        let env = self.workspace.env().clone();

        let tree = self.workspace.tree().clone();
        for (rank, (name, decl)) in self.analysis.visible(offset).into_iter().enumerate() {
            let Some(info) = self.analysis.decl(decl) else {
                continue;
            };
            if info.kind == DeclKind::TypeAlias || info.kind == DeclKind::Generic {
                continue;
            }
            let function = self.function_of(info.ty);
            let kind = match (info.kind, &function) {
                (DeclKind::Parameter | DeclKind::SelfParameter, _) => CompletionKind::Parameter,
                (_, Some(_)) => CompletionKind::Function,
                _ => CompletionKind::Local,
            };
            let mut item = self.item(&name, kind, 0);
            item.sort = format!("0{rank:04}{}", name.to_lowercase());
            item.detail = Some(match &function {
                Some(function) => {
                    signature(&self.analysis.store, &env, &tree, &name, function, false)
                }
                None => self.show(info.ty),
            });
            item.documentation = doc_text(info.doc.as_deref());
            if let Some(function) = &function {
                item.insert = self.call_insert(&name, function, false);
            }
            if let Some(class) = self.class_of(info.ty) {
                item.class = Some(class);
            }
            self.push(item);
        }
        for (name, (ty, _)) in &self.analysis.assigned_globals {
            let mut item = self.item(name, CompletionKind::Global, 1);
            item.detail = Some(self.show(*ty));
            self.push(item);
        }
        for (name, global) in &env.globals {
            if !is_identifier(name) {
                continue;
            }
            let function = self.function_of(global.ty);
            let kind = match (&function, self.analysis.store.get(global.ty)) {
                (Some(_), _) => CompletionKind::Function,
                (None, Type::Table(_)) => CompletionKind::Library,
                _ => CompletionKind::Global,
            };
            let mut item = self.item(name, kind, if global.deprecated { 8 } else { 4 });
            item.detail = Some(match &function {
                Some(function) => {
                    signature(&self.analysis.store, &env, &tree, name, function, false)
                }
                None => {
                    if matches!(self.analysis.store.get(global.ty), Type::Table(_)) {
                        "library".to_owned()
                    } else {
                        self.show(global.ty)
                    }
                }
            });
            item.documentation = doc_text(global.doc.as_deref());
            item.deprecated = global.deprecated;
            if let Some(function) = &function {
                item.insert = self.call_insert(name, function, false);
            }
            self.push(item);
        }
        for keyword in KEYWORDS
            .iter()
            .chain(["continue", "type", "export", "typeof", "try", "opaque"].iter())
        {
            let item = self.item(keyword, CompletionKind::Keyword, 5);
            self.push(item);
        }
        self.snippets();
        self.services(source);
    }

    fn snippets(&mut self) {
        let snippets: &[(&str, &str, &str)] = &[
            ("function", "function name()\n\t$0\nend", "Function"),
            (
                "local function",
                "local function name()\n\t$0\nend",
                "Local function",
            ),
            ("if", "if $0 then\nend", "If statement"),
            ("for i", "for i = 1, $0 do\nend", "Numeric loop"),
            (
                "for pairs",
                "for key, value in pairs($0) do\nend",
                "Loop over a table",
            ),
            (
                "for ipairs",
                "for index, value in ipairs($0) do\nend",
                "Loop over an array",
            ),
            ("while", "while $0 do\nend", "While loop"),
            ("repeat", "repeat\n\t$0\nuntil ", "Repeat loop"),
            (
                "pcall",
                "local ok, result = pcall(function()\n\t$0\nend)",
                "Protected call",
            ),
        ];
        for (label, body, detail) in snippets {
            let mut item = self.item(label, CompletionKind::Snippet, 6);
            item.insert = (*body).to_owned();
            item.detail = Some((*detail).to_owned());
            item.label = format!("{label}…");
            self.push(item);
        }
    }

    fn services(&mut self, source: &str) {
        let env = self.workspace.env().clone();
        let at = service_insertion_point(source);
        let mut services: Vec<&ClassDef> =
            env.classes.iter().filter(|class| class.service).collect();
        services.sort_by(|a, b| a.name.cmp(&b.name));
        for class in services {
            if self.seen.contains(&class.name) {
                continue;
            }
            let mut item = self.item(&class.name, CompletionKind::Service, 7);
            item.detail = Some(format!("local {0} = game:GetService(\"{0}\")", class.name));
            item.documentation = doc_text(class.doc.as_deref());
            item.class = Some(class.name.clone());
            item.edits.push(TextEdit {
                start: at,
                end: at,
                text: format!("local {0} = game:GetService(\"{0}\")\n", class.name),
            });
            self.push(item);
        }
    }

    fn types(&mut self, offset: u32) {
        for primitive in [
            "any", "unknown", "never", "integer", "nil", "boolean", "number", "string", "thread",
            "buffer", "vector", "table", "typeof",
        ] {
            let item = self.item(primitive, CompletionKind::Keyword, 0);
            self.push(item);
        }
        for decl in &self.analysis.decls {
            let visible = match decl.kind {
                DeclKind::TypeAlias => offset <= decl.scope_end,
                DeclKind::Generic => decl.span.start <= offset && offset <= decl.scope_end,
                _ => false,
            };
            if decl.kind == DeclKind::Generic && visible {
                let mut item = self.item(&decl.name, CompletionKind::Type, 0);
                item.detail = Some("generic".to_owned());
                self.push(item);
                continue;
            }
            if visible {
                let mut item = self.item(&decl.name, CompletionKind::Type, 1);
                item.detail = Some(crate::display::display_expanded(
                    &self.analysis.store,
                    self.workspace.env(),
                    self.workspace.tree(),
                    decl.ty,
                ));
                item.documentation = doc_text(decl.doc.as_deref());
                self.push(item);
            }
        }
        let env = self.workspace.env().clone();
        for name in env.aliases.keys() {
            let item = self.item(name, CompletionKind::Type, 2);
            self.push(item);
        }
        for class in &env.classes {
            if class.kind == ClassKind::EnumItem || class.kind == ClassKind::EnumType {
                continue;
            }
            let mut item = self.item(&class.name, CompletionKind::Class, 3);
            if class.kind == ClassKind::Instance {
                item.class = Some(class.name.clone());
            }
            item.documentation = doc_text(class.doc.as_deref());
            self.push(item);
        }
        let item = self.item("Enum", CompletionKind::Module, 3);
        self.push(item);
        for (decl, types) in &self.analysis.module_types {
            if types.is_empty() {
                continue;
            }
            if let Some(info) = self.analysis.decl(*decl) {
                let item = self.item(&info.name, CompletionKind::Module, 1);
                self.push(item);
            }
        }
    }
}

impl Builder<'_> {
    fn expected(&mut self, expected: TypeId) {
        let env = self.workspace.env().clone();
        let mut enums = Vec::new();
        collect_enums(&self.analysis.store, &env, expected, &mut enums, 0);
        for class in enums {
            let Some(name) = env.class(class).enum_name.clone() else {
                continue;
            };
            let Some(owner) = env.enum_type_class(&name) else {
                continue;
            };
            for (item_name, member) in &env.class(owner).members {
                if member.kind != MemberKind::Property {
                    continue;
                }
                let label = format!("Enum.{name}.{item_name}");
                let mut item = self.item(&label, CompletionKind::EnumItem, 0);
                item.sort = format!("/{}", item_name.to_lowercase());
                item.detail = Some(format!("Enum.{name}"));
                item.filter = Some(item_name.clone());
                item.deprecated = member.deprecated;
                self.push(item);
            }
        }
        let mut literals = Vec::new();
        collect_literals(&self.analysis.store, expected, &mut literals, 0);
        for literal in literals {
            let label = format!("\"{literal}\"");
            let mut item = self.item(&label, CompletionKind::Value, 0);
            item.filter = Some(literal.clone());
            item.sort = format!("/{literal}");
            self.push(item);
        }
    }
}

fn collect_enums(
    store: &TypeStore,
    env: &crate::env::GlobalEnv,
    ty: TypeId,
    out: &mut Vec<ClassId>,
    depth: u32,
) {
    if depth > 6 {
        return;
    }
    match store.get(ty) {
        Type::Class(class) if env.class(*class).kind == ClassKind::EnumItem => {
            if !out.contains(class) {
                out.push(*class);
            }
        }
        Type::Union(parts) => {
            for &part in parts.iter() {
                collect_enums(store, env, part, out, depth + 1);
            }
        }
        _ => {}
    }
}

pub(crate) fn expected_type(analysis: &Analysis, offset: u32) -> Option<TypeId> {
    use crate::ast::*;
    struct Finder<'a> {
        analysis: &'a Analysis,
        offset: u32,
        best: Option<(u32, TypeId)>,
    }
    impl Finder<'_> {
        fn offer(&mut self, span: Span, ty: TypeId) {
            if matches!(
                self.analysis.store.get(ty),
                Type::Any | Type::Unknown | Type::Error
            ) {
                return;
            }
            if self.best.is_none_or(|(len, _)| span.len() <= len) {
                self.best = Some((span.len(), ty));
            }
        }
        fn slot(&self, after: u32, values: &[Expr], end: u32) -> Option<usize> {
            if self.offset <= after || self.offset > end.max(after) {
                return None;
            }
            if values.is_empty() {
                return Some(0);
            }
            Some(
                values
                    .iter()
                    .position(|value| self.offset <= value.span.end)
                    .unwrap_or(values.len() - 1),
            )
        }
        fn target_type(&self, target: &Expr) -> Option<TypeId> {
            match &target.kind {
                ExprKind::Name(name) => {
                    let found = self
                        .analysis
                        .names
                        .iter()
                        .find(|reference| reference.span == name.span)?;
                    match &found.resolved {
                        crate::analysis::Resolved::Local(decl) => {
                            let info = self.analysis.decl(*decl)?;
                            info.annotated.then_some(info.ty)
                        }
                        _ => None,
                    }
                }
                ExprKind::Member { name, .. } => self
                    .analysis
                    .members
                    .iter()
                    .find(|member| member.span == name.span && member.write)
                    .map(|member| member.ty),
                _ => None,
            }
        }
    }
    impl Visitor for Finder<'_> {
        fn stat(&mut self, stat: &Stat) -> bool {
            let end = stat.span.end;
            match &stat.kind {
                StatKind::Local { bindings, values } => {
                    let after = bindings
                        .iter()
                        .map(|binding| {
                            binding
                                .annotation
                                .as_ref()
                                .map(|ty| ty.span.end)
                                .unwrap_or(binding.name.span.end)
                        })
                        .max()
                        .unwrap_or(stat.span.start);
                    if let Some(index) = self.slot(after, values, end.max(self.offset.min(end + 1)))
                        && let Some(binding) = bindings.get(index)
                        && let Some(info) = self.analysis.decl(binding.id)
                        && info.annotated
                    {
                        self.offer(stat.span, info.ty);
                    }
                }
                StatKind::Assign { targets, values } => {
                    let after = targets
                        .last()
                        .map(|target| target.span.end)
                        .unwrap_or(stat.span.start);
                    if let Some(index) = self.slot(after, values, end.max(self.offset.min(end + 1)))
                        && let Some(target) = targets.get(index)
                        && let Some(ty) = self.target_type(target)
                    {
                        self.offer(stat.span, ty);
                    }
                }
                _ => {}
            }
            true
        }
        fn expr(&mut self, expr: &Expr) -> bool {
            if let ExprKind::Binary {
                op: BinaryOp::Equal | BinaryOp::NotEqual,
                left,
                right,
            } = &expr.kind
                && expr.span.touches(self.offset)
            {
                if self.offset > left.span.end {
                    self.offer(expr.span, self.analysis.expr_type(left.id));
                } else if self.offset < right.span.start {
                    self.offer(expr.span, self.analysis.expr_type(right.id));
                }
            }
            true
        }
    }
    let mut finder = Finder {
        analysis,
        offset,
        best: None,
    };
    walk_block(&mut finder, &analysis.parsed.chunk.block);
    if let Some(call) = super::signature::call_at(analysis, offset) {
        let active =
            super::signature::active_argument(analysis, call.args_span, &call.arg_spans, offset);
        let functions = super::signature::callable(analysis, call.callee);
        if let Some(param) = functions
            .first()
            .and_then(|function| function.params.get(active + usize::from(call.method)))
        {
            finder.offer(call.args_span, param.ty);
        }
    }
    finder.best.map(|(_, ty)| ty)
}

pub fn service_insertion_point(source: &str) -> u32 {
    let mut at = 0usize;
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        let keep = trimmed.is_empty()
            || trimmed.starts_with("--")
            || (trimmed.starts_with("local ") && trimmed.contains(":GetService("));
        if !keep {
            break;
        }
        offset += line.len();
        if !trimmed.is_empty() {
            at = offset;
        }
    }
    at as u32
}

pub fn complete(workspace: &Workspace, doc: DocId, offset: u32) -> Option<Completions> {
    let analysis = workspace.analysis(doc)?;
    let source = analysis.source.clone();
    let offset = offset.min(source.len() as u32);
    if in_comment(&analysis, offset) {
        return None;
    }
    let tokens = &analysis.parsed.tokens;

    if let Some((_, token)) = token_before(tokens, offset)
        && token.kind == crate::lexer::TokenKind::String
        && token.span.start < offset
        && (offset < token.span.end || !closed_string(&source[token.span.range()]))
    {
        return string_completions(workspace, &analysis, token.span, offset);
    }

    let start = word_start(&source, offset);
    let end = word_at(&source, offset)
        .map(|span| span.end)
        .unwrap_or(offset);
    if start < offset && source.as_bytes()[start as usize].is_ascii_digit() {
        return None;
    }
    let previous = tokens
        .iter()
        .take_while(|token| token.span.end <= start && token.kind != crate::lexer::TokenKind::Eof)
        .last()
        .copied();
    let mut builder = Builder {
        workspace,
        analysis: &analysis,
        items: Vec::new(),
        seen: HashSet::new(),
    };
    let context = match previous.map(|token| token.kind) {
        Some(kind @ (crate::lexer::TokenKind::Dot | crate::lexer::TokenKind::Colon)) => {
            let dot = previous.expect("some").span;
            let member = analysis.members.iter().rfind(|member| {
                member.object_span.end == dot.start && !member.object_span.is_empty()
            });
            match member {
                Some(member) => {
                    let methods = kind == crate::lexer::TokenKind::Colon;
                    builder.members(member.object, methods, 0);
                    if methods { "method" } else { "member" }
                }
                None if kind == crate::lexer::TokenKind::Dot => {
                    let before = &source[..dot.start as usize];
                    let owner = before
                        .trim_end()
                        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .next()
                        .unwrap_or("");
                    qualified_types(&mut builder, owner);
                    "type"
                }
                None => {
                    builder.types(offset);
                    "type"
                }
            }
        }
        Some(crate::lexer::TokenKind::DoubleColon | crate::lexer::TokenKind::Arrow) => {
            builder.types(offset);
            "type"
        }
        Some(crate::lexer::TokenKind::Local | crate::lexer::TokenKind::For) => return None,
        Some(crate::lexer::TokenKind::Function) => {
            let before = tokens
                .iter()
                .take_while(|token| token.span.end <= previous.expect("some").span.start)
                .last();
            if before.is_some_and(|token| token.kind == crate::lexer::TokenKind::Local) {
                return None;
            }
            builder.names(offset, &source);
            "name"
        }
        _ if in_type(&analysis, offset) => {
            builder.types(offset);
            "type"
        }
        _ => {
            if let Some((class, extra)) =
                table_key_class(&analysis, workspace, &source, previous, offset)
            {
                builder.table_keys(class, extra);
            }
            if let Some(expected) = expected_type(&analysis, offset) {
                builder.expected(expected);
            }
            builder.names(offset, &source);
            "name"
        }
    };
    let mut items = builder.items;
    items.sort_by(|a, b| a.sort.cmp(&b.sort));
    Some(Completions {
        items,
        start,
        end,
        context,
    })
}

fn closed_string(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 2
        && bytes[bytes.len() - 1] == bytes[0]
        && !raw.ends_with("\\\"")
        && !raw.ends_with("\\'")
}

fn qualified_types(builder: &mut Builder, owner: &str) {
    let env = builder.workspace.env().clone();
    if owner == "Enum" {
        for name in env.enum_names() {
            let item = builder.item(name, CompletionKind::Enum, 0);
            builder.push(item);
        }
        return;
    }
    for (decl, types) in &builder.analysis.module_types {
        if builder
            .analysis
            .decl(*decl)
            .is_some_and(|info| info.name == owner)
        {
            for (name, ty) in types {
                let mut item = builder.item(name, CompletionKind::Type, 0);
                item.detail = Some(crate::display::display_expanded(
                    &builder.analysis.store,
                    &env,
                    builder.workspace.tree(),
                    ty.body,
                ));
                builder.push(item);
            }
        }
    }
}

fn in_type(analysis: &Analysis, offset: u32) -> bool {
    struct Finder {
        offset: u32,
        found: bool,
    }
    impl crate::ast::Visitor for Finder {
        fn type_expr(&mut self, ty: &crate::ast::TypeExpr) -> bool {
            if ty.span.touches(self.offset) {
                self.found = true;
            }
            !self.found
        }
    }
    let mut finder = Finder {
        offset,
        found: false,
    };
    crate::ast::walk_block(&mut finder, &analysis.parsed.chunk.block);
    finder.found
}

fn string_completions(
    workspace: &Workspace,
    analysis: &Analysis,
    token: Span,
    offset: u32,
) -> Option<Completions> {
    let call = analysis
        .calls
        .iter()
        .filter(|call| call.args_span.encloses(token))
        .min_by_key(|call| call.args_span.len());
    let Some(call) = call else {
        let expected = expected_type(analysis, offset)?;
        let mut literals = Vec::new();
        collect_literals(&analysis.store, expected, &mut literals, 0);
        if literals.is_empty() {
            return None;
        }
        let mut builder = Builder {
            workspace,
            analysis,
            items: Vec::new(),
            seen: HashSet::new(),
        };
        for literal in literals {
            let item = builder.item(&literal, CompletionKind::Value, 0);
            builder.push(item);
        }
        let end = if token.end > token.start + 1 && offset < token.end {
            token.end - 1
        } else {
            offset
        };
        return Some(Completions {
            items: builder.items,
            start: token.start + 1,
            end: end.max(token.start + 1),
            context: "string",
        });
    };
    let index = call
        .arg_spans
        .iter()
        .position(|span| span.encloses(token))?;
    let env = workspace.env().clone();
    let tree = workspace.tree().clone();
    let function = match analysis.store.get(call.callee) {
        Type::Function(function) => Some(function.clone()),
        Type::Intersection(parts) => parts
            .iter()
            .find_map(|part| analysis.store.function_arc(*part)),
        _ => None,
    };
    let mut builder = Builder {
        workspace,
        analysis,
        items: Vec::new(),
        seen: HashSet::new(),
    };
    let magic = function.as_ref().and_then(|function| function.magic);
    match (magic, index) {
        (Some(Magic::GetService | Magic::FindService), 0) => {
            for class in env.classes.iter().filter(|class| class.service) {
                let mut item = builder.item(&class.name, CompletionKind::Service, 0);
                item.class = Some(class.name.clone());
                item.documentation = doc_text(class.doc.as_deref());
                builder.push(item);
            }
        }
        (Some(Magic::InstanceNew), 0) => {
            for class in env.classes.iter().filter(|class| class.creatable) {
                let mut item = builder.item(&class.name, CompletionKind::Class, 0);
                item.class = Some(class.name.clone());
                item.documentation = doc_text(class.doc.as_deref());
                builder.push(item);
            }
        }
        (
            Some(
                Magic::IsA
                | Magic::FindFirstChildOfClass
                | Magic::FindFirstChildWhichIsA
                | Magic::FindFirstAncestorOfClass
                | Magic::FindFirstAncestorWhichIsA,
            ),
            0,
        ) => {
            for class in env
                .classes
                .iter()
                .filter(|class| class.kind == ClassKind::Instance)
            {
                let mut item = builder.item(&class.name, CompletionKind::Class, 0);
                item.class = Some(class.name.clone());
                builder.push(item);
            }
        }
        (Some(Magic::FindFirstChild | Magic::WaitForChild), 0) => {
            if let Some(Type::Instance(node)) = call.object.map(|object| analysis.store.get(object))
            {
                for child in tree.children(*node) {
                    if let Some(entry) = tree.get(*child) {
                        let mut item = builder.item(&entry.name, CompletionKind::Child, 0);
                        item.detail = Some(entry.class.clone());
                        item.class = Some(entry.class.clone());
                        builder.push(item);
                    }
                }
            }
        }
        (Some(Magic::Require), 0) => {
            for name in workspace.package_names() {
                let mut item = builder.item(name, CompletionKind::Module, 0);
                item.detail = Some("package".to_owned());
                builder.push(item);
            }
        }
        (Some(Magic::FindFirstAncestor), 0) => {
            if let Some(Type::Instance(node)) = call.object.map(|object| analysis.store.get(object))
            {
                let mut at = tree.get(*node).and_then(|entry| entry.parent);
                while let Some(id) = at {
                    let Some(entry) = tree.get(id) else { break };
                    let mut item = builder.item(&entry.name, CompletionKind::Child, 0);
                    item.class = Some(entry.class.clone());
                    builder.push(item);
                    at = entry.parent;
                }
            }
        }
        _ => {
            let skip = usize::from(call.method);
            let mut literals = Vec::new();
            if let Some(param) = function
                .as_ref()
                .and_then(|function| function.params.get(index + skip))
            {
                collect_literals(&analysis.store, param.ty, &mut literals, 0);
            }
            if literals.is_empty()
                && let Some(expected) = expected_type(analysis, offset)
            {
                collect_literals(&analysis.store, expected, &mut literals, 0);
            }
            for literal in literals {
                let item = builder.item(&literal, CompletionKind::Value, 0);
                builder.push(item);
            }
        }
    }
    if builder.items.is_empty() {
        return None;
    }
    let mut items = builder.items;
    items.sort_by(|a, b| a.sort.cmp(&b.sort));
    let end = if token.end > token.start + 1 && offset < token.end {
        token.end - 1
    } else {
        offset
    };
    Some(Completions {
        items,
        start: token.start + 1,
        end: end.max(token.start + 1),
        context: "string",
    })
}

fn collect_literals(store: &TypeStore, ty: TypeId, out: &mut Vec<String>, depth: u32) {
    if depth > 6 {
        return;
    }
    match store.get(ty) {
        Type::StringLiteral(text) => out.push(text.clone()),
        Type::Union(parts) => {
            for &part in parts.iter() {
                collect_literals(store, part, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn table_key_class(
    analysis: &Analysis,
    workspace: &Workspace,
    source: &str,
    previous: Option<crate::lexer::Token>,
    offset: u32,
) -> Option<(ClassId, &'static [&'static str])> {
    use crate::lexer::TokenKind;
    if !matches!(
        previous.map(|token| token.kind),
        Some(TokenKind::LeftBrace | TokenKind::Comma)
    ) {
        return None;
    }
    let env = workspace.env();
    let call = analysis
        .calls
        .iter()
        .filter(|call| call.args_span.start < offset && offset <= call.args_span.end)
        .min_by_key(|call| call.args_span.len())?;
    let text = |index: usize| -> Option<&str> {
        let span = call.arg_spans.get(index)?;
        source
            .get(span.start as usize..span.end as usize)
            .map(str::trim)
    };
    let inside = |index: usize| {
        call.arg_spans
            .get(index)
            .is_some_and(|span| span.start < offset && offset <= span.end)
    };
    let handle = |name: &str| {
        env.class_named(name).filter(|class| {
            env.member(*class, "Kind").is_some() && env.member(*class, "Object").is_some()
        })
    };
    const PARENT: &[&str] = &["Parent"];
    const RECIPE: &[&str] = &[
        "Parent",
        "Physics",
        "Size",
        "Color",
        "Material",
        "Transparency",
    ];
    let callee_is_component = matches!(
        analysis.store.get(call.callee),
        Type::Class(class) if env.class(*class).name == "Component"
    ) || analysis
        .store
        .function_ref(call.callee)
        .is_some_and(|function| function.magic == Some(crate::types::Magic::ComponentSpec));
    match call.name.as_str() {
        "AddComponent" if call.method && inside(1) => Some((handle(text(0)?)?, &[])),
        "new" if inside(1) => {
            let class = text(0)?.trim_matches(|c| c == '"' || c == '\'');
            Some((env.class_named(class)?, PARENT))
        }
        "new"
            if inside(0) && call.callee_magic(analysis) == Some(crate::types::Magic::ObjectNew) =>
        {
            Some((env.class_named("Object")?, PARENT))
        }
        _ if inside(0)
            && call.callee_magic(analysis) == Some(crate::types::Magic::ObjectRecipe) =>
        {
            Some((env.class_named("Object")?, RECIPE))
        }
        name if inside(0) && callee_is_component => Some((handle(name)?, &[])),
        _ => None,
    }
}
