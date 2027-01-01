use serde::Serialize;

use super::*;
use crate::analysis::{DeclInfo, DeclKind, MemberOwner, MemberRef, NameRef, Resolved};
use crate::check::parse_tags;
use crate::display::{display, display_expanded, signature};
use crate::lexer;
use crate::lexer::TokenKind;
use crate::types::*;
use crate::workspace::Workspace;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hover {
    pub start: u32,
    pub end: u32,
    pub kind: &'static str,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

struct Context<'a> {
    workspace: &'a Workspace,
    analysis: &'a Analysis,
}

impl Context<'_> {
    fn show(&self, ty: TypeId) -> String {
        display(
            &self.analysis.store,
            self.workspace.env(),
            self.workspace.tree(),
            ty,
        )
    }

    fn function(&self, ty: TypeId) -> Option<std::sync::Arc<FunctionType>> {
        match self.analysis.store.get(ty) {
            Type::Function(function) => Some(function.clone()),
            Type::Intersection(parts) => parts
                .iter()
                .find_map(|part| self.analysis.store.function_arc(*part)),
            _ => None,
        }
    }

    fn signature(&self, name: &str, ty: TypeId, skip_self: bool) -> Option<String> {
        let function = self.function(ty)?;
        Some(signature(
            &self.analysis.store,
            self.workspace.env(),
            self.workspace.tree(),
            name,
            &function,
            skip_self,
        ))
    }
}

fn tags_of(doc: Option<&str>) -> (Option<String>, Vec<String>) {
    let tags = parse_tags(doc);
    let mut chips = Vec::new();
    if tags.read_only {
        chips.push("read-only".to_owned());
    }
    if let Some(replacement) = &tags.deprecated {
        chips.push(if replacement.is_empty() {
            "deprecated".to_owned()
        } else {
            format!("deprecated: use {replacement}")
        });
    }
    if let Some(security) = tags.security {
        chips.push(format!("{security} only"));
    }
    if let Some(safety) = tags.thread_safety
        && safety != "Unsafe"
    {
        chips.push(safety);
    }
    if let Some(default) = tags.default {
        chips.push(format!("default {default}"));
    }
    (tags.text.map(|text| text.to_string()), chips)
}

pub fn hover(workspace: &Workspace, doc: DocId, offset: u32) -> Option<Hover> {
    let analysis = workspace.analysis(doc)?;
    let context = Context {
        workspace,
        analysis: &analysis,
    };
    if in_comment(&analysis, offset) {
        return None;
    }
    if let Some(hover) = string_hover(&context, offset) {
        return Some(hover);
    }
    let member = analysis
        .member_at(offset)
        .filter(|member| !member.name.is_empty());
    let name = analysis.name_at(offset);
    match (member, name) {
        (Some(member), Some(name)) if name.span.len() < member.span.len() => {
            name_hover(&context, name)
        }
        (Some(member), _) => member_hover(&context, member),
        (None, Some(name)) => name_hover(&context, name),
        (None, None) => decl_hover(&context, offset),
    }
}

fn decl_hover(context: &Context, offset: u32) -> Option<Hover> {
    let decl = context.analysis.decl_at(offset)?;
    let info = context.analysis.decl(decl)?;
    Some(describe_decl(context, info, info.span))
}

fn describe_decl(context: &Context, info: &DeclInfo, span: Span) -> Hover {
    let (documentation, tags) = tags_of(info.doc.as_deref());
    let (kind, code) = match info.kind {
        DeclKind::TypeAlias => (
            "type",
            format!(
                "type {} = {}",
                info.name,
                display_expanded(
                    &context.analysis.store,
                    context.workspace.env(),
                    context.workspace.tree(),
                    info.ty
                )
            ),
        ),
        DeclKind::Parameter | DeclKind::SelfParameter => (
            "parameter",
            format!("(parameter) {}: {}", info.name, context.show(info.ty)),
        ),
        DeclKind::Generic => ("type", format!("(generic) {}", info.name)),
        _ => match context.signature(&info.name, info.ty, false) {
            Some(signature) => ("function", format!("function {signature}")),
            None => {
                let ty = match context.analysis.store.get(info.ty) {
                    Type::Table(_) => display_expanded(
                        &context.analysis.store,
                        context.workspace.env(),
                        context.workspace.tree(),
                        info.ty,
                    ),
                    _ => context.show(info.ty),
                };
                ("local", format!("local {}: {ty}", info.name))
            }
        },
    };
    Hover {
        start: span.start,
        end: span.end,
        kind,
        code,
        documentation,
        tags,
        path: instance_path(context, info.ty),
    }
}

