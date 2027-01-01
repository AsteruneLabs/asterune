use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Zero,
        Category::One,
        Category::Two,
        Category::Few,
        Category::Many,
        Category::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::Zero => "zero",
            Category::One => "one",
            Category::Two => "two",
            Category::Few => "few",
            Category::Many => "many",
            Category::Other => "other",
        }
    }

    pub fn parse(name: &str) -> Option<Category> {
        Category::ALL
            .into_iter()
            .find(|category| category.name() == name)
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operands {
    pub n: f64,
    pub i: u64,
    pub v: u32,
    pub w: u32,
    pub f: u64,
    pub t: u64,
    pub e: u32,
}

impl Operands {
    pub fn from_text(text: &str) -> Option<Operands> {
        let text = text.trim().trim_start_matches(['-', '+']);
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        if !whole.bytes().all(|byte| byte.is_ascii_digit())
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let trimmed = fraction.trim_end_matches('0');
        let tail = |digits: &str| -> u64 {
            let digits = &digits[digits.len().saturating_sub(18)..];
            if digits.is_empty() {
                0
            } else {
                digits.parse().unwrap_or(0)
            }
        };
        Some(Operands {
            n: text.parse::<f64>().ok()?.abs(),
            i: tail(if whole.is_empty() { "0" } else { whole }),
            v: fraction.len() as u32,
            w: trimmed.len() as u32,
            f: tail(fraction),
            t: tail(trimmed),
            e: 0,
        })
    }

    pub fn from_number(value: f64) -> Operands {
        if !value.is_finite() {
            return Operands {
                n: value.abs(),
                i: 0,
                v: 0,
                w: 0,
                f: 0,
                t: 0,
                e: 0,
            };
        }
        Operands::from_text(&plain_decimal(value)).unwrap_or(Operands {
            n: value.abs(),
            i: value.abs().trunc() as u64,
            v: 0,
            w: 0,
            f: 0,
            t: 0,
            e: 0,
        })
    }

    fn get(&self, operand: Operand) -> f64 {
        match operand {
            Operand::N => self.n,
            Operand::I => self.i as f64,
            Operand::V => f64::from(self.v),
            Operand::W => f64::from(self.w),
            Operand::F => self.f as f64,
            Operand::T => self.t as f64,
            Operand::E => f64::from(self.e),
        }
    }
}

pub fn plain_decimal(value: f64) -> String {
    let text = format!("{value}");
    text.strip_prefix('-').map(str::to_owned).unwrap_or(text)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Operand {
    N,
    I,
    V,
    W,
    F,
    T,
    E,
}

#[derive(Clone, Debug, PartialEq)]
struct Relation {
    operand: Operand,
    modulo: Option<u64>,
    negated: bool,
    ranges: Vec<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Condition(Vec<Vec<Relation>>);

impl Condition {
    pub fn parse(source: &str) -> Result<Condition, String> {
        let source = source.split('@').next().unwrap_or("").trim();
        if source.is_empty() {
            return Ok(Condition(Vec::new()));
        }
        let mut alternatives = Vec::new();
        for alternative in split_words(source, "or") {
            let mut relations = Vec::new();
            for relation in split_words(&alternative, "and") {
                relations.push(
                    parse_relation(&relation)
                        .map_err(|problem| format!("{problem} in the plural rule {source:?}"))?,
                );
            }
            alternatives.push(relations);
        }
        Ok(Condition(alternatives))
    }

    pub fn matches(&self, operands: &Operands) -> bool {
        self.0.iter().any(|relations| {
            relations
                .iter()
                .all(|relation| relation_holds(relation, operands))
        })
    }
}

fn split_words(source: &str, word: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    for token in source.split_whitespace() {
        if token == word {
            parts.push(String::new());
        } else {
            let last = parts.last_mut().expect("one part");
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(token);
        }
    }
    parts
}

fn parse_relation(text: &str) -> Result<Relation, String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let (left, right, negated) = if let Some((left, right)) = compact.split_once("!=") {
        (left, right, true)
    } else if let Some((left, right)) = compact.split_once('=') {
        (left, right, false)
    } else {
        return Err(format!("no = or != in {text:?}"));
    };
    let (operand, modulo) = match left.split_once('%') {
        Some((operand, modulo)) => (
            operand,
            Some(
                modulo
                    .parse::<u64>()
                    .map_err(|_| format!("bad modulus {modulo:?}"))?,
            ),
        ),
        None => (left, None),
    };
    let operand = match operand {
        "n" => Operand::N,
        "i" => Operand::I,
        "v" => Operand::V,
        "w" => Operand::W,
        "f" => Operand::F,
        "t" => Operand::T,
        "e" | "c" => Operand::E,
        other => return Err(format!("unknown operand {other:?}")),
    };
    let mut ranges = Vec::new();
    for item in right.split(',') {
        let number = |text: &str| {
            text.parse::<u64>()
                .map_err(|_| format!("bad number {text:?}"))
        };
        match item.split_once("..") {
            Some((low, high)) => ranges.push((number(low)?, number(high)?)),
            None => {
                let value = number(item)?;
                ranges.push((value, value));
            }
        }
    }
    if ranges.is_empty() {
        return Err(format!("no values in {text:?}"));
    }
    Ok(Relation {
        operand,
        modulo,
        negated,
        ranges,
    })
}

fn relation_holds(relation: &Relation, operands: &Operands) -> bool {
    let mut value = operands.get(relation.operand);
    if let Some(modulo) = relation.modulo {
        value %= modulo as f64;
    }
    let integral = value.fract() == 0.0;
    let inside = integral
        && relation
            .ranges
            .iter()
            .any(|(low, high)| value >= *low as f64 && value <= *high as f64);
    inside != relation.negated
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules(Vec<(Category, Condition)>);

impl Rules {
    pub fn parse<'a>(rules: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Rules, String> {
        let mut parsed = Vec::new();
        for (name, source) in rules {
            let category = Category::parse(name)
                .ok_or_else(|| format!("{name:?} is not a plural category"))?;
            if category == Category::Other {
                return Err("'other' is whatever no rule matched; it takes no rule".to_owned());
            }
            parsed.push((category, Condition::parse(source)?));
        }
        parsed.sort_by_key(|(category, _)| *category);
        Ok(Rules(parsed))
    }

    pub fn select(&self, operands: &Operands) -> Category {
        self.0
            .iter()
            .find(|(_, condition)| condition.matches(operands))
            .map_or(Category::Other, |(category, _)| *category)
    }

    pub fn categories(&self) -> Vec<Category> {
        let mut categories: Vec<Category> = self.0.iter().map(|(category, _)| *category).collect();
        categories.push(Category::Other);
        categories
    }
}
