use std::collections::BTreeMap;

use serde::Serialize;

use super::*;
use crate::analysis::{DeclKind, MemberOwner, Resolved};
use crate::ast::DeclId;
use crate::display::is_identifier;
use crate::types::*;
use crate::workspace::Workspace;

#[derive(Clone, Debug, PartialEq)]
enum Symbol {
    Local(DocId, DeclId),
    ScriptGlobal(DocId, String),
    Global(String),
    Member(Location, String),
    ClassMember(ClassId, String),
    Instance(NodeId),
}

fn symbol_at(workspace: &Workspace, analysis: &Analysis, offset: u32) -> Option<(Symbol, Span)> {
    let member = analysis
        .member_at(offset)
        .filter(|member| !member.name.is_empty());
    let name = analysis.name_at(offset);
    let prefer_member = match (member, name) {
        (Some(member), Some(name)) => member.span.len() <= name.span.len(),
        (Some(_), None) => true,
        _ => false,
    };
    if prefer_member && let Some(member) = member {
        let symbol = match &member.owner {
            MemberOwner::Child(node) => Symbol::Instance(*node),
            MemberOwner::Class(class) => match member.def {
                Some(def) if !def.doc.is_builtin() => Symbol::Member(def, member.name.clone()),
                _ => Symbol::ClassMember(*class, member.name.clone()),
            },
            _ => match member.def {
                Some(def) => Symbol::Member(def, member.name.clone()),
                None => match analysis.store.get(member.ty) {
                    Type::Instance(node) => Symbol::Instance(*node),
                    _ => return None,
                },
            },
        };
        return Some((symbol, member.span));
    }
    if let Some(name) = name {
        let symbol = match &name.resolved {
            Resolved::Local(decl) | Resolved::Type(decl) => Symbol::Local(analysis.doc, *decl),
            Resolved::Global(global) if analysis.assigned_globals.contains_key(global) => {
                Symbol::ScriptGlobal(analysis.doc, global.clone())
            }
            Resolved::Global(global) => Symbol::Global(global.clone()),
            Resolved::BuiltinType(type_name) => Symbol::Global(type_name.clone()),
        };
        return Some((symbol, name.span));
    }
    let decl = analysis.decl_at(offset)?;
    let info = analysis.decl(decl)?;
    let _ = workspace;
    (!info.name.is_empty()).then_some((Symbol::Local(analysis.doc, decl), info.span))
}

