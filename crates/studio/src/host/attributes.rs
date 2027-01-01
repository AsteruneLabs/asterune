use asterune_game_core::Payload;
use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::reflection::Variant;
use serde_json::{Value, json};

use crate::StudioDocument;

pub(super) fn rows(document: &StudioDocument, id: InstanceId) -> Value {
    let mut rows = Vec::new();
    for (name, value) in document.arena().attributes(id) {
        if name == crate::document::LAID {
            continue;
        }
        if let Variant::Instance(target) = value {
            let target = target.filter(|target| document.arena().get(*target).is_some());
            let mut row = super::references::instance_extras(document, id, "", None, target);
            row["name"] = json!(name);
            row["kind"] = json!("ref");
            row["value"] = json!(
                target
                    .and_then(|target| document.arena().get(target))
                    .map(|node| node.name.as_str())
                    .unwrap_or("")
            );
            row["readOnly"] = json!(false);
            if let Some(extras) = row.as_object_mut() {
                extras.remove("create");
            }
            rows.push(row);
            continue;
        }
        let (kind, wire, writable) = to_wire(&value);
        rows.push(json!({
            "name": name,
            "kind": kind,
            "value": wire,
            "readOnly": !writable,
        }));
    }
    Value::Array(rows)
}

fn to_wire(value: &Variant) -> (&'static str, Value, bool) {
    const MAX_SAFE_INTEGER: i64 = (1_i64 << 53) - 1;
    match value {
        Variant::String(text) => ("text", json!(text), true),
        Variant::Bool(flag) => ("bool", json!(flag), true),
        Variant::Int(number) if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(number) => {
            ("number", json!(number), true)
        }
        Variant::Float(number) if number.is_finite() => ("number", json!(number), true),
        Variant::Vector2(axes) if axes.iter().all(|axis| axis.is_finite()) => {
            ("vector2", json!(axes), true)
        }
        Variant::Vector3(axes) if axes.iter().all(|axis| axis.is_finite()) => {
            ("vector3", json!(axes), true)
        }
        Variant::Color([r, g, b]) if [r, g, b].iter().all(|channel| channel.is_finite()) => (
            "color",
            json!([channel(*r), channel(*g), channel(*b)]),
            true,
        ),
        other => ("text", json!(format!("{other:?}")), false),
    }
}

fn channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub(super) fn from_wire(value: &Value) -> Option<Variant> {
    match value {
        Value::Bool(flag) => Some(Variant::Bool(*flag)),
        Value::String(text) => Some(Variant::String(text.clone())),
        Value::Number(number) => number
            .as_f64()
            .filter(|number| number.is_finite())
            .map(Variant::Float),
        Value::Array(items) if items.len() == 2 => Some(Variant::Vector2([
            finite_f32(&items[0])?,
            finite_f32(&items[1])?,
        ])),
        Value::Array(items) if items.len() == 3 => Some(Variant::Vector3([
            finite_f32(&items[0])?,
            finite_f32(&items[1])?,
            finite_f32(&items[2])?,
        ])),
        Value::Object(object) => Some(Variant::Instance(object.uint("id"))),
        _ => None,
    }
}

pub(super) fn target_exists(arena: &InstanceArena, value: &Variant) -> bool {
    match value {
        Variant::Instance(Some(target)) => arena.get(*target).is_some(),
        _ => true,
    }
}

fn finite_f32(value: &Value) -> Option<f32> {
    let value = value.as_f64()?;
    if value.is_finite() && value >= f32::MIN as f64 && value <= f32::MAX as f64 {
        Some(value as f32)
    } else {
        None
    }
}

pub(super) fn colour_from_wire(value: &Value) -> Option<Variant> {
    let items = value.as_array()?;
    if items.len() != 3 {
        return None;
    }
    let axes = [items[0].as_f64()?, items[1].as_f64()?, items[2].as_f64()?];
    if axes.iter().any(|axis| !axis.is_finite()) {
        return None;
    }
    Some(Variant::Color([
        (axes[0] / 255.0).clamp(0.0, 1.0) as f32,
        (axes[1] / 255.0).clamp(0.0, 1.0) as f32,
        (axes[2] / 255.0).clamp(0.0, 1.0) as f32,
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_types_round_trip_wire() {
        let cases = [
            (Variant::String("door".into()), false),
            (Variant::Bool(true), false),
            (Variant::Int(42), false),
            (Variant::Float(3.5), false),
            (Variant::Vector2([1.0, -2.0]), false),
            (Variant::Vector3([1.0, -2.0, 3.25]), false),
            (Variant::Color([1.0, 0.5, 0.0]), true),
        ];

        for (original, colour) in cases {
            let (_, wire, writable) = to_wire(&original);
            assert!(writable, "{original:?} should be editable");
            let round_trip = if colour {
                colour_from_wire(&wire)
            } else {
                from_wire(&wire)
            }
            .expect("the panel wire should be accepted");
            match (original, round_trip) {
                (Variant::Int(left), Variant::Float(right)) => assert_eq!(left as f64, right),
                (Variant::Color(left), Variant::Color(right)) => {
                    for (left, right) in left.into_iter().zip(right) {
                        assert!((left - right).abs() <= 1.0 / 255.0);
                    }
                }
                (left, right) => assert_eq!(left, right),
            }
        }
    }

    #[test]
    fn unsupported_attributes_read_only() {
        for value in [
            Variant::ContentId("astassetid://1".into()),
            Variant::NumberRange([1.0, 2.0]),
            Variant::Int(1_i64 << 60),
            Variant::Float(f64::NAN),
            Variant::Vector3([f32::INFINITY, 0.0, 0.0]),
        ] {
            let (kind, _, writable) = to_wire(&value);
            assert_eq!(kind, "text");
            assert!(!writable, "{value:?} must not get a lossy editor");
        }
    }

    #[test]
    fn malformed_values_rejected_colours_clamped() {
        assert_eq!(from_wire(&json!([1, "two", 3])), None);
        assert_eq!(from_wire(&json!([1e100, 0, 0])), None);
        assert_eq!(colour_from_wire(&json!([0, "two", 255])), None);
        assert_eq!(
            colour_from_wire(&json!([-10, 127.5, 300])),
            Some(Variant::Color([0.0, 0.5, 1.0]))
        );
    }
}
