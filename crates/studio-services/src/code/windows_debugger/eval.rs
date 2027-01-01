use super::values::{Kind, Memory, Value, elements, fields_of, load, read_u64, size_of};

pub(super) trait Scope: Memory {
    fn local(&self, name: &str) -> Option<Result<Value, String>>;
    fn global(&self, name: &str) -> Option<Value>;
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Int(i128),
    Float(f64),
    Text(String),
    Char(char),
    Name(String),
    Punct(&'static str),
}

const PUNCTUATION: [&str; 25] = [
    "::", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "+", "-", "*", "/", "%", "!", "<", ">",
    "(", ")", "[", "]", ".", "&", "|", "^",
];

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c.is_whitespace() {
            at += 1;
        } else if c.is_ascii_digit() {
            let start = at;
            let field = matches!(out.last(), Some(Token::Punct(".")));
            while at < chars.len() && (chars[at].is_ascii_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
            let mut float = false;
            if !field
                && at + 1 < chars.len()
                && chars[at] == '.'
                && chars[at + 1].is_ascii_digit()
                && !chars[start..at].iter().any(|c| c.is_ascii_alphabetic())
            {
                float = true;
                at += 1;
                while at < chars.len() && (chars[at].is_ascii_digit() || chars[at] == '_') {
                    at += 1;
                }
                if at < chars.len() && matches!(chars[at], 'e' | 'E') {
                    at += 1;
                    if at < chars.len() && matches!(chars[at], '+' | '-') {
                        at += 1;
                    }
                    while at < chars.len() && chars[at].is_ascii_digit() {
                        at += 1;
                    }
                }
                while at < chars.len() && (chars[at].is_ascii_alphanumeric() || chars[at] == '_') {
                    at += 1;
                }
            }
            let literal: String = chars[start..at].iter().filter(|c| **c != '_').collect();
            out.push(if float {
                Token::Float(parse_float(&literal)?)
            } else {
                number(&literal)?
            });
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
            out.push(Token::Name(chars[start..at].iter().collect()));
        } else if c == '"' {
            at += 1;
            let mut text = String::new();
            loop {
                let Some(&c) = chars.get(at) else {
                    return Err("Unterminated string literal".into());
                };
                at += 1;
                match c {
                    '"' => break,
                    '\\' => {
                        text.push(escape(chars.get(at).copied())?);
                        at += 1;
                    }
                    c => text.push(c),
                }
            }
            out.push(Token::Text(text));
        } else if c == '\'' {
            let (value, length) = match (chars.get(at + 1), chars.get(at + 2), chars.get(at + 3)) {
                (Some('\\'), Some(&escaped), Some('\'')) => (escape(Some(escaped))?, 4),
                (Some(&value), Some('\''), _) => (value, 3),
                _ => return Err("Unterminated character literal".into()),
            };
            out.push(Token::Char(value));
            at += length;
        } else {
            let rest: String = chars[at..chars.len().min(at + 2)].iter().collect();
            let Some(punct) = PUNCTUATION.iter().find(|punct| rest.starts_with(**punct)) else {
                return Err(format!("unexpected '{c}'"));
            };
            out.push(Token::Punct(punct));
            at += punct.chars().count();
        }
    }
    Ok(out)
}

fn escape(c: Option<char>) -> Result<char, String> {
    Ok(match c {
        Some('n') => '\n',
        Some('t') => '\t',
        Some('r') => '\r',
        Some('0') => '\0',
        Some(c @ ('\\' | '"' | '\'')) => c,
        _ => return Err("unknown escape".into()),
    })
}

fn parse_float(literal: &str) -> Result<f64, String> {
    let literal = literal.trim_end_matches("f32").trim_end_matches("f64");
    literal
        .parse()
        .map_err(|_| format!("not a number: {literal}"))
}

