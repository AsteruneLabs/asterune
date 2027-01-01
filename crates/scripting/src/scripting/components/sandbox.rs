use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use mlua::{Function, Lua, LuaOptions, StdLib, Table, UserData, Value};

use super::values::{field_from_lua, lua_type_name};
use crate::instance::ecs;
use crate::instance::ecs::{
    ComponentOptions, DEFAULT_MAX_BYTES, DEFAULT_MAX_ITEMS, DEFAULT_MAX_LENGTH, FieldDef,
    FieldType, FieldValue, OnDestroy, Replicate, Schema, StructField,
};
use crate::scripting::host::setup;
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::misc;
use crate::{api, enums};

inventory::submit! {
    ecs::definition::SchemaEvaluator(evaluate)
}

pub(crate) const INSTRUCTION_BUDGET: u64 = 1_000_000;
pub(crate) const MEMORY_BUDGET: usize = 8 * 1024 * 1024;

const VALUE_CONSTRUCTORS: &[&str] = &[
    "Vector2",
    "Vector3",
    "Color",
    "UDim",
    "UDim2",
    "Transform",
    "NumberRange",
    "NumberSequence",
    "NumberSequenceKeypoint",
    "ColorSequence",
    "ColorSequenceKeypoint",
];
const BASE_FUNCTIONS: &[&str] = &[
    "assert",
    "error",
    "ipairs",
    "next",
    "pairs",
    "pcall",
    "rawequal",
    "rawget",
    "rawlen",
    "rawset",
    "select",
    "setmetatable",
    "getmetatable",
    "tonumber",
    "tostring",
    "type",
    "typeof",
    "unpack",
    "xpcall",
    "math",
    "string",
    "table",
];

#[derive(Clone)]
struct FieldDescriptor(FieldDef);

impl UserData for FieldDescriptor {}

struct Defined;

impl UserData for Defined {}

#[derive(Default)]
struct Slot(Option<Schema>);

pub(crate) fn evaluate(source: &str) -> Result<Schema, String> {
    let lua = Lua::new_with(
        StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::VECTOR,
        LuaOptions::default(),
    )
    .map_err(|error| format!("the definition sandbox could not start: {error}"))?;
    let spent = Arc::new(AtomicU64::new(0));
    {
        let spent = Arc::clone(&spent);
        lua.set_interrupt(move |_| {
            if spent.fetch_add(1, Ordering::Relaxed) > INSTRUCTION_BUDGET {
                return Err(mlua::Error::runtime(format!(
                    "the definition ran for more than {INSTRUCTION_BUDGET} steps. A definition is \
                     data: it may compute a default, but not loop for long. Remove the loop"
                )));
            }
            Ok(mlua::VmState::Continue)
        });
    }
    lua.set_app_data(Slot::default());
    lua.set_app_data(SourceText(Arc::from(source)));
    let environment = environment(&lua).map_err(|error| error.to_string())?;
    lua.set_memory_limit(MEMORY_BUDGET)
        .map_err(|error| error.to_string())?;
    let result = lua
        .load(source)
        .set_name("=ComponentDefinition")
        .set_environment(environment)
        .eval::<Value>();
    let returned = match result {
        Ok(value) => value,
        Err(mlua::Error::SyntaxError { message, .. }) => {
            return Err(format!("has a syntax error: {}", tidy(&message)));
        }
        Err(mlua::Error::MemoryError(_)) => {
            return Err(format!(
                "used more than {} MB while evaluating. A definition is data: build smaller \
                 defaults",
                MEMORY_BUDGET / (1024 * 1024)
            ));
        }
        Err(mlua::Error::CallbackError { traceback, cause }) => {
            let message = tidy(&innermost(&cause).to_string());
            return Err(match line_of(&traceback) {
                Some(line) if !message.starts_with("line ") => format!("line {line}: {message}"),
                _ => message,
            });
        }
        Err(error) => return Err(tidy(&error.to_string())),
    };
    let returned_definition = matches!(&returned, Value::UserData(data) if data.is::<Defined>());
    let schema = lua
        .app_data_mut::<Slot>()
        .and_then(|mut slot| slot.0.take());
    match (returned_definition, schema) {
        (true, Some(schema)) => Ok(schema),
        _ => Err(format!(
            "must return Component.define({{ ... }}), and it returned {}. A ComponentDefinition \
             ends with `return Component.define({{ Field = Component.number(0) }})`",
            match &returned {
                Value::Nil => "nothing".to_owned(),
                other => format!("a {}", lua_type_name(other)),
            }
        )),
    }
}

