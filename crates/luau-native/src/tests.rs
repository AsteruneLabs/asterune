use std::collections::BTreeMap;

use crate::{Value, astra_export, decode, encode};

#[astra_export]
fn add(a: f64, b: i32) -> f64 {
    a + f64::from(b)
}

#[astra_export(name = "shout")]
fn upper(text: &str, times: Option<u32>) -> String {
    text.to_uppercase().repeat(times.unwrap_or(1) as usize)
}

#[astra_export]
fn checksum(data: &[u8]) -> u32 {
    data.iter().map(|byte| u32::from(*byte)).sum()
}

#[astra_export]
fn totals(groups: BTreeMap<String, Vec<f64>>) -> BTreeMap<String, f64> {
    groups
        .into_iter()
        .map(|(key, values)| (key, values.iter().sum()))
        .collect()
}

#[astra_export]
fn parse(text: String) -> Result<i64, std::num::ParseIntError> {
    text.parse()
}

#[astra_export(name = "addAsync")]
fn add_async(a: f64) -> f64 {
    a
}

#[astra_export]
fn nudge(game: &mut crate::Game, target: crate::Instance, by: f64) -> Result<f64, String> {
    let x: f64 = game.get(target, "X")?;
    game.set(target, "X", x + by)?;
    Ok(x + by)
}

#[astra_export]
fn explode() {
    panic!("boom");
}

#[cfg(feature = "host")]
fn module() -> crate::host::NativeModule {
    crate::host::NativeModule::linked("test")
}

fn text(value: &str) -> Value {
    Value::String(value.as_bytes().to_vec())
}

#[test]
fn encoding_round_trips_nested_values() {
    let mut map = BTreeMap::new();
    map.insert(
        "k".to_owned(),
        Value::Array(vec![Value::Nil, Value::Bool(true), Value::Number(-2.5)]),
    );
    map.insert("b".to_owned(), Value::Buffer(vec![0, 255]));
    let value = Value::Array(vec![text("héllo"), Value::Map(map), Value::Bool(false)]);
    assert_eq!(decode(&encode(&value)).unwrap(), value);
}

#[test]
fn encoding_round_trips_engine_values() {
    let value = Value::Array(vec![
        Value::Vector(crate::Vector3::new(1.5, -2.0, 1e-7)),
        Value::Transform(crate::Transform {
            position: crate::Vector3::new(1.0, 2.0, 3.0),
            rotation: [0.0, 0.70710677, 0.0, 0.70710677],
        }),
        Value::Color(crate::Color::new(1.0, 0.5, 0.0)),
        Value::Instance(crate::Instance(u64::MAX - 1)),
        Value::Handle(crate::Handle(42)),
    ]);
    assert_eq!(decode(&encode(&value)).unwrap(), value);
    for item in [
        Value::Vector(crate::Vector3::ZERO),
        Value::Instance(crate::Instance(1)),
    ] {
        let bytes = encode(&item);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    }
}

#[test]
fn decode_rejects_truncated_and_trailing_bytes() {
    let bytes = encode(&text("hello"));
    assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(decode(&longer).is_err());
    assert!(decode(&[6, 255, 255, 255, 255]).is_err());
}

#[test]
fn decode_rejects_deep_nesting() {
    let mut bytes = Vec::new();
    for _ in 0..100 {
        bytes.extend_from_slice(&[6, 1, 0, 0, 0]);
    }
    bytes.push(0);
    assert!(decode(&bytes).unwrap_err().contains("deeper"));
}

#[cfg(feature = "host")]
mod host {
    use super::*;

