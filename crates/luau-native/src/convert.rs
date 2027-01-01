use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;

use crate::{Buffer, Value};

pub trait FromAstra: Sized {
    fn from_astra(value: Value) -> Result<Self, String>;
    fn astra_type() -> String;
}

pub trait IntoAstra {
    fn into_astra(self) -> Value;
    fn astra_type() -> String;
}

pub trait IntoResult {
    fn into_result(self) -> Result<Value, String>;
    fn astra_type() -> String;
}

pub(crate) fn kind(value: &Value) -> &'static str {
    match value {
        Value::Nil => "nil",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Buffer(_) => "buffer",
        Value::Array(_) | Value::Map(_) => "table",
        Value::Vector(_) => "Vector3",
        Value::Transform(_) => "Transform",
        Value::Color(_) => "Color",
        Value::Instance(_) => "Instance",
        Value::Handle(_) => "an Astra value",
    }
}

fn expected(what: &str, value: &Value) -> String {
    format!("expects {what}, got {}", kind(value))
}

impl FromAstra for Value {
    fn from_astra(value: Value) -> Result<Self, String> {
        Ok(value)
    }
    fn astra_type() -> String {
        "any".into()
    }
}

impl IntoAstra for Value {
    fn into_astra(self) -> Value {
        self
    }
    fn astra_type() -> String {
        "any".into()
    }
}

impl FromAstra for bool {
    fn from_astra(value: Value) -> Result<Self, String> {
        match value {
            Value::Bool(flag) => Ok(flag),
            other => Err(expected("boolean", &other)),
        }
    }
    fn astra_type() -> String {
        "boolean".into()
    }
}

impl IntoAstra for bool {
    fn into_astra(self) -> Value {
        Value::Bool(self)
    }
    fn astra_type() -> String {
        "boolean".into()
    }
}

impl FromAstra for () {
    fn from_astra(_: Value) -> Result<Self, String> {
        Ok(())
    }
    fn astra_type() -> String {
        "any".into()
    }
}

impl IntoAstra for () {
    fn into_astra(self) -> Value {
        Value::Nil
    }
    fn astra_type() -> String {
        "()".into()
    }
}

impl FromAstra for f64 {
    fn from_astra(value: Value) -> Result<Self, String> {
        match value {
            Value::Number(number) => Ok(number),
            other => Err(expected("number", &other)),
        }
    }
    fn astra_type() -> String {
        "number".into()
    }
}

impl IntoAstra for f64 {
    fn into_astra(self) -> Value {
        Value::Number(self)
    }
    fn astra_type() -> String {
        "number".into()
    }
}

impl FromAstra for f32 {
    fn from_astra(value: Value) -> Result<Self, String> {
        f64::from_astra(value).map(|number| number as f32)
    }
    fn astra_type() -> String {
        "number".into()
    }
}

impl IntoAstra for f32 {
    fn into_astra(self) -> Value {
        Value::Number(f64::from(self))
    }
    fn astra_type() -> String {
        "number".into()
    }
}

macro_rules! integers {
    ($($int:ty),*) => {$(
        impl FromAstra for $int {
            fn from_astra(value: Value) -> Result<Self, String> {
                let number = f64::from_astra(value)?;
                if number.fract() != 0.0 || number < <$int>::MIN as f64 || number > <$int>::MAX as f64 {
                    return Err(format!("expects a whole number from {} to {}, got {number}", <$int>::MIN, <$int>::MAX));
                }
                Ok(number as $int)
            }
            fn astra_type() -> String {
                "number".into()
            }
        }

        impl IntoAstra for $int {
            fn into_astra(self) -> Value {
                Value::Number(self as f64)
            }
            fn astra_type() -> String {
                "number".into()
            }
        }
    )*};
}

integers!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl FromAstra for String {
    fn from_astra(value: Value) -> Result<Self, String> {
        match value {
            Value::String(bytes) => {
                String::from_utf8(bytes).map_err(|_| "expects UTF-8 text".to_owned())
            }
            other => Err(expected("string", &other)),
        }
    }
    fn astra_type() -> String {
        "string".into()
    }
}

impl IntoAstra for String {
    fn into_astra(self) -> Value {
        Value::String(self.into_bytes())
    }
    fn astra_type() -> String {
        "string".into()
    }
}

impl IntoAstra for &str {
    fn into_astra(self) -> Value {
        Value::String(self.as_bytes().to_vec())
    }
    fn astra_type() -> String {
        "string".into()
    }
}

impl FromAstra for Buffer {
    fn from_astra(value: Value) -> Result<Self, String> {
        match value {
            Value::Buffer(bytes) | Value::String(bytes) => Ok(Buffer(bytes)),
            other => Err(expected("buffer", &other)),
        }
    }
    fn astra_type() -> String {
        "buffer".into()
    }
}

impl IntoAstra for Buffer {
    fn into_astra(self) -> Value {
        Value::Buffer(self.0)
    }
    fn astra_type() -> String {
        "buffer".into()
    }
}

impl<T: FromAstra> FromAstra for Option<T> {
    fn from_astra(value: Value) -> Result<Self, String> {
        match value {
            Value::Nil => Ok(None),
            other => T::from_astra(other).map(Some),
        }
    }
    fn astra_type() -> String {
        format!("{}?", T::astra_type())
    }
}

impl<T: IntoAstra> IntoAstra for Option<T> {
    fn into_astra(self) -> Value {
        self.map_or(Value::Nil, IntoAstra::into_astra)
    }
    fn astra_type() -> String {
        format!("{}?", T::astra_type())
    }
}

