use std::collections::HashMap;
use std::rc::Rc;

#[cfg(feature = "astra")]
use asterune_game_core::ScriptHost;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::serialize::load_astx;
use asterune_game_core::{World, game};
use asterune_game_protocol::{PlaceDescriptorSnapshot, PlayerSnapshot, ServerMessage};

use crate::runtime::join::JoinView;
use crate::runtime::remotes::remote_endpoint_state;
use crate::runtime::types;
use crate::runtime::types::{PlaceArrival, Runtime};

const PLACE_CHUNK_BYTES: usize = 32 * 1024;

impl Runtime {
    pub(super) fn send_client_place(&mut self, session: u64, player_id: i64) {
        if self.client_place.is_empty() {
            tracing::debug!(session, "No client place to send; server hosts a script");
            return;
        }
        let arrival = self.place_arrivals.remove(&player_id).unwrap_or_default();
        let places = self.place_catalogue();
        let by_hash = self.local_blob_players.contains(&player_id);
        let local = if by_hash {
            self.client_place.local()
        } else {
            None
        };
        let (place, blobs) = match local {
            Some(local) => local,
            None => match self.client_place.inline() {
                Ok(inline) => (inline, Vec::new()),
                Err(error) => {
                    tracing::error!(
                        session,
                        %error,
                        "The client place cannot be sent with its meshes inline; a client that takes them by hash can join"
                    );
                    return;
                }
            },
        };
        let (packages, natives_left_out) = {
            let world = self.world.borrow();
            (world.used_packages(), world.natives_left_out())
        };
        let chunks = place.chunks(PLACE_CHUNK_BYTES);
        let chunk_count = u16::try_from(chunks.len()).unwrap_or(u16::MAX);
        tracing::info!(
            session,
            place = %self.place_key,
            bytes = place.len(),
            chunks = chunk_count,
            "Sending client place"
        );
        for (index, chunk) in chunks.enumerate() {
            self.reliable(
                session,
                ServerMessage::PlaceContent {
                    place_id: self.place_id,
                    place_key: self.place_key.clone(),
                    delivery: self.place_delivery.to_wire(),
                    chunk_index: index as u16,
                    chunk_count,
                    arrival_data: (index == 0).then(|| arrival.data.clone()).flatten(),
                    arrival_spawn: (index == 0).then(|| arrival.spawn.clone()).flatten(),
                    from_place: (index == 0).then(|| self.place_origin.clone()).flatten(),
                    session: (index == 0).then(|| self.session_code.clone()).flatten(),
                    places: if index == 0 {
                        places.clone()
                    } else {
                        Vec::new()
                    },
                    content_ids: if index == 0 {
                        self.client_place.ids().to_vec()
                    } else {
                        Vec::new()
                    },
                    bytes: chunk.to_vec(),
                    blobs: if index == 0 {
                        blobs.clone()
                    } else {
                        Vec::new()
                    },
                    packages: if index == 0 { packages.clone() } else { None },
                    natives_left_out: if index == 0 {
                        natives_left_out.clone()
                    } else {
                        Vec::new()
                    },
                },
            );
        }
    }

    fn place_catalogue(&self) -> Vec<PlaceDescriptorSnapshot> {
        let Some(bundle) = &self.bundle else {
            return Vec::new();
        };
        bundle
            .manifest
            .scenes
            .iter()
            .map(|place| PlaceDescriptorSnapshot {
                key: place.key.clone(),
                id: place.id,
                name: place.title.clone(),
                summary: place.summary.clone(),
                tags: place.tags.clone(),
                meta: place.meta.to_string(),
            })
            .collect()
    }

    fn send_world_to(&mut self, session: u64, player_id: i64) {
        self.instances.forget_player(player_id);
        self.unsettled.insert(player_id);
        let world = self.world.borrow();
        let players: Vec<PlayerSnapshot> = self
            .players
            .iter()
            .map(|(&id, player)| player.snapshot(id, &world))
            .collect();
        let view = JoinView::of(&world);
        let scene = world.scene_snapshot_for(&view.scene, player_id);
        drop(world);
        let Some(player) = self.players.get_mut(&player_id) else {
            return;
        };
        let remotes = view.remote_endpoints(&mut player.outbound_remote_strings);
        self.send_join_pages(session, &view, remotes, players);
        let delivery = self.replica_delivery();
        self.reliable(session, ServerMessage::SceneChanged { delivery, scene });
        self.send_replicas_to(session, player_id);
    }

