use std::borrow::Cow;
use std::time::{Duration, SystemTime};

use unicode_width::UnicodeWidthChar;

pub fn ends_escape(c: char) -> bool {
    ('\x40'..='\x7e').contains(&c)
}

fn ellipsis() -> &'static str {
    if super::ui().unicode { "…" } else { "~" }
}

pub fn strip_ansi(text: &str) -> Cow<'_, str> {
    if !text.contains('\x1b') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ends_escape(c) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    Cow::Owned(out)
}

pub fn width(text: &str) -> usize {
    strip_ansi(text)
        .chars()
        .map(|c| c.width().unwrap_or(0))
        .sum()
}

pub fn truncate(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let room = max - 1;
    let mut out = String::new();
    let mut used = 0;
    let mut styled = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            styled = true;
            out.push(c);
            if chars.peek() == Some(&'[') {
                out.push(chars.next().expect("peeked"));
                for c in chars.by_ref() {
                    out.push(c);
                    if ends_escape(c) {
                        break;
                    }
                }
            }
            continue;
        }
        let w = c.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push_str(ellipsis());
    if styled {
        out.push_str("\x1b[0m");
    }
    out
}

pub fn pad(text: &str, columns: usize) -> String {
    let w = width(text);
    let mut out = text.to_owned();
    out.extend(std::iter::repeat_n(' ', columns.saturating_sub(w)));
    out
}

pub fn truncate_start(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 0;
    for c in text.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w > max - 1 {
            break;
        }
        used += w;
        kept.push(c);
    }
    kept.reverse();
    format!("{}{}", ellipsis(), kept.into_iter().collect::<String>())
}

pub fn pad_left(text: &str, columns: usize) -> String {
    let w = width(text);
    let mut out: String = std::iter::repeat_n(' ', columns.saturating_sub(w)).collect();
    out.push_str(text);
    out
}

pub fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(16);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ').filter(|word| !word.is_empty()) {
            if !line.is_empty() && width(&line) + 1 + width(word) > columns {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    lines
}

pub fn duration(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis < 1000 {
        return format!("{millis}ms");
    }
    let seconds = duration.as_secs_f64();
    if seconds < 60.0 {
        return format!("{seconds:.1}s");
    }
    let seconds = duration.as_secs();
    if seconds < 3600 {
        return format!("{}m {:02}s", seconds / 60, seconds % 60);
    }
    format!("{}h {:02}m", seconds / 3600, (seconds % 3600) / 60)
}

pub fn bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn ago(time: SystemTime) -> String {
    let Ok(elapsed) = time.elapsed() else {
        return "just now".into();
    };
    let seconds = elapsed.as_secs();
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86_400 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        d[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

pub fn suggest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (word.chars().count() / 3).clamp(1, 3);
    candidates
        .into_iter()
        .map(|candidate| (distance(word, candidate), candidate))
        .filter(|(distance, candidate)| {
            *distance <= limit || (word.len() >= 3 && candidate.starts_with(word))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_width_ignores_escapes_and_counts_wide_chars() {
        assert_eq!(width("\x1b[1;38;2;1;2;3mabc\x1b[0m"), 3);
        assert_eq!(width("名前"), 4);
        assert_eq!(width("\x1b]8;;https://x\x07link\x1b]8;;\x07"), 4);
        assert_eq!(strip_ansi("a\x1b[31mb\x1b[0mc"), "abc");
    }

    #[test]
    fn left_truncation_preserves_suffix() {
        let cut = truncate_start("/mnt/ssd/target/debug/game-offline", 20);
        assert_eq!(width(&cut), 20);
        assert!(cut.ends_with("debug/game-offline"), "{cut}");
        assert_eq!(truncate_start("short", 20), "short");
    }

    #[test]
    fn cut_keeps_within_columns() {
        assert_eq!(truncate("abcdef", 6), "abcdef");
        let cut = truncate("abcdefgh", 5);
        assert_eq!(width(&cut), 5);
        assert!(cut.starts_with("abcd"));
        let styled = truncate("\x1b[1mabcdefgh\x1b[0m", 4);
        assert_eq!(width(&styled), 4);
        assert!(styled.ends_with("\x1b[0m"), "the style is reset");
        assert_eq!(width(&truncate("名前名前", 5)), 5);
    }

    #[test]
    fn padding_and_wrapping_count_columns() {
        assert_eq!(pad("ab", 4), "ab  ");
        assert_eq!(pad_left("7", 3), "  7");
        assert_eq!(
            wrap("one two three four five six", 16),
            ["one two three", "four five six"]
        );
    }

    #[test]
    fn duration_and_size_formatting_uses_readable_units() {
        assert_eq!(duration(Duration::from_millis(850)), "850ms");
        assert_eq!(duration(Duration::from_millis(12_340)), "12.3s");
        assert_eq!(duration(Duration::from_secs(192)), "3m 12s");
        assert_eq!(duration(Duration::from_secs(3_840)), "1h 04m");
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(48_200_000), "48.2 MB");
    }

    #[test]
    fn suggestions_exclude_distant_matches() {
        let commands = ["build", "run", "check", "test", "config", "modules"];
        assert_eq!(suggest("biuld", commands), Some("build"));
        assert_eq!(suggest("buidl", commands), Some("build"));
        assert_eq!(suggest("modul", commands), Some("modules"));
        assert_eq!(suggest("tset", commands), Some("test"));
        assert_eq!(suggest("deploy", commands), None);
    }
}
