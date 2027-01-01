use std::collections::{BTreeMap, HashMap};

use crate::capabilities::Capability;
use mlua::{IntoLua, Lua, MultiValue, ObjectLike, Table, Value, Variadic};

use crate::providers::native::NativeValue;
use crate::providers::native::astra_native as native;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{InstanceRef, instance_ref, instance_value};
use crate::scripting::parallel::gate::{Access, check_phase};
use crate::scripting::system::{Shape, start_call, yielding};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::transform::LuaTransform;

const CACHE: &str = "asterune_native_modules";
const MAX_DEPTH: usize = 64;

fn runtime(message: String) -> mlua::Error {
    mlua::Error::runtime(message)
}

pub(crate) fn require_native(lua: &Lua, ctx: &Ctx, name: &str) -> mlua::Result<Value> {
    let member = format!("require(\"@native/{name}\")");
    crate::scripting::system::require(lua, ctx, Capability::NativeModules, &member)?;
    let cache = match lua.named_registry_value::<Option<Table>>(CACHE)? {
        Some(cache) => cache,
        None => {
            let cache = lua.create_table()?;
            lua.set_named_registry_value(CACHE, cache.clone())?;
            cache
        }
    };
    if let Some(table) = cache.raw_get::<Option<Table>>(name)? {
        return Ok(Value::Table(table));
    }
    let module = ctx.world.borrow().native_modules().get(name).ok_or_else(|| {
        let known: Vec<String> = ctx.world.borrow().native_modules().names().into_iter().map(str::to_owned).collect();
        runtime(if known.is_empty() {
            format!("{member}: this game has no native modules (an Astra project keeps them in native/<name>/)")
        } else {
            format!("{member}: no such native module; this game has {}", known.join(", "))
        })
    })?;
    let table = lua.create_table()?;
    for function in module.functions() {
        let module = module.clone();
        let name = function.name.clone();
        let ctx = ctx.clone();
        table.raw_set(
            function.name.as_str(),
            lua.create_function(move |lua, args: Variadic<Value>| {
                let _held = Held::enter(lua);
                let args = arguments(lua, &name, args, true)?;
                let mut requests = |request| answer(lua, &ctx, request).map_err(error_text);
                let result = module
                    .call(&name, args, Some(&mut requests))
                    .map_err(runtime)?;
                from_native(lua, &ctx, result)
            })?,
        )?;
    }
    for (function, async_name) in module.async_functions() {
        let module = module.clone();
        let name = function.name.clone();
        let ctx = ctx.clone();
        let shown = async_name.clone();
        let start = lua.create_function(move |lua, args: Variadic<Value>| {
            let args = arguments(lua, &shown, args, false)?;
            let call = ctx
                .world
                .borrow_mut()
                .call_native_async(module.clone(), name.clone(), args);
            Ok(start_call(&ctx, call, Shape::Plain))
        })?;
        table.raw_set(async_name.as_str(), yielding(lua, &async_name, start)?)?;
    }
    table.set_readonly(true);
    cache.raw_set(name, table.clone())?;
    Ok(Value::Table(table))
}

#[derive(Default)]
struct Handles {
    depth: usize,
    next: u64,
    values: HashMap<u64, Value>,
}

struct Held<'a>(&'a Lua);

impl<'a> Held<'a> {
    fn enter(lua: &'a Lua) -> Self {
        if lua.app_data_ref::<std::cell::RefCell<Handles>>().is_none() {
            lua.set_app_data(std::cell::RefCell::new(Handles::default()));
        }
        lua.app_data_ref::<std::cell::RefCell<Handles>>()
            .expect("just set")
            .borrow_mut()
            .depth += 1;
        Self(lua)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let Some(handles) = self.0.app_data_ref::<std::cell::RefCell<Handles>>() else {
            return;
        };
        let mut handles = handles.borrow_mut();
        handles.depth -= 1;
        if handles.depth == 0 {
            handles.values.clear();
        }
    }
}

