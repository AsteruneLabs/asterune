use serde::Serialize;

use crate::ast::*;
use crate::lexer::CommentKind;
use crate::parser::Parsed;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fold {
    pub start: u32,
    pub end: u32,
    pub kind: &'static str,
}

pub fn folding_ranges(source: &str, parsed: &Parsed) -> Vec<Fold> {
    let lines = &parsed.lines;
    let mut out: Vec<Fold> = Vec::new();
    let mut push = |start: u32, end: u32, kind: &'static str, keep_last: bool| {
        let first = lines.position(start).line;
        let mut last = lines.position(end).line;
        if keep_last && last > first {
            last -= 1;
        }
        if last > first && !out.iter().any(|fold| fold.start == first) {
            out.push(Fold {
                start: first,
                end: last,
                kind,
            });
        }
    };

    struct Walker<'a, F: FnMut(u32, u32, &'static str, bool)> {
        push: &'a mut F,
    }
    impl<F: FnMut(u32, u32, &'static str, bool)> Visitor for Walker<'_, F> {
        fn stat(&mut self, stat: &Stat) -> bool {
            match &stat.kind {
                StatKind::If { .. }
                | StatKind::While { .. }
                | StatKind::Do(_)
                | StatKind::NumericFor { .. }
                | StatKind::GenericFor { .. }
                | StatKind::DeclareClass { .. } => {
                    (self.push)(stat.span.start, stat.span.end, "block", true)
                }
                StatKind::Repeat { body, .. } => {
                    (self.push)(stat.span.start, body.span.end, "block", false)
                }
                _ => {}
            }
            true
        }
        fn function(&mut self, body: &FunctionBody) -> bool {
            (self.push)(body.span.start, body.span.end, "block", true);
            true
        }
        fn expr(&mut self, expr: &Expr) -> bool {
            match &expr.kind {
                ExprKind::Table(_) => (self.push)(expr.span.start, expr.span.end, "table", true),
                ExprKind::Call { args_span, .. } => {
                    (self.push)(args_span.start, args_span.end, "table", true)
                }
                _ => {}
            }
            true
        }
        fn type_expr(&mut self, ty: &TypeExpr) -> bool {
            if matches!(ty.kind, TypeExprKind::Table { .. }) {
                (self.push)(ty.span.start, ty.span.end, "table", true);
            }
            true
        }
    }
    walk_block(&mut Walker { push: &mut push }, &parsed.chunk.block);

    let mut run: Option<(u32, u32)> = None;
    let mut regions: Vec<u32> = Vec::new();
    for comment in &parsed.comments {
        let text = &source[comment.span.range()];
        let line = lines.position(comment.span.start).line;
        if text.starts_with("--#region") {
            regions.push(line);
            continue;
        }
        if text.starts_with("--#endregion") {
            if let Some(start) = regions.pop() {
                push(lines.line_start(start), comment.span.end, "region", false);
            }
            continue;
        }
        match comment.kind {
            CommentKind::Block | CommentKind::DocBlock => {
                push(comment.span.start, comment.span.end, "comment", false)
            }
            CommentKind::Line | CommentKind::Doc => {
                run = match run {
                    Some((start, end)) if lines.position(end).line + 1 == line => {
                        Some((start, comment.span.end))
                    }
                    Some((start, end)) => {
                        push(start, end, "comment", false);
                        Some((comment.span.start, comment.span.end))
                    }
                    None => Some((comment.span.start, comment.span.end)),
                };
            }
        }
    }
    if let Some((start, end)) = run {
        push(start, end, "comment", false);
    }
    out.sort_by_key(|fold| fold.start);
    out
}