    fn change_place(&mut self, place_id: i64, arrivals: HashMap<i64, PlaceArrival>) -> bool {
        let Some(bundle) = &self.bundle else {
            tracing::warn!(
                place_id,
                "Place change ignored: server hosts a single place"
            );
            return false;
        };
        let Some(place) = bundle.scene(place_id) else {
            tracing::warn!(place_id, "Place change ignored: place not in game");
            return false;
        };
        let name = place.entry.title.clone();
        let key = place.entry.key.clone();
        let origin = self.place_key.clone();
        let astx = match place.bytes() {
            Ok(astx) => astx,
            Err(error) => {
                tracing::error!("Place '{key}' failed to load: {error}");
                return false;
            }
        };
        let client_place = match game::client_place(&astx) {
            Ok(place) => place,
            Err(error) => {
                tracing::error!(place_id, %error, "Client place failed to build");
                return false;
            }
        };
        let arena = match load_astx(&astx) {
            Ok(arena) => arena,
            Err(error) => {
                tracing::error!(place_id, ?error, "Place failed to load");
                return false;
            }
        };
        let mut world = match World::from_instance_arena(RuntimeContext::Server, arena) {
            Ok(world) => world,
            Err(error) => {
                tracing::error!(place_id, %error, "Place failed to build world");
                return false;
            }
        };
        world.entities_mut().publisher_mut().activate();
        world.set_serving(true);
        world
            .set_simulation_settings(self.tuning.simulation)
            .expect("validated at startup");
        {
            world.places_mut().set_place_id(place_id);
            if let Some(bundle) = &self.bundle {
                asterune_game_core::game::begin_session(&mut world, bundle, &key);
            }
            let places = world.places_mut();
            places.set_arrival(
                Some(origin.clone()),
                arrivals.values().find_map(|arrival| arrival.data.clone()),
                arrivals.values().find_map(|arrival| arrival.spawn.clone()),
            );
            places.set_session(self.session_code.clone());
        }
        self.providers.attach(&mut world);
        self.tuning.grant_capabilities(&mut world);
        if let Err(error) = world.install_game(
            asterune_game_core::schedule::Role::Server,
            &asterune_core_scripts::native::all(),
            self.native.unwrap_or(types::no_game),
        ) {
            tracing::error!(place_id, %error, "The game's install failed in the new place");
            return false;
        }
        *self.world.borrow_mut() = world;
        self.terrain = types::SentTerrain::of(&self.world.borrow());
        types::note_identity(
            &mut self.world.borrow_mut(),
            &self.server_id,
            self.bundle.as_ref(),
        );

        #[cfg(feature = "astra")]
        let scripts = {
            let scripts = match ScriptHost::new(self.world.clone(), &self.game_name) {
                Ok(scripts) => scripts,
                Err(error) => {
                    tracing::error!(place_id, %error, "Place script host failed to start");
                    return false;
                }
            };
            if !self.source.trim().is_empty()
                && let Err(error) = scripts.run(&self.source, "Server.Main")
            {
                tracing::error!(place_id, %error, "Server script failed in new place");
            }
            scripts
        };
        #[cfg(not(feature = "astra"))]
        let scripts = super::no_scripts::Scripts::new(self.world.clone());
        self.scripts = scripts;
        self.place_id = place_id;
        self.place_key = key.clone();
        self.place_origin = Some(origin);
        let client_place_ids = client_place.ids().to_vec();
        self.replicas.reset();
        self.replicas.set_content(&client_place_ids);
        self.instances
            .set_content_arena(client_place.arena(), &client_place_ids);
        self.client_place = Rc::new(client_place);
        self.place_delivery = self.place_delivery.next();
        self.place_arrivals = arrivals;

        self.last_physics.clear();
        self.predictions.clear();
        self.last_player_state.clear();
        self.pointed_parts.clear();
        self.last_remotes.clear();
        self.client_authored_parts.clear();
        self.script_invocations.clear();
        self.pending_remote_calls.clear();

        self.scripts.step_simulation(0.0);

        let arrivals: Vec<(i64, u64, String, asterune_game_protocol::RemoteValue)> = self
            .players
            .iter()
            .map(|(&id, player)| {
                (
                    id,
                    player.session,
                    player.username.clone(),
                    player.join_payload.clone(),
                )
            })
            .collect();
        for (player_id, _, username, payload) in &arrivals {
            let mut world = self.world.borrow_mut();
            world.add_player(*player_id, username);
            world.set_join_payload(*player_id, payload.clone());
            drop(world);
            if let Some(player) = self.players.get_mut(player_id) {
                #[cfg(feature = "astra")]
                self.scripts.set_player_connection(
                    *player_id,
                    player.session,
                    player.address.as_deref(),
                    player.joined_at,
                );
                player.owned_samples.clear();
                player.relevant_bodies = Some(Default::default());
            }
        }
        for (player_id, session, _, _) in &arrivals {
            self.send_client_place(*session, *player_id);
        }
        for (player_id, _, _, _) in &arrivals {
            self.scripts.fire_player_joining(*player_id);
            self.scripts.fire_player_added(*player_id);
        }
        for (player_id, session, _, _) in &arrivals {
            self.send_world_to(*session, *player_id);
        }
        self.last_scene = self.world.borrow().scene_snapshot();
        self.last_remotes = remote_endpoint_state(&self.world.borrow());
        tracing::info!(place = %key, name = %name, players = arrivals.len(), "Entered place");
        true
    }

    pub(super) fn flush_place_requests(&mut self) {
        let requests = self.world.borrow_mut().places_mut().take_requests();
        if requests.is_empty() {
            return;
        }
        let (sends, moves): (Vec<_>, Vec<_>) = requests
            .into_iter()
            .partition(|request| !request.players.is_empty());
        for send in &sends {
            tracing::warn!(
                place = %send.place_key,
                players = ?send.players,
                session = ?send.session,
                "Scenes:Send requires platform session handoff; not performed"
            );
        }
        if moves.is_empty() {
            return;
        }
        let destination = moves[0].place_id;
        let mut arrivals: HashMap<i64, PlaceArrival> = HashMap::new();
        for request in &moves {
            if request.place_id != destination {
                tracing::warn!(
                    place_id = request.place_id,
                    destination,
                    "Two destinations in one frame; using the first"
                );
                continue;
            }
            for &player_id in self.players.keys() {
                arrivals.entry(player_id).or_insert_with(|| PlaceArrival {
                    data: request.data_json.clone(),
                    spawn: request.spawn.clone(),
                });
            }
        }
        if destination == self.place_id {
            tracing::debug!(
                place_id = destination,
                "Place change to current place ignored"
            );
            return;
        }
        self.change_place(destination, arrivals);
    }
}
