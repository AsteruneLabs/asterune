use crate::args::{self, Cmd, Flag, GLOBAL_FLAGS, Group, Values};
use crate::spec;
use crate::ui::style;
use crate::ui::{self, text, widgets};

pub fn synopsis(cmd: &Cmd) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !cmd.subs.is_empty() {
        parts.push("<command>".into());
    }
    for arg in cmd.args {
        let mut part = format!("<{}>", arg.name);
        if arg.many {
            part.push_str("...");
        }
        if arg.optional {
            part = format!("[{part}]");
        }
        parts.push(part);
    }
    if cmd.flags.iter().any(|flag| !flag.hidden) {
        parts.push("[options]".into());
    }
    if let Some(rest) = cmd.rest {
        parts.push(format!("[-- <{rest}>...]"));
    }
    parts.join(" ")
}

fn heading(title: &str) -> Vec<String> {
    widgets::section(None, title, ui::ui().page_width())
}

fn flag_label(flag: &Flag) -> String {
    let mut label = match flag.short {
        Some(short) => format!("-{short}, --{}", flag.long),
        None => format!("    --{}", flag.long),
    };
    if let Some(value) = flag.value {
        label.push_str(&format!(" <{value}>"));
    }
    label
}

fn values_note(values: &Values) -> String {
    match values {
        Values::Fixed(known) if known.len() <= 6 => {
            let ids: Vec<&str> = known.iter().map(|(id, _)| *id).collect();
            format!("  {}", style::faint(ids.join(" | ")))
        }
        _ => String::new(),
    }
}

fn rows(rows: &[(String, String)]) -> Vec<String> {
    rows_at(rows, 0)
}

fn rows_at(rows: &[(String, String)], min_width: usize) -> Vec<String> {
    let label_width = rows
        .iter()
        .map(|(label, _)| text::width(label))
        .max()
        .unwrap_or(0)
        .max(min_width)
        .min(30);
    let room = ui::ui()
        .page_width()
        .saturating_sub(label_width + 6)
        .max(30);
    let mut lines = Vec::new();
    for (label, help) in rows {
        let wrapped = text::wrap(help, room);
        let long = text::width(label) > label_width;
        if long {
            lines.push(format!("  {}", style::accent(label)));
        }
        for (index, line) in wrapped.iter().enumerate() {
            if index == 0 && !long {
                lines.push(format!(
                    "  {}  {}",
                    style::accent(text::pad(label, label_width)),
                    line
                ));
            } else {
                lines.push(format!("  {}  {}", " ".repeat(label_width), line));
            }
        }
    }
    lines
}

pub fn print_top() {
    ui::out_lines(top_lines());
}

pub fn top_lines() -> Vec<String> {
    let mut lines = Vec::new();
    lines.extend(widgets::banner(&[
        format!(
            "{} {}",
            style::strong("asterune"),
            style::faint(asterune_version::BUILD.full)
        ),
        style::muted("Make, build, run and check Asterune games").to_string(),
        style::faint(format!("SDK {}", asterune_build::runtime::sdk())).to_string(),
    ]));
    lines.extend(heading("Usage"));
    lines.push(format!(
        "  {} {}",
        style::command("asterune"),
        style::faint("<command> [options]")
    ));
    let name_width = args::visible(spec::COMMANDS)
        .map(|cmd| cmd.name.len())
        .max()
        .unwrap_or(0);
    for group in Group::ALL {
        let commands: Vec<&Cmd> = args::visible(spec::COMMANDS)
            .filter(|cmd| cmd.group == group)
            .collect();
        if commands.is_empty() {
            continue;
        }
        lines.extend(heading(group.title()));
        lines.extend(rows_at(
            &commands
                .iter()
                .map(|cmd| (cmd.name.to_owned(), cmd.summary.to_owned()))
                .collect::<Vec<_>>(),
            name_width,
        ));
    }
    lines.extend(heading("Global options"));
    lines.extend(rows(
        &GLOBAL_FLAGS
            .iter()
            .filter(|flag| !flag.hidden)
            .map(|flag| {
                (
                    flag_label(flag),
                    format!("{}{}", flag.help, values_note(&flag.values)),
                )
            })
            .collect::<Vec<_>>(),
    ));
    lines.push(String::new());
    lines.extend(widgets::commands(&[
        (
            "asterune help <command>",
            "a command's options and examples",
        ),
        ("asterune completions", "tab completion for your shell"),
    ]));
    lines
}

