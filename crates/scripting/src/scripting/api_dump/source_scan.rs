use std::collections::{BTreeMap, BTreeSet};

pub fn balanced(src: &str, at: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(at)? != &open {
        return None;
    }
    let mut depth = 0usize;
    let mut i = at;
    while i < bytes.len() {
        match bytes[i] {
            b'r' if matches!(bytes.get(i + 1), Some(b'"' | b'#')) => {
                let mut hashes = 0;
                let mut j = i + 1;
                while bytes.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if bytes.get(j) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                j += 1;
                'raw: while j < bytes.len() {
                    if bytes[j] == b'"' {
                        let mut k = j + 1;
                        let mut seen = 0;
                        while seen < hashes && bytes.get(k) == Some(&b'#') {
                            seen += 1;
                            k += 1;
                        }
                        if seen == hashes {
                            j = k;
                            break 'raw;
                        }
                    }
                    j += 1;
                }
                i = j;
            }
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'\\' => i += 2,
                        b'"' => break,
                        _ => i += 1,
                    }
                }
                i += 1;
            }
            b'\'' if bytes.get(i + 2) == Some(&b'\'') || bytes.get(i + 1) == Some(&b'\\') => {
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'\\' => i += 2,
                        b'\'' => break,
                        _ => i += 1,
                    }
                }
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let mut nesting = 1usize;
                i += 2;
                while i < bytes.len() && nesting > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        nesting += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        nesting -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            b if b == open => {
                depth += 1;
                i += 1;
            }
            b if b == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn find_word(src: &str, needle: &str, from: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut at = from;
    while let Some(hit) = src.get(at..)?.find(needle) {
        let start = at + hit;
        let end = start + needle.len();
        let before_ok = start == 0 || !ident(bytes[start - 1]);
        let after_ok = bytes.get(end).is_none_or(|b| !ident(*b));
        if before_ok && after_ok {
            return Some(end);
        }
        at = end;
    }
    None
}

pub fn fn_body<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0usize;
    loop {
        let after_name = find_word(src, name, from)?;
        let head = src[..after_name - name.len()].trim_end();
        if head.ends_with("fn") {
            let params = after_name + src[after_name..].find('(')?;
            let params_end = balanced(src, params, b'(', b')')?;
            let brace = params_end + src[params_end..].find('{')?;
            let end = balanced(src, brace, b'{', b'}')?;
            return Some(&src[brace..end]);
        }
        from = after_name;
    }
}

pub fn impl_body<'a>(src: &'a str, type_name: &str) -> Option<&'a str> {
    let mut from = 0usize;
    while let Some(hit) = src.get(from..)?.find("impl UserData for ") {
        let start = from + hit;
        let after = start + "impl UserData for ".len();
        let rest = src[after..].trim_start();
        let named = rest
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default();
        if named == type_name {
            let brace = after + src[after..].find('{')?;
            let end = balanced(src, brace, b'{', b'}')?;
            return Some(&src[brace..end]);
        }
        from = after;
    }
    None
}

pub struct Registration<'a> {
    #[cfg_attr(not(test), allow(dead_code))]
    pub kind: &'a str,
    pub names: Vec<String>,
    pub extent: &'a str,
}

pub fn registrations<'a>(body: &'a str) -> Vec<Registration<'a>> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(hit) = body[from..].find(".add_") {
        let dot = from + hit;
        let receiver_end = body[..dot].trim_end();
        let receiver = receiver_end
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default();
        let name_start = dot + 1;
        let Some(paren_rel) = body[name_start..].find('(') else {
            break;
        };
        let paren = name_start + paren_rel;
        let kind = body[name_start..paren].trim();
        if !matches!(receiver, "methods" | "fields") || !kind.starts_with("add_") {
            from = name_start;
            continue;
        }
        let Some(end) = balanced(body, paren, b'(', b')') else {
            from = paren + 1;
            continue;
        };
        let extent = &body[paren..end];
        let mut names = registration_names(body, paren, extent);
        names.retain(|name| !name.starts_with("__"));
        out.push(Registration {
            kind,
            names,
            extent,
        });
        from = end;
    }
    out
}

fn registration_names(body: &str, paren: usize, extent: &str) -> Vec<String> {
    let first = extent[1..].trim_start();
    if let Some(rest) = first.strip_prefix('"') {
        return match rest.find('"') {
            Some(end) => vec![rest[..end].to_owned()],
            None => Vec::new(),
        };
    }
    let ident: String = first
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() || !first[ident.len()..].trim_start().starts_with(',') {
        return Vec::new();
    }

    let mut names = Vec::new();
    let mut from = 0usize;
    while let Some(after_for) = find_word(&body[..paren], "for", from) {
        let head_end = body[after_for..paren].find('[').map(|d| after_for + d);
        let Some(bracket) = head_end else { break };
        let head = &body[after_for..bracket];
        let binds = head
            .split(" in ")
            .next()
            .unwrap_or_default()
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')');
        let first_bind = binds.split(',').next().unwrap_or_default().trim();
        if first_bind == ident
            && head.trim_end().ends_with("in")
            && let Some(bracket_end) = balanced(body, bracket, b'[', b']')
        {
            let loop_brace = body[bracket_end..paren].find('{').map(|d| bracket_end + d);
            let encloses = loop_brace
                .and_then(|brace| balanced(body, brace, b'{', b'}'))
                .is_some_and(|end| end > paren);
            if encloses {
                names = string_literals_at_element_starts(&body[bracket..bracket_end]);
            }
        }
        from = after_for;
    }
    names
}

