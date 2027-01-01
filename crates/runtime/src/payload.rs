use glam::Vec3;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::instance::InstanceId;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MissingArg {
    pub key: String,
    pub expected: &'static str,
}

impl std::fmt::Display for MissingArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`{}` is required ({})", self.key, self.expected)
    }
}

impl std::error::Error for MissingArg {}

impl From<MissingArg> for String {
    fn from(missing: MissingArg) -> Self {
        missing.to_string()
    }
}

pub trait Payload {
    fn value(&self, key: &str) -> Option<&Value>;

    fn text(&self, key: &str) -> Option<&str> {
        self.value(key)?.as_str()
    }

    fn boolean(&self, key: &str) -> Option<bool> {
        self.value(key)?.as_bool()
    }

    fn flag(&self, key: &str) -> bool {
        self.boolean(key) == Some(true)
    }

    fn uint(&self, key: &str) -> Option<u64> {
        self.value(key)?.as_u64()
    }

    fn int(&self, key: &str) -> Option<i64> {
        self.value(key)?.as_i64()
    }

    fn number(&self, key: &str) -> Option<f64> {
        self.value(key)?
            .as_f64()
            .filter(|number| number.is_finite())
    }

    fn float(&self, key: &str) -> Option<f32> {
        self.number(key)
            .map(|number| number as f32)
            .filter(|number| number.is_finite())
    }

    fn id(&self, key: &str) -> Option<InstanceId> {
        self.uint(key)
    }

    fn ids(&self, key: &str) -> Vec<InstanceId> {
        self.array(key)
            .map(|values| values.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default()
    }

    fn vec3(&self, key: &str) -> Option<Vec3> {
        let values = self.array(key)?;
        let at = |index: usize| values.get(index).and_then(Value::as_f64);
        let vector = Vec3::new(at(0)? as f32, at(1)? as f32, at(2)? as f32);
        vector.is_finite().then_some(vector)
    }

    fn array(&self, key: &str) -> Option<&Vec<Value>> {
        self.value(key)?.as_array()
    }

    fn object(&self, key: &str) -> Option<&Map<String, Value>> {
        self.value(key)?.as_object()
    }

    fn field<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        T::deserialize(self.value(key)?).ok()
    }

    fn require(&self) -> Require<'_, Self> {
        Require(self)
    }
}

impl Payload for Value {
    fn value(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

impl Payload for Map<String, Value> {
    fn value(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

impl Payload for std::collections::BTreeMap<String, Value> {
    fn value(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

pub struct Require<'a, P: ?Sized>(&'a P);

impl<'a, P: Payload + ?Sized> Require<'a, P> {
    fn need<T>(key: &str, expected: &'static str, value: Option<T>) -> Result<T, MissingArg> {
        value.ok_or_else(|| MissingArg {
            key: key.to_owned(),
            expected,
        })
    }

    pub fn value(&self, key: &str) -> Result<&'a Value, MissingArg> {
        Self::need(key, "a value", self.0.value(key))
    }

    pub fn text(&self, key: &str) -> Result<&'a str, MissingArg> {
        Self::need(key, "text", self.0.text(key))
    }

    pub fn boolean(&self, key: &str) -> Result<bool, MissingArg> {
        Self::need(key, "true or false", self.0.boolean(key))
    }

    pub fn uint(&self, key: &str) -> Result<u64, MissingArg> {
        Self::need(key, "a whole number", self.0.uint(key))
    }

    pub fn int(&self, key: &str) -> Result<i64, MissingArg> {
        Self::need(key, "a whole number", self.0.int(key))
    }

    pub fn number(&self, key: &str) -> Result<f64, MissingArg> {
        Self::need(key, "a number", self.0.number(key))
    }

    pub fn float(&self, key: &str) -> Result<f32, MissingArg> {
        Self::need(key, "a number", self.0.float(key))
    }

    pub fn id(&self, key: &str) -> Result<InstanceId, MissingArg> {
        Self::need(key, "an instance id", self.0.id(key))
    }

    pub fn vec3(&self, key: &str) -> Result<Vec3, MissingArg> {
        Self::need(key, "[x, y, z]", self.0.vec3(key))
    }

    pub fn array(&self, key: &str) -> Result<&'a Vec<Value>, MissingArg> {
        Self::need(key, "a list", self.0.array(key))
    }

    pub fn object(&self, key: &str) -> Result<&'a Map<String, Value>, MissingArg> {
        Self::need(key, "a table", self.0.object(key))
    }

    pub fn field<T: DeserializeOwned>(&self, key: &str) -> Result<T, MissingArg> {
        Self::need(key, std::any::type_name::<T>(), self.0.field(key))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn payload_readers_are_lenient_and_require_names_missing_field() {
        let payload = json!({
            "name": "Part",
            "on": true,
            "count": 3,
            "scale": 0.5,
            "ids": [1, "two", 3],
            "at": [1, 2.5, -3],
            "bad": [1, 2],
        });
        assert_eq!(payload.text("name"), Some("Part"));
        assert_eq!(payload.text("count"), None);
        assert!(payload.flag("on") && !payload.flag("name") && !payload.flag("gone"));
        assert_eq!(payload.uint("count"), Some(3));
        assert_eq!(payload.float("scale"), Some(0.5));
        assert_eq!(payload.ids("ids"), [1, 3]);
        assert_eq!(payload.vec3("at"), Some(Vec3::new(1.0, 2.5, -3.0)));
        assert_eq!(payload.vec3("bad"), None);
        assert_eq!(payload.field::<Vec<f32>>("at"), Some(vec![1.0, 2.5, -3.0]));
        assert_eq!(payload.require().id("count"), Ok(3));
        let missing = payload.require().text("title").unwrap_err();
        assert_eq!(missing.to_string(), "`title` is required (text)");
        assert_eq!(Value::Null.text("anything"), None);
    }
}
