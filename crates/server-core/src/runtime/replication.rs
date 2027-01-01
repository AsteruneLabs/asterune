use std::collections::{HashMap, HashSet};
use std::time::Instant;

use asterune_game_core::instance::ClassId;
use asterune_game_core::instance::terrain::TerrainField;
use asterune_game_core::instance::terrain::tiles::TileKey;
use asterune_game_core::session::RemoteScriptMessage;
use asterune_game_core::world::MotionKey;
use asterune_game_core::{NetworkOwner, World};
use asterune_game_protocol::replication::validate_remote_invocation;
use asterune_game_protocol::{
    BodyImpulse, BodyMotion, BreakNotice, CameraImpulse, PlayerSnapshot, RemoteAncestor,
    RemoteEndpointSnapshot, RemoteInvocation, RemoteValue, ServerMessage, Vec3 as NetVec3,
};
use asterune_net::{Delivery, Lane};
use glam::Vec3;

use crate::runtime::relevance::{Interest, Streaming};
use crate::runtime::remotes::{
    instance_is_client_visible, remote_ancestor_chain, remote_endpoint_state, resolve_remote_value,
};
use crate::runtime::types;
use crate::runtime::types::{Outbound, Runtime};

impl Runtime {
    pub(super) fn expire_rejoins(&mut self, now: Instant) {
        if self.awaiting_rejoin.is_empty() {
            return;
        }
        let gone: Vec<i64> = self
            .awaiting_rejoin
            .iter()
            .filter(|(_, deadline)| now >= **deadline)
            .map(|(player, _)| *player)
            .collect();
        for player in gone {
            self.awaiting_rejoin.remove(&player);
            if self.players.contains_key(&player) {
                continue;
            }
            tracing::info!("Player {player} did not rejoin the restarted server; they left");
            self.scripts.fire_player_removing(player);
            self.world.borrow_mut().remove_player(player);
        }
    }

    pub(super) fn process_kicks(&mut self) {
        let kicks = self.world.borrow_mut().take_kick_requests();
        for (player_id, message) in kicks {
            if let Some(player) = self.players.get(&player_id) {
                let _ = self.outbound.send(Outbound::Kick {
                    session: player.session,
                    code: "kicked".into(),
                    message,
                });
            }
        }
    }

    pub(super) fn replicate_world(&mut self) {
        self.replicate_terrain();
        self.replicate_water();
        self.replicate_scene();
        self.replicate_remotes();
        self.replicate_components();
        self.replicate_instances();
        self.replicate_players();
        self.replicate_entities();
        self.replicate_animation();
    }

    pub(super) fn receive_animation(
        &mut self,
        player_id: i64,
        session: u64,
        graphs: Vec<asterune_game_protocol::GraphUpdate>,
    ) {
        if self
            .players
            .get(&player_id)
            .is_none_or(|player| player.session != session)
        {
            return;
        }
        let controlled = self.world.borrow().controlled_by(player_id);
        for update in graphs {
            if Some(update.target) != controlled {
                continue;
            }
            self.animation_relay.hold(&update);
            self.animation_inbox.push((player_id, update));
        }
    }

    pub(super) fn replicate_animation(&mut self) {
        let (changes, snapshot, controls, released) = {
            let mut world = self.world.borrow_mut();
            let changes = world.graph_changes();
            let unsynced = self
                .players
                .keys()
                .any(|player| !self.animation_synced.contains(player));
            let snapshot = if unsynced {
                world.graph_snapshot()
            } else {
                Vec::new()
            };
            let controls: HashMap<i64, Option<u64>> = self
                .players
                .keys()
                .map(|player| (*player, world.controlled_by(*player)))
                .collect();
            let controlled: HashSet<u64> = controls.values().flatten().copied().collect();
            let released = self
                .animation_relay
                .retain(|target| controlled.contains(&target));
            (changes, snapshot, controls, released)
        };
        let inbox = std::mem::take(&mut self.animation_inbox);
        self.animation_synced
            .retain(|player| self.players.contains_key(player));
        if changes.is_empty()
            && inbox.is_empty()
            && released.is_empty()
            && self.animation_synced.len() == self.players.len()
        {
            return;
        }
        let delivery = self.replica_delivery();
        let players: Vec<(i64, u64)> = self
            .players
            .iter()
            .map(|(id, player)| (*id, player.session))
            .collect();
        for (player_id, session) in players {
            let own = controls.get(&player_id).copied().flatten();
            let graphs: Vec<asterune_game_protocol::GraphUpdate> =
                if self.animation_synced.insert(player_id) {
                    snapshot
                        .iter()
                        .chain(self.animation_relay.snapshot())
                        .filter(|update| Some(update.target) != own)
                        .cloned()
                        .collect()
                } else {
                    changes
                        .iter()
                        .chain(
                            inbox
                                .iter()
                                .filter(|(from, _)| *from != player_id)
                                .map(|(_, update)| update),
                        )
                        .chain(released.iter())
                        .filter(|update| Some(update.target) != own)
                        .cloned()
                        .collect()
                };
            if !graphs.is_empty() {
                self.reliable(session, ServerMessage::Animation { delivery, graphs });
            }
        }
    }

