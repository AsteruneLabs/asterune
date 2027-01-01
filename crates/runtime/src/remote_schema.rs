use asterune_game_protocol::RemoteValue;

use crate::enums::CORE_ENUMS;
use crate::instance;
use crate::instance::ClassId;
use crate::world::World;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RemoteType {
    Any,
    Nil,
    Boolean,
    Number {
        min: f64,
        max: f64,
        integer: bool,
    },
    String {
        max: usize,
    },
    Buffer {
        max: usize,
    },
    Vector3,
    Vector2,
    Transform,
    Color,
    UDim,
    UDim2,
    EnumItem(Option<String>),
    Instance(Option<&'static str>),
    Array {
        item: Box<RemoteType>,
        max: usize,
    },
    Map {
        key: Box<RemoteType>,
        value: Box<RemoteType>,
        max: usize,
    },
    Record(Vec<(String, RemoteType)>),
    Union(Vec<RemoteType>),
}

const UNBOUNDED: usize = usize::MAX;

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn skip_space(&mut self) {
        while self.text[self.at..].starts_with(char::is_whitespace) {
            self.at += self.text[self.at..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
        }
    }

    fn eat(&mut self, token: &str) -> bool {
        self.skip_space();
        if self.text[self.at..].starts_with(token) {
            self.at += token.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(format!("expected '{token}' at {}", self.rest()))
        }
    }

    fn rest(&self) -> String {
        let rest = &self.text[self.at..];
        if rest.is_empty() {
            "the end".to_owned()
        } else {
            format!("'{}'", rest.chars().take(16).collect::<String>())
        }
    }

    fn name(&mut self) -> Result<&'a str, String> {
        self.skip_space();
        let start = self.at;
        let rest = &self.text[start..];
        let length = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
            .unwrap_or(rest.len());
        if length == 0 {
            return Err(format!("expected a type name at {}", self.rest()));
        }
        self.at += length;
        Ok(&self.text[start..start + length])
    }

    fn number(&mut self) -> Result<f64, String> {
        self.skip_space();
        for (word, value) in [
            ("-huge", f64::NEG_INFINITY),
            ("-inf", f64::NEG_INFINITY),
            ("huge", f64::INFINITY),
            ("inf", f64::INFINITY),
        ] {
            if self.eat(word) {
                return Ok(value);
            }
        }
        let rest = &self.text[self.at..];
        let length = rest
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .unwrap_or(rest.len());
        let word = &rest[..length];
        let value = word
            .parse::<f64>()
            .map_err(|_| format!("expected a number at {}", self.rest()))?;
        self.at += length;
        Ok(value)
    }

    fn limit(&mut self) -> Result<usize, String> {
        if !self.eat("(") {
            return Ok(UNBOUNDED);
        }
        let value = self.number()?;
        self.expect(")")?;
        if !value.is_finite() || value < 0.0 || value.fract() != 0.0 {
            return Err("a length limit must be a finite whole number at least 0".to_owned());
        }
        Ok(value.min(usize::MAX as f64) as usize)
    }

    fn full(&mut self) -> Result<RemoteType, String> {
        if self.depth >= 16 {
            return Err("a remote type nests at most 16 levels".to_owned());
        }
        self.depth += 1;
        let result = self.union();
        self.depth -= 1;
        result
    }

    fn union(&mut self) -> Result<RemoteType, String> {
        let mut options = vec![self.single()?];
        while self.eat("|") {
            options.push(self.single()?);
        }
        if self.eat("?") {
            options.push(RemoteType::Nil);
        }
        Ok(if options.len() == 1 {
            options.remove(0)
        } else {
            RemoteType::Union(options)
        })
    }

    fn single(&mut self) -> Result<RemoteType, String> {
        if self.eat("(") {
            let inner = self.full()?;
            self.expect(")")?;
            return Ok(inner);
        }
        if self.eat("{") {
            return self.table();
        }
        let name = self.name()?;
        Ok(match name {
            "any" => RemoteType::Any,
            "nil" => RemoteType::Nil,
            "boolean" | "bool" => RemoteType::Boolean,
            "number" | "integer" => {
                let integer = name == "integer";
                let (min, max) = if self.eat("(") {
                    let min = self.number()?;
                    self.expect(",")?;
                    let max = self.number()?;
                    self.expect(")")?;
                    if min > max {
                        return Err(format!("{name}({min}, {max}): the least is above the most"));
                    }
                    (min, max)
                } else {
                    (f64::NEG_INFINITY, f64::INFINITY)
                };
                RemoteType::Number { min, max, integer }
            }
            "string" => RemoteType::String { max: self.limit()? },
            "buffer" => RemoteType::Buffer { max: self.limit()? },
            "Vector3" => RemoteType::Vector3,
            "Vector2" => RemoteType::Vector2,
            "Transform" => RemoteType::Transform,
            "Color" => RemoteType::Color,
            "UDim" => RemoteType::UDim,
            "UDim2" => RemoteType::UDim2,
            "EnumItem" => RemoteType::EnumItem(None),
            "Instance" => RemoteType::Instance(None),
            name if name.starts_with("Enum.") => {
                let enum_name = &name["Enum.".len()..];
                if !CORE_ENUMS
                    .iter()
                    .any(|(candidate, _)| *candidate == enum_name)
                {
                    return Err(format!("there is no Enum.{enum_name}"));
                }
                RemoteType::EnumItem(Some(enum_name.to_owned()))
            }
            name => match class_name(name) {
                Some(class) => RemoteType::Instance(Some(class)),
                None => return Err(format!("'{name}' is not a type remotes carry")),
            },
        })
    }

    fn table(&mut self) -> Result<RemoteType, String> {
        if self.eat("[") {
            let key = self.full()?;
            self.expect("]")?;
            self.expect(":")?;
            let value = self.full()?;
            self.expect("}")?;
            return Ok(RemoteType::Map {
                key: Box::new(key),
                value: Box::new(value),
                max: self.limit()?,
            });
        }
        let mark = self.at;
        if let Ok(field) = self.name()
            && !field.contains('.')
            && self.eat(":")
        {
            let mut fields = vec![(field.to_owned(), self.full()?)];
            while self.eat(",") {
                if self.eat("}") {
                    return Ok(RemoteType::Record(fields));
                }
                let field = self.name()?.to_owned();
                self.expect(":")?;
                if fields.iter().any(|(known, _)| *known == field) {
                    return Err(format!("the field '{field}' is declared twice"));
                }
                fields.push((field, self.full()?));
            }
            self.expect("}")?;
            return Ok(RemoteType::Record(fields));
        }
        self.at = mark;
        let item = self.full()?;
        self.expect("}")?;
        Ok(RemoteType::Array {
            item: Box::new(item),
            max: self.limit()?,
        })
    }
}

