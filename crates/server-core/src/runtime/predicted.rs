use asterune_game_core::world::PredictionServer;
use asterune_game_protocol::{ServerMessage, TickInput};
use asterune_net::{Delivery, Lane};

use crate::runtime::types::{Outbound, Runtime};

impl Runtime {
    pub(super) fn receive_inputs(
        &mut self,
        player_id: i64,
        session: u64,
        object: u64,
        inputs: Vec<TickInput>,
    ) {
        if self
            .players
            .get(&player_id)
            .is_none_or(|player| player.session != session)
        {
            return;
        }
        self.sync_predictions();
        if let Some(prediction) = self.predictions.get_mut(&player_id)
            && prediction.object == object
        {
            prediction.receive(inputs);
        }
    }

    fn sync_predictions(&mut self) {
        let world = self.world.borrow();
        let wanted: Vec<(i64, Option<u64>)> = self
            .players
            .keys()
            .map(|&player| {
                let object = world
                    .controlled_by(player)
                    .filter(|id| world.is_predicted_movement(*id));
                (player, object)
            })
            .collect();
        drop(world);
        for (player, object) in wanted {
            match object {
                Some(object)
                    if self
                        .predictions
                        .get(&player)
                        .is_some_and(|p| p.object == object) => {}
                Some(object) => {
                    self.predictions
                        .insert(player, PredictionServer::new(object));
                }
                None => {
                    self.predictions.remove(&player);
                }
            }
        }
        self.predictions
            .retain(|player, _| self.players.contains_key(player));
    }

    pub(crate) fn step_predictions(&mut self, dt: f32) {
        self.sync_predictions();
        if self.predictions.is_empty() {
            return;
        }
        let mut players: Vec<i64> = self.predictions.keys().copied().collect();
        players.sort_unstable();
        for player in players {
            let Some(mut prediction) = self.predictions.remove(&player) else {
                continue;
            };
            let state = {
                #[cfg(feature = "astra")]
                let scripts = &self.scripts;
                let mut before = |dt: f32| {
                    #[cfg(feature = "astra")]
                    asterune_game_core::schedule::ScriptRuntime::step_movement_modes(scripts, dt);
                    #[cfg(not(feature = "astra"))]
                    let _ = dt;
                };
                prediction.step(&self.world, dt, &mut before)
            };
            if let (Some(state), Some(session)) =
                (state, self.players.get(&player).map(|p| p.session))
            {
                let _ = self.outbound.send(Outbound::Message {
                    session,
                    message: ServerMessage::Predicted {
                        delivery: self.replica_delivery(),
                        object: prediction.object,
                        state,
                    },
                    delivery: Delivery::Unreliable(Lane::GAMEPLAY),
                });
            }
            self.predictions.insert(player, prediction);
        }
    }
}

const PREDICTING_SILENCE: std::time::Duration = std::time::Duration::from_millis(500);
const OWNING_SILENCE: std::time::Duration = std::time::Duration::from_millis(1500);

impl Runtime {
    pub(super) fn note_silent_players(&mut self, now: std::time::Instant) {
        let silent: Vec<i64> = self
            .players
            .iter()
            .filter(|(id, player)| {
                let allowed = if self.predictions.contains_key(id) {
                    PREDICTING_SILENCE
                } else {
                    OWNING_SILENCE
                };
                now.saturating_duration_since(player.last_heard) > allowed
            })
            .map(|(id, _)| *id)
            .collect();
        self.world.borrow_mut().set_silent_players(silent);
    }
}