pub fn definition(workspace: &Workspace, doc: DocId, offset: u32) -> Vec<Target> {
    let Some(analysis) = workspace.analysis(doc) else {
        return Vec::new();
    };
    if let Some(member) = analysis
        .member_at(offset)
        .filter(|member| member.write && !member.name.is_empty())
        && let Some(def) = member.def
        && def.span != member.span
    {
        return vec![Target::from_location(workspace, def)];
    }
    let Some((symbol, _)) = symbol_at(workspace, &analysis, offset) else {
        return Vec::new();
    };
    match symbol {
        Symbol::Local(doc, decl) => analysis
            .decl(decl)
            .map(|info| vec![Target::source(doc, info.span)])
            .unwrap_or_default(),
        Symbol::ScriptGlobal(doc, name) => analysis
            .assigned_globals
            .get(&name)
            .map(|(_, span)| vec![Target::source(doc, *span)])
            .unwrap_or_default(),
        Symbol::Global(name) => {
            let env = workspace.env();
            if let Some(global) = env.globals.get(&name)
                && let Some(def) = global.def
            {
                return vec![Target::from_location(workspace, def)];
            }
            if let Some(class) = env.class_named(&name)
                && let Some(def) = env.class(class).def
            {
                return vec![Target::from_location(workspace, def)];
            }
            if let Some(alias) = env.aliases.get(&name)
                && let Some(def) = alias.def
            {
                return vec![Target::from_location(workspace, def)];
            }
            Vec::new()
        }
        Symbol::Member(def, _) => vec![Target::from_location(workspace, def)],
        Symbol::ClassMember(class, name) => workspace
            .env()
            .member(class, &name)
            .and_then(|(_, member)| member.def)
            .map(|def| vec![Target::from_location(workspace, def)])
            .unwrap_or_default(),
        Symbol::Instance(node) => match workspace.document_of_node(node) {
            Some(doc) => vec![Target::Source {
                doc: doc.0,
                start: 0,
                end: 0,
            }],
            None => workspace
                .tree()
                .external(node)
                .map(|id| vec![Target::Instance { id }])
                .unwrap_or_default(),
        },
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub doc: u32,
    pub start: u32,
    pub end: u32,
    pub write: bool,
    pub declaration: bool,
}

fn references_of(workspace: &Workspace, analysis: &Analysis, symbol: &Symbol) -> Vec<Reference> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |doc: DocId, span: Span, write: bool, declaration: bool| {
        if seen.insert((doc.0, span.start, span.end)) {
            out.push(Reference {
                doc: doc.0,
                start: span.start,
                end: span.end,
                write,
                declaration,
            });
        }
    };
    match symbol {
        Symbol::Local(doc, decl) => {
            if let Some(info) = analysis.decl(*decl)
                && info.kind != DeclKind::SelfParameter
            {
                push(*doc, info.span, true, true);
            }
            for name in &analysis.names {
                if matches!(&name.resolved, Resolved::Local(found) | Resolved::Type(found) if found == decl)
                {
                    push(*doc, name.span, name.write, false);
                }
            }
        }
        Symbol::ScriptGlobal(doc, global) => {
            for name in &analysis.names {
                if name.resolved == Resolved::Global(global.clone()) {
                    push(*doc, name.span, name.write, false);
                }
            }
        }
        Symbol::Global(global) => {
            for other in workspace.all_analyses() {
                if other.assigned_globals.contains_key(global) {
                    continue;
                }
                for name in &other.names {
                    if matches!(&name.resolved, Resolved::Global(found) | Resolved::BuiltinType(found) if found == global)
                    {
                        push(other.doc, name.span, name.write, false);
                    }
                }
            }
        }
        Symbol::Member(def, _) => {
            if !def.doc.is_builtin() {
                push(def.doc, def.span, true, true);
            }
            for other in workspace.all_analyses() {
                for member in &other.members {
                    if member.def == Some(*def) {
                        push(
                            other.doc,
                            member.span,
                            member.write,
                            member.span == def.span && other.doc == def.doc,
                        );
                    }
                }
            }
        }
        Symbol::ClassMember(class, name) => {
            let env = workspace.env();
            for other in workspace.all_analyses() {
                for member in &other.members {
                    if member.name == *name
                        && let MemberOwner::Class(owner) = &member.owner
                        && (owner == class || env.is_a(*owner, *class) || env.is_a(*class, *owner))
                    {
                        push(other.doc, member.span, member.write, false);
                    }
                }
            }
        }
        Symbol::Instance(node) => {
            for other in workspace.all_analyses() {
                for member in &other.members {
                    if member.owner == MemberOwner::Child(*node) {
                        push(other.doc, member.span, member.write, false);
                    }
                }
            }
        }
    }
    out.sort_by_key(|reference| (reference.doc, reference.start));
    out
}

pub fn references(
    workspace: &Workspace,
    doc: DocId,
    offset: u32,
    include_declaration: bool,
) -> Vec<Reference> {
    let Some(analysis) = workspace.analysis(doc) else {
        return Vec::new();
    };
    let Some((symbol, _)) = symbol_at(workspace, &analysis, offset) else {
        return Vec::new();
    };
    let mut found = references_of(workspace, &analysis, &symbol);
    if !include_declaration {
        found.retain(|reference| !reference.declaration);
    }
    found
}

pub fn highlights(workspace: &Workspace, doc: DocId, offset: u32) -> Vec<Reference> {
    let Some(analysis) = workspace.analysis(doc) else {
        return Vec::new();
    };
    let Some((symbol, _)) = symbol_at(workspace, &analysis, offset) else {
        return Vec::new();
    };
    let found = match &symbol {
        Symbol::Global(_) | Symbol::ClassMember(..) | Symbol::Member(..) | Symbol::Instance(_) => {
            let single = SingleDocument {
                analysis: analysis.clone(),
            };
            single.references(workspace, &symbol)
        }
        _ => references_of(workspace, &analysis, &symbol),
    };
    found
        .into_iter()
        .filter(|reference| reference.doc == doc.0)
        .collect()
}

struct SingleDocument {
    analysis: std::sync::Arc<Analysis>,
}

