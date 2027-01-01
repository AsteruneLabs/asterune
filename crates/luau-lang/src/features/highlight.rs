use std::collections::HashMap;

use serde::Serialize;

use super::*;
use crate::analysis::{DeclKind, DiagnosticTag, MemberOwner, Resolved};
use crate::lexer::{CommentKind, Token, TokenKind};
use crate::types::*;
use crate::workspace::Workspace;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HighlightKind {
    Keyword,
    Literal,
    Operator,
    Punctuation,
    Number,
    String,
    Comment,
    DocComment,
    Local,
    Parameter,
    SelfName,
    Function,
    Global,
    Library,
    Property,
    Method,
    Event,
    Field,
    Type,
    Class,
    EnumItem,
    Child,
    Constant,
    Unresolved,
    Plain,
}

pub const DECLARATION: u8 = 1;
pub const DEPRECATED: u8 = 2;
pub const READONLY: u8 = 4;
pub const UNUSED: u8 = 8;
pub const WRITE: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Highlight {
    pub start: u32,
    pub end: u32,
    pub kind: HighlightKind,
    pub modifiers: u8,
}

fn is_constant(name: &str) -> bool {
    name.len() > 1
        && name.bytes().any(|byte| byte.is_ascii_uppercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn is_function(analysis: &Analysis, ty: TypeId) -> bool {
    match analysis.store.get(ty) {
        Type::Function(_) => true,
        Type::Intersection(parts) => parts
            .iter()
            .all(|part| analysis.store.function_ref(*part).is_some()),
        _ => false,
    }
}

pub fn highlights(workspace: &Workspace, doc: DocId) -> Vec<Highlight> {
    match workspace.analysis(doc) {
        Some(analysis) => classify(workspace, &analysis),
        None => Vec::new(),
    }
}

fn classify(workspace: &Workspace, analysis: &Analysis) -> Vec<Highlight> {
    let env = workspace.env();
    let mut names: HashMap<u32, (HighlightKind, u8)> = HashMap::new();
    let unused: std::collections::HashSet<u32> = analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.tag == Some(DiagnosticTag::Unnecessary))
        .map(|diagnostic| diagnostic.span.start)
        .collect();
    let deprecated: std::collections::HashSet<u32> = analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.tag == Some(DiagnosticTag::Deprecated))
        .map(|diagnostic| diagnostic.span.start)
        .collect();
    let decl_kind = |kind: DeclKind, name: &str, ty: TypeId| match kind {
        DeclKind::Parameter => HighlightKind::Parameter,
        DeclKind::SelfParameter => HighlightKind::SelfName,
        DeclKind::TypeAlias | DeclKind::Generic => HighlightKind::Type,
        DeclKind::LocalFunction => HighlightKind::Function,
        _ if name == "self" => HighlightKind::SelfName,
        _ if is_function(analysis, ty) => HighlightKind::Function,
        _ if is_constant(name) => HighlightKind::Constant,
        _ => HighlightKind::Local,
    };
    for decl in &analysis.decls {
        if decl.span.is_empty() {
            continue;
        }
        let mut modifiers = DECLARATION;
        if unused.contains(&decl.span.start) {
            modifiers |= UNUSED;
        }
        names.insert(
            decl.span.start,
            (decl_kind(decl.kind, &decl.name, decl.ty), modifiers),
        );
    }
    for name in &analysis.names {
        let kind = match &name.resolved {
            Resolved::Local(decl) => match analysis.decl(*decl) {
                Some(info) => decl_kind(info.kind, &info.name, info.ty),
                None => HighlightKind::Local,
            },
            Resolved::Type(_) => HighlightKind::Type,
            Resolved::BuiltinType(type_name) => {
                if env.class_named(type_name).is_some() {
                    HighlightKind::Class
                } else {
                    HighlightKind::Type
                }
            }
            Resolved::Global(global) => {
                if matches!(analysis.store.get(name.ty), Type::Error)
                    && !analysis.assigned_globals.contains_key(global)
                {
                    HighlightKind::Unresolved
                } else if is_function(analysis, name.ty) {
                    HighlightKind::Function
                } else if env.globals.get(global).is_some_and(|definition| {
                    matches!(analysis.store.get(definition.ty), Type::Table(_))
                }) {
                    HighlightKind::Library
                } else {
                    HighlightKind::Global
                }
            }
        };
        let mut modifiers = if name.write { WRITE } else { 0 };
        if deprecated.contains(&name.span.start) {
            modifiers |= DEPRECATED;
        }
        let entry = names.entry(name.span.start).or_insert((kind, 0));
        entry.1 |= modifiers;
        if entry.1 & DECLARATION == 0 {
            entry.0 = kind;
        }
    }
    for member in &analysis.members {
        if member.name.is_empty() {
            continue;
        }
        let kind = match &member.owner {
            MemberOwner::Child(_) => HighlightKind::Child,
            MemberOwner::Class(class) => match env
                .member(*class, &member.name)
                .map(|(_, found)| found.kind)
            {
                Some(MemberKind::Method) | Some(MemberKind::Function) => HighlightKind::Method,
                Some(MemberKind::Event) => HighlightKind::Event,
                Some(MemberKind::Callback) => HighlightKind::Method,
                _ if env.class(*class).kind == ClassKind::EnumType => HighlightKind::EnumItem,
                _ => HighlightKind::Property,
            },
            _ if is_function(analysis, member.ty) => HighlightKind::Method,
            _ if matches!(analysis.store.get(member.object), Type::Table(_)) => {
                HighlightKind::Field
            }
            _ => HighlightKind::Property,
        };
        let mut modifiers = if member.write { WRITE } else { 0 };
        if deprecated.contains(&member.span.start) {
            modifiers |= DEPRECATED;
        }
        if let MemberOwner::Class(class) = &member.owner
            && env
                .member(*class, &member.name)
                .is_some_and(|(_, found)| found.read_only)
        {
            modifiers |= READONLY;
        }
        names.insert(member.span.start, (kind, modifiers));
    }
    tokens(
        &analysis.source,
        &analysis.parsed.tokens,
        &analysis.parsed.comments,
        Some(&names),
    )
}