fn innermost(error: &mlua::Error) -> &mlua::Error {
    match error {
        mlua::Error::CallbackError { cause, .. } => innermost(cause),
        other => other,
    }
}

fn line_of(traceback: &str) -> Option<u32> {
    traceback.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("ComponentDefinition:")?;
        rest.split(':').next()?.parse().ok()
    })
}

fn tidy(message: &str) -> String {
    let first = message.lines().next().unwrap_or(message);
    let first = first
        .strip_prefix("runtime error: ")
        .unwrap_or(first)
        .trim();
    match first.strip_prefix("ComponentDefinition:") {
        Some(rest) => match rest.split_once(": ") {
            Some((line, text)) if line.chars().all(|c| c.is_ascii_digit()) => {
                format!("line {line}: {text}")
            }
            _ => rest.to_owned(),
        },
        None => first.to_owned(),
    }
}

fn environment(lua: &Lua) -> mlua::Result<Table> {
    let globals = lua.globals();
    let environment = lua.create_table()?;
    for name in BASE_FUNCTIONS {
        let value: Value = globals.get(*name)?;
        if !value.is_nil() {
            environment.set(*name, value)?;
        }
    }
    let constructors = lua.create_table()?;
    setup::install_pure_value_constructors(lua, &constructors)?;
    misc::register_misc_value_types(lua, &constructors)?;
    for name in VALUE_CONSTRUCTORS {
        environment.set(*name, constructors.get::<Value>(*name)?)?;
    }
    environment.set("Enum", setup::enum_root(lua)?)?;
    environment.set("Component", component_table(lua)?)?;
    environment.set(
        "require",
        lua.create_function(|_, _: mlua::MultiValue| -> mlua::Result<()> {
            Err(mlua::Error::runtime(
                "require is not available in a ComponentDefinition: a definition is \
                 self-contained data that the engine reads without running the place. Write the \
                 values out, or compute them with math",
            ))
        })?,
    )?;
    let meta = lua.create_table()?;
    meta.set(
        "__index",
        lua.create_function(|_, (_, key): (Value, Value)| -> mlua::Result<()> {
            let key = key.to_string().unwrap_or_default();
            Err(mlua::Error::runtime(format!(
                "{key} is not available in a ComponentDefinition: a definition may use only \
                 Component, Enum, the value constructors (Vector3, Color, …), math, string and \
                 table"
            )))
        })?,
    )?;
    environment.try_set_metatable(Some(meta))?;
    Ok(environment)
}