fn hold(lua: &Lua, value: Value) -> Option<native::Handle> {
    let handles = lua.app_data_ref::<std::cell::RefCell<Handles>>()?;
    let mut handles = handles.borrow_mut();
    if handles.depth == 0 {
        return None;
    }
    handles.next += 1;
    let id = handles.next;
    handles.values.insert(id, value);
    Some(native::Handle(id))
}

fn held(lua: &Lua, handle: native::Handle) -> mlua::Result<Value> {
    lua.app_data_ref::<std::cell::RefCell<Handles>>()
        .and_then(|handles| handles.borrow().values.get(&handle.0).cloned())
        .ok_or_else(|| runtime("a handle from an earlier native call (handles last only for the call that made them)".into()))
}

#[derive(Clone, Copy)]
enum Frame {
    Position,
    Transform,
}

impl Frame {
    fn of(name: &str) -> Option<Self> {
        match name {
            "Position" => Some(Self::Position),
            "Transform" => Some(Self::Transform),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Position => "Position",
            Self::Transform => "Transform",
        }
    }

    fn get(self, ctx: &Ctx, target: &NativeValue) -> Option<mlua::Result<NativeValue>> {
        use crate::world_api::{Drawing, ObjectRef};
        let NativeValue::Instance(instance) = target else {
            return None;
        };
        let world = ctx.world.borrow();
        let drawing = || ctx.drawing.get();
        let object = ObjectRef::found(&world, instance.0, Drawing::Ask(&drawing))?;
        if let Err(error) = check_phase("Object", self.name(), Access::Read) {
            return Some(Err(error));
        }
        Some(Ok(match self {
            Self::Position => {
                NativeValue::Vector(native::Vector3::from_array(object.position().to_array()))
            }
            Self::Transform => {
                let frame = object.transform();
                NativeValue::Transform(native::Transform {
                    position: native::Vector3::from_array(frame.position.to_array()),
                    rotation: frame.rotation.to_array(),
                })
            }
        }))
    }

    fn set(self, ctx: &Ctx, target: &NativeValue, value: &NativeValue) -> Option<mlua::Result<()>> {
        use crate::world_api::ObjectMut;
        let NativeValue::Instance(instance) = target else {
            return None;
        };
        ctx.world.borrow().object(instance.0)?;
        if !matches!(
            (self, value),
            (Self::Position, NativeValue::Vector(_)) | (Self::Transform, NativeValue::Transform(_))
        ) {
            return None;
        }
        if let Err(error) = check_phase("Object", self.name(), Access::Write) {
            return Some(Err(error));
        }
        let mut world = ctx.world.borrow_mut();
        let mut object = ObjectMut::unchecked(&mut world, instance.0);
        let done = match (self, value) {
            (Self::Position, NativeValue::Vector(at)) => {
                object.set_position(glam::Vec3::from_array(at.to_array()))
            }
            (Self::Transform, NativeValue::Transform(frame)) => {
                let rotation = match unit_rotation(frame.rotation) {
                    Ok(rotation) => rotation,
                    Err(error) => return Some(Err(error)),
                };
                object.set_transform(crate::world_api::Transform::new(
                    glam::Vec3::from_array(frame.position.to_array()),
                    rotation,
                ))
            }
            _ => return None,
        };
        Some(done.map_err(|error| runtime(error.to_string())))
    }
}

fn unit_rotation(rotation: [f32; 4]) -> mlua::Result<glam::Quat> {
    let rotation = glam::Quat::from_array(rotation);
    if !rotation.is_finite() || (rotation.length() - 1.0).abs() > 1e-3 {
        return Err(runtime(
            "a Transform's rotation is not a unit quaternion".into(),
        ));
    }
    Ok(rotation.normalize())
}

fn error_text(error: mlua::Error) -> String {
    match error {
        mlua::Error::RuntimeError(text) => text,
        mlua::Error::CallbackError { cause, .. } => error_text((*cause).clone()),
        other => other.to_string(),
    }
}

