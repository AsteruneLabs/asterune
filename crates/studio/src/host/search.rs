use std::borrow::Cow;
use std::collections::HashMap;

use asterune_game_core::Payload;
use asterune_game_core::instance::{InstanceArena, InstanceComponent, InstanceId};
use regex_automata::meta::Regex;
use regex_automata::util::syntax;
use serde_json::{Value, json};

use crate::StudioProject;

const LINE_TEXT: usize = 240;
const LEAD: usize = 60;
const COUNT_CAP: usize = 10_000;

#[derive(Clone, Hash, PartialEq)]
pub(super) struct IndexRow {
    id: InstanceId,
    name: String,
    class: &'static str,
    depth: usize,
    parent: InstanceId,
    tags: Vec<String>,
    components: Vec<Cow<'static, str>>,
    traits: Vec<&'static str>,
    shared: bool,
    look: Option<(&'static str, &'static str)>,
}

impl IndexRow {
    fn json(&self) -> Value {
        let mut row = serde_json::Map::new();
        row.insert("id".into(), json!(self.id));
        row.insert("name".into(), json!(self.name));
        row.insert("class".into(), json!(self.class));
        row.insert("depth".into(), json!(self.depth));
        row.insert("parent".into(), json!(self.parent));
        if !self.tags.is_empty() {
            row.insert("tags".into(), json!(self.tags));
        }
        if !self.components.is_empty() {
            row.insert("components".into(), json!(self.components));
        }
        if !self.traits.is_empty() {
            row.insert("is".into(), json!(self.traits));
        }
        if self.shared {
            row.insert("shared".into(), json!(true));
        }
        if let Some((icon, tint)) = self.look {
            row.insert("icon".into(), json!(icon));
            row.insert("tint".into(), json!(tint));
        }
        Value::Object(row)
    }
}

#[derive(Default)]
pub(super) struct SentIndex {
    revision: Option<(u64, u64, InstanceId, usize)>,
    stamp: String,
    rows: Vec<IndexRow>,
}

pub(super) fn index(
    project: &StudioProject,
    payload: &Value,
    sent: &std::cell::RefCell<SentIndex>,
) -> Value {
    let document = project.document();
    let arena = document.arena();
    let root = document.root();
    let since = payload.text("since");
    let revision = (
        document.load_token(),
        document.revision(),
        root,
        arena.len(),
    );
    let mut sent = sent.borrow_mut();
    if sent.revision == Some(revision) && since == Some(sent.stamp.as_str()) {
        return json!({ "stamp": sent.stamp, "same": true });
    }
    let shared = project.shared_ids();
    let store = arena.components();
    let mut components: HashMap<InstanceId, Vec<String>> = HashMap::new();
    for key in store.keys() {
        let name = store.name(key);
        for id in arena.component_instances(key) {
            components.entry(id).or_default().push(name.to_owned());
        }
    }

    let mut rows = Vec::with_capacity(arena.len());
    let mut stack: Vec<(InstanceId, usize, InstanceId)> = arena
        .get(root)
        .map(|node| node.children.iter().rev().map(|&id| (id, 0, 0)).collect())
        .unwrap_or_default();
    while let Some((id, depth, parent)) = stack.pop() {
        let Some(node) = arena.get(id) else {
            continue;
        };
        let mut held: Vec<Cow<'static, str>> = arena
            .builtin_kinds(id)
            .into_iter()
            .map(|kind| Cow::Borrowed(kind.name()))
            .collect();
        if let Some(extra) = components.remove(&id) {
            held.extend(extra.into_iter().map(Cow::Owned));
        }
        held.extend(arena.orphan_components_of(id).into_iter().map(Cow::Owned));
        rows.push(IndexRow {
            id,
            name: node.name.clone(),
            class: node.class.name(),
            depth,
            parent,
            tags: node.tags.iter().cloned().collect(),
            components: held,
            traits: traits(arena, id, node),
            shared: shared.contains(&id),
            look: asterune_game_core::instance::composition::icon(arena, id),
        });
        for &child in node.children.iter().rev() {
            stack.push((child, depth + 1, id));
        }
    }
    let stamp = super::rows::key(&rows);
    let held_by_caller = since == Some(sent.stamp.as_str()) && sent.revision.is_some();
    let answer = if since == Some(stamp.as_str()) {
        json!({ "stamp": stamp, "same": true })
    } else if held_by_caller {
        let plan = super::rows::plan(&sent.rows, &rows, |row| row.id, IndexRow::json);
        json!({ "stamp": stamp, "plan": plan })
    } else {
        let all: Vec<Value> = rows.iter().map(IndexRow::json).collect();
        json!({ "stamp": stamp, "rows": all })
    };
    *sent = SentIndex {
        revision: Some(revision),
        stamp,
        rows,
    };
    answer
}