fn string_literals_at_element_starts(array: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = array.as_bytes();
    let mut i = 1usize;
    let mut element_start = true;
    while i < bytes.len().saturating_sub(1) {
        match bytes[i] {
            b'(' | b'[' => {
                if let Some(end) = balanced(
                    array,
                    i,
                    bytes[i],
                    if bytes[i] == b'(' { b')' } else { b']' },
                ) {
                    if element_start
                        && let Some(first) = string_literals_at_element_starts(&format!(
                            "[{}",
                            &array[i + 1..end - 1]
                        ))
                        .first()
                    {
                        out.push(first.clone());
                    }
                    i = end;
                    element_start = false;
                    continue;
                }
                i += 1;
            }
            b'"' if element_start => {
                let rest = &array[i + 1..];
                if let Some(end) = rest.find('"') {
                    out.push(rest[..end].to_owned());
                    i += end + 2;
                    element_start = false;
                    continue;
                }
                i += 1;
            }
            b',' => {
                element_start = true;
                i += 1;
            }
            b if b.is_ascii_whitespace() => i += 1,
            _ => {
                element_start = false;
                i += 1;
            }
        }
    }
    out
}

pub fn closure_parameter_names(extent: &str) -> Option<Vec<String>> {
    let bar = extent.find('|')?;
    let close = extent[bar + 1..].find('|')? + bar + 1;
    let pattern = &extent[bar + 1..close];
    let mut parts = split_commas(pattern);
    if parts.is_empty() {
        return None;
    }
    parts.remove(0);
    if parts.first().is_some_and(|p| p.trim() == "this") {
        parts.remove(0);
    }
    let args = parts.join(",");
    let args = args.trim();
    let pattern = match split_at_ascription(args) {
        Some((before, _)) => before.trim(),
        None => args,
    };
    if pattern.is_empty() || pattern == "()" || pattern == "_" {
        return Some(Vec::new());
    }
    let inner = pattern
        .strip_prefix('(')
        .and_then(|p| p.strip_suffix(')'))
        .unwrap_or(pattern);
    let names: Vec<String> = split_commas(inner)
        .into_iter()
        .map(|part| part.trim().trim_start_matches('_').to_owned())
        .collect();
    if names
        .iter()
        .any(|n| n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return None;
    }
    Some(names)
}

fn split_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, byte) in input.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'<' | b'{' => depth += 1,
            b')' | b']' | b'>' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(&input[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if start < input.len() {
        parts.push(&input[start..]);
    }
    parts.into_iter().filter(|p| !p.trim().is_empty()).collect()
}

fn split_at_ascription(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'<' | b'{' => depth += 1,
            b')' | b']' | b'>' | b'}' => depth -= 1,
            b':' if depth == 0 => {
                if bytes.get(i + 1) == Some(&b':') {
                    i += 2;
                    continue;
                }
                return Some((&input[..i], &input[i + 1..]));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub fn class_guards(extent: &str, helpers: &BTreeMap<String, Vec<String>>) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();

    for needle in ["this.only(", "this.only_one_of("] {
        let mut from = 0usize;
        while let Some(hit) = extent[from..].find(needle) {
            let open = from + hit + needle.len() - 1;
            from = open + 1;
            let Some(close) = balanced(extent, open, b'(', b')') else {
                continue;
            };
            let arguments = &extent[open + 1..close - 1];
            let list = match arguments.find(']') {
                Some(end) if needle.ends_with("one_of(") => &arguments[..end],
                _ => arguments.split(',').next().unwrap_or_default(),
            };
            classes.extend(class_ids(list));
        }
    }
    for needle in ["this.class == ", "this.class != "] {
        let mut from = 0usize;
        while let Some(hit) = extent[from..].find(needle) {
            let at = from + hit + needle.len();
            from = at;
            classes.extend(class_ids(&extent[at..]).into_iter().take(1));
        }
    }

    for (helper, helper_classes) in helpers {
        let needle = format!("{helper}(this");
        let mut from = 0usize;
        while let Some(hit) = extent[from..].find(&needle) {
            let at = from + hit;
            from = at + needle.len();
            if extent[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
            {
                classes.extend(helper_classes.iter().cloned());
                break;
            }
        }
    }

    classes
}

pub fn guard_helpers(sources: &[&str]) -> BTreeMap<String, Vec<String>> {
    let mut helpers = BTreeMap::new();
    for src in sources {
        let mut from = 0usize;
        while let Some(hit) = src[from..].find("(this: &LuaServiceObject") {
            let at = from + hit;
            let name: String = src[..at]
                .trim_end()
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            from = at + 1;
            if name.is_empty() {
                continue;
            }
            let Some(body) = fn_body(src, &name) else {
                continue;
            };
            let classes = class_guards(body, &BTreeMap::new());
            if !classes.is_empty() {
                helpers.insert(name, classes.into_iter().collect());
            }
        }
    }
    helpers
}

fn class_ids(text: &str) -> Vec<String> {
    text.split("ClassId::")
        .skip(1)
        .map(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}