fn component_table(lua: &Lua) -> mlua::Result<Table> {
    let component = lua.create_table()?;
    component.set(
        "number",
        lua.create_function(|_, (default, options): (Value, Option<Table>)| {
            let default = number_default("number", &default)?.unwrap_or(0.0);
            let mut field = FieldDef::number("", default);
            apply_options(&mut field, "number", options.as_ref())?;
            check_range(&field, "number")?;
            Ok(FieldDescriptor(field))
        })?,
    )?;
    component.set(
        "integer",
        lua.create_function(|_, (default, options): (Value, Option<Table>)| {
            let default = match number_default("integer", &default)? {
                None => 0,
                Some(number) if number.fract() == 0.0 && number.abs() <= (1u64 << 53) as f64 => {
                    number as i64
                }
                Some(number) => {
                    return Err(mlua::Error::runtime(format!(
                        "Component.integer's default must be a whole number, and {number} is not"
                    )));
                }
            };
            let mut field = FieldDef::integer("", default);
            apply_options(&mut field, "integer", options.as_ref())?;
            check_range(&field, "integer")?;
            Ok(FieldDescriptor(field))
        })?,
    )?;
    component.set(
        "boolean",
        lua.create_function(|_, (default, options): (Value, Option<Table>)| {
            let default = match default {
                Value::Nil => false,
                Value::Boolean(value) => value,
                other => return Err(default_type("boolean", "a boolean", &other)),
            };
            let mut field = FieldDef::boolean("", default);
            apply_options(&mut field, "boolean", options.as_ref())?;
            Ok(FieldDescriptor(field))
        })?,
    )?;
    component.set(
        "string",
        lua.create_function(|_, (default, options): (Value, Option<Table>)| {
            let default = match &default {
                Value::Nil => String::new(),
                Value::String(text) => text.to_str()?.to_owned(),
                other => return Err(default_type("string", "a string", other)),
            };
            let mut field = FieldDef::string("", &default);
            apply_options(&mut field, "string", options.as_ref())?;
            Ok(FieldDescriptor(field))
        })?,
    )?;
    component.set(
        "enum",
        lua.create_function(
            |lua, (members, default, options): (Value, Value, Option<Table>)| {
                let mut field = enum_field(lua, &members, &default)?;
                apply_options(&mut field, "enum", options.as_ref())?;
                Ok(FieldDescriptor(field))
            },
        )?,
    )?;
    for (name, ty, zero) in [
        ("vector2", FieldType::Vector2, FieldValue::Vector2([0.0; 2])),
        ("vector3", FieldType::Vector3, FieldValue::Vector3([0.0; 3])),
        ("color", FieldType::Color, FieldValue::Color([0.0; 3])),
        (
            "udim2",
            FieldType::UDim2,
            FieldValue::UDim2 {
                x: (0.0, 0),
                y: (0.0, 0),
            },
        ),
        (
            "transform",
            FieldType::Transform,
            FieldValue::Transform {
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        ),
    ] {
        component.set(
            name,
            lua.create_function(move |_, (default, options): (Value, Option<Table>)| {
                let mut field = FieldDef {
                    name: String::new(),
                    ty: ty.clone(),
                    default: zero.clone(),
                    doc: String::new(),
                    renamed_from: Vec::new(),
                    predicted: false,
                };
                if !default.is_nil() {
                    field.default = field_from_lua("Component", &field, &default)
                        .map_err(|_| default_type(name, field.ty.expected(), &default))?;
                }
                apply_options(&mut field, name, options.as_ref())?;
                Ok(FieldDescriptor(field))
            })?,
        )?;
    }
    component.set(
        "ref",
        lua.create_function(|_, (class, options): (Value, Option<Table>)| {
            let (class, options) = match class {
                Value::Nil => (None, options),
                Value::String(class) => (Some(class.to_str()?.to_owned()), options),
                Value::Table(table) if options.is_none() => (None, Some(table)),
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "Component.ref takes the class it may point at (\"Object\"), then its \
                         options; got a {}",
                        lua_type_name(&other)
                    )));
                }
            };
            if let Some(class) = &class
                && api::class_by_name(class).is_none()
            {
                return Err(mlua::Error::runtime(format!(
                    "Component.ref's class {class:?} is not a class name. Use one such as \"Object\" or \"Folder\", or leave it out to allow any instance"
                )));
            }
            let mut field = FieldDef::reference("", class.as_deref(), OnDestroy::Clear);
            apply_options(&mut field, "ref", options.as_ref())?;
            Ok(FieldDescriptor(field))
        })?,
    )?;
    component.set(
        "list",
        lua.create_function(|_, (item, options): (Value, Option<Table>)| {
            let item = descriptor_of("list", "its item", &item)?;
            let ty = FieldType::List {
                item: Box::new(item.ty),
                max_items: DEFAULT_MAX_ITEMS,
            };
            collection_field("list", ty, options.as_ref())
        })?,
    )?;
    component.set(
        "map",
        lua.create_function(|_, (key, value, options): (Value, Value, Option<Table>)| {
            let key = match &key {
                Value::String(name) => match &*name.to_str()? {
                    "string" => FieldType::String {
                        max_length: DEFAULT_MAX_LENGTH,
                    },
                    "integer" => FieldType::Integer {
                        min: None,
                        max: None,
                    },
                    other => {
                        return Err(mlua::Error::runtime(format!(
                            "Component.map's key is \"string\" or \"integer\", not {other:?}"
                        )));
                    }
                },
                other => {
                    let field = descriptor_of("map", "its key", other)?;
                    if !matches!(
                        field.ty,
                        FieldType::String { .. } | FieldType::Integer { .. }
                    ) {
                        return Err(mlua::Error::runtime(
                            "Component.map's keys are strings or integers (Component.string() or \
                             Component.integer())",
                        ));
                    }
                    field.ty
                }
            };
            let value = descriptor_of("map", "its value", &value)?;
            let ty = FieldType::Map {
                key: Box::new(key),
                value: Box::new(value.ty),
                max_items: DEFAULT_MAX_ITEMS,
            };
            collection_field("map", ty, options.as_ref())
        })?,
    )?;
    component.set(
        "struct",
        lua.create_function(|lua, (fields, options): (Value, Option<Table>)| {
            let Value::Table(fields) = fields else {
                return Err(mlua::Error::runtime(format!(
                    "Component.struct expects a table of fields ({{ X = Component.number(0) }}), got a {}",
                    lua_type_name(&fields)
                )));
            };
            let mut declared: Vec<StructField> = Vec::new();
            for pair in fields.pairs::<Value, Value>() {
                let (key, value) = pair?;
                let Value::String(name) = key else {
                    return Err(mlua::Error::runtime("Component.struct's fields are named"));
                };
                let name = name.to_str()?.to_owned();
                if !ecs::is_valid_name(&name) {
                    return Err(mlua::Error::runtime(format!("{name:?} is not a valid struct field name")));
                }
                let field = descriptor_of("struct", &format!("field {name}"), &value)?;
                declared.push(StructField {
                    name,
                    ty: field.ty,
                    default: field.default,
                });
            }
            if declared.is_empty() {
                return Err(mlua::Error::runtime("Component.struct declares no fields"));
            }
            let source = lua
                .app_data_ref::<SourceText>()
                .map(|source| source.0.clone())
                .unwrap_or_default();
            declared.sort_by(|a, b| {
                let position = |name: &str| written_at(&source, name).unwrap_or(usize::MAX);
                position(&a.name).cmp(&position(&b.name)).then_with(|| a.name.cmp(&b.name))
            });
            collection_field("struct", FieldType::Struct(declared.into()), options.as_ref())
        })?,
    )?;
    component.set(
        "optional",
        lua.create_function(|_, (inner, options): (Value, Option<Table>)| {
            let inner = descriptor_of("optional", "what it may hold", &inner)?;
            if matches!(inner.ty, FieldType::Optional(_) | FieldType::Ref { .. }) {
                return Err(mlua::Error::runtime(
                    "Component.optional wraps a value type (a Component.ref is already optional)",
                ));
            }
            collection_field(
                "optional",
                FieldType::Optional(Box::new(inner.ty)),
                options.as_ref(),
            )
        })?,
    )?;
    component.set(
        "buffer",
        lua.create_function(|_, options: Option<Table>| {
            collection_field(
                "buffer",
                FieldType::Buffer {
                    max_bytes: DEFAULT_MAX_BYTES,
                },
                options.as_ref(),
            )
        })?,
    )?;
    component.set(
        "define",
        lua.create_function(|lua, (fields, options): (Value, Option<Table>)| {
            let schema = define(&fields, options.as_ref(), lua)?;
            let mut slot = lua
                .app_data_mut::<Slot>()
                .ok_or_else(|| mlua::Error::runtime("the definition sandbox lost its state"))?;
            if slot.0.is_some() {
                return Err(mlua::Error::runtime(
                    "Component.define was called twice: a ComponentDefinition defines one \
                     component, named after it. Put the second one in its own ComponentDefinition",
                ));
            }
            slot.0 = Some(schema);
            Ok(Defined)
        })?,
    )?;
    Ok(component)
}

