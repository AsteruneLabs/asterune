use std::collections::HashMap;
use std::time::Instant;

use asterune_game_core::instance::ClassId;
use asterune_game_protocol::replication::{SharedStringDictionary, validate_remote_values};
use asterune_game_protocol::{PlayerSnapshot, ServerMessage};
use glam::Vec3;

use crate::runtime::join::JoinView;
use crate::runtime::rate_limit::ClientRateLimiter;
use crate::runtime::rate_limit::rate_category;
use crate::runtime::remotes::instance_is_client_visible;
use crate::runtime::types::{Command, JoinRequest, Outbound, Player, Runtime, delivery_for};

impl Runtime {
    pub(super) fn is_current_session(&self, player_id: i64, session: u64) -> bool {
        self.players
            .get(&player_id)
            .is_some_and(|player| player.session == session)
    }

    pub(super) fn reliable(&self, session: u64, message: ServerMessage) {
        let delivery = delivery_for(&message);
        let _ = self.outbound.send(Outbound::Message {
            session,
            message,
            delivery,
        });
    }

    pub(super) fn broadcast_reliable(&self, message: &ServerMessage) {
        if self.players.is_empty() {
            return;
        }
        let Ok(payload) = asterune_game_protocol::encode(message) else {
            tracing::warn!("Failed to serialize broadcast message");
            return;
        };
        let _ = self.outbound.send(Outbound::Broadcast {
            targets: self.players.values().map(|player| player.session).collect(),
            payloads: vec![payload.into()],
            delivery: delivery_for(message),
        });
    }