fn number(literal: &str) -> Result<Token, String> {
    let (digits, radix) = match literal.get(..2) {
        Some("0x") => (&literal[2..], 16),
        Some("0o") => (&literal[2..], 8),
        Some("0b") => (&literal[2..], 2),
        _ => (literal, 10),
    };
    for suffix in ["f32", "f64"] {
        if radix == 10
            && let Some(digits) = digits.strip_suffix(suffix)
        {
            return parse_float(digits).map(Token::Float);
        }
    }
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let (digits, suffix) = digits.split_at(end);
    let known = [
        "", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ];
    if digits.is_empty() || !known.contains(&suffix) {
        return Err(format!("not a number: {literal}"));
    }
    i128::from_str_radix(digits, radix)
        .map(Token::Int)
        .map_err(|_| format!("Numeric literal out of range: {literal}"))
}

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Literal(Value),
    Path(String),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

const LEVELS: [&[&str]; 9] = [
    &["||"],
    &["&&"],
    &["==", "!=", "<", "<=", ">", ">="],
    &["|"],
    &["^"],
    &["&"],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn punct(&mut self, wanted: &str) -> bool {
        if matches!(self.peek(), Some(Token::Punct(punct)) if *punct == wanted) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        loop {
            let Some(Token::Punct(op)) = self.peek().cloned() else {
                return Ok(left);
            };
            if !LEVELS[level].contains(&op) {
                return Ok(left);
            }
            self.at += 1;
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
            if level == 2 {
                return Ok(left);
            }
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        for op in ["-", "!", "*"] {
            if self.punct(op) {
                return Ok(Expr::Unary(op, Box::new(self.unary()?)));
            }
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.primary()?;
        loop {
            if self.punct(".") {
                let name = match self.peek().cloned() {
                    Some(Token::Name(name)) => name,
                    Some(Token::Int(index)) => index.to_string(),
                    _ => return Err("Expected a field name after '.'".into()),
                };
                self.at += 1;
                expr = Expr::Field(Box::new(expr), name);
            } else if self.punct("[") {
                let index = self.binary(0)?;
                if !self.punct("]") {
                    return Err("']' expected".into());
                }
                expr = Expr::Index(Box::new(expr), Box::new(index));
            } else {
                return Ok(expr);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let Some(token) = self.peek().cloned() else {
            return Err("Unexpected end of expression".into());
        };
        self.at += 1;
        Ok(match token {
            Token::Int(value) => Expr::Literal(Value::Int(value)),
            Token::Float(value) => Expr::Literal(Value::Float(value)),
            Token::Text(text) => Expr::Literal(Value::Text(text)),
            Token::Char(value) => Expr::Literal(Value::Char(value)),
            Token::Name(name) if name == "true" => Expr::Literal(Value::Bool(true)),
            Token::Name(name) if name == "false" => Expr::Literal(Value::Bool(false)),
            Token::Name(mut name) => {
                while self.punct("::") {
                    match self.peek().cloned() {
                        Some(Token::Name(part)) => {
                            self.at += 1;
                            name = format!("{name}::{part}");
                        }
                        _ => return Err("Expected a name after '::'".into()),
                    }
                }
                Expr::Path(name)
            }
            Token::Punct("(") => {
                let inner = self.binary(0)?;
                if !self.punct(")") {
                    return Err("')' expected".into());
                }
                inner
            }
            Token::Punct(punct) => return Err(format!("unexpected '{punct}'")),
        })
    }
}

fn parse(text: &str) -> Result<Expr, String> {
    let mut parser = Parser {
        tokens: tokens(text)?,
        at: 0,
    };
    let expr = parser.binary(0)?;
    if parser.at < parser.tokens.len() {
        return Err(format!("unexpected {:?}", parser.tokens[parser.at]));
    }
    Ok(expr)
}

pub(super) fn evaluate(scope: &dyn Scope, text: &str) -> Result<Value, String> {
    eval(scope, &parse(text)?)
}

pub(super) fn holds(scope: &dyn Scope, text: &str) -> Result<bool, String> {
    match load(scope, &evaluate(scope, text)?)? {
        Value::Bool(value) => Ok(value),
        Value::Int(value) => Ok(value != 0),
        other => Err(format!("Expected a boolean condition, got {other:?}")),
    }
}

fn through_pointers(scope: &dyn Scope, mut value: Value) -> Result<Value, String> {
    for _ in 0..8 {
        let Value::Place { address, ty } = value else {
            return Ok(value);
        };
        let Kind::Pointer {
            to,
            function: false,
        } = *scope.kind(ty)
        else {
            return Ok(value);
        };
        let pointer = read_u64(scope, address)
            .ok_or_else(|| format!("cannot read the game's memory at {address:#x}"))?;
        if pointer == 0 {
            return Err("null pointer".into());
        }
        value = Value::Place {
            address: pointer,
            ty: to,
        };
    }
    Ok(value)
}

fn eval(scope: &dyn Scope, expr: &Expr) -> Result<Value, String> {
    match expr {
        Expr::Literal(value) => Ok(value.clone()),
        Expr::Path(name) => match scope.local(name) {
            Some(found) => found,
            None => scope
                .global(name)
                .ok_or_else(|| format!("no local or static named {name}")),
        },
        Expr::Field(inner, name) => {
            let value = through_pointers(scope, eval(scope, inner)?)?;
            let Value::Place { address, ty } = value else {
                return Err(format!("{name}: not a struct"));
            };
            let fields =
                fields_of(scope, address, ty).ok_or_else(|| format!("{name}: not a struct"))?;
            let wanted = if name.chars().all(|c| c.is_ascii_digit()) {
                format!("__{name}")
            } else {
                name.clone()
            };
            fields
                .into_iter()
                .find(|(field, _)| *field == wanted)
                .map(|(_, value)| value)
                .ok_or_else(|| format!("no field {name}"))
        }
        Expr::Index(inner, index) => {
            let value = through_pointers(scope, eval(scope, inner)?)?;
            let Value::Int(index) = load(scope, &eval(scope, index)?)? else {
                return Err("List index must be an integer".into());
            };
            let Value::Place { address, ty } = value else {
                return Err("only a list can be indexed".into());
            };
            let (start, element, count) =
                elements(scope, address, ty).ok_or("only a list can be indexed")?;
            if index < 0 || index as u64 >= count {
                return Err(format!(
                    "Index {index} out of bounds for a list of length {count}"
                ));
            }
            Ok(Value::Place {
                address: start + index as u64 * size_of(scope, element),
                ty: element,
            })
        }
        Expr::Unary("*", inner) => {
            let value = eval(scope, inner)?;
            if let Value::Place { address, ty } = value
                && let Kind::Pointer {
                    to,
                    function: false,
                } = *scope.kind(ty)
            {
                let pointer = read_u64(scope, address).ok_or("cannot read the game's memory")?;
                if pointer == 0 {
                    return Err("null pointer".into());
                }
                return Ok(Value::Place {
                    address: pointer,
                    ty: to,
                });
            }
            match value {
                Value::Place { .. } | Value::Text(_) => Ok(value),
                _ => Err("only a reference can be dereferenced".into()),
            }
        }
        Expr::Unary(op, inner) => match (*op, load(scope, &eval(scope, inner)?)?) {
            ("-", Value::Int(value)) => {
                value.checked_neg().map(Value::Int).ok_or("overflow".into())
            }
            ("-", Value::Float(value)) => Ok(Value::Float(-value)),
            ("!", Value::Bool(value)) => Ok(Value::Bool(!value)),
            ("!", Value::Int(value)) => Ok(Value::Int(!value)),
            (op, value) => Err(format!("cannot apply '{op}' to {}", what(&value))),
        },
        Expr::Binary("&&", left, right) => Ok(Value::Bool(
            truth(scope, eval(scope, left)?)? && truth(scope, eval(scope, right)?)?,
        )),
        Expr::Binary("||", left, right) => Ok(Value::Bool(
            truth(scope, eval(scope, left)?)? || truth(scope, eval(scope, right)?)?,
        )),
        Expr::Binary(op, left, right) => {
            let left = load(scope, &eval(scope, left)?)?;
            let right = load(scope, &eval(scope, right)?)?;
            binary(op, left, right)
        }
    }
}

fn truth(scope: &dyn Scope, value: Value) -> Result<bool, String> {
    match load(scope, &value)? {
        Value::Bool(value) => Ok(value),
        other => Err(format!(
            "'&&' and '||' require boolean operands, got {}",
            what(&other)
        )),
    }
}

fn what(value: &Value) -> &'static str {
    match value {
        Value::Int(_) => "a whole number",
        Value::Float(_) => "a number",
        Value::Bool(_) => "true or false",
        Value::Char(_) => "a character",
        Value::Text(_) => "text",
        Value::Place { .. } => "a value with fields",
    }
}

fn binary(op: &str, left: Value, right: Value) -> Result<Value, String> {
    use std::cmp::Ordering;
    let compare = |ordering: Option<Ordering>| -> Result<Value, String> {
        let ordering = ordering.ok_or("Cannot compare these values")?;
        Ok(Value::Bool(match op {
            "==" => ordering == Ordering::Equal,
            "!=" => ordering != Ordering::Equal,
            "<" => ordering == Ordering::Less,
            "<=" => ordering != Ordering::Greater,
            ">" => ordering == Ordering::Greater,
            _ => ordering != Ordering::Less,
        }))
    };
    let comparison = matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=");
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => {
            if comparison {
                return compare(Some(a.cmp(&b)));
            }
            let overflow = || "overflow".to_owned();
            Ok(Value::Int(match op {
                "+" => a.checked_add(b).ok_or_else(overflow)?,
                "-" => a.checked_sub(b).ok_or_else(overflow)?,
                "*" => a.checked_mul(b).ok_or_else(overflow)?,
                "/" => a.checked_div(b).ok_or("division by zero")?,
                "%" => a.checked_rem(b).ok_or("division by zero")?,
                "&" => a & b,
                "|" => a | b,
                "^" => a ^ b,
                "<<" => a
                    .checked_shl(u32::try_from(b).map_err(|_| overflow())?)
                    .ok_or_else(overflow)?,
                ">>" => a
                    .checked_shr(u32::try_from(b).map_err(|_| overflow())?)
                    .ok_or_else(overflow)?,
                _ => return Err(format!("cannot apply '{op}' to whole numbers")),
            }))
        }
        (a @ (Value::Int(_) | Value::Float(_)), b @ (Value::Int(_) | Value::Float(_))) => {
            let float = |value: Value| match value {
                Value::Int(value) => value as f64,
                Value::Float(value) => value,
                _ => unreachable!(),
            };
            let (a, b) = (float(a), float(b));
            if comparison {
                return compare(a.partial_cmp(&b));
            }
            Ok(Value::Float(match op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" => a / b,
                "%" => a % b,
                _ => return Err(format!("cannot apply '{op}' to numbers")),
            }))
        }
        (Value::Bool(a), Value::Bool(b)) if comparison => compare(Some(a.cmp(&b))),
        (Value::Char(a), Value::Char(b)) if comparison => compare(Some(a.cmp(&b))),
        (Value::Text(a), Value::Text(b)) if comparison => compare(Some(a.cmp(&b))),
        (left, right) => Err(format!(
            "cannot apply '{op}' to {} and {}",
            what(&left),
            what(&right)
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::rc::Rc;

    use super::super::values::tests::{FakeMemory, string_type};
    use super::super::values::{Field, Prim, Ty, display};
    use super::*;

    struct FakeScope {
        memory: FakeMemory,
        locals: HashMap<&'static str, Value>,
    }

    impl Memory for FakeScope {
        fn read(&self, address: u64, length: usize) -> Option<Vec<u8>> {
            self.memory.read(address, length)
        }
        fn kind(&self, ty: Ty) -> Rc<Kind> {
            self.memory.kind(ty)
        }
        fn type_named(&self, near: Ty, name: &str) -> Option<Ty> {
            self.memory.type_named(near, name)
        }
        fn symbol(&self, _address: u64) -> Option<String> {
            None
        }
    }

    impl Scope for FakeScope {
        fn local(&self, name: &str) -> Option<Result<Value, String>> {
            self.locals.get(name).cloned().map(Ok)
        }
        fn global(&self, _name: &str) -> Option<Value> {
            None
        }
    }

    fn scope() -> FakeScope {
        let mut memory = FakeMemory::default();
        let string = string_type(&mut memory);
        let reference = memory.ty(
            60,
            Kind::Pointer {
                to: string,
                function: false,
            },
        );
        let int = Ty::Prim(Prim::Int(4));
        let point = memory.ty(
            61,
            Kind::Struct {
                name: "game::Point".into(),
                size: 8,
                fields: vec![
                    Field {
                        name: "x".into(),
                        offset: Some(0),
                        ty: int,
                        constant: None,
                    },
                    Field {
                        name: "y".into(),
                        offset: Some(4),
                        ty: int,
                        constant: None,
                    },
                ],
            },
        );
        memory.write(0x10, &3u64.to_le_bytes());
        memory.write(0x18, &0x100u64.to_le_bytes());
        memory.write(0x100, &3u64.to_le_bytes());
        memory.write(0x108, &0x200u64.to_le_bytes());
        memory.write(0x110, &3u64.to_le_bytes());
        memory.write(0x200, b"orb");
        memory.write(0x20, &(-4i32).to_le_bytes());
        memory.write(0x24, &7i32.to_le_bytes());
        let locals = HashMap::from([
            (
                "count",
                Value::Place {
                    address: 0x10,
                    ty: Ty::Prim(Prim::Uint(8)),
                },
            ),
            (
                "name",
                Value::Place {
                    address: 0x18,
                    ty: reference,
                },
            ),
            (
                "point",
                Value::Place {
                    address: 0x20,
                    ty: point,
                },
            ),
        ]);
        FakeScope { memory, locals }
    }

    fn shown(text: &str) -> String {
        let scope = scope();
        let value = evaluate(&scope, text).unwrap_or_else(|error| panic!("{text}: {error}"));
        display(&scope, &value)
    }

    #[test]
    fn arithmetic_follows_rust_precedence() {
        assert_eq!(shown("count * 0 + 7"), "7");
        assert_eq!(shown("1 + 2 * 3 - 8 / 2"), "3");
        assert_eq!(shown("(1 + 2) * 3 % 4"), "1");
        assert_eq!(shown("-count + 0x10"), "13");
        assert_eq!(shown("1 << 4 | 1"), "17");
        assert_eq!(shown("count / 2.0"), "1.5");
    }

    #[test]
    fn fields_and_references_are_followed() {
        assert_eq!(shown("point.x"), "-4");
        assert_eq!(shown("point.x + point.y"), "3");
        assert_eq!(shown("*name"), "\"orb\"");
        assert_eq!(shown("point"), "Point { x: -4, y: 7 }");
    }

    #[test]
    fn conditions_compare_numbers_and_text() {
        let scope = scope();
        assert!(holds(&scope, "count == 3").unwrap());
        assert!(!holds(&scope, "count > 3 && point.x < 0").unwrap());
        assert!(holds(&scope, "count >= 3 || false").unwrap());
        assert!(holds(&scope, "*name == \"orb\"").unwrap());
        assert!(holds(&scope, "name != \"other\"").unwrap());
        assert!(holds(&scope, "!(point.y == 0)").unwrap());
    }

    #[test]
    fn mistakes_are_explained() {
        let scope = scope();
        assert_eq!(
            evaluate(&scope, "missing").unwrap_err(),
            "no local or static named missing"
        );
        assert_eq!(evaluate(&scope, "point.z").unwrap_err(), "no field z");
        assert_eq!(
            evaluate(&scope, "count / 0").unwrap_err(),
            "division by zero"
        );
        assert!(evaluate(&scope, "count +").is_err());
        assert!(holds(&scope, "count").unwrap());
    }

    #[test]
    fn eval_parses_rust_literals() {
        assert_eq!(shown("1_000u32 + 0b11"), "1003");
        assert_eq!(shown("2.5f32 * 2"), "5.0");
        assert_eq!(shown("'x' == 'x'"), "true");
        assert_eq!(shown("\"a\\\"b\""), "\"a\\\"b\"");
    }
}
