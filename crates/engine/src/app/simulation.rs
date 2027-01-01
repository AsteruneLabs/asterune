use asterune_game_core::SimulationAuthority;
use asterune_game_core::schedule::Frame;
use asterune_game_protocol::{ClientMessage, RemoteInvocation};

use crate::app::state::EngineState;
use crate::app::{FIXED_SIM_DT, MAX_SIM_STEPS_PER_FRAME};

impl EngineState {
    pub(in crate::app) fn world_substeps(&mut self, frame: &mut Frame) {
        self.predict_controlled(frame.dt());
        let dt = frame.dt();
        let most = FIXED_SIM_DT * MAX_SIM_STEPS_PER_FRAME * self.inspector_speed().max(1.0).ceil();
        self.clock.simulation_accumulator = (self.clock.simulation_accumulator + dt).min(most);
        let simulation_steps = (self.clock.simulation_accumulator / FIXED_SIM_DT).floor() as usize;
        self.clock.pending_world_dt += dt;
        let kept_back = if self.is_networked() {
            0.0
        } else {
            self.clock.simulation_accumulator - simulation_steps as f32 * FIXED_SIM_DT
        };
        self.world.borrow_mut().set_fixed_lag(kept_back.max(0.0));
        if simulation_steps == 0 {
            return;
        }
        self.clock.simulation_accumulator -= simulation_steps as f32 * FIXED_SIM_DT;
        if self.is_networked() {
            let world_dt = std::mem::take(&mut self.clock.pending_world_dt);
            frame.step_world(world_dt, SimulationAuthority::Client(self.local_player_id));
        } else {
            frame.step_world(
                simulation_steps as f32 * FIXED_SIM_DT,
                SimulationAuthority::Standalone,
            );
        }
    }

    pub(in crate::app) fn settle_local_requests(&mut self) {
        let networked = self.is_networked();
        let side = if networked {
            asterune_game_core::providers::Side::Client
        } else {
            asterune_game_core::providers::Side::Authority
        };
        {
            let mut world = self.world.borrow_mut();
            self.parts_view.preloads.begin(&mut world);
            self.services.settle(&mut world, side);
            if !networked {
                world.deliver_local_remotes(Some(self.local_player_id));
            }
        }
        let Some(script) = &self.script else {
            return;
        };
        script.deliver_local_remotes();
        script.resume_answers();
    }

    pub(in crate::app) fn send_client_remotes(&mut self) {
        let prompts = self.world.borrow_mut().take_prompt_requests();
        if let Some(network) = &self.network {
            for (prompt, holding) in prompts {
                network.send(ClientMessage::Prompt { prompt, holding });
            }
        }
        let (Some(network), Some(schema)) = (&self.network, &self.net_sync.schema) else {
            return;
        };
        #[cfg(feature = "astra")]
        if let Some(script) = &self.script {
            for finished in script.drain_remote_invocation_results() {
                if let Some(call_id) = self.net_sync.inbound_invocations.remove(&finished.call_id) {
                    let result = match finished.result {
                        Ok(values) => values
                            .iter()
                            .map(|value| self.net_sync.outbound_shared_strings.encode_value(value))
                            .collect::<std::result::Result<Vec<_>, _>>()
                            .map_err(str::to_owned),
                        Err(error) => Err(error),
                    };
                    network.send(ClientMessage::RemoteFunctionResult { call_id, result });
                }
            }
        }
        let native = self.world.borrow_mut().drain_remote_messages();
        #[cfg(feature = "astra")]
        let scripted = self
            .script
            .as_ref()
            .map(crate::ScriptHost::drain_remote_messages)
            .unwrap_or_default();
        #[cfg(not(feature = "astra"))]
        let scripted = Vec::new();
        let (calls, native): (Vec<_>, Vec<_>) =
            native.into_iter().partition(|message| message.function);
        for call in calls.into_iter().filter(|call| call.to_server) {
            let arguments = call
                .arguments
                .iter()
                .map(|value| self.net_sync.outbound_shared_strings.encode_value(value))
                .collect::<std::result::Result<Vec<_>, _>>();
            match arguments {
                Ok(arguments) => network.send(ClientMessage::RemoteFunction(RemoteInvocation {
                    instance_id: call.instance_id,
                    event_id: schema.event_id("OnServerInvoke").unwrap_or_default(),
                    call_id: call.call_id,
                    arguments,
                })),
                Err(error) => self.world.borrow_mut().complete_invocation(
                    call.call_id,
                    Err(format!("the call's arguments could not be sent: {error}")),
                ),
            }
        }
        for message in native.into_iter().chain(scripted) {
            if message.function || message.player_id.is_some() {
                continue;
            }
            if let Ok(event) = RemoteInvocation::event(
                message.instance_id,
                schema.event_id("OnServerEvent").unwrap_or_default(),
                &message.arguments,
            ) {
                network.send(ClientMessage::RemoteEvent(event));
            }
        }
    }
}
