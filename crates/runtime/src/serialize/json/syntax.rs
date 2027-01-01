use std::borrow::Cow;
use std::fmt::Write as _;

#[derive(Clone, Debug)]
pub enum Json {
    Null,
    Bool(bool),
    Number(Box<str>),
    String(String),
    Array(Vec<Json>),
    Object(Vec<Member>),
}

#[derive(Clone, Debug)]
pub struct Member {
    pub key: String,
    pub value: Json,
    pub line: u32,
}

impl PartialEq for Json {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|(a, b)| a.key == b.key && a.value == b.value)
            }
            _ => false,
        }
    }
}

impl Json {
    pub fn object() -> Self {
        Self::Object(Vec::new())
    }

    pub fn string(text: impl Into<String>) -> Self {
        Self::String(text.into())
    }

    pub fn f32(value: f32) -> Self {
        Self::Number(format_f32(value).into())
    }

    pub fn f64(value: f64) -> Self {
        Self::Number(format_f64(value).into())
    }

    pub fn int(value: i64) -> Self {
        Self::Number(value.to_string().into())
    }

    pub fn uint(value: u64) -> Self {
        Self::Number(value.to_string().into())
    }

    pub fn push(&mut self, key: &str, value: Json) {
        if let Self::Object(members) = self {
            members.push(Member {
                key: key.to_owned(),
                value,
                line: 0,
            });
        }
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Self::Object(members) => members
                .iter()
                .find(|member| member.key == key)
                .map(|member| &member.value),
            _ => None,
        }
    }

    pub fn member(&self, key: &str) -> Option<&Member> {
        match self {
            Self::Object(members) => members.iter().find(|member| member.key == key),
            _ => None,
        }
    }

    pub fn members(&self) -> &[Member] {
        match self {
            Self::Object(members) => members,
            _ => &[],
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Number(text) => text.parse::<f32>().ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(text) => text.parse::<f64>().ok(),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Number(text) => text.parse::<i64>().ok().or_else(|| {
                let value = text.parse::<f64>().ok()?;
                (value.fract() == 0.0 && value.abs() < 9.0e15).then_some(value as i64)
            }),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(text) => text
                .parse::<u64>()
                .ok()
                .or_else(|| u64::try_from(self.as_i64()?).ok()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    fn is_scalar(&self) -> bool {
        !matches!(self, Self::Array(_) | Self::Object(_))
    }

    pub fn from_serde(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(value) => Self::Bool(*value),
            serde_json::Value::Number(number) => Self::Number(number.to_string().into()),
            serde_json::Value::String(text) => Self::String(text.clone()),
            serde_json::Value::Array(items) => {
                Self::Array(items.iter().map(Self::from_serde).collect())
            }
            serde_json::Value::Object(map) => Self::Object(
                map.iter()
                    .map(|(key, value)| Member {
                        key: key.clone(),
                        value: Self::from_serde(value),
                        line: 0,
                    })
                    .collect(),
            ),
        }
    }

    pub fn to_compact(&self) -> String {
        let mut out = String::new();
        write_compact(self, &mut out);
        out
    }
}

pub fn format_f32(value: f32) -> String {
    if value.is_infinite() {
        return if value > 0.0 { "1e999" } else { "-1e999" }.to_owned();
    }
    format!("{value}")
}

pub fn format_f64(value: f64) -> String {
    if value.is_infinite() {
        return if value > 0.0 { "1e999" } else { "-1e999" }.to_owned();
    }
    format!("{value}")
}

pub fn print(value: &Json) -> String {
    let mut out = String::with_capacity(256);
    write_value(value, 0, &mut out);
    out.push('\n');
    out
}

fn indent(depth: usize, out: &mut String) {
    for _ in 0..depth {
        out.push('\t');
    }
}

fn write_value(value: &Json, depth: usize, out: &mut String) {
    match value {
        Json::Array(items) if !items.is_empty() && !items.iter().all(Json::is_scalar) => {
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                indent(depth + 1, out);
                write_value(item, depth + 1, out);
                if index + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(depth, out);
            out.push(']');
        }
        Json::Object(members) if !members.is_empty() => {
            out.push_str("{\n");
            for (index, member) in members.iter().enumerate() {
                indent(depth + 1, out);
                write_string(&member.key, out);
                out.push_str(": ");
                write_value(&member.value, depth + 1, out);
                if index + 1 < members.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(depth, out);
            out.push('}');
        }
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_compact(item, out);
            }
            out.push(']');
        }
        other => write_compact(other, out),
    }
}