impl SingleDocument {
    fn references(&self, workspace: &Workspace, symbol: &Symbol) -> Vec<Reference> {
        let analysis = &self.analysis;
        let mut out = Vec::new();
        let doc = analysis.doc.0;
        match symbol {
            Symbol::Global(global) => {
                for name in &analysis.names {
                    if matches!(&name.resolved, Resolved::Global(found) | Resolved::BuiltinType(found) if found == global)
                    {
                        out.push(Reference {
                            doc,
                            start: name.span.start,
                            end: name.span.end,
                            write: name.write,
                            declaration: false,
                        });
                    }
                }
            }
            Symbol::Member(def, _) => {
                for member in &analysis.members {
                    if member.def == Some(*def) {
                        out.push(Reference {
                            doc,
                            start: member.span.start,
                            end: member.span.end,
                            write: member.write,
                            declaration: false,
                        });
                    }
                }
                if def.doc == analysis.doc && !out.iter().any(|r| r.start == def.span.start) {
                    out.push(Reference {
                        doc,
                        start: def.span.start,
                        end: def.span.end,
                        write: true,
                        declaration: true,
                    });
                }
            }
            Symbol::ClassMember(class, name) => {
                let env = workspace.env();
                for member in &analysis.members {
                    if member.name == *name
                        && let MemberOwner::Class(owner) = &member.owner
                        && (owner == class || env.is_a(*owner, *class) || env.is_a(*class, *owner))
                    {
                        out.push(Reference {
                            doc,
                            start: member.span.start,
                            end: member.span.end,
                            write: member.write,
                            declaration: false,
                        });
                    }
                }
            }
            Symbol::Instance(node) => {
                for member in &analysis.members {
                    if member.owner == MemberOwner::Child(*node) {
                        out.push(Reference {
                            doc,
                            start: member.span.start,
                            end: member.span.end,
                            write: member.write,
                            declaration: false,
                        });
                    }
                }
            }
            _ => {}
        }
        out.sort_by_key(|reference| (reference.start, !reference.declaration));
        out.dedup_by_key(|reference| reference.start);
        out
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameTarget {
    pub start: u32,
    pub end: u32,
    pub text: String,
}

pub fn prepare_rename(
    workspace: &Workspace,
    doc: DocId,
    offset: u32,
) -> Result<RenameTarget, String> {
    let analysis = workspace.analysis(doc).ok_or("the script is not open")?;
    let (symbol, span) = symbol_at(workspace, &analysis, offset).ok_or("nothing to rename here")?;
    match &symbol {
        Symbol::Global(name) => Err(format!("'{name}' is built in and cannot be renamed")),
        Symbol::ClassMember(_, name) => Err(format!(
            "'{name}' belongs to the engine and cannot be renamed"
        )),
        Symbol::Instance(_) => {
            Err("this is an instance of the place: rename it in the Explorer".to_owned())
        }
        Symbol::Member(def, name) if def.doc.is_builtin() => {
            Err(format!("'{name}' is built in and cannot be renamed"))
        }
        Symbol::Local(_, decl)
            if analysis
                .decl(*decl)
                .is_some_and(|info| info.kind == DeclKind::SelfParameter) =>
        {
            Err("'self' cannot be renamed".to_owned())
        }
        _ => {
            let span = unquoted(&analysis.source, span);
            Ok(RenameTarget {
                start: span.start,
                end: span.end,
                text: analysis.source[span.range()].to_owned(),
            })
        }
    }
}

fn unquoted(source: &str, span: Span) -> Span {
    let text = &source[span.range()];
    if text.len() >= 2 && (text.starts_with('"') || text.starts_with('\'')) {
        Span::new(span.start + 1, span.end - 1)
    } else {
        span
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentEdits {
    pub doc: u32,
    pub edits: Vec<super::completion::TextEdit>,
}

pub fn rename(
    workspace: &Workspace,
    doc: DocId,
    offset: u32,
    new_name: &str,
) -> Result<Vec<DocumentEdits>, String> {
    prepare_rename(workspace, doc, offset)?;
    if !is_identifier(new_name) {
        return Err(format!("'{new_name}' is not a valid name"));
    }
    let analysis = workspace.analysis(doc).ok_or("the script is not open")?;
    let (symbol, _) = symbol_at(workspace, &analysis, offset).ok_or("nothing to rename here")?;
    let references = references_of(workspace, &analysis, &symbol);
    if let Symbol::Local(_, decl) = &symbol {
        for reference in &references {
            for (name, other) in analysis.visible(reference.end) {
                if name == new_name && other != *decl {
                    let position = analysis.parsed.lines.position(reference.start);
                    return Err(format!(
                        "'{new_name}' is already a local where line {} uses this name",
                        position.line + 1
                    ));
                }
            }
        }
    }
    let mut by_doc: BTreeMap<u32, Vec<super::completion::TextEdit>> = BTreeMap::new();
    for reference in references {
        let source = if reference.doc == doc.0 {
            analysis.source.clone()
        } else {
            match workspace.document(DocId(reference.doc)) {
                Some(document) => document.source.clone(),
                None => continue,
            }
        };
        if workspace
            .document(DocId(reference.doc))
            .is_some_and(|document| document.package.is_some())
        {
            return Err("a package's code is read-only".to_owned());
        }
        let span = unquoted(&source, Span::new(reference.start, reference.end));
        by_doc
            .entry(reference.doc)
            .or_default()
            .push(super::completion::TextEdit {
                start: span.start,
                end: span.end,
                text: new_name.to_owned(),
            });
    }
    Ok(by_doc
        .into_iter()
        .map(|(doc, mut edits)| {
            edits.sort_by_key(|edit| edit.start);
            edits.dedup_by_key(|edit| edit.start);
            DocumentEdits { doc, edits }
        })
        .collect())
}