fn instance_path(context: &Context, ty: TypeId) -> Option<String> {
    match context.analysis.store.get(ty) {
        Type::Instance(node) => Some(context.workspace.tree().path(*node)),
        Type::Union(parts) => parts.iter().find_map(|part| instance_path(context, *part)),
        _ => None,
    }
}

fn name_hover(context: &Context, name: &NameRef) -> Option<Hover> {
    let analysis = context.analysis;
    match &name.resolved {
        Resolved::Local(decl) | Resolved::Type(decl) => {
            let info = analysis.decl(*decl)?;
            let mut hover = describe_decl(context, info, name.span);
            if matches!(
                info.kind,
                DeclKind::Local | DeclKind::Parameter | DeclKind::LoopVariable
            ) && name.ty != info.ty
                && context.function(info.ty).is_none()
            {
                let label = if info.kind == DeclKind::Parameter {
                    "(parameter) "
                } else {
                    "local "
                };
                hover.code = format!("{label}{}: {}", info.name, context.show(name.ty));
                hover.path = instance_path(context, name.ty).or(hover.path);
            }
            Some(hover)
        }
        Resolved::Global(global) => {
            let env = context.workspace.env();
            let (documentation, mut tags) = env
                .globals
                .get(global)
                .map(|definition| tags_of(definition.doc.as_deref()))
                .unwrap_or((None, Vec::new()));
            if analysis.assigned_globals.contains_key(global) {
                tags.push("global of this script".to_owned());
            }
            let ty = name.ty;
            let (kind, code) = match context.signature(global, ty, false) {
                Some(signature) => ("function", format!("function {signature}")),
                None => (
                    "global",
                    format!(
                        "{global}: {}",
                        match analysis.store.get(ty) {
                            Type::Table(_) =>
                                display_expanded(&analysis.store, env, context.workspace.tree(), ty),
                            _ => context.show(ty),
                        }
                    ),
                ),
            };
            Some(Hover {
                start: name.span.start,
                end: name.span.end,
                kind,
                code,
                documentation,
                tags,
                path: instance_path(context, ty),
            })
        }
        Resolved::BuiltinType(type_name) => {
            let env = context.workspace.env();
            let (documentation, code) = match env.class_named(type_name) {
                Some(class) => (
                    tags_of(env.class(class).doc.as_deref()).0,
                    match &env.class(class).superclass {
                        Some(parent) => {
                            format!("class {type_name} extends {}", env.class(*parent).name)
                        }
                        None => format!("class {type_name}"),
                    },
                ),
                None => (
                    env.aliases
                        .get(type_name)
                        .and_then(|alias| tags_of(alias.doc.as_deref()).0),
                    format!("type {type_name}"),
                ),
            };
            Some(Hover {
                start: name.span.start,
                end: name.span.end,
                kind: "type",
                code,
                documentation,
                tags: Vec::new(),
                path: None,
            })
        }
    }
}

