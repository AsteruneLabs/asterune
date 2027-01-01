use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use asterune_game_core::Payload;
use asterune_luau_lang::ast::{
    BinaryOp, Block, Expr, ExprKind, FunctionBody, Stat, StatKind, TableField,
};
use asterune_luau_lang::parser;
use asterune_luau_lang::text::LineIndex;

use super::message;

#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub id: String,
    pub context: Option<String>,
    pub notes: BTreeSet<String>,
    pub files: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    pub file: String,
    pub line: u32,
    pub message: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.message)
    }
}

#[derive(Default)]
pub struct Extraction {
    pub source: super::catalog::Catalog,
    pub entries: BTreeMap<(Option<String>, String), Entry>,
    pub problems: Vec<Problem>,
    pub untranslated: Vec<Problem>,
    pub loose: Vec<Problem>,
}

pub fn roots() -> (PathBuf, PathBuf) {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    (
        manifest.join("../../engine/assets/studio"),
        manifest.join("../studio/src"),
    )
}

pub fn locales_dir() -> PathBuf {
    roots().0.join("locales")
}

pub fn scan() -> Extraction {
    let (studio, rust) = roots();
    let services = rust.join("../../studio-services/src");
    let document = rust.join("../../studio-document/src");
    let (source, problems) = super::catalog::read_directory(&locales_dir().join("en"), "en");
    let mut extraction = Extraction {
        source,
        ..Extraction::default()
    };
    for problem in problems {
        extraction.problem("locales/en", 0, problem);
    }
    for (root, extension, prefix) in [
        (&studio, "astra", ""),
        (&rust, "rs", "src/"),
        (&services, "rs", "src/"),
        (&document, "rs", "../studio-document/src/"),
    ] {
        let paths = match files(root, extension) {
            Ok(paths) => paths,
            Err(error) => {
                extraction.problem(&root.display().to_string(), 0, error.to_string());
                continue;
            }
        };
        for path in paths {
            let label = format!("{prefix}{}", relative(&path, root));
            if label.starts_with("src/i18n") {
                continue;
            }
            match asterune_platform::fs::read_to_string(&path) {
                Ok(source) if extension == "rs" => rust_source(&label, &source, &mut extraction),
                Ok(source) => astra(&label, &source, &mut extraction),
                Err(error) => extraction.problem(&label, 0, error.to_string()),
            }
        }
    }
    extraction.problems.sort();
    extraction.untranslated.sort();
    extraction.loose.sort();
    extraction.loose.dedup();
    extraction
}

