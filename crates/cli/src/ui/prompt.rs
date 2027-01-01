use std::io::Read;

use super::style::{self, Style};
use super::term::Stream;
use super::{term, text, ui};

#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub fn available() -> bool {
    let ui = ui();
    ui.in_tty && ui.err_tty
}

pub struct Choice<'a> {
    pub label: &'a str,
    pub hint: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
enum Key {
    Up,
    Down,
    Enter,
    Backspace,
    Cancel,
    Char(char),
    Other,
}

fn keys(bytes: &[u8]) -> Vec<Key> {
    let mut keys = Vec::new();
    let text = String::from_utf8_lossy(bytes);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        keys.push(match c {
            '\x1b' => escape(&mut chars),
            '\r' | '\n' => Key::Enter,
            '\x7f' | '\x08' => Key::Backspace,
            '\x03' | '\x04' => Key::Cancel,
            '\x10' => Key::Up,
            '\x0e' | '\t' => Key::Down,
            c if c.is_control() => Key::Other,
            c => Key::Char(c),
        });
    }
    keys
}

fn escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Key {
    let mut ahead = chars.clone();
    let (Some('[' | 'O'), Some(code)) = (ahead.next(), ahead.next()) else {
        return Key::Cancel;
    };
    chars.next();
    chars.next();
    match code {
        'A' => Key::Up,
        'B' => Key::Down,
        code if text::ends_escape(code) => Key::Other,
        _ => {
            for c in chars.by_ref() {
                if text::ends_escape(c) {
                    break;
                }
            }
            Key::Other
        }
    }
}

fn read_keys() -> Result<Vec<Key>, Cancelled> {
    let mut buffer = [0u8; 64];
    match std::io::stdin().lock().read(&mut buffer) {
        Ok(0) | Err(_) => Err(Cancelled),
        Ok(read) => Ok(keys(&buffer[..read])),
    }
}

fn redraw(lines: &[String], drawn: &mut usize) {
    let width = ui().err_width().saturating_sub(1).max(20);
    let mut frame = String::new();
    if *drawn > 1 {
        frame.push_str(&format!("\x1b[{}A", *drawn - 1));
    }
    frame.push_str("\r\x1b[J");
    let lines: Vec<String> = lines
        .iter()
        .map(|line| super::for_stream(Stream::Err, &text::truncate(line, width)).into_owned())
        .collect();
    frame.push_str(&lines.join("\n"));
    super::err_raw(&frame);
    *drawn = lines.len();
}

fn question_line(question: &str) -> String {
    format!("  {} {}", style::accent("?"), style::strong(question))
}

fn ask<S, T>(
    question: &str,
    cursor: bool,
    mut state: S,
    frame: impl Fn(&S) -> Vec<String>,
    mut on_key: impl FnMut(&mut S, Key) -> Option<Result<T, Cancelled>>,
    shown: impl Fn(&T) -> String,
) -> Result<T, Cancelled> {
    let _raw = term::RawMode::enter(false).ok_or(Cancelled)?;
    if !cursor {
        term::hide_cursor();
    }
    let g = ui().glyphs();
    let mut drawn = 0;
    redraw(&frame(&state), &mut drawn);
    let result = 'asking: loop {
        let keys = match read_keys() {
            Ok(keys) => keys,
            Err(cancelled) => break Err(cancelled),
        };
        for key in keys {
            if let Some(answer) = on_key(&mut state, key) {
                break 'asking answer;
            }
        }
        redraw(&frame(&state), &mut drawn);
    };
    let last = match &result {
        Ok(answer) => format!(
            "  {} {} {} {}",
            style::ok(g.ok),
            style::strong(question),
            style::faint(g.dot),
            style::accent(shown(answer))
        ),
        Err(Cancelled) => format!("  {} {}", style::faint(g.fail), style::faint(question)),
    };
    redraw(&[last], &mut drawn);
    super::err_line("");
    term::show_cursor();
    result
}