fn member_hover(context: &Context, member: &MemberRef) -> Option<Hover> {
    let analysis = context.analysis;
    let env = context.workspace.env();
    let tree = context.workspace.tree();
    let hover = |kind: &'static str,
                 code: String,
                 documentation: Option<String>,
                 tags: Vec<String>,
                 path: Option<String>| Hover {
        start: member.span.start,
        end: member.span.end,
        kind,
        code,
        documentation,
        tags,
        path,
    };
    match &member.owner {
        MemberOwner::Class(class) => {
            let (_, found) = env.member(*class, &member.name)?;
            let (documentation, mut tags) = tags_of(found.doc.as_deref());
            let object = match analysis.store.get(member.object) {
                Type::Class(_) | Type::Instance(_) => member.object,
                _ => env.class_type(*class),
            };
            let owner = crate::display::display(&analysis.store, env, tree, object);
            let declared =
                crate::display::display(&analysis.store, env, tree, env.class_type(*class));
            if declared != owner && env.class(*class).kind == ClassKind::Instance {
                tags.push(format!("from {declared}"));
            }
            if let Some(category) = &found.category {
                tags.push(category.clone());
            }
            let (kind, code) = match found.kind {
                MemberKind::Method => (
                    "method",
                    format!(
                        "function {owner}:{}",
                        context
                            .signature(&member.name, found.ty, true)
                            .unwrap_or_else(|| format!("{}()", member.name))
                    ),
                ),
                MemberKind::Event => (
                    "event",
                    match crate::display::event_parameters(&analysis.store, env, tree, found.ty) {
                        Some(params) => format!("event {owner}.{}({params})", member.name),
                        None => {
                            format!("event {owner}.{}: {}", member.name, context.show(found.ty))
                        }
                    },
                ),
                MemberKind::Callback => (
                    "callback",
                    format!(
                        "callback {owner}.{}: {}",
                        member.name,
                        context.show(found.ty)
                    ),
                ),
                _ if env.class(*class).kind == ClassKind::EnumType => {
                    let value = found
                        .doc
                        .as_deref()
                        .and_then(|doc| doc.trim().strip_prefix("= "))
                        .map(str::to_owned);
                    if let Some(value) = value {
                        tags.push(format!("value {value}"));
                    }
                    (
                        "enum",
                        format!("{owner}.{}", member.name)
                            .replace("typeof(", "")
                            .replace(')', ""),
                    )
                }
                _ => (
                    "property",
                    format!("{owner}.{}: {}", member.name, context.show(member.ty)),
                ),
            };
            let documentation = if env.class(*class).kind == ClassKind::EnumType {
                None
            } else {
                documentation
            };
            Some(hover(
                kind,
                code,
                documentation,
                tags,
                instance_path(context, member.ty),
            ))
        }
        MemberOwner::Child(node) => {
            let entry = tree.get(*node)?;
            Some(hover(
                "child",
                format!("{}: {}", member.name, entry.class),
                None,
                Vec::new(),
                Some(tree.path(*node)),
            ))
        }
        MemberOwner::Instance(_) => Some(hover(
            "property",
            format!("{}: {}", member.name, context.show(member.ty)),
            None,
            Vec::new(),
            instance_path(context, member.ty),
        )),
        MemberOwner::Table(_) | MemberOwner::Unknown => {
            let doc = table_prop_doc(context, member);
            let (documentation, tags) = tags_of(doc.as_deref());
            let owner = member_owner_name(context, member);
            let separator = if member.method_call { ":" } else { "." };
            let code = match context.signature(&member.name, member.ty, member.method_call) {
                Some(signature) => format!("function {owner}{separator}{signature}"),
                None => format!(
                    "{owner}{separator}{}: {}",
                    member.name,
                    context.show(member.ty)
                ),
            };
            let kind = if context.function(member.ty).is_some() {
                if member.method_call {
                    "method"
                } else {
                    "function"
                }
            } else {
                "field"
            };
            Some(hover(
                kind,
                code.trim_start_matches(['.', ':']).to_owned(),
                documentation,
                tags,
                instance_path(context, member.ty),
            ))
        }
    }
}

fn member_owner_name(context: &Context, member: &MemberRef) -> String {
    if member.method_call
        && matches!(
            context.analysis.store.get(member.object),
            Type::String | Type::StringLiteral(_)
        )
    {
        return "string".to_owned();
    }
    if member.object_span.is_empty() {
        return String::new();
    }
    let text = &context.analysis.source[member.object_span.range()];
    if text.len() <= 32 && !text.contains('\n') {
        text.to_owned()
    } else {
        context.show(member.object)
    }
}

fn table_prop_doc(context: &Context, member: &MemberRef) -> Option<String> {
    let MemberOwner::Table(table) = &member.owner else {
        return None;
    };
    let mut at = Some(*table);
    for _ in 0..8 {
        let table = context.analysis.store.table_ref(at?)?;
        if let Some(prop) = table.props.get(&member.name) {
            return prop.doc.as_deref().map(str::to_owned);
        }
        at = table
            .metatable
            .and_then(|meta| context.analysis.store.table_ref(meta))
            .and_then(|meta| meta.props.get("__index"))
            .map(|prop| prop.ty);
    }
    None
}

fn string_hover(context: &Context, offset: u32) -> Option<Hover> {
    let analysis = context.analysis;
    let (_, token) = token_before(&analysis.parsed.tokens, offset)?;
    if token.kind != TokenKind::String || !token.span.contains(offset) {
        return None;
    }
    let call = analysis
        .calls
        .iter()
        .filter(|call| call.args_span.encloses(token.span))
        .min_by_key(|call| call.args_span.len())?;
    let function = analysis.store.function_ref(call.callee)?;
    let magic = function.magic?;
    let text = lexer::decode_string(&analysis.source[token.span.range()], token.kind);
    let env = context.workspace.env();
    let class = env.class_named(&text)?;
    let definition = env.class(class);
    let kind = match magic {
        Magic::GetService | Magic::FindService => "service",
        Magic::InstanceNew
        | Magic::IsA
        | Magic::FindFirstChildOfClass
        | Magic::FindFirstChildWhichIsA => "class",
        _ => return None,
    };
    let code = match definition.superclass {
        Some(parent) => format!(
            "class {} extends {}",
            definition.name,
            env.class(parent).name
        ),
        None => format!("class {}", definition.name),
    };
    let mut tags = Vec::new();
    if definition.service {
        tags.push("service".to_owned());
    }
    if definition.creatable {
        tags.push("creatable".to_owned());
    }
    Some(Hover {
        start: token.span.start,
        end: token.span.end,
        kind,
        code,
        documentation: tags_of(definition.doc.as_deref()).0,
        tags,
        path: None,
    })
}