    #[test]
    fn exports_list_with_astra_signatures() {
        let listed: Vec<(String, String)> = module()
            .functions()
            .iter()
            .map(|function| (function.name.clone(), function.signature.clone()))
            .collect();
        let expected = [
            ("add", "(a: number, b: number) -> number"),
            ("addAsync", "(a: number) -> number"),
            ("checksum", "(data: buffer) -> number"),
            ("explode", "() -> ()"),
            ("nudge", "(target: Instance, by: number) -> number"),
            ("parse", "(text: string) -> number"),
            ("shout", "(text: string, times: number?) -> string"),
            (
                "totals",
                "(groups: { [string]: { number } }) -> { [string]: number }",
            ),
        ];
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|(name, signature)| ((*name).to_owned(), (*signature).to_owned()))
            .collect();
        assert_eq!(listed, expected);
    }

    #[test]
    fn async_twins_skip_exported_names() {
        let module = module();
        let twins: Vec<String> = module.async_functions().map(|(_, name)| name).collect();
        assert_eq!(
            twins,
            [
                "checksumAsync",
                "explodeAsync",
                "parseAsync",
                "shoutAsync",
                "totalsAsync"
            ]
        );
        let astra = module.astra_type();
        assert!(astra.contains("addAsync: (a: number) -> number"), "{astra}");
        assert!(
            astra.contains("shoutAsync: (text: string, times: number?) -> string"),
            "{astra}"
        );
        assert!(!astra.contains("addAsyncAsync"), "{astra}");
    }

    #[test]
    fn game_requests_reach_host() {
        let module = module();
        assert!(
            module
                .functions()
                .iter()
                .any(|function| function.name == "nudge" && function.game)
        );
        let mut asked = Vec::new();
        let mut requests = |request: Value| {
            asked.push(request.clone());
            match request {
                Value::Array(parts) if parts[0] == text("get") => Ok(Value::Number(2.0)),
                _ => Ok(Value::Nil),
            }
        };
        let target = Value::Instance(crate::Instance(7));
        let result = module.call(
            "nudge",
            vec![target.clone(), Value::Number(3.0)],
            Some(&mut requests),
        );
        assert_eq!(result, Ok(Value::Number(5.0)));
        assert_eq!(
            asked,
            [
                Value::Array(vec![
                    text("get"),
                    target.clone(),
                    text("X"),
                    Value::Bool(false)
                ]),
                Value::Array(vec![
                    text("set"),
                    target.clone(),
                    text("X"),
                    Value::Number(5.0)
                ]),
            ]
        );
        let mut refusing = |_: Value| Err("X is read-only".to_owned());
        let refused = module.call(
            "nudge",
            vec![target.clone(), Value::Number(1.0)],
            Some(&mut refusing),
        );
        assert_eq!(refused, Err("X is read-only".to_owned()));
        let off_thread = module
            .call("nudge", vec![target, Value::Number(1.0)], None)
            .unwrap_err();
        assert!(off_thread.contains("only a plain call"), "{off_thread}");
    }

    #[test]
    fn calls_convert_arguments_and_results() {
        let module = module();
        assert_eq!(
            module.call("add", vec![Value::Number(1.5), Value::Number(2.0)], None),
            Ok(Value::Number(3.5))
        );
        assert_eq!(
            module.call("shout", vec![text("ab"), Value::Number(2.0)], None),
            Ok(text("ABAB"))
        );
        assert_eq!(module.call("shout", vec![text("ab")], None), Ok(text("AB")));
        assert_eq!(
            module.call("checksum", vec![Value::Buffer(vec![1, 2, 250])], None),
            Ok(Value::Number(253.0))
        );
        let mut groups = BTreeMap::new();
        groups.insert(
            "a".to_owned(),
            Value::Array(vec![Value::Number(1.0), Value::Number(2.0)]),
        );
        let mut sums = BTreeMap::new();
        sums.insert("a".to_owned(), Value::Number(3.0));
        assert_eq!(
            module.call("totals", vec![Value::Map(groups)], None),
            Ok(Value::Map(sums))
        );
    }

    #[test]
    fn invalid_calls_return_errors() {
        let module = module();
        let error = module
            .call("add", vec![text("1"), Value::Number(2.0)], None)
            .unwrap_err();
        assert_eq!(error, "add: argument 1 (a) expects number, got string");
        let error = module
            .call("add", vec![Value::Number(1.0), Value::Number(2.5)], None)
            .unwrap_err();
        assert!(
            error.starts_with("add: argument 2 (b) expects a whole number"),
            "{error}"
        );
        let error = module
            .call("add", vec![Value::Number(1.0); 3], None)
            .unwrap_err();
        assert_eq!(error, "add takes 2 arguments, got 3");
        assert_eq!(
            module.call("parse", vec![text("12")], None),
            Ok(Value::Number(12.0))
        );
        assert_eq!(
            module.call("parse", vec![text("x")], None).unwrap_err(),
            "invalid digit found in string"
        );
        assert_eq!(
            module.call("explode", vec![], None).unwrap_err(),
            "explode panicked: boom"
        );
        assert_eq!(
            module.call("missing", vec![], None).unwrap_err(),
            "the module has no function 'missing'"
        );
    }

    #[test]
    fn buffer_accepts_string() {
        assert_eq!(
            module().call("checksum", vec![text("AB")], None),
            Ok(Value::Number(131.0))
        );
    }
}
