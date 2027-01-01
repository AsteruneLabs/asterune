use crate::app::state::EngineState;

impl EngineState {
    pub(super) fn predicted_object(&self) -> Option<asterune_game_core::instance::InstanceId> {
        if !(self.is_networked() && self.session.connected) {
            return None;
        }
        let world = self.world.borrow();
        world.movement_of(self.local_player_id)
    }

    pub(super) fn predict_controlled(&mut self, dt: f32) {
        let object = self.predicted_object();
        let current = self
            .controlled_prediction
            .as_ref()
            .map(|prediction| prediction.object);
        if current != object {
            let mut world = self.world.borrow_mut();
            if let Some(old) = current {
                world.set_predicted_movement(old, false);
            }
            if let Some(object) = object {
                world.set_predicted_movement(object, true);
            }
            world.clear_predicted_draw();
            drop(world);
            self.controlled_prediction =
                object.map(asterune_game_core::world::PredictionClient::new);
            self.prediction_clock = 0.0;
            self.predicted_from = None;
        }
        let Some(mut prediction) = self.controlled_prediction.take() else {
            return;
        };
        let object = prediction.object;
        let root_pose = |state: &Self| {
            let world = state.world.borrow();
            let root = world.controller_root(object)?;
            world.world_pose(root)
        };
        let tick = asterune_game_core::world::TICK_DT;
        self.prediction_clock = (self.prediction_clock + dt).min(0.25);
        while self.prediction_clock >= tick {
            self.prediction_clock -= tick;
            let before_tick = root_pose(self);
            let script = self.script.as_ref();
            let mut before = |dt: f32| {
                if let Some(script) = script {
                    asterune_game_core::schedule::ScriptRuntime::step_movement_modes(script, dt);
                }
            };
            let stepped = prediction.tick(&self.world, tick, &mut before).is_some();
            if stepped {
                self.predicted_from = before_tick;
            }
            if stepped
                && prediction.send_due()
                && let Some(network) = &self.network
            {
                network.send(asterune_game_protocol::ClientMessage::Inputs {
                    delivery: self.net_sync.delivery.current(),
                    object: prediction.object,
                    inputs: prediction.inputs_to_send(),
                });
            }
        }
        {
            let mut world = self.world.borrow_mut();
            match self.predicted_from {
                Some(from) => {
                    world.set_predicted_draw(prediction.object, from, self.prediction_clock / tick);
                }
                None => world.clear_predicted_draw(),
            }
        }
        self.controlled_prediction = Some(prediction);
    }

    pub(super) fn reconcile_controlled(
        &mut self,
        object: u64,
        state: &asterune_game_protocol::ObjectState,
    ) {
        let Some(mut prediction) = self.controlled_prediction.take() else {
            return;
        };
        if prediction.object == object {
            let script = self.script.as_ref();
            let mut before = |dt: f32| {
                if let Some(script) = script {
                    asterune_game_core::schedule::ScriptRuntime::step_movement_modes(script, dt);
                }
            };
            prediction.reconcile(
                &self.world,
                state,
                asterune_game_core::world::TICK_DT,
                &mut before,
            );
        }
        self.controlled_prediction = Some(prediction);
    }
}