    pub(super) fn replicate_instances(&mut self) {
        let players: Vec<i64> = self.players.keys().copied().collect();
        self.instances.set_local_clients(
            players
                .iter()
                .any(|player| self.local_blob_players.contains(player)),
        );
        let out = self.instances.pass(&self.world.borrow(), &players);
        let delivery = self.replica_delivery();
        for (player_id, batches) in out {
            let Some(session) = self.players.get(&player_id).map(|player| player.session) else {
                continue;
            };
            let local = self.local_blob_players.contains(&player_id);
            for batch in batches {
                let (bytes, blobs) = match batch.local_bytes {
                    Some(local_bytes) if local => {
                        let blobs = asterune_game_core::serialize::blob_refs(&local_bytes)
                            .into_iter()
                            .map(|(kind, hash)| (kind as u8, hash.0))
                            .collect();
                        (local_bytes, blobs)
                    }
                    _ => (batch.bytes, Vec::new()),
                };
                self.reliable(
                    session,
                    ServerMessage::Instances {
                        delivery,
                        updates: batch.updates,
                        records: batch.records,
                        bytes,
                        blobs,
                    },
                );
            }
        }
        let settled: Vec<(i64, u64)> = self
            .unsettled
            .iter()
            .filter_map(|id| Some((*id, self.players.get(id)?.session)))
            .collect();
        for (player_id, session) in settled {
            self.unsettled.remove(&player_id);
            self.reliable(
                session,
                ServerMessage::Simulation {
                    delivery,
                    settings: self.world.borrow().simulation_settings(),
                },
            );
            self.reliable(session, ServerMessage::Replicated { delivery });
        }
    }

    pub(super) fn replicate_terrain(&mut self) {
        let messages = {
            let world = self.world.borrow();
            let Some(terrain) = world.terrain() else {
                return;
            };
            let field = &terrain.field;
            let stamp = (field.generation(), field.revision());
            if stamp == self.terrain.stamp {
                return;
            }
            self.terrain.stamp = stamp;
            let keys = field.differing_tiles(&self.terrain.sent);
            if keys.is_empty() {
                return;
            }
            let players: Vec<i64> = self.players.keys().copied().collect();
            let messages = terrain_messages(&world, &players, field, keys, self.replica_delivery());
            self.terrain.sent = field.clone();
            messages
        };
        for message in messages {
            self.broadcast_reliable(&message);
        }
    }

    pub(super) fn replicate_water(&mut self) {
        const EVERY: f64 = 0.1;
        const NEWS: usize = 2048;
        const PART: usize = 32 * 1024;
        if !self.terrain.water_owed.is_empty() {
            let whole = self.world.borrow_mut().waters_mut().told_whole(PART);
            if let Some(whole) = whole {
                let delivery = self.replica_delivery();
                for session in std::mem::take(&mut self.terrain.water_owed) {
                    for part in &whole {
                        let bodies = vec![part.clone()];
                        self.reliable(session, ServerMessage::Water { delivery, bodies });
                    }
                }
            }
        }
        let bodies = {
            let mut world = self.world.borrow_mut();
            let now = world.clock();
            world.waters_mut().news(now, EVERY, NEWS)
        };
        if !bodies.is_empty() {
            let delivery = self.replica_delivery();
            self.broadcast_reliable(&ServerMessage::Water { delivery, bodies });
        }
    }

    pub(super) fn send_terrain_to(&mut self, player_id: i64, session: u64) {
        self.terrain.water_owed.push(session);
        let keys = self.terrain.sent.differing_tiles(&self.terrain.loaded);
        if keys.is_empty() {
            return;
        }
        let messages = terrain_messages(
            &self.world.borrow(),
            &[player_id],
            &self.terrain.sent,
            keys,
            self.replica_delivery(),
        );
        for message in messages {
            self.reliable(session, message);
        }
    }

