use crate::analysis::{Analysis, DeclKind};
use crate::ast::{
    BinaryOp, Expr, ExprKind, Stat, StatKind, TypeExpr, TypeExprKind, Visitor, walk_block,
};
use crate::parser::Parsed;
use crate::text::Span;
use crate::types::Type;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Escape {
    Any,
    Assertion,
    Inferred,
}

impl Escape {
    pub fn code(self) -> &'static str {
        match self {
            Escape::Any => "explicit-any",
            Escape::Assertion => "type-assertion",
            Escape::Inferred => "inferred-any",
        }
    }
}

pub fn escapes(parsed: &Parsed) -> Vec<(Span, Escape)> {
    struct Finder(Vec<(Span, Escape)>);
    impl Visitor for Finder {
        fn expr(&mut self, expr: &Expr) -> bool {
            if let ExprKind::Assertion { .. } = expr.kind {
                self.0.push((expr.span, Escape::Assertion));
            }
            true
        }
        fn type_expr(&mut self, ty: &TypeExpr) -> bool {
            if let TypeExprKind::Reference {
                prefix: None,
                name,
                args,
            } = &ty.kind
                && name.text == "any"
                && args.is_empty()
            {
                self.0.push((ty.span, Escape::Any));
            }
            true
        }
    }
    let mut finder = Finder(Vec::new());
    walk_block(&mut finder, &parsed.chunk.block);
    finder.0.sort_by_key(|(span, _)| span.start);
    finder.0
}

pub fn inferred(analysis: &Analysis) -> Vec<(crate::text::Span, Escape)> {
    let mut found: Vec<(crate::text::Span, Escape)> = analysis
        .decls
        .iter()
        .filter(|decl| {
            !decl.annotated
                && matches!(
                    decl.kind,
                    DeclKind::Local | DeclKind::Parameter | DeclKind::LoopVariable
                )
                && decl.name != "_"
                && matches!(analysis.store.get(decl.ty), Type::Any | Type::Error)
        })
        .map(|decl| (decl.span, Escape::Inferred))
        .collect();
    found.sort_by_key(|(span, _)| span.start);
    found
}

pub fn origin(analysis: &Analysis, at: crate::text::Span) -> Option<String> {
    struct Finder<'a> {
        analysis: &'a Analysis,
        at: crate::text::Span,
        found: Option<Option<String>>,
    }
    impl Visitor for Finder<'_> {
        fn stat(&mut self, stat: &Stat) -> bool {
            let (values, index, iterated) = match &stat.kind {
                StatKind::Local { bindings, values } => {
                    match bindings
                        .iter()
                        .position(|binding| binding.name.span == self.at)
                    {
                        Some(index) => (values, index, false),
                        None => return self.found.is_none(),
                    }
                }
                StatKind::GenericFor {
                    bindings, values, ..
                } if bindings.iter().any(|binding| binding.name.span == self.at) => {
                    (values, 0, true)
                }
                _ => return self.found.is_none(),
            };
            let value = values.get(index).or_else(|| values.last());
            self.found = Some(value.and_then(|value| describe(self.analysis, value, iterated)));
            false
        }
    }
    let mut finder = Finder {
        analysis,
        at,
        found: None,
    };
    walk_block(&mut finder, &analysis.parsed.chunk.block);
    if let Some(Some(found)) = &finder.found
        && found.ends_with("it is typed")
    {
        return Some(assigned_later(analysis, at).unwrap_or_else(|| found.clone()));
    }
    match finder.found {
        Some(found) => found,
        None => {
            Some("a parameter with no type, and nothing it is passed to gives it one".to_owned())
        }
    }
}

fn assigned_later(analysis: &Analysis, at: crate::text::Span) -> Option<String> {
    let name = analysis
        .source
        .get(at.start as usize..at.end as usize)?
        .to_owned();
    struct Assignments<'a> {
        analysis: &'a Analysis,
        name: String,
        after: u32,
        found: Option<String>,
    }
    impl Visitor for Assignments<'_> {
        fn stat(&mut self, stat: &Stat) -> bool {
            if self.found.is_some() {
                return false;
            }
            if let StatKind::Assign { targets, values } = &stat.kind
                && stat.span.start > self.after
            {
                for (index, target) in targets.iter().enumerate() {
                    let named = matches!(&target.kind, ExprKind::Name(_))
                        && self
                            .analysis
                            .source
                            .get(target.span.start as usize..target.span.end as usize)
                            == Some(self.name.as_str());
                    let value = values.get(index).or_else(|| values.last());
                    if named
                        && let Some(value) = value
                        && matches!(
                            self.analysis.store.get(self.analysis.expr_type(value.id)),
                            Type::Any | Type::Error
                        )
                    {
                        self.found = describe(self.analysis, value, false)
                            .map(|found| format!("assigned later {found}"));
                        return false;
                    }
                }
            }
            true
        }
    }
    let mut finder = Assignments {
        analysis,
        name,
        after: at.end,
        found: None,
    };
    walk_block(&mut finder, &analysis.parsed.chunk.block);
    finder.found
}