fn descriptor_of(constructor: &str, what: &str, value: &Value) -> mlua::Result<FieldDef> {
    match value {
        Value::UserData(data) => data.borrow::<FieldDescriptor>().map(|d| d.0.clone()).map_err(|_| {
            mlua::Error::runtime(format!(
                "Component.{constructor} takes {what} as a field constructor (Component.number(), \
                 Component.string(), …)"
            ))
        }),
        other => Err(mlua::Error::runtime(format!(
            "Component.{constructor} takes {what} as a field constructor (Component.number(), \
             Component.string(), …), got a {}",
            lua_type_name(other)
        ))),
    }
}

fn collection_field(
    constructor: &str,
    mut ty: FieldType,
    options: Option<&Table>,
) -> mlua::Result<FieldDescriptor> {
    let owner = format!("Component.{constructor}");
    let mut default = None;
    let mut doc = String::new();
    let mut renamed_from = Vec::new();
    let mut predicted = false;
    if let Some(options) = options {
        for pair in options.clone().pairs::<Value, Value>() {
            let (key, value) = pair?;
            let Value::String(key) = key else {
                return Err(mlua::Error::runtime(format!("{owner}'s options are named")));
            };
            let limit = |value: &Value, name: &str| -> mlua::Result<usize> {
                let number = option_number(constructor, name, value)?;
                if number < 0.0 || number.fract() != 0.0 {
                    return Err(mlua::Error::runtime(format!(
                        "{owner}'s {name} must be a whole number, at least 0"
                    )));
                }
                Ok(number as usize)
            };
            match (&*key.to_str()?, &mut ty) {
                (
                    "maxItems",
                    FieldType::List { max_items, .. } | FieldType::Map { max_items, .. },
                ) => {
                    *max_items = limit(&value, "maxItems")?.min(1 << 16);
                }
                ("maxBytes", FieldType::Buffer { max_bytes }) => {
                    *max_bytes = limit(&value, "maxBytes")?.min(1 << 20);
                }
                ("default", _) => default = Some(value),
                ("doc", _) => doc = option_string(&owner, "doc", &value)?,
                ("renamedFrom", _) => renamed_from = option_names(&owner, "renamedFrom", &value)?,
                ("predicted", _) => predicted = option_bool(&owner, "predicted", &value)?,
                (other, _) => {
                    let allowed: &[&str] = match ty {
                        FieldType::List { .. } | FieldType::Map { .. } => {
                            &["maxItems", "default", "doc", "renamedFrom", "predicted"]
                        }
                        FieldType::Buffer { .. } => {
                            &["maxBytes", "doc", "renamedFrom", "predicted"]
                        }
                        _ => &["default", "doc", "renamedFrom", "predicted"],
                    };
                    return Err(mlua::Error::runtime(format!(
                        "{owner} has no option {other}. Its options are {}",
                        list_words(allowed)
                    )));
                }
            }
        }
    }
    let mut field = FieldDef::collection("", ty);
    field.doc = doc;
    field.renamed_from = renamed_from;
    field.predicted = predicted;
    if let Some(default) = default {
        field.default = field_from_lua("Component", &field, &default).map_err(|why| {
            mlua::Error::runtime(format!("{owner}'s default does not fit: {why}"))
        })?;
    }
    Ok(FieldDescriptor(field))
}

