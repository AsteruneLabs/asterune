use crate::control::{ControlError, PlayerInfo};
use crate::runtime::types::{Runtime, RuntimeControl};

impl Runtime {
    pub(super) fn handle_control(&mut self, request: RuntimeControl) {
        match request {
            RuntimeControl::AdminCommand { name, args, reply } => {
                #[cfg(feature = "astra")]
                let answer = self.scripts.admin_command(&name, args);
                #[cfg(not(feature = "astra"))]
                let answer: Option<Result<serde_json::Value, String>> = {
                    let _ = args;
                    None
                };
                let result = match answer {
                    Some(result) => result.map_err(ControlError::Refused),
                    None => Err(ControlError::UnknownCommand(name)),
                };
                let _ = reply.send(result);
            }
            RuntimeControl::Players(reply) => {
                let _ = reply.send(Ok(self.player_infos()));
            }
            RuntimeControl::Info {
                mut endpoint,
                reply,
            } => {
                endpoint.server_id = self.server_id.clone();
                endpoint.place_key = self.place_key.clone();
                endpoint.game_joinable = self
                    .world
                    .borrow()
                    .data_model
                    .network_settings()
                    .join_in_progress;
                endpoint.uptime_seconds = self.started.elapsed().as_secs_f64();
                endpoint.tick = self.tick;
                endpoint.tick_rate = super::TICK_RATE;
                endpoint.replication_rate = self.replication_rate;
                endpoint.simulation = self.world.borrow().simulation_settings();
                let _ = reply.send(Ok(endpoint));
            }
            RuntimeControl::Teleport {
                player_id,
                position,
                reply,
            } => {
                let _ = reply.send(self.teleport_player(player_id, position));
            }
            RuntimeControl::SetSimulationSettings { settings, reply } => {
                let result = self
                    .world
                    .borrow_mut()
                    .set_simulation_settings(settings)
                    .map_err(|reason| ControlError::Refused(reason.into()));
                let _ = reply.send(result);
            }
            RuntimeControl::SetMaxPlayers(max_players) => self.max_players = max_players,
        }
    }

    fn player_infos(&self) -> Vec<PlayerInfo> {
        let world = self.world.borrow();
        let mut players: Vec<PlayerInfo> = self
            .players
            .iter()
            .map(|(&player_id, player)| {
                let link = self.links.get(&player_id);
                let controlled = world.controlled_by(player_id);
                PlayerInfo {
                    player_id,
                    username: player.username.clone(),
                    address: player.address.clone(),
                    ip: player
                        .address
                        .as_deref()
                        .and_then(asterune_game_core::session::peer_ip),
                    connection_id: player.session,
                    connected_seconds: player.joined_at.elapsed().as_secs_f64(),
                    ping_ms: link.map(|link| link.ping_ms).filter(|ping| *ping > 0.0),
                    packet_loss_percent: link.map_or(0.0, |link| link.packet_loss_percent),
                    bytes_sent: link.map_or(0, |link| link.bytes_sent),
                    bytes_received: link.map_or(0, |link| link.bytes_received),
                    controlled,
                    position: controlled
                        .and_then(|id| world.world_pose(id))
                        .map(|pose| pose.position.to_array()),
                }
            })
            .collect();
        players.sort_by_key(|player| player.player_id);
        players
    }

    fn teleport_player(
        &mut self,
        player_id: i64,
        position: glam::Vec3,
    ) -> Result<(), ControlError> {
        if !self.players.contains_key(&player_id) {
            return Err(ControlError::NoSuchPlayer(player_id));
        }
        if !position.is_finite() {
            return Err(ControlError::Refused("the position must be finite".into()));
        }
        let mut world = self.world.borrow_mut();
        if let Some(movement) = world.movement_of(player_id) {
            let yaw = world
                .controller_motion(movement)
                .map_or(0.0, |motor| motor.yaw);
            world.teleport_controller(movement, position, yaw);
            return Ok(());
        }
        let Some(object) = world.controlled_by(player_id) else {
            return Err(ControlError::Refused(format!(
                "player {player_id} controls nothing to move"
            )));
        };
        let rotation = world
            .world_pose(object)
            .map_or(glam::Quat::IDENTITY, |pose| pose.rotation);
        world
            .pivot_object(
                object,
                asterune_game_core::instance::object::Pose::new(position, rotation),
            )
            .map_err(|error| ControlError::Refused(format!("{error:?}")))?;
        let bodies: Vec<_> = std::iter::once(object)
            .chain(world.instances().walk_descendants(object))
            .filter(|&id| {
                matches!(
                    world.body_owner(id),
                    Some(asterune_game_core::NetworkOwner::Player(_))
                )
            })
            .collect();
        for id in bodies {
            if let Some(epoch) = world.body_epoch(id) {
                world.set_body_epoch(id, epoch.wrapping_add(1));
            }
        }
        Ok(())
    }
}
