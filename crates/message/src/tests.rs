use crate::message::{self, Arg, Grammar};
use crate::plural::{Category, Operands, Rules};
use serde_json::Value;

#[test]
fn shared_vectors_match_independent_formatter() {
    let vectors: Vec<Value> = serde_json::from_str(include_str!("../tests/vectors.json")).unwrap();
    let registry: Value = serde_json::from_str(include_str!(
        "../../../engine/assets/studio/locales/_meta/languages.json"
    ))
    .unwrap();
    for vector in vectors {
        let language = registry["languages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|language| language["code"] == vector["locale"])
            .unwrap();
        let rules = |key: &str| {
            let empty = serde_json::Map::new();
            Rules::parse(
                language[key]
                    .as_object()
                    .unwrap_or(&empty)
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str().unwrap())),
            )
            .unwrap()
        };
        let cardinal = rules("plural");
        let ordinal = rules("ordinal");
        let symbols = language
            .get("number")
            .map(|value| serde_json::from_value(value.clone()).unwrap())
            .unwrap_or_default();
        let args: Vec<(&str, Arg)> = vector["args"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| {
                let arg = match value {
                    Value::Number(number) => Arg::Number(number.as_f64().unwrap()),
                    Value::String(text) => Arg::Text(text.clone()),
                    other => Arg::Text(other.to_string()),
                };
                (key.as_str(), arg)
            })
            .collect();
        let message = message::parse(vector["message"].as_str().unwrap()).unwrap();
        assert_eq!(
            message.format(
                args.as_slice(),
                &Grammar {
                    cardinal: &cardinal,
                    ordinal: &ordinal,
                    symbols: &symbols
                }
            ),
            vector["expected"].as_str().unwrap(),
            "{vector}"
        );
    }
}

#[test]
fn operands_follow_digits_as_written() {
    let ops = Operands::from_text("1.50").unwrap();
    assert_eq!((ops.i, ops.v, ops.w, ops.f, ops.t), (1, 2, 1, 50, 5));
    let ops = Operands::from_number(2.0);
    assert_eq!((ops.i, ops.v), (2, 0));
    let ops = Operands::from_number(-0.25);
    assert_eq!((ops.n, ops.i, ops.v, ops.f), (0.25, 0, 2, 25));
    assert!(Operands::from_text("abc").is_none());
    assert!(Operands::from_text("").is_none());
    let ops = Operands::from_text("123456789012345678901").unwrap();
    assert_eq!(ops.i % 100, 1);
}

#[test]
fn malformed_rule_is_rejected() {
    assert!(Rules::parse([("one", "n = ")]).is_err());
    assert!(Rules::parse([("one", "q = 1")]).is_err());
    assert!(Rules::parse([("lots", "n = 1")]).is_err());
    assert!(Rules::parse([("other", "n = 1")]).is_err());
    let rules = Rules::parse([("one", "n = 1 @integer 1 @decimal 1.0")]).unwrap();
    assert_eq!(rules.select(&Operands::from_number(1.0)), Category::One);
}

#[test]
fn malformed_messages_are_explained() {
    for (source, wanted) in [
        ("{", "name"),
        ("{n, plural, one {x}}", "'other'"),
        ("{n, plural, lots {x} other {y}}", "plural category"),
        ("{n, select, a {x}}", "'other'"),
        ("{n, colour}", "argument type"),
        ("a } b", "unmatched"),
        ("{n, number, ::sparkly}", "skeleton"),
        ("{n, plural, one {x} one {y} other {z}}", "twice"),
    ] {
        let error = message::parse(source).expect_err(source);
        assert!(error.contains(wanted), "{source:?}: {error}");
    }
}

#[test]
fn number_rounding_and_grouping_match_cldr() {
    use crate::number::{Style, Symbols, format};
    let en = Symbols::default();
    assert_eq!(format(f64::NAN, Style::DEFAULT, &en), "NaN");
    assert_eq!(format(f64::NEG_INFINITY, Style::DEFAULT, &en), "-∞");
    assert_eq!(format(999.9996, Style::DEFAULT, &en), "1,000");
    assert_eq!(format(-1234.5, Style::PLAIN, &en), "-1234.5");
    assert_eq!(format(0.1 + 0.2, Style::PLAIN, &en), "0.3");
    let indian = Symbols {
        grouping: vec![3, 2],
        ..Symbols::default()
    };
    assert_eq!(format(123.0, Style::DEFAULT, &indian), "123");
    assert_eq!(format(1234.0, Style::DEFAULT, &indian), "1,234");
    assert_eq!(format(123456789.0, Style::DEFAULT, &indian), "12,34,56,789");
}