fn option_bool(owner: &str, name: &str, value: &Value) -> mlua::Result<bool> {
    match value {
        Value::Boolean(on) => Ok(*on),
        other => Err(mlua::Error::runtime(format!(
            "{owner}'s {name} must be true or false, got a {}",
            lua_type_name(other)
        ))),
    }
}

fn default_type(constructor: &str, expected: &str, got: &Value) -> mlua::Error {
    mlua::Error::runtime(format!(
        "Component.{constructor}'s default must be {expected}, got a {}",
        lua_type_name(got)
    ))
}

fn number_default(constructor: &str, value: &Value) -> mlua::Result<Option<f64>> {
    match value {
        Value::Nil => Ok(None),
        Value::Integer(value) => Ok(Some(f64::from(*value))),
        Value::Number(value) if value.is_finite() => Ok(Some(*value)),
        Value::Number(_) => Err(mlua::Error::runtime(format!(
            "Component.{constructor}'s default must be a finite number: NaN and infinity cannot \
             be saved"
        ))),
        other => Err(default_type(constructor, "a number", other)),
    }
}

fn enum_field(lua: &Lua, members: &Value, default: &Value) -> mlua::Result<FieldDef> {
    let Value::Table(table) = members else {
        return Err(mlua::Error::runtime(format!(
            "Component.enum expects a list of member names ({{ \"Idle\", \"Chase\" }}) or an \
             engine enum (Enum.Material), got a {}",
            lua_type_name(members)
        )));
    };
    let engine = table
        .metatable()
        .and_then(|meta| meta.get::<Function>("__tostring").ok())
        .and_then(|to_string| to_string.call::<String>(table.clone()).ok())
        .and_then(|name| {
            enums::enum_types()
                .map(|(enum_name, _)| enum_name)
                .find(|enum_name| *enum_name == name)
        });
    let _ = lua;
    let default_name = match default {
        Value::Nil => None,
        Value::String(name) => Some(name.to_str()?.to_owned()),
        Value::UserData(data) => match data.borrow::<LuaEnumItem>() {
            Ok(item) => {
                if engine != Some(item.enum_type) {
                    return Err(mlua::Error::runtime(format!(
                        "Component.enum's default Enum.{}.{} is not an item of the enum it lists",
                        item.enum_type, item.name
                    )));
                }
                Some(item.name.to_owned())
            }
            Err(_) => return Err(default_type("enum", "one of its members", default)),
        },
        other => return Err(default_type("enum", "one of its members", other)),
    };
    let field = match engine {
        Some(enum_name) => FieldDef::engine_enum("", enum_name, default_name.as_deref()),
        None => {
            let mut names: Vec<String> = Vec::new();
            for value in table.clone().sequence_values::<Value>() {
                match value? {
                    Value::String(name) => {
                        let name = name.to_str()?.to_owned();
                        if names.contains(&name) {
                            return Err(mlua::Error::runtime(format!(
                                "Component.enum lists {name:?} twice. Each member is named once"
                            )));
                        }
                        names.push(name);
                    }
                    other => {
                        return Err(mlua::Error::runtime(format!(
                            "Component.enum's members are strings, and one is a {}",
                            lua_type_name(&other)
                        )));
                    }
                }
            }
            if names.is_empty() {
                return Err(mlua::Error::runtime(
                    "Component.enum lists no members. Give it at least one: \
                     Component.enum({ \"Idle\", \"Chase\" })",
                ));
            }
            let members: Vec<&str> = names.iter().map(String::as_str).collect();
            FieldDef::enumeration("", &members, default_name.as_deref())
        }
    };
    if let FieldValue::Enum(name) = &field.default
        && let FieldType::Enum(members) = &field.ty
        && members.index_of(name).is_none()
    {
        return Err(mlua::Error::runtime(format!(
            "Component.enum's default {name:?} is not one of its members ({})",
            members.names().join(", ")
        )));
    }
    Ok(field)
}