    pub(super) fn replicate_remotes(&mut self) {
        let current = remote_endpoint_state(&self.world.borrow());
        for (&id, remote) in &current {
            if self.last_remotes.get(&id) != Some(remote) {
                let chain = remote_ancestor_chain(&self.world.borrow(), id);
                let outbound: Vec<_> = self
                    .players
                    .values_mut()
                    .map(|player| {
                        (
                            player.session,
                            RemoteEndpointSnapshot {
                                id,
                                class: remote.class,
                                name: player.outbound_remote_strings.encode(&remote.name),
                                parent: remote.parent,
                                qos: remote.qos,
                                ancestors: chain
                                    .iter()
                                    .map(|(id, name, parent)| RemoteAncestor {
                                        id: *id,
                                        name: player.outbound_remote_strings.encode(name),
                                        parent: *parent,
                                    })
                                    .collect(),
                            },
                        )
                    })
                    .collect();
                for (session, snapshot) in outbound {
                    self.reliable(session, ServerMessage::NewRemote(snapshot));
                }
            }
        }
        let deleted: Vec<_> = self
            .last_remotes
            .keys()
            .filter(|id| !current.contains_key(id))
            .copied()
            .collect();
        if !deleted.is_empty() {
            self.broadcast_reliable(&ServerMessage::DeleteInstances(deleted));
        }
        self.last_remotes = current;
    }

    pub(super) fn replicate_components(&mut self) {
        let started = Instant::now();
        let output = self.replicas.pass(&mut self.world.borrow_mut());
        if output.is_empty() {
            return;
        }
        let sessions: Vec<(i64, u64)> = self
            .replicas
            .joined()
            .filter_map(|player| Some((player, self.players.get(&player)?.session)))
            .collect();
        if output.only.is_empty() {
            let message = ServerMessage::Components {
                delivery: self.replica_delivery(),
                update: output.all,
            };
            let Ok(payload) = asterune_game_protocol::encode(&message) else {
                tracing::warn!("Failed to serialize component update");
                return;
            };
            let _ = self.outbound.send(Outbound::Broadcast {
                targets: sessions.iter().map(|(_, session)| *session).collect(),
                payloads: vec![payload.into()],
                delivery: types::delivery_for(&message),
            });
        } else {
            for (player, session) in sessions {
                let update = output.for_player(player);
                if !update.is_empty() {
                    let delivery = self.replica_delivery();
                    self.reliable(session, ServerMessage::Components { delivery, update });
                }
            }
        }
        tracing::trace!(elapsed = ?started.elapsed(), "Component replication pass");
    }

    pub(super) fn replicate_entities(&mut self) {
        use asterune_game_core::entities::net::SERVER_BYTES_PER_SECOND;
        let passes_per_second = self.replication_rate;
        let budget = SERVER_BYTES_PER_SECOND / passes_per_second as usize;
        let delivery = self.replica_delivery();
        let players: Vec<(i64, u64)> = self
            .players
            .iter()
            .map(|(&id, player)| (id, player.session))
            .collect();
        let payloads = {
            let mut world = self.world.borrow_mut();
            let foliage = world.entities_mut().publisher_mut().take_foliage_payload();
            let requests: Vec<(i64, Option<Vec3>)> = players
                .iter()
                .map(|&(player_id, _)| (player_id, world.focus_position(player_id)))
                .collect();
            let mut payloads = world.entities_mut().publish_all(&requests, budget);
            for bytes in &mut payloads {
                bytes.extend_from_slice(&foliage);
            }
            payloads
        };
        for ((_, session), bytes) in players.into_iter().zip(payloads) {
            if !bytes.is_empty() {
                self.reliable(session, ServerMessage::Entities { delivery, bytes });
            }
        }
    }

    pub(super) fn send_replicas_to(&mut self, session: u64, player_id: i64) {
        let update = self.replicas.join(&self.world.borrow(), player_id);
        if !update.is_empty() {
            let delivery = self.replica_delivery();
            self.reliable(session, ServerMessage::Components { delivery, update });
        }
    }

    pub(super) fn replica_delivery(&self) -> u32 {
        if self.client_place.is_empty() {
            0
        } else {
            self.place_delivery.to_wire()
        }
    }

