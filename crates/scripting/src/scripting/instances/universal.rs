use glam::{Quat, Vec2, Vec3};
use mlua::{IntoLua, Lua, MetaMethod, UserDataFields, UserDataMethods, Value};

use crate::instance::{ClassId, InstanceId};
use crate::reflection::{TransformValue, UDimValue, Variant};
use crate::scripting::characters::player::LuaPlayer;
use crate::scripting::components::api;
use crate::scripting::context::{Ctx, KeyedSignal};
use crate::scripting::instances::tree::{
    LuaTreeInstance, instance_hub, instance_value, parent_id, property_or_child,
    tree_instance_reference,
};
use crate::scripting::objects::object::LuaObject;
use crate::scripting::services::game::LuaGame;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::services::players::LuaPlayers;
use crate::scripting::services::runtime::LuaTime;
use crate::scripting::services::sound::LuaAudio;
use crate::scripting::services::world::LuaWorld;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use crate::scripting::values::sequences::{
    LuaColorSequence, LuaColorSequenceKeypoint, LuaNumberRange, LuaNumberSequence,
    LuaNumberSequenceKeypoint,
};
use crate::scripting::values::spatial::{LuaRegion3, LuaVec3};
use crate::scripting::values::transform::LuaTransform;

pub(crate) trait InstanceHandle: Sized + 'static {
    fn handle_ctx(&self) -> &Ctx;
    fn handle_id(&self) -> mlua::Result<InstanceId>;
    #[inline(always)]
    fn handle_attached(&self, _member: &str) -> mlua::Result<()> {
        Ok(())
    }
}

pub(crate) fn component_attached(
    ctx: &Ctx,
    id: InstanceId,
    kind: crate::instance::object::ComponentKind,
    stamp: u64,
    member: &str,
) -> mlua::Result<()> {
    if matches!(member, "Object" | "Kind") {
        return Ok(());
    }
    if ctx.world.borrow().instances().builtin_stamp(id, kind) == Some(stamp) {
        return Ok(());
    }
    Err(mlua::Error::runtime(format!(
        "this {} was removed from its Object",
        kind.name()
    )))
}

impl InstanceHandle for LuaTreeInstance {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        Ok(self.id)
    }
}

impl InstanceHandle for LuaObject {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        Ok(self.id)
    }
}

impl InstanceHandle for LuaWorld {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        Ok(self.ctx.world.borrow().world_root_id())
    }
}

impl InstanceHandle for LuaPlayers {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        self.ctx
            .world
            .borrow()
            .data_model
            .get_service(ClassId::Players)
            .ok_or_else(|| mlua::Error::runtime("the Players service is not in this DataModel"))
    }
}

impl InstanceHandle for LuaPlayer {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        self.ctx
            .world
            .borrow()
            .data_model
            .player_instance(self.player_id)
            .ok_or_else(|| mlua::Error::runtime("the Player has left"))
    }
}

impl InstanceHandle for LuaGame {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        Ok(self.ctx.world.borrow().data_model.root)
    }
}

impl InstanceHandle for LuaAudio {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        self.ctx
            .world
            .borrow()
            .data_model
            .get_service(ClassId::Audio)
            .ok_or_else(|| mlua::Error::runtime("the Audio is not in this DataModel"))
    }
}

impl InstanceHandle for LuaServiceObject {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        Ok(self.id)
    }
}

impl InstanceHandle for LuaTime {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        self.ctx
            .world
            .borrow()
            .data_model
            .get_service(ClassId::Time)
            .ok_or_else(|| mlua::Error::runtime("Time is not in this DataModel"))
    }
}