impl<T: FromAstra> FromAstra for Vec<T> {
    fn from_astra(value: Value) -> Result<Self, String> {
        match value {
            Value::Array(items) => items
                .into_iter()
                .enumerate()
                .map(|(index, item)| {
                    T::from_astra(item).map_err(|error| format!("[{}] {error}", index + 1))
                })
                .collect(),
            Value::Map(entries) if entries.is_empty() => Ok(Vec::new()),
            other => Err(expected("an array", &other)),
        }
    }
    fn astra_type() -> String {
        format!("{{ {} }}", T::astra_type())
    }
}

impl<T: IntoAstra> IntoAstra for Vec<T> {
    fn into_astra(self) -> Value {
        Value::Array(self.into_iter().map(IntoAstra::into_astra).collect())
    }
    fn astra_type() -> String {
        format!("{{ {} }}", T::astra_type())
    }
}

fn map_from<T: FromAstra>(value: Value) -> Result<Vec<(String, T)>, String> {
    match value {
        Value::Map(entries) => entries
            .into_iter()
            .map(|(key, item)| {
                T::from_astra(item)
                    .map(|item| (key.clone(), item))
                    .map_err(|error| format!(".{key} {error}"))
            })
            .collect(),
        Value::Array(items) if items.is_empty() => Ok(Vec::new()),
        other => Err(expected("a table with string keys", &other)),
    }
}

impl<T: FromAstra> FromAstra for BTreeMap<String, T> {
    fn from_astra(value: Value) -> Result<Self, String> {
        map_from(value).map(|entries| entries.into_iter().collect())
    }
    fn astra_type() -> String {
        format!("{{ [string]: {} }}", T::astra_type())
    }
}

impl<T: FromAstra> FromAstra for HashMap<String, T> {
    fn from_astra(value: Value) -> Result<Self, String> {
        map_from(value).map(|entries| entries.into_iter().collect())
    }
    fn astra_type() -> String {
        format!("{{ [string]: {} }}", T::astra_type())
    }
}

impl<T: IntoAstra> IntoAstra for BTreeMap<String, T> {
    fn into_astra(self) -> Value {
        Value::Map(
            self.into_iter()
                .map(|(key, item)| (key, item.into_astra()))
                .collect(),
        )
    }
    fn astra_type() -> String {
        format!("{{ [string]: {} }}", T::astra_type())
    }
}

impl<T: IntoAstra> IntoAstra for HashMap<String, T> {
    fn into_astra(self) -> Value {
        Value::Map(
            self.into_iter()
                .map(|(key, item)| (key, item.into_astra()))
                .collect(),
        )
    }
    fn astra_type() -> String {
        format!("{{ [string]: {} }}", T::astra_type())
    }
}

macro_rules! plain_results {
    ($($ty:ty),*) => {$(
        impl IntoResult for $ty {
            fn into_result(self) -> Result<Value, String> {
                Ok(self.into_astra())
            }
            fn astra_type() -> String {
                <$ty as IntoAstra>::astra_type()
            }
        }
    )*};
}

plain_results!(
    Value,
    crate::Vector3,
    crate::Transform,
    crate::Color,
    crate::Instance,
    crate::Handle,
    bool,
    (),
    f32,
    f64,
    i8,
    i16,
    i32,
    i64,
    isize,
    u8,
    u16,
    u32,
    u64,
    usize,
    String,
    &str,
    Buffer
);

impl<T: IntoAstra> IntoResult for Option<T> {
    fn into_result(self) -> Result<Value, String> {
        Ok(self.into_astra())
    }
    fn astra_type() -> String {
        <Self as IntoAstra>::astra_type()
    }
}

impl<T: IntoAstra> IntoResult for Vec<T> {
    fn into_result(self) -> Result<Value, String> {
        Ok(self.into_astra())
    }
    fn astra_type() -> String {
        <Self as IntoAstra>::astra_type()
    }
}

impl<T: IntoAstra> IntoResult for BTreeMap<String, T> {
    fn into_result(self) -> Result<Value, String> {
        Ok(self.into_astra())
    }
    fn astra_type() -> String {
        <Self as IntoAstra>::astra_type()
    }
}

impl<T: IntoAstra> IntoResult for HashMap<String, T> {
    fn into_result(self) -> Result<Value, String> {
        Ok(self.into_astra())
    }
    fn astra_type() -> String {
        <Self as IntoAstra>::astra_type()
    }
}

impl<T: IntoAstra, E: Display> IntoResult for Result<T, E> {
    fn into_result(self) -> Result<Value, String> {
        self.map(IntoAstra::into_astra)
            .map_err(|error| error.to_string())
    }
    fn astra_type() -> String {
        T::astra_type()
    }
}

pub struct Args<'a> {
    values: &'a [Value],
    at: usize,
    function: &'static str,
}

impl<'a> Args<'a> {
    pub fn new(values: &'a [Value], function: &'static str) -> Self {
        Self {
            values,
            at: 0,
            function,
        }
    }

    pub fn next<T: FromAstra>(&mut self, name: &str) -> Result<T, String> {
        let value = self.values.get(self.at).cloned().unwrap_or(Value::Nil);
        self.at += 1;
        T::from_astra(value)
            .map_err(|error| format!("{}: argument {} ({name}) {error}", self.function, self.at))
    }

    pub fn finish(self) -> Result<(), String> {
        if self.values.len() > self.at {
            return Err(format!(
                "{} takes {} argument{}, got {}",
                self.function,
                self.at,
                if self.at == 1 { "" } else { "s" },
                self.values.len()
            ));
        }
        Ok(())
    }
}
