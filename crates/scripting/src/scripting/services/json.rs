use std::collections::HashMap;

use mlua::{Lua, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::parent_id;

pub(super) fn service_instance_arg(
    ctx: &Ctx,
    value: Value,
    what: &str,
) -> mlua::Result<InstanceId> {
    parent_id(ctx, &value)?
        .ok_or_else(|| mlua::Error::runtime(format!("{what} expects an Instance")))
}

pub(crate) struct JsonNull;

impl mlua::UserData for JsonNull {
    fn add_methods<M: mlua::UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(mlua::MetaMethod::ToString, |_, _, ()| Ok("json.null"));
    }
}

const NULL_KEY: &str = "asterune_json_null";
const ARRAY_KEY: &str = "asterune_json_array";
const OBJECT_KEY: &str = "asterune_json_object";
const LEN_KEY: &str = "asterune_json_len";
const KIND_FIELD: &str = "__jsontype";
const LENGTH_FIELD: &str = "__jsonlength";

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableKind {
    Inferred,
    Array(Option<usize>),
    Object,
}

fn table_kind(table: &mlua::Table) -> TableKind {
    let Some(meta) = table.metatable() else {
        return TableKind::Inferred;
    };
    match meta
        .raw_get::<Option<mlua::String>>(KIND_FIELD)
        .ok()
        .flatten()
    {
        Some(kind) if kind.as_bytes() == b"array".as_slice() => {
            let length = meta
                .raw_get::<Option<i64>>(LENGTH_FIELD)
                .ok()
                .flatten()
                .and_then(|length| usize::try_from(length).ok());
            TableKind::Array(length)
        }
        Some(kind) if kind.as_bytes() == b"object".as_slice() => TableKind::Object,
        _ => TableKind::Inferred,
    }
}

pub(crate) fn json_null(lua: &Lua) -> mlua::Result<Value> {
    if let Ok(Value::UserData(null)) = lua.named_registry_value::<Value>(NULL_KEY) {
        return Ok(Value::UserData(null));
    }
    let null = lua.create_userdata(JsonNull)?;
    lua.set_named_registry_value(NULL_KEY, &null)?;
    Ok(Value::UserData(null))
}

fn shared_metatable(lua: &Lua, key: &str, kind: &str) -> mlua::Result<mlua::Table> {
    if let Ok(table) = lua.named_registry_value::<mlua::Table>(key) {
        return Ok(table);
    }
    let meta = lua.create_table()?;
    meta.raw_set(KIND_FIELD, kind)?;
    lua.set_named_registry_value(key, &meta)?;
    Ok(meta)
}

fn length_metamethod(lua: &Lua) -> mlua::Result<mlua::Function> {
    if let Ok(function) = lua.named_registry_value::<mlua::Function>(LEN_KEY) {
        return Ok(function);
    }
    let function = lua.create_function(|_, table: mlua::Table| {
        let border = table.raw_len();
        let declared = match table_kind(&table) {
            TableKind::Array(Some(length)) => length,
            _ => 0,
        };
        Ok(border.max(declared))
    })?;
    lua.set_named_registry_value(LEN_KEY, &function)?;
    Ok(function)
}

pub(crate) fn mark_array(
    lua: &Lua,
    table: &mlua::Table,
    length: Option<usize>,
) -> mlua::Result<()> {
    let holey = length.is_some_and(|length| length != table.raw_len());
    if holey {
        let meta = lua.create_table()?;
        meta.raw_set(KIND_FIELD, "array")?;
        meta.raw_set(LENGTH_FIELD, length.unwrap_or(0))?;
        meta.raw_set("__len", length_metamethod(lua)?)?;
        table.try_set_metatable(Some(meta))?;
    } else {
        table.try_set_metatable(Some(shared_metatable(lua, ARRAY_KEY, "array")?))?;
    }
    Ok(())
}

pub(crate) fn mark_object(lua: &Lua, table: &mlua::Table) -> mlua::Result<()> {
    table.try_set_metatable(Some(shared_metatable(lua, OBJECT_KEY, "object")?))
}

fn json_key(key: Value) -> mlua::Result<String> {
    Ok(match key {
        Value::String(value) => value.to_str()?.to_owned(),
        Value::Integer(value) => value.to_string(),
        Value::Number(value) if value.is_finite() => value.to_string(),
        _ => {
            return Err(mlua::Error::runtime(
                "JSON object keys must be strings or numbers",
            ));
        }
    })
}

