use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewrite {
    pub file: String,
    /// Its line, from 1.
    pub line: usize,
    pub from: String,
    pub to: String,
    pub(super) source: String,
    pub(super) start: usize,
    pub(super) end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ByHand {
    pub file: String,
    pub line: usize,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Requires {
    pub rewrites: Vec<Rewrite>,
    pub by_hand: Vec<ByHand>,
}

type Module = (String, Vec<String>);

const HOMES: [(&str, &str); 3] = [
    ("@shared", "Shared"),
    ("@server", "Server"),
    ("@client", "Client"),
];

fn module_of(relative: &str) -> Option<Module> {
    let mut parts: Vec<String> = relative.split('/').map(str::to_owned).collect();
    let root = parts.first()?.clone();
    if !crate::layout::GAME_ROOTS.contains(&root.as_str()) || parts.len() < 2 {
        return None;
    }
    parts.remove(0);
    let last = parts.pop()?;
    let stem = [
        ".server.astra",
        ".client.astra",
        ".script.astra",
        ".component.astra",
        ".system.astra",
        ".astra",
    ]
    .iter()
    .find_map(|extension| last.strip_suffix(extension))?
    .to_owned();
    if stem != "init" {
        parts.push(stem);
    }
    if parts.is_empty() {
        return None;
    }
    Some((root, parts))
}

fn target(specifier: &str, from: Option<&Module>) -> Option<Module> {
    for (alias, root) in HOMES {
        if let Some(rest) = specifier
            .strip_prefix(alias)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            return Some((
                root.to_owned(),
                rest.split('/').map(str::to_owned).collect(),
            ));
        }
    }
    let (root, path) = from?;
    let (mut base, mut rest) = if let Some(rest) = specifier.strip_prefix("@self/") {
        (path.clone(), rest)
    } else if specifier.starts_with("./") || specifier.starts_with("../") {
        (path[..path.len() - 1].to_vec(), specifier)
    } else {
        return None;
    };
    loop {
        if let Some(next) = rest.strip_prefix("./") {
            rest = next;
        } else if let Some(next) = rest.strip_prefix("../") {
            base.pop()?;
            rest = next;
        } else {
            break;
        }
    }
    base.extend(
        rest.split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_owned),
    );
    (!base.is_empty()).then(|| (root.clone(), base))
}

fn moved_specifier(module: &Module, moved: &[Module], package: &str) -> Option<String> {
    is_moved(module, moved).then(|| format!("{package}/{}", module.1.join("/")))
}

fn is_moved(module: &Module, moved: &[Module]) -> bool {
    moved
        .iter()
        .any(|(root, path)| *root == module.0 && module.1.starts_with(path))
}

fn long_bracket(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    if bytes.get(at) != Some(&b'[') {
        return None;
    }
    let level = bytes[at + 1..]
        .iter()
        .take_while(|byte| **byte == b'=')
        .count();
    (bytes.get(at + 1 + level) == Some(&b'[')).then_some((level + 2, level))
}

fn long_close(bytes: &[u8], from: usize, level: usize) -> usize {
    let mut at = from;
    while at < bytes.len() {
        if bytes[at] == b']'
            && bytes[at + 1..].iter().take(level).all(|byte| *byte == b'=')
            && bytes.get(at + 1 + level) == Some(&b']')
        {
            return at + level + 2;
        }
        at += 1;
    }
    bytes.len()
}