fn files(root: &Path, extension: &str) -> std::io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        for entry in asterune_platform::fs::read_dir(&directory)? {
            let path = entry?.path();
            if asterune_platform::fs::is_dir(&path) {
                stack.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some(extension) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

impl Extraction {
    pub fn with_source(source: super::catalog::Catalog) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    fn source_message(&self, context: Option<&str>, id: &str) -> Result<message::Message, String> {
        if !super::catalog::valid_id(id) {
            return Err(
                "invalid message ID: use lowercase dotted namespaces (e.g. common.actions.save)"
                    .to_owned(),
            );
        }
        let text = self.source.get(context, id).ok_or_else(|| {
            format!(
                "missing English message: add {id:?} to locales/en/{}.json",
                super::catalog::domain(id)
            )
        })?;
        check_source_message(text)
    }

    fn add(&mut self, context: Option<String>, id: String, file: &str, note: Option<String>) {
        let entry = self
            .entries
            .entry((context.clone(), id.clone()))
            .or_insert_with(|| Entry {
                id,
                context,
                ..Entry::default()
            });
        entry.files.insert(file.to_owned());
        if let Some(note) = note {
            entry.notes.insert(note);
        }
    }

    fn problem(&mut self, file: &str, line: u32, message: impl Into<String>) {
        self.problems.push(Problem {
            file: file.to_owned(),
            line,
            message: message.into(),
        });
    }
}

pub fn check_source_message(id: &str) -> Result<message::Message, String> {
    let parsed = message::parse(id)?;
    let english = super::languages::registry().english();
    for plural in parsed.plurals() {
        let rules = if plural.ordinal {
            &english.ordinal
        } else {
            &english.cardinal
        };
        let allowed = rules.categories();
        for (category, _) in &plural.cases {
            if !allowed.contains(category) {
                return Err(format!(
                    "English has no '{category}' {} (it has {})",
                    if plural.ordinal { "ordinal" } else { "plural" },
                    allowed
                        .iter()
                        .map(|c| c.name())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    }
    if let Some(text) = quoted_placeholder(id) {
        return Err(format!(
            "{text:?} is text, not a placeholder: an apostrophe before '{{' starts a quote \
             (write ''{{name}}'' for an apostrophe around a value)"
        ));
    }
    Ok(parsed)
}

fn quoted_placeholder(source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let mut at = 0;
    while let Some(found) = source[at..].find("'{") {
        let start = at + found;
        at = start + 2;
        if start > 0 && bytes[start - 1] == b'\'' {
            continue;
        }
        let rest = &source[start + 2..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && rest[name.len()..].starts_with("}'") {
            return Some(format!("{{{name}}}"));
        }
    }
    None
}

const SHOWN_KEYS: &[&str] = &[
    "Text",
    "PlaceholderText",
    "label",
    "title",
    "hint",
    "detail",
    "caption",
    "placeholder",
    "tooltip",
    "message",
    "description",
    "subtitle",
    "heading",
    "body",
    "text",
    "prompt",
    "help",
    "summary",
    "note",
    "confirm",
    "confirmLabel",
    "cancelLabel",
    "actionLabel",
    "header",
    "blurb",
    "status",
    "reason",
    "tip",
    "empty",
    "emptyText",
    "subtext",
    "lead",
    "headline",
    "explain",
    "explanation",
    "warning",
];

struct AstraFile<'a> {
    label: &'a str,
    lines: LineIndex,
    notes: BTreeMap<u32, String>,
}

pub fn astra(label: &str, source: &str, out: &mut Extraction) {
    let parsed = parser::parse(source);
    for error in parsed.errors.iter().take(3) {
        let line = parsed.lines.position(error.span.start).line + 1;
        out.problem(label, line, format!("does not parse: {}", error.message));
    }
    let mut notes = BTreeMap::new();
    for comment in &parsed.comments {
        let text = &source[comment.span.range()];
        let body = text.trim_start_matches('-').trim();
        if let Some(note) = body.strip_prefix("i18n:") {
            let line = parsed.lines.position(comment.span.start).line;
            notes.insert(line, note.trim().to_owned());
        }
    }
    let file = AstraFile {
        label,
        lines: parsed.lines.clone(),
        notes,
    };
    walk_block(&file, &parsed.chunk.block, false, out);
}

impl AstraFile<'_> {
    fn line(&self, offset: u32) -> u32 {
        self.lines.position(offset).line + 1
    }

    fn note_for(&self, offset: u32) -> Option<String> {
        let line = self.lines.position(offset).line;
        self.notes
            .get(&line)
            .or_else(|| line.checked_sub(1).and_then(|above| self.notes.get(&above)))
            .cloned()
    }
}

fn walk_block(file: &AstraFile<'_>, block: &Block, in_fn: bool, out: &mut Extraction) {
    for stat in &block.stats {
        walk_stat(file, stat, in_fn, out);
    }
}

fn walk_body(file: &AstraFile<'_>, body: &FunctionBody, out: &mut Extraction) {
    walk_block(file, &body.body, true, out);
}

fn walk_stat(file: &AstraFile<'_>, stat: &Stat, in_fn: bool, out: &mut Extraction) {
    match &stat.kind {
        StatKind::Local { values, .. } => {
            for value in values {
                walk_expr(file, value, in_fn, out);
            }
        }
        StatKind::LocalFunction { body, .. } => walk_body(file, body, out),
        StatKind::Function { body, .. } => walk_body(file, body, out),
        StatKind::Assign { targets, values } => {
            for (target, value) in targets.iter().zip(values) {
                if let ExprKind::Member { name, .. } = &target.kind {
                    audit(file, &name.text, value, out);
                }
            }
            for value in targets.iter().chain(values) {
                walk_expr(file, value, in_fn, out);
            }
        }
        StatKind::CompoundAssign { target, value, .. } => {
            walk_expr(file, target, in_fn, out);
            walk_expr(file, value, in_fn, out);
        }
        StatKind::Call(expr) => walk_expr(file, expr, in_fn, out),
        StatKind::Do(block) => walk_block(file, block, in_fn, out),
        StatKind::While { condition, body } => {
            walk_expr(file, condition, in_fn, out);
            walk_block(file, body, in_fn, out);
        }
        StatKind::Repeat { body, condition } => {
            walk_block(file, body, in_fn, out);
            walk_expr(file, condition, in_fn, out);
        }
        StatKind::If { clauses, otherwise } => {
            for (condition, block) in clauses {
                walk_expr(file, condition, in_fn, out);
                walk_block(file, block, in_fn, out);
            }
            if let Some(block) = otherwise {
                walk_block(file, block, in_fn, out);
            }
        }
        StatKind::NumericFor {
            start,
            end,
            step,
            body,
            ..
        } => {
            walk_expr(file, start, in_fn, out);
            walk_expr(file, end, in_fn, out);
            if let Some(step) = step {
                walk_expr(file, step, in_fn, out);
            }
            walk_block(file, body, in_fn, out);
        }
        StatKind::GenericFor { values, body, .. } => {
            for value in values {
                walk_expr(file, value, in_fn, out);
            }
            walk_block(file, body, in_fn, out);
        }
        StatKind::Return(values) => {
            for value in values {
                walk_expr(file, value, in_fn, out);
            }
        }
        _ => {}
    }
}

fn callee_name(callee: &Expr) -> Option<&str> {
    match &callee.kind {
        ExprKind::Name(name) => Some(name.text.as_str()),
        ExprKind::Member { name, .. } => Some(name.text.as_str()),
        _ => None,
    }
}

fn literal(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::String(text) => Some(text),
        ExprKind::Paren(inner) => literal(inner),
        _ => None,
    }
}

fn walk_expr(file: &AstraFile<'_>, expr: &Expr, in_fn: bool, out: &mut Extraction) {
    match &expr.kind {
        ExprKind::Call {
            callee,
            method,
            args,
            ..
        } => {
            let translation = method.is_none()
                && callee_name(callee).is_some_and(|name| {
                    matches!(name, "tr" | "trx" | "mark" | "markx" | "keywords")
                });
            if translation && let Some(name) = callee_name(callee) {
                translation_call(file, expr, name, args, in_fn, out);
            }
            let called = method
                .as_ref()
                .map(|method| method.text.as_str())
                .or_else(|| callee_name(callee));
            let not_shown =
                translation || called.is_some_and(|name| NOT_SHOWN_CALLS.contains(&name));
            walk_expr(file, callee, in_fn, out);
            for arg in args {
                if not_shown
                    && matches!(
                        arg.kind,
                        ExprKind::String(_) | ExprKind::Interpolated { .. }
                    )
                {
                    if let ExprKind::Interpolated { exprs, .. } = &arg.kind {
                        for inner in exprs {
                            walk_expr(file, inner, in_fn, out);
                        }
                    }
                    continue;
                }
                if !not_shown && let ExprKind::String(text) = &arg.kind {
                    word_argument(file, arg, text, out);
                }
                walk_expr(file, arg, in_fn, out);
            }
        }
        ExprKind::Function(body) => walk_body(file, body, out),
        ExprKind::Table(fields) => {
            for field in fields {
                match field {
                    TableField::Positional(value) => walk_expr(file, value, in_fn, out),
                    TableField::Named { name, value } => {
                        audit(file, &name.text, value, out);
                        walk_expr(file, value, in_fn, out);
                    }
                    TableField::Keyed { key, value } => {
                        if literal(key).is_none() {
                            walk_expr(file, key, in_fn, out);
                        }
                        walk_expr(file, value, in_fn, out);
                    }
                }
            }
        }
        ExprKind::String(text) => loose(file, expr, text, out),
        ExprKind::Interpolated { parts, exprs } => {
            loose(file, expr, &parts.join("{}"), out);
            for inner in exprs {
                walk_expr(file, inner, in_fn, out);
            }
        }
        ExprKind::Member { object, .. } => walk_expr(file, object, in_fn, out),
        ExprKind::Index { object, key } => {
            walk_expr(file, object, in_fn, out);
            if literal(key).is_none() {
                walk_expr(file, key, in_fn, out);
            }
        }
        ExprKind::Unary { operand, .. } => walk_expr(file, operand, in_fn, out),
        ExprKind::Binary { op, left, right } => {
            for side in [left, right] {
                if op.is_comparison() && literal(side).is_some() {
                    continue;
                }
                walk_expr(file, side, in_fn, out);
            }
        }
        ExprKind::Paren(inner) => walk_expr(file, inner, in_fn, out),
        ExprKind::Assertion { expr, .. } => walk_expr(file, expr, in_fn, out),
        ExprKind::IfElse {
            binding: _,
            condition,
            then,
            elseifs,
            otherwise,
        } => {
            walk_expr(file, condition, in_fn, out);
            walk_expr(file, then, in_fn, out);
            for (condition, value) in elseifs {
                walk_expr(file, condition, in_fn, out);
                walk_expr(file, value, in_fn, out);
            }
            walk_expr(file, otherwise, in_fn, out);
        }
        _ => {}
    }
}

fn translation_call(
    file: &AstraFile<'_>,
    call: &Expr,
    name: &str,
    args: &[Expr],
    in_fn: bool,
    out: &mut Extraction,
) {
    let line = file.line(call.span.start);
    let with_context = name.ends_with('x');
    let marking = name.starts_with("mark");
    let (context, message_arg, values) = if with_context {
        let Some(context) = args.first() else {
            return;
        };
        let Some(context) = literal(context) else {
            out.problem(
                file.label,
                line,
                format!("{name}'s context must be a string literal"),
            );
            return;
        };
        (Some(context.to_owned()), args.get(1), args.get(2))
    } else {
        (None, args.first(), args.get(1))
    };
    let Some(message_arg) = message_arg else {
        return;
    };
    let id = match &message_arg.kind {
        ExprKind::String(text) => text.clone(),
        ExprKind::Paren(inner) if literal(inner).is_some() => literal(inner).unwrap().to_owned(),
        ExprKind::Interpolated { .. } => {
            out.problem(
                file.label,
                line,
                format!(
                    "{name}(`…`) cannot be translated: an interpolated string is a different \
                     string every time; write {{name}} placeholders and pass the values"
                ),
            );
            return;
        }
        ExprKind::Binary { op, left, right }
            if *op == BinaryOp::Concat && (literal(left).is_some() || literal(right).is_some()) =>
        {
            out.problem(
                file.label,
                line,
                format!(
                    "{name}(\"…\" .. …) cannot be translated: a joined string is not one \
                     message; write {{name}} placeholders and pass the values"
                ),
            );
            return;
        }
        _ => return,
    };
    if !marking && !in_fn {
        out.problem(
            file.label,
            line,
            format!(
                "{name}({id:?}) runs when the module loads, so it would keep the language \
                 Studio started in: mark() it there and tr() it where it is drawn"
            ),
        );
    }
    let parsed = match out.source_message(context.as_deref(), &id) {
        Ok(parsed) => parsed,
        Err(problem) => {
            out.problem(file.label, line, format!("{id:?}: {problem}"));
            out.add(context, id, file.label, file.note_for(call.span.start));
            return;
        }
    };
    if !marking {
        let wanted = parsed.arguments();
        match values {
            None if !wanted.is_empty() => out.problem(
                file.label,
                line,
                format!(
                    "{id:?} reads {} but is given no values",
                    wanted
                        .iter()
                        .map(|w| format!("{{{w}}}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ),
            Some(Expr {
                kind: ExprKind::Table(fields),
                ..
            }) => {
                let mut given = BTreeSet::new();
                let mut open = false;
                for field in fields {
                    match field {
                        TableField::Named { name, .. } => {
                            given.insert(name.text.clone());
                        }
                        _ => open = true,
                    }
                }
                if !open {
                    for missing in wanted.difference(&given) {
                        out.problem(
                            file.label,
                            line,
                            format!("{id:?} reads {{{missing}}}, which it is not given"),
                        );
                    }
                    for extra in given.difference(&wanted) {
                        out.problem(
                            file.label,
                            line,
                            format!("{id:?} does not use argument {{{extra}}}"),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    let note = file.note_for(call.span.start).or_else(|| {
        (name == "keywords").then(|| {
            "Space-separated search keywords (English keywords remain active alongside \
             translations)."
                .to_owned()
        })
    });
    out.add(context, id, file.label, note);
}

const NOT_SHOWN_CALLS: &[&str] = &[
    "require",
    "WaitForChild",
    "FindFirstChild",
    "FindFirstChildOfClass",
    "FindFirstChildWhichIsA",
    "FindFirstAncestor",
    "FindFirstAncestorOfClass",
    "FindFirstAncestorWhichIsA",
    "GetService",
    "IsA",
    "new",
    "error",
    "warn",
    "print",
    "assert",
    "invoke",
    "GetAttribute",
    "SetAttribute",
    "GetPropertyChangedSignal",
    "find",
    "match",
    "gmatch",
    "gsub",
    "split",
    "Fire",
    "FireServer",
    "FireClient",
    "FireAllClients",
    "InvokeServer",
    "send",
    "emit",
    "log",
    "debug",
    "trace",
];

fn loose(file: &AstraFile<'_>, expr: &Expr, text: &str, out: &mut Extraction) {
    let words = text
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphabetic))
        .count();
    if words < 2 || !looks_like_prose(text) {
        return;
    }
    if text.contains(['=', '(', '<', '\n']) && !text.contains(". ") {
        return;
    }
    out.loose.push(Problem {
        file: file.label.to_owned(),
        line: file.line(expr.span.start),
        message: format!("{text:?}"),
    });
}

fn word_argument(file: &AstraFile<'_>, expr: &Expr, text: &str, out: &mut Extraction) {
    let mut chars = text.chars();
    let capital = chars.next().is_some_and(char::is_uppercase);
    let rest: Vec<char> = chars.collect();
    if !capital || rest.is_empty() || !rest.iter().all(|c| c.is_lowercase()) {
        return;
    }
    out.loose.push(Problem {
        file: file.label.to_owned(),
        line: file.line(expr.span.start),
        message: format!("{text:?}"),
    });
}

fn audit(file: &AstraFile<'_>, key: &str, value: &Expr, out: &mut Extraction) {
    if !SHOWN_KEYS.contains(&key) {
        return;
    }
    let text = match &value.kind {
        ExprKind::String(text) => text.clone(),
        ExprKind::Interpolated { parts, .. } => parts.join("…"),
        ExprKind::IfElse {
            then, otherwise, ..
        } => {
            audit(file, key, then, out);
            audit(file, key, otherwise, out);
            return;
        }
        ExprKind::Binary { left, right, .. } => {
            audit(file, key, left, out);
            audit(file, key, right, out);
            return;
        }
        _ => return,
    };
    if !looks_like_prose(&text) {
        return;
    }
    out.untranslated.push(Problem {
        file: file.label.to_owned(),
        line: file.line(value.span.start),
        message: format!("{key} = {text:?}"),
    });
}

pub fn looks_like_prose(text: &str) -> bool {
    if !text.chars().any(char::is_alphabetic) {
        return false;
    }
    let id_like = !text.contains(' ')
        && text.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '/' | '.' | ':')
        });
    !id_like
}

pub fn rust_source(label: &str, source: &str, out: &mut Extraction) {
    let bytes = source.as_bytes();
    let mut at = 0;
    let mut line = 1u32;

    let mut pending_note: Option<(u32, String)> = None;
    while at < bytes.len() {
        let rest = &source[at..];
        if rest.starts_with("//") {
            let end = rest.find('\n').unwrap_or(rest.len());
            let comment = rest[2..end].trim_start_matches('/').trim();
            if let Some(note) = comment.strip_prefix("i18n:") {
                pending_note = Some((line, note.trim().to_owned()));
            }
            at += end;
            continue;
        }
        if rest.starts_with("/*") {
            let end = rest.find("*/").map_or(rest.len(), |end| end + 2);
            line += rest[..end].matches('\n').count() as u32;
            at += end;
            continue;
        }
        if let Some((_, consumed)) = rust_string(rest) {
            line += rest[..consumed].matches('\n').count() as u32;
            at += consumed;
            continue;
        }
        if rest.starts_with('\'') {
            let consumed = char_literal(rest).unwrap_or(1);
            at += consumed;
            continue;
        }
        let macro_name = ["trx!", "tr!", "mark!"]
            .into_iter()
            .find(|name| rest.starts_with(name));
        let boundary = at == 0 || {
            let before = bytes[at - 1];
            !(before.is_ascii_alphanumeric() || before == b'_')
        };
        if let (Some(name), true) = (macro_name, boundary) {
            let after = &rest[name.len()..];
            let open = after.len() - after.trim_start().len();
            if after[open..].starts_with('(') {
                let call_line = line;
                let body_start = at + name.len() + open + 1;
                let (args, consumed) = macro_args(&source[body_start..]);
                let note = pending_note
                    .take()
                    .filter(|(note_line, _)| *note_line + 1 >= call_line)
                    .map(|(_, note)| note);
                rust_call(label, call_line, name, &args, note, out);
                line += source[at..body_start + consumed].matches('\n').count() as u32;
                at = body_start + consumed;
                continue;
            }
        }
        if bytes[at] == b'\n' {
            line += 1;
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
}

fn char_literal(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    if bytes.get(1) == Some(&b'\\') {
        let close = rest[2..].find('\'')?;
        return Some(close + 3);
    }
    let c = rest[1..].chars().next()?;
    let after = 1 + c.len_utf8();
    (bytes.get(after) == Some(&b'\'')).then_some(after + 1)
}

fn rust_string(rest: &str) -> Option<(String, usize)> {
    let bytes = rest.as_bytes();
    let (raw, start) = if rest.starts_with("r\"") || rest.starts_with("r#") {
        (true, 1)
    } else if rest.starts_with("br\"") || rest.starts_with("br#") {
        (true, 2)
    } else if rest.starts_with("b\"") {
        (false, 1)
    } else if rest.starts_with('"') {
        (false, 0)
    } else {
        return None;
    };
    if raw {
        let hashes = rest[start..].bytes().take_while(|b| *b == b'#').count();
        let open = start + hashes;
        if bytes.get(open) != Some(&b'"') {
            return None;
        }
        let close = format!("\"{}", "#".repeat(hashes));
        let end = rest[open + 1..].find(&close)?;
        let value = rest[open + 1..open + 1 + end].to_owned();
        return Some((value, open + 1 + end + close.len()));
    }
    let mut value = String::new();
    let mut chars = rest[start + 1..].char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((value, start + 1 + index + 1)),
            '\\' => match chars.next().map(|(_, c)| c) {
                Some('n') => value.push('\n'),
                Some('t') => value.push('\t'),
                Some('r') => value.push('\r'),
                Some('0') => value.push('\0'),
                Some('\\') => value.push('\\'),
                Some('"') => value.push('"'),
                Some('\'') => value.push('\''),
                Some('\n') => {
                    while chars.peek().is_some_and(|(_, c)| c.is_whitespace()) {
                        chars.next();
                    }
                }
                Some('x') => {
                    let hex: String = (0..2)
                        .filter_map(|_| chars.next().map(|(_, c)| c))
                        .collect();
                    if let Ok(code) = u8::from_str_radix(&hex, 16) {
                        value.push(code as char);
                    }
                }
                Some('u') => {
                    let mut hex = String::new();
                    for (_, c) in chars.by_ref() {
                        if c == '}' {
                            break;
                        }
                        if c != '{' {
                            hex.push(c);
                        }
                    }
                    if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        value.push(c);
                    }
                }
                Some(other) => value.push(other),
                None => return None,
            },
            other => value.push(other),
        }
    }
    None
}

enum MacroArg {
    Literal(String),
    Named(String),
    Other,
}

fn macro_args(body: &str) -> (Vec<MacroArg>, usize) {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut piece_start = 0;
    let mut at = 0;
    let mut literal: Option<String> = None;
    let finish = |piece: &str, literal: Option<String>, args: &mut Vec<MacroArg>| {
        let trimmed = piece.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(value) = literal
            && rust_string(trimmed).is_some_and(|(_, len)| len == trimmed.len())
        {
            args.push(MacroArg::Literal(value));
            return;
        }
        let name: String = trimmed
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let after = trimmed[name.len()..].trim_start();
        if !name.is_empty() && after.starts_with('=') && !after.starts_with("==") {
            args.push(MacroArg::Named(name));
        } else {
            args.push(MacroArg::Other);
        }
    };
    while at < body.len() {
        let rest = &body[at..];
        if let Some((value, consumed)) = rust_string(rest) {
            if depth == 0 && body[piece_start..at].trim().is_empty() {
                literal = Some(value);
            }
            at += consumed;
            continue;
        }
        if rest.starts_with('\'')
            && let Some(consumed) = char_literal(rest)
        {
            at += consumed;
            continue;
        }
        let c = rest.chars().next().expect("not at the end");
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => {
                finish(&body[piece_start..at], literal.take(), &mut args);
                return (args, at + 1);
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                finish(&body[piece_start..at], literal.take(), &mut args);
                piece_start = at + 1;
            }
            _ => {}
        }
        at += c.len_utf8();
    }
    (args, body.len())
}

fn rust_call(
    label: &str,
    line: u32,
    name: &str,
    args: &[MacroArg],
    note: Option<String>,
    out: &mut Extraction,
) {
    let args = if name == "tr!"
        && matches!(args.first(), Some(MacroArg::Other))
        && matches!(args.get(1), Some(MacroArg::Literal(_)))
    {
        &args[1..]
    } else {
        args
    };
    let with_context = name == "trx!";
    let (context, message, rest) = if with_context {
        match (args.first(), args.get(1)) {
            (Some(MacroArg::Literal(context)), Some(MacroArg::Literal(message))) => {
                (Some(context.clone()), message.clone(), &args[2..])
            }
            _ => {
                out.problem(
                    label,
                    line,
                    "trx! takes a literal context and a literal message ID",
                );
                return;
            }
        }
    } else {
        match args.first() {
            Some(MacroArg::Literal(message)) => (None, message.clone(), &args[1..]),
            _ => {
                out.problem(label, line, format!("{name} takes a literal message ID"));
                return;
            }
        }
    };
    match out.source_message(context.as_deref(), &message) {
        Ok(parsed) if name != "mark!" => {
            let given: BTreeSet<String> = rest
                .iter()
                .filter_map(|arg| match arg {
                    MacroArg::Named(name) => Some(name.clone()),
                    _ => None,
                })
                .collect();
            for missing in parsed.arguments().difference(&given) {
                out.problem(
                    label,
                    line,
                    format!("{message:?} reads {{{missing}}}, which it is not given"),
                );
            }
            for extra in given.difference(&parsed.arguments()) {
                out.problem(
                    label,
                    line,
                    format!("{message:?} does not use argument {{{extra}}}"),
                );
            }
        }
        Ok(_) => {}
        Err(problem) => out.problem(label, line, format!("{message:?}: {problem}")),
    }
    out.add(context, message, label, note);
}

pub fn english(extraction: &Extraction) -> super::catalog::Catalog {
    let mut catalog = super::catalog::Catalog {
        language: "en".to_owned(),
        ..super::catalog::Catalog::default()
    };
    for entry in extraction.entries.values() {
        let context = entry.context.as_deref();
        if let Some(text) = extraction.source.get(context, &entry.id) {
            catalog.insert(context, &entry.id, text.to_owned());
        }
    }
    catalog
}

pub fn template(extraction: &Extraction) -> serde_json::Value {
    let messages: Vec<serde_json::Value> = extraction
        .entries
        .values()
        .map(|entry| {
            let mut item = serde_json::Map::new();
            item.insert("id".into(), entry.id.clone().into());
            let source = extraction
                .source
                .get(entry.context.as_deref(), &entry.id)
                .unwrap_or("");
            item.insert("source".into(), source.into());
            if let Some(context) = &entry.context {
                item.insert("context".into(), context.clone().into());
            }
            if let Ok(parsed) = message::parse(source) {
                let arguments: Vec<String> = parsed.arguments().into_iter().collect();
                if !arguments.is_empty() {
                    item.insert("arguments".into(), arguments.into());
                }
            }
            if !entry.notes.is_empty() {
                item.insert(
                    "notes".into(),
                    entry.notes.iter().cloned().collect::<Vec<_>>().into(),
                );
            }
            item.insert(
                "files".into(),
                entry.files.iter().cloned().collect::<Vec<_>>().into(),
            );
            serde_json::Value::Object(item)
        })
        .collect();
    serde_json::json!({ "messages": messages })
}

fn invalid(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message.into())
}

fn write_changed(path: &Path, source: &str) -> std::io::Result<()> {
    if asterune_platform::fs::read_to_string(path).ok().as_deref() == Some(source) {
        return Ok(());
    }
    asterune_platform::fs::create_dir_all(path.parent().expect("catalog parent"))?;
    asterune_fs::atomic::write(path, source.as_bytes())
}

fn write_fragments(directory: &Path, catalog: &super::catalog::Catalog) -> std::io::Result<()> {
    use super::catalog::{Catalog, catalog_files, domain};
    let mut fragments: BTreeMap<String, Catalog> = BTreeMap::new();
    for (context, id, text) in catalog.entries() {
        fragments
            .entry(domain(id))
            .or_insert_with(|| Catalog {
                language: catalog.language.clone(),
                ..Catalog::default()
            })
            .insert(context, id, text.to_owned());
    }
    if fragments.is_empty() {
        fragments.insert("common".to_owned(), catalog.clone());
    }
    let wanted: BTreeSet<_> = fragments
        .keys()
        .map(|domain| directory.join(format!("{domain}.json")))
        .collect();
    for (domain, fragment) in fragments {
        write_changed(
            &directory.join(format!("{domain}.json")),
            &fragment.to_json(),
        )?;
    }
    for old in catalog_files(directory)? {
        if !wanted.contains(&old) {
            asterune_platform::fs::remove_file(old)?;
        }
    }
    Ok(())
}

pub fn write(extraction: &Extraction) -> std::io::Result<Vec<(String, usize)>> {
    use super::catalog;
    if !extraction.problems.is_empty() {
        return Err(invalid("Extraction failed. No catalogs were written"));
    }
    for entry in extraction.entries.values() {
        extraction
            .source_message(entry.context.as_deref(), &entry.id)
            .map_err(|error| {
                invalid(format!("{}: {error}; catalogs were not written", entry.id))
            })?;
    }
    let dir = locales_dir();
    let english = english(extraction);
    let mut prepared = Vec::new();
    let mut pruned = Vec::new();
    for (code, _) in catalog::BUILT_IN {
        if *code == "en" {
            continue;
        }
        let (mut catalog, problems) = catalog::read_directory(&dir.join(code), code);
        if !problems.is_empty() {
            return Err(invalid(problems.join("\n")));
        }
        let before = catalog.entries().count();
        catalog
            .messages
            .retain(|id, _| english.get(None, id).is_some());
        for (context, messages) in &mut catalog.contexts {
            messages.retain(|id, _| english.get(Some(context), id).is_some());
        }
        catalog.contexts.retain(|_, messages| !messages.is_empty());
        let language = super::languages::registry()
            .get(code)
            .expect("registered catalog language");
        let problems = super::check_catalog(language, &catalog, &english);
        if !problems.is_empty() {
            return Err(invalid(format!("{code}: {}", problems.join("\n"))));
        }
        let removed = before - catalog.entries().count();
        if removed > 0 {
            pruned.push(((*code).to_owned(), removed));
        }
        prepared.push(catalog);
    }
    write_fragments(&dir.join("en"), &english)?;
    for catalog in prepared {
        write_fragments(&dir.join(&catalog.language), &catalog)?;
    }
    let templates = dir.join("_meta/templates");
    let mut groups: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for entry in template(extraction)["messages"].as_array().unwrap() {
        let id = entry.text("id").unwrap();
        groups
            .entry(catalog::domain(id))
            .or_default()
            .push(entry.clone());
    }
    let wanted: BTreeSet<_> = groups
        .keys()
        .map(|domain| templates.join(format!("{domain}.json")))
        .collect();
    for (domain, messages) in groups {
        let source = serde_json::to_string_pretty(&serde_json::json!({ "messages": messages }))
            .unwrap()
            + "\n";
        write_changed(&templates.join(format!("{domain}.json")), &source)?;
    }
    for old in catalog::catalog_files(&templates)? {
        if !wanted.contains(&old) {
            asterune_platform::fs::remove_file(old)?;
        }
    }
    Ok(pruned)
}