    pub(super) fn replicate_scene(&mut self) {
        let world = self.world.borrow();
        let scene = world.scene_snapshot();
        let rules = world.replication_rules().revision();
        if scene == self.last_scene
            && (!world.has_replication_audiences() || rules == self.last_scene_rules)
        {
            return;
        }
        if world.has_replication_audiences() {
            for (&player_id, player) in &self.players {
                let theirs = world.scene_snapshot_for(&scene, player_id);
                let delivery = self.replica_delivery();
                self.reliable(
                    player.session,
                    ServerMessage::SceneChanged {
                        delivery,
                        scene: theirs,
                    },
                );
            }
        } else {
            let delivery = self.replica_delivery();
            self.broadcast_reliable(&ServerMessage::SceneChanged {
                delivery,
                scene: scene.clone(),
            });
        }
        drop(world);
        self.last_scene = scene;
        self.last_scene_rules = rules;
    }

    pub(super) fn replicate_authored_motion(&self, before: Vec<MotionKey>) {
        let motion: Vec<BodyMotion> = {
            let world = self.world.borrow();
            world
                .player_owned_motion()
                .into_iter()
                .filter(|key| {
                    !self.client_authored_parts.contains(&key.id)
                        && before
                            .binary_search_by_key(&key.id, |held| held.id)
                            .map_or(true, |index| before[index] != *key)
                })
                .filter_map(|key| world.body_state(key.id))
                .map(|state| state.to_motion())
                .collect()
        };
        self.correct_owners(motion);
    }

    fn correct_owners(&self, motion: Vec<BodyMotion>) {
        let mut by_session: HashMap<u64, Vec<BodyMotion>> = HashMap::new();
        for body in motion {
            if let Some(id) = body.network_owner
                && self.world.borrow().audience_admits(body.body, id)
                && let Some(owner) = self.players.get(&id)
            {
                by_session.entry(owner.session).or_default().push(body);
            }
        }
        for (session, bodies) in by_session {
            self.reliable(
                session,
                ServerMessage::AuthoritativeMotion {
                    delivery: self.replica_delivery(),
                    bodies,
                },
            );
        }
    }

    pub(super) fn owned_motion(&self) -> Vec<MotionKey> {
        self.world.borrow().player_owned_motion()
    }

    pub(super) fn replicate_remote_impulses(&mut self) {
        let impulses = self.world.borrow_mut().drain_remote_impulses();
        if impulses.is_empty() {
            return;
        }
        let world = self.world.borrow();
        let mut by_session: HashMap<u64, Vec<BodyImpulse>> = HashMap::new();
        for impulse in impulses {
            let NetworkOwner::Player(id) = impulse.owner else {
                continue;
            };
            let Some(player) = self.players.get(&id) else {
                continue;
            };
            if world.body_owner(impulse.body) != Some(impulse.owner)
                || !world.audience_admits(impulse.body, id)
            {
                continue;
            }
            let Some(epoch) = world.body_epoch(impulse.body) else {
                continue;
            };
            by_session
                .entry(player.session)
                .or_default()
                .push(BodyImpulse {
                    body: impulse.body,
                    epoch,
                    delta_velocity: NetVec3(impulse.delta_velocity.to_array()),
                    delta_rot_velocity: NetVec3(impulse.delta_rot_velocity.to_array()),
                });
        }
        for (session, impulses) in by_session {
            self.reliable(
                session,
                ServerMessage::Impulses {
                    delivery: self.replica_delivery(),
                    impulses,
                },
            );
        }
    }

    pub(super) fn replicate_camera_impulses(&mut self) {
        let impulses = self.world.borrow_mut().drain_camera_impulses();
        if impulses.is_empty() {
            return;
        }
        let impulses = impulses
            .into_iter()
            .map(|(source, force)| CameraImpulse { source, force })
            .collect();
        self.broadcast_reliable(&ServerMessage::CameraImpulses(impulses));
    }

    pub(super) fn replicate_breaks(&mut self) {
        let breaks: Vec<BreakNotice> = {
            let world = self.world.borrow();
            let log = world.break_events();
            let breaks = log
                .since(self.break_cursor)
                .map(|event| BreakNotice {
                    object: event.object,
                    pieces: event.pieces,
                    position: NetVec3(event.position.to_array()),
                })
                .collect();
            self.break_cursor = log.end();
            breaks
        };
        if !breaks.is_empty() {
            self.broadcast_reliable(&ServerMessage::Breaks(breaks));
        }
    }

