use asterune_platform::time::Instant;

use crate::ScriptHost;
use anyhow::{Context, Result};
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::session::PlaceDescriptor;
use asterune_game_core::{World, serialize};

use crate::app::client_scripts::{install_client_shell, install_native};
use crate::app::state::{EngineState, LocalJoin};

pub(crate) struct EnteringPlace {
    pub(crate) arena: InstanceArena,
    pub(crate) place_id: i64,
    pub(crate) place_key: String,
    pub(crate) from_place: Option<String>,
    pub(crate) places: Vec<PlaceDescriptor>,
    pub(crate) arrival_data: Option<String>,
    pub(crate) arrival_spawn: Option<String>,
    pub(crate) session: Option<String>,
    pub(crate) game: Option<(Option<Vec<String>>, Vec<String>)>,
}

impl EngineState {
    pub(crate) fn enter_place(&mut self, entering: EnteringPlace) -> Result<()> {
        let EnteringPlace {
            arena,
            place_id,
            place_key,
            from_place,
            places,
            arrival_data,
            arrival_spawn,
            session,
            game,
        } = entering;

        let context = if self.session.networked {
            RuntimeContext::Client
        } else {
            RuntimeContext::from_env()
        };
        let mut world = World::from_instance_arena(context, arena)
            .context("failed to construct the world of the place being entered")?;
        if self.session.networked {
            world.set_networked(true);
            world.instances_mut().use_client_ids();
        }
        let locale = self.world.borrow().locale().to_owned();
        world.set_locale(&locale);
        world.set_material_library(self.gfx.material_library());
        let core_ui = install_client_shell(&mut world, self.session.networked)?;
        if !self.session.networked {
            world.add_player(self.local_player_id, &self.local_username);
        }
        let arriving_screen = self.carry_loading_screen(&mut world);
        {
            world.places_mut().set_place_id(0);
            match &self.session.game_bundle {
                Some(bundle) if self.session.networked => {
                    asterune_game_core::game::join_session(&mut world, bundle, &place_key)
                }
                Some(bundle) => {
                    asterune_game_core::game::begin_session(&mut world, bundle, &place_key)
                }
                None => world.places_mut().set_game(places, &place_key),
            }
            if let Some((packages, natives_left_out)) = game {
                if let Some(packages) = packages {
                    world.set_used_packages(&packages);
                }
                world.set_natives_left_out(natives_left_out);
            }
            let state = world.places_mut();
            state.set_arrival(from_place, arrival_data, arrival_spawn.clone());
            state.set_session(session);
            state.set_arriving_screen(arriving_screen);
        }
        self.services.attach(&mut world);
        crate::app::system_window::attach_system(
            &mut world,
            &self.system_options,
            self.owns_window().then_some(&*self.window),
        );
        world.set_local_player_id(Some(self.local_player_id));
        world.set_gui_viewport(self.gfx.gui_viewport());
        world.input_mut().set_devices(super::touch::input_devices());
        install_native(&mut world, self.session.networked, self.session.native)?;
        self.gfx
            .set_render_graph(crate::app::client_scripts::take_render_graph(&mut world)?);

        let previous_world = std::mem::replace(&mut *self.world.borrow_mut(), world);
        #[cfg(feature = "astra")]
        {
            let host = if self.session.networked {
                ScriptHost::new_client(self.world.clone(), &self.session.game_name)
            } else {
                ScriptHost::new(self.world.clone(), &self.session.game_name)
            };
            let host = match host {
                Ok(host) => host,
                Err(error) => {
                    *self.world.borrow_mut() = previous_world;
                    return Err(error);
                }
            };
            self.script = None;
            drop(previous_world);
            self.core_ui = core_ui;
            self.session.place_epoch += 1;
            self.services.forget_in_flight();

            if self.session.networked {
                host.hold_place_scripts();
            } else {
                host.allow_early_scripts();
            }
            host.precompile_scripts();
            self.script = Some(host);
        }
        #[cfg(not(feature = "astra"))]
        {
            self.script = None;
            drop(previous_world);
            self.core_ui = core_ui;
            self.session.place_epoch += 1;
            self.services.forget_in_flight();
        }
        self.session.place_id = place_id;
        self.session.place_key = place_key;

        self.forget_place_instances();
        self.gfx.reset_temporal_history();

        self.session.local_join =
            (!self.session.networked).then(|| LocalJoin::after_warm_up(self.clock.frame_index));
        self.session.join_loaded = !self.session.networked;
        self.session.join_started = Instant::now();
        self.session.place_progress = None;
        let _ = arrival_spawn;
        Ok(())
    }

