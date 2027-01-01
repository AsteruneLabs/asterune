use mlua::{MultiValue, Value};

use super::loading::protocol_value_to_lua;
use crate::scripting::context::PlayerConnection;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::services::json::{DecodeOptions, json_to_lua_with, lua_to_json};
use crate::session::peer_ip;

impl ScriptHost {
    pub fn set_player_connection(
        &self,
        player_id: i64,
        id: u64,
        address: Option<&str>,
        joined_at: asterune_platform::time::Instant,
    ) {
        self.ctx.player_connections.borrow_mut().insert(
            player_id,
            PlayerConnection {
                id,
                address: address.map(str::to_owned),
                joined_at,
            },
        );
    }

    pub fn take_player_notices(&self) -> Vec<(u64, String)> {
        std::mem::take(&mut *self.ctx.notices.borrow_mut())
    }

    pub fn admin_command(
        &self,
        name: &str,
        args: serde_json::Value,
    ) -> Option<Result<serde_json::Value, String>> {
        let handler = self.ctx.admin_commands.borrow().get(name).cloned()?;
        let result = self
            .ctx
            .call_callback::<(Value, Option<String>)>(&handler, |vm| {
                let args = json_to_lua_with(vm, args, DecodeOptions { keep_null: true })?;
                Ok(MultiValue::from_vec(vec![args]))
            });
        Some(
            match result.and_then(|(value, reason)| {
                if let Some(reason) = reason {
                    return Ok(Err(reason));
                }
                lua_to_json(value, 0).map(Ok)
            }) {
                Ok(reply) => reply,
                Err(error) => {
                    self.ctx
                        .push_error_log(format!("Admin command {name} failed: {error}"));
                    Err("The game could not handle this command".into())
                }
            },
        )
    }

    pub fn filter_join(
        &self,
        player_id: i64,
        name: &str,
        address: Option<&str>,
        payload: &asterune_game_protocol::RemoteValue,
        max_players: usize,
    ) -> Result<(), String> {
        let Some(filter) = self.ctx.join_filter.borrow().clone() else {
            return Ok(());
        };
        let result = self.ctx.call_callback::<(Value, Value)>(&filter, |vm| {
            let attempt = vm.create_table()?;
            attempt.set("UserId", player_id)?;
            attempt.set("Name", name)?;
            let connections = self.ctx.player_connections.borrow();
            attempt.set("PlayerCount", connections.len())?;
            attempt.set("MaxPlayers", max_players)?;
            attempt.set("IsReconnect", connections.contains_key(&player_id))?;
            attempt.set("Address", address)?;
            attempt.set(
                "IPAddress",
                address.and_then(peer_ip).map(|ip| ip.to_string()),
            )?;
            attempt.set(
                "JoinPayload",
                protocol_value_to_lua(vm, &self.ctx, payload)?,
            )?;
            Ok(MultiValue::from_vec(vec![Value::Table(attempt)]))
        });
        match result {
            Ok((Value::Boolean(true), _)) => return Ok(()),
            Ok((Value::Boolean(false), Value::String(reason))) => {
                let reason = reason.to_string_lossy();
                if !reason.trim().is_empty() {
                    return Err(reason.chars().take(200).collect());
                }
            }
            Ok((Value::Boolean(false), Value::Nil)) => {}
            Ok(_) => self
                .ctx
                .push_error_log("Join filter must return a boolean and optional reason".into()),
            Err(error) => self
                .ctx
                .push_error_log(format!("Join filter failed: {error}")),
        }
        Err("This server declined the join".into())
    }
}
