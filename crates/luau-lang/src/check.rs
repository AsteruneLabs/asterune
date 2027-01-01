mod annotate;
mod composition;
mod definitions;
mod expr;
mod members;
mod refine;
mod stat;
mod unify;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

pub use definitions::{Tags, build_env, parse_tags};

use crate::analysis::*;
use crate::ast::*;
use crate::env::{AliasDef, GlobalEnv};
use crate::fx::{FxHashMap, FxHashSet, hash_str};
use crate::instances::InstanceTree;
use crate::lexer::CommentKind;
use crate::parser::Parsed;
use crate::text::Span;
use crate::types::*;

pub fn doc_text(doc: Option<&str>) -> Option<String> {
    parse_tags(doc).text.map(|text| text.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequireFailure {
    Unknown,
    Missing(String),
    Cycle,
    TooDeep,
}

pub trait ModuleHost {
    fn module(&self, node: NodeId) -> Result<Arc<Analysis>, RequireFailure>;
    fn package(&self, name: &str) -> Result<Arc<Analysis>, RequireFailure>;
    fn closed(&self) -> bool {
        false
    }
}

pub struct NoModules;

impl ModuleHost for NoModules {
    fn module(&self, _node: NodeId) -> Result<Arc<Analysis>, RequireFailure> {
        Err(RequireFailure::Unknown)
    }
    fn package(&self, _name: &str) -> Result<Arc<Analysis>, RequireFailure> {
        Err(RequireFailure::Unknown)
    }
}

#[inline]
fn bloom_bit_128(hash: u64) -> u128 {
    1u128 << ((hash ^ (hash >> 32)) & 127)
}

#[derive(Clone, Default)]
pub(crate) struct Scope {
    locals: Option<Rc<LocalEntry>>,
    paths: Option<Rc<PathEntry>>,
    local_bloom: u128,
    path_bloom: u64,
}

struct LocalEntry {
    hash: u64,
    decl: DeclId,
    refined: Option<TypeId>,
    name: String,
    next: Option<Rc<LocalEntry>>,
}

struct PathEntry {
    decl: DeclId,
    refined: Option<TypeId>,
    path: Rc<str>,
    next: Option<Rc<PathEntry>>,
}

impl Scope {
    #[inline]
    pub(crate) fn has_paths(&self) -> bool {
        self.path_bloom != 0
    }

    #[inline]
    pub(crate) fn has_path_for(&self, decl: DeclId) -> bool {
        (self.path_bloom & (1u64 << (decl.0 & 63))) != 0
    }

    fn push(&self, name: String, decl: DeclId, refined: Option<TypeId>) -> Scope {
        let hash = hash_str(&name);
        Scope {
            locals: Some(Rc::new(LocalEntry {
                hash,
                decl,
                refined,
                name,
                next: self.locals.clone(),
            })),
            paths: self.paths.clone(),
            local_bloom: self.local_bloom | bloom_bit_128(hash),
            path_bloom: self.path_bloom,
        }
    }

    fn push_path(&self, decl: DeclId, path: &str, refined: Option<TypeId>) -> Scope {
        Scope {
            locals: self.locals.clone(),
            paths: Some(Rc::new(PathEntry {
                decl,
                refined,
                path: Rc::from(path),
                next: self.paths.clone(),
            })),
            local_bloom: self.local_bloom,
            path_bloom: self.path_bloom | (1u64 << (decl.0 & 63)),
        }
    }

    fn lookup(&self, name: &str) -> Option<(DeclId, Option<TypeId>)> {
        self.locals.as_ref()?;
        let hash = hash_str(name);
        if (self.local_bloom & bloom_bit_128(hash)) == 0 {
            return None;
        }
        let mut at = &self.locals;
        while let Some(entry) = at {
            if entry.hash == hash && entry.name == name {
                return Some((entry.decl, entry.refined));
            }
            at = &entry.next;
        }
        None
    }

    fn refined(&self, decl: DeclId) -> Option<TypeId> {
        let mut at = &self.locals;
        while let Some(entry) = at {
            if entry.decl == decl {
                return entry.refined;
            }
            at = &entry.next;
        }
        None
    }

    fn path_refined(&self, decl: DeclId, path: &str) -> Option<TypeId> {
        if !self.has_path_for(decl) {
            return None;
        }
        let mut at = &self.paths;
        while let Some(entry) = at {
            if entry.decl == decl {
                let written = &entry.path;
                if written.is_empty() {
                    return None;
                }
                if &**written == path {
                    return entry.refined;
                }
                if entry.refined.is_none()
                    && path.starts_with(&**written)
                    && path.as_bytes().get(written.len()) == Some(&b'.')
                {
                    return None;
                }
            }
            at = &entry.next;
        }
        None
    }
}

#[derive(Clone)]
pub(crate) enum TypeBinding {
    Alias(Rc<AliasDef>),
    Generic(TypeId, Option<DeclId>),
    Pack(GenericId, String, Option<DeclId>),
}

#[derive(Clone, Default)]
pub(crate) struct TypeScope(Option<Rc<TypeEntry>>);

pub(crate) struct TypeEntry {
    name: String,
    binding: TypeBinding,
    next: TypeScope,
}

impl TypeScope {
    fn push(&self, name: String, binding: TypeBinding) -> TypeScope {
        TypeScope(Some(Rc::new(TypeEntry {
            name,
            binding,
            next: self.clone(),
        })))
    }

    fn lookup(&self, name: &str) -> Option<TypeBinding> {
        let mut at = &self.0;
        while let Some(entry) = at {
            if entry.name == name {
                return Some(entry.binding.clone());
            }
            at = &entry.next.0;
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyState {
    Pending,
    Checking,
    Done,
}

struct PendingBody<'a> {
    body: &'a FunctionBody,
    scope: Scope,
    types: TypeScope,
    scope_record: usize,
    function: TypeId,
    self_type: Option<TypeId>,
    state: BodyState,
    expected_returns: Option<Pack>,
}

struct ReturnFrame {
    annotated: Option<Pack>,
    expected: Option<Pack>,
    seen: Vec<Pack>,
    vararg: Option<TypeId>,
}

pub(crate) struct Checker<'a> {
    pub(crate) env: Cow<'a, GlobalEnv>,
    pub(crate) tree: &'a InstanceTree,
    pub(crate) modules: &'a dyn ModuleHost,
    pub(crate) doc: DocId,
    pub(crate) source: &'a str,
    pub(crate) parsed: &'a Parsed,
    pub(crate) store: TypeStore,
    pub(crate) mode: Mode,
    pub(crate) defining: bool,
    pub(crate) script: Option<NodeId>,

    pub(crate) expr_types: Vec<TypeId>,
    pub(crate) decls: Vec<DeclInfo>,
    pub(crate) names: Vec<NameRef>,
    pub(crate) members: Vec<MemberRef>,
    pub(crate) scopes: Vec<ScopeRecord>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) elaborated: FxHashSet<Span>,
    pub(crate) literal_fields: FxHashMap<Span, Vec<(String, Span)>>,
    pub(crate) calls: Vec<CallInfo>,
    pub(crate) assigned_globals: BTreeMap<String, (TypeId, Span)>,
    pub(crate) exported_types: BTreeMap<String, AliasDef>,
    pub(crate) global_names: Option<FxHashSet<String>>,
    pub(crate) module_types: HashMap<DeclId, BTreeMap<String, AliasDef>>,
    pub(crate) unread_modules: FxHashSet<DeclId>,
    pub(crate) imported: FxHashMap<(DocId, TypeId), TypeId>,
    pub(crate) required_exports: FxHashMap<ExprId, BTreeMap<String, AliasDef>>,
    pub(crate) next_generic: u32,
    pub(crate) table_names: FxHashMap<TypeId, String>,
    pub(crate) pending_aliases: FxHashMap<u32, (Rc<AliasDef>, bool)>,
    pub(crate) pending_alias_stats: FxHashMap<TypeId, &'a Stat>,

    pub(crate) assignable_seen: FxHashMap<(TypeId, TypeId), Option<bool>>,
    pub(crate) unify_seen: FxHashSet<(TypeId, TypeId)>,
    pub(crate) sub_memo: FxHashMap<TypeId, TypeId>,
    pub(crate) sub_mentions: FxHashMap<TypeId, bool>,

    pub(crate) scope: Scope,
    pub(crate) writes: Vec<(DeclId, String)>,
    pub(crate) types: TypeScope,
    pub(crate) scope_record: usize,
    bodies: Vec<PendingBody<'a>>,
    returns: Vec<ReturnFrame>,
    pub(crate) self_type: Option<TypeId>,
}

pub fn check(
    env: &GlobalEnv,
    tree: &InstanceTree,
    modules: &dyn ModuleHost,
    doc: DocId,
    source: Arc<str>,
    parsed: Arc<Parsed>,
) -> Analysis {
    let mode = Mode::of(&source);
    let script = tree.node_of_document(doc);
    let (store, results) = {
        let mut checker = Checker::new(
            Cow::Borrowed(env),
            tree,
            modules,
            doc,
            &source,
            &parsed,
            TypeStore::over_with_capacity(
                env.base.clone(),
                parsed.chunk.decl_count as usize * 2 + 16,
            ),
            mode,
            false,
        );
        checker.script = script;
        let returns = checker.check_chunk();
        checker.finish();
        let Checker {
            store,
            expr_types,
            decls,
            names,
            members,
            scopes,
            diagnostics,
            calls,
            assigned_globals,
            exported_types,
            module_types,
            ..
        } = checker;
        (
            store,
            (
                expr_types,
                decls,
                names,
                members,
                scopes,
                diagnostics,
                calls,
                assigned_globals,
                exported_types,
                returns,
                module_types,
            ),
        )
    };
    let (
        expr_types,
        decls,
        names,
        members,
        scopes,
        mut diagnostics,
        calls,
        assigned_globals,
        exported_types,
        returns,
        module_types,
    ) = results;
    for error in &parsed.errors {
        diagnostics.push(Diagnostic {
            span: error.span,
            severity: Severity::Error,
            code: "syntax",
            message: error.message.clone(),
            tag: None,
        });
    }
    if mode == Mode::NoCheck {
        diagnostics.retain(|diagnostic| diagnostic.code == "syntax" || diagnostic.tag.is_some());
    }
    diagnostics.sort_by_key(|diagnostic| (diagnostic.span.start, diagnostic.severity));
    Analysis {
        doc,
        source,
        parsed,
        store,
        mode,
        expr_types,
        decls,
        names,
        members,
        scopes,
        diagnostics,
        returns,
        exported_types,
        assigned_globals,
        script,
        calls,
        module_types,
    }
}

impl<'a> Checker<'a> {
    pub(crate) fn new(
        env: Cow<'a, GlobalEnv>,
        tree: &'a InstanceTree,
        modules: &'a dyn ModuleHost,
        doc: DocId,
        source: &'a str,
        parsed: &'a Parsed,
        store: TypeStore,
        mode: Mode,
        defining: bool,
    ) -> Self {
        let chunk = &parsed.chunk;
        let decls = (0..chunk.decl_count)
            .map(|_| DeclInfo {
                name: String::new(),
                span: Span::default(),
                kind: DeclKind::Local,
                ty: UNKNOWN,
                doc: None,
                scope_end: 0,
                references: Vec::new(),
                reassigned: false,
                annotated: false,
            })
            .collect();
        let next_generic = env.next_generic + (doc.0 % 4096) * 65_536;
        Self {
            env,
            tree,
            modules,
            doc,
            source,
            parsed,
            store,
            mode,
            defining,
            script: None,
            expr_types: vec![UNKNOWN; chunk.expr_count as usize],
            decls,
            names: Vec::with_capacity(chunk.expr_count as usize / 2),
            members: Vec::with_capacity(chunk.expr_count as usize / 3),
            scopes: Vec::with_capacity(chunk.decl_count as usize / 4 + 4),
            diagnostics: Vec::new(),
            elaborated: FxHashSet::default(),
            literal_fields: FxHashMap::default(),
            calls: Vec::with_capacity(chunk.expr_count as usize / 6),
            assigned_globals: BTreeMap::new(),
            exported_types: BTreeMap::new(),
            global_names: None,
            module_types: HashMap::new(),
            unread_modules: FxHashSet::default(),
            imported: FxHashMap::default(),
            required_exports: FxHashMap::default(),
            next_generic,
            table_names: FxHashMap::default(),
            pending_aliases: FxHashMap::default(),
            pending_alias_stats: FxHashMap::default(),
            assignable_seen: FxHashMap::default(),
            unify_seen: FxHashSet::default(),
            sub_memo: FxHashMap::default(),
            sub_mentions: FxHashMap::default(),
            scope: Scope::default(),
            writes: Vec::new(),
            types: TypeScope::default(),
            scope_record: 0,
            bodies: Vec::new(),
            returns: Vec::new(),
            self_type: None,
        }
    }

    fn check_chunk(&mut self) -> TypeId {
        let chunk = &self.parsed.chunk;
        let span = Span::new(0, self.source.len() as u32);
        self.scopes.push(ScopeRecord {
            span,
            parent: None,
            names: Vec::new(),
            function: Some(FunctionScope {
                vararg: true,
                returns: None,
            }),
        });
        self.scope_record = 0;
        self.returns.push(ReturnFrame {
            annotated: None,
            expected: None,
            seen: Vec::new(),
            vararg: Some(ANY),
        });
        self.check_block_inner(&chunk.block);
        self.flush_bodies();
        let frame = self.returns.pop().expect("the chunk's frame");
        let returns = self.merge_returns(frame.seen);
        returns.first()
    }

    fn finish(&mut self) {
        self.flush_bodies();
        if self.defining {
            return;
        }
        for decl in &self.decls {
            if decl.references.is_empty()
                && matches!(decl.kind, DeclKind::Local | DeclKind::LocalFunction)
                && !decl.name.is_empty()
                && !decl.name.starts_with('_')
            {
                let what = if decl.kind == DeclKind::LocalFunction {
                    "Function"
                } else {
                    "Variable"
                };
                self.diagnostics.push(Diagnostic {
                    span: decl.span,
                    severity: Severity::Hint,
                    code: "unused",
                    message: format!(
                        "{what} '{}' is never used; prefix with '_' to silence",
                        decl.name
                    ),
                    tag: Some(DiagnosticTag::Unnecessary),
                });
            }
        }
    }

    fn flush_bodies(&mut self) {
        let mut index = 0;
        while index < self.bodies.len() {
            if self.bodies[index].state == BodyState::Pending {
                self.check_body(BodyRef(index as u32));
            }
            index += 1;
        }
    }

    pub(crate) fn report(
        &mut self,
        span: Span,
        severity: Severity,
        code: &'static str,
        message: String,
    ) {
        if self.defining && code != "unknown-type" {
            return;
        }
        let severity = if self.mode == Mode::Strict
            && severity == Severity::Warning
            && matches!(
                code,
                "unknown-global"
                    | "unknown-member"
                    | "argument-count"
                    | "not-callable"
                    | "read-only"
                    | "optional-access"
            ) {
            Severity::Error
        } else {
            severity
        };
        if self
            .diagnostics
            .iter()
            .any(|existing| existing.span == span && existing.code == code)
        {
            return;
        }
        self.diagnostics.push(Diagnostic {
            span,
            severity,
            code,
            message,
            tag: None,
        });
    }

    pub(crate) fn report_tagged(
        &mut self,
        span: Span,
        code: &'static str,
        message: String,
        tag: DiagnosticTag,
    ) {
        if self.defining {
            return;
        }
        self.diagnostics.push(Diagnostic {
            span,
            severity: Severity::Hint,
            code,
            message,
            tag: Some(tag),
        });
    }

    pub(crate) fn location(&self, span: Span) -> Location {
        Location {
            doc: self.doc,
            span,
        }
    }

    pub(crate) fn open_scope(
        &mut self,
        span: Span,
        function: Option<FunctionScope>,
    ) -> (Scope, TypeScope, usize) {
        let saved = (self.scope.clone(), self.types.clone(), self.scope_record);
        self.scopes.push(ScopeRecord {
            span,
            parent: Some(self.scope_record),
            names: Vec::new(),
            function,
        });
        self.scope_record = self.scopes.len() - 1;
        saved
    }

    pub(crate) fn close_scope(&mut self, saved: (Scope, TypeScope, usize)) {
        self.scope = saved.0;
        self.types = saved.1;
        self.scope_record = saved.2;
    }

    pub(crate) fn declare(
        &mut self,
        binding: &Binding,
        kind: DeclKind,
        ty: TypeId,
        visible_from: u32,
    ) -> DeclId {
        self.declare_name(binding.id, &binding.name, kind, ty, visible_from)
    }

    pub(crate) fn declare_name(
        &mut self,
        id: DeclId,
        name: &Name,
        kind: DeclKind,
        ty: TypeId,
        visible_from: u32,
    ) -> DeclId {
        let scope_end = self.scopes[self.scope_record].span.end;
        if let Some(decl) = self.decls.get_mut(id.0 as usize) {
            decl.name = name.text.clone();
            decl.span = name.span;
            decl.kind = kind;
            decl.ty = ty;
            decl.scope_end = scope_end;
        }
        if !name.is_missing() {
            self.scope = self.scope.push(name.text.clone(), id, None);
            self.scopes[self.scope_record]
                .names
                .push((name.text.clone(), id, visible_from));
        }
        id
    }

    pub(crate) fn declare_generic(
        &mut self,
        generic: &GenericDecl,
        ty: TypeId,
        scope_end: u32,
    ) -> Option<DeclId> {
        if generic.name.is_missing() || self.defining {
            return None;
        }
        let info = self.decls.get_mut(generic.id.0 as usize)?;
        info.name = generic.name.text.clone();
        info.span = generic.name.span;
        info.kind = DeclKind::Generic;
        info.ty = ty;
        info.scope_end = scope_end;
        self.names.push(NameRef {
            span: generic.name.span,
            resolved: Resolved::Type(generic.id),
            ty,
            write: true,
        });
        Some(generic.id)
    }

    pub(crate) fn generic_reference(&mut self, decl: Option<DeclId>, name: &Name) {
        let Some(decl) = decl else { return };
        let Some(info) = self.decls.get_mut(decl.0 as usize) else {
            return;
        };
        info.references.push(name.span);
        let ty = info.ty;
        self.names.push(NameRef {
            span: name.span,
            resolved: Resolved::Type(decl),
            ty,
            write: false,
        });
    }

    pub(crate) fn refine_decl(&mut self, decl: DeclId, ty: TypeId) {
        let name = self.decls[decl.0 as usize].name.clone();
        self.scope = self.scope.push(name, decl, Some(ty));
    }

    pub(crate) fn path_of(&self, expr: &Expr) -> Option<(DeclId, String)> {
        match &expr.kind {
            ExprKind::Member { object, name } if !name.is_missing() => {
                if let ExprKind::Name(root) = &object.kind {
                    let (decl, _) = self.scope.lookup(&root.text)?;
                    return Some((decl, name.text.clone()));
                }
                let (decl, path) = self.path_of(object)?;
                Some((decl, format!("{path}.{}", name.text)))
            }
            ExprKind::Paren(inner) => self.path_of(inner),
            _ => None,
        }
    }

    pub(crate) fn path_refined_member(&self, object: &Expr, name: &Name) -> Option<TypeId> {
        if name.is_missing() || !self.scope.has_paths() {
            return None;
        }
        if let ExprKind::Name(root) = &object.kind {
            let decl = match self.names.last() {
                Some(nr) if nr.span == root.span => match nr.resolved {
                    Resolved::Local(decl) => decl,
                    _ => return None,
                },
                _ => self.scope.lookup(&root.text)?.0,
            };
            if !self.scope.has_path_for(decl) {
                return None;
            }
            return self.scope.path_refined(decl, &name.text);
        }
        let mut cur = object;
        loop {
            match &cur.kind {
                ExprKind::Member {
                    object: inner,
                    name: n,
                } if !n.is_missing() => cur = inner,
                ExprKind::Paren(inner) => cur = inner,
                ExprKind::Name(root) => {
                    let (decl, _) = self.scope.lookup(&root.text)?;
                    if !self.scope.has_path_for(decl) {
                        return None;
                    }
                    break;
                }
                _ => return None,
            }
        }
        let (decl, prefix) = self.path_of(object)?;
        let mut full = String::with_capacity(prefix.len() + 1 + name.text.len());
        full.push_str(&prefix);
        full.push('.');
        full.push_str(&name.text);
        self.scope.path_refined(decl, &full)
    }

    pub(crate) fn refine_path(&mut self, decl: DeclId, path: &str, ty: Option<TypeId>) {
        self.scope = self.scope.push_path(decl, path, ty);
    }

    pub(crate) fn tag_members(&mut self, from: usize, object: Span) {
        for member in &mut self.members[from..] {
            if member.object_span == Span::default() {
                member.object_span = object;
            }
        }
    }

    pub(crate) fn decl_type(&self, decl: DeclId) -> TypeId {
        self.scope
            .refined(decl)
            .unwrap_or(self.decls[decl.0 as usize].ty)
    }

    pub(crate) fn defer_body(
        &mut self,
        body: &'a FunctionBody,
        function: TypeId,
        self_type: Option<TypeId>,
    ) -> BodyRef {
        let reference = BodyRef(self.bodies.len() as u32);
        self.bodies.push(PendingBody {
            body,
            scope: self.scope.clone(),
            types: self.types.clone(),
            scope_record: self.scope_record,
            function,
            self_type,
            state: BodyState::Pending,
            expected_returns: None,
        });

        reference
    }

    pub(crate) fn expect_body_returns(&mut self, reference: BodyRef, returns: Pack) {
        if let Some(pending) = self.bodies.get_mut(reference.0 as usize) {
            pending.expected_returns = Some(returns);
        }
    }

    pub(crate) fn check_body(&mut self, reference: BodyRef) {
        let index = reference.0 as usize;
        let Some(pending) = self.bodies.get(index) else {
            return;
        };
        if pending.state != BodyState::Pending {
            return;
        }
        self.bodies[index].state = BodyState::Checking;
        let body = self.bodies[index].body;
        let function = self.bodies[index].function;
        let saved_scope = std::mem::replace(&mut self.scope, self.bodies[index].scope.clone());
        let saved_types = std::mem::replace(&mut self.types, self.bodies[index].types.clone());
        let saved_record =
            std::mem::replace(&mut self.scope_record, self.bodies[index].scope_record);
        let saved_self = std::mem::replace(&mut self.self_type, self.bodies[index].self_type);

        let expected = self.bodies[index].expected_returns.clone();
        let returns = self.check_function_body(body, function, expected);

        if let Some(signature) = self.store.function_mut(function)
            && !signature.annotated_returns
        {
            signature.returns = returns;
            signature.body = None;
        }
        self.scope = saved_scope;
        self.types = saved_types;
        self.scope_record = saved_record;
        self.self_type = saved_self;
        self.bodies[index].state = BodyState::Done;
    }

    pub(crate) fn body_in_progress(&self, reference: BodyRef) -> bool {
        self.bodies
            .get(reference.0 as usize)
            .is_some_and(|body| body.state == BodyState::Checking)
    }

    fn check_function_body(
        &mut self,
        body: &'a FunctionBody,
        function: TypeId,
        expected: Option<Pack>,
    ) -> Pack {
        let signature = self
            .store
            .function_ref(function)
            .cloned()
            .unwrap_or_default();
        let saved = self.open_scope(
            Span::new(body.params_span.start, body.span.end),
            Some(FunctionScope {
                vararg: body.vararg.is_some(),
                returns: None,
            }),
        );
        for (index, (generic, name)) in signature.generics.iter().enumerate() {
            let ty = self.store.add(Type::Generic(*generic, name.clone()));
            let decl = body
                .generics
                .get(index)
                .filter(|written| written.name.text == *name)
                .map(|written| written.id);
            self.types = self
                .types
                .push(name.clone(), TypeBinding::Generic(ty, decl));
        }
        for (index, (generic, name)) in signature.generic_packs.iter().enumerate() {
            let decl = body
                .packs
                .get(index)
                .filter(|written| written.name.text == *name)
                .map(|written| written.id);
            self.types = self.types.push(
                name.clone(),
                TypeBinding::Pack(*generic, name.clone(), decl),
            );
        }
        let mut params = signature.params.iter();
        if let Some(binding) = &body.self_param {
            let ty = params.next().map(|param| param.ty).unwrap_or(ANY);
            self.declare(binding, DeclKind::SelfParameter, ty, binding.name.span.end);
        }
        for binding in &body.params {
            let ty = params.next().map(|param| param.ty).unwrap_or(ANY);
            let decl = self.declare(binding, DeclKind::Parameter, ty, body.params_span.end);
            self.decls[decl.0 as usize].annotated = binding.annotation.is_some();
        }
        let annotated = signature
            .annotated_returns
            .then(|| signature.returns.clone());
        self.returns.push(ReturnFrame {
            annotated,
            expected,
            seen: Vec::new(),
            vararg: body
                .vararg
                .as_ref()
                .map(|_| signature.vararg.unwrap_or(ANY)),
        });
        self.check_block_inner(&body.body);
        let frame = self.returns.pop().expect("the function's frame");
        self.close_scope(saved);
        if let Some(annotated) = frame.annotated {
            return annotated;
        }
        self.merge_returns(frame.seen)
    }

    fn merge_returns(&mut self, seen: Vec<Pack>) -> Pack {
        if seen.is_empty() {
            return Pack::empty();
        }
        if seen.len() == 1 {
            return seen.into_iter().next().expect("one");
        }
        let longest = seen.iter().map(|pack| pack.head.len()).max().unwrap_or(0);
        let mut head = Vec::with_capacity(longest);
        for index in 0..longest {
            let at: Vec<TypeId> = seen
                .iter()
                .map(|pack| pack.at(index, &mut self.store))
                .collect();
            head.push(self.store.union(at));
        }
        let tail = seen.iter().find_map(|pack| pack.tail.clone());
        Pack { head, tail }
    }

    pub(crate) fn record_return(&mut self, pack: Pack) {
        if let Some(frame) = self.returns.last_mut() {
            frame.seen.push(pack);
        }
    }

    pub(crate) fn annotated_returns(&self) -> Option<Pack> {
        self.returns
            .last()
            .and_then(|frame| frame.annotated.clone())
    }

    pub(crate) fn expected_returns(&self) -> Option<Pack> {
        self.returns.last().and_then(|frame| frame.expected.clone())
    }

    pub(crate) fn vararg_type(&self) -> Option<TypeId> {
        self.returns.last().and_then(|frame| frame.vararg)
    }

    pub(crate) fn is_assigned_global_name(&mut self, name: &str) -> bool {
        let names = self
            .global_names
            .get_or_insert_with(|| collect_global_assignments(&self.parsed.chunk.block));
        names.contains(name)
    }

    pub(crate) fn doc_before(&self, at: u32) -> Option<Arc<str>> {
        let comments = &self.parsed.comments;
        if comments.is_empty() {
            return None;
        }
        let index = comments.partition_point(|comment| comment.span.end <= at);
        let mut lines: Vec<String> = Vec::new();
        let mut boundary = at;
        let mut cursor = index;
        while cursor > 0 {
            let comment = comments[cursor - 1];
            let between = &self.source.as_bytes()[comment.span.end as usize..boundary as usize];
            let mut newlines = 0u32;
            let mut only_ws = true;
            for &b in between {
                if b == b'\n' {
                    newlines += 1;
                    if newlines > 1 {
                        only_ws = false;
                        break;
                    }
                } else if !matches!(b, b' ' | b'\t' | b'\r' | 0x0B | 0x0C) {
                    only_ws = false;
                    break;
                }
            }
            if !only_ws {
                break;
            }
            let text = &self.source[comment.span.range()];
            let cleaned = match comment.kind {
                CommentKind::Line | CommentKind::Doc => {
                    let body = text.trim_start_matches('-');
                    body.strip_prefix(' ').unwrap_or(body).to_owned()
                }
                CommentKind::Block | CommentKind::DocBlock => {
                    let body = text.trim_start_matches("--");
                    let open = body.find('[').map(|at| {
                        let rest = &body[at + 1..];
                        at + 1 + rest.find('[').map(|next| next + 1).unwrap_or(0)
                    });
                    let body = &body[open.unwrap_or(0)..];
                    let close = body
                        .rfind(']')
                        .and_then(|at| body[..at].rfind(']'))
                        .unwrap_or(body.len());
                    dedent(&body[..close])
                }
            };
            lines.push(cleaned);
            boundary = comment.span.start;
            cursor -= 1;
            if matches!(comment.kind, CommentKind::Block | CommentKind::DocBlock) {
                break;
            }
        }
        if lines.is_empty() {
            return None;
        }
        lines.reverse();
        let text = lines.join("\n").trim().to_owned();
        if text.is_empty() || text.starts_with("!") {
            return None;
        }
        Some(Arc::from(text))
    }
}

fn dedent(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| line.get(indent..).unwrap_or(line.trim_start()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn collect_global_assignments(block: &Block) -> FxHashSet<String> {
    struct Collect(FxHashSet<String>);
    impl Visitor for Collect {
        fn stat(&mut self, stat: &Stat) -> bool {
            match &stat.kind {
                StatKind::Assign { targets, .. } => {
                    for target in targets {
                        if let ExprKind::Name(name) = &target.kind {
                            self.0.insert(name.text.clone());
                        }
                    }
                }
                StatKind::Function { path, .. } if path.len() == 1 => {
                    self.0.insert(path[0].text.clone());
                }
                _ => {}
            }
            true
        }
    }
    let mut collect = Collect(FxHashSet::default());
    walk_block(&mut collect, block);
    collect.0
}

#[cfg(test)]
mod soundness_tests;
#[cfg(test)]
mod tests;
