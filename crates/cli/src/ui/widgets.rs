use super::style::{self, ColorLevel, Style};
use super::text;
use super::ui;

pub struct Glyphs {
    pub mark: &'static str,
    pub ok: &'static str,
    pub fail: &'static str,
    pub warn: &'static str,
    pub info: &'static str,
    pub skip: &'static str,
    pub arrow: &'static str,
    pub play: &'static str,
    pub stop: &'static str,
    pub rebuild: &'static str,
    pub on: &'static str,
    pub off: &'static str,
    pub rule: &'static str,
    pub branch: &'static str,
    pub last: &'static str,
    pub pipe: &'static str,
    pub dot: &'static str,
    pub pointer: &'static str,
    pub up_down: &'static str,
    pub bar_full: &'static str,
    pub bar_tip: &'static str,
    pub bar_empty: &'static str,
    pub spinner: &'static [&'static str],
}

pub static UNICODE: Glyphs = Glyphs {
    mark: "◆",
    ok: "✓",
    fail: "✗",
    warn: "!",
    info: "·",
    skip: "○",
    arrow: "→",
    play: "▶",
    stop: "■",
    rebuild: "↻",
    on: "●",
    off: "○",
    rule: "─",
    branch: "├─",
    last: "└─",
    pipe: "│ ",
    dot: "·",
    pointer: "›",
    up_down: "↑↓",
    bar_full: "━",
    bar_tip: "╸",
    bar_empty: "━",
    spinner: &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
};

pub static ASCII: Glyphs = Glyphs {
    mark: "*",
    ok: "+",
    fail: "x",
    warn: "!",
    info: "-",
    skip: "o",
    arrow: "->",
    play: ">",
    stop: "#",
    rebuild: "~",
    on: "[x]",
    off: "[ ]",
    rule: "-",
    branch: "|-",
    last: "`-",
    pipe: "| ",
    dot: "-",
    pointer: ">",
    up_down: "up/down",
    bar_full: "=",
    bar_tip: ">",
    bar_empty: "-",
    spinner: &["|", "/", "-", "\\"],
};

pub fn glyphs() -> &'static Glyphs {
    ui().glyphs()
}

pub fn header(title: &str, notes: &[String]) -> String {
    let g = glyphs();
    let mut line = format!("{} {}", style::brand(g.mark), style::strong(title));
    let notes: Vec<&String> = notes.iter().filter(|note| !note.is_empty()).collect();
    if !notes.is_empty() {
        line.push_str("  ");
        line.push_str(
            &notes
                .iter()
                .map(|note| style::faint(note).to_string())
                .collect::<Vec<_>>()
                .join(&format!(" {} ", style::faint(g.dot))),
        );
    }
    line
}

pub const RULE_END: usize = 78;

pub fn section(number: Option<usize>, title: &str, width: usize) -> Vec<String> {
    let g = glyphs();
    let mut head = String::from("  ");
    let mut used = 2;
    if let Some(number) = number {
        let label = format!("{number:02}");
        used += label.len() + 2;
        head.push_str(&style::accent(label).to_string());
        head.push_str("  ");
    }
    let title = title.to_uppercase();
    used += text::width(&title) + 1;
    head.push_str(&Style::fg(style::TEXT_2).bold().paint(&title).to_string());
    head.push(' ');
    let rule = width.min(RULE_END).saturating_sub(used);
    head.push_str(
        &style::Style::fg(style::LINE)
            .paint(g.rule.repeat(rule))
            .to_string(),
    );
    vec![String::new(), head]
}

pub fn key_values(rows: &[(&str, String)]) -> Vec<String> {
    let key_width = rows
        .iter()
        .map(|(key, _)| text::width(key))
        .max()
        .unwrap_or(0);
    let mut lines = Vec::new();
    for (key, value) in rows {
        for (index, line) in value.split('\n').enumerate() {
            let key = if index == 0 { *key } else { "" };
            lines.push(format!(
                "  {}  {line}",
                style::faint(text::pad(key, key_width))
            ));
        }
    }
    lines
}