pub(crate) fn lua_to_json(value: Value, depth: usize) -> mlua::Result<serde_json::Value> {
    if depth > 16 {
        return Err(mlua::Error::runtime(
            "json.encode gave up at 16 levels of nesting",
        ));
    }
    Ok(match value {
        Value::Nil => serde_json::Value::Null,
        Value::UserData(data) if data.is::<JsonNull>() => serde_json::Value::Null,
        Value::Boolean(value) => serde_json::Value::Bool(value),
        Value::Integer(value) => serde_json::Value::Number(value.into()),
        Value::Number(value) if value.is_finite() => serde_json::Number::from_f64(value)
            .map(serde_json::Value::Number)
            .ok_or_else(|| mlua::Error::runtime("JSON number must be finite"))?,
        Value::Number(_) => {
            return Err(mlua::Error::runtime("JSON number must be finite"));
        }
        Value::String(value) => serde_json::Value::String(value.to_str()?.to_owned()),
        Value::Table(table) => {
            let kind = table_kind(&table);
            if kind == TableKind::Object {
                let mut object = serde_json::Map::new();
                for pair in table.pairs::<Value, Value>() {
                    let (key, value) = pair?;
                    object.insert(json_key(key)?, lua_to_json(value, depth + 1)?);
                }
                return Ok(serde_json::Value::Object(object));
            }
            let mut entries = Vec::new();
            let mut max_index = 0usize;
            let mut array_keys = true;
            for pair in table.pairs::<Value, Value>() {
                let (key, value) = pair?;
                if let Value::Integer(index) = key
                    && index >= 1
                {
                    max_index = max_index.max(index as usize);
                    entries.push((index as usize, None, lua_to_json(value, depth + 1)?));
                    continue;
                }
                if let Value::Number(index) = key
                    && index >= 1.0
                    && index.fract() == 0.0
                    && index <= u32::MAX as f64
                {
                    max_index = max_index.max(index as usize);
                    entries.push((index as usize, None, lua_to_json(value, depth + 1)?));
                    continue;
                }
                array_keys = false;
                entries.push((0, Some(json_key(key)?), lua_to_json(value, depth + 1)?));
            }
            if let TableKind::Array(length) = kind {
                if !array_keys {
                    return Err(mlua::Error::runtime(
                        "json.encode: a json.array has a key that is not a positive integer",
                    ));
                }
                let length = length.unwrap_or(0).max(max_index);
                if length > (1 << 24) {
                    return Err(mlua::Error::runtime(
                        "json.encode: a json.array longer than 16777216",
                    ));
                }
                let mut values = vec![serde_json::Value::Null; length];
                for (index, _, value) in entries {
                    values[index - 1] = value;
                }
                serde_json::Value::Array(values)
            } else if array_keys && entries.len() == max_index {
                entries.sort_by_key(|(index, _, _)| *index);
                serde_json::Value::Array(entries.into_iter().map(|(_, _, value)| value).collect())
            } else {
                let mut object = serde_json::Map::new();
                for (index, key, value) in entries {
                    object.insert(key.unwrap_or_else(|| index.to_string()), value);
                }
                serde_json::Value::Object(object)
            }
        }
        _ => {
            return Err(mlua::Error::runtime(
                "json.encode takes nil, json.null, booleans, numbers, strings and tables of them",
            ));
        }
    })
}

#[derive(Clone, Copy, Default)]
pub(crate) struct DecodeOptions {
    pub keep_null: bool,
}

pub(crate) fn json_to_lua(lua: &Lua, value: serde_json::Value) -> mlua::Result<Value> {
    json_to_lua_with(lua, value, DecodeOptions::default())
}

pub(crate) fn json_to_lua_with(
    lua: &Lua,
    value: serde_json::Value,
    options: DecodeOptions,
) -> mlua::Result<Value> {
    let mut decoder = Decoder {
        lua,
        options,
        array: shared_metatable(lua, ARRAY_KEY, "array")?,
        object: shared_metatable(lua, OBJECT_KEY, "object")?,
        keys: HashMap::new(),
    };
    decoder.value(value)
}

const KEPT_KEYS: usize = 512;

struct Decoder<'a> {
    lua: &'a Lua,
    options: DecodeOptions,
    array: mlua::Table,
    object: mlua::Table,
    keys: HashMap<String, mlua::String>,
}

impl Decoder<'_> {
    fn value(&mut self, value: serde_json::Value) -> mlua::Result<Value> {
        Ok(match value {
            serde_json::Value::Null if self.options.keep_null => json_null(self.lua)?,
            serde_json::Value::Null => Value::Nil,
            serde_json::Value::Bool(value) => Value::Boolean(value),
            serde_json::Value::Number(value) => {
                if let Some(value) = value.as_i64() {
                    match i32::try_from(value) {
                        Ok(value) => Value::Integer(value),
                        Err(_) => Value::Number(value as f64),
                    }
                } else {
                    Value::Number(value.as_f64().unwrap_or(0.0))
                }
            }
            serde_json::Value::String(value) => Value::String(self.lua.create_string(&value)?),
            serde_json::Value::Array(values) => {
                let table = self.lua.create_table_with_capacity(values.len(), 0)?;
                let length = values.len();
                for (index, value) in values.into_iter().enumerate() {
                    table.raw_set(index + 1, self.value(value)?)?;
                }
                if length == table.raw_len() {
                    table.try_set_metatable(Some(self.array.clone()))?;
                } else {
                    mark_array(self.lua, &table, Some(length))?;
                }
                Value::Table(table)
            }
            serde_json::Value::Object(values) => {
                let table = self.lua.create_table_with_capacity(0, values.len())?;
                for (key, value) in values {
                    let value = self.value(value)?;
                    if value == Value::Nil {
                        continue;
                    }
                    let key = match self.keys.get(&key) {
                        Some(key) => key.clone(),
                        None => {
                            let made = self.lua.create_string(&key)?;
                            // Each kept key holds a Lua reference until the
                            // decode ends, and a VM has a few thousand: a
                            // dictionary of unique keys (a translation
                            // catalog) must not keep one per key.
                            if self.keys.len() < KEPT_KEYS {
                                self.keys.insert(key, made.clone());
                            }
                            made
                        }
                    };
                    table.raw_set(key, value)?;
                }
                table.try_set_metatable(Some(self.object.clone()))?;
                Value::Table(table)
            }
        })
    }
}