    fn replicate_players(&mut self) {
        let world = self.world.borrow();
        let snapshots: Vec<PlayerSnapshot> = self
            .players
            .iter()
            .map(|(&id, p)| p.snapshot(id, &world))
            .collect();
        drop(world);
        for snapshot in &snapshots {
            let unchanged = self
                .last_player_state
                .get(&snapshot.id)
                .is_some_and(|previous| {
                    asterune_game_protocol::player_state_unchanged(previous, snapshot)
                });
            if unchanged {
                continue;
            }
            self.last_player_state.insert(snapshot.id, snapshot.clone());
            self.broadcast_reliable(&ServerMessage::PlayerStateChanged(snapshot.clone()));
        }
    }

    pub(super) fn broadcast_physics(&mut self, tick: u64, rate: u16) {
        use asterune_game_protocol::replication::MotionDelta;
        let world = self.world.borrow();
        let full = world.simulation_settings().motion_replication == crate::MotionReplication::Full;
        let bodies = world.replicated_bodies();
        let interest = self.interest(&world, &bodies);
        drop(world);
        self.motion_round = self.motion_round.wrapping_add(1);
        let mut current = HashMap::with_capacity(bodies.len());
        let delivery = self.replica_delivery();
        let mut handoffs: HashMap<u64, Vec<BodyMotion>> = HashMap::new();
        let mut parts = Vec::new();
        for body in &bodies {
            let last = self.last_physics.get(&body.id);
            let delta = MotionDelta::next(last, body.to_motion());
            let previous = last.and_then(|last| last.motion.network_owner);
            let owner = delta.motion.network_owner;
            if previous != owner || last.is_some_and(|last| last.motion.epoch != delta.motion.epoch)
            {
                for id in [previous.filter(|last| Some(*last) != owner), owner]
                    .into_iter()
                    .flatten()
                {
                    if let Some(player) = self.players.get(&id)
                        && interest
                            .as_ref()
                            .is_none_or(|scope| scope.admits(id, body.id))
                    {
                        handoffs
                            .entry(player.session)
                            .or_default()
                            .push(delta.motion);
                    }
                }
            }
            if interest.is_none() && (full || delta.due(self.motion_round, u64::from(rate))) {
                parts.push(delta.motion);
            }
            current.insert(body.id, delta);
        }
        self.metrics
            .replicated_parts
            .store(current.len() as u64, std::sync::atomic::Ordering::Relaxed);
        for (&id, player) in &mut self.players {
            player.owned_samples.retain(|body, sample| {
                current.get(body).is_some_and(|delta| {
                    delta.motion.network_owner == Some(id) && delta.motion.epoch == sample.epoch
                })
            });
        }

        for (session, bodies) in handoffs {
            self.outbound.send(Outbound::Message {
                session,
                message: ServerMessage::Physics {
                    delivery,
                    server_tick: tick,
                    bodies,
                },
                delivery: Delivery::ReliableOrdered(Lane::STATE),
            });
        }
        if let Some(interest) = &interest {
            for (&id, player) in &mut self.players {
                let mut visible = HashSet::new();
                let mut updates = Vec::new();
                for body in &bodies {
                    let delta = &current[&body.id];
                    let owned = delta.motion.network_owner == Some(id);
                    if !interest.part_reaches(id, body.id, body.world.position)
                        && !(owned && interest.admits(id, body.id))
                    {
                        continue;
                    }
                    visible.insert(body.id);
                    let entered = player
                        .relevant_bodies
                        .as_ref()
                        .is_some_and(|old| !old.contains(&body.id));
                    if full || entered || delta.due(self.motion_round, u64::from(rate)) {
                        updates.push(delta.motion);
                    }
                }
                player.relevant_bodies = Some(visible);
                Self::send_motion(
                    &self.outbound,
                    delivery,
                    tick,
                    vec![player.session],
                    &updates,
                );
            }
        } else {
            let mut joining = Vec::new();
            let mut following = Vec::new();
            for player in self.players.values_mut() {
                if player.relevant_bodies.take().is_some() {
                    joining.push(player.session);
                } else {
                    following.push(player.session);
                }
            }
            if !joining.is_empty() {
                let all: Vec<_> = bodies.iter().map(|body| current[&body.id].motion).collect();
                Self::send_motion(&self.outbound, delivery, tick, joining, &all);
            }
            Self::send_motion(&self.outbound, delivery, tick, following, &parts);
        }
        self.last_physics = current;
    }