pub fn select(question: &str, choices: &[Choice<'_>], default: usize) -> Result<usize, Cancelled> {
    assert!(!choices.is_empty(), "a choice among none");
    let g = ui().glyphs();
    let label_width = choices
        .iter()
        .map(|choice| text::width(choice.label))
        .max()
        .unwrap_or(0);
    ask(
        question,
        false,
        default.min(choices.len() - 1),
        |&at| {
            let mut lines = vec![format!(
                "{}  {}",
                question_line(question),
                style::faint(format!("{} to move, enter to choose", g.up_down))
            )];
            for (index, choice) in choices.iter().enumerate() {
                let label = text::pad(choice.label, label_width);
                lines.push(if index == at {
                    format!(
                        "    {} {}  {}",
                        style::accent(g.pointer),
                        Style::fg(style::ACCENT).bold().paint(label),
                        style::muted(choice.hint)
                    )
                } else {
                    format!("      {}  {}", label, style::faint(choice.hint))
                });
            }
            lines
        },
        |at, key| {
            match key {
                Key::Up | Key::Char('k') => *at = at.checked_sub(1).unwrap_or(choices.len() - 1),
                Key::Down | Key::Char('j') => *at = (*at + 1) % choices.len(),
                Key::Char(c) => {
                    if let Some(index) = c.to_digit(10).map(|digit| digit as usize)
                        && (1..=choices.len()).contains(&index)
                    {
                        *at = index - 1;
                    } else if c == 'q' {
                        return Some(Err(Cancelled));
                    }
                }
                Key::Enter => return Some(Ok(*at)),
                Key::Cancel => return Some(Err(Cancelled)),
                Key::Backspace | Key::Other => {}
            }
            None
        },
        |&at| choices[at].label.to_owned(),
    )
}

pub fn input(question: &str, default: &str) -> Result<String, Cancelled> {
    ask(
        question,
        true,
        String::new(),
        |typed| {
            let shown = if typed.is_empty() {
                style::faint(default).to_string()
            } else {
                typed.clone()
            };
            vec![format!(
                "{} {} {}",
                question_line(question),
                style::accent(ui().glyphs().pointer),
                shown
            )]
        },
        |typed, key| {
            match key {
                Key::Enter => {
                    let typed = typed.trim();
                    return Some(Ok(if typed.is_empty() { default } else { typed }.to_owned()));
                }
                Key::Cancel => return Some(Err(Cancelled)),
                Key::Backspace => {
                    typed.pop();
                }
                Key::Char(c) => typed.push(c),
                Key::Up | Key::Down | Key::Other => {}
            }
            None
        },
        String::clone,
    )
}

pub fn confirm(question: &str, default: bool) -> Result<bool, Cancelled> {
    let options = if default { "Y/n" } else { "y/N" };
    ask(
        question,
        true,
        (),
        |()| {
            vec![format!(
                "{} {}",
                question_line(question),
                style::faint(options)
            )]
        },
        |(), key| match key {
            Key::Char('y' | 'Y') => Some(Ok(true)),
            Key::Char('n' | 'N') => Some(Ok(false)),
            Key::Enter => Some(Ok(default)),
            Key::Cancel => Some(Err(Cancelled)),
            _ => None,
        },
        |&yes| if yes { "yes" } else { "no" }.to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_input_decodes_keys() {
        assert_eq!(keys(b"\x1b[A\x1b[B"), [Key::Up, Key::Down]);
        assert_eq!(keys(b"\x1bOA"), [Key::Up], "application cursor mode");
        assert_eq!(keys(b"\x1b"), [Key::Cancel], "escape alone");
        assert_eq!(keys(b"\x1b[3~a"), [Key::Other, Key::Char('a')]);
        assert_eq!(
            keys(b"\x1b[Cj\x1bOPk"),
            [Key::Other, Key::Char('j'), Key::Other, Key::Char('k')],
            "a key after a short sequence is kept"
        );
        assert_eq!(keys(b"\r"), [Key::Enter]);
        assert_eq!(keys(b"\x03"), [Key::Cancel]);
        assert_eq!(keys("é\x7f".as_bytes()), [Key::Char('é'), Key::Backspace]);
    }
}