fn write_compact(value: &Json, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(text) => out.push_str(text),
        Json::String(text) => write_string(text, out),
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_compact(item, out);
            }
            out.push(']');
        }
        Json::Object(members) => {
            out.push('{');
            for (index, member) in members.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(&member.key, out);
                out.push(':');
                write_compact(&member.value, out);
            }
            out.push('}');
        }
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: u32,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// How deep arrays and objects may nest: far past any scene, short of what
/// would overflow the stack.
const MAX_DEPTH: usize = 512;

pub fn parse(text: &str) -> Result<Json, ParseError> {
    parse_keeping(text, Keep::All)
}

pub fn parse_members(text: &str, members: &[&str]) -> Result<Json, ParseError> {
    parse_keeping(text, Keep::Members(members))
}

#[derive(Clone, Copy)]
enum Keep<'k> {
    All,
    Members(&'k [&'k str]),
    Nothing,
}

impl Keep<'_> {
    fn any(self) -> bool {
        !matches!(self, Self::Nothing)
    }

    fn of_member(self, key: &str) -> Self {
        match self {
            Self::Members(members) if !members.contains(&key) => Keep::Nothing,
            Self::Members(_) => Keep::All,
            whole => whole,
        }
    }
}

fn parse_keeping(text: &str, keep: Keep<'_>) -> Result<Json, ParseError> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        text,
        at: 0,
        line: 1,
        skipped_keys: Vec::new(),
    };
    parser.skip_space();
    let value = parser.value(0, keep)?;
    parser.skip_space();
    if parser.at != parser.bytes.len() {
        return Err(parser.error("text after the end of the document"));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    at: usize,
    line: u32,
    skipped_keys: Vec<Cow<'a, str>>,
}

impl<'a> Parser<'a> {
    fn error(&self, message: &str) -> ParseError {
        ParseError {
            line: self.line,
            message: message.to_owned(),
        }
    }

    fn skip_space(&mut self) {
        while let Some(&byte) = self.bytes.get(self.at) {
            match byte {
                b'\n' => {
                    self.line += 1;
                    self.at += 1;
                }
                b' ' | b'\t' | b'\r' => self.at += 1,
                _ => break,
            }
        }
    }

