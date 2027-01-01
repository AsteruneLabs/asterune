use std::collections::BTreeMap;
use std::sync::Arc;

use crate::ast::{DeclId, ExprId};
use crate::parser::Parsed;
use crate::text::Span;
use crate::types::{ClassId, DocId, Location, NodeId, TypeId, TypeStore, UNKNOWN};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum DeclKind {
    Local,
    Parameter,
    SelfParameter,
    LocalFunction,
    LoopVariable,
    TypeAlias,
    Generic,
}

#[derive(Clone, Debug)]
pub struct DeclInfo {
    pub name: String,
    pub span: Span,
    pub kind: DeclKind,
    pub ty: TypeId,
    pub doc: Option<Arc<str>>,
    pub scope_end: u32,
    pub references: Vec<Span>,
    pub reassigned: bool,
    pub annotated: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Resolved {
    Local(DeclId),
    Global(String),
    Type(DeclId),
    BuiltinType(String),
}

#[derive(Clone, Debug)]
pub struct NameRef {
    pub span: Span,
    pub resolved: Resolved,
    pub ty: TypeId,
    pub write: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MemberOwner {
    Class(ClassId),
    Instance(NodeId),
    Child(NodeId),
    Table(TypeId),
    Unknown,
}

#[derive(Clone, Debug)]
pub struct MemberRef {
    pub span: Span,
    pub name: String,
    pub object: TypeId,
    pub object_span: Span,
    pub owner: MemberOwner,
    pub ty: TypeId,
    pub def: Option<Location>,
    pub method_call: bool,
    pub write: bool,
}

#[derive(Clone, Debug)]
pub struct CallInfo {
    pub expr: ExprId,
    pub args_span: Span,
    pub arg_spans: Vec<Span>,
    pub callee: TypeId,
    pub method: bool,
    pub name: String,
    pub object: Option<TypeId>,
}

impl CallInfo {
    pub fn callee_magic(&self, analysis: &Analysis) -> Option<crate::types::Magic> {
        analysis
            .store
            .function_ref(self.callee)
            .and_then(|function| function.magic)
    }
}

#[derive(Clone, Debug)]
pub struct ScopeRecord {
    pub span: Span,
    pub parent: Option<usize>,
    pub names: Vec<(String, DeclId, u32)>,
    pub function: Option<FunctionScope>,
}

#[derive(Clone, Debug)]
pub struct FunctionScope {
    pub vararg: bool,
    pub returns: Option<TypeId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Information => "info",
            Severity::Hint => "hint",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum DiagnosticTag {
    Unnecessary,
    Deprecated,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub span: Span,
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub tag: Option<DiagnosticTag>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Default)]
pub enum Mode {
    NoCheck,
    #[default]
    NonStrict,
    Strict,
}

impl Mode {
    pub fn of(source: &str) -> Mode {
        for line in source.lines().take(20) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match line {
                "--!strict" => return Mode::Strict,
                "--!nonstrict" => return Mode::NonStrict,
                "--!nocheck" => return Mode::NoCheck,
                _ if line.starts_with("--") => continue,
                _ => break,
            }
        }
        Mode::NonStrict
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::NoCheck => "nocheck",
            Mode::NonStrict => "nonstrict",
            Mode::Strict => "strict",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Analysis {
    pub doc: DocId,
    pub source: Arc<str>,
    pub parsed: Arc<Parsed>,
    pub store: TypeStore,
    pub mode: Mode,
    pub expr_types: Vec<TypeId>,
    pub decls: Vec<DeclInfo>,
    pub names: Vec<NameRef>,
    pub members: Vec<MemberRef>,
    pub scopes: Vec<ScopeRecord>,
    pub diagnostics: Vec<Diagnostic>,
    pub returns: TypeId,
    pub exported_types: BTreeMap<String, crate::env::AliasDef>,
    pub assigned_globals: BTreeMap<String, (TypeId, Span)>,
    pub script: Option<NodeId>,
    pub calls: Vec<CallInfo>,
    pub module_types: std::collections::HashMap<DeclId, BTreeMap<String, crate::env::AliasDef>>,
}

impl Analysis {
    pub fn expr_type(&self, id: ExprId) -> TypeId {
        self.expr_types
            .get(id.0 as usize)
            .copied()
            .unwrap_or(UNKNOWN)
    }

    pub fn name_at(&self, offset: u32) -> Option<&NameRef> {
        self.names
            .iter()
            .filter(|name| name.span.touches(offset))
            .min_by_key(|name| name.span.len())
    }

    pub fn member_at(&self, offset: u32) -> Option<&MemberRef> {
        self.members
            .iter()
            .filter(|member| !member.span.is_empty() && member.span.touches(offset))
            .min_by_key(|member| member.span.len())
    }

    pub fn decl_at(&self, offset: u32) -> Option<DeclId> {
        self.decls
            .iter()
            .position(|decl| decl.span.touches(offset) && !decl.span.is_empty())
            .map(|index| DeclId(index as u32))
    }

    pub fn decl(&self, id: DeclId) -> Option<&DeclInfo> {
        self.decls.get(id.0 as usize)
    }

    pub fn visible(&self, offset: u32) -> Vec<(String, DeclId)> {
        let mut innermost: Option<usize> = None;
        for (index, scope) in self.scopes.iter().enumerate() {
            if scope.span.start <= offset && offset <= scope.span.end {
                innermost = match innermost {
                    Some(current) if self.scopes[current].span.len() <= scope.span.len() => {
                        Some(current)
                    }
                    _ => Some(index),
                };
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        let mut at = innermost;
        while let Some(index) = at {
            let scope = &self.scopes[index];
            for (name, decl, from) in scope.names.iter().rev() {
                if *from <= offset && seen.insert(name.clone()) {
                    out.push((name.clone(), *decl));
                }
            }
            at = scope.parent;
        }
        out
    }
}