    pub(super) fn handle_command(&mut self, command: Command, now: Instant) {
        if let Command::Inputs { delivery, .. } | Command::OwnedPhysics { delivery, .. } = &command
            && *delivery != self.replica_delivery()
        {
            return;
        }
        if let Command::Inputs {
            player_id, session, ..
        }
        | Command::OwnedPhysics {
            player_id, session, ..
        }
        | Command::Animation {
            player_id, session, ..
        } = &command
            && let Some(player) = self.players.get_mut(player_id)
            && player.session == *session
        {
            player.last_heard = now;
        }
        if let Some((session, category)) = rate_category(&command) {
            let limits = self.tuning.rate_limits;
            let admitted = self
                .rate_limits
                .entry(session)
                .or_insert_with(|| ClientRateLimiter::new(limits))
                .allow(category, now);
            if !admitted {
                self.metrics
                    .commands_rate_limited
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return;
            }
        }
        match command {
            Command::Shutdown(_) | Command::Snapshot(_) => {}
            Command::NetworkStats(mut stats) => {
                stats.server_time = asterune_game_protocol::server_tick_seconds(self.tick);
                self.links = stats
                    .connections
                    .iter()
                    .filter_map(|link| Some((link.player_id?, link.clone())))
                    .collect();
                self.scripts.set_network_stats(stats);
            }
            Command::Control(request) => self.handle_control(request),
            Command::Join(join) => self.handle_join(join),
            Command::BlobRequest { session, blobs } => self.serve_blobs(session, blobs),
            Command::Inputs {
                player_id,
                session,
                object,
                inputs,
                ..
            } => self.receive_inputs(player_id, session, object, inputs),
            Command::Animation {
                player_id,
                session,
                graphs,
            } => self.receive_animation(player_id, session, graphs),
            Command::Ping { session, nonce } => {
                self.reliable(session, ServerMessage::Pong(nonce));
            }
            Command::RemoteEvent {
                player_id,
                session,
                invocation,
            } => {
                if self.schema.event_name(invocation.event_id) != Some("OnServerEvent") {
                    return;
                }
                let Ok(arguments) = invocation.event_arguments() else {
                    return;
                };
                if !self.valid_remote_sender(
                    player_id,
                    session,
                    &invocation,
                    &arguments,
                    ClassId::RemoteEvent,
                ) {
                    return;
                }
                if let Err(error) =
                    self.scripts
                        .fire_remote_event(invocation.instance_id, player_id, &arguments)
                {
                    tracing::warn!(%error, "RemoteEvent handler failed");
                }
            }
            Command::RemoteFunction {
                player_id,
                session,
                invocation,
            } => {
                if invocation.call_id == 0
                    || self.schema.event_name(invocation.event_id) != Some("OnServerInvoke")
                {
                    return;
                }
                let Some(arguments) =
                    self.resolve_remote_arguments(player_id, session, &invocation.arguments)
                else {
                    self.reliable(
                        session,
                        ServerMessage::RemoteFunctionResult {
                            call_id: invocation.call_id,
                            result: Err("remote arguments could not be resolved".to_owned()),
                        },
                    );
                    return;
                };
                if !self.valid_remote_sender(
                    player_id,
                    session,
                    &invocation,
                    &arguments,
                    ClassId::RemoteFunction,
                ) {
                    return;
                }
                if self
                    .world
                    .borrow()
                    .answers_invocations(invocation.instance_id)
                {
                    let call = self.world.borrow_mut().receive_invocation(
                        invocation.instance_id,
                        Some(player_id),
                        arguments,
                    );
                    self.inbound_invocations.insert(
                        call | super::types::NATIVE_INVOCATION,
                        (session, invocation.call_id),
                    );
                    return;
                }
                let host_call = self.scripts.begin_remote_invocation(
                    invocation.instance_id,
                    Some(player_id),
                    &arguments,
                );
                self.inbound_invocations
                    .insert(host_call, (session, invocation.call_id));
            }
            Command::RemoteFunctionResult {
                player_id,
                session,
                call_id,
                result,
            } => {
                if !self.is_current_session(player_id, session) {
                    return;
                }
                if let Some(expected_responder) = self.script_invocations.remove(&call_id) {
                    if expected_responder == session {
                        let result = match result {
                            Ok(values) => self
                                .resolve_remote_arguments(player_id, session, &values)
                                .ok_or("remote result could not be resolved")
                                .and_then(|values| {
                                    self.validate_client_values(&values).map(|()| values)
                                })
                                .map_err(str::to_owned),
                            Err(message) => Err(bounded_error_message(message)),
                        };
                        self.scripts.complete_remote_invocation(call_id, result);
                    } else {
                        self.script_invocations.insert(call_id, expected_responder);
                    }
                    return;
                }
                if let Some((requester, expected_responder)) =
                    self.pending_remote_calls.remove(&call_id)
                    && expected_responder == session
                {
                    self.reliable(
                        requester,
                        ServerMessage::RemoteFunctionResult { call_id, result },
                    );
                }
            }
            Command::OwnedPhysics {
                player_id,
                session,
                sequence,
                parts,
                ..
            } => self.apply_owned_physics(player_id, session, sequence, &parts, now),
            Command::ClickPart {
                player_id,
                session,
                part_id,
            } => self.handle_click_part(player_id, session, part_id),
            Command::HoverPart {
                player_id,
                session,
                part_id,
            } => {
                if self.is_current_session(player_id, session) {
                    match part_id {
                        Some(part) => self.pointed_parts.insert(player_id, part),
                        None => self.pointed_parts.remove(&player_id),
                    };
                }
            }
            Command::Prompt {
                player_id,
                session,
                prompt,
                holding,
            } => self.handle_prompt(player_id, session, prompt, holding),
            Command::Leave { player_id, session } => {
                if self.is_current_session(player_id, session) {
                    self.pointed_parts.remove(&player_id);
                    self.scripts.set_click_hover(player_id, None);
                    self.scripts.fire_player_removing(player_id);
                    self.players.remove(&player_id);
                    self.replicas.leave(player_id);
                    self.instances.forget_player(player_id);
                    self.world
                        .borrow_mut()
                        .entities_mut()
                        .publisher_mut()
                        .forget(player_id);
                    self.unsettled.remove(&player_id);
                    self.last_player_state.remove(&player_id);
                    self.links.remove(&player_id);
                    self.rate_limits.remove(&session);
                    self.fail_script_invocations_for_session(session);
                    self.inbound_invocations
                        .retain(|_, (responder, _)| *responder != session);
                    self.world.borrow_mut().remove_player(player_id);
                    self.broadcast_reliable(&ServerMessage::PlayerLeft(player_id));
                }
            }
        }
    }