fn class_name(name: &str) -> Option<&'static str> {
    ClassId::ALL.iter().find_map(|class| {
        let mut current = class.name();
        loop {
            if current == name {
                return Some(current);
            }
            current = instance::superclass_of(current)?;
        }
    })
}

pub(crate) fn parse(text: &str) -> Result<RemoteType, String> {
    let mut parser = Parser {
        text,
        at: 0,
        depth: 0,
    };
    let parsed = parser.full()?;
    parser.skip_space();
    if parser.at != text.len() {
        return Err(format!("unexpected {} in '{text}'", parser.rest()));
    }
    Ok(parsed)
}

#[derive(Clone, Debug)]
pub(crate) struct RemoteSchema {
    pub(crate) sources: Vec<String>,
    pub(crate) arguments: Vec<RemoteType>,
}

impl RemoteSchema {
    pub(crate) fn new(sources: Vec<String>) -> Result<Self, String> {
        let arguments = sources
            .iter()
            .enumerate()
            .map(|(index, source)| {
                parse(source).map_err(|error| format!("argument {}: {error}", index + 1))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { sources, arguments })
    }

    pub(crate) fn check(&self, values: &[RemoteValue], world: &World) -> Result<(), String> {
        if values.len() > self.arguments.len()
            && values[self.arguments.len()..]
                .iter()
                .any(|value| *value != RemoteValue::Nil)
        {
            return Err(format!(
                "takes {} argument{}, got {}",
                self.arguments.len(),
                if self.arguments.len() == 1 { "" } else { "s" },
                values.len()
            ));
        }
        for (index, expected) in self.arguments.iter().enumerate() {
            let value = values.get(index).unwrap_or(&RemoteValue::Nil);
            check(expected, value, world).map_err(|why| {
                format!("argument {} ({}): {why}", index + 1, self.sources[index])
            })?;
        }
        Ok(())
    }
}

fn kind(value: &RemoteValue) -> &'static str {
    match value {
        RemoteValue::Nil => "nil",
        RemoteValue::Bool(_) => "boolean",
        RemoteValue::Number(_) => "number",
        RemoteValue::String(_) => "string",
        RemoteValue::Vector3(_) => "Vector3",
        RemoteValue::Instance(_) => "Instance",
        RemoteValue::Array(_) | RemoteValue::Map(_) => "table",
        RemoteValue::Vector2(_) => "Vector2",
        RemoteValue::Transform(_) => "Transform",
        RemoteValue::Color(_) => "Color",
        RemoteValue::UDim(..) => "UDim",
        RemoteValue::UDim2 { .. } => "UDim2",
        RemoteValue::EnumItem { .. } => "EnumItem",
        RemoteValue::Buffer(_) => "buffer",
    }
}

