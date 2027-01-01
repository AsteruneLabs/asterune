use serde::Serialize;

use super::*;
use crate::ast::*;
use crate::display::{display, signature};
use crate::types::{ANY, DocId, Type};
use crate::workspace::Workspace;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SymbolKind {
    Function,
    Method,
    Variable,
    Constant,
    Module,
    Class,
    Field,
    Type,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSymbol {
    pub name: String,
    pub kind: SymbolKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub start: u32,
    pub end: u32,
    pub name_start: u32,
    pub name_end: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<DocumentSymbol>,
}

pub fn document_symbols(workspace: &Workspace, doc: DocId) -> Vec<DocumentSymbol> {
    let Some(analysis) = workspace.analysis(doc) else {
        return Vec::new();
    };
    let mut out: Vec<DocumentSymbol> = Vec::new();
    collect(
        workspace,
        &analysis,
        &analysis.parsed.chunk.block,
        &mut out,
        true,
    );
    out
}

fn is_constant(name: &str) -> bool {
    name.len() > 1
        && name.chars().all(|character| {
            character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
        })
}

fn collect(
    workspace: &Workspace,
    analysis: &Analysis,
    block: &Block,
    out: &mut Vec<DocumentSymbol>,
    top: bool,
) {
    let env = workspace.env();
    let tree = workspace.tree();
    for stat in &block.stats {
        match &stat.kind {
            StatKind::Local { bindings, values } if top => {
                for (index, binding) in bindings.iter().enumerate() {
                    if binding.name.is_missing() {
                        continue;
                    }
                    let ty = analysis.decl(binding.id).map(|decl| decl.ty).unwrap_or(ANY);
                    let value = values.get(index);
                    let is_table =
                        matches!(value.map(|value| &value.kind), Some(ExprKind::Table(_)));
                    let is_class = analysis
                        .store
                        .table_ref(ty)
                        .is_some_and(|table| table.props.contains_key("__index"));
                    let (kind, detail) = match value.map(|value| &value.kind) {
                        Some(ExprKind::Function(_)) => (
                            SymbolKind::Function,
                            analysis.store.function_ref(ty).map(|function| {
                                signature(&analysis.store, env, tree, "", function, false)
                            }),
                        ),
                        _ if is_class => (SymbolKind::Class, None),
                        _ if is_table => (SymbolKind::Module, None),
                        _ if is_constant(&binding.name.text) => (
                            SymbolKind::Constant,
                            Some(display(&analysis.store, env, tree, ty)),
                        ),
                        _ => (
                            SymbolKind::Variable,
                            Some(display(&analysis.store, env, tree, ty)),
                        ),
                    };
                    let mut children = Vec::new();
                    if is_table
                        && let Some(ExprKind::Table(fields)) = value.map(|value| &value.kind)
                    {
                        for field in fields {
                            if let TableField::Named { name, value } = field {
                                let is_function = matches!(value.kind, ExprKind::Function(_));
                                children.push(DocumentSymbol {
                                    name: name.text.clone(),
                                    kind: if is_function {
                                        SymbolKind::Function
                                    } else {
                                        SymbolKind::Field
                                    },
                                    detail: None,
                                    start: name.span.start,
                                    end: value.span.end,
                                    name_start: name.span.start,
                                    name_end: name.span.end,
                                    children: Vec::new(),
                                });
                            }
                        }
                    }
                    out.push(DocumentSymbol {
                        name: binding.name.text.clone(),
                        kind,
                        detail,
                        start: stat.span.start,
                        end: stat.span.end,
                        name_start: binding.name.span.start,
                        name_end: binding.name.span.end,
                        children,
                    });
                }
            }
            StatKind::LocalFunction { binding, body, .. } => {
                let ty = analysis.decl(binding.id).map(|decl| decl.ty).unwrap_or(ANY);
                let mut children = Vec::new();
                collect(workspace, analysis, &body.body, &mut children, false);
                out.push(DocumentSymbol {
                    name: binding.name.text.clone(),
                    kind: SymbolKind::Function,
                    detail: analysis
                        .store
                        .function_ref(ty)
                        .map(|function| signature(&analysis.store, env, tree, "", function, false)),
                    start: stat.span.start,
                    end: stat.span.end,
                    name_start: binding.name.span.start,
                    name_end: binding.name.span.end,
                    children,
                });
            }
            StatKind::Function {
                path,
                method,
                body,
                target,
                ..
            } => {
                let name = match method {
                    Some(method) => method.clone(),
                    None => path
                        .last()
                        .cloned()
                        .unwrap_or(Name::missing(stat.span.start)),
                };
                let ty = analysis.expr_type(target.id);
                let function = match analysis.store.get(ty) {
                    Type::Function(function) => Some(function.clone()),
                    _ => None,
                };
                let mut children = Vec::new();
                collect(workspace, analysis, &body.body, &mut children, false);
                let symbol = DocumentSymbol {
                    name: name.text.clone(),
                    kind: if method.is_some() {
                        SymbolKind::Method
                    } else {
                        SymbolKind::Function
                    },
                    detail: function.as_ref().map(|function| {
                        signature(&analysis.store, env, tree, "", function, method.is_some())
                    }),
                    start: stat.span.start,
                    end: stat.span.end,
                    name_start: name.span.start,
                    name_end: name.span.end,
                    children,
                };
                let owner = if method.is_some() || path.len() > 1 {
                    path.first().map(|first| first.text.clone())
                } else {
                    None
                };
                match owner
                    .and_then(|owner| out.iter_mut().rev().find(|symbol| symbol.name == owner))
                {
                    Some(parent) => {
                        parent.children.push(symbol);
                        parent.end = parent.end.max(stat.span.end);
                        if parent.kind == SymbolKind::Variable {
                            parent.kind = SymbolKind::Module;
                        }
                    }
                    None => {
                        let mut symbol = symbol;
                        let mut full: Vec<String> =
                            path.iter().map(|part| part.text.clone()).collect();
                        if let Some(method) = method {
                            full.push(method.text.clone());
                        }
                        symbol.name = if method.is_some() {
                            let last = full.pop().unwrap_or_default();
                            format!("{}:{last}", full.join("."))
                        } else {
                            full.join(".")
                        };
                        out.push(symbol);
                    }
                }
            }
            StatKind::TypeAlias {
                name,
                value,
                export,
                ..
            } => {
                out.push(DocumentSymbol {
                    name: name.text.clone(),
                    kind: SymbolKind::Type,
                    detail: Some(if *export {
                        "export type".to_owned()
                    } else {
                        "type".to_owned()
                    }),
                    start: stat.span.start,
                    end: value.span.end.max(stat.span.end),
                    name_start: name.span.start,
                    name_end: name.span.end,
                    children: Vec::new(),
                });
            }
            StatKind::Assign { targets, values } if top => {
                for (index, target) in targets.iter().enumerate() {
                    if let ExprKind::Member { object, name } = &target.kind
                        && let ExprKind::Name(owner) = &object.kind
                        && let Some(parent) = out
                            .iter_mut()
                            .rev()
                            .find(|symbol| symbol.name == owner.text)
                    {
                        let is_function = matches!(
                            values.get(index).map(|value| &value.kind),
                            Some(ExprKind::Function(_))
                        );
                        parent.children.push(DocumentSymbol {
                            name: name.text.clone(),
                            kind: if is_function {
                                SymbolKind::Function
                            } else {
                                SymbolKind::Field
                            },
                            detail: None,
                            start: stat.span.start,
                            end: stat.span.end,
                            name_start: name.span.start,
                            name_end: name.span.end,
                            children: Vec::new(),
                        });
                        if parent.kind == SymbolKind::Variable {
                            parent.kind = SymbolKind::Module;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