fn field_options(constructor: &str) -> &'static [&'static str] {
    match constructor {
        "number" => &["min", "max", "step", "doc", "renamedFrom", "predicted"],
        "integer" => &["min", "max", "doc", "renamedFrom", "predicted"],
        "string" => &["maxLength", "doc", "renamedFrom", "predicted"],
        "ref" => &["onDestroy", "doc", "renamedFrom", "predicted"],
        _ => &["doc", "renamedFrom", "predicted"],
    }
}

fn list_words(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn option_number(constructor: &str, key: &str, value: &Value) -> mlua::Result<f64> {
    match value {
        Value::Integer(value) => Ok(f64::from(*value)),
        Value::Number(value) if value.is_finite() => Ok(*value),
        other => Err(mlua::Error::runtime(format!(
            "Component.{constructor}'s {key} must be a finite number, got a {}",
            lua_type_name(other)
        ))),
    }
}

fn option_string(owner: &str, key: &str, value: &Value) -> mlua::Result<String> {
    match value {
        Value::String(text) => Ok(text.to_str()?.to_owned()),
        other => Err(mlua::Error::runtime(format!(
            "{owner}'s {key} must be a string, got a {}",
            lua_type_name(other)
        ))),
    }
}

fn option_names(owner: &str, key: &str, value: &Value) -> mlua::Result<Vec<String>> {
    match value {
        Value::String(text) => Ok(vec![text.to_str()?.to_owned()]),
        Value::Table(list) => list
            .clone()
            .sequence_values::<Value>()
            .map(|value| option_string(owner, key, &value?))
            .collect(),
        other => Err(mlua::Error::runtime(format!(
            "{owner}'s {key} must be a string or a list of strings, got a {}",
            lua_type_name(other)
        ))),
    }
}

fn apply_options(
    field: &mut FieldDef,
    constructor: &str,
    options: Option<&Table>,
) -> mlua::Result<()> {
    let Some(options) = options else {
        return Ok(());
    };
    let allowed = field_options(constructor);
    let owner = format!("Component.{constructor}");
    for pair in options.clone().pairs::<Value, Value>() {
        let (key, value) = pair?;
        let key = match key {
            Value::String(key) => key.to_str()?.to_owned(),
            other => {
                return Err(mlua::Error::runtime(format!(
                    "{owner}'s options are named; one is keyed by a {}",
                    lua_type_name(&other)
                )));
            }
        };
        if !allowed.contains(&key.as_str()) {
            return Err(mlua::Error::runtime(format!(
                "{owner} has no option {key}. Its options are {}",
                list_words(allowed)
            )));
        }
        match key.as_str() {
            "min" => {
                *field = field
                    .clone()
                    .min(option_number(constructor, "min", &value)?)
            }
            "max" => {
                *field = field
                    .clone()
                    .max(option_number(constructor, "max", &value)?)
            }
            "step" => {
                *field = field
                    .clone()
                    .step(option_number(constructor, "step", &value)?)
            }
            "maxLength" => {
                let length = option_number(constructor, "maxLength", &value)?;
                if length < 1.0 || length.fract() != 0.0 {
                    return Err(mlua::Error::runtime(format!(
                        "{owner}'s maxLength must be a whole number of characters, at least 1"
                    )));
                }
                *field = field.clone().max_length(length as usize);
            }
            "onDestroy" => {
                let policy = option_string(&owner, "onDestroy", &value)?;
                let Some(policy) = OnDestroy::from_name(&policy) else {
                    return Err(mlua::Error::runtime(format!(
                        "{owner}'s onDestroy is \"clear\", \"remove\" or \"destroy\", not \
                         {policy:?}"
                    )));
                };
                if let FieldType::Ref { on_destroy, .. } = &mut field.ty {
                    *on_destroy = policy;
                }
            }
            "doc" => field.doc = option_string(&owner, "doc", &value)?,
            "renamedFrom" => field.renamed_from = option_names(&owner, "renamedFrom", &value)?,
            "predicted" => field.predicted = option_bool(&owner, "predicted", &value)?,
            _ => unreachable!("listed in field_options"),
        }
    }
    Ok(())
}

fn check_range(field: &FieldDef, constructor: &str) -> mlua::Result<()> {
    let (min, max) = match &field.ty {
        FieldType::Number { min, max, .. } => (*min, *max),
        FieldType::Integer { min, max } => (min.map(|v| v as f64), max.map(|v| v as f64)),
        _ => return Ok(()),
    };
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        return Err(mlua::Error::runtime(format!(
            "Component.{constructor}'s min ({min}) is above its max ({max})"
        )));
    }
    let default = match field.default {
        FieldValue::Float(value) => value,
        FieldValue::Int(value) => value as f64,
        _ => return Ok(()),
    };
    if min.is_some_and(|min| default < min) || max.is_some_and(|max| default > max) {
        return Err(mlua::Error::runtime(format!(
            "Component.{constructor}'s default {default} is outside its range ({} to {}). Move \
             the default into the range",
            min.map_or("any".to_owned(), |v| v.to_string()),
            max.map_or("any".to_owned(), |v| v.to_string()),
        )));
    }
    Ok(())
}