fn string_requires(text: &str) -> Vec<(usize, usize, usize)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    while at < bytes.len() {
        match bytes[at] {
            b'-' if bytes.get(at + 1) == Some(&b'-') => {
                at += 2;
                if let Some((open, level)) = long_bracket(bytes, at) {
                    at = long_close(bytes, at + open, level);
                } else {
                    while at < bytes.len() && bytes[at] != b'\n' {
                        at += 1;
                    }
                }
            }
            b'[' if long_bracket(bytes, at).is_some() => {
                let (open, level) = long_bracket(bytes, at).expect("checked");
                at = long_close(bytes, at + open, level);
            }
            quote @ (b'"' | b'\'' | b'`') => {
                at += 1;
                while at < bytes.len()
                    && bytes[at] != quote
                    && (quote == b'`' || bytes[at] != b'\n')
                {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            byte if word(byte) => {
                let start = at;
                while at < bytes.len() && word(bytes[at]) {
                    at += 1;
                }
                if &text[start..at] != "require" || (start > 0 && bytes[start - 1] == b'.') {
                    continue;
                }
                let mut rest = text[at..].trim_start();
                if let Some(inner) = rest.strip_prefix('(') {
                    rest = inner.trim_start();
                }
                let Some(quote) = rest
                    .chars()
                    .next()
                    .filter(|quote| *quote == '"' || *quote == '\'')
                else {
                    continue;
                };
                let open = text.len() - rest.len() + 1;
                let Some(length) = text[open..].find([quote, '\n']) else {
                    continue;
                };
                if !text[open + length..].starts_with(quote) {
                    continue;
                }
                let line = text[..start].matches('\n').count() + 1;
                out.push((open, open + length, line));
                at = open + length + 1;
            }
            _ => at += 1,
        }
    }
    out
}

fn instance_requires(text: &str, names: &[&str]) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| {
            let Some(at) = line.find("require(") else {
                return false;
            };
            let argument = line[at + "require(".len()..].trim_start();
            !argument.starts_with('"')
                && !argument.starts_with('\'')
                && names.iter().any(|name| {
                    argument.match_indices(name).any(|(index, _)| {
                        let before = argument[..index].chars().next_back();
                        let after = argument[index + name.len()..].chars().next();
                        before.is_none_or(|c| !c.is_alphanumeric() && c != '_')
                            && after.is_none_or(|c| !c.is_alphanumeric() && c != '_')
                    })
                })
        })
        .map(|(index, line)| (index + 1, line.trim().to_owned()))
        .collect()
}

pub(super) fn plan(
    root: &Path,
    package: &str,
    code: &[String],
    moved_to: &dyn Fn(&str) -> Option<String>,
) -> Requires {
    let moved: Vec<Module> = code
        .iter()
        .filter_map(|path| {
            let mut parts = path.split('/').map(str::to_owned);
            let root = parts.next()?;
            Some((root, parts.collect()))
        })
        .collect();
    let names: Vec<&str> = code
        .iter()
        .filter_map(|path| path.rsplit('/').next())
        .collect();
    let mut out = Requires::default();
    for file in crate::layout::references::project_files(root) {
        if file
            .extension()
            .is_none_or(|extension| extension != "astra")
        {
            continue;
        }
        let relative = crate::layout::relative_path(root, &file);
        if relative.starts_with(super::LOCAL_PACKAGES) || relative.starts_with("Packages/") {
            continue;
        }
        let Ok(text) = asterune_platform::fs::read_to_string(&file) else {
            continue;
        };
        let landing = moved_to(&relative);
        let requirer = module_of(&relative);
        let requirer_moved = landing.is_some();
        let shown = landing.clone().unwrap_or_else(|| relative.clone());
        for (start, end, line) in string_requires(&text) {
            let specifier = &text[start..end];
            let Some(module) = target(specifier, requirer.as_ref()) else {
                continue;
            };
            let relative_path = !specifier.starts_with('@');
            let to = match (requirer_moved, is_moved(&module, &moved)) {
                (true, true) if relative_path => None,
                (_, true) => moved_specifier(&module, &moved, package),
                (true, false) if relative_path => HOMES
                    .iter()
                    .find(|(_, home)| *home == module.0)
                    .map(|(alias, _)| format!("{alias}/{}", module.1.join("/"))),
                _ => None,
            };
            if let Some(to) = to.filter(|to| to != specifier) {
                out.rewrites.push(Rewrite {
                    file: shown.clone(),
                    line,
                    from: specifier.to_owned(),
                    to,
                    source: relative.clone(),
                    start,
                    end,
                });
            }
        }
        if !requirer_moved {
            for (line, text) in instance_requires(&text, &names) {
                out.by_hand.push(ByHand {
                    file: shown.clone(),
                    line,
                    text,
                });
            }
        }
    }
    out
}