    fn handle_click_part(&mut self, player_id: i64, session: u64, part_id: u64) {
        if !self.is_current_session(player_id, session) {
            return;
        }
        let detector = self.clickable_in_reach(player_id, part_id);
        if let Some(detector) = detector
            && let Err(error) = self.scripts.fire_clicked(detector, player_id)
        {
            tracing::warn!(%error, "Clickable.Clicked handler failed");
        }
    }

    fn clickable_in_reach(&self, player_id: i64, part_id: u64) -> Option<u64> {
        let world = self.world.borrow();
        let body = world.player_body_position(player_id)?;
        let object = world.object(part_id)?;
        let pose = world.world_pose(part_id)?;
        let reach = distance_to_box(body, pose.position, pose.rotation, object.size());
        world.clickable_for_part(part_id, reach)
    }

    pub(super) fn update_hovers(&mut self) {
        let players: Vec<i64> = self.players.keys().copied().collect();
        for player in players {
            let hovered = self
                .pointed_parts
                .get(&player)
                .and_then(|part| self.clickable_in_reach(player, *part));
            self.scripts.set_click_hover(player, hovered);
        }
    }

    fn handle_prompt(&mut self, player_id: i64, session: u64, prompt: u64, holding: bool) {
        if self.is_current_session(player_id, session) {
            self.scripts.request_prompt_hold(prompt, player_id, holding);
        }
    }