const DEFINE_OPTIONS: &[&str] = &[
    "on",
    "replicate",
    "doc",
    "renamedFrom",
    "requires",
    "version",
    "world",
];

fn define(fields: &Value, options: Option<&Table>, lua: &Lua) -> mlua::Result<Schema> {
    let Value::Table(fields) = fields else {
        return Err(mlua::Error::runtime(format!(
            "Component.define expects a table of fields ({{ Current = Component.number(100) }}), \
             got a {}",
            lua_type_name(fields)
        )));
    };
    let mut named: Vec<FieldDef> = Vec::new();
    for pair in fields.clone().pairs::<Value, Value>() {
        let (key, value) = pair?;
        let name = match key {
            Value::String(name) => name.to_str()?.to_owned(),
            other => {
                return Err(mlua::Error::runtime(format!(
                    "a component's fields are named: Component.define({{ Current = \
                     Component.number(100) }}), and one is keyed by a {}",
                    lua_type_name(&other)
                )));
            }
        };
        let descriptor = match &value {
            Value::UserData(data) => data.borrow::<FieldDescriptor>().ok().map(|d| d.0.clone()),
            _ => None,
        };
        let Some(mut field) = descriptor else {
            return Err(mlua::Error::runtime(format!(
                "field {name} must be made by a field constructor (Component.number, \
                 Component.string, Component.enum, …), got a {}",
                lua_type_name(&value)
            )));
        };
        field.name = name;
        named.push(field);
    }
    let source = lua
        .app_data_ref::<SourceText>()
        .map(|source| source.0.clone())
        .unwrap_or_default();
    order_as_written(&mut named, &source);
    let mut component = ComponentOptions::default();
    if let Some(options) = options {
        for pair in options.clone().pairs::<Value, Value>() {
            let (key, value) = pair?;
            let key = match key {
                Value::String(key) => key.to_str()?.to_owned(),
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "Component.define's options are named; one is keyed by a {}",
                        lua_type_name(&other)
                    )));
                }
            };
            match key.as_str() {
                "world" => {
                    let world = option_string("Component.define", "world", &value)?;
                    component.world = match world.as_str() {
                        "Instances" => ecs::ComponentWorld::Instances,
                        "Entities" => ecs::ComponentWorld::Entities,
                        _ => {
                            return Err(mlua::Error::runtime(format!(
                                "Component.define's world is \"Instances\" (the default: a \
                                 component of instances in the tree) or \"Entities\" (a component \
                                 of entities), not {world:?}"
                            )));
                        }
                    };
                }
                "on" => component.on = option_names("Component.define", "on", &value)?,
                "replicate" => {
                    let mode = option_string("Component.define", "replicate", &value)?;
                    component.replicate = Some(match mode.as_str() {
                        "All" => Replicate::All,
                        "Owner" => Replicate::Owner,
                        "None" => Replicate::None,
                        _ => {
                            return Err(mlua::Error::runtime(format!(
                                "Component.define's replicate is \"All\", \"Owner\" or \"None\", \
                                 not {mode:?}"
                            )));
                        }
                    });
                }
                "doc" => component.doc = option_string("Component.define", "doc", &value)?,
                "version" => {
                    let version = option_number("define", "version", &value)?;
                    if version < 1.0 || version.fract() != 0.0 || version > f64::from(u16::MAX) {
                        return Err(mlua::Error::runtime(
                            "Component.define's version must be a whole number from 1: raise it \
                             when a change needs the old rows migrated",
                        ));
                    }
                    component.version = version as u32;
                }
                "renamedFrom" => {
                    component.renamed_from =
                        option_names("Component.define", "renamedFrom", &value)?
                }
                "requires" => {
                    component.requires = option_names("Component.define", "requires", &value)?;
                    for (at, name) in component.requires.iter().enumerate() {
                        if component.requires[..at].contains(name) {
                            return Err(mlua::Error::runtime(format!(
                                "Component.define's requires lists {name} twice. Each component \
                                 is named once"
                            )));
                        }
                    }
                }
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "Component.define has no option {key}. Its options are {}",
                        list_words(DEFINE_OPTIONS)
                    )));
                }
            }
        }
    }
    Ok(Schema {
        fields: named,
        options: component,
    })
}

