use std::collections::BTreeMap;

use serde_json::Value;
use serde_json::value::RawValue;

use crate::instance::InstanceId;

fn may_hold_refs(json: &str) -> bool {
    json.contains("\"Ref\"")
}

fn walk(value: &mut Value, visit: &mut dyn FnMut(&mut Value)) {
    match value {
        Value::Object(map) => {
            if map.get("t").and_then(Value::as_str) == Some("Ref")
                && let Some(target) = map.get_mut("v")
            {
                visit(target);
                return;
            }
            for child in map.values_mut() {
                walk(child, visit);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(item, visit);
            }
        }
        _ => {}
    }
}

pub(crate) fn remap_json(
    raw: &RawValue,
    map: &mut dyn FnMut(InstanceId) -> Option<InstanceId>,
) -> Option<Box<RawValue>> {
    if !may_hold_refs(raw.get()) {
        return None;
    }
    let mut value: Value = serde_json::from_str(raw.get()).ok()?;
    let mut changed = false;
    walk(&mut value, &mut |target| {
        let Some(id) = target.as_u64() else {
            return;
        };
        let next = map(id);
        if next != Some(id) {
            *target = next.map_or(Value::Null, Value::from);
            changed = true;
        }
    });
    if !changed {
        return None;
    }
    serde_json::value::to_raw_value(&value).ok()
}

pub(crate) fn json_targets(raw: &RawValue) -> Vec<InstanceId> {
    if !may_hold_refs(raw.get()) {
        return Vec::new();
    }
    let Ok(mut value) = serde_json::from_str::<Value>(raw.get()) else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    walk(&mut value, &mut |target| {
        if let Some(id) = target.as_u64() {
            targets.push(id);
        }
    });
    targets
}

pub(crate) fn remap_wire(
    rows: &mut BTreeMap<String, Box<RawValue>>,
    map: &mut dyn FnMut(InstanceId) -> Option<InstanceId>,
) {
    for raw in rows.values_mut() {
        if let Some(next) = remap_json(raw, map) {
            *raw = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(json: &str) -> Box<RawValue> {
        RawValue::from_string(json.to_owned()).unwrap()
    }

    #[test]
    fn row_without_references_is_unchanged() {
        let row = raw(r#"{"Current":{"t":"Float","v":100.0}}"#);
        assert!(remap_json(&row, &mut |id| Some(id + 1)).is_none());
    }

    #[test]
    fn references_are_rewritten_and_cleared() {
        let row = raw(
            r#"{"Holder":{"t":"Ref","v":7},"Other":{"t":"Ref","v":9},"Nil":{"t":"Ref","v":null}}"#,
        );
        let next = remap_json(&row, &mut |id| (id == 7).then_some(70)).unwrap();
        assert_eq!(
            next.get(),
            r#"{"Holder":{"t":"Ref","v":70},"Nil":{"t":"Ref","v":null},"Other":{"t":"Ref","v":null}}"#
        );
        assert_eq!(json_targets(&row), vec![7, 9]);
        assert!(remap_json(&row, &mut Some).is_none());
    }
}