fn answer(lua: &Lua, ctx: &Ctx, request: NativeValue) -> mlua::Result<NativeValue> {
    let NativeValue::Array(parts) = request else {
        return Err(runtime("a request is not an array".into()));
    };
    let mut parts = parts.into_iter();
    let operation = match parts.next() {
        Some(NativeValue::String(operation)) => String::from_utf8_lossy(&operation).into_owned(),
        _ => return Err(runtime("a request names no operation".into())),
    };
    let mut next = || parts.next().unwrap_or(NativeValue::Nil);
    let text = |value: NativeValue| match value {
        NativeValue::String(bytes) => {
            String::from_utf8(bytes).map_err(|_| runtime("a name is not UTF-8".into()))
        }
        _ => Err(runtime("expects a name".into())),
    };
    let back = |value: Value| to_native(lua, value, 0, true).map_err(runtime);
    let kept = |value: Value, as_handle: NativeValue| match as_handle {
        NativeValue::Bool(true) => hold(lua, value)
            .map(NativeValue::Handle)
            .ok_or_else(|| runtime("no native call is running".into())),
        _ => back(value),
    };
    let results = |values: MultiValue| -> mlua::Result<NativeValue> {
        values
            .into_iter()
            .map(|value| to_native(lua, value, 0, true).map_err(runtime))
            .collect::<mlua::Result<Vec<_>>>()
            .map(NativeValue::Array)
    };
    match operation.as_str() {
        "world" => Ok(NativeValue::Instance(native::Instance(
            ctx.world.borrow().world_root_id(),
        ))),
        "service" => {
            let name = text(next())?;
            let game: mlua::AnyUserData = lua.globals().get("game")?;
            back(game.call_method::<Value>("GetService", name)?)
        }
        "global" => {
            let value = lua.globals().get::<Value>(text(next())?)?;
            kept(value, next())
        }
        "get" => {
            let target = next();
            let name = text(next())?;
            let as_handle = next();
            if !matches!(as_handle, NativeValue::Bool(true))
                && let Some(answer) = Frame::of(&name).and_then(|frame| frame.get(ctx, &target))
            {
                return answer;
            }
            let value = index(&from_native(lua, ctx, target)?, name.as_str(), &name)?;
            kept(value, as_handle)
        }
        "set" => {
            let target = next();
            let name = text(next())?;
            let value = next();
            if let Some(done) = Frame::of(&name).and_then(|frame| frame.set(ctx, &target, &value)) {
                return done.map(|()| NativeValue::Nil);
            }
            let target = from_native(lua, ctx, target)?;
            assign(&target, name.as_str(), &name, from_native(lua, ctx, value)?)?;
            Ok(NativeValue::Nil)
        }
        "method" => {
            let target = from_native(lua, ctx, next())?;
            let name = text(next())?;
            let args = argument_list(lua, ctx, next())?;
            let values = match &target {
                Value::UserData(data) => data.call_method::<MultiValue>(&name, args)?,
                Value::Table(table) => table.call_method::<MultiValue>(&name, args)?,
                other => {
                    return Err(runtime(format!(
                        "{name}: a {} has no methods",
                        other.type_name()
                    )));
                }
            };
            results(values)
        }
        "call" => {
            let function = match from_native(lua, ctx, next())? {
                Value::Function(function) => function,
                other => {
                    return Err(runtime(format!(
                        "calls a {}, not a function",
                        other.type_name()
                    )));
                }
            };
            let args = argument_list(lua, ctx, next())?;
            results(function.call::<MultiValue>(args)?)
        }
        "get_many" => {
            let NativeValue::Array(targets) = next() else {
                return Err(runtime("get_many takes an array of instances".into()));
            };
            let name = text(next())?;
            let key = lua.create_string(&name)?;
            let frame = Frame::of(&name);
            let mut values = Vec::with_capacity(targets.len());
            for target in targets {
                if let Some(answer) = frame.and_then(|frame| frame.get(ctx, &target)) {
                    values.push(answer?);
                    continue;
                }
                values.push(back(index(&from_native(lua, ctx, target)?, &key, &name)?)?);
            }
            Ok(NativeValue::Array(values))
        }
        "set_many" => {
            let (NativeValue::Array(targets), name, NativeValue::Array(values)) =
                (next(), next(), next())
            else {
                return Err(runtime(
                    "set_many takes arrays of instances and values".into(),
                ));
            };
            let name = text(name)?;
            let key = lua.create_string(&name)?;
            let frame = Frame::of(&name);
            for (target, value) in targets.into_iter().zip(values) {
                if let Some(done) = frame.and_then(|frame| frame.set(ctx, &target, &value)) {
                    done?;
                    continue;
                }
                assign(
                    &from_native(lua, ctx, target)?,
                    &key,
                    &name,
                    from_native(lua, ctx, value)?,
                )?;
            }
            Ok(NativeValue::Nil)
        }
        other => Err(runtime(format!(
            "no request '{other}' (a newer module than this engine?)"
        ))),
    }
}