fn describe(analysis: &Analysis, value: &Expr, iterated: bool) -> Option<String> {
    let lost = lost_at(analysis, value);
    if !matches!(
        analysis.store.get(analysis.expr_type(lost.id)),
        Type::Any | Type::Error
    ) {
        let text = analysis
            .source
            .get(lost.span.start as usize..lost.span.end as usize)?;
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        return Some(format!("from `{text}`: it is typed"));
    }
    let text = analysis
        .source
        .get(lost.span.start as usize..lost.span.end as usize)?;
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = if text.chars().count() > 60 {
        format!("{}…", text.chars().take(60).collect::<String>())
    } else {
        text
    };
    let what = match &lost.kind {
        ExprKind::Call { .. } => "the call returns any",
        ExprKind::Member { .. } | ExprKind::Index { .. } => "the field is any",
        ExprKind::Name(_) => "the name has no type",
        _ => "it is any",
    };
    Some(if iterated {
        format!("iterating `{text}`: {what}")
    } else {
        format!("from `{text}`: {what}")
    })
}

fn lost_at<'a>(analysis: &Analysis, expr: &'a Expr) -> &'a Expr {
    let is_any = |e: &Expr| {
        matches!(
            analysis.store.get(analysis.expr_type(e.id)),
            Type::Any | Type::Error
        )
    };
    match &expr.kind {
        ExprKind::Paren(inner) => lost_at(analysis, inner),
        ExprKind::Member { object, .. } | ExprKind::Index { object, .. } if is_any(object) => {
            lost_at(analysis, object)
        }
        ExprKind::Call { callee, method, .. } if is_any(callee) && method.is_none() => {
            lost_at(analysis, callee)
        }
        ExprKind::Call {
            callee,
            method: Some(_),
            ..
        } if is_any(callee) => lost_at(analysis, callee),
        ExprKind::IfElse {
            then, otherwise, ..
        } => {
            if is_any(then) {
                lost_at(analysis, then)
            } else if is_any(otherwise) {
                lost_at(analysis, otherwise)
            } else {
                expr
            }
        }
        ExprKind::Binary {
            op: BinaryOp::Or | BinaryOp::And,
            left,
            right,
        } => {
            if is_any(left) {
                lost_at(analysis, left)
            } else if is_any(right) {
                lost_at(analysis, right)
            } else {
                expr
            }
        }
        _ => expr,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_scan_reports_any_and_assertions() {
        let parsed = crate::parse(
            "local a: any = 1\nlocal b = (a :: any) :: number\nlocal function f(x: { [string]: any }): any return x end\ntype any2 = { any: number }\n",
        );
        let found: Vec<Escape> = escapes(&parsed).into_iter().map(|(_, e)| e).collect();
        assert_eq!(
            found,
            [
                Escape::Any,
                Escape::Assertion,
                Escape::Assertion,
                Escape::Any,
                Escape::Any,
                Escape::Any
            ]
        );
    }

    #[test]
    fn later_any_assignment_reports_origin() {
        let source = "--!strict\nlocal function untyped(): any return 1 end\nlocal typed: number? = nil\nlocal chosen = typed\nif not chosen then\n\tchosen = untyped()\nend\nprint(chosen)\n";
        let env = crate::api::engine_env();
        let parsed = std::sync::Arc::new(crate::parse(source));
        let analysis = crate::check(
            &env,
            &crate::InstanceTree::new(),
            &crate::NoModules,
            crate::DocId(1),
            std::sync::Arc::from(source),
            parsed,
        );
        let (at, _) = inferred(&analysis)
            .into_iter()
            .find(|(span, _)| &source[span.start as usize..span.end as usize] == "chosen")
            .expect("chosen is inferred any");
        assert_eq!(
            origin(&analysis, at).as_deref(),
            Some("assigned later from `untyped()`: the call returns any")
        );
    }
}
