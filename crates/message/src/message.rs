use std::collections::BTreeSet;

use super::number::{self, Style, Symbols};
use super::plural::{Category, Operands, Rules};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text(String),
    Arg(String),
    Number {
        name: String,
        style: Style,
    },
    Plural(Plural),
    Select {
        name: String,
        cases: Vec<(String, Vec<Node>)>,
    },
    Pound,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plural {
    pub name: String,
    pub ordinal: bool,
    pub offset: f64,
    pub exact: Vec<(f64, Vec<Node>)>,
    pub cases: Vec<(Category, Vec<Node>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message(pub Vec<Node>);

#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Number(f64),
    Numeral(String),
    Text(String),
}

macro_rules! numeric_args {
    ($($ty:ty),*) => {$(
        impl From<$ty> for Arg {
            fn from(value: $ty) -> Self {
                Arg::Number(value as f64)
            }
        }
    )*};
}
numeric_args!(f64, f32, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl From<&str> for Arg {
    fn from(value: &str) -> Self {
        Arg::Text(value.to_owned())
    }
}

impl From<String> for Arg {
    fn from(value: String) -> Self {
        Arg::Text(value)
    }
}

impl From<&String> for Arg {
    fn from(value: &String) -> Self {
        Arg::Text(value.clone())
    }
}

impl From<bool> for Arg {
    fn from(value: bool) -> Self {
        Arg::Text(if value { "true" } else { "false" }.to_owned())
    }
}

impl From<std::borrow::Cow<'_, str>> for Arg {
    fn from(value: std::borrow::Cow<'_, str>) -> Self {
        Arg::Text(value.into_owned())
    }
}

pub trait ToArg {
    fn to_arg(&self) -> Arg;
}

macro_rules! numeric_to_args {
    ($($ty:ty),*) => {$(
        impl ToArg for $ty {
            fn to_arg(&self) -> Arg {
                Arg::Number(*self as f64)
            }
        }
    )*};
}
numeric_to_args!(f64, f32, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl ToArg for str {
    fn to_arg(&self) -> Arg {
        Arg::Text(self.to_owned())
    }
}

impl ToArg for String {
    fn to_arg(&self) -> Arg {
        Arg::Text(self.clone())
    }
}

impl ToArg for std::borrow::Cow<'_, str> {
    fn to_arg(&self) -> Arg {
        Arg::Text(self.to_string())
    }
}

impl ToArg for bool {
    fn to_arg(&self) -> Arg {
        Arg::from(*self)
    }
}

impl ToArg for Arg {
    fn to_arg(&self) -> Arg {
        self.clone()
    }
}

impl<T: ToArg + ?Sized> ToArg for &T {
    fn to_arg(&self) -> Arg {
        (**self).to_arg()
    }
}

pub struct Grammar<'a> {
    pub cardinal: &'a Rules,
    pub ordinal: &'a Rules,
    pub symbols: &'a Symbols,
}

