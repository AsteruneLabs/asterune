use std::collections::HashMap;

use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scene::live::{SceneEventKind, SceneHandle, SceneState};
use crate::scripting::context::Ctx;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::session::PlaceDescriptor;

pub(crate) type SceneSignals = HashMap<(u32, &'static str), Hub>;

#[derive(Clone)]
pub(crate) struct LuaScene {
    pub(crate) ctx: Ctx,
    pub(crate) info: PlaceDescriptor,
}

impl LuaScene {
    pub(crate) fn new(ctx: &Ctx, info: PlaceDescriptor) -> Self {
        Self {
            ctx: ctx.clone(),
            info,
        }
    }
}

fn string_list(lua: &Lua, items: &[String]) -> mlua::Result<Value> {
    let table = lua.create_table()?;
    for item in items {
        table.push(item.clone())?;
    }
    table.set_readonly(true);
    Ok(Value::Table(table))
}

#[derive(Default)]
pub(crate) struct Placement {
    pub(crate) parent: Option<crate::instance::InstanceId>,
    pub(crate) pose: Option<(glam::Vec3, glam::Quat)>,
    pub(crate) players: Option<std::collections::BTreeSet<i64>>,
    pub(crate) entry: Option<String>,
    pub(crate) additive: Option<bool>,
}

pub(crate) fn placement(
    ctx: &Ctx,
    options: Option<Value>,
    member: &str,
) -> mlua::Result<Placement> {
    use crate::scripting::instances::tree::{InstanceRef, instance_ref};
    let mut out = Placement::default();
    let table = match options {
        None | Some(Value::Nil) => return Ok(out),
        Some(Value::Table(table)) => table,
        Some(_) => {
            return Err(mlua::Error::runtime(format!(
                "{member} takes its options as a table"
            )));
        }
    };
    for pair in table.pairs::<String, Value>() {
        let (key, value) = pair?;
        match key.as_str() {
            "Parent" => match instance_ref(&value) {
                InstanceRef::Id(id) => out.parent = Some(id),
                InstanceRef::Missing(why) => return Err(mlua::Error::runtime(why)),
                InstanceRef::Other => {
                    return Err(mlua::Error::runtime(format!(
                        "{member}: Parent is an Instance"
                    )));
                }
            },
            "Pose" => {
                let Value::UserData(data) = &value else {
                    return Err(mlua::Error::runtime(format!(
                        "{member}: Pose is a Transform"
                    )));
                };
                let frame = data
                    .borrow::<crate::scripting::values::transform::LuaTransform>()
                    .map_err(|_| mlua::Error::runtime(format!("{member}: Pose is a Transform")))?;
                out.pose = Some((frame.position, frame.rotation));
            }
            "For" => {
                let players = <Vec<crate::world_api::PlayerId> as crate::scripting::values::AstraIn>::from_astra_in(value, ctx)?;
                out.players = Some(players.into_iter().map(|player| player.get()).collect());
            }
            "Entry" => match value {
                Value::String(name) => out.entry = Some(name.to_str()?.to_owned()),
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "{member}: Entry is the name of an Object in the scene"
                    )));
                }
            },
            "Additive" => match value {
                Value::Boolean(additive) => out.additive = Some(additive),
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "{member}: Additive is a boolean"
                    )));
                }
            },
            other => {
                return Err(mlua::Error::runtime(format!(
                    "{member}: '{other}' is not one of its options (Parent, Pose, For, Entry, Additive)"
                )));
            }
        }
    }
    Ok(out)
}

pub(crate) fn scene_key(value: &Value) -> mlua::Result<String> {
    match value {
        Value::String(key) => Ok(key.to_str()?.to_owned()),
        Value::UserData(data) => match data.borrow::<LuaScene>() {
            Ok(scene) => Ok(scene.info.key.clone()),
            Err(_) => match data.borrow::<LuaSceneHandle>() {
                Ok(handle) => Ok(handle.key.clone()),
                Err(_) => Err(mlua::Error::runtime("takes a Scene or its key")),
            },
        },
        _ => Err(mlua::Error::runtime("takes a Scene or its key")),
    }
}

