use serde_json::{Value, json};

pub(super) enum Form {
    Type,
    Global,
}

pub(super) struct Declared {
    pub form: Form,
    pub entry: Value,
}

pub(super) fn read(text: &str) -> Vec<Declared> {
    let mut found = Vec::new();
    let mut summary = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(said) = comment(line) {
            summary.push(said);
            continue;
        }
        let said = std::mem::take(&mut summary);
        let class = line.strip_prefix("declare class ");
        let Some((form, head)) = class
            .or_else(|| line.strip_prefix("type "))
            .map(|head| (Form::Type, head))
            .or_else(|| Some((Form::Global, line.strip_prefix("declare ")?)))
        else {
            continue;
        };
        let name = word(head);
        if name.is_empty() || name == "function" {
            continue;
        }
        let mut entry = json!({ "name": name });
        if let Some(said) = joined(&said) {
            entry["summary"] = json!(said);
        }
        if class.is_some() {
            let mut body = Vec::new();
            if !head.trim_end().ends_with(" end") {
                body.extend(lines.by_ref().take_while(|line| *line != "end"));
            }
            entry["members"] = members(&body.join("\n"));
        } else {
            let mut whole = head.to_owned();
            while depth(&whole) > 0 {
                let Some(more) = lines.next() else { break };
                whole.push('\n');
                whole.push_str(more);
            }
            let value = whole[name.len()..]
                .split_once(['=', ':'])
                .map_or("", |(_, value)| value.trim());
            match value
                .strip_prefix('{')
                .and_then(|value| value.strip_suffix('}'))
                .filter(|body| depth(body) == 0)
            {
                Some(body) => entry["members"] = members(body),
                None => entry["type"] = json!(flat(value)),
            }
        }
        found.push(Declared { form, entry });
    }
    found
}

fn comment(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("---").map(str::trim)
}

fn joined(lines: &[&str]) -> Option<String> {
    let said: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !line.is_empty() && !line.starts_with('@'))
        .collect();
    (!said.is_empty()).then(|| said.join(" "))
}

fn word(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn nesting(text: &str) -> impl Iterator<Item = (char, i32)> {
    let mut open = 0;
    let mut before = ' ';
    text.chars().map(move |c| {
        open += match c {
            '{' | '(' | '[' | '<' => 1,
            '}' | ')' | ']' => -1,
            '>' if before != '-' => -1,
            _ => 0,
        };
        before = c;
        (c, open)
    })
}

fn depth(text: &str) -> i32 {
    text.lines()
        .filter(|line| comment(line).is_none())
        .filter_map(|line| nesting(line).last())
        .map(|(_, open)| open)
        .sum()
}

fn members(body: &str) -> Value {
    let mut out = Vec::new();
    let mut said = Vec::new();
    let mut open = String::new();
    let mut take = |text: &str, said: &mut Vec<&str>| {
        if let Some(mut member) = member(text) {
            if let Some(said) = joined(said) {
                member["summary"] = json!(said);
            }
            out.push(member);
        }
        said.clear();
    };
    for line in body.lines() {
        if open.is_empty()
            && let Some(comment) = comment(line)
        {
            said.push(comment);
            continue;
        }
        for piece in line.split_inclusive(',') {
            open.push_str(piece);
            if depth(&open) == 0 && piece.ends_with(',') {
                take(open.trim_end_matches(','), &mut said);
                open.clear();
            }
        }
        if depth(&open) == 0 && !open.trim().is_empty() {
            take(&open, &mut said);
            open.clear();
        } else if !open.is_empty() {
            open.push('\n');
        }
    }
    Value::Array(out)
}

fn member(text: &str) -> Option<Value> {
    let text = flat(text);
    let text = text.strip_prefix("read ").unwrap_or(&text);
    if let Some(function) = text.strip_prefix("function ") {
        let name = word(function);
        let call = function[name.len()..]
            .replacen("(self, ", "(", 1)
            .replacen("(self)", "()", 1)
            .replacen("): ", ") -> ", 1);
        return Some(json!({ "name": name, "kind": "method", "call": call }));
    }
    let name = match text.strip_prefix('[') {
        Some(key) => &text[..key.find("]:")? + 2],
        None => word(text),
    };
    let value = text[name.len()..].strip_prefix(':')?.trim();
    if name.is_empty() {
        return None;
    }
    let outside: String = nesting(value)
        .filter(|(_, open)| *open == 0)
        .map(|(c, _)| c)
        .collect();
    if value.starts_with(['(', '<']) && outside.contains("->") && !outside.contains('&') {
        return Some(json!({ "name": name, "kind": "method", "call": value }));
    }
    Some(json!({ "name": name, "kind": "property", "valueType": value }))
}