pub(super) fn apply(root: &Path, rewrites: &[Rewrite]) -> Result<(), std::io::Error> {
    let mut files: Vec<&str> = rewrites
        .iter()
        .map(|rewrite| rewrite.file.as_str())
        .collect();
    files.sort();
    files.dedup();
    for file in &files {
        let path = root.join(file);
        let mut text = asterune_platform::fs::read_to_string(&path)?;
        let mut edits: Vec<&Rewrite> = rewrites
            .iter()
            .filter(|rewrite| rewrite.file == *file)
            .collect();
        edits.sort_by_key(|rewrite| std::cmp::Reverse(rewrite.start));
        for edit in edits {
            if text.get(edit.start..edit.end) == Some(edit.from.as_str()) {
                text.replace_range(edit.start..edit.end, &edit.to);
            }
        }
        asterune_platform::fs::write(&path, text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(root: &str, path: &str) -> Module {
        (
            root.to_owned(),
            path.split('/').map(str::to_owned).collect(),
        )
    }

    #[test]
    fn file_paths_resolve_modules_and_requires() {
        assert_eq!(
            module_of("Shared/Combat/init.astra"),
            Some(module("Shared", "Combat"))
        );
        assert_eq!(
            module_of("Server/Main.server.astra"),
            Some(module("Server", "Main"))
        );
        assert_eq!(
            module_of("Server/Tick.script.astra"),
            Some(module("Server", "Tick")),
            "a game-wide script is its stem, as any other"
        );
        assert_eq!(module_of("scenes/Main/Thing.astra"), None);
        let weapons = module("Shared", "Combat/Weapons");
        assert_eq!(
            target("./Armor", Some(&weapons)),
            Some(module("Shared", "Combat/Armor"))
        );
        assert_eq!(
            target("../Util", Some(&weapons)),
            Some(module("Shared", "Util"))
        );
        assert_eq!(
            target("@self/Data", Some(&weapons)),
            Some(module("Shared", "Combat/Weapons/Data"))
        );
        assert_eq!(target("@server/Main", None), Some(module("Server", "Main")));
        assert_eq!(target("../../../Nowhere", Some(&weapons)), None);
        assert_eq!(target("@me/kit", Some(&weapons)), None);
    }

    #[test]
    fn requires_are_found_by_string_and_by_instance() {
        let text = "local A = require(\"@shared/A\")\nlocal B = require( './B' )\nlocal C = require(script.Parent.Combat)\nlocal prequire = 1\n";
        let found: Vec<&str> = string_requires(text)
            .iter()
            .map(|(start, end, _)| &text[*start..*end])
            .collect();
        assert_eq!(found, ["@shared/A", "./B"]);
        assert_eq!(string_requires(text)[1].2, 2);
        assert_eq!(
            instance_requires(text, &["Combat"]),
            [(3, "local C = require(script.Parent.Combat)".to_owned())]
        );
        assert!(
            instance_requires(text, &["Comb"]).is_empty(),
            "a whole name"
        );
    }

    #[test]
    fn requires_in_comments_and_strings_are_not_code() {
        let text = "-- require(\"@shared/Comment\")\n--[==[ require(\"@shared/Block\") ]==]\nlocal s = [[\nrequire(\"@shared/Long\")\n]]\nlocal q = \"require('@shared/Quoted')\"\nlocal D = require \"@shared/D\"\nlocal E = require('@shared/E')\n";
        let found: Vec<&str> = string_requires(text)
            .iter()
            .map(|(start, end, _)| &text[*start..*end])
            .collect();
        assert_eq!(found, ["@shared/D", "@shared/E"]);
        assert_eq!(
            string_requires(text)[0].2,
            7,
            "lines count past long strings"
        );
    }
}
