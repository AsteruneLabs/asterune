use mlua::{Lua, UserDataFields, UserDataMethods, Value};

use crate::instance::ClassId;

use crate::places::PlaceMove;
use crate::scripting::bindings::scenes::{self as live, LuaScene, LuaSceneHandle};
use crate::scripting::context::Ctx;
use crate::scripting::services::json::json_to_lua;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::LuaSignal;
use crate::session::PlaceDescriptor;

fn scene_value(lua: &Lua, ctx: &Ctx, place: PlaceDescriptor) -> mlua::Result<Value> {
    Ok(Value::UserData(
        lua.create_userdata(LuaScene::new(ctx, place))?,
    ))
}

fn session_table(
    lua: &Lua,
    ctx: &Ctx,
    code: Option<&str>,
    place: Option<&PlaceDescriptor>,
) -> mlua::Result<Value> {
    let table = lua.create_table()?;
    table.set("Private", code.is_some())?;
    if let Some(code) = code {
        table.set("Code", code)?;
    }
    if let Some(place) = place {
        table.set("Place", scene_value(lua, ctx, place.clone())?)?;
    }
    table.set_readonly(true);
    Ok(Value::Table(table))
}

fn move_options(options: Option<Value>, member: &str) -> mlua::Result<PlaceMove> {
    let table = match options {
        None | Some(Value::Nil) => return Ok(PlaceMove::default()),
        Some(Value::Table(table)) => table,
        Some(_) => {
            return Err(mlua::Error::runtime(format!(
                "{member} takes its options as a table: {{ spawn = name, session = session }}"
            )));
        }
    };
    let spawn = match table.get::<Value>("spawn")? {
        Value::Nil => None,
        Value::String(name) => Some(name.to_str()?.to_owned()).filter(|name| !name.is_empty()),
        _ => {
            return Err(mlua::Error::runtime(format!(
                "{member}: spawn is the name of a SpawnLocation in the destination"
            )));
        }
    };
    let session = match table.get::<Value>("session")? {
        Value::Nil => None,
        Value::String(code) => Some(code.to_str()?.to_owned()),
        Value::Table(session) => match session.get::<Value>("Code")? {
            Value::String(code) => Some(code.to_str()?.to_owned()),
            _ => {
                return Err(mlua::Error::runtime(format!(
                    "{member}: this session has no Code"
                )));
            }
        },
        _ => {
            return Err(mlua::Error::runtime(format!(
                "{member}: session is a session id, or a table carrying one as Code"
            )));
        }
    };
    if session.as_deref() == Some("") {
        return Err(mlua::Error::runtime(format!(
            "{member}: a session code is not empty"
        )));
    }
    Ok(PlaceMove { spawn, session })
}

pub(super) fn add_place_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    use crate::scripting::view_members::astra_view;
    use crate::world_api::ScenesRef;
    crate::world_api::place_service_listing!(
        astra_view,
        fields,
        ScenesRef<'_>,
        crate::world_api::ScenesMut<'_>
    );
    crate::world_api::place_service_moves!(
        astra_view,
        fields,
        ScenesRef<'_>,
        crate::world_api::ScenesMut<'_>
    );
    for name in ["Loading", "Loaded", "MainChanged", "Unloading"] {
        fields.add_field_method_get(name, move |_, this| {
            this.only(ClassId::Scenes, name)?;
            Ok(LuaSignal {
                hub: crate::scripting::instances::tree::instance_hub(&this.ctx, this.id, name),
            })
        });
    }
    fields.add_field_method_get("Main", |_, this| {
        this.only(ClassId::Scenes, "Main")?;
        let world = this.ctx.world.borrow();
        Ok(world.main_scene().map(|scene| LuaSceneHandle {
            ctx: this.ctx.clone(),
            handle: scene.handle,
            key: scene.key.clone(),
        }))
    });
}

fn load_options(
    ctx: &Ctx,
    options: Option<Value>,
    member: &str,
) -> mlua::Result<crate::scene::live::LoadOptions> {
    let placement = live::placement(ctx, options, member)?;
    if placement.pose.is_some() {
        return Err(mlua::Error::runtime(format!(
            "{member}: a loaded scene stands where it was made; Pose is Instantiate's"
        )));
    }
    Ok(crate::scene::live::LoadOptions {
        parent: placement.parent,
        players: placement.players,
        entry: placement.entry,
    })
}

fn handle_value(
    lua: &Lua,
    ctx: &Ctx,
    handle: crate::scene::live::SceneHandle,
    key: String,
) -> mlua::Result<Value> {
    Ok(Value::UserData(lua.create_userdata(LuaSceneHandle {
        ctx: ctx.clone(),
        handle,
        key,
    })?))
}