pub(crate) fn instantiate(
    lua: &Lua,
    ctx: &Ctx,
    key: &str,
    options: Option<Value>,
) -> mlua::Result<Value> {
    let placement = placement(ctx, options, "Instantiate")?;
    let id = ctx
        .world
        .borrow_mut()
        .instantiate_scene(key, placement.parent, placement.pose)
        .map_err(|error| mlua::Error::runtime(format!("Instantiate: {error}")))?;
    crate::scripting::instances::tree::instance_value(lua, ctx, id)
}

impl UserData for LuaScene {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Scene");
        fields.add_field_method_get("Key", |_, this| Ok(this.info.key.clone()));
        fields.add_field_method_get("Id", |_, this| Ok(this.info.place_id));
        fields.add_field_method_get("Name", |_, this| Ok(this.info.name.clone()));
        fields.add_field_method_get("Summary", |_, this| Ok(this.info.summary.clone()));
        fields.add_field_method_get("Tags", |lua, this| string_list(lua, &this.info.tags));
        fields.add_field_method_get("Meta", |lua, this| {
            let meta = crate::scripting::services::json::json_to_lua(lua, this.info.meta.clone())?;
            if let Value::Table(meta) = &meta {
                meta.set_readonly(true);
            }
            Ok(meta)
        });
        fields.add_field_method_get("IsReady", |_, this| {
            Ok(this.ctx.world.borrow_mut().scene_ready(&this.info.key))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Instantiate", |lua, this, options: Option<Value>| {
            instantiate(lua, &this.ctx, &this.info.key, options)
        });
        methods.add_method("Preload", |_, this, ()| {
            this.ctx
                .world
                .borrow_mut()
                .preload_scene(&this.info.key)
                .map_err(|error| mlua::Error::runtime(format!("Preload: {error}")))
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: mlua::AnyUserData| {
            Ok(other
                .borrow::<LuaScene>()
                .is_ok_and(|other| other.info.key == this.info.key))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("Scene {}", this.info.key))
        });
    }
}

#[derive(Clone)]
pub(crate) struct LuaSceneHandle {
    pub(crate) ctx: Ctx,
    pub(crate) handle: SceneHandle,
    pub(crate) key: String,
}

pub(crate) fn handle_signal(ctx: &Ctx, handle: SceneHandle, name: &'static str) -> Hub {
    ctx.scene_signals
        .borrow_mut()
        .entry((handle.get(), name))
        .or_insert_with(new_hub)
        .clone()
}

impl UserData for LuaSceneHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "SceneHandle");
        fields.add_field_method_get("Key", |_, this| Ok(this.key.clone()));
        fields.add_field_method_get("Scene", |_, this| {
            let world = this.ctx.world.borrow();
            Ok(world
                .scene_descriptor(&this.key)
                .map(|info| LuaScene::new(&this.ctx, info)))
        });
        fields.add_field_method_get("Root", |lua, this| {
            let root = this
                .ctx
                .world
                .borrow()
                .loaded_scene(this.handle)
                .and_then(|scene| scene.root);
            match root {
                Some(root) if this.ctx.world.borrow().node(root).is_some() => {
                    crate::scripting::instances::tree::instance_value(lua, &this.ctx, root)
                }
                _ => Ok(Value::Nil),
            }
        });
        fields.add_field_method_get("Progress", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .loaded_scene(this.handle)
                .map_or(1.0, |scene| scene.progress()))
        });
        fields.add_field_method_get("IsLoaded", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .loaded_scene(this.handle)
                .is_some_and(|scene| scene.is_loaded()))
        });
        fields.add_field_method_get("IsMain", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .loaded_scene(this.handle)
                .is_some_and(|scene| scene.main))
        });
        fields.add_field_method_get("State", |_, this| {
            Ok(
                match this
                    .ctx
                    .world
                    .borrow()
                    .loaded_scene(this.handle)
                    .map(|scene| scene.state)
                {
                    Some(SceneState::Loading) => "Loading",
                    Some(SceneState::Loaded) => "Loaded",
                    Some(SceneState::Unloading) => "Unloading",
                    Some(SceneState::Failed) => "Failed",
                    None => "Unloaded",
                },
            )
        });
        fields.add_field_method_get("Error", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .loaded_scene(this.handle)
                .and_then(|scene| scene.error.clone()))
        });
        fields.add_field_method_get("LoadTime", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .loaded_scene(this.handle)
                .and_then(|scene| scene.load_seconds))
        });
        for name in ["Loaded", "Unloading", "Failed"] {
            fields.add_field_method_get(name, move |_, this| {
                Ok(LuaSignal {
                    hub: handle_signal(&this.ctx, this.handle, name),
                })
            });
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Unload", |lua, this, ()| {
            let unloaded = this.ctx.world.borrow_mut().unload_scene(this.handle);
            dispatch(&this.ctx, lua);
            Ok(unloaded)
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: mlua::AnyUserData| {
            Ok(other
                .borrow::<LuaSceneHandle>()
                .is_ok_and(|other| other.handle == this.handle))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("SceneHandle {} ({})", this.handle.get(), this.key))
        });
    }
}