    fn send_motion(
        outbound: &types::OutboundTx,
        delivery: u32,
        tick: u64,
        targets: Vec<u64>,
        parts: &[BodyMotion],
    ) {
        if targets.is_empty() || parts.is_empty() {
            return;
        }
        let mut payloads: Vec<std::sync::Arc<[u8]>> = Vec::new();
        let push = |message: &ServerMessage, payloads: &mut Vec<std::sync::Arc<[u8]>>| {
            match asterune_game_protocol::encode(message) {
                Ok(payload) => payloads.push(payload.into()),
                Err(error) => tracing::warn!(%error, "Failed to serialize physics batch"),
            }
        };
        let mut oversize: Vec<std::sync::Arc<[u8]>> = Vec::new();
        let batched = asterune_game_protocol::batch_within_datagram(parts);
        for batch in batched.batches {
            push(
                &ServerMessage::Physics {
                    delivery,
                    server_tick: tick,
                    bodies: batch.to_vec(),
                },
                &mut payloads,
            );
        }
        for part in batched.oversize {
            push(
                &ServerMessage::Physics {
                    delivery,
                    server_tick: tick,
                    bodies: vec![*part],
                },
                &mut oversize,
            );
        }
        if !oversize.is_empty() {
            tracing::warn!(
                count = oversize.len(),
                "Physics items larger than a datagram sent reliably"
            );
            let _ = outbound.send(Outbound::Broadcast {
                targets: targets.clone(),
                payloads: oversize,
                delivery: Delivery::ReliableOrdered(Lane::STATE),
            });
        }
        if payloads.is_empty() {
            return;
        }
        let _ = outbound.send(Outbound::Broadcast {
            targets,
            payloads,
            delivery: Delivery::Unreliable(Lane::GAMEPLAY),
        });
    }

    fn interest(
        &self,
        world: &World,
        bodies: &[asterune_game_core::world::BodyState],
    ) -> Option<Interest> {
        let streaming = Streaming::of(&world.data_model.world_record());
        if !streaming.enabled && world.replication_rules().is_empty() {
            return None;
        }
        Some(Interest::of(
            world,
            streaming,
            self.players.keys().copied(),
            bodies.iter().map(|body| body.id),
        ))
    }

    pub(super) fn valid_remote_sender(
        &self,
        player_id: i64,
        session: u64,
        invocation: &RemoteInvocation,
        arguments: &[asterune_game_protocol::RemoteValue],
        expected_class: ClassId,
    ) -> bool {
        if !self.is_current_session(player_id, session) {
            return false;
        }
        let world = self.world.borrow();
        let resolved = RemoteInvocation {
            arguments: arguments.to_vec(),
            ..invocation.clone()
        };
        validate_remote_invocation(
            &self.schema,
            &resolved,
            |id| {
                world
                    .node(id)
                    .is_some_and(|node| node.class == expected_class)
                    && instance_is_client_visible(&world, id)
            },
            |id| instance_is_client_visible(&world, id),
        )
        .is_ok()
    }

    pub(super) fn resolve_remote_arguments(
        &mut self,
        player_id: i64,
        session: u64,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) -> Option<Vec<asterune_game_protocol::RemoteValue>> {
        let player = self
            .players
            .get_mut(&player_id)
            .filter(|player| player.session == session)?;
        let dictionary = &mut player.remote_strings;
        arguments
            .iter()
            .map(|value| resolve_remote_value(dictionary, value))
            .collect::<std::result::Result<_, _>>()
            .ok()
    }

    pub(super) fn flush_script_remotes(&mut self) {
        let native = self.world.borrow_mut().drain_remote_messages();
        #[cfg(feature = "astra")]
        let scripted = self.scripts.drain_remote_messages();
        #[cfg(not(feature = "astra"))]
        let scripted = Vec::new();
        for message in native.into_iter().chain(scripted) {
            if message.function {
                #[cfg(feature = "astra")]
                self.dispatch_script_invocation(message);
                continue;
            }
            if message.to_server {
                continue;
            }
            let world = self.world.borrow();
            let Some(node) = world.node(message.instance_id) else {
                continue;
            };
            let delivery = super::remotes::remote_qos(node).delivery();
            let targets: Vec<_> = match message.player_id {
                Some(id) => self
                    .players
                    .get(&id)
                    .filter(|_| world.audience_admits(message.instance_id, id))
                    .map(|player| player.session)
                    .into_iter()
                    .collect(),
                None => self
                    .players
                    .iter()
                    .filter(|(id, _)| world.audience_admits(message.instance_id, **id))
                    .map(|(_, player)| player.session)
                    .collect(),
            };
            drop(world);
            if targets.is_empty() {
                continue;
            }
            let Ok(event) = RemoteInvocation::event(
                message.instance_id,
                self.schema.event_id("OnClientEvent").unwrap_or_default(),
                &message.arguments,
            ) else {
                continue;
            };
            let Ok(payload) = asterune_game_protocol::encode(&ServerMessage::RemoteEvent(event))
            else {
                continue;
            };
            let _ = self.outbound.send(Outbound::Broadcast {
                targets,
                payloads: vec![payload.into()],
                delivery,
            });
        }
    }

