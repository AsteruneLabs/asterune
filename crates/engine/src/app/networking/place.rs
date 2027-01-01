use super::delivery::PlaceContentChunk;
use crate::app::state::EngineState;
use crate::app::state::place_change::EnteringPlace;
use asterune_game_core::serialize;
use asterune_game_core::session::PlaceDescriptor;
use asterune_game_protocol::{ClientMessage, PlayerSnapshot, RemoteEndpointSnapshot};

impl EngineState {
    pub(super) fn apply_join_page(
        &mut self,
        page_index: u16,
        page_count: u16,
        gravity: Option<f32>,
        remotes: Vec<RemoteEndpointSnapshot>,
        players: Vec<PlayerSnapshot>,
    ) {
        if page_index == 0
            && let Some(gravity) = gravity
        {
            self.world.borrow_mut().gravity = gravity;
        }
        for remote in remotes {
            self.apply_remote_endpoint(remote);
        }
        self.apply_joined_players(players);
        self.net_sync.replica_mirror.parts_arrived();
        self.retry_replicas();
        self.session.place_progress = Some((page_index + 1, page_count));
        self.session.join_loaded = page_count > 0 && page_index + 1 == page_count;
        self.release_place_scripts_when_settled();
    }

    pub(super) fn apply_place_content(&mut self, chunk: PlaceContentChunk) {
        let completed = match self.net_sync.delivery.push_place(chunk) {
            Ok(Some(completed)) => completed,
            Ok(None) => return,
            Err(reason) => {
                self.fail_place_entry(reason);
                return;
            }
        };
        let delivery = completed.delivery;
        let incoming = completed.content;
        let arena = match serialize::load_astx_numbered(&incoming.bytes, &incoming.content_ids) {
            Ok(mut arena) => {
                arena.use_client_ids();
                arena
            }
            Err(error) => {
                self.fail_place_entry(&format!("the server's place failed to load: {error}"));
                return;
            }
        };
        let kib = incoming.bytes.len() / 1024;
        if incoming.place_key.is_empty() {
            tracing::info!("Entering place ({kib} KiB from server)");
        } else {
            tracing::info!(
                "Entering place '{}' ({kib} KiB from server)",
                incoming.place_key
            );
        }
        if let Err(error) = self.enter_place(EnteringPlace {
            arena,
            place_id: incoming.place_id,
            place_key: incoming.place_key,
            from_place: incoming.from_place,
            places: incoming
                .places
                .into_iter()
                .map(|place| PlaceDescriptor {
                    key: place.key,
                    place_id: place.id,
                    name: place.name,
                    summary: place.summary,
                    tags: place.tags,
                    meta: serde_json::from_str(&place.meta)
                        .unwrap_or_else(|_| serde_json::Value::Object(Default::default())),
                })
                .collect(),
            arrival_data: incoming.arrival_data,
            arrival_spawn: incoming.arrival_spawn,
            session: incoming.session,
            game: Some((incoming.packages, incoming.natives_left_out)),
        }) {
            self.fail_place_entry(&format!("entering the server's place failed: {error:#}"));
            return;
        }
        self.net_sync.replica_mirror.reset();
        self.net_sync.motion_inbox.clear();
        self.net_sync.waiting_water.clear();
        self.net_sync.replicated = false;
        if self.net_sync.hover_sent.take().is_some()
            && let Some(network) = &self.network
        {
            network.send(ClientMessage::HoverPart { part_id: None });
        }
        for update in self.net_sync.delivery.enter(delivery) {
            self.apply_update(update);
        }
    }

    fn fail_place_entry(&mut self, reason: &str) {
        tracing::error!("Place entry failed: {reason}");
        self.close_network();
        self.session.disconnected_reason = Some(format!("{reason}."));
    }
}