pub fn print_command(path: &[&str]) -> anyhow::Result<()> {
    let Some((cmd, chain)) = args::find(spec::COMMANDS, path) else {
        let names = args::visible(spec::COMMANDS).map(|cmd| cmd.name);
        return Err(
            args::usage_error(&[], format!("no command is named {:?}", path.join(" ")))
                .suggest(path.first().copied().unwrap_or(""), names, |near| {
                    format!("did you mean `asterune help {near}`?")
                })
                .into(),
        );
    };
    ui::out_lines(command_lines(cmd, &chain));
    if cmd.name == "export" {
        crate::game::export_help();
    }
    Ok(())
}

pub fn command_lines(cmd: &Cmd, chain: &[&Cmd]) -> Vec<String> {
    let path: Vec<&str> = chain.iter().map(|cmd| cmd.name).collect();
    let full = format!("asterune {}", path.join(" "));
    let mut lines = vec![widgets::header(&full, &[cmd.summary.to_owned()])];
    if !cmd.about.is_empty() {
        lines.push(String::new());
        for line in text::wrap(cmd.about, ui::ui().page_width().saturating_sub(4)) {
            lines.push(format!("  {}", style::muted(line)));
        }
    }
    lines.extend(heading("Usage"));
    if cmd.usage.is_empty() {
        lines.push(format!(
            "  {} {}",
            style::command(&full),
            style::faint(synopsis(cmd))
        ));
    } else {
        for usage in cmd.usage {
            lines.push(format!(
                "  {} {}",
                style::command(&full),
                style::faint(usage)
            ));
        }
    }
    if !cmd.subs.is_empty() {
        lines.extend(heading("Commands"));
        lines.extend(rows(
            &args::visible(cmd.subs)
                .map(|sub| {
                    let label = format!("{} {}", sub.name, synopsis(sub).replace(" [options]", ""));
                    let mut help = sub.summary.to_owned();
                    if cmd.default_sub == Some(sub.name) {
                        help.push_str(" (the default)");
                    }
                    (label.trim().to_owned(), help)
                })
                .collect::<Vec<_>>(),
        ));
    }
    if !cmd.args.is_empty() {
        lines.extend(heading("Arguments"));
        lines.extend(rows(
            &cmd.args
                .iter()
                .map(|arg| {
                    (
                        format!("<{}>", arg.name),
                        format!("{}{}", arg.help, values_note(&arg.values)),
                    )
                })
                .collect::<Vec<_>>(),
        ));
    }
    let flags: Vec<&Flag> = args::chain_flags(chain)
        .filter(|flag| !flag.hidden)
        .collect();
    if !flags.is_empty() {
        lines.extend(heading("Options"));
        lines.extend(rows(
            &flags
                .iter()
                .map(|flag| {
                    (
                        flag_label(flag),
                        format!("{}{}", flag.help, values_note(&flag.values)),
                    )
                })
                .collect::<Vec<_>>(),
        ));
    }
    if !cmd.examples.is_empty() {
        lines.extend(heading("Examples"));
        for (index, (example, note)) in cmd.examples.iter().enumerate() {
            if index > 0 {
                lines.push(String::new());
            }
            lines.push(format!(
                "  {} {}",
                style::faint("$"),
                style::command(example)
            ));
            if !note.is_empty() {
                lines.push(format!("    {}", style::faint(note)));
            }
        }
    }
    if !cmd.subs.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "  {} for a command's own options.",
            style::command(format!("{full} <command> --help"))
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_help_includes_command_name() {
        fn walk(cmd: &'static Cmd, chain: &mut Vec<&'static Cmd>) {
            chain.push(cmd);
            let lines: Vec<String> = command_lines(cmd, chain)
                .iter()
                .map(|line| text::strip_ansi(line).into_owned())
                .collect();
            let path: Vec<&str> = chain.iter().map(|cmd| cmd.name).collect();
            assert!(
                lines[0].contains(&format!("asterune {}", path.join(" "))),
                "{lines:?}"
            );
            assert!(!cmd.summary.is_empty(), "{path:?} has a summary");
            for sub in cmd.subs {
                walk(sub, chain);
            }
            chain.pop();
        }
        for cmd in spec::COMMANDS {
            walk(cmd, &mut Vec::new());
        }
        let top: Vec<String> = top_lines()
            .iter()
            .map(|line| text::strip_ansi(line).into_owned())
            .collect();
        for cmd in args::visible(spec::COMMANDS) {
            assert!(
                top.iter()
                    .any(|line| line.trim_start().starts_with(cmd.name)),
                "{} is listed",
                cmd.name
            );
        }
    }
}