    pub(crate) fn flush_script_invocations(&mut self) {
        let native = self.world.borrow_mut().drain_invocation_answers();
        for (call, result) in native {
            let Some((session, call_id)) = self
                .inbound_invocations
                .remove(&(call | super::types::NATIVE_INVOCATION))
            else {
                continue;
            };
            let result = self.encode_reply(session, result);
            self.reliable(
                session,
                ServerMessage::RemoteFunctionResult { call_id, result },
            );
        }
        #[cfg(feature = "astra")]
        for finished in self.scripts.drain_remote_invocation_results() {
            let Some((session, call_id)) = self.inbound_invocations.remove(&finished.call_id)
            else {
                continue;
            };
            let result = self.encode_reply(session, finished.result);
            self.reliable(
                session,
                ServerMessage::RemoteFunctionResult { call_id, result },
            );
        }
    }

    fn encode_reply(
        &mut self,
        session: u64,
        result: std::result::Result<Vec<RemoteValue>, String>,
    ) -> std::result::Result<Vec<RemoteValue>, String> {
        let values = result?;
        let Some(player) = self
            .players
            .values_mut()
            .find(|player| player.session == session)
        else {
            return Err("the player left before the answer".to_owned());
        };
        values
            .iter()
            .map(|value| player.outbound_remote_strings.encode_value(value))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(str::to_owned)
    }

    pub(super) fn flush_http_requests(&mut self) {
        self.providers.settle_http(&mut self.world.borrow_mut());
    }

    #[cfg(feature = "astra")]
    fn dispatch_script_invocation(&mut self, message: RemoteScriptMessage) {
        let Some(player_id) = message.player_id else {
            self.scripts.complete_remote_invocation(
                message.call_id,
                Err("InvokeClient requires a Player target".to_owned()),
            );
            return;
        };
        let encoded = self.players.get_mut(&player_id).map(|player| {
            let session = player.session;
            let arguments = message
                .arguments
                .iter()
                .map(|value| player.outbound_remote_strings.encode_value(value))
                .collect::<std::result::Result<Vec<_>, _>>();
            (session, arguments)
        });
        match encoded {
            Some((session, Ok(arguments))) => {
                let event_id = self.schema.event_id("OnClientInvoke").unwrap_or_default();
                self.script_invocations.insert(message.call_id, session);
                self.reliable(
                    session,
                    ServerMessage::RemoteFunction(RemoteInvocation {
                        instance_id: message.instance_id,
                        event_id,
                        call_id: message.call_id,
                        arguments,
                    }),
                );
            }
            Some((_, Err(_))) => self.scripts.complete_remote_invocation(
                message.call_id,
                Err("failed to encode invocation arguments".to_owned()),
            ),
            None => self.scripts.complete_remote_invocation(
                message.call_id,
                Err("the target player is not in this server".to_owned()),
            ),
        }
    }

