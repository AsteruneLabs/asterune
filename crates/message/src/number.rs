use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Symbols {
    pub decimal: String,
    pub group: String,
    pub minus: String,
    pub percent: String,
    pub grouping: Vec<usize>,
    pub minimum_grouping: usize,
    /// The ten digits, zero first, when the language does not use 0-9.
    pub digits: Option<String>,
}

impl Default for Symbols {
    fn default() -> Self {
        Symbols {
            decimal: ".".into(),
            group: ",".into(),
            minus: "-".into(),
            percent: "#%".into(),
            grouping: vec![3],
            minimum_grouping: 1,
            digits: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub min_fraction: usize,
    pub max_fraction: usize,
    pub grouping: bool,
    pub percent: bool,
}

impl Style {
    pub const DEFAULT: Style = Style {
        min_fraction: 0,
        max_fraction: 3,
        grouping: true,
        percent: false,
    };
    pub const PLAIN: Style = Style {
        min_fraction: 0,
        max_fraction: 6,
        grouping: false,
        percent: false,
    };

    pub fn parse(style: &str) -> Result<Style, String> {
        let style = style.trim();
        let mut parsed = Style::DEFAULT;
        if style.is_empty() {
            return Ok(parsed);
        }
        let tokens: Vec<&str> = match style.strip_prefix("::") {
            Some(skeleton) => skeleton.split_whitespace().collect(),
            None => match style {
                "integer" => vec!["precision-integer"],
                "percent" => vec!["percent"],
                other => return Err(format!("unknown number style {other:?}")),
            },
        };
        for token in tokens {
            match token {
                "percent" => {
                    parsed.percent = true;
                    if parsed.max_fraction == 3 {
                        parsed.max_fraction = 0;
                    }
                }
                "precision-integer" => {
                    parsed.min_fraction = 0;
                    parsed.max_fraction = 0;
                }
                "group-off" => parsed.grouping = false,
                "group-auto" | "group-min2" => parsed.grouping = true,
                fraction if fraction.starts_with('.') => {
                    let digits = &fraction[1..];
                    let zeros = digits.chars().take_while(|c| *c == '0').count();
                    let rest = &digits[zeros..];
                    if rest == "+" {
                        parsed.min_fraction = zeros;
                        parsed.max_fraction = 15;
                    } else if rest.chars().all(|c| c == '#') {
                        parsed.min_fraction = zeros;
                        parsed.max_fraction = zeros + rest.len();
                    } else {
                        return Err(format!("unknown precision {fraction:?}"));
                    }
                }
                other => return Err(format!("unknown number skeleton token {other:?}")),
            }
        }
        Ok(parsed)
    }
}

pub fn ascii_digits(value: f64, style: Style) -> String {
    let value = if style.percent { value * 100.0 } else { value };
    let mut text = format!("{:.*}", style.max_fraction, value.abs());
    if let Some(point) = text.find('.') {
        let keep = point + 1 + style.min_fraction;
        while text.len() > keep && text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

pub fn format(value: f64, style: Style, symbols: &Symbols) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        let sign = if value < 0.0 {
            symbols.minus.as_str()
        } else {
            ""
        };
        return format!("{sign}∞");
    }
    let digits = ascii_digits(value, style);
    let negative = value < 0.0 && digits.bytes().any(|byte| matches!(byte, b'1'..=b'9'));
    let written = localize(&digits, style.grouping, symbols);
    let signed = if negative {
        format!("{}{written}", symbols.minus)
    } else {
        written
    };
    if style.percent {
        symbols.percent.replacen('#', &signed, 1)
    } else {
        signed
    }
}

pub fn localize(ascii: &str, grouping: bool, symbols: &Symbols) -> String {
    let (whole, fraction) = ascii.split_once('.').unwrap_or((ascii, ""));
    let mut out = String::new();
    if grouping {
        out.push_str(&group(whole, symbols));
    } else {
        out.push_str(whole);
    }
    if !fraction.is_empty() {
        out.push_str(&symbols.decimal);
        out.push_str(fraction);
    }
    match &symbols.digits {
        Some(digits) => {
            let digits: Vec<char> = digits.chars().collect();
            out.chars()
                .map(|c| match c.to_digit(10) {
                    Some(digit) if digits.len() == 10 && c.is_ascii_digit() => {
                        digits[digit as usize]
                    }
                    _ => c,
                })
                .collect()
        }
        None => out,
    }
}

fn group(whole: &str, symbols: &Symbols) -> String {
    let primary = symbols.grouping.first().copied().unwrap_or(3).max(1);
    let secondary = symbols.grouping.get(1).copied().unwrap_or(primary).max(1);
    if whole.len() < primary + symbols.minimum_grouping.max(1) {
        return whole.to_owned();
    }
    let mut groups: Vec<&str> = Vec::new();
    let mut end = whole.len();
    let mut size = primary;
    while end > size {
        groups.push(&whole[end - size..end]);
        end -= size;
        size = secondary;
    }
    groups.push(&whole[..end]);
    groups.reverse();
    groups.join(&symbols.group)
}