fn tokens(
    source: &str,
    tokens: &[Token],
    comments: &[crate::lexer::Comment],
    names: Option<&HashMap<u32, (HighlightKind, u8)>>,
) -> Vec<Highlight> {
    let mut out = Vec::with_capacity(tokens.len() + comments.len());
    for comment in comments {
        out.push(Highlight {
            start: comment.span.start,
            end: comment.span.end,
            kind: if matches!(comment.kind, CommentKind::Doc | CommentKind::DocBlock) {
                HighlightKind::DocComment
            } else {
                HighlightKind::Comment
            },
            modifiers: 0,
        });
    }
    let mut previous: Option<TokenKind> = None;
    for token in tokens {
        let span = token.span;
        let mut push = |start: u32, end: u32, kind: HighlightKind, modifiers: u8| {
            if end > start {
                out.push(Highlight {
                    start,
                    end,
                    kind,
                    modifiers,
                });
            }
        };
        match token.kind {
            TokenKind::Eof => {}
            TokenKind::Name => {
                let text = &source[span.range()];
                let found = names.and_then(|names| names.get(&span.start)).copied();
                let (kind, modifiers) = match found {
                    Some(found) => found,
                    None => {
                        let kind = match text {
                            _ if matches!(previous, Some(TokenKind::Dot)) => {
                                HighlightKind::Property
                            }
                            _ if matches!(previous, Some(TokenKind::Colon)) => {
                                HighlightKind::Method
                            }
                            "self" => HighlightKind::SelfName,
                            "continue" | "type" | "export" | "typeof" | "try" | "opaque" => {
                                HighlightKind::Keyword
                            }
                            _ => HighlightKind::Plain,
                        };
                        (kind, 0)
                    }
                };
                push(span.start, span.end, kind, modifiers);
            }
            TokenKind::Number => push(span.start, span.end, HighlightKind::Number, 0),
            TokenKind::String | TokenKind::LongString | TokenKind::InterpSimple => {
                push(span.start, span.end, HighlightKind::String, 0)
            }
            TokenKind::InterpBegin => {
                push(span.start, span.end - 1, HighlightKind::String, 0);
                push(span.end - 1, span.end, HighlightKind::Punctuation, 0);
            }
            TokenKind::InterpMid => {
                push(span.start, span.start + 1, HighlightKind::Punctuation, 0);
                push(span.start + 1, span.end - 1, HighlightKind::String, 0);
                push(span.end - 1, span.end, HighlightKind::Punctuation, 0);
            }
            TokenKind::InterpEnd => {
                push(span.start, span.start + 1, HighlightKind::Punctuation, 0);
                push(span.start + 1, span.end, HighlightKind::String, 0);
            }
            TokenKind::Nil | TokenKind::True | TokenKind::False => {
                push(span.start, span.end, HighlightKind::Literal, 0)
            }
            TokenKind::And | TokenKind::Or | TokenKind::Not => {
                push(span.start, span.end, HighlightKind::Keyword, 0)
            }
            kind if kind.is_keyword() => push(span.start, span.end, HighlightKind::Keyword, 0),
            TokenKind::LeftParen
            | TokenKind::RightParen
            | TokenKind::LeftBrace
            | TokenKind::RightBrace
            | TokenKind::LeftBracket
            | TokenKind::RightBracket
            | TokenKind::Comma
            | TokenKind::Semicolon
            | TokenKind::Dot
            | TokenKind::Colon
            | TokenKind::DoubleColon => push(span.start, span.end, HighlightKind::Punctuation, 0),
            TokenKind::Error => push(span.start, span.end, HighlightKind::Unresolved, 0),
            _ => push(span.start, span.end, HighlightKind::Operator, 0),
        }
        previous = Some(token.kind);
    }
    out.sort_by_key(|highlight| highlight.start);
    out
}