    fn expect(&mut self, byte: u8, what: &str) -> Result<(), ParseError> {
        if self.bytes.get(self.at) == Some(&byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.error(what))
        }
    }

    fn value(&mut self, depth: usize, keep: Keep<'_>) -> Result<Json, ParseError> {
        if depth > MAX_DEPTH {
            return Err(self.error("nested too deeply"));
        }
        match self.bytes.get(self.at) {
            None => Err(self.error("unexpected end of the document")),
            Some(b'{') => self.object(depth, keep),
            Some(b'[') => self.array(depth, keep),
            Some(b'"') => self.string(keep.any()).map(Json::String),
            Some(b't') => self.keyword("true", Json::Bool(true)),
            Some(b'f') => self.keyword("false", Json::Bool(false)),
            Some(b'n') => self.keyword("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => {
                let number = self.number()?;
                Ok(if keep.any() {
                    Json::Number(number.into())
                } else {
                    Json::Null
                })
            }
            Some(_) => Err(self.error("expected a value")),
        }
    }

    fn keyword(&mut self, word: &str, value: Json) -> Result<Json, ParseError> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(self.error("expected a value"))
        }
    }

    fn number(&mut self) -> Result<&str, ParseError> {
        let start = self.at;
        let digits = |parser: &mut Self| {
            let from = parser.at;
            while parser.bytes.get(parser.at).is_some_and(u8::is_ascii_digit) {
                parser.at += 1;
            }
            parser.at > from
        };
        if self.bytes.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        if self.bytes.get(self.at) == Some(&b'0') {
            self.at += 1;
        } else if !digits(self) {
            return Err(self.error("malformed number"));
        }
        if self.bytes.get(self.at) == Some(&b'.') {
            self.at += 1;
            if !digits(self) {
                return Err(self.error("malformed number"));
            }
        }
        if matches!(self.bytes.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.bytes.get(self.at), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if !digits(self) {
                return Err(self.error("malformed number"));
            }
        }
        Ok(&self.text[start..self.at])
    }

    fn string(&mut self, keep: bool) -> Result<String, ParseError> {
        self.expect(b'"', "expected a string")?;
        let mut out = String::new();
        loop {
            let start = self.at;
            while let Some(&byte) = self.bytes.get(self.at) {
                if byte == b'"' || byte == b'\\' || byte < 0x20 {
                    break;
                }
                self.at += 1;
            }
            if keep {
                out.push_str(&self.text[start..self.at]);
            }
            match self.bytes.get(self.at) {
                None => return Err(self.error("unterminated string")),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    let escape = *self
                        .bytes
                        .get(self.at)
                        .ok_or_else(|| self.error("unterminated string"))?;
                    self.at += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let high = self.hex4()?;
                            let code = if (0xd800..0xdc00).contains(&high) {
                                if !self.bytes[self.at..].starts_with(b"\\u") {
                                    return Err(self.error("unpaired surrogate"));
                                }
                                self.at += 2;
                                let low = self.hex4()?;
                                if !(0xdc00..0xe000).contains(&low) {
                                    return Err(self.error("unpaired surrogate"));
                                }
                                0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)
                            } else {
                                high
                            };
                            out.push(char::from_u32(code).ok_or_else(|| self.error("bad escape"))?);
                        }
                        _ => return Err(self.error("bad escape")),
                    }
                }
                Some(_) => return Err(self.error("control character in a string")),
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let digits = self
            .text
            .get(self.at..self.at + 4)
            .ok_or_else(|| self.error("bad escape"))?;
        let code = u32::from_str_radix(digits, 16).map_err(|_| self.error("bad escape"))?;
        self.at += 4;
        Ok(code)
    }

    fn array(&mut self, depth: usize, keep: Keep<'_>) -> Result<Json, ParseError> {
        let keep = if keep.any() { Keep::All } else { keep };
        self.at += 1;
        let mut items = Vec::new();
        self.skip_space();
        if self.bytes.get(self.at) == Some(&b']') {
            self.at += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_space();
            let item = self.value(depth + 1, keep)?;
            if keep.any() {
                items.push(item);
            }
            self.skip_space();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(self.error("expected ',' or ']'")),
            }
        }
    }

    fn object(&mut self, depth: usize, keep: Keep<'_>) -> Result<Json, ParseError> {
        if !keep.any() {
            return self.skip_object(depth);
        }
        self.at += 1;
        let mut members: Vec<Member> = Vec::new();
        self.skip_space();
        if self.bytes.get(self.at) == Some(&b'}') {
            self.at += 1;
            return Ok(Json::Object(members));
        }
        loop {
            self.skip_space();
            let line = self.line;
            let key = self.string(true)?;
            if members.iter().any(|member| member.key == key) {
                return Err(ParseError {
                    line,
                    message: format!("the key \"{key}\" appears twice"),
                });
            }
            self.skip_space();
            self.expect(b':', "expected ':'")?;
            self.skip_space();
            let value = self.value(depth + 1, keep.of_member(&key))?;
            members.push(Member { key, value, line });
            self.skip_space();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    if let Keep::Members(kept) = keep {
                        members.retain(|member| kept.contains(&member.key.as_str()));
                    }
                    return Ok(Json::Object(members));
                }
                _ => return Err(self.error("expected ',' or '}'")),
            }
        }
    }

    fn skip_object(&mut self, depth: usize) -> Result<Json, ParseError> {
        self.at += 1;
        self.skip_space();
        if self.bytes.get(self.at) == Some(&b'}') {
            self.at += 1;
            return Ok(Json::Null);
        }
        let own_keys = self.skipped_keys.len();
        loop {
            self.skip_space();
            let (line, start) = (self.line, self.at);
            self.string(false)?;
            let written = &self.text[start + 1..self.at - 1];
            let key = if written.contains('\\') {
                (self.line, self.at) = (line, start);
                Cow::Owned(self.string(true)?)
            } else {
                Cow::Borrowed(written)
            };
            if self.skipped_keys[own_keys..].contains(&key) {
                return Err(ParseError {
                    line,
                    message: format!("the key \"{key}\" appears twice"),
                });
            }
            self.skipped_keys.push(key);
            self.skip_space();
            self.expect(b':', "expected ':'")?;
            self.skip_space();
            self.value(depth + 1, Keep::Nothing)?;
            self.skip_space();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    self.skipped_keys.truncate(own_keys);
                    return Ok(Json::Null);
                }
                _ => return Err(self.error("expected ',' or '}'")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_text_round_trips_exactly() {
        let text = "{\n\t\"class\": \"Model\",\n\t\"properties\": {\n\t\t\"Size\": [1.2, 0.8, -0],\n\t\t\"Tags\": [\"a\\\"b\", \"\\u0001\"],\n\t\t\"Empty\": {},\n\t\t\"None\": []\n\t},\n\t\"children\": [\n\t\t{\n\t\t\t\"x\": 1e999\n\t\t}\n\t]\n}\n";
        let value = parse(text).unwrap();
        assert_eq!(print(&value), text);
        assert_eq!(
            value
                .get("properties")
                .unwrap()
                .member("Tags")
                .unwrap()
                .line,
            5
        );
        assert_eq!(
            value.get("children").unwrap().as_array().unwrap()[0]
                .get("x")
                .unwrap()
                .as_f32(),
            Some(f32::INFINITY)
        );
    }

    #[test]
    fn parse_errors_include_line_numbers() {
        let error = parse("{\n\t\"a\": 1,\n\t\"a\": 2\n}").unwrap_err();
        assert_eq!(error.line, 3);
        assert!(parse("{\"a\": 01}").is_err());
        assert!(parse("[1,]").is_err());
        assert!(parse("{} x").is_err());
        assert_eq!(
            parse("\"\\ud83d\\ude00\"").unwrap(),
            Json::String("😀".into())
        );
    }

    #[test]
    fn picked_members_equal_full_parse() {
        let text = r#"{
            "class": "Folder",
            "children": [{"a": [1.5e3, {"a": null}]}, "\u00e9 \"", {"a": true}],
            "about": {"title": "A", "meta": {"n": [0, {}]}}
        }"#;
        let picked = parse_members(text, &["class", "about", "absent"]).unwrap();
        let full = parse(text).unwrap();
        assert_eq!(picked.get("class").unwrap().as_str(), Some("Folder"));
        assert_eq!(picked.get("about"), full.get("about"));
        assert_eq!(picked.member("about").unwrap().line, 4);
        assert_eq!(picked.members().len(), 2);
    }

    #[test]
    fn unselected_members_use_full_parse_validation() {
        for skipped in [
            "[1,]",
            "[01]",
            "[1.]",
            "\"\\x\"",
            "\"\\ud83d\"",
            "\"a\nb\"",
            "tru",
            "{\"a\":\n{\"b\": 1,\n\"b\": 2}}",
            "{\"a\": 1,\n\"\\u0061\": 2}",
            "{\"a\" 1}",
            "{\"a\": 1",
            &"[".repeat(MAX_DEPTH + 1),
        ] {
            let text = format!("{{\"class\": \"Folder\",\n\"children\": {skipped}}}");
            let error = parse(&text).unwrap_err();
            assert_eq!(parse_members(&text, &["class"]), Err(error), "{skipped}");
        }
        assert!(parse_members(r#"{"x": [{"a": {"a": 1}}, {"a": 2}]}"#, &[]).is_ok());
    }

    #[test]
    fn f32_printing_is_shortest_and_exact() {
        let mut state = 0x1234_5678_9abc_def0u64;
        for _ in 0..200_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let value = f32::from_bits(state as u32);
            if value.is_nan() {
                continue;
            }
            let text = format_f32(value);
            let back: f32 = text.parse().unwrap();
            assert_eq!(back.to_bits(), value.to_bits(), "{text}");
            assert_eq!(
                Json::Number(text.clone().into())
                    .as_f32()
                    .unwrap()
                    .to_bits(),
                value.to_bits()
            );
        }
        assert_eq!(format_f32(0.1), "0.1");
        assert_eq!(format_f32(1.0), "1");
        assert_eq!(format_f32(-0.0), "-0");
    }
}