pub fn parse(source: &str) -> Result<Message, String> {
    let mut parser = Parser {
        chars: source.chars().collect(),
        at: 0,
    };
    let nodes = parser.message(0)?;
    if parser.at < parser.chars.len() {
        return Err(format!(
            "an unmatched '}}' at character {} (write '}}' in quotes)",
            parser.at + 1
        ));
    }
    Ok(Message(nodes))
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn message(&mut self, plural_depth: usize) -> Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        let mut text = String::new();
        while let Some(c) = self.peek() {
            match c {
                '\'' => {
                    self.at += 1;
                    match self.peek() {
                        Some('\'') => {
                            text.push('\'');
                            self.at += 1;
                        }
                        Some('{' | '}') => self.quoted(&mut text),
                        Some('#') if plural_depth > 0 => self.quoted(&mut text),
                        _ => text.push('\''),
                    }
                }
                '{' => {
                    if !text.is_empty() {
                        nodes.push(Node::Text(std::mem::take(&mut text)));
                    }
                    self.at += 1;
                    nodes.push(self.argument(plural_depth)?);
                }
                '}' => break,
                '#' if plural_depth > 0 => {
                    if !text.is_empty() {
                        nodes.push(Node::Text(std::mem::take(&mut text)));
                    }
                    self.at += 1;
                    nodes.push(Node::Pound);
                }
                _ => {
                    text.push(c);
                    self.at += 1;
                }
            }
        }
        if !text.is_empty() {
            nodes.push(Node::Text(text));
        }
        Ok(nodes)
    }

    fn quoted(&mut self, text: &mut String) {
        while let Some(c) = self.peek() {
            self.at += 1;
            if c == '\'' {
                if self.peek() == Some('\'') {
                    text.push('\'');
                    self.at += 1;
                } else {
                    return;
                }
            } else {
                text.push(c);
            }
        }
    }

    fn word(&mut self) -> String {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '=' || c == '.')
        {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect()
    }

    fn expect(&mut self, wanted: char) -> Result<(), String> {
        self.skip_space();
        if self.peek() == Some(wanted) {
            self.at += 1;
            Ok(())
        } else {
            Err(match self.peek() {
                Some(found) => format!(
                    "expected '{wanted}' at character {} but found '{found}'",
                    self.at + 1
                ),
                None => format!("expected '{wanted}' but the message ended"),
            })
        }
    }

    fn argument(&mut self, plural_depth: usize) -> Result<Node, String> {
        self.skip_space();
        let name = self.word();
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Err(format!(
                "an argument needs a name at character {} (write '{{' in quotes for a brace)",
                self.at + 1
            ));
        }
        self.skip_space();
        match self.peek() {
            Some('}') => {
                self.at += 1;
                return Ok(Node::Arg(name));
            }
            Some(',') => self.at += 1,
            _ => return Err(format!("expected ',' or '}}' after {{{name}")),
        }
        self.skip_space();
        let kind = self.word();
        self.skip_space();
        match kind.as_str() {
            "number" => {
                let style = match self.peek() {
                    Some(',') => {
                        self.at += 1;
                        let start = self.at;
                        while self.peek().is_some_and(|c| c != '}') {
                            self.at += 1;
                        }
                        let text: String = self.chars[start..self.at].iter().collect();
                        Style::parse(&text)?
                    }
                    _ => Style::DEFAULT,
                };
                self.expect('}')?;
                Ok(Node::Number { name, style })
            }
            "plural" | "selectordinal" => {
                self.expect(',')?;
                let mut plural = Plural {
                    name,
                    ordinal: kind == "selectordinal",
                    offset: 0.0,
                    exact: Vec::new(),
                    cases: Vec::new(),
                };
                loop {
                    self.skip_space();
                    if self.peek() == Some('}') {
                        self.at += 1;
                        break;
                    }
                    let key = self.word();
                    if let Some(offset) = key.strip_prefix("offset:") {
                        let offset = if offset.is_empty() {
                            self.skip_space();
                            self.word()
                        } else {
                            offset.to_owned()
                        };
                        plural.offset = offset
                            .parse()
                            .map_err(|_| format!("bad plural offset {offset:?}"))?;
                        continue;
                    }
                    if key == "offset" {
                        self.expect(':')?;
                        self.skip_space();
                        let offset = self.word();
                        plural.offset = offset
                            .parse()
                            .map_err(|_| format!("bad plural offset {offset:?}"))?;
                        continue;
                    }
                    if key.is_empty() {
                        return Err(format!(
                            "expected a plural case at character {}",
                            self.at + 1
                        ));
                    }
                    self.expect('{')?;
                    let body = self.message(plural_depth + 1)?;
                    self.expect('}')?;
                    if let Some(exact) = key.strip_prefix('=') {
                        let value = exact
                            .parse::<f64>()
                            .map_err(|_| format!("bad exact case {key:?}"))?;
                        plural.exact.push((value, body));
                    } else {
                        let category = Category::parse(&key)
                            .ok_or_else(|| format!("{key:?} is not a plural category"))?;
                        if plural.cases.iter().any(|(seen, _)| *seen == category) {
                            return Err(format!("the plural case {key:?} is there twice"));
                        }
                        plural.cases.push((category, body));
                    }
                }
                if !plural
                    .cases
                    .iter()
                    .any(|(category, _)| *category == Category::Other)
                {
                    return Err(format!(
                        "the plural of {{{}}} has no 'other' case",
                        plural.name
                    ));
                }
                Ok(Node::Plural(plural))
            }
            "select" => {
                self.expect(',')?;
                let mut cases = Vec::new();
                loop {
                    self.skip_space();
                    if self.peek() == Some('}') {
                        self.at += 1;
                        break;
                    }
                    let key = self.word();
                    if key.is_empty() {
                        return Err(format!(
                            "expected a select case at character {}",
                            self.at + 1
                        ));
                    }
                    self.expect('{')?;
                    let body = self.message(plural_depth)?;
                    self.expect('}')?;
                    if cases.iter().any(|(seen, _): &(String, _)| *seen == key) {
                        return Err(format!("the select case {key:?} is there twice"));
                    }
                    cases.push((key, body));
                }
                if !cases.iter().any(|(key, _)| key == "other") {
                    return Err(format!("the select of {{{name}}} has no 'other' case"));
                }
                Ok(Node::Select { name, cases })
            }
            "" => Err(format!("expected an argument type after {{{name},")),
            other => Err(format!(
                "{other:?} is not an argument type (number, plural, selectordinal, select)"
            )),
        }
    }
}

