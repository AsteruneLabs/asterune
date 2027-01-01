use crate::analysis::Diagnostic;
use crate::env::GlobalEnv;
use crate::lexer::{self, TokenKind};
use crate::text::Span;

pub fn reindent(source: &str, unit: &str) -> String {
    let lexed = lexer::lex(source);
    let starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let line_of = |offset: u32| match starts.binary_search(&(offset as usize)) {
        Ok(line) => line,
        Err(next) => next - 1,
    };
    let lines: Vec<&str> = source.split('\n').collect();
    let mut verbatim = vec![false; lines.len()];
    let spans = lexed
        .tokens
        .iter()
        .filter(|token| token.kind == TokenKind::LongString)
        .map(|token| token.span)
        .chain(lexed.comments.iter().map(|comment| comment.span));
    for span in spans {
        let (first, last) = (line_of(span.start), line_of(span.end.saturating_sub(1)));
        for line in first + 1..=last.min(lines.len().saturating_sub(1)) {
            verbatim[line] = true;
        }
    }
    let mut by_line: Vec<Vec<TokenKind>> = vec![Vec::new(); lines.len()];
    for token in &lexed.tokens {
        let line = line_of(token.span.start);
        if line < by_line.len() {
            by_line[line].push(token.kind);
        }
    }
    let opens = |kind: TokenKind| {
        matches!(
            kind,
            TokenKind::Function
                | TokenKind::Then
                | TokenKind::Do
                | TokenKind::Repeat
                | TokenKind::LeftBrace
                | TokenKind::LeftParen
                | TokenKind::LeftBracket
                | TokenKind::Else
        )
    };
    let closes = |kind: TokenKind| {
        matches!(
            kind,
            TokenKind::End
                | TokenKind::Until
                | TokenKind::RightBrace
                | TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::Else
                | TokenKind::Elseif
        )
    };
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let depth = |stack: &[(usize, usize)]| {
        let mut levels = 0;
        let mut last = None;
        for (line, extra) in stack {
            if last != Some(*line) {
                levels += 1 + extra;
                last = Some(*line);
            }
        }
        levels
    };
    let mut out = Vec::with_capacity(lines.len());
    for (number, line) in lines.iter().enumerate() {
        let tokens = &by_line[number];
        let mut index = 0;
        let mut closed_extra = 0;
        while index < tokens.len() && closes(tokens[index]) {
            if let Some((_, extra)) = stack.pop() {
                closed_extra = extra;
            }
            if opens(tokens[index]) {
                break;
            }
            index += 1;
        }
        let continued = usize::from(tokens.first() == Some(&TokenKind::PipeForward));
        let indent = unit.repeat(depth(&stack) + continued + closed_extra);
        let text = line.trim_end();
        if verbatim[number] {
            out.push(line.trim_end_matches('\r').to_owned());
        } else if text.trim().is_empty() {
            out.push(String::new());
        } else {
            out.push(format!("{indent}{}", text.trim_start()));
        }
        let rest = if index < tokens.len() && opens(tokens[index]) && closes(tokens[index]) {
            stack.push((number, continued));
            &tokens[index + 1..]
        } else {
            &tokens[index..]
        };
        for &kind in rest {
            if closes(kind) {
                stack.pop();
            }
            if opens(kind) {
                stack.push((number, continued));
            }
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

pub fn organize_imports(source: &str) -> Option<String> {
    let lines: Vec<&str> = source.lines().collect();
    let import = |line: &str| {
        let line = line.trim();
        line.starts_with("local ")
            && (line.contains("= game:GetService(") || line.contains("= require("))
    };
    let start = lines.iter().position(|line| import(line))?;
    if lines[..start].iter().any(|line| {
        let line = line.trim();
        !(line.is_empty() || line.starts_with("--"))
    }) {
        return None;
    }
    let end = start
        + lines[start..]
            .iter()
            .take_while(|line| import(line) || line.trim().is_empty())
            .count();
    let block: Vec<&str> = lines[start..end]
        .iter()
        .copied()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let mut services: Vec<&str> = block
        .iter()
        .copied()
        .filter(|line| line.contains("game:GetService("))
        .collect();
    let mut requires: Vec<&str> = block
        .iter()
        .copied()
        .filter(|line| !line.contains("game:GetService("))
        .collect();
    let key = |line: &&str| line.trim().to_lowercase();
    services.sort_by_key(key);
    services.dedup();
    requires.sort_by_key(key);
    requires.dedup();
    let mut sorted: Vec<&str> = services;
    if !sorted.is_empty() && !requires.is_empty() {
        sorted.push("");
    }
    sorted.extend(requires);
    let trailing = lines[start..end]
        .last()
        .is_some_and(|line| line.trim().is_empty());
    if trailing {
        sorted.push("");
    }
    if sorted == lines[start..end] {
        return None;
    }
    let mut out: Vec<&str> = lines[..start].to_vec();
    out.extend(sorted);
    out.extend(&lines[end..]);
    let mut text = out.join("\n");
    if source.ends_with('\n') {
        text.push('\n');
    }
    Some(text)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub title: String,
    pub edits: Vec<(Span, String)>,
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (previous + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            previous = here;
        }
    }
    row[b.len()]
}

pub fn quick_fixes(source: &str, env: &GlobalEnv, diagnostic: &Diagnostic) -> Vec<Fix> {
    let (span, code, message) = (
        diagnostic.span,
        diagnostic.code,
        diagnostic.message.as_str(),
    );
    let mut fixes = Vec::new();
    let quoted = message.split('\'').nth(1).unwrap_or_default().to_owned();
    match code {
        "unknown-global" if !quoted.is_empty() => {
            let service = env
                .class_named(&quoted)
                .is_some_and(|class| env.class(class).service);
            if service {
                let line_starts: Vec<usize> = std::iter::once(0)
                    .chain(source.match_indices('\n').map(|(at, _)| at + 1))
                    .collect();
                let lines: Vec<&str> = source.lines().collect();
                let header = lines
                    .iter()
                    .take_while(|line| line.trim_start().starts_with("--"))
                    .count();
                let fetch = format!("local {quoted} = game:GetService(\"{quoted}\")\n");
                let at_line =
                    |line: usize| line_starts.get(line).copied().unwrap_or(source.len()) as u32;
                let (at, text) = match lines
                    .iter()
                    .rposition(|line| line.contains("= game:GetService("))
                {
                    Some(line) => (at_line(line + 1), fetch),
                    None if header > 0 => (at_line(header), fetch),
                    None => (0, format!("{fetch}\n")),
                };
                fixes.push(Fix {
                    title: format!("Get the {quoted} service"),
                    edits: vec![(Span::new(at, at), text)],
                });
            }
            let mut near: Vec<(usize, &String)> = env
                .globals
                .keys()
                .filter(|name| **name != quoted)
                .map(|name| (distance(&quoted.to_lowercase(), &name.to_lowercase()), name))
                .filter(|(distance, _)| *distance <= 2)
                .collect();
            near.sort();
            for (_, name) in near.into_iter().take(3) {
                fixes.push(Fix {
                    title: format!("Change to {name}"),
                    edits: vec![(span, name.clone())],
                });
            }
        }
        "unused" => {
            let name: String = source
                .get(span.start as usize..)
                .unwrap_or_default()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() && !name.starts_with('_') {
                fixes.push(Fix {
                    title: format!("Mark {name} unused (_{name})"),
                    edits: vec![(Span::new(span.start, span.start), "_".to_owned())],
                });
            }
        }
        _ => {}
    }
    fixes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_indentation_increases_one_level_per_line() {
        let source = "local function f()\nif x then\nfoo(function()\nbar()\nend)\nelseif y then\nlocal t = {\n1,\n}\nelse\nreturn [[\n  kept\n]]\nend\nend   \n\n\n";
        assert_eq!(
            reindent(source, "\t"),
            "local function f()\n\tif x then\n\t\tfoo(function()\n\t\t\tbar()\n\t\tend)\n\telseif y then\n\t\tlocal t = {\n\t\t\t1,\n\t\t}\n\telse\n\t\treturn [[\n  kept\n]]\n\tend\nend\n"
        );
    }

    #[test]
    fn pipeline_stages_indent_one_level() {
        let source = "local function f(rows)\nreturn rows\n|> Array.filter(keep)\n|> Array.map(function(row)\nreturn row.id\nend)\nend\n";
        assert_eq!(
            reindent(source, "  "),
            "local function f(rows)\n  return rows\n    |> Array.filter(keep)\n    |> Array.map(function(row)\n      return row.id\n    end)\nend\n"
        );
    }

    #[test]
    fn imports_are_sorted_services_first() {
        let source = "--!strict\nlocal Util = require(script.Util)\nlocal Players = game:GetService(\"Players\")\nlocal Http = game:GetService(\"Http\")\n\nprint(1)\n";
        assert_eq!(
            organize_imports(source).unwrap(),
            "--!strict\nlocal Http = game:GetService(\"Http\")\nlocal Players = game:GetService(\"Players\")\n\nlocal Util = require(script.Util)\n\nprint(1)\n"
        );
        assert!(organize_imports("print(1)\n").is_none());
    }

    fn env() -> GlobalEnv {
        crate::build_env(&[(
            "test.d.astra",
            "declare class Instance end\n--- @service\ndeclare class Players extends Instance end\ndeclare workspace: Instance\ndeclare function print(...: any): ()\n",
        )])
    }

    fn problem(span: Span, code: &'static str, message: &str) -> Diagnostic {
        Diagnostic {
            span,
            severity: crate::analysis::Severity::Warning,
            code,
            message: message.to_owned(),
            tag: None,
        }
    }

    #[test]
    fn fixes_typo_and_marks_unused() {
        let env = env();
        let source = "print(wrokspace)\nlocal count = 1\n";
        let typo = Span::new(6, 15);
        let fixes = quick_fixes(
            source,
            &env,
            &problem(typo, "unknown-global", "Unknown global 'wrokspace'"),
        );
        assert_eq!(
            fixes,
            vec![Fix {
                title: "Change to workspace".into(),
                edits: vec![(typo, "workspace".into())]
            }]
        );
        let count = Span::new(23, 28);
        let fixes = quick_fixes(
            source,
            &env,
            &problem(count, "unused", "'count' is never used"),
        );
        assert_eq!(fixes[0].title, "Mark count unused (_count)");
        assert_eq!(fixes[0].edits, vec![(Span::new(23, 23), "_".to_owned())]);
    }

    #[test]
    fn unknown_service_is_fetched_after_header() {
        let env = env();
        let source = "--!strict\nprint(Players)\n";
        let fixes = quick_fixes(
            source,
            &env,
            &problem(
                Span::new(16, 23),
                "unknown-global",
                "Unknown global 'Players'",
            ),
        );
        assert_eq!(fixes[0].title, "Get the Players service");
        assert_eq!(
            fixes[0].edits,
            vec![(
                Span::new(10, 10),
                "local Players = game:GetService(\"Players\")\n".to_owned()
            )]
        );
    }
}
