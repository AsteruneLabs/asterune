use std::path::PathBuf;

use crate::ui::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Create,
    Develop,
    Project,
    Ship,
    Git,
    Tools,
}

impl Group {
    pub const ALL: [Group; 6] = [
        Group::Create,
        Group::Develop,
        Group::Project,
        Group::Ship,
        Group::Git,
        Group::Tools,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Create => "Create",
            Group::Develop => "Develop",
            Group::Project => "Project",
            Group::Ship => "Ship",
            Group::Git => "Git",
            Group::Tools => "Tools",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Values {
    Any,
    Path,
    Fixed(&'static [(&'static str, &'static str)]),
    Dynamic(fn() -> Vec<(String, String)>),
}

pub struct Flag {
    pub long: &'static str,
    pub short: Option<char>,
    pub value: Option<&'static str>,
    pub help: &'static str,
    pub values: Values,
    pub hidden: bool,
}

pub const fn switch(long: &'static str, help: &'static str) -> Flag {
    Flag {
        long,
        short: None,
        value: None,
        help,
        values: Values::Any,
        hidden: false,
    }
}

pub const fn option(
    long: &'static str,
    value: &'static str,
    help: &'static str,
    values: Values,
) -> Flag {
    Flag {
        long,
        short: None,
        value: Some(value),
        help,
        values,
        hidden: false,
    }
}

impl Flag {
    pub const fn short(self, short: char) -> Flag {
        Flag {
            short: Some(short),
            ..self
        }
    }

    pub const fn hidden(self) -> Flag {
        Flag {
            hidden: true,
            ..self
        }
    }
}

pub struct Arg {
    pub name: &'static str,
    pub help: &'static str,
    pub values: Values,
    pub optional: bool,
    pub many: bool,
}

pub const fn arg(name: &'static str, help: &'static str, values: Values) -> Arg {
    Arg {
        name,
        help,
        values,
        optional: false,
        many: false,
    }
}

impl Arg {
    pub const fn optional(self) -> Arg {
        Arg {
            optional: true,
            ..self
        }
    }

    pub const fn many(self) -> Arg {
        Arg { many: true, ..self }
    }
}

pub struct Cmd {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub group: Group,
    pub summary: &'static str,
    pub about: &'static str,
    pub usage: &'static [&'static str],
    pub args: &'static [Arg],
    pub flags: &'static [Flag],
    pub subs: &'static [Cmd],
    pub default_sub: Option<&'static str>,
    pub rest: Option<&'static str>,
    pub examples: &'static [(&'static str, &'static str)],
    pub raw: bool,
    pub hidden: bool,
}

impl Cmd {
    pub const BLANK: Cmd = Cmd {
        name: "",
        aliases: &[],
        group: Group::Tools,
        summary: "",
        about: "",
        usage: &[],
        args: &[],
        flags: &[],
        subs: &[],
        default_sub: None,
        rest: None,
        examples: &[],
        raw: false,
        hidden: false,
    };

    pub fn is(&self, word: &str) -> bool {
        self.name == word || self.aliases.contains(&word)
    }

    pub fn sub(&self, word: &str) -> Option<&Cmd> {
        self.subs.iter().find(|sub| sub.is(word))
    }
}

pub fn visible(commands: &[Cmd]) -> impl Iterator<Item = &Cmd> {
    commands.iter().filter(|cmd| !cmd.hidden)
}

pub fn chain_flags<'a>(chain: &'a [&'a Cmd]) -> impl Iterator<Item = &'a Flag> {
    chain.iter().rev().flat_map(|cmd| cmd.flags.iter())
}

#[derive(Debug)]
pub struct UsageError {
    pub message: String,
    pub hint: Option<String>,
    pub path: Vec<&'static str>,
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UsageError {}

pub fn usage_error(path: &[&'static str], message: impl Into<String>) -> UsageError {
    UsageError {
        message: message.into(),
        hint: None,
        path: path.to_vec(),
    }
}

impl UsageError {
    pub fn hint(mut self, hint: impl Into<String>) -> UsageError {
        self.hint = Some(hint.into());
        self
    }

    pub fn or_hint(self, hint: impl Into<String>) -> UsageError {
        if self.hint.is_some() {
            self
        } else {
            self.hint(hint)
        }
    }

    pub fn suggest<'a>(
        self,
        word: &str,
        candidates: impl IntoIterator<Item = &'a str>,
        say: impl FnOnce(&str) -> String,
    ) -> UsageError {
        match text::suggest(word, candidates) {
            Some(near) => self.hint(say(near)),
            None => self,
        }
    }
}

#[derive(Debug, Default)]
pub struct Matches {
    pub path: Vec<&'static str>,
    values: Vec<(&'static str, String)>,
    pub positionals: Vec<String>,
    pub rest: Vec<String>,
}

impl Matches {
    pub fn has(&self, long: &str) -> bool {
        self.values.iter().any(|(name, _)| *name == long)
    }

    pub fn value(&self, long: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(name, _)| *name == long)
            .map(|(_, value)| value.as_str())
    }

    pub fn all(&self, long: &str) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(name, _)| *name == long)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    pub fn positional(&self, index: usize) -> Option<&str> {
        self.positionals.get(index).map(String::as_str)
    }

    pub fn project_dir(&self, positional: bool) -> PathBuf {
        let given = self
            .value("dir")
            .or_else(|| positional.then(|| self.positional(0)).flatten());
        match given {
            Some(dir) => PathBuf::from(dir),
            None => crate::project::find_root(),
        }
    }

    pub fn sub(&self) -> &'static str {
        self.path.get(1).copied().unwrap_or("")
    }
}

pub enum Parsed {
    Run(Matches),
    Help(Vec<&'static str>),
}

pub const GLOBAL_FLAGS: &[Flag] = &[
    option(
        "directory",
        "dir",
        "Run as if asterune had been started in <dir>",
        Values::Path,
    )
    .short('C'),
    option(
        "color",
        "when",
        "When to use color",
        Values::Fixed(&[
            ("auto", "on a terminal"),
            ("always", "in a pipe too"),
            ("never", "plain text"),
        ]),
    ),
    switch("no-color", "The same as --color never").hidden(),
    switch("quiet", "Print only results and errors").short('q'),
    switch("verbose", "Show Cargo output and extra detail").short('v'),
    switch("help", "Print help").short('h'),
    switch("version", "Print version and SDK info").short('V'),
];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Globals {
    pub directory: Option<String>,
    pub color: Option<String>,
    pub quiet: bool,
    pub verbose: bool,
    pub version: bool,
}

pub fn take_globals(
    commands: &[Cmd],
    args: Vec<String>,
) -> Result<(Globals, Vec<String>), UsageError> {
    let mut globals = Globals::default();
    let mut kept = Vec::new();
    let mut iter = args.into_iter();
    let mut command_seen = false;
    let mut raw = false;
    while let Some(arg) = iter.next() {
        if arg == "--" || raw {
            kept.push(arg);
            kept.extend(iter.by_ref());
            break;
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_owned(), Some(value.to_owned()))
            }
            _ => (arg.clone(), None),
        };
        let mut value = |name: &str| -> Result<String, UsageError> {
            inline
                .clone()
                .or_else(|| iter.next())
                .ok_or_else(|| usage_error(&[], format!("{name} needs a value")))
        };
        let no_value = || match inline {
            Some(_) => Err(usage_error(&[], format!("{flag} takes no value"))),
            None => Ok(()),
        };
        match flag.as_str() {
            "-C" | "--directory" => globals.directory = Some(value(&flag)?),
            "--color" => {
                let when = value("--color")?;
                if crate::ui::ColorChoice::parse(&when).is_none() {
                    return Err(usage_error(
                        &[],
                        format!("--color takes auto, always or never, not {when:?}"),
                    ));
                }
                globals.color = Some(when);
            }
            "--no-color" => {
                no_value()?;
                globals.color = Some("never".into());
            }
            "-q" | "--quiet" => {
                no_value()?;
                globals.quiet = true;
            }
            "-v" | "--verbose" => {
                no_value()?;
                globals.verbose = true;
            }
            "-V" | "--version" => {
                no_value()?;
                globals.version = true;
            }
            _ => {
                if !command_seen && !arg.starts_with('-') {
                    command_seen = true;
                    raw = commands.iter().any(|cmd| cmd.is(&arg) && cmd.raw);
                }
                kept.push(arg);
            }
        }
    }
    Ok((globals, kept))
}

fn is_help(arg: &str) -> bool {
    arg == "--help" || arg == "-h"
}

fn is_number(arg: &str) -> bool {
    arg.parse::<f64>().is_ok()
}

pub fn parse(commands: &'static [Cmd], args: &[String]) -> Result<Parsed, UsageError> {
    let Some(first) = args.first() else {
        return Ok(Parsed::Help(Vec::new()));
    };
    if is_help(first) {
        return Ok(Parsed::Help(Vec::new()));
    }
    let Some(top) = commands.iter().find(|cmd| cmd.is(first)) else {
        let error = if first.starts_with('-') {
            usage_error(&[], format!("unknown flag {first}"))
        } else {
            usage_error(&[], format!("no command is named {first:?}"))
        };
        return Err(error
            .suggest(first, visible(commands).map(|cmd| cmd.name), |near| {
                format!("did you mean `asterune {near}`?")
            })
            .or_hint("`asterune help` lists the commands"));
    };
    let mut path = vec![top.name];
    let mut rest = &args[1..];
    if top.raw {
        if rest.len() == 1 && is_help(&rest[0]) {
            return Ok(Parsed::Help(path));
        }
        return Ok(Parsed::Run(Matches {
            path,
            positionals: rest.to_vec(),
            ..Matches::default()
        }));
    }
    let mut chain: Vec<&'static Cmd> = vec![top];
    let mut cmd = top;
    while !cmd.subs.is_empty() {
        let word = rest.first();
        if word.is_some_and(|word| is_help(word)) {
            return Ok(Parsed::Help(path));
        }
        let sub = match word.and_then(|word| cmd.sub(word)) {
            Some(sub) => {
                rest = &rest[1..];
                sub
            }
            None => match (word, cmd.default_sub.and_then(|name| cmd.sub(name))) {
                (None, Some(default)) => default,
                (Some(word), Some(default)) if word.starts_with('-') => default,
                (None, None) => return Ok(Parsed::Help(path)),
                (Some(word), _) => return Err(unknown_sub(cmd, &path, word)),
            },
        };
        path.push(sub.name);
        chain.push(sub);
        cmd = sub;
    }
    let flags: Vec<&Flag> = chain_flags(&chain).collect();
    let mut matches = Matches {
        path: path.clone(),
        ..Matches::default()
    };
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            if cmd.rest.is_none() {
                return Err(usage_error(
                    &path,
                    format!("asterune {} takes nothing after --", path.join(" ")),
                ));
            }
            matches.rest = iter.cloned().collect();
            break;
        }
        if is_help(arg) {
            return Ok(Parsed::Help(path));
        }
        let flag = if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (long, None),
            };
            let Some(flag) = flags.iter().find(|flag| flag.long == name) else {
                let names = flags
                    .iter()
                    .filter(|flag| !flag.hidden)
                    .map(|flag| flag.long);
                return Err(usage_error(
                    &path,
                    format!("asterune {} takes no --{name}", path.join(" ")),
                )
                .suggest(name, names, |near| format!("did you mean --{near}?")));
            };
            Some((flag, inline.map(str::to_owned)))
        } else if arg.len() == 2 && arg.starts_with('-') && !is_number(arg) {
            let short = arg.chars().nth(1).expect("two characters");
            let Some(flag) = flags.iter().find(|flag| flag.short == Some(short)) else {
                return Err(usage_error(
                    &path,
                    format!("asterune {} takes no {arg}", path.join(" ")),
                ));
            };
            Some((flag, None))
        } else {
            None
        };
        match flag {
            Some((flag, inline)) => {
                let value = match (flag.value, inline) {
                    (None, None) => String::new(),
                    (None, Some(_)) => {
                        return Err(usage_error(
                            &path,
                            format!("--{} takes no value", flag.long),
                        ));
                    }
                    (Some(_), Some(value)) => value,
                    (Some(name), None) => iter.next().cloned().ok_or_else(|| {
                        let error = usage_error(&path, format!("--{} needs a {name}", flag.long));
                        match flag.values {
                            Values::Fixed(known) => {
                                error.hint(format!("one of {}", or_list(known)))
                            }
                            _ => error,
                        }
                    })?,
                };
                check_fixed(&path, &flag.values, &value, &format!("--{}", flag.long))?;
                matches.values.push((flag.long, value));
            }
            None => matches.positionals.push(arg.clone()),
        }
    }
    check_positionals(cmd, &path, &matches)?;
    Ok(Parsed::Run(matches))
}