    fn carry_loading_screen(&self, world: &mut World) -> Option<InstanceId> {
        use asterune_game_core::instance::ClassId;
        let screen = {
            let leaving = self.world.borrow();
            let screen = leaving.places().departing_screen()?;
            leaving.node(screen)?;
            screen
        };
        let model = &mut world.data_model;
        let parent = model
            .player_instance(self.local_player_id)
            .and_then(|player| {
                model
                    .instances
                    .find_first_child_of_class(player, ClassId::PlayerUI, false)
            })
            .or_else(|| model.get_service(ClassId::EngineUI))?;
        let leaving = self.world.borrow();
        let copy = model
            .instances
            .graft_subtree(leaving.instances(), screen, parent)
            .ok()?;
        Some(copy)
    }

    fn forget_place_instances(&mut self) {
        self.gfx.clear_scene_shadows();
        self.parts_view.forget_place();
        self.custom_meshes.forget_place();
        self.imported.forget_place();
        self.decals.forget_place();
        self.effects.forget_place();
        self.scenery.forget_place();
        self.gfx.set_skybox(None);
        #[cfg(feature = "audio")]
        self.sound.forget_place();
        self.asset_loader.forget_place();
        #[cfg(feature = "render-terrain")]
        self.terrain_scene.clear();
        self.replicated_lights.clear();
        self.world_layer_occlusion.borrow_mut().clear();
        self.gui.reset_for_place();
        self.net_sync.owned_physics_sent.clear();
        self.controlled_prediction = None;
        self.predicted_from = None;
        self.prediction_clock = 0.0;
        self.automation.bench_bounds = None;
    }

    pub(super) fn follow_place_requests(&mut self) {
        let requests = self.world.borrow_mut().places_mut().take_requests();
        if requests.is_empty() || self.session.networked {
            return;
        }
        let Some(bundle) = &self.session.game_bundle else {
            for request in &requests {
                tracing::warn!(
                    "Cannot teleport to place '{}': this session runs a single place",
                    request.place_key
                );
            }
            return;
        };
        let Some(request) = requests.into_iter().find(|request| {
            if request.players.is_empty() || request.players.contains(&self.local_player_id) {
                true
            } else {
                tracing::warn!(
                    "Scenes:Send names players {:?}, none of whom are in this session",
                    request.players
                );
                false
            }
        }) else {
            return;
        };
        let Some(place) = bundle.scene(request.place_id) else {
            tracing::warn!(
                "No place '{}' in this game (places: {})",
                request.place_key,
                bundle
                    .scenes
                    .iter()
                    .map(|place| place.entry.key.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return;
        };
        let name = place.entry.title.clone();
        let key = place.entry.key.clone();
        let bytes = match place.bytes() {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::error!("Place '{key}' failed to load: {error}");
                return;
            }
        };
        let places = bundle.manifest.descriptors();
        let arena = match serialize::load_astx(&bytes) {
            Ok(arena) => arena,
            Err(error) => {
                tracing::error!("Place '{key}' failed to load: {error}");
                return;
            }
        };
        let from = self.session.place_key.clone();
        if let Err(error) = self.enter_place(EnteringPlace {
            arena,
            place_id: request.place_id,
            place_key: key,
            from_place: (!from.is_empty()).then_some(from),
            places,
            arrival_data: request.data_json,
            arrival_spawn: request.spawn,
            session: request.session,
            game: None,
        }) {
            tracing::error!("Failed to enter place {name}: {error:#}");
            return;
        }
        tracing::info!("Entered place {name}");
        self.window.set_title(&format!(
            "{} \u{2014} {name}",
            self.session.window_title_head
        ));
    }
}