    fn validate_client_values(
        &self,
        values: &[asterune_game_protocol::RemoteValue],
    ) -> std::result::Result<(), &'static str> {
        let world = self.world.borrow();
        validate_remote_values(values, |id| instance_is_client_visible(&world, id))
    }

    fn fail_script_invocations_for_session(&mut self, session: u64) {
        let orphaned: Vec<u64> = self
            .script_invocations
            .iter()
            .filter(|&(_, &responder)| responder == session)
            .map(|(&call_id, _)| call_id)
            .collect();
        for call_id in orphaned {
            self.script_invocations.remove(&call_id);
            self.scripts.complete_remote_invocation(
                call_id,
                Err("the target player left before responding".to_owned()),
            );
        }
    }

    fn serve_blobs(&mut self, session: u64, blobs: Vec<asterune_game_protocol::BlobId>) {
        use asterune_game_core::blobs::{BlobHash, BlobKind};
        const PIECE: usize = 32 * 1024;
        if blobs.len() > asterune_game_protocol::MAX_BLOB_REQUEST {
            tracing::warn!(
                session,
                asked = blobs.len(),
                "A client asked for more blobs in one request than a request holds; the rest are not sent"
            );
        }
        let wanted: Vec<(BlobKind, BlobHash)> = blobs
            .iter()
            .take(asterune_game_protocol::MAX_BLOB_REQUEST)
            .filter_map(|(kind, hash)| Some((BlobKind::from_byte(*kind)?, BlobHash(*hash))))
            .collect();
        let store = asterune_game_core::blobs::project_store();
        let mut found: std::collections::HashMap<(BlobKind, BlobHash), std::sync::Arc<[u8]>> =
            std::collections::HashMap::new();
        let mut rest = std::collections::HashSet::new();
        for (kind, hash) in &wanted {
            match store
                .as_ref()
                .and_then(|store| store.read(*kind, *hash).ok())
            {
                Some(bytes) => {
                    found.insert((*kind, *hash), std::sync::Arc::from(bytes));
                }
                None => {
                    rest.insert((*kind, *hash));
                }
            }
        }
        if !rest.is_empty() {
            found.extend(asterune_game_core::serialize::blobs_in(
                self.world.borrow().instances(),
                &rest,
            ));
        }
        for (kind, hash) in wanted {
            let blob = (kind as u8, hash.0);
            let Some(bytes) = found.get(&(kind, hash)) else {
                tracing::warn!(%hash, "A client asked for a blob this server does not have");
                self.reliable(
                    session,
                    ServerMessage::Blob {
                        blob,
                        chunk_index: 0,
                        chunk_count: 0,
                        bytes: Vec::new(),
                    },
                );
                continue;
            };
            let mut pieces: Vec<&[u8]> = bytes.chunks(PIECE).collect();
            if pieces.is_empty() {
                pieces.push(&[]);
            }
            let count = pieces.len().max(1) as u32;
            for (index, piece) in pieces.into_iter().enumerate() {
                self.reliable(
                    session,
                    ServerMessage::Blob {
                        blob,
                        chunk_index: index as u32,
                        chunk_count: count,
                        bytes: piece.to_vec(),
                    },
                );
            }
        }
    }

    fn handle_join(&mut self, join: JoinRequest) {
        #[cfg(feature = "astra")]
        if let Err(reason) = self.scripts.filter_join(
            join.player_id,
            &join.username,
            join.address.as_deref(),
            &join.join_payload,
            self.max_players,
        ) {
            self.outbound.send(Outbound::Kick {
                session: join.session,
                code: "join_refused".into(),
                message: reason,
            });
            return;
        }
        let ours = asterune_game_core::blobs::project_dir();
        let reads_ours = match (&join.local_blobs, &ours) {
            (Some(theirs), Some(ours)) => {
                let theirs = std::path::Path::new(theirs);
                theirs == ours.as_path()
                    || matches!((asterune_fs::canonicalize(theirs), asterune_fs::canonicalize(ours)), (Ok(a), Ok(b)) if a == b)
            }
            _ => false,
        };
        if reads_ours || join.blob_cache {
            self.local_blob_players.insert(join.player_id);
        } else {
            self.local_blob_players.remove(&join.player_id);
        }
        self.instances.forget_player(join.player_id);
        self.world
            .borrow_mut()
            .entities_mut()
            .publisher_mut()
            .forget(join.player_id);
        if let Some(previous) = self.players.remove(&join.player_id) {
            self.rate_limits.remove(&previous.session);
            self.fail_script_invocations_for_session(previous.session);
            self.pointed_parts.remove(&join.player_id);
            self.scripts.set_click_hover(join.player_id, None);
            self.scripts.fire_player_removing(join.player_id);
            self.last_player_state.remove(&join.player_id);
            self.world.borrow_mut().remove_player(join.player_id);
            let _ = self.outbound.send(Outbound::Kick {
                session: previous.session,
                code: "duplicate_login".into(),
                message: "You rejoined this server from another client".into(),
            });
        } else if self.players.len() >= self.max_players {
            let _ = self.outbound.send(Outbound::Kick {
                session: join.session,
                code: "server_full".into(),
                message: "This game server is full".into(),
            });
            return;
        }

        let returning = self
            .world
            .borrow()
            .data_model
            .player_instance(join.player_id)
            .is_some();
        let announced = self.world.borrow().has_joined(join.player_id);
        self.outbound.send(Outbound::Admitted(join.session));
        let mut player = Player {
            address: join.address,
            session: join.session,
            username: join.username.clone(),
            joined_at: Instant::now(),
            last_heard: Instant::now(),
            join_payload: join.join_payload.clone(),
            relevant_bodies: Some(Default::default()),
            owned_samples: HashMap::new(),
            remote_strings: SharedStringDictionary::default(),
            outbound_remote_strings: SharedStringDictionary::default(),
        };
        #[cfg(feature = "astra")]
        self.scripts.set_player_connection(
            join.player_id,
            player.session,
            player.address.as_deref(),
            player.joined_at,
        );
        {
            let mut world = self.world.borrow_mut();
            if !returning {
                world.add_player(join.player_id, &join.username);
            }
            world.set_join_payload(join.player_id, join.join_payload.clone());
        }
        self.awaiting_rejoin.remove(&join.player_id);
        if !announced {
            self.scripts.fire_player_joining(join.player_id);
            self.scripts.fire_player_added(join.player_id);
        }

        let world = self.world.borrow();
        let mut players: Vec<PlayerSnapshot> = self
            .players
            .iter()
            .map(|(&id, p)| p.snapshot(id, &world))
            .collect();
        let own_snapshot = player.snapshot(join.player_id, &world);
        players.push(own_snapshot.clone());
        let view = JoinView::of(&world);
        let scene = world.scene_snapshot_for(&view.scene, join.player_id);
        drop(world);
        let remotes = view.remote_endpoints(&mut player.outbound_remote_strings);

        self.reliable(join.session, ServerMessage::Schema(self.schema.clone()));
        self.send_client_place(join.session, join.player_id);
        self.send_terrain_to(join.player_id, join.session);
        self.send_join_pages(join.session, &view, remotes, players);
        let delivery = self.replica_delivery();
        self.reliable(
            join.session,
            ServerMessage::SceneChanged { delivery, scene },
        );
        self.send_replicas_to(join.session, join.player_id);
        self.last_player_state
            .insert(join.player_id, own_snapshot.clone());
        self.broadcast_reliable(&ServerMessage::PlayerJoined(own_snapshot));
        self.players.insert(join.player_id, player);
        self.unsettled.insert(join.player_id);
    }
}