fn pattern(payload: &Value) -> Result<Option<Regex>, String> {
    let raw = payload.text("query").unwrap_or_default();
    let regex = payload.flag("regex");
    let query = if regex { raw } else { raw.trim() };
    if query.is_empty() {
        return Ok(None);
    }
    let mut pattern = if regex {
        query.to_owned()
    } else {
        regex_syntax::escape(query)
    };
    if payload.flag("wholeWord") {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    Regex::builder()
        .syntax(syntax::Config::new().case_insensitive(!payload.flag("caseSensitive")))
        .build(&pattern)
        .map(Some)
        .map_err(|error| {
            let text = error
                .syntax_error()
                .map_or_else(|| error.to_string(), ToString::to_string);
            let line = text.lines().last().unwrap_or(&text).trim();
            let reason = line.strip_prefix("error: ").unwrap_or(line);
            let mut letters = reason.chars();
            letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(letters)
                .collect()
        })
}

fn floor_boundary(text: &str, mut at: usize) -> usize {
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn ceil_boundary(text: &str, mut at: usize) -> usize {
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

fn excerpt(line: &str, spans: &[(usize, usize)]) -> (String, Vec<[usize; 2]>) {
    let lead = line.len() - line.trim_start().len();
    let tail = line.trim_end().len().max(lead);
    let mut from = lead;
    let mut to = tail;
    let mut prefix = "";
    let mut suffix = "";
    if to - from > LINE_TEXT {
        let first = spans.first().map_or(from, |span| span.0);
        if first > from + LEAD {
            from = floor_boundary(line, first - LEAD);
            prefix = "…";
        }
        if to - from > LINE_TEXT {
            to = ceil_boundary(line, from + LINE_TEXT);
            suffix = "…";
        }
    }
    let text = format!("{prefix}{}{suffix}", &line[from..to]);
    let shift = prefix.len();
    let ranges = spans
        .iter()
        .filter(|(start, end)| *start >= from && *end <= to && end > start)
        .map(|(start, end)| [start - from + shift + 1, end - from + shift])
        .collect();
    (text, ranges)
}

pub(super) fn find_in_scripts(
    arena: &InstanceArena,
    code: &[(u64, String, String)],
    payload: &Value,
) -> Value {
    let limit = payload.uint("limit").unwrap_or(500).clamp(1, 5000) as usize;
    let regex = match pattern(payload) {
        Ok(Some(regex)) => regex,
        Ok(None) => {
            return json!({ "rows": [], "truncated": false, "total": 0, "scripts": 0 });
        }
        Err(error) => {
            return json!({
                "rows": [], "truncated": false, "total": 0, "scripts": 0, "error": error,
            });
        }
    };

    let mut scripts: Vec<(String, u64, std::borrow::Cow<'_, str>, &str, &str)> = arena
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Script(script) => Some((
                arena
                    .full_name(node.id)
                    .unwrap_or_else(|| node.name.clone()),
                node.id,
                std::borrow::Cow::Borrowed(node.name.as_str()),
                node.class.name(),
                script.source.as_str(),
            )),
            _ => None,
        })
        .collect();
    scripts.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, path, source) in code {
        let file = std::path::Path::new(path);
        scripts.push((
            path.clone(),
            *id,
            std::borrow::Cow::Owned(super::code::display_name(file)),
            super::code::code_class(file),
            source.as_str(),
        ));
    }

    let mut rows = Vec::new();
    let mut truncated = false;
    let mut total = 0usize;
    let mut touched = 0usize;
    'scripts: for (path, id, name, class, source) in scripts {
        let mut hit = false;
        for (index, line) in source.lines().enumerate() {
            let spans: Vec<(usize, usize)> = regex
                .find_iter(line)
                .filter(|found| found.end() > found.start())
                .map(|found| (found.start(), found.end()))
                .collect();
            if spans.is_empty() {
                continue;
            }
            total += spans.len();
            if !hit {
                hit = true;
                touched += 1;
            }
            if rows.len() >= limit {
                truncated = true;
                if total >= COUNT_CAP {
                    break 'scripts;
                }
                continue;
            }
            let (text, ranges) = excerpt(line, &spans);
            let column = line[..spans[0].0].chars().count() + 1;
            rows.push(json!({
                "id": id,
                "script": name,
                "class": class,
                "path": path,
                "line": index + 1,
                "column": column,
                "text": text,
                "ranges": ranges,
                "count": spans.len(),
            }));
        }
    }
    json!({
        "rows": rows,
        "truncated": truncated,
        "total": total,
        "scripts": touched,
    })
}

fn traits(
    arena: &asterune_game_core::instance::InstanceArena,
    id: InstanceId,
    node: &asterune_game_core::instance::InstanceNode,
) -> Vec<&'static str> {
    let mut out = Vec::new();
    if let Some(object) = arena.object(id) {
        if object.geometry.is_some() {
            out.push("shape");
        }
        if object.body.is_some() {
            out.push("body");
        }
        if let Some(collider) = &object.collider {
            out.push("collider");
            if collider.sensor {
                out.push("trigger");
            }
        }
        let bare = object.kinds().next().is_none();
        if object.geometry.is_none() && !node.children.is_empty() {
            out.push("group");
        }
        if bare && node.children.is_empty() {
            out.push("empty");
        }
    }
    if node.class.is_a("GuiObject") || node.class.is_a("GuiLayerCollector") {
        out.push("ui");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn excerpt_dedent_adjusts_match_ranges() {
        let (text, ranges) = excerpt("\t\tlocal wall = 1", &[(8, 12)]);
        assert_eq!(text, "local wall = 1");
        assert_eq!(ranges, vec![[7, 10]]);
        assert_eq!(&text[6..10], "wall");
    }

    #[test]
    fn long_line_is_cut_around_first_match() {
        let line = format!("{}needle{}", "a".repeat(400), "b".repeat(400));
        let (text, ranges) = excerpt(&line, &[(400, 406)]);
        assert!(text.starts_with('…') && text.ends_with('…'), "{text}");
        let [from, to] = ranges[0];
        assert_eq!(&text[from - 1..to], "needle");
    }
}