pub trait Args {
    fn get(&self, name: &str) -> Option<&Arg>;
}

impl Args for [(&str, Arg)] {
    fn get(&self, name: &str) -> Option<&Arg> {
        self.iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, value)| value)
    }
}

impl Args for std::collections::HashMap<String, Arg> {
    fn get(&self, name: &str) -> Option<&Arg> {
        std::collections::HashMap::get(self, name)
    }
}

impl Message {
    pub fn format(&self, args: &(impl Args + ?Sized), grammar: &Grammar<'_>) -> String {
        let mut out = String::new();
        write_nodes(&self.0, args, grammar, None, &mut out);
        out
    }

    pub fn arguments(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        collect_arguments(&self.0, &mut names);
        names
    }

    pub fn plurals(&self) -> Vec<&Plural> {
        let mut found = Vec::new();
        collect_plurals(&self.0, &mut found);
        found
    }

    pub fn map_text(&self, change: &dyn Fn(&str) -> String) -> Message {
        Message(map_nodes(&self.0, change))
    }

    pub fn to_source(&self) -> String {
        let mut out = String::new();
        write_source(&self.0, false, &mut out);
        out
    }
}

struct Counted {
    value: f64,
    operands: Operands,
    written: Option<String>,
}

fn counted(arg: &Arg) -> Option<Counted> {
    match arg {
        Arg::Number(value) => Some(Counted {
            value: *value,
            operands: Operands::from_number(*value),
            written: None,
        }),
        Arg::Numeral(text) | Arg::Text(text) => {
            let operands = Operands::from_text(text)?;
            let value: f64 = text.trim().parse().ok()?;
            Some(Counted {
                value,
                operands,
                written: Some(text.trim().to_owned()),
            })
        }
    }
}

fn write_nodes(
    nodes: &[Node],
    args: &(impl Args + ?Sized),
    grammar: &Grammar<'_>,
    pound: Option<&str>,
    out: &mut String,
) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Pound => out.push_str(pound.unwrap_or("#")),
            Node::Arg(name) => match args.get(name) {
                Some(Arg::Text(text)) => out.push_str(text),
                Some(Arg::Numeral(text)) => {
                    out.push_str(&number::localize(text, false, grammar.symbols))
                }
                Some(Arg::Number(value)) => {
                    out.push_str(&number::format(*value, Style::PLAIN, grammar.symbols))
                }
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            },
            Node::Number { name, style } => match args.get(name).and_then(numeric) {
                Some(value) => out.push_str(&number::format(value, *style, grammar.symbols)),
                None => match args.get(name) {
                    Some(Arg::Text(text)) => out.push_str(text),
                    _ => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                },
            },
            Node::Plural(plural) => {
                let Some(count) = args.get(&plural.name).and_then(counted) else {
                    let placeholder = format!("{{{}}}", plural.name);
                    if let Some((_, body)) = plural
                        .cases
                        .iter()
                        .find(|(category, _)| *category == Category::Other)
                    {
                        write_nodes(body, args, grammar, Some(&placeholder), out);
                    }
                    continue;
                };
                let body = plural
                    .exact
                    .iter()
                    .find(|(value, _)| *value == count.value)
                    .map(|(_, body)| body);
                let shown = count.value - plural.offset;
                let (operands, written) = if plural.offset == 0.0 {
                    (count.operands, count.written.clone())
                } else {
                    (Operands::from_number(shown), None)
                };
                let pound = match written {
                    Some(text) => {
                        let negative = text.starts_with('-');
                        let digits = text.trim_start_matches(['-', '+']);
                        let local = number::localize(digits, true, grammar.symbols);
                        if negative {
                            format!("{}{local}", grammar.symbols.minus)
                        } else {
                            local
                        }
                    }
                    None => number::format(shown, Style::DEFAULT, grammar.symbols),
                };
                let body = body.or_else(|| {
                    let rules = if plural.ordinal {
                        grammar.ordinal
                    } else {
                        grammar.cardinal
                    };
                    let category = rules.select(&operands);
                    plural
                        .cases
                        .iter()
                        .find(|(candidate, _)| *candidate == category)
                        .or_else(|| {
                            plural
                                .cases
                                .iter()
                                .find(|(candidate, _)| *candidate == Category::Other)
                        })
                        .map(|(_, body)| body)
                });
                if let Some(body) = body {
                    write_nodes(body, args, grammar, Some(&pound), out);
                }
            }
            Node::Select { name, cases } => {
                let key = match args.get(name) {
                    Some(Arg::Text(text) | Arg::Numeral(text)) => text.clone(),
                    Some(Arg::Number(value)) => super::plural::plain_decimal(*value),
                    None => String::new(),
                };
                let body = cases
                    .iter()
                    .find(|(candidate, _)| *candidate == key)
                    .or_else(|| cases.iter().find(|(candidate, _)| candidate == "other"))
                    .map(|(_, body)| body);
                if let Some(body) = body {
                    write_nodes(body, args, grammar, pound, out);
                }
            }
        }
    }
}