pub(crate) fn variant_from_lua(name: &str, value: Value) -> mlua::Result<Variant> {
    Ok(match value {
        Value::Nil => Variant::Nil,
        Value::Boolean(value) => Variant::Bool(value),
        Value::Integer(value) => Variant::Int(i64::from(value)),
        Value::Number(value) => Variant::Float(value),
        Value::String(value) => Variant::String(value.to_str()?.to_owned()),
        Value::Vector(vector) => Variant::Vector3([vector.x(), vector.y(), vector.z()]),
        Value::UserData(ref data) => {
            if let Ok(value) = data.borrow::<LuaVec2>() {
                Variant::Vector2([value.0.x, value.0.y])
            } else if let Ok(value) = data.borrow::<LuaColor>() {
                Variant::Color(value.0)
            } else if let Ok(value) = data.borrow::<LuaTransform>() {
                Variant::Transform(TransformValue {
                    position: value.position.to_array(),
                    rotation: value.rotation.to_array(),
                })
            } else if let Ok(value) = data.borrow::<LuaUDim>() {
                Variant::UDim(UDimValue {
                    scale: value.scale,
                    offset: value.offset,
                })
            } else if let Ok(value) = data.borrow::<LuaUDim2>() {
                Variant::UDim2([
                    UDimValue {
                        scale: value.x.scale,
                        offset: value.x.offset,
                    },
                    UDimValue {
                        scale: value.y.scale,
                        offset: value.y.offset,
                    },
                ])
            } else if let Ok(value) = data.borrow::<LuaNumberRange>() {
                Variant::NumberRange([value.min, value.max])
            } else if let Ok(value) = data.borrow::<LuaNumberSequence>() {
                Variant::NumberSequence(
                    value
                        .keypoints
                        .iter()
                        .map(|key| (key.time, key.value, key.envelope))
                        .collect(),
                )
            } else if let Ok(value) = data.borrow::<LuaColorSequence>() {
                Variant::ColorSequence(
                    value
                        .keypoints
                        .iter()
                        .map(|key| (key.time, key.value))
                        .collect(),
                )
            } else if let Ok(value) = data.borrow::<LuaRegion3>() {
                Variant::Array(vec![
                    Variant::Vector3(value.min.to_array()),
                    Variant::Vector3(value.max.to_array()),
                ])
            } else if let Ok(target) = tree_instance_reference(value.clone()) {
                Variant::Instance(target)
            } else {
                return Err(attribute_type_error(name));
            }
        }
        _ => return Err(attribute_type_error(name)),
    })
}

fn attribute_type_error(name: &str) -> mlua::Error {
    mlua::Error::runtime(format!(
        "attribute '{name}' must be nil, a boolean, a number, a string, or one of \
         Vector2, Vector3, Color, Transform, UDim, UDim2, NumberRange, \
         NumberSequence, ColorSequence, Region3 or an Instance"
    ))
}

pub(crate) fn attribute_value(lua: &Lua, ctx: &Ctx, value: &Variant) -> mlua::Result<Value> {
    match value {
        Variant::Instance(Some(id)) if ctx.world.borrow().node(*id).is_some() => {
            instance_value(lua, ctx, *id)
        }
        Variant::Instance(_) => Ok(Value::Nil),
        other => attribute_to_lua(lua, other),
    }
}