macro_rules! astra_place_method {
    ($methods:ident, $read:ty, $write:ty; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut $write, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                <$read>::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
                call(&mut <$write>::unchecked(&mut world, this.id), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            this.ctx.dispatch_departures(lua);
            this.ctx.dispatch_player_notices(lua);
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident, $read:ty, $write:ty; method_read $($rest:tt)*) => {
        crate::scripting::view_members::astra_view_method!($methods, $read, $write; method_read $($rest)*);
    };
    ($methods:ident, $read:ty, $write:ty; $($rest:tt)*) => {};
}

pub(super) fn add_place_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    use crate::world_api::{ScenesMut, ScenesRef};
    crate::world_api::place_service_listing!(
        astra_place_method,
        methods,
        ScenesRef<'_>,
        ScenesMut<'_>
    );
    crate::world_api::place_service_moves!(
        astra_place_method,
        methods,
        ScenesRef<'_>,
        ScenesMut<'_>
    );
    methods.add_method(
        "Load",
        |lua, this, (scene, options): (Value, Option<Value>)| {
            this.only(ClassId::Scenes, "Load")?;
            let key = live::scene_key(&scene)?;
            let additive = match &options {
                Some(Value::Table(table)) => table.get::<Option<bool>>("Additive")?,
                _ => None,
            };
            let options = load_options(&this.ctx, options, "Load")?;
            let handle = {
                let mut world = this.ctx.world.borrow_mut();
                if additive == Some(false) {
                    world.change_scene(&key, options)
                } else {
                    world.load_scene(&key, options)
                }
            }
            .map_err(|error| mlua::Error::runtime(format!("Load: {error}")))?;
            live::dispatch(&this.ctx, lua);
            handle_value(lua, &this.ctx, handle, key)
        },
    );
    methods.add_method(
        "Change",
        |lua, this, (scene, options): (Value, Option<Value>)| {
            this.only(ClassId::Scenes, "Change")?;
            let key = live::scene_key(&scene)?;
            let options = load_options(&this.ctx, options, "Change")?;
            let handle = this
                .ctx
                .world
                .borrow_mut()
                .change_scene(&key, options)
                .map_err(|error| mlua::Error::runtime(format!("Change: {error}")))?;
            live::dispatch(&this.ctx, lua);
            handle_value(lua, &this.ctx, handle, key)
        },
    );
    methods.add_method("Unload", |lua, this, handle: mlua::AnyUserData| {
        this.only(ClassId::Scenes, "Unload")?;
        let handle = handle
            .borrow::<LuaSceneHandle>()
            .map_err(|_| mlua::Error::runtime("Unload takes a SceneHandle (what Load answered)"))?
            .handle;
        let unloaded = this.ctx.world.borrow_mut().unload_scene(handle);
        live::dispatch(&this.ctx, lua);
        Ok(unloaded)
    });
    methods.add_method(
        "Instantiate",
        |lua, this, (scene, options): (Value, Option<Value>)| {
            this.only(ClassId::Scenes, "Instantiate")?;
            let key = live::scene_key(&scene)?;
            live::instantiate(lua, &this.ctx, &key, options)
        },
    );
    methods.add_method("Pool", |_, this, (scene, count): (Value, i64)| {
        this.only(ClassId::Scenes, "Pool")?;
        let key = live::scene_key(&scene)?;
        let count = usize::try_from(count)
            .map_err(|_| mlua::Error::runtime("Pool keeps 0 or more instances ready"))?;
        this.ctx
            .world
            .borrow_mut()
            .pool_scene(&key, count)
            .map_err(|error| mlua::Error::runtime(format!("Pool: {error}")))
    });
    methods.add_method("Snapshot", |lua, this, options: Option<mlua::Table>| {
        this.only(ClassId::Scenes, "Snapshot")?;
        let keys: Option<Vec<String>> = match &options {
            Some(options) => match options.get::<Value>("Scenes")? {
                Value::Nil => None,
                Value::Table(list) => Some(
                    list.sequence_values::<Value>()
                        .map(|scene| live::scene_key(&scene?))
                        .collect::<mlua::Result<_>>()?,
                ),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Snapshot: Scenes is a list of scenes (or their keys)",
                    ));
                }
            },
            None => None,
        };
        let snapshot = this
            .ctx
            .world
            .borrow_mut()
            .snapshot_scenes(keys.as_deref())
            .map_err(|error| mlua::Error::runtime(format!("Snapshot: {error}")))?;
        let json = serde_json::to_value(&snapshot)
            .map_err(|error| mlua::Error::runtime(format!("Snapshot: {error}")))?;
        json_to_lua(lua, json)
    });
    methods.add_method("Restore", |lua, this, snapshot: Value| {
        this.only(ClassId::Scenes, "Restore")?;
        let json = crate::scripting::services::json::lua_to_json(snapshot, 0)?;
        let snapshot: crate::world::SceneSnapshot =
            serde_json::from_value(json).map_err(|error| {
                mlua::Error::runtime(format!("Restore takes what Snapshot made: {error}"))
            })?;
        let restored = this
            .ctx
            .world
            .borrow_mut()
            .restore_scenes(&snapshot)
            .map_err(|error| mlua::Error::runtime(format!("Restore: {error}")))?;
        live::dispatch(&this.ctx, lua);
        let list = lua.create_table()?;
        for handle in restored {
            let key = this
                .ctx
                .world
                .borrow()
                .loaded_scene(handle)
                .map(|scene| scene.key.clone())
                .unwrap_or_default();
            list.push(handle_value(lua, &this.ctx, handle, key)?)?;
        }
        Ok(list)
    });
    methods.add_method("GetLoaded", |lua, this, ()| {
        this.only(ClassId::Scenes, "GetLoaded")?;
        let list = lua.create_table()?;
        let held: Vec<(crate::scene::live::SceneHandle, String)> = this
            .ctx
            .world
            .borrow()
            .loaded_scenes()
            .iter()
            .map(|scene| (scene.handle, scene.key.clone()))
            .collect();
        for (handle, key) in held {
            list.push(handle_value(lua, &this.ctx, handle, key)?)?;
        }
        Ok(list)
    });
    methods.add_method("SceneOf", |lua, this, instance: Value| {
        this.only(ClassId::Scenes, "SceneOf")?;
        use crate::scripting::instances::tree::{InstanceRef, instance_ref};
        let InstanceRef::Id(id) = instance_ref(&instance) else {
            return Err(mlua::Error::runtime("SceneOf takes an Instance"));
        };
        let found = {
            let world = this.ctx.world.borrow();
            world
                .scene_of(id)
                .and_then(|handle| world.loaded_scene(handle))
                .map(|scene| (scene.handle, scene.key.clone()))
        };
        match found {
            Some((handle, key)) => handle_value(lua, &this.ctx, handle, key),
            None => Ok(Value::Nil),
        }
    });
}