struct SourceText(Arc<str>);

fn order_as_written(fields: &mut [FieldDef], source: &str) {
    fields.sort_by(|a, b| {
        let position = |name: &str| written_at(source, name).unwrap_or(usize::MAX);
        position(&a.name)
            .cmp(&position(&b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn written_at(source: &str, name: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    let identifier = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut best: Option<usize> = None;
    for (at, _) in source.match_indices(name) {
        let before = at.checked_sub(1).map(|index| bytes[index]);
        let after_index = at + name.len();
        if let (Some(quote @ (b'"' | b'\'')), Some(&closing)) = (before, bytes.get(after_index))
            && closing == quote
            && at >= 2
            && bytes[at - 2] == b'['
        {
            best = Some(best.map_or(at, |best| best.min(at)));
            continue;
        }
        if before.is_some_and(identifier) || bytes.get(after_index).copied().is_some_and(identifier)
        {
            continue;
        }
        let rest = source[after_index..].trim_start();
        if rest.starts_with('=') && !rest.starts_with("==") {
            best = Some(best.map_or(at, |best| best.min(at)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_preserve_declaration_order() {
        let schema = evaluate(
            "return Component.define({\n  Max = Component.number(100),\n  Current = \
             Component.number(100),\n  [\"Regen\"] = Component.number(0),\n})",
        )
        .unwrap();
        let names: Vec<&str> = schema.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Max", "Current", "Regen"]);
    }

    #[test]
    fn written_at_word_boundary() {
        assert_eq!(written_at("MaxHealth = 1, Health = 2", "Health"), Some(15));
        assert_eq!(
            written_at("if Health == 3 then end Health = 1", "Health"),
            Some(24)
        );
    }

    #[test]
    fn evaluate_rejects_bytecode() {
        let bytecode = mlua::Compiler::new().compile("return 3").unwrap();
        assert!(bytecode[0] < b'\n');
        let mut source = vec![bytecode[0]];
        source.extend(b" return 3");
        let error = evaluate(std::str::from_utf8(&source).unwrap()).unwrap_err();
        assert!(error.contains("binary chunk"), "{error}");
    }

    #[test]
    fn non_define_return_rejected() {
        let error = evaluate("return 3").unwrap_err();
        assert!(error.contains("must return Component.define"), "{error}");
    }
}