pub(crate) fn attribute_to_lua(lua: &Lua, value: &Variant) -> mlua::Result<Value> {
    Ok(match value {
        Variant::Nil => Value::Nil,
        Variant::Bool(value) => Value::Boolean(*value),
        Variant::Int(value) => match i32::try_from(*value) {
            Ok(value) => Value::Integer(value),
            Err(_) => Value::Number(*value as f64),
        },
        Variant::Float(value) => Value::Number(*value),
        Variant::String(value) | Variant::ContentId(value) => {
            Value::String(lua.create_string(value)?)
        }
        Variant::Vector2(value) => LuaVec2(Vec2::from_array(*value)).into_lua(lua)?,
        Variant::Vector3(value) => LuaVec3(Vec3::from_array(*value)).into_lua(lua)?,
        Variant::Color(value) => LuaColor(*value).into_lua(lua)?,
        Variant::Transform(value) => LuaTransform {
            position: Vec3::from_array(value.position),
            rotation: Quat::from_array(value.rotation),
            ..LuaTransform::IDENTITY
        }
        .into_lua(lua)?,
        Variant::UDim(value) => LuaUDim {
            scale: value.scale,
            offset: value.offset,
        }
        .into_lua(lua)?,
        Variant::UDim2(value) => LuaUDim2 {
            x: LuaUDim {
                scale: value[0].scale,
                offset: value[0].offset,
            },
            y: LuaUDim {
                scale: value[1].scale,
                offset: value[1].offset,
            },
        }
        .into_lua(lua)?,
        Variant::NumberRange(value) => LuaNumberRange {
            min: value[0],
            max: value[1],
        }
        .into_lua(lua)?,
        Variant::NumberSequence(keys) => LuaNumberSequence {
            keypoints: keys
                .iter()
                .map(|(time, value, envelope)| LuaNumberSequenceKeypoint {
                    time: *time,
                    value: *value,
                    envelope: *envelope,
                })
                .collect(),
        }
        .into_lua(lua)?,
        Variant::ColorSequence(keys) => LuaColorSequence {
            keypoints: keys
                .iter()
                .map(|(time, value)| LuaColorSequenceKeypoint {
                    time: *time,
                    value: *value,
                    envelope: 0.0,
                })
                .collect(),
        }
        .into_lua(lua)?,
        Variant::Array(values) => match values.as_slice() {
            [Variant::Vector3(min), Variant::Vector3(max)] => LuaRegion3 {
                min: Vec3::from_array(*min),
                max: Vec3::from_array(*max),
            }
            .into_lua(lua)?,
            _ => Value::Nil,
        },
        _ => Value::Nil,
    })
}

pub(crate) fn add_universal_instance_fields<T: InstanceHandle, F: UserDataFields<T>>(
    fields: &mut F,
) {
    use crate::world_api::{InstanceMut, InstanceRef};
    fields.add_meta_field("__type", "Instance");
    crate::world_api::instance_identity!(astra_instance_field, fields);
    crate::world_api::instance_queries!(astra_instance_field, fields);
    crate::world_api::instance_signals!(astra_instance_field, fields);
}

macro_rules! astra_instance_field {
    ($fields:ident; method $($rest:tt)*) => {};
    ($fields:ident; method_read $($rest:tt)*) => {};
    ($fields:ident; property "Parent", $get:path, $set:path) => {
        astra_instance_field!(@get $fields, "Parent", $get);
        $fields.add_field_method_set("Parent", |_, this, value: Value| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            let parent = parent_id(ctx, &value)?;
            let mut world = ctx.world.borrow_mut();
            let scene = world.scene_id();
            $set(
                &mut InstanceMut::unchecked(&mut world, id),
                parent.map(|parent| crate::world_api::Handle::new(scene, parent)),
            )
            .map_err(|error| crate::scripting::view_members::refused("Parent", error))
        });
    };
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        astra_instance_field!(@get $fields, $name, $get);
        $fields.add_field_method_set($name, |_, this, value| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            let value = crate::scripting::values::AstraIn::from_astra_in(value, ctx)?;
            let mut world = ctx.world.borrow_mut();
            $set(&mut InstanceMut::unchecked(&mut world, id), value)
                .map_err(|error| crate::scripting::view_members::refused($name, error))
        });
    };
    ($fields:ident; property_read $name:literal, $get:path) => {
        astra_instance_field!(@get $fields, $name, $get);
    };
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, |_, this| {
            Ok(LuaSignal {
                hub: instance_hub(this.handle_ctx(), this.handle_id()?, $name),
            })
        });
    };
    (@get $fields:ident, $name:literal, $get:path) => {
        $fields.add_field_method_get($name, |lua, this| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            let value = {
                let world = ctx.world.borrow();
                let view = InstanceRef::of(&world, id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, ctx)
        });
    };
}
use astra_instance_field;