fn entries(value: &RemoteValue) -> Option<Vec<(RemoteValue, &RemoteValue)>> {
    match value {
        RemoteValue::Array(items) => Some(
            items
                .iter()
                .enumerate()
                .map(|(index, item)| (RemoteValue::Number(index as f64 + 1.0), item))
                .collect(),
        ),
        RemoteValue::Map(pairs) => Some(
            pairs
                .iter()
                .map(|(key, value)| (key.clone(), value))
                .collect(),
        ),
        _ => None,
    }
}

fn text_of(value: &RemoteValue) -> Option<&str> {
    match value {
        RemoteValue::String(text) => text.value.as_deref(),
        _ => None,
    }
}

pub(crate) fn check(
    expected: &RemoteType,
    value: &RemoteValue,
    world: &World,
) -> Result<(), String> {
    let mismatch = |name: &str| Err(format!("expected {name}, got {}", kind(value)));
    match (expected, value) {
        (RemoteType::Any, _) => Ok(()),
        (RemoteType::Nil, RemoteValue::Nil) => Ok(()),
        (RemoteType::Boolean, RemoteValue::Bool(_)) => Ok(()),
        (RemoteType::Number { min, max, integer }, RemoteValue::Number(number)) => {
            if !number.is_finite() {
                return Err("expected a finite number".to_owned());
            }
            if *integer && number.fract() != 0.0 {
                return Err(format!("expected a whole number, got {number}"));
            }
            if number < min || number > max {
                return Err(format!("{number} is outside {min}..{max}"));
            }
            Ok(())
        }
        (RemoteType::String { max }, RemoteValue::String(text)) => {
            let length = text.value.as_ref().map_or(0, String::len);
            if length > *max {
                return Err(format!("a string of {length} bytes is longer than {max}"));
            }
            Ok(())
        }
        (RemoteType::Buffer { max }, RemoteValue::Buffer(bytes)) => {
            if bytes.len() > *max {
                return Err(format!(
                    "a buffer of {} bytes is longer than {max}",
                    bytes.len()
                ));
            }
            Ok(())
        }
        (RemoteType::Vector3, RemoteValue::Vector3(_))
        | (RemoteType::Vector2, RemoteValue::Vector2(_))
        | (RemoteType::Transform, RemoteValue::Transform(_))
        | (RemoteType::Color, RemoteValue::Color(_))
        | (RemoteType::UDim, RemoteValue::UDim(..))
        | (RemoteType::UDim2, RemoteValue::UDim2 { .. }) => Ok(()),
        (RemoteType::EnumItem(name), RemoteValue::EnumItem { enum_type, .. }) => match name {
            Some(name) if name != enum_type => {
                Err(format!("expected Enum.{name}, got Enum.{enum_type}"))
            }
            _ => Ok(()),
        },
        (RemoteType::Instance(class), RemoteValue::Instance(id)) => {
            let Some(node) = world.node(*id) else {
                return Err("the Instance does not exist here".to_owned());
            };
            match class {
                Some(class) if !node.class.is_a(class) => {
                    Err(format!("expected a {class}, got a {}", node.class.name()))
                }
                _ => Ok(()),
            }
        }
        (RemoteType::Array { item, max }, _) => {
            let Some(entries) = entries(value) else {
                return mismatch("an array");
            };
            if entries.len() > *max {
                return Err(format!(
                    "an array of {} items is longer than {max}",
                    entries.len()
                ));
            }
            for (index, (key, entry)) in entries.iter().enumerate() {
                if *key != RemoteValue::Number(index as f64 + 1.0) {
                    return Err("expected an array, got a table with other keys".to_owned());
                }
                check(item, entry, world).map_err(|why| format!("[{}]: {why}", index + 1))?;
            }
            Ok(())
        }
        (
            RemoteType::Map {
                key,
                value: item,
                max,
            },
            _,
        ) => {
            let Some(entries) = entries(value) else {
                return mismatch("a map");
            };
            if entries.len() > *max {
                return Err(format!(
                    "a map of {} entries is larger than {max}",
                    entries.len()
                ));
            }
            for (entry_key, entry) in &entries {
                check(key, entry_key, world).map_err(|why| format!("a key: {why}"))?;
                check(item, entry, world)
                    .map_err(|why| format!("[{}]: {why}", describe_key(entry_key)))?;
            }
            Ok(())
        }
        (RemoteType::Record(fields), _) => {
            let Some(entries) = entries(value) else {
                return mismatch("a table");
            };
            for (entry_key, _) in &entries {
                let known = text_of(entry_key)
                    .is_some_and(|name| fields.iter().any(|(field, _)| field == name));
                if !known {
                    return Err(format!(
                        "the field {} is not declared",
                        describe_key(entry_key)
                    ));
                }
            }
            for (field, expected) in fields {
                let entry = entries
                    .iter()
                    .find(|(key, _)| text_of(key) == Some(field.as_str()))
                    .map_or(&RemoteValue::Nil, |(_, entry)| *entry);
                check(expected, entry, world).map_err(|why| format!(".{field}: {why}"))?;
            }
            Ok(())
        }
        (RemoteType::Union(options), _) => {
            let mut reasons = Vec::new();
            for option in options {
                match check(option, value, world) {
                    Ok(()) => return Ok(()),
                    Err(why) => reasons.push(why),
                }
            }
            Err(reasons.join("; or "))
        }
        (RemoteType::Nil, _) => mismatch("nil"),
        (RemoteType::Boolean, _) => mismatch("a boolean"),
        (RemoteType::Number { integer: true, .. }, _) => mismatch("an integer"),
        (RemoteType::Number { .. }, _) => mismatch("a number"),
        (RemoteType::String { .. }, _) => mismatch("a string"),
        (RemoteType::Buffer { .. }, _) => mismatch("a buffer"),
        (RemoteType::Vector3, _) => mismatch("a Vector3"),
        (RemoteType::Vector2, _) => mismatch("a Vector2"),
        (RemoteType::Transform, _) => mismatch("a Transform"),
        (RemoteType::Color, _) => mismatch("a Color"),
        (RemoteType::UDim, _) => mismatch("a UDim"),
        (RemoteType::UDim2, _) => mismatch("a UDim2"),
        (RemoteType::EnumItem(_), _) => mismatch("an EnumItem"),
        (RemoteType::Instance(Some(class)), _) => mismatch(class),
        (RemoteType::Instance(None), _) => mismatch("an Instance"),
    }
}