fn decode_options(options: Option<mlua::Table>) -> mlua::Result<DecodeOptions> {
    let Some(options) = options else {
        return Ok(DecodeOptions::default());
    };
    for pair in options.pairs::<Value, Value>() {
        let (key, _) = pair?;
        let known =
            matches!(&key, Value::String(name) if name.as_bytes() == b"keepNull".as_slice());
        if !known {
            return Err(mlua::Error::runtime(format!(
                "json.decode: unknown option {key:?}; the options are keepNull"
            )));
        }
    }
    Ok(DecodeOptions {
        keep_null: options.get::<Option<bool>>("keepNull")?.unwrap_or(false),
    })
}

fn table_or_new(lua: &Lua, table: Option<mlua::Table>, what: &str) -> mlua::Result<mlua::Table> {
    match table {
        Some(table) => {
            if let Some(meta) = table.metatable()
                && meta.raw_get::<Option<mlua::String>>(KIND_FIELD)?.is_none()
            {
                return Err(mlua::Error::runtime(format!(
                    "{what}: the table already has a metatable"
                )));
            }
            Ok(table)
        }
        None => lua.create_table(),
    }
}

pub(crate) fn install_json_library(lua: &Lua, globals: &mlua::Table) -> mlua::Result<()> {
    let json = lua.create_table()?;
    json.set(
        "encode",
        lua.create_function(|_, value: Value| {
            serde_json::to_string(&lua_to_json(value, 0)?)
                .map_err(|error| mlua::Error::runtime(format!("json.encode failed: {error}")))
        })?,
    )?;
    json.set(
        "decode",
        lua.create_function(|lua, (source, options): (String, Option<mlua::Table>)| {
            let options = decode_options(options)?;
            let value = serde_json::from_str(&source)
                .map_err(|error| mlua::Error::runtime(format!("json.decode failed: {error}")))?;
            json_to_lua_with(lua, value, options)
        })?,
    )?;
    json.set("null", json_null(lua)?)?;
    json.set(
        "array",
        lua.create_function(|lua, (table, length): (Option<mlua::Table>, Option<i64>)| {
            let table = table_or_new(lua, table, "json.array")?;
            let length = match length {
                Some(length) if !(0..=1 << 24).contains(&length) => {
                    return Err(mlua::Error::runtime(
                        "json.array: the length must be between 0 and 16777216",
                    ));
                }
                Some(length) => Some(length as usize),
                None => None,
            };
            mark_array(lua, &table, length)?;
            Ok(table)
        })?,
    )?;
    json.set(
        "object",
        lua.create_function(|lua, table: Option<mlua::Table>| {
            let table = table_or_new(lua, table, "json.object")?;
            mark_object(lua, &table)?;
            Ok(table)
        })?,
    )?;
    json.set(
        "isNull",
        lua.create_function(|_, value: Value| {
            Ok(matches!(value, Value::UserData(data) if data.is::<JsonNull>()))
        })?,
    )?;
    json.set(
        "kind",
        lua.create_function(|_, value: Value| {
            Ok(match value {
                Value::Nil => "nil",
                Value::UserData(data) if data.is::<JsonNull>() => "null",
                Value::Boolean(_) => "boolean",
                Value::Integer(_) | Value::Number(_) => "number",
                Value::String(_) => "string",
                Value::Table(table) => match table_kind(&table) {
                    TableKind::Array(_) => "array",
                    TableKind::Object => "object",
                    TableKind::Inferred => "table",
                },
                _ => "unsupported",
            })
        })?,
    )?;
    globals.set("json", json)
}

#[cfg(test)]
mod decode_tests {
    #[test]
    fn dictionary_of_many_unique_keys_decodes() {
        let lua = mlua::Lua::new();
        let object: serde_json::Map<String, serde_json::Value> = (0..20_000)
            .map(|index| {
                (
                    format!("catalog.key_{index}"),
                    serde_json::Value::String(format!("Text {index}")),
                )
            })
            .collect();
        let value = super::json_to_lua(&lua, serde_json::json!({ "messages": object })).unwrap();
        let mlua::Value::Table(table) = value else {
            panic!("a table")
        };
        let messages: mlua::Table = table.get("messages").unwrap();
        assert_eq!(
            messages.get::<String>("catalog.key_19999").unwrap(),
            "Text 19999"
        );
    }
}