fn numeric(arg: &Arg) -> Option<f64> {
    match arg {
        Arg::Number(value) => Some(*value),
        Arg::Numeral(text) | Arg::Text(text) => text.trim().parse().ok(),
    }
}

fn collect_arguments(nodes: &[Node], names: &mut BTreeSet<String>) {
    for node in nodes {
        match node {
            Node::Text(_) | Node::Pound => {}
            Node::Arg(name) | Node::Number { name, .. } => {
                names.insert(name.clone());
            }
            Node::Plural(plural) => {
                names.insert(plural.name.clone());
                for (_, body) in &plural.exact {
                    collect_arguments(body, names);
                }
                for (_, body) in &plural.cases {
                    collect_arguments(body, names);
                }
            }
            Node::Select { name, cases } => {
                names.insert(name.clone());
                for (_, body) in cases {
                    collect_arguments(body, names);
                }
            }
        }
    }
}

fn collect_plurals<'a>(nodes: &'a [Node], found: &mut Vec<&'a Plural>) {
    for node in nodes {
        match node {
            Node::Plural(plural) => {
                found.push(plural);
                for (_, body) in &plural.exact {
                    collect_plurals(body, found);
                }
                for (_, body) in &plural.cases {
                    collect_plurals(body, found);
                }
            }
            Node::Select { cases, .. } => {
                for (_, body) in cases {
                    collect_plurals(body, found);
                }
            }
            _ => {}
        }
    }
}

fn map_nodes(nodes: &[Node], change: &dyn Fn(&str) -> String) -> Vec<Node> {
    nodes
        .iter()
        .map(|node| match node {
            Node::Text(text) => Node::Text(change(text)),
            Node::Plural(plural) => Node::Plural(Plural {
                name: plural.name.clone(),
                ordinal: plural.ordinal,
                offset: plural.offset,
                exact: plural
                    .exact
                    .iter()
                    .map(|(value, body)| (*value, map_nodes(body, change)))
                    .collect(),
                cases: plural
                    .cases
                    .iter()
                    .map(|(category, body)| (*category, map_nodes(body, change)))
                    .collect(),
            }),
            Node::Select { name, cases } => Node::Select {
                name: name.clone(),
                cases: cases
                    .iter()
                    .map(|(key, body)| (key.clone(), map_nodes(body, change)))
                    .collect(),
            },
            other => other.clone(),
        })
        .collect()
}