impl crate::scripting::values::AstraOut for PlaceDescriptor {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Value> {
        scene_value(lua, ctx, self)
    }
}

impl crate::scripting::values::AstraOut for Option<PlaceDescriptor> {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Value> {
        match self {
            Some(place) => scene_value(lua, ctx, place),
            None => Ok(Value::Nil),
        }
    }
}

impl crate::scripting::values::AstraOut for Vec<PlaceDescriptor> {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Value> {
        let list = lua.create_table()?;
        for place in self {
            list.push(scene_value(lua, ctx, place)?)?;
        }
        Ok(Value::Table(list))
    }
}

impl crate::scripting::values::AstraOut for crate::world_api::PlaceSession {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Value> {
        session_table(lua, ctx, self.code.as_deref(), Some(&self.place))
    }
}

impl crate::scripting::values::AstraOut for Option<serde_json::Value> {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, _: &Ctx) -> mlua::Result<Value> {
        match self {
            Some(value) => json_to_lua(lua, value),
            None => Ok(Value::Nil),
        }
    }
}

impl crate::scripting::values::AstraIn for crate::world_api::PlaceTarget {
    type AstraIn = Value;

    fn from_astra_in(value: Value, _: &Ctx) -> mlua::Result<Self> {
        match value {
            Value::String(key) => Ok(Self(key.to_str()?.to_owned())),
            Value::Integer(id) => Ok(Self(id.to_string())),
            Value::Number(id) if id.fract() == 0.0 => Ok(Self((id as i64).to_string())),
            Value::UserData(scene) => match scene.borrow::<LuaScene>() {
                Ok(scene) => Ok(Self(scene.info.key.clone())),
                Err(_) => Err(mlua::Error::runtime("takes a Scene or its key")),
            },
            _ => Err(mlua::Error::runtime("takes a Scene or its key")),
        }
    }
}

impl crate::scripting::values::AstraIn for Option<PlaceMove> {
    type AstraIn = Option<Value>;

    fn from_astra_in(value: Option<Value>, _: &Ctx) -> mlua::Result<Self> {
        match value {
            None | Some(Value::Nil) => Ok(None),
            some => move_options(some, "a move").map(Some),
        }
    }
}
