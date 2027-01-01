pub(super) mod blobs;
pub(super) mod delivery;
mod physics;
mod place;
mod players;
mod remotes;
mod replication;

use crate::app::state::EngineState;
use crate::network::{NetEvent, NetworkClient};
use anyhow::Result;
use asterune_game_core::world::instance_replica::InstanceBatch;
use asterune_game_protocol::{BlobId, ServerMessage};
use asterune_platform::time::{Duration, Instant};
use delivery::{PlaceContentChunk, Update};
use glam::Vec3;

impl EngineState {
    pub(in crate::app) fn close_network(&mut self) {
        if let Some(network) = self.network.take() {
            network.close();
        }
        self.net_sync = Default::default();
        self.controlled_prediction = None;
        self.session.connected = false;
        self.session.place_progress = None;
    }

    pub(super) fn poll_network(&mut self) -> Result<()> {
        const NET_POLL_BUDGET: Duration = Duration::from_millis(4);

        let started = Instant::now();
        while let Some(event) = self.network.as_ref().and_then(NetworkClient::try_recv) {
            match event {
                NetEvent::Connected { player_id, .. } => {
                    tracing::info!("Connected to server as player {player_id}");
                    self.local_player_id = player_id;
                    self.net_sync = Default::default();
                    self.controlled_prediction = None;
                    self.world.borrow_mut().set_local_player_id(Some(player_id));
                    self.world.borrow_mut().set_networked(true);
                    self.session.connected = true;
                }
                NetEvent::Disconnected { reason } => {
                    tracing::warn!("Disconnected from server: {reason}");
                    self.close_network();
                    self.session.disconnected_reason = Some(reason);
                    break;
                }
                NetEvent::Message(message) => self.apply_server_message(message),
            }
            if started.elapsed() >= NET_POLL_BUDGET {
                break;
            }
        }
        #[cfg(all(target_family = "wasm", feature = "net-udp"))]
        self.take_kept_blobs();
        if let Some(network) = &self.network {
            match self.net_sync.blobs.retry(started) {
                Ok(request) => request_blobs(network, request),
                Err(reason) => {
                    self.close_network();
                    self.session.disconnected_reason = Some(reason.into());
                }
            }
        }
        self.retry_replicas();
        self.world.borrow_mut().settle_instance_parents();
        self.tell_waters();
        Ok(())
    }

    fn apply_server_message(&mut self, message: ServerMessage) {
        let message = match message {
            ServerMessage::Blob {
                blob,
                chunk_index,
                chunk_count,
                bytes,
            } => {
                self.receive_blob(blob, chunk_index, chunk_count, bytes);
                return;
            }
            message => message,
        };
        let current = self.net_sync.delivery.current();
        if let Some(request) = self.net_sync.blobs.hold(&message, current) {
            self.fetch_blobs(request);
            return;
        }
        self.apply_ready_message(message);
    }

    fn receive_blob(&mut self, blob: BlobId, index: u32, count: u32, bytes: Vec<u8>) {
        let released = self.net_sync.blobs.receive(blob, index, count, bytes);
        self.fetch_blobs(released.request);
        for ready in released.ready {
            self.apply_ready_message(ready);
        }
    }

    fn fetch_blobs(&self, blobs: Vec<BlobId>) {
        if blobs.is_empty() {
            return;
        }
        #[cfg(all(target_family = "wasm", feature = "net-udp"))]
        crate::web::received::look_for(blobs);
        #[cfg(not(all(target_family = "wasm", feature = "net-udp")))]
        if let Some(network) = &self.network {
            request_blobs(network, blobs);
        }
    }

    #[cfg(all(target_family = "wasm", feature = "net-udp"))]
    fn take_kept_blobs(&mut self) {
        let mut lacking = Vec::new();
        for (blob, bytes) in crate::web::received::answers() {
            match bytes {
                Some(bytes) => self.receive_blob(blob, 0, 1, bytes),
                None => lacking.push(blob),
            }
        }
        if let Some(network) = &self.network {
            request_blobs(network, lacking);
        }
    }