fn unknown_sub(cmd: &Cmd, path: &[&'static str], word: &str) -> UsageError {
    let names: Vec<&str> = visible(cmd.subs).map(|sub| sub.name).collect();
    let full = path.join(" ");
    usage_error(path, format!("asterune {full} has no {word:?}"))
        .suggest(word, names.iter().copied(), |near| {
            format!("did you mean `asterune {full} {near}`?")
        })
        .or_hint(format!("it has {}", names.join(", ")))
}

fn check_fixed(
    path: &[&'static str],
    values: &Values,
    value: &str,
    what: &str,
) -> Result<(), UsageError> {
    let Values::Fixed(known) = values else {
        return Ok(());
    };
    if known.iter().any(|(id, _)| *id == value) {
        return Ok(());
    }
    let lead = if what.starts_with('-') {
        format!("{what} ")
    } else {
        String::new()
    };
    Err(usage_error(
        path,
        format!("{what} takes {}, not {value:?}", or_list(known)),
    )
    .suggest(value, known.iter().map(|(id, _)| *id), |near| {
        format!("did you mean {lead}{near}?")
    }))
}

fn or_list(known: &[(&str, &str)]) -> String {
    let ids: Vec<&str> = known.iter().map(|(id, _)| *id).collect();
    match ids.as_slice() {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [init @ .., last] => format!("{} or {last}", init.join(", ")),
    }
}

fn check_positionals(
    cmd: &Cmd,
    path: &[&'static str],
    matches: &Matches,
) -> Result<(), UsageError> {
    let given = matches.positionals.len();
    let required = cmd.args.iter().filter(|arg| !arg.optional).count();
    let unbounded = cmd.args.iter().any(|arg| arg.many);
    let usage = || {
        format!(
            "usage: asterune {} {}",
            path.join(" "),
            crate::help::synopsis(cmd)
        )
    };
    if given < required {
        let missing = &cmd.args[given.min(cmd.args.len() - 1)];
        return Err(usage_error(
            path,
            format!("asterune {} needs {}", path.join(" "), missing.name),
        )
        .hint(usage()));
    }
    if !unbounded && given > cmd.args.len() {
        let extra = &matches.positionals[cmd.args.len()];
        return Err(usage_error(path, format!("unexpected argument {extra:?}")).hint(usage()));
    }
    for (index, value) in matches.positionals.iter().enumerate() {
        let Some(arg) = cmd
            .args
            .get(index)
            .or_else(|| cmd.args.last().filter(|arg| arg.many))
        else {
            break;
        };
        check_fixed(path, &arg.values, value, &format!("<{}>", arg.name))?;
    }
    Ok(())
}

pub fn find(commands: &'static [Cmd], path: &[&str]) -> Option<(&'static Cmd, Vec<&'static Cmd>)> {
    let (first, rest) = path.split_first()?;
    let mut cmd = commands.iter().find(|cmd| cmd.is(first))?;
    let mut chain = vec![cmd];
    for word in rest {
        cmd = cmd.sub(word)?;
        chain.push(cmd);
    }
    Some((cmd, chain))
}
