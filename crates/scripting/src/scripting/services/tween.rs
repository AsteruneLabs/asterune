use glam::Vec3;
use mlua::{IntoLua, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::reflection::UDimValue;
use crate::scripting;
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::services::types::{LuaTween, TweenLease};
use crate::scripting::signals::{LuaSignal, new_hub};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::LuaUDim2;
use crate::scripting::values::identity::LuaEnumItem;
use crate::world::tweens::{PlaybackState, TweenGoal, TweenInfo, TweenValue, read_tween_property};

fn goal_tween_value(name: &str, value: &Value) -> mlua::Result<TweenValue> {
    match name {
        "Transparency"
        | "BackgroundTransparency"
        | "TextTransparency"
        | "ImageTransparency"
        | "TextStrokeTransparency"
        | "Rotation"
        | "Opacity"
        | "CornerRadius" => match value {
            Value::Number(v) => Ok(TweenValue::Number(*v as f32)),
            Value::Integer(v) => Ok(TweenValue::Number(*v as f32)),
            _ => Err(mlua::Error::runtime("Transparency tween expects a number")),
        },
        "Position" | "Size" => match value {
            Value::Vector(vector) => Ok(TweenValue::Vec3(glam::Vec3::new(
                vector.x(),
                vector.y(),
                vector.z(),
            ))),
            Value::UserData(data) => {
                if let Ok(v) = data.borrow::<LuaUDim2>() {
                    Ok(TweenValue::UDim2([
                        UDimValue {
                            scale: v.x.scale,
                            offset: v.x.offset,
                        },
                        UDimValue {
                            scale: v.y.scale,
                            offset: v.y.offset,
                        },
                    ]))
                } else {
                    Err(mlua::Error::runtime(format!(
                        "{name} tween expects Vector3 or UDim2"
                    )))
                }
            }
            _ => Err(mlua::Error::runtime(format!(
                "{name} tween expects Vector3 or UDim2"
            ))),
        },
        "BackgroundColor" | "BorderColor" | "TextColor" | "ImageColor" | "TextStrokeColor" => {
            match value {
                Value::UserData(data) => Ok(TweenValue::Color(data.borrow::<LuaColor>()?.0)),
                _ => Err(mlua::Error::runtime(format!("{name} tween expects Color"))),
            }
        }
        _ => Err(mlua::Error::runtime(format!(
            "{name} is not supported by Tweens"
        ))),
    }
}

fn tween_value_of(value: &Value) -> Option<TweenValue> {
    use crate::scripting::values::dimensions::{LuaUDim, LuaVec2};
    use crate::scripting::values::transform::LuaTransform;
    match value {
        Value::Number(v) => Some(TweenValue::Number(*v as f32)),
        Value::Integer(v) => Some(TweenValue::Number(*v as f32)),
        Value::Vector(v) => Some(TweenValue::Vec3(Vec3::new(v.x(), v.y(), v.z()))),
        Value::UserData(data) => {
            if let Ok(color) = data.borrow::<LuaColor>() {
                Some(TweenValue::Color(color.0))
            } else if let Ok(frame) = data.borrow::<LuaTransform>() {
                Some(TweenValue::Transform(frame.position, frame.rotation))
            } else if let Ok(v) = data.borrow::<LuaVec2>() {
                Some(TweenValue::Vec2(v.0))
            } else if let Ok(v) = data.borrow::<LuaUDim2>() {
                Some(TweenValue::UDim2([
                    UDimValue {
                        scale: v.x.scale,
                        offset: v.x.offset,
                    },
                    UDimValue {
                        scale: v.y.scale,
                        offset: v.y.offset,
                    },
                ]))
            } else if let Ok(v) = data.borrow::<LuaUDim>() {
                Some(TweenValue::UDim(UDimValue {
                    scale: v.scale,
                    offset: v.offset,
                }))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn tween_value_to_lua(lua: &mlua::Lua, value: TweenValue) -> mlua::Result<Value> {
    use crate::scripting::values::dimensions::{LuaUDim, LuaVec2};
    use crate::scripting::values::transform::LuaTransform;
    Ok(match value {
        TweenValue::Number(v) => Value::Number(f64::from(v)),
        TweenValue::Vec3(v) => Value::Vector(mlua::Vector::new(v.x, v.y, v.z)),
        TweenValue::Color(c) => lua.create_userdata(LuaColor(c))?.into_lua(lua)?,
        TweenValue::Vec2(v) => lua.create_userdata(LuaVec2(v))?.into_lua(lua)?,
        TweenValue::UDim(u) => lua
            .create_userdata(LuaUDim {
                scale: u.scale,
                offset: u.offset,
            })?
            .into_lua(lua)?,
        TweenValue::UDim2(u) => lua
            .create_userdata(LuaUDim2 {
                x: crate::scripting::values::dimensions::LuaUDim {
                    scale: u[0].scale,
                    offset: u[0].offset,
                },
                y: crate::scripting::values::dimensions::LuaUDim {
                    scale: u[1].scale,
                    offset: u[1].offset,
                },
            })?
            .into_lua(lua)?,
        TweenValue::Transform(position, rotation) => lua
            .create_userdata(LuaTransform {
                position,
                rotation,
                ..LuaTransform::IDENTITY
            })?
            .into_lua(lua)?,
    })
}

fn property_accessors(lua: &mlua::Lua) -> mlua::Result<(mlua::Function, mlua::Function)> {
    const KEY: &str = "asterune_tween_accessors";
    if let Ok(table) = lua.named_registry_value::<mlua::Table>(KEY) {
        return Ok((table.get(1)?, table.get(2)?));
    }
    let table: mlua::Table = lua
        .load("return { function(o, k) return o[k] end, function(o, k, v) o[k] = v end }")
        .set_name("tween_accessors")
        .eval()?;
    lua.set_named_registry_value(KEY, table.clone())?;
    Ok((table.get(1)?, table.get(2)?))
}

pub(crate) fn builtin_target(
    target: &Value,
) -> Option<(InstanceId, crate::instance::object::ComponentKind, u64)> {
    let Value::UserData(data) = target else {
        return None;
    };
    let handle = data
        .borrow::<crate::scripting::objects::builtin::LuaBuiltinHandle>()
        .ok()?;
    Some((handle.id, handle.kind, handle.stamp))
}

fn tween_holder<'n>(
    lua: &mlua::Lua,
    ctx: &Ctx,
    id: InstanceId,
    name: &'n str,
) -> mlua::Result<(Value, &'n str)> {
    if let Some((kind, field)) = name.split_once('.')
        && let Some(kind) = crate::instance::object::ComponentKind::from_name(kind)
    {
        let handle = crate::scripting::objects::builtin::builtin_value(lua, ctx, id, kind)?;
        if handle.is_nil() {
            return Err(mlua::Error::runtime(format!(
                "{name}: the Object has no {}",
                kind.name()
            )));
        }
        return Ok((handle, field));
    }
    Ok((scripting::instance_value(lua, ctx, id)?, name))
}

fn generic_tween_values(
    lua: &mlua::Lua,
    ctx: &Ctx,
    id: InstanceId,
    name: &str,
    goal: &Value,
) -> mlua::Result<(TweenValue, TweenValue)> {
    let (holder, key) = tween_holder(lua, ctx, id, name)?;
    let (get, _) = property_accessors(lua)?;
    let current: Value = get.call((holder, key))?;
    let start = tween_value_of(&current).ok_or_else(|| {
        mlua::Error::runtime(format!(
            "{name} is not a tweenable property ({} cannot be tweened)",
            current.type_name()
        ))
    })?;
    let goal = tween_value_of(goal)
        .filter(|goal| std::mem::discriminant(goal) == std::mem::discriminant(&start))
        .ok_or_else(|| {
            mlua::Error::runtime(format!(
                "{name} tween goal must be the same type as the property"
            ))
        })?;
    Ok((start, goal))
}

impl ScriptHost {
    fn write_generic_tweens(&self, writes: Vec<(InstanceId, String, TweenValue)>) {
        if writes.is_empty() {
            return;
        }
        let Ok((_, set)) = property_accessors(&self.lua) else {
            return;
        };
        for (id, name, value) in writes {
            let Ok((holder, key)) = tween_holder(&self.lua, &self.ctx, id, &name) else {
                continue;
            };
            let Ok(value) = tween_value_to_lua(&self.lua, value) else {
                continue;
            };
            let _ = set.call::<()>((holder, key, value));
        }
    }

    pub(crate) fn step_tweens(&self, dt: f32) {
        let writes = {
            let mut world = self.ctx.world.borrow_mut();
            world.step_tweens(dt);
            world.take_generic_tween_writes()
        };
        self.write_generic_tweens(writes);
        self.dispatch_tween_events();
    }

    fn dispatch_tween_events(&self) {
        let events: Vec<crate::world::tweens::TweenEvent> = {
            let world = self.ctx.world.borrow();
            let log = world.tween_events();
            let events = log.since(self.ctx.tween_cursor.get()).copied().collect();
            self.ctx.tween_cursor.set(log.end());
            events
        };
        for event in events {
            let hub = self.ctx.tween_hubs.borrow().get(&event.tween).cloned();
            let Some(hub) = hub else { continue };
            let Ok(state) = (LuaEnumItem {
                enum_type: "PlaybackState",
                name: event.state.enum_name(),
                value: event.state.enum_value(),
            })
            .into_lua(&self.lua) else {
                continue;
            };
            self.fire(&hub, &[state]);
        }
        let world = self.ctx.world.borrow();
        self.ctx
            .tween_hubs
            .borrow_mut()
            .retain(|id, _| world.tween_state(*id).is_some());
    }
}

impl UserData for LuaTween {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Tween");
        fields.add_field_method_get("Completed", |_, this| {
            Ok(LuaSignal {
                hub: this.completed.clone(),
            })
        });
        fields.add_field_method_get("PlaybackState", |_, this| {
            let state = this
                .ctx
                .world
                .borrow()
                .tween_state(this.id)
                .unwrap_or(PlaybackState::Cancelled);
            Ok(LuaEnumItem {
                enum_type: "PlaybackState",
                name: state.enum_name(),
                value: state.enum_value(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Play", |lua, this, ()| {
            let resumes = {
                let world = this.ctx.world.borrow();
                world.tween_is_active(this.id)
                    && matches!(
                        world.tween_state(this.id),
                        Some(
                            PlaybackState::Paused | PlaybackState::Playing | PlaybackState::Delayed
                        )
                    )
            };
            let mut more = Vec::new();
            if !resumes {
                for (name, goal) in &this.properties {
                    let (start, goal) =
                        generic_tween_values(lua, &this.ctx, this.target, name, goal)?;
                    more.push(TweenGoal {
                        name: name.clone(),
                        start,
                        goal,
                        generic: true,
                    });
                }
            }
            this.ctx
                .world
                .borrow_mut()
                .play_planned_tween(this.id, more)
                .map_err(mlua::Error::runtime)
        });
        methods.add_method("Pause", |_, this, ()| {
            this.ctx.world.borrow_mut().pause_tween(this.id);
            Ok(())
        });
        methods.add_method("Cancel", |_, this, ()| {
            this.ctx.world.borrow_mut().cancel_tween(this.id);
            Ok(())
        });
    }
}

pub(crate) fn tween_info(info: &crate::scripting::values::sequences::LuaTweenInfo) -> TweenInfo {
    TweenInfo {
        time: info.time.max(0.0),
        style: info.easing_style.name,
        direction: info.easing_direction.name,
        repeat_count: info.repeat_count,
        reverses: info.reverses,
        delay: info.delay_time,
    }
}

pub(crate) fn split_goals(
    ctx: &Ctx,
    target: InstanceId,
    properties: Vec<(String, Value)>,
) -> (Vec<(String, TweenValue)>, Vec<(String, Value)>) {
    let world = ctx.world.borrow();
    let mut direct = Vec::new();
    let mut astra = Vec::new();
    for (name, value) in properties {
        match goal_tween_value(&name, &value)
            .ok()
            .or_else(|| tween_value_of(&value))
        {
            Some(goal)
                if read_tween_property(&world, target, &name)
                    .is_ok_and(|start| start.same_kind(&goal)) =>
            {
                direct.push((name, goal));
            }
            _ => astra.push((name, value)),
        }
    }
    (direct, astra)
}

pub(crate) fn lua_tween(
    ctx: &Ctx,
    id: crate::world::tweens::TweenId,
    target: InstanceId,
    properties: Vec<(String, Value)>,
) -> LuaTween {
    let queue = ctx.world.borrow().tween_release_queue();
    let completed = new_hub();
    ctx.tween_hubs.borrow_mut().insert(id, completed.clone());
    LuaTween {
        ctx: ctx.clone(),
        id,
        target,
        properties,
        completed,
        _lease: std::sync::Arc::new(TweenLease { id, queue }),
    }
}