fn index(target: &Value, key: impl mlua::IntoLua, name: &str) -> mlua::Result<Value> {
    match target {
        Value::UserData(data) => data.get(key),
        Value::Table(table) => table.get(key),
        Value::Nil => Err(runtime(format!(
            "{name}: the target is nil (a destroyed instance?)"
        ))),
        other => Err(runtime(format!(
            "{name}: a {} has no members",
            other.type_name()
        ))),
    }
}

fn assign(target: &Value, key: impl mlua::IntoLua, name: &str, value: Value) -> mlua::Result<()> {
    match target {
        Value::UserData(data) => data.set(key, value),
        Value::Table(table) => table.set(key, value),
        Value::Nil => Err(runtime(format!(
            "{name}: the target is nil (a destroyed instance?)"
        ))),
        other => Err(runtime(format!(
            "{name}: a {} has no members",
            other.type_name()
        ))),
    }
}

fn argument_list(lua: &Lua, ctx: &Ctx, value: NativeValue) -> mlua::Result<MultiValue> {
    match value {
        NativeValue::Array(items) => items
            .into_iter()
            .map(|item| from_native(lua, ctx, item))
            .collect(),
        NativeValue::Nil => Ok(MultiValue::new()),
        _ => Err(runtime("arguments are an array".into())),
    }
}

fn arguments(
    lua: &Lua,
    function: &str,
    args: Variadic<Value>,
    handles: bool,
) -> mlua::Result<Vec<NativeValue>> {
    args.into_iter()
        .enumerate()
        .map(|(index, value)| {
            to_native(lua, value, 0, handles)
                .map_err(|error| runtime(format!("{function}: argument {} {error}", index + 1)))
        })
        .collect()
}