fn describe_key(key: &RemoteValue) -> String {
    match key {
        RemoteValue::String(text) => format!("\"{}\"", text.value.as_deref().unwrap_or("")),
        RemoteValue::Number(number) => number.to_string(),
        other => kind(other).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_protocol::SharedString;

    use super::*;

    fn text(value: &str) -> RemoteValue {
        RemoteValue::String(SharedString {
            id: 0,
            value: Some(value.to_owned()),
        })
    }

    fn fits(schema: &str, value: RemoteValue) -> Result<(), String> {
        check(&parse(schema).unwrap(), &value, &World::new())
    }

    #[test]
    fn remote_schema_parses_type_expressions() {
        assert_eq!(
            parse("number?").unwrap(),
            RemoteType::Union(vec![
                RemoteType::Number {
                    min: f64::NEG_INFINITY,
                    max: f64::INFINITY,
                    integer: false
                },
                RemoteType::Nil,
            ])
        );
        assert!(parse("{ [string]: { x: number, y: integer(0, 10) } }(8)").is_ok());
        assert!(parse("{Vector3}(100)").is_ok());
        assert!(parse("Enum.KeyCode | Object").is_ok());
        assert!(parse("Object").is_ok());
        assert!(parse("(string | number)?").is_ok());
        assert!(parse("Enum.NotAThing").is_err());
        assert!(parse("Banana").is_err());
        assert!(parse("number(5, 1)").is_err());
        assert!(parse("{ a: number, a: string }").is_err());
        assert!(parse("string extra").is_err());
        assert!(parse("number(-inf, huge)").is_ok());
        assert!(parse("string(1.5)").is_err());
        assert!(parse("buffer(inf)").is_err());
        assert!(parse(&format!("{}number{}", "{".repeat(1000), "}".repeat(1000))).is_err());
    }

    #[test]
    fn values_are_checked_deeply() {
        assert!(fits("integer(1, 3)", RemoteValue::Number(2.0)).is_ok());
        assert!(fits("integer(1, 3)", RemoteValue::Number(2.5)).is_err());
        assert!(fits("integer(1, 3)", RemoteValue::Number(4.0)).is_err());
        assert!(fits("number(1, 3)", RemoteValue::Number(f64::NAN)).is_err());
        assert!(fits("string(3)", text("abcd")).is_err());
        assert!(fits("buffer(4)", RemoteValue::Buffer(vec![0; 4])).is_ok());
        assert!(fits("buffer(4)", RemoteValue::Buffer(vec![0; 5])).is_err());
        assert!(
            fits(
                "{number}",
                RemoteValue::Array(vec![RemoteValue::Number(1.0), text("x")])
            )
            .is_err()
        );
        assert!(
            fits(
                "{number}(1)",
                RemoteValue::Array(vec![RemoteValue::Number(1.0); 2])
            )
            .is_err()
        );
        let record = RemoteValue::Map(vec![(text("hp"), RemoteValue::Number(5.0))]);
        assert!(fits("{ hp: number, name: string? }", record.clone()).is_ok());
        assert!(fits("{ hp: number, name: string }", record.clone()).is_err());
        assert!(
            fits("{ name: string? }", record).is_err(),
            "undeclared fields are refused"
        );
        assert!(
            fits(
                "{ [string]: number }",
                RemoteValue::Map(vec![(text("a"), RemoteValue::Number(1.0))])
            )
            .is_ok()
        );
        assert!(
            fits(
                "{ [string]: number }",
                RemoteValue::Array(vec![RemoteValue::Number(1.0)])
            )
            .is_err()
        );
        assert!(
            fits(
                "Enum.KeyCode",
                RemoteValue::EnumItem {
                    enum_type: "KeyCode".into(),
                    value: 1
                }
            )
            .is_ok()
        );
        assert!(
            fits(
                "Enum.KeyCode",
                RemoteValue::EnumItem {
                    enum_type: "Material".into(),
                    value: 1
                }
            )
            .is_err()
        );
        assert!(fits("Vector3 | string", text("x")).is_ok());
    }

    #[test]
    fn schema_counts_arguments() {
        let schema = RemoteSchema::new(vec!["number".into(), "string?".into()]).unwrap();
        let world = World::new();
        assert!(schema.check(&[RemoteValue::Number(1.0)], &world).is_ok());
        assert!(
            schema
                .check(
                    &[RemoteValue::Number(1.0), text("a"), RemoteValue::Nil],
                    &world
                )
                .is_ok()
        );
        assert!(
            schema
                .check(
                    &[RemoteValue::Number(1.0), text("a"), RemoteValue::Bool(true)],
                    &world
                )
                .is_err()
        );
        assert!(schema.check(&[], &world).is_err());
        assert!(RemoteSchema::new(vec!["nope".into()]).is_err());
    }
}