pub fn commands(rows: &[(&str, &str)]) -> Vec<String> {
    let width = rows
        .iter()
        .map(|(command, _)| text::width(command))
        .max()
        .unwrap_or(0);
    rows.iter()
        .map(|(command, note)| {
            if note.is_empty() {
                format!("  {}", style::command(command))
            } else {
                format!(
                    "  {}  {}",
                    style::command(text::pad(command, width)),
                    style::faint(note)
                )
            }
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

pub struct Table {
    headers: Vec<String>,
    align: Vec<Align>,
    rows: Vec<Vec<String>>,
    flex: Option<usize>,
    indent: usize,
    min_widths: Vec<usize>,
}

impl Table {
    pub fn new(headers: &[&str]) -> Table {
        Table {
            headers: headers.iter().map(|header| header.to_uppercase()).collect(),
            align: vec![Align::Left; headers.len()],
            rows: Vec::new(),
            flex: None,
            indent: 2,
            min_widths: Vec::new(),
        }
    }

    pub fn min_widths(mut self, widths: Vec<usize>) -> Table {
        self.min_widths = widths;
        self
    }

    pub fn widths_of<'a>(rows: impl IntoIterator<Item = &'a Vec<String>>) -> Vec<usize> {
        let mut widths: Vec<usize> = Vec::new();
        for row in rows {
            for (column, cell) in row.iter().enumerate() {
                if widths.len() <= column {
                    widths.push(0);
                }
                widths[column] = widths[column].max(text::width(cell));
            }
        }
        widths
    }

    pub fn align(mut self, column: usize, align: Align) -> Table {
        self.align[column] = align;
        self
    }

    pub fn flex(mut self, column: usize) -> Table {
        self.flex = Some(column);
        self
    }

    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn render(&self, width: Option<usize>) -> Vec<String> {
        let columns = self.headers.len();
        let mut widths = Table::widths_of(std::iter::once(&self.headers).chain(&self.rows));
        widths.truncate(columns);
        for (column, min) in self.min_widths.iter().enumerate().take(columns) {
            widths[column] = widths[column].max(*min);
        }
        let gap = 2;
        if let (Some(width), Some(flex)) = (width, self.flex) {
            let others: usize = widths
                .iter()
                .enumerate()
                .filter(|(column, _)| *column != flex)
                .map(|(_, w)| w + gap)
                .sum();
            let room = width.saturating_sub(self.indent + others + 1);
            widths[flex] = widths[flex].min(room.max(12));
        }
        let indent = " ".repeat(self.indent);
        let mut lines = Vec::new();
        let show_headers = self.headers.iter().any(|header| !header.is_empty());
        if show_headers {
            let head: Vec<String> = self
                .headers
                .iter()
                .enumerate()
                .map(|(column, header)| self.cell(header, column, &widths))
                .collect();
            lines.push(format!(
                "{indent}{}",
                style::faint(head.join(&" ".repeat(gap)).trim_end())
            ));
        }
        for row in &self.rows {
            let cells: Vec<String> = (0..columns)
                .map(|column| {
                    let cell = row.get(column).map_or("", String::as_str);
                    let cell = if Some(column) == self.flex {
                        text::truncate(cell, widths[column])
                    } else {
                        cell.to_owned()
                    };
                    self.cell(&cell, column, &widths)
                })
                .collect();
            lines.push(format!(
                "{indent}{}",
                cells.join(&" ".repeat(gap)).trim_end()
            ));
        }
        lines
    }

    fn cell(&self, cell: &str, column: usize, widths: &[usize]) -> String {
        let last = column + 1 == widths.len();
        match self.align[column] {
            Align::Right => text::pad_left(cell, widths[column]),
            Align::Left if last => cell.to_owned(),
            Align::Left => text::pad(cell, widths[column]),
        }
    }
}

pub struct Node {
    pub label: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn leaf(label: impl Into<String>) -> Node {
        Node {
            label: label.into(),
            children: Vec::new(),
        }
    }

    pub fn new(label: impl Into<String>, children: Vec<Node>) -> Node {
        Node {
            label: label.into(),
            children,
        }
    }
}

pub fn tree(root: &Node) -> Vec<String> {
    let mut lines = vec![format!("  {}", root.label)];
    branches(&root.children, "  ", &mut lines);
    lines
}

fn branches(nodes: &[Node], prefix: &str, lines: &mut Vec<String>) {
    let g = glyphs();
    for (index, node) in nodes.iter().enumerate() {
        let last = index + 1 == nodes.len();
        let joint = if last { g.last } else { g.branch };
        lines.push(format!(
            "{prefix}{} {}",
            Style::fg(style::LINE).paint(joint),
            node.label
        ));
        let deeper = if last {
            format!("{prefix}   ")
        } else {
            format!("{prefix}{} ", Style::fg(style::LINE).paint(g.pipe))
        };
        branches(&node.children, &deeper, lines);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Fail,
    Warn,
    Info,
    Skip,
    Step,
}

pub fn status_glyph(status: Status) -> String {
    let g = glyphs();
    match status {
        Status::Ok => style::ok(g.ok).to_string(),
        Status::Fail => style::error(g.fail).to_string(),
        Status::Warn => Style::fg(style::EMBER).bold().paint(g.warn).to_string(),
        Status::Info => style::faint(g.info).to_string(),
        Status::Skip => style::faint(g.skip).to_string(),
        Status::Step => style::accent(g.pointer).to_string(),
    }
}

pub fn status(status: Status, text: &str) -> String {
    format!("  {} {text}", status_glyph(status))
}

pub fn hint(text: &str) -> String {
    format!("    {} {}", style::accent("hint"), style::muted(text))
}

pub fn badge(text: &str, tone: style::Tone) -> String {
    if ui().level == ColorLevel::None {
        return format!("[{text}]");
    }
    Style::fg(tone).paint(text).to_string()
}

pub fn diff_line(line: &str) -> String {
    if line.starts_with("+++") || line.starts_with("---") {
        style::strong(line).to_string()
    } else if line.starts_with("@@") {
        style::accent(line).to_string()
    } else if line.starts_with('+') {
        style::ok(line).to_string()
    } else if line.starts_with('-') {
        style::error(line).to_string()
    } else if line.starts_with('!')
        || line.starts_with("<<<<<<<")
        || line.starts_with(">>>>>>>")
        || line.starts_with("=======")
    {
        style::warn(line).to_string()
    } else {
        style::faint(line).to_string()
    }
}

pub fn cube() -> Option<Vec<String>> {
    const PIXELS: [&str; 14] = [
        "......TT......",
        "....TTTTTT....",
        "..TTTTTTTTTT..",
        "TTTTTTTTTTTTTT",
        "LLTTTTTTTTTTRR",
        "LLLLTTTTTTRRRR",
        "LLLLLLTTRRRRRR",
        "LLLLLLLRRRRRRR",
        "LLLLLLLRRRRRRR",
        "LLLLLLLRRRRRRR",
        "LLLLLLLRRRRRRR",
        "..LLLLLRRRRR..",
        "....LLLRRR....",
        "......LR......",
    ];
    let ui = ui();
    if ui.level < ColorLevel::Ansi256 || !ui.unicode || !ui.out_color {
        return None;
    }
    let face = |c: u8| -> Option<style::Rgb> {
        let tone = match c {
            b'T' => style::VIOLET_1,
            b'L' => style::VIOLET_2,
            b'R' => style::VIOLET_3,
            _ => return None,
        };
        Some(tone.dark)
    };
    let cell = |glyph: &str, fg: style::Rgb, bg: Option<style::Rgb>| {
        let bg = bg.map_or(String::new(), |bg| {
            format!(";{}", style::rgb_code(bg, ui.level, true))
        });
        format!(
            "\x1b[{}{bg}m{glyph}\x1b[0m",
            style::rgb_code(fg, ui.level, false)
        )
    };
    let mut lines = Vec::new();
    for pair in PIXELS.chunks(2) {
        let mut line = String::new();
        for (top, bottom) in pair[0].bytes().zip(pair[1].bytes()) {
            line.push_str(&match (face(top), face(bottom)) {
                (None, None) => " ".to_owned(),
                (Some(top), None) => cell("▀", top, None),
                (None, Some(bottom)) => cell("▄", bottom, None),
                (Some(top), Some(bottom)) if top == bottom => cell("█", top, None),
                (Some(top), Some(bottom)) => cell("▀", top, Some(bottom)),
            });
        }
        lines.push(line);
    }
    Some(lines)
}

pub fn banner(lines: &[String]) -> Vec<String> {
    match cube() {
        Some(cube) => {
            let mut out = Vec::new();
            let start = cube.len().saturating_sub(lines.len()) / 2;
            for (row, art) in cube.iter().enumerate() {
                let text = row
                    .checked_sub(start)
                    .and_then(|index| lines.get(index))
                    .map_or("", String::as_str);
                out.push(format!("  {art}   {text}").trim_end().to_owned());
            }
            out
        }
        None => {
            let mut out = Vec::new();
            for (index, line) in lines.iter().enumerate() {
                if index == 0 {
                    out.push(format!("{} {line}", style::brand(glyphs().mark)));
                } else {
                    out.push(format!("  {line}"));
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_truncates_only_flexible_column() {
        let mut table = Table::new(&["name", "size", "about"])
            .align(1, Align::Right)
            .flex(2);
        table.row(vec![
            "render".into(),
            "12".into(),
            "draws the world in 3D".into(),
        ]);
        table.row(vec!["ui".into(), "3".into(), "screens".into()]);
        let lines: Vec<String> = table
            .render(None)
            .iter()
            .map(|line| text::strip_ansi(line).into_owned())
            .collect();
        assert_eq!(lines[0], "  NAME    SIZE  ABOUT");
        assert_eq!(lines[1], "  render    12  draws the world in 3D");
        assert_eq!(lines[2], "  ui         3  screens");
        let narrow = table.render(Some(30));
        assert!(
            narrow.iter().all(|line| text::width(line) < 30),
            "{narrow:?}"
        );
    }

    #[test]
    fn tree_draws_branches() {
        let lines = tree(&Node::new(
            "root",
            vec![Node::new("a", vec![Node::leaf("a1")]), Node::leaf("b")],
        ));
        assert_eq!(lines.len(), 4);
        assert!(lines[1].ends_with(" a"));
        assert!(lines[2].ends_with(" a1"));
        assert!(lines[3].ends_with(" b"));
    }
}
