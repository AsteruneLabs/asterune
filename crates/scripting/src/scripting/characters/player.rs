use mlua::{AnyUserData, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{instance_hub, instance_value};
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::signals::LuaSignal;
use crate::world_api::{PlayerMut, PlayerRef, WorldError};

pub(crate) struct LuaPlayer {
    pub(crate) ctx: Ctx,
    pub(crate) player_id: i64,
    pub(crate) username: String,
}

impl LuaPlayer {
    pub(crate) fn id(&self) -> i64 {
        self.player_id
    }

    pub(crate) fn instance_id(&self) -> Option<InstanceId> {
        self.ctx
            .world
            .borrow()
            .data_model
            .player_instance(self.player_id)
    }
}

macro_rules! astra_player_signal {
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            let id = this
                .ctx
                .world
                .borrow()
                .data_model
                .player_instance(this.player_id)
                .ok_or_else(|| mlua::Error::runtime("the Player has left"))?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, id, $name),
            })
        });
    };
}

macro_rules! astra_player_method {
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut PlayerMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut PlayerMut::unchecked(&mut world, this.player_id), args)
                    .map_err(|error| player_error($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut PlayerRef<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut player = PlayerRef::of(&world, this.player_id)
                    .map_err(|error| player_error($name, error))?;
                call(&mut player, args).map_err(|error| player_error($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; property $($rest:tt)*) => {};
    ($methods:ident; property_read $($rest:tt)*) => {};
}

macro_rules! astra_player_property {
    ($fields:ident; property_read "UserId", $get:path) => {
        $fields.add_field_method_get("UserId", |_, this| Ok(this.player_id));
    };
    ($fields:ident; property_read "Character", $get:path) => {
        $fields.add_field_method_get("Character", |lua, this| {
            let value = crate::world_api::player_settings::character_of(
                &this.ctx.world.borrow(),
                this.player_id,
            );
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let player = PlayerRef::of(&world, this.player_id)
                    .map_err(|error| player_error($name, error))?;
                $get(&player)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        player_property(
            $fields,
            $name,
            |player| $get(player),
            |player, value| $set(player, value),
        );
    };
}

fn player_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaPlayer>,
    V: crate::scripting::values::AstraIn + crate::scripting::values::AstraOut + 'static,
    G: for<'a> Fn(&PlayerRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut PlayerMut<'w>, V) -> Result<(), WorldError> + Send + Sync + 'static,
{
    fields.add_field_method_get(name, move |lua, this| {
        let value = {
            let world = this.ctx.world.borrow();
            let player =
                PlayerRef::of(&world, this.player_id).map_err(|error| player_error(name, error))?;
            get(&player)
        };
        value.to_astra_out(lua, &this.ctx)
    });
    fields.add_field_method_set(name, move |_, this, value: V::AstraIn| {
        let value = V::from_astra_in(value, &this.ctx)?;
        let mut world = this.ctx.world.borrow_mut();
        set(&mut PlayerMut::unchecked(&mut world, this.player_id), value)
            .map_err(|error| player_error(name, error))
    });
}

fn player_error(name: &str, error: WorldError) -> mlua::Error {
    match error {
        WorldError::Refused { reason, .. } => {
            if reason.starts_with(name) || reason.contains(&format!(":{name}")) {
                mlua::Error::runtime(reason)
            } else {
                mlua::Error::runtime(format!("{name}: {reason}"))
            }
        }
        other => mlua::Error::runtime(other.to_string()),
    }
}

impl UserData for LuaPlayer {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        fields.add_field_method_get("Name", |_, this| Ok(this.username.clone()));
        crate::world_api::player_settings!(astra_player_property, fields);
        crate::world_api::player_identity!(astra_player_property, fields);
        crate::world_api::player_controls!(astra_player_property, fields);
        crate::world_api::player_account!(astra_player_property, fields);
        crate::world_api::player_chat!(astra_player_signal, fields);
        crate::world_api::player_notices!(astra_player_signal, fields);
        fields.add_field_method_get("ClassName", |_, this| {
            let _ = this;
            Ok("Player")
        });
        fields.add_field_method_get("ControlsEnabled", |_, this| {
            let world = this.ctx.world.borrow();
            Ok(world.local_player_id() == Some(this.player_id) && world.default_controls_enabled())
        });
        fields.add_field_method_set("ControlsEnabled", |_, this, enabled: bool| {
            let can_control = this.ctx.is_client() || this.ctx.run_local_scripts.get();
            if !can_control || this.ctx.resolve_local_player_id() != Some(this.player_id) {
                return Err(mlua::Error::runtime(
                    "ControlsEnabled can only be set on LocalPlayer",
                ));
            }
            this.ctx
                .world
                .borrow_mut()
                .set_default_controls_enabled(enabled);
            Ok(())
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        crate::world_api::player_actions!(astra_player_method, methods);
        crate::world_api::player_queries!(astra_player_method, methods);
        crate::world_api::player_social!(astra_player_method, methods);
        methods.add_method(
            "FindFirstChild",
            |lua, this, (name, recursive): (String, Option<bool>)| {
                let id = this
                    .ctx
                    .world
                    .borrow()
                    .data_model
                    .player_instance(this.player_id)
                    .and_then(|player| {
                        this.ctx.world.borrow().instances().find_first_child(
                            player,
                            &name,
                            recursive.unwrap_or(false),
                        )
                    });
                match id {
                    Some(id) => instance_value(lua, &this.ctx, id),
                    None => Ok(Value::Nil),
                }
            },
        );
        methods.add_method("GetIPAddress", |_, this, ()| {
            if !this.ctx.is_server() {
                return Err(mlua::Error::runtime("GetIPAddress is server-only"));
            }
            Ok(this
                .ctx
                .player_connections
                .borrow()
                .get(&this.player_id)
                .and_then(|c| c.address.as_deref())
                .and_then(crate::session::peer_ip)
                .map(|ip| ip.to_string()))
        });
        methods.add_method("GetConnectionInfo", |lua, this, ()| {
            if !this.ctx.is_server() {
                return Err(mlua::Error::runtime("GetConnectionInfo is server-only"));
            }
            let connections = this.ctx.player_connections.borrow();
            let Some(connection) = connections.get(&this.player_id) else {
                return Ok(None);
            };
            let info = lua.create_table()?;
            let address = connection.address.as_deref();
            info.set("Address", address)?;
            info.set(
                "IPAddress",
                address
                    .and_then(crate::session::peer_ip)
                    .map(|ip| ip.to_string()),
            )?;
            info.set("ConnectionId", connection.id)?;
            info.set(
                "ConnectedSeconds",
                connection.joined_at.elapsed().as_secs_f64(),
            )?;
            Ok(Some(info))
        });
        methods.add_method("SendNotice", |_, this, text: String| {
            if !this.ctx.is_server() {
                return Err(mlua::Error::runtime("SendNotice is server-only"));
            }
            let connections = this.ctx.player_connections.borrow();
            let Some(connection) = connections.get(&this.player_id) else {
                return Ok(false);
            };
            let mut notices = this.ctx.notices.borrow_mut();
            if notices.len() >= 1024 {
                return Ok(false);
            }
            let Some(text) = crate::session::notice_text(&text) else {
                return Ok(false);
            };
            notices.push((connection.id, text));
            Ok(true)
        });
        methods.add_method("GetChildren", |lua, this, ()| {
            let ids = this
                .ctx
                .world
                .borrow()
                .data_model
                .player_instance(this.player_id)
                .map(|player| this.ctx.world.borrow().instances().children(player))
                .unwrap_or_default();
            let result = lua.create_table()?;
            for id in ids {
                result.push(instance_value(lua, &this.ctx, id)?)?;
            }
            Ok(result)
        });
        methods.add_method("IsA", |_, this, wanted: String| {
            let _ = this;
            Ok(matches!(wanted.as_str(), "Instance" | "Player"))
        });
        methods.add_meta_function(MetaMethod::Eq, |_, (this, other): (AnyUserData, Value)| {
            fn player_of(value: &AnyUserData) -> Option<i64> {
                value
                    .borrow::<LuaPlayer>()
                    .ok()
                    .map(|player| player.player_id)
            }
            let Value::UserData(other) = other else {
                return Ok(false);
            };
            Ok(match (player_of(&this), player_of(&other)) {
                (Some(left), Some(right)) => left == right,
                _ => false,
            })
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(this.username.clone())
        });
    }
}

impl crate::scripting::values::AstraOut for crate::world_api::JoinData {
    type Out = mlua::Table;

    fn to_astra_out(self, lua: &mlua::Lua, _: &Ctx) -> mlua::Result<mlua::Table> {
        let data = lua.create_table()?;
        data.set("SourcePlaceId", self.source_place_id)?;
        data.set("SourceGameId", Value::Nil)?;
        data.set(
            "TeleportData",
            match self.teleport_data {
                Some(value) => crate::scripting::services::json::json_to_lua(lua, value)?,
                None => Value::Nil,
            },
        )?;
        data.set("Members", lua.create_table()?)?;
        data.set("ServerId", self.server_id)?;
        Ok(data)
    }
}