fn write_source(nodes: &[Node], in_plural: bool, out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => {
                for c in text.chars() {
                    match c {
                        '\'' => out.push_str("''"),
                        '{' | '}' => {
                            out.push('\'');
                            out.push(c);
                            out.push('\'');
                        }
                        '#' if in_plural => out.push_str("'#'"),
                        other => out.push(other),
                    }
                }
            }
            Node::Pound => out.push('#'),
            Node::Arg(name) => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
            Node::Number { name, style } => {
                out.push('{');
                out.push_str(name);
                out.push_str(", number");
                if *style != Style::DEFAULT {
                    out.push_str(", ::");
                    out.push_str(&skeleton(*style));
                }
                out.push('}');
            }
            Node::Plural(plural) => {
                out.push('{');
                out.push_str(&plural.name);
                out.push_str(if plural.ordinal {
                    ", selectordinal,"
                } else {
                    ", plural,"
                });
                if plural.offset != 0.0 {
                    out.push_str(&format!(" offset:{}", plural.offset));
                }
                for (value, body) in &plural.exact {
                    out.push_str(&format!(" ={value} {{"));
                    write_source(body, true, out);
                    out.push('}');
                }
                for (category, body) in &plural.cases {
                    out.push(' ');
                    out.push_str(category.name());
                    out.push_str(" {");
                    write_source(body, true, out);
                    out.push('}');
                }
                out.push('}');
            }
            Node::Select { name, cases } => {
                out.push('{');
                out.push_str(name);
                out.push_str(", select,");
                for (key, body) in cases {
                    out.push(' ');
                    out.push_str(key);
                    out.push_str(" {");
                    write_source(body, in_plural, out);
                    out.push('}');
                }
                out.push('}');
            }
        }
    }
}

fn skeleton(style: Style) -> String {
    let mut tokens = Vec::new();
    if style.percent {
        tokens.push("percent".to_owned());
    }
    if !style.grouping {
        tokens.push("group-off".to_owned());
    }
    if style.max_fraction == 0 {
        tokens.push("precision-integer".to_owned());
    } else {
        let optional = style.max_fraction.saturating_sub(style.min_fraction);
        tokens.push(format!(
            ".{}{}",
            "0".repeat(style.min_fraction),
            "#".repeat(optional)
        ));
    }
    tokens.join(" ")
}

pub fn pseudo_text(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let swapped = match c {
            'a' => 'å',
            'b' => 'b',
            'c' => 'ç',
            'd' => 'ð',
            'e' => 'é',
            'f' => 'ƒ',
            'g' => 'ĝ',
            'h' => 'ĥ',
            'i' => 'î',
            'j' => 'ĵ',
            'k' => 'ķ',
            'l' => 'ļ',
            'm' => 'm',
            'n' => 'ñ',
            'o' => 'ö',
            'p' => 'þ',
            'q' => 'q',
            'r' => 'ŕ',
            's' => 'š',
            't' => 'ţ',
            'u' => 'û',
            'v' => 'v',
            'w' => 'ŵ',
            'x' => 'x',
            'y' => 'ý',
            'z' => 'ž',
            'A' => 'Å',
            'B' => 'B',
            'C' => 'Ç',
            'D' => 'Ð',
            'E' => 'É',
            'F' => 'F',
            'G' => 'Ĝ',
            'H' => 'Ĥ',
            'I' => 'Î',
            'J' => 'Ĵ',
            'K' => 'Ķ',
            'L' => 'Ļ',
            'M' => 'M',
            'N' => 'Ñ',
            'O' => 'Ö',
            'P' => 'Þ',
            'Q' => 'Q',
            'R' => 'Ŕ',
            'S' => 'Š',
            'T' => 'Ţ',
            'U' => 'Û',
            'V' => 'V',
            'W' => 'Ŵ',
            'X' => 'X',
            'Y' => 'Ý',
            'Z' => 'Ž',
            other => other,
        };
        out.push(swapped);
    }
    out
}

pub fn pseudo(message: &Message) -> Message {
    let letters = letters(&message.0);
    let pad = (letters as f32 * 0.35).ceil() as usize;
    let mut nodes = vec![Node::Text("[".to_owned())];
    nodes.extend(message.map_text(&pseudo_text).0);
    let mut tail = String::new();
    if pad > 0 {
        tail.push(' ');
        for index in 0..pad {
            tail.push(if index % 2 == 0 { '·' } else { '~' });
        }
    }
    tail.push(']');
    nodes.push(Node::Text(tail));
    Message(nodes)
}

fn letters(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Text(text) => text.chars().filter(|c| c.is_alphabetic()).count(),
            Node::Plural(plural) => plural
                .exact
                .iter()
                .map(|(_, body)| letters(body))
                .chain(plural.cases.iter().map(|(_, body)| letters(body)))
                .max()
                .unwrap_or(0),
            Node::Select { cases, .. } => cases
                .iter()
                .map(|(_, body)| letters(body))
                .max()
                .unwrap_or(0),
            _ => 0,
        })
        .sum()
}
