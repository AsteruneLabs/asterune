use std::sync::Arc;

use serde_json::{Map, Value as Json};

use crate::value::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct JsonDoc(Arc<Json>);

impl Default for JsonDoc {
    fn default() -> Self {
        Self(Arc::new(Json::Object(Map::new())))
    }
}

impl JsonDoc {
    pub fn new(root: Json) -> Self {
        Self(Arc::new(root))
    }

    pub fn root(&self) -> &Json {
        &self.0
    }

    pub fn get(&self, path: &[String]) -> Option<Value> {
        let mut at = self.root();
        for key in path {
            at = at.as_object()?.get(key)?;
        }
        Some(Value::json(at))
    }

    pub fn set(&mut self, path: &[String], value: Option<&Value>) {
        let root = Arc::make_mut(&mut self.0);
        let Some((last, parents)) = path.split_last() else {
            *root = value.map_or(Json::Object(Map::new()), Value::to_json);
            return;
        };
        let mut at = root;
        for key in parents {
            if !at.is_object() {
                if value.is_none() {
                    return;
                }
                *at = Json::Object(Map::new());
            }
            let object = at.as_object_mut().expect("made an object above");
            if value.is_none() && !object.contains_key(key) {
                return;
            }
            at = object
                .entry(key.clone())
                .or_insert_with(|| Json::Object(Map::new()));
        }
        if !at.is_object() {
            if value.is_none() {
                return;
            }
            *at = Json::Object(Map::new());
        }
        let object = at.as_object_mut().expect("made an object above");
        match value {
            Some(value) => {
                object.insert(last.clone(), value.to_json());
            }
            None => {
                object.remove(last);
            }
        }
    }

    pub fn canonical(&self) -> String {
        self.0.to_string()
    }

    pub fn leaves(&self) -> Vec<(Vec<String>, Value)> {
        fn walk(at: &Json, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Value)>) {
            match at {
                Json::Object(map) if !map.is_empty() => {
                    for (key, value) in map {
                        path.push(key.clone());
                        walk(value, path, out);
                        path.pop();
                    }
                }
                other => out.push((path.clone(), Value::json(other))),
            }
        }
        let mut out = Vec::new();
        walk(self.root(), &mut Vec::new(), &mut out);
        out
    }

    pub fn diff(&self, other: &JsonDoc) -> Vec<(Vec<String>, Option<Value>)> {
        let before: std::collections::BTreeMap<_, _> = self.leaves().into_iter().collect();
        let after: std::collections::BTreeMap<_, _> = other.leaves().into_iter().collect();
        let mut out = Vec::new();
        for (path, value) in &after {
            if before.get(path) != Some(value) {
                out.push((path.clone(), Some(value.clone())));
            }
        }
        for path in before.keys() {
            if !after.contains_key(path)
                && !after
                    .keys()
                    .any(|other| other.starts_with(path) || path.starts_with(other))
            {
                out.push((path.clone(), None));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    #[test]
    fn set_makes_parents_and_remove_leaves_siblings() {
        let mut doc = JsonDoc::default();
        doc.set(&path(&["a", "b"]), Some(&Value::parse("1").unwrap()));
        doc.set(&path(&["a", "c"]), Some(&Value::parse("[1,2]").unwrap()));
        doc.set(&path(&["a", "b"]), None);
        assert_eq!(doc.canonical(), r#"{"a":{"c":[1,2]}}"#);
    }

    #[test]
    fn applied_diff_reproduces_target() {
        let a = JsonDoc::new(serde_json::json!({"x": 1, "y": {"z": [1], "w": "k"}, "gone": true}));
        let b = JsonDoc::new(
            serde_json::json!({"x": 2, "y": {"z": [1, 2], "w": "k"}, "new": {"n": null}}),
        );
        let mut c = a.clone();
        for (at, value) in a.diff(&b) {
            c.set(&at, value.as_ref());
        }
        assert_eq!(c.canonical(), b.canonical());
    }
}