    pub(super) fn apply_owned_physics(
        &mut self,
        player_id: i64,
        session: u64,
        sequence: u32,
        snapshots: &[BodyMotion],
        now: Instant,
    ) {
        let Some(player) = self.players.get_mut(&player_id) else {
            return;
        };
        if player.session != session || snapshots.len() > MAX_OWNED_SNAPSHOTS_PER_MESSAGE {
            return;
        }
        let mut seen: Vec<u64> = Vec::with_capacity(snapshots.len());
        for snapshot in snapshots {
            if seen.contains(&snapshot.body) {
                return;
            }
            seen.push(snapshot.body);
        }
        let mut written: Vec<u64> = Vec::new();
        let mut corrections = Vec::new();
        let mut world = self.world.borrow_mut();
        for snapshot in snapshots {
            let (position, rotation) = snapshot.transform.parts();
            let values_finite = position
                .0
                .iter()
                .chain(rotation.0.iter())
                .chain(snapshot.velocity.0.iter())
                .chain(snapshot.rot_velocity.0.iter())
                .all(|value| value.is_finite());
            let Some(part) = world.body_state(snapshot.body) else {
                player.owned_samples.remove(&snapshot.body);
                continue;
            };
            if part.owner != NetworkOwner::Player(player_id)
                || !world.audience_admits(snapshot.body, player_id)
                || snapshot.epoch != part.epoch
                || snapshot.topology != part.topology
            {
                continue;
            }
            let previous = player
                .owned_samples
                .get(&snapshot.body)
                .filter(|last| last.epoch == part.epoch);
            if previous.is_some_and(|last| {
                !(1..0x8000_0000).contains(&sequence.wrapping_sub(last.sequence))
            }) {
                continue;
            }
            if !values_finite {
                corrections.push(part.to_motion());
                continue;
            }
            let new_position = Vec3::from_array(position.0);
            let reported_velocity = Vec3::from_array(snapshot.velocity.0);
            let reported_rot_velocity = Vec3::from_array(snapshot.rot_velocity.0);
            let rotation = glam::Quat::from_array(rotation.0);
            let new_rotation = if rotation.is_finite() && rotation.length_squared() > 1e-12 {
                rotation.normalize()
            } else {
                glam::Quat::IDENTITY
            };
            let (envelope, angular_envelope) = match previous {
                Some(last) => {
                    let dt = now
                        .saturating_duration_since(last.at)
                        .as_secs_f32()
                        .min(1.0);
                    let speed = reported_velocity
                        .length()
                        .max(part.linear.length())
                        .max(OWNED_PART_FLOOR_VELOCITY);
                    let spin = reported_rot_velocity
                        .length()
                        .max(part.angular.length())
                        .max(OWNED_PART_FLOOR_ANGULAR_VELOCITY);
                    (
                        (speed * dt + OWNED_PART_STEP_SLACK).min(OWNED_PART_MAX_STEP),
                        (spin * dt + OWNED_PART_TURN_SLACK_RADIANS).min(std::f32::consts::PI),
                    )
                }
                None => (OWNED_PART_MAX_STEP, std::f32::consts::PI),
            };
            let step = (new_position - part.world.position).length();
            let turn = part.world.rotation.angle_between(new_rotation);
            if step > envelope
                || turn > angular_envelope
                || reported_velocity.length() > OWNED_PART_MAX_VELOCITY
                || reported_rot_velocity.length() > OWNED_PART_MAX_ANGULAR_VELOCITY
            {
                corrections.push(part.to_motion());
                continue;
            }
            world.apply_body_motion(
                snapshot.body,
                asterune_game_core::instance::object::Pose::new(new_position, new_rotation),
                reported_velocity,
                reported_rot_velocity,
            );
            player.owned_samples.insert(
                snapshot.body,
                types::OwnedSample {
                    sequence,
                    epoch: part.epoch,
                    at: now,
                },
            );
            written.push(snapshot.body);
        }
        drop(world);
        self.client_authored_parts.extend(written);
        self.correct_owners(corrections);
    }
}

const MAX_OWNED_SNAPSHOTS_PER_MESSAGE: usize = 64;
const OWNED_PART_MAX_STEP: f32 = 16.8;
const OWNED_PART_MAX_VELOCITY: f32 = 140.0;
const OWNED_PART_STEP_SLACK: f32 = 2.8;
const OWNED_PART_FLOOR_VELOCITY: f32 = 14.0;
const OWNED_PART_MAX_ANGULAR_VELOCITY: f32 = 100.0;
const OWNED_PART_TURN_SLACK_RADIANS: f32 = 0.35;
const OWNED_PART_FLOOR_ANGULAR_VELOCITY: f32 = 2.0;

const TERRAIN_MESSAGE_BYTES: usize = 48 * 1024;

fn terrain_messages(
    world: &asterune_game_core::World,
    players: &[i64],
    field: &TerrainField,
    mut keys: Vec<TileKey>,
    delivery: u32,
) -> Vec<ServerMessage> {
    let people: Vec<glam::Vec3> = players
        .iter()
        .filter_map(|player| world.focus_position(*player))
        .collect();
    keys.sort_by_cached_key(|key| {
        let (min, max) = key.bounds();
        let nearest = people
            .iter()
            .map(|at| at.distance_squared(at.clamp(min, max)))
            .fold(f32::INFINITY, f32::min);
        nearest.to_bits()
    });
    field
        .encode_batches(&keys, TERRAIN_MESSAGE_BYTES)
        .into_iter()
        .map(|tiles| ServerMessage::TerrainTiles { delivery, tiles })
        .collect()
}
