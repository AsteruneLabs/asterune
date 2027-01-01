use std::collections::HashMap;
use std::time::{Duration, Instant};

use asterune_server::core::{JoinAttempt, PlayerEntry, PluginContext, Refusal, ServerPlugin};

#[derive(Default)]
struct RejoinDelay {
    until: HashMap<i64, Instant>,
}

impl ServerPlugin for RejoinDelay {
    fn left(&mut self, player: &PlayerEntry, reason: &str, server: &mut PluginContext<'_>) {
        if reason == "kicked" {
            self.until
                .insert(player.player_id, server.now() + Duration::from_secs(60));
        }
    }

    fn admit(
        &mut self,
        attempt: &JoinAttempt,
        server: &mut PluginContext<'_>,
    ) -> Result<(), Refusal> {
        let now = server.now();
        self.until.retain(|_, until| *until > now);
        if self.until.contains_key(&attempt.player_id) {
            return Err(Refusal::new(
                "cooldown",
                "Wait a minute after a kick to rejoin",
            ));
        }
        Ok(())
    }

    fn admin_command(
        &mut self,
        name: &str,
        args: &serde_json::Value,
        _: &mut PluginContext<'_>,
    ) -> Option<Result<serde_json::Value, String>> {
        if name != "clear-delay" {
            return None;
        }
        let Some(id) = args["playerId"].as_i64() else {
            return Some(Err("Expected a numeric playerId".into()));
        };
        Some(Ok(
            serde_json::json!({ "removed": self.until.remove(&id).is_some() }),
        ))
    }

    fn joined(&mut self, player: &PlayerEntry, server: &mut PluginContext<'_>) {
        server.message(Some(player.player_id), "A kick means a one-minute timeout.");
    }
}

fn main() {
    asterune_server::main_with(None, vec![Box::new(RejoinDelay::default())]);
}