macro_rules! astra_instance_method {
    ($methods:ident; property $($rest:tt)*) => {};
    ($methods:ident; property_read $($rest:tt)*) => {};
    ($methods:ident; event $($rest:tt)*) => {};
    ($methods:ident; method "SetAttribute", $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method("SetAttribute", |lua, this, (name, value): (String, Value)| {
            let value = variant_from_lua(&name, value)?;
            astra_instance_method!(@call lua, this, "SetAttribute", $call, (name, value), $ret)
        });
    };
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, this.handle_ctx())?;
            astra_instance_method!(@call lua, this, $name, $call, args, $ret)
        });
    };
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let ctx = this.handle_ctx();
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, ctx)?;
            let id = this.handle_id()?;
            let call: fn(&mut InstanceRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = ctx.world.borrow();
                let mut view = InstanceRef::of(&world, id)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
                call(&mut view, args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, ctx)
        });
    };
    (@call $lua:ident, $this:ident, $name:literal, $call:expr, $args:expr, $ret:ty) => {{
        let ctx = $this.handle_ctx();
        let id = $this.handle_id()?;
        let call: fn(&mut InstanceMut<'_>, _) -> Result<$ret, crate::world_api::WorldError> = $call;
        let returned: $ret = {
            let mut world = ctx.world.borrow_mut();
            call(&mut InstanceMut::unchecked(&mut world, id), $args)
                .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
        };
        crate::scripting::values::AstraReturn::to_astra_return(returned, $lua, ctx)
    }};
}

pub(crate) fn add_universal_instance_methods<T: InstanceHandle, M: UserDataMethods<T>>(
    methods: &mut M,
) {
    use crate::world_api::{InstanceMut, InstanceRef};
    add_execution_group_lookup(methods);
    crate::world_api::instance_queries!(astra_instance_method, methods);
    crate::world_api::instance_edits!(astra_instance_method, methods);
    methods.add_method("GetAttributeChangedSignal", |_, this, name: String| {
        Ok(LuaSignal {
            hub: keyed_instance_hub(
                this.handle_ctx(),
                this.handle_id()?,
                KeyedSignal::Attribute,
                name,
            ),
        })
    });
    methods.add_method("GetPropertyChangedSignal", |_, this, property: String| {
        Ok(LuaSignal {
            hub: keyed_instance_hub(
                this.handle_ctx(),
                this.handle_id()?,
                KeyedSignal::Property,
                property,
            ),
        })
    });

    api::add_component_methods::<T, M>(methods);

    methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
        if key == "WaitForChild" {
            return lua.named_registry_value::<Value>("asterune_wait_for_child");
        }
        let ctx = this.handle_ctx();
        let id = this.handle_id()?;
        if key == "Invoke"
            && ctx.world.borrow().node(id).map(|node| node.class) == Some(ClassId::BindableFunction)
        {
            return lua.named_registry_value::<Value>("asterune_bindable_invoke");
        }
        let child = ctx
            .world
            .borrow()
            .instances()
            .find_first_child(id, &key, false);
        match child {
            Some(child) => instance_value(lua, ctx, child),
            None => property_or_child(lua, ctx, id, &key),
        }
    });
}

fn add_execution_group_lookup<T: InstanceHandle, M: UserDataMethods<T>>(methods: &mut M) {
    methods.add_method("GetExecutionGroup", |lua, this, ()| {
        let ctx = this.handle_ctx();
        match ctx.owning_group(this.handle_id()?) {
            Some(group) => instance_value(lua, ctx, group),
            None => Ok(Value::Nil),
        }
    });
}

pub(crate) fn keyed_instance_hub(ctx: &Ctx, id: InstanceId, kind: KeyedSignal, key: String) -> Hub {
    ctx.note_scripted(id);
    (ctx.keyed_instance_events
        .borrow_mut()
        .entry((id, kind))
        .or_default()
        .entry(key)
        .or_insert_with(new_hub))
    .clone()
}

impl crate::scripting::values::AstraIn for Option<crate::world_api::DestroyOptions> {
    type AstraIn = Option<mlua::Table>;

    fn from_astra_in(
        options: Option<mlua::Table>,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        let Some(options) = options else {
            return Ok(None);
        };
        let after = options.get::<Option<f64>>("After")?;
        Ok(Some(crate::world_api::DestroyOptions { after }))
    }
}
