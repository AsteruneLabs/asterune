use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting::access;
use crate::scripting::context::Ctx;
use crate::scripting::host::runtime::loading::lua_player_value;
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::signals::{Hub, LuaSignal, VmFunction};

pub(crate) struct LuaPlayers {
    pub(crate) ctx: Ctx,
    pub(crate) player_added: Hub,
    pub(crate) player_removing: Hub,
}

impl LuaPlayers {
    fn players(&self, lua: &Lua) -> mlua::Result<Vec<Value>> {
        let roster = self.ctx.world.borrow().data_model.player_records();
        roster
            .into_iter()
            .map(|(player_id, _)| lua_player_value(lua, &self.ctx, player_id))
            .collect()
    }
}

macro_rules! astra_players_signal {
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            let hub = match $name {
                "PlayerAdded" => this.player_added.clone(),
                "PlayerRemoving" => this.player_removing.clone(),
                _ => {
                    let players = this
                        .ctx
                        .world
                        .borrow()
                        .data_model
                        .get_service(crate::instance::ClassId::Players);
                    match players {
                        Some(players) => crate::scripting::instances::tree::instance_hub(
                            &this.ctx, players, $name,
                        ),
                        None => {
                            return Err(mlua::Error::runtime(
                                "the Players service is not in this DataModel",
                            ));
                        }
                    }
                }
            };
            Ok(LuaSignal { hub })
        });
    };
}

macro_rules! astra_roster_member {
    ($fields:ident; property_read "LocalPlayer", $get:path) => {
        $fields.add_field_method_get("LocalPlayer", |lua, this| {
            let player = {
                let world = this.ctx.world.borrow();
                $get(&crate::world_api::RosterRef::of(&world))
            };
            let player = player.or_else(|| {
                if !this.ctx.is_client() {
                    return None;
                }
                let id = this.ctx.resolve_local_player_id()?;
                let world = this.ctx.world.borrow();
                world
                    .data_model
                    .player_instance(id)
                    .is_some()
                    .then_some(crate::world_api::PlayerId(id))
            });
            crate::scripting::values::AstraOut::to_astra_out(player, lua, &this.ctx)
        });
    };
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                $get(&crate::world_api::RosterRef::of(&world))
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident; method_read $($rest:tt)*) => {};
}

macro_rules! astra_roster_method {
    ($methods:ident; property_read $($rest:tt)*) => {};
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut crate::world_api::RosterRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                call(&mut crate::world_api::RosterRef::of(&world), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut crate::world_api::RosterMut<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut crate::world_api::RosterMut::for_caller(&mut world, this.ctx.is_client()), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}

impl UserData for LuaPlayers {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        fields.add_field_method_get("Name", |_, this| {
            let _ = this;
            Ok("Players")
        });
        fields.add_field_method_get("ClassName", |_, this| {
            let _ = this;
            Ok("Players")
        });
        {
            use crate::world_api::RosterRef;
            crate::world_api::players_roster!(astra_roster_member, fields);
        }
        crate::world_api::players_signals!(astra_players_signal, fields);
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        {
            use crate::world_api::{RosterMut, RosterRef};
            crate::world_api::players_roster!(astra_roster_method, methods);
            crate::world_api::players_actions!(astra_roster_method, methods);
        }
        crate::scripting::input_actions::add_local_player_methods(methods);
        methods.add_method(
            "SetAdminCommand",
            |lua, this, (name, handler): (String, Option<mlua::Function>)| {
                if !this.ctx.is_server() {
                    return Err(mlua::Error::runtime("SetAdminCommand is server-only"));
                }
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                {
                    return Err(mlua::Error::runtime(
                        "Use letters, digits, - or _ for the command name",
                    ));
                }
                let mut commands = this.ctx.admin_commands.borrow_mut();
                if let Some(handler) = handler {
                    commands.insert(name, VmFunction::from_caller(lua, handler));
                } else {
                    commands.remove(&name);
                }
                Ok(())
            },
        );
        methods.add_method(
            "SetJoinFilter",
            |lua, this, filter: Option<mlua::Function>| {
                if !this.ctx.is_server() {
                    return Err(mlua::Error::runtime("SetJoinFilter is server-only"));
                }
                *this.ctx.join_filter.borrow_mut() =
                    filter.map(|f| VmFunction::from_caller(lua, f));
                Ok(())
            },
        );
        methods.add_method("GetChildren", |lua, this, ()| {
            let list = lua.create_table()?;
            for player in this.players(lua)? {
                list.push(player)?;
            }
            Ok(list)
        });
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
            let found = {
                let world = this.ctx.world.borrow();
                world
                    .data_model
                    .player_instances()
                    .find(|(_, id)| world.node(*id).is_some_and(|node| node.name == key))
                    .map(|(player_id, _)| player_id)
            };
            match found {
                Some(player_id) => lua_player_value(lua, &this.ctx, player_id),
                None => Err(access::not_a_member(&key, "Players")),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            let _ = this;
            Ok("Players")
        });
    }
}
