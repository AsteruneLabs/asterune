pub mod completion;
pub mod folding;
pub mod highlight;
pub mod hover;
pub mod navigation;
pub mod signature;
pub mod symbols;

use serde::Serialize;

use crate::analysis::Analysis;
use crate::check;
use crate::lexer::{CommentKind, Token, TokenKind};
use crate::text::Span;
use crate::types::{DocId, Location};
use crate::workspace::Workspace;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    Source { doc: u32, start: u32, end: u32 },
    Builtin { file: String, start: u32, end: u32 },
    Instance { id: u64 },
}

impl Target {
    pub fn from_location(workspace: &Workspace, location: Location) -> Target {
        if location.doc.is_builtin() {
            let file = workspace
                .env()
                .file(location.doc)
                .map(|file| file.name.clone())
                .unwrap_or_default();
            return Target::Builtin {
                file,
                start: location.span.start,
                end: location.span.end,
            };
        }
        Target::Source {
            doc: location.doc.0,
            start: location.span.start,
            end: location.span.end,
        }
    }

    pub fn source(doc: DocId, span: Span) -> Target {
        Target::Source {
            doc: doc.0,
            start: span.start,
            end: span.end,
        }
    }
}

pub(crate) fn token_before(tokens: &[Token], offset: u32) -> Option<(usize, Token)> {
    let index = tokens.partition_point(|token| token.span.start < offset);
    if index == 0 {
        return None;
    }
    let token = tokens[index - 1];
    (token.kind != TokenKind::Eof).then_some((index - 1, token))
}

pub(crate) fn in_comment(analysis: &Analysis, offset: u32) -> bool {
    analysis.parsed.comments.iter().any(|comment| {
        comment.span.start < offset
            && (offset < comment.span.end
                || (offset == comment.span.end
                    && matches!(comment.kind, CommentKind::Line | CommentKind::Doc)))
    })
}

pub(crate) fn word_start(source: &str, offset: u32) -> u32 {
    let bytes = source.as_bytes();
    let mut at = offset as usize;
    while at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_') {
        at -= 1;
    }
    at as u32
}

pub(crate) fn word_at(source: &str, offset: u32) -> Option<Span> {
    let bytes = source.as_bytes();
    let start = word_start(source, offset);
    let mut end = offset as usize;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    (end as u32 > start).then(|| Span::new(start, end as u32))
}

pub(crate) fn doc_text(doc: Option<&str>) -> Option<String> {
    check::doc_text(doc)
}

#[cfg(test)]
mod tests;
