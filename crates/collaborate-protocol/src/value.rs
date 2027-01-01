use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Value(Arc<str>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadValue(pub String);

impl fmt::Display for BadValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a JSON value: {}", self.0)
    }
}

impl Value {
    pub fn parse(text: &str) -> Result<Self, BadValue> {
        serde_json::from_str::<serde::de::IgnoredAny>(text)
            .map_err(|error| BadValue(error.to_string()))?;
        Ok(Self(Arc::from(text.trim())))
    }

    pub fn from_trusted(text: impl Into<Arc<str>>) -> Self {
        Self(text.into())
    }

    pub fn json(value: &serde_json::Value) -> Self {
        Self(Arc::from(value.to_string()))
    }

    pub fn string(text: &str) -> Self {
        Self::json(&serde_json::Value::String(text.to_owned()))
    }

    pub fn bool(value: bool) -> Self {
        Self::from_trusted(if value { "true" } else { "false" })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::from_str(&self.0).unwrap_or(serde_json::Value::Null)
    }

    pub fn as_string(&self) -> Option<String> {
        match self.to_json() {
            serde_json::Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Value::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rejects_two_values() {
        assert!(Value::parse("1 2").is_err());
        assert!(Value::parse("{\"a\":").is_err());
    }

    #[test]
    fn equality_is_textual() {
        assert_ne!(Value::parse("1.0").unwrap(), Value::parse("1").unwrap());
        assert_eq!(
            Value::parse(" [1,2] ").unwrap(),
            Value::from_trusted("[1,2]")
        );
    }
}