fn to_native(lua: &Lua, value: Value, depth: usize, handles: bool) -> Result<NativeValue, String> {
    if depth > MAX_DEPTH {
        return Err(format!("nests tables deeper than {MAX_DEPTH}"));
    }
    Ok(match value {
        Value::Nil => NativeValue::Nil,
        Value::Boolean(flag) => NativeValue::Bool(flag),
        Value::Integer(number) => NativeValue::Number(number as f64),
        Value::Number(number) => NativeValue::Number(number),
        Value::Vector(vector) => {
            NativeValue::Vector(native::Vector3::new(vector.x(), vector.y(), vector.z()))
        }
        Value::String(text) => NativeValue::String(text.as_bytes().to_vec()),
        Value::Buffer(buffer) => NativeValue::Buffer(buffer.to_vec()),
        Value::Table(table) => {
            let length = table.raw_len();
            let mut items = Vec::new();
            let mut entries = BTreeMap::new();
            for pair in table.pairs::<Value, Value>() {
                let (key, item) = pair.map_err(|error| error.to_string())?;
                match key {
                    Value::String(key) => {
                        let key = key
                            .to_str()
                            .map_err(|_| "has a key that is not UTF-8".to_owned())?
                            .to_string();
                        entries.insert(key, to_native(lua, item, depth + 1, handles)?);
                    }
                    Value::Integer(_) | Value::Number(_) => items.push(item),
                    other => {
                        return Err(format!(
                            "has a {} key: native code takes 1..n or string keys",
                            other.type_name()
                        ));
                    }
                }
            }
            if !items.is_empty() && !entries.is_empty() {
                return Err("mixes 1..n and string keys".into());
            }
            if items.is_empty() {
                NativeValue::Map(entries)
            } else {
                if items.len() != length {
                    return Err("has holes or keys outside 1..n".into());
                }
                let mut array = Vec::with_capacity(length);
                for index in 1..=length {
                    let item: Value = table.raw_get(index).map_err(|error| error.to_string())?;
                    array.push(to_native(lua, item, depth + 1, handles)?);
                }
                drop(items);
                NativeValue::Array(array)
            }
        }
        Value::UserData(data) => {
            if let Ok(frame) = data.borrow::<LuaTransform>() {
                return Ok(NativeValue::Transform(native::Transform {
                    position: native::Vector3::from_array(frame.position.to_array()),
                    rotation: frame.rotation.to_array(),
                }));
            }
            if let Ok(color) = data.borrow::<LuaColor>() {
                let [r, g, b] = color.0;
                return Ok(NativeValue::Color(native::Color { r, g, b }));
            }
            let value = Value::UserData(data);
            match instance_ref(&value) {
                InstanceRef::Id(id) => NativeValue::Instance(native::Instance(id)),
                InstanceRef::Missing(why) => return Err(why),
                InstanceRef::Other => other_value(lua, value, handles)?,
            }
        }
        other => other_value(lua, other, handles)?,
    })
}

fn other_value(lua: &Lua, value: Value, handles: bool) -> Result<NativeValue, String> {
    let kind = value.type_name();
    if handles && let Some(handle) = hold(lua, value) {
        return Ok(NativeValue::Handle(handle));
    }
    Err(format!(
        "is a {kind}: an …Async call takes nil, booleans, numbers, strings, buffers, tables, vectors, Transforms, Color3s and instances"
    ))
}

pub(crate) fn from_native(lua: &Lua, ctx: &Ctx, value: NativeValue) -> mlua::Result<Value> {
    Ok(match value {
        NativeValue::Nil => Value::Nil,
        NativeValue::Bool(flag) => Value::Boolean(flag),
        NativeValue::Number(number) => Value::Number(number),
        NativeValue::String(bytes) => Value::String(lua.create_string(&bytes)?),
        NativeValue::Buffer(bytes) => Value::Buffer(lua.create_buffer(bytes)?),
        NativeValue::Array(items) => {
            let table = lua.create_table_with_capacity(items.len(), 0)?;
            for item in items {
                table.raw_push(from_native(lua, ctx, item)?)?;
            }
            Value::Table(table)
        }
        NativeValue::Map(entries) => {
            let table = lua.create_table_with_capacity(0, entries.len())?;
            for (key, item) in entries {
                table.raw_set(key, from_native(lua, ctx, item)?)?;
            }
            Value::Table(table)
        }
        NativeValue::Vector(vector) => {
            Value::Vector(mlua::Vector::new(vector.x, vector.y, vector.z))
        }
        NativeValue::Transform(frame) => LuaTransform {
            position: glam::Vec3::from_array(frame.position.to_array()),
            rotation: unit_rotation(frame.rotation)?,
            ..LuaTransform::IDENTITY
        }
        .into_lua(lua)?,
        NativeValue::Color(color) => LuaColor([color.r, color.g, color.b]).into_lua(lua)?,
        NativeValue::Instance(instance) => {
            if ctx.world.borrow().node(instance.0).is_none() {
                Value::Nil
            } else {
                instance_value(lua, ctx, instance.0)?
            }
        }
        NativeValue::Handle(handle) => held(lua, handle)?,
    })
}
