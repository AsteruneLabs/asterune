use super::delivery::Update;
use crate::app::state::EngineState;
use asterune_game_core::world::instance_replica::InstanceBatch;

impl EngineState {
    pub(super) fn receive_update(&mut self, delivery: u32, update: Update) {
        if let Some(update) = self.net_sync.delivery.receive(delivery, update) {
            self.apply_update(update);
        }
    }

    pub(super) fn apply_update(&mut self, update: Update) {
        match update {
            Update::Predicted(object, state) => self.reconcile_controlled(object, &state),
            Update::Impulses(impulses) => {
                let mut world = self.world.borrow_mut();
                let local = asterune_game_core::NetworkOwner::Player(self.local_player_id);
                for impulse in impulses {
                    if world.body_owner(impulse.body) == Some(local)
                        && world.body_epoch(impulse.body) == Some(impulse.epoch)
                    {
                        world.apply_impulse(
                            impulse.body,
                            glam::Vec3::from_array(impulse.delta_velocity.0),
                            glam::Vec3::from_array(impulse.delta_rot_velocity.0),
                        );
                    }
                }
            }
            Update::Physics(tick, bodies) => self.apply_physics(tick, bodies),
            Update::AuthoritativeMotion(bodies) => self.apply_authoritative_motion(bodies),
            Update::Simulation(settings) => {
                if let Err(error) = self.world.borrow_mut().set_simulation_settings(settings) {
                    tracing::warn!("Ignored invalid simulation settings: {error}");
                }
            }
            Update::Components(update) => self.apply_replicas(update),
            Update::Instances(batch) => self.apply_instances(batch),
            Update::Terrain(tiles) => self.apply_terrain(&tiles),
            Update::Water(bodies) => {
                let bodies = bodies.into_iter().map(|(id, told)| (id, told.into()));
                self.net_sync.waiting_water.extend(bodies);
            }
            Update::Entities(bytes) => self.apply_entities(&bytes),
            Update::Animation(graphs) => self.world.borrow_mut().apply_graph_updates(graphs),
            Update::Scene(scene) => {
                self.world
                    .borrow_mut()
                    .apply_scene_snapshot(&scene, &self.replicated_lights);
                self.replicated_lights = scene
                    .lights
                    .iter()
                    .map(|light| light.id)
                    .chain(scene.material_variants.iter().map(|variant| variant.id))
                    .collect();
            }
            Update::Replicated => {
                self.net_sync.replicated = true;
                self.release_place_scripts_when_settled();
            }
        }
    }

    pub(super) fn release_place_scripts_when_settled(&mut self) {
        if self.session.join_loaded && self.net_sync.replicated {
            self.retry_waiting_motion();
            if let Some(script) = &self.script {
                script.release_place_scripts();
            }
        }
    }

    fn apply_entities(&mut self, bytes: &[u8]) {
        let mut world = self.world.borrow_mut();
        let root = world.world_root_id();
        let entities = world.entities_mut();
        let owner = entities.owner_for(root);
        if let Err(error) = entities.apply_payload(bytes, owner) {
            tracing::warn!(%error, "Dropped a server entity payload");
        }
    }

    fn apply_replicas(&mut self, update: asterune_game_protocol::ReplicaUpdate) {
        let outcome = self.net_sync.replica_mirror.apply(
            &mut self.world.borrow_mut(),
            self.local_player_id,
            update,
        );
        if let Some(script) = &self.script {
            script.report_definition_messages(&outcome.definition_messages);
        }
    }

    fn apply_instances(&mut self, batch: InstanceBatch) {
        let problems = self.world.borrow_mut().apply_instance_updates(
            batch.updates,
            &batch.records,
            &batch.bytes,
        );
        for problem in problems {
            tracing::warn!("Instance replication: {problem}");
        }
        self.net_sync.replica_mirror.parts_arrived();
        self.retry_replicas();
        self.retry_waiting_motion();
    }

    pub(super) fn retry_replicas(&mut self) {
        if self.net_sync.replica_mirror.pending() == 0 {
            return;
        }
        let outcome = self
            .net_sync
            .replica_mirror
            .retry(&mut self.world.borrow_mut(), self.local_player_id);
        if let Some(script) = &self.script {
            script.report_definition_messages(&outcome.definition_messages);
        }
    }

    pub(super) fn tell_waters(&mut self) {
        const MOST: usize = 512;
        let waiting = &mut self.net_sync.waiting_water;
        if waiting.is_empty() {
            return;
        }
        let mut world = self.world.borrow_mut();
        let waters = world.waters_mut();
        let mut early = std::collections::HashSet::new();
        waiting.retain(|(id, told)| {
            if !early.contains(id) && waters.take_news(*id, std::sync::Arc::clone(told)) {
                return false;
            }
            early.insert(*id);
            true
        });
        if waiting.len() > MOST {
            waiting.drain(..waiting.len() - MOST);
        }
    }

    fn apply_terrain(&mut self, tiles: &[u8]) {
        let mut world = self.world.borrow_mut();
        let Some(terrain) = world.terrain_mut() else {
            return;
        };
        if let Err(error) = terrain.field.apply_tiles(tiles) {
            tracing::warn!("Unreadable terrain from the server: {error}");
        }
    }
}