const MAX_REMOTE_ERROR_BYTES: usize = 1024;

fn bounded_error_message(mut message: String) -> String {
    if message.len() > MAX_REMOTE_ERROR_BYTES {
        let mut end = MAX_REMOTE_ERROR_BYTES;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
    }
    message
}

fn distance_to_box(point: Vec3, center: Vec3, rotation: glam::Quat, size: Vec3) -> f32 {
    let local = rotation.conjugate() * (point - center);
    let half = size * 0.5;
    let clamped = local.clamp(-half, half);
    local.distance(clamped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_reach_uses_box_distance() {
        let center = Vec3::ZERO;
        let long = Vec3::new(100.0, 1.0, 1.0);
        let side = distance_to_box(
            Vec3::new(0.0, 0.0, 50.0),
            center,
            glam::Quat::IDENTITY,
            long,
        );
        assert!((side - 49.5).abs() < 1e-3, "{side}");
        let end = distance_to_box(
            Vec3::new(60.0, 0.0, 0.0),
            center,
            glam::Quat::IDENTITY,
            long,
        );
        assert!((end - 10.0).abs() < 1e-3, "{end}");
        assert_eq!(
            distance_to_box(
                Vec3::new(10.0, 0.2, -0.2),
                center,
                glam::Quat::IDENTITY,
                long
            ),
            0.0
        );
        let corner = distance_to_box(
            Vec3::new(53.0, 4.5, 0.5),
            center,
            glam::Quat::IDENTITY,
            long,
        );
        assert!((corner - 5.0).abs() < 1e-3, "{corner}");
        let turned = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let side = distance_to_box(Vec3::new(50.0, 0.0, 0.0), center, turned, long);
        assert!((side - 49.5).abs() < 1e-3, "{side}");
        let end = distance_to_box(Vec3::new(0.0, 0.0, 60.0), center, turned, long);
        assert!((end - 10.0).abs() < 1e-3, "{end}");
    }

    #[test]
    fn remote_error_text_bounded() {
        let long = "é".repeat(2_000);
        let bounded = bounded_error_message(long);
        assert!(bounded.len() <= MAX_REMOTE_ERROR_BYTES);
        assert!(bounded.chars().all(|c| c == 'é'));
        assert_eq!(bounded_error_message("short".into()), "short");
    }
}