    fn apply_ready_message(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::Schema(schema) => {
                if schema.validate().is_ok() {
                    self.net_sync.schema = Some(schema);
                } else {
                    tracing::error!("Server sent an invalid replication schema; disconnecting");
                    self.close_network();
                    self.session.disconnected_reason =
                        Some("server sent an invalid replication schema".into());
                }
            }
            ServerMessage::PlaceContent {
                place_id,
                place_key,
                delivery,
                chunk_index,
                chunk_count,
                arrival_data,
                arrival_spawn,
                from_place,
                session,
                places,
                content_ids,
                bytes,
                blobs: _,
                packages,
                natives_left_out,
            } => self.apply_place_content(PlaceContentChunk {
                place_id,
                place_key,
                delivery,
                chunk_index,
                chunk_count,
                arrival_data,
                arrival_spawn,
                from_place,
                session,
                places,
                content_ids,
                bytes,
                packages,
                natives_left_out,
            }),
            ServerMessage::JoinData {
                gravity,
                remotes,
                players,
            } => {
                tracing::info!("Join data received ({} players)", players.len());
                self.session.join_loaded = true;
                self.release_place_scripts_when_settled();
                self.session.place_progress = None;
                self.net_sync.replica_mirror.parts_arrived();
                self.world.borrow_mut().gravity = gravity;
                for remote in remotes {
                    self.apply_remote_endpoint(remote);
                }
                self.apply_joined_players(players);
            }
            ServerMessage::JoinDataPage {
                join_id: _,
                page_index,
                page_count,
                gravity,
                remotes,
                players,
            } => self.apply_join_page(page_index, page_count, gravity, remotes, players),
            ServerMessage::AuthoritativeMotion { delivery, bodies } => {
                self.receive_update(delivery, Update::AuthoritativeMotion(bodies));
            }
            ServerMessage::Predicted {
                delivery,
                object,
                state,
            } => {
                self.receive_update(delivery, Update::Predicted(object, state));
            }
            ServerMessage::Impulses { delivery, impulses } => {
                self.receive_update(delivery, Update::Impulses(impulses));
            }
            ServerMessage::CameraImpulses(impulses) => {
                let mut world = self.world.borrow_mut();
                for impulse in impulses {
                    world.generate_impulse(impulse.source, impulse.force);
                }
            }
            ServerMessage::Breaks(breaks) => {
                let mut world = self.world.borrow_mut();
                for notice in breaks {
                    world.hear_break(asterune_game_core::world::BreakEvent {
                        object: notice.object,
                        pieces: notice.pieces,
                        position: Vec3::from_array(notice.position.0),
                    });
                }
            }
            ServerMessage::SceneChanged { delivery, scene } => {
                self.receive_update(delivery, Update::Scene(scene));
            }
            ServerMessage::NewRemote(remote) => self.apply_remote_endpoint(remote),
            ServerMessage::DeleteInstances(ids) => {
                self.net_sync.replica_mirror.forget(&ids);
                let mut world = self.world.borrow_mut();
                for id in ids {
                    world.clear_remote_motion(id);
                    self.net_sync.owned_physics_sent.remove(&id);
                    self.net_sync.motion_inbox.forget(id);
                    if world.node(id).is_some() {
                        let _ = world.instances_mut().destroy(id);
                    }
                }
            }
            ServerMessage::PlayerJoined(snapshot) => self.insert_player(&snapshot),
            ServerMessage::TerrainTiles { delivery, tiles } => {
                self.receive_update(delivery, Update::Terrain(tiles))
            }
            ServerMessage::Water { delivery, bodies } => {
                self.receive_update(delivery, Update::Water(bodies))
            }
            ServerMessage::Instances {
                delivery,
                updates,
                records,
                bytes,
                blobs: _,
            } => {
                self.receive_update(
                    delivery,
                    Update::Instances(InstanceBatch {
                        updates,
                        records,
                        bytes,
                        local_bytes: None,
                    }),
                );
            }
            ServerMessage::Components { delivery, update } => {
                self.receive_update(delivery, Update::Components(update));
            }
            ServerMessage::Entities { delivery, bytes } => {
                self.receive_update(delivery, Update::Entities(bytes));
            }
            ServerMessage::Animation { delivery, graphs } => {
                self.receive_update(delivery, Update::Animation(graphs));
            }
            ServerMessage::Simulation { delivery, settings } => {
                self.receive_update(delivery, Update::Simulation(settings));
            }
            ServerMessage::Replicated { delivery } => {
                self.receive_update(delivery, Update::Replicated);
            }
            ServerMessage::Piece { .. } => {}
            ServerMessage::PlayerLeft(player_id) => {
                match &self.script {
                    Some(script) => script.fire_player_removing(player_id),
                    None => self.world.borrow_mut().note_player_leaving(player_id),
                }
                self.world.borrow_mut().remove_player(player_id);
            }
            ServerMessage::Physics {
                delivery,
                server_tick,
                bodies,
            } => {
                self.receive_update(delivery, Update::Physics(server_tick, bodies));
            }
            ServerMessage::PlayerStateChanged(snapshot) => self.insert_player(&snapshot),
            ServerMessage::Notice {
                category,
                severity,
                message,
            } => {
                self.core_ui
                    .notify(&mut self.world.borrow_mut(), &category, &severity, &message);
            }
            ServerMessage::Error { code, message } => {
                tracing::error!("Game server error {code}: {message}");
                self.close_network();
                self.session.disconnected_reason = Some(message);
            }
            ServerMessage::RemoteEvent(invocation) => {
                if self.net_sync.schema.as_ref().is_some_and(|schema| {
                    schema.event_name(invocation.event_id) == Some("OnClientEvent")
                }) {
                    let Ok(arguments) = invocation.event_arguments() else {
                        return;
                    };
                    match &self.script {
                        Some(script) => {
                            let _ =
                                script.fire_remote_client_event(invocation.instance_id, &arguments);
                        }
                        None => self.world.borrow_mut().receive_remote_event(
                            invocation.instance_id,
                            None,
                            arguments,
                        ),
                    }
                }
            }
            ServerMessage::RemoteFunction(invocation) => self.begin_remote_function(invocation),
            ServerMessage::RemoteFunctionResult { call_id, result } => {
                let result = result.and_then(|values| {
                    values
                        .iter()
                        .map(|value| self.net_sync.shared_strings.decode_value(value))
                        .collect::<std::result::Result<Vec<_>, _>>()
                        .map_err(str::to_owned)
                });
                self.world.borrow_mut().complete_invocation(call_id, result);
            }
            ServerMessage::Pong(_) => {}
            ServerMessage::Blob { .. } => {}
        }
    }
}

fn request_blobs(network: &NetworkClient, blobs: Vec<BlobId>) {
    for chunk in blobs.chunks(asterune_game_protocol::MAX_BLOB_REQUEST) {
        network.send(asterune_game_protocol::ClientMessage::BlobRequest {
            blobs: chunk.to_vec(),
        });
    }
}