pub(crate) fn dispatch(ctx: &Ctx, lua: &Lua) {
    let (events, service) = {
        let world = ctx.world.borrow();
        let log = world.scene_events();
        let events: Vec<_> = log.since(ctx.scene_event_cursor.get()).cloned().collect();
        ctx.scene_event_cursor.set(log.end());
        (
            events,
            world
                .data_model
                .get_service(crate::instance::ClassId::Scenes),
        )
    };
    for event in events {
        let (service_name, own_name): (Option<&'static str>, Option<&'static str>) =
            match &event.kind {
                SceneEventKind::Loading => (Some("Loading"), None),
                SceneEventKind::Loaded => (Some("Loaded"), Some("Loaded")),
                SceneEventKind::MainChanged => (Some("MainChanged"), None),
                SceneEventKind::Unloading => (Some("Unloading"), Some("Unloading")),
                SceneEventKind::Failed(_) => (None, Some("Failed")),
                SceneEventKind::Unloaded => (None, None),
            };
        let handle = LuaSceneHandle {
            ctx: ctx.clone(),
            handle: event.handle,
            key: event.key.clone(),
        };
        if let (Some(name), Some(service)) = (service_name, service) {
            let hub = ctx.instance_events.borrow().get(&(service, name)).cloned();
            if let Some(hub) = hub
                && let Ok(value) = lua.create_userdata(handle.clone())
            {
                ctx.fire_from(lua, &hub, &[Value::UserData(value)]);
            }
        }
        if let Some(name) = own_name {
            let hub = ctx
                .scene_signals
                .borrow()
                .get(&(event.handle.get(), name))
                .cloned();
            if let Some(hub) = hub {
                let args: Vec<Value> = match &event.kind {
                    SceneEventKind::Failed(error) => {
                        vec![Value::String(match lua.create_string(error) {
                            Ok(text) => text,
                            Err(_) => continue,
                        })]
                    }
                    _ => match lua.create_userdata(handle.clone()) {
                        Ok(value) => vec![Value::UserData(value)],
                        Err(_) => continue,
                    },
                };
                ctx.fire_from(lua, &hub, &args);
            }
        }
        if matches!(
            event.kind,
            SceneEventKind::Unloaded | SceneEventKind::Failed(_)
        ) {
            ctx.scene_signals
                .borrow_mut()
                .retain(|(handle, _), _| *handle != event.handle.get());
        }
    }
}

pub(crate) fn poll(ctx: &Ctx, lua: &Lua) -> bool {
    let left = {
        let mut world = ctx.world.borrow_mut();
        let from = world.scene_events().end();
        world.step_scenes();
        world
            .scene_events()
            .since(from)
            .any(|event| event.kind == SceneEventKind::Unloaded)
    };
    dispatch(ctx, lua);
    left
}
