use crate::app::gameplay_input::Gameplay;
use asterune_platform::time::Instant;
use std::collections::HashMap;

use anyhow::Result;
use asterune_game_core::WorldRef;
use asterune_game_core::gui;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::schedule::{
    EngineSystem, Frame, FrameHost, HostSystem, Role, ScriptSystem, Stage as ScheduleStage,
    run_frame,
};
use asterune_game_protocol::{BodyMotion, ClientMessage};

use crate::app::core_ui::{JoinStage, SessionStatus};
use crate::app::inspector::FramePlan;
use crate::app::performance::{FrameCounters, FrameStages, Stage, StageClock};
use crate::app::state::EngineState;
use crate::app::{MAX_FRAME_DT, OWNED_PHYSICS_REFRESH_ROUNDS, SEND_INTERVAL};
use crate::remote;

const SCHEDULE_EVERY: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_millis(500);

const EMBEDDED_IN_FLIGHT: usize = 2;

const EMBEDDED_WAIT_AT_MOST: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_millis(100);

impl EngineState {
    pub(crate) fn frame(&mut self) -> Result<()> {
        crate::render::set_reduced_motion(self.settings.reduce_motion);
        if self.is_embedded() {
            self.gfx
                .wait_for_streamed_frames(EMBEDDED_IN_FLIGHT, EMBEDDED_WAIT_AT_MOST);
        }
        self.follow_shader_edits();
        {
            let fresh = crate::render::shader_reports::take_fresh();
            let pending = crate::render::shader_reports::pending();
            self.world
                .borrow_mut()
                .shader_reports_mut()
                .absorb(fresh, pending);
        }
        if let Some(channel) = &mut self.live_settings {
            channel.set_place(&self.session.place_key);
            channel.poll(&mut self.world.borrow_mut());
        }
        self.gfx.begin_model_updates();
        let frame_start = Instant::now();
        self.profile.begin_frame(frame_start);
        let interval = match (self.settings.frame_interval(), self.embedded_interval()) {
            (Some(cap), Some(studio)) => Some(cap.max(studio)),
            (cap, studio) => cap.or(studio),
        };
        self.clock.next_frame_at = interval.map(|interval| {
            self.embedded_next_frame(frame_start, interval)
                .or_else(|| {
                    self.clock
                        .next_frame_at
                        .map(|at| at + interval)
                        .filter(|at| *at > frame_start)
                })
                .unwrap_or(frame_start + interval)
        });
        if self.is_embedded() {
            self.gfx
                .stamp_streamed_frame(asterune_game_core::embed::clock_nanos());
        }
        let mut stages = FrameStages::default();
        let mut counters = FrameCounters::default();
        let mut clock = StageClock::new();
        #[cfg(openxr)]
        {
            self.gfx.set_threaded_submit(self.xr.headset.is_none());
            self.vr_begin_frame()?;
            stages[Stage::VrWait] = self.xr.headset.as_ref().map_or(0.0, |vr| vr.wait_ms);
        }
        let now = Instant::now();
        if self.network.is_some()
            && !self.session.join_loaded
            && self.session.join_started.elapsed().as_secs() > 60
        {
            self.close_network();
            self.session.disconnected_reason =
                Some("Timed out waiting for the server to load.".into());
        }
        let interval = now - self.clock.last_frame;
        remote::note_frame(interval.as_secs_f32());
        if remote::exit_requested() {
            self.session.leave_requested = true;
        }
        self.answer_snapshot_request();
        self.inspector_commands();
        self.embedded_input();
        self.note_keyboard_cover();
        for typed in remote::take_typed() {
            if self.world_held() {
                self.input_held_back();
                continue;
            }
            use winit::keyboard::{KeyCode, PhysicalKey};

            use crate::remote::{EditKey, Typed};
            let ime = match typed {
                Typed::Composing(text) => winit::event::Ime::Preedit(text, None),
                Typed::Commit(text) => winit::event::Ime::Commit(text),
                Typed::Key(key) => {
                    let code = match key {
                        EditKey::Backspace => KeyCode::Backspace,
                        EditKey::Delete => KeyCode::Delete,
                        EditKey::Enter => KeyCode::Enter,
                    };
                    self.process_gui_keyboard(PhysicalKey::Code(code), None, true);
                    self.process_gui_keyboard(PhysicalKey::Code(code), None, false);
                    continue;
                }
            };
            self.process_gui_ime(&ime);
        }
        let dt = crate::fixed_timestep().unwrap_or(interval.as_secs_f32().min(MAX_FRAME_DT));
        let plan = self.inspector_plan(dt);
        let held = matches!(plan, FramePlan::Hold);
        let dt = match plan {
            FramePlan::Run(dt) => dt,
            FramePlan::Hold => 0.0,
        };
        self.dev_frame();
        if self.xr.sim.is_some() {
            self.vr_simulator_frame(dt);
        }
        self.clock.last_frame = now;
        self.clock.elapsed_time += dt;
        self.clock.frame_index += 1;
        if self.clock.frame_index == 1
            && let Some(after) = crate::shutdown_after()
        {
            self.automation.shutdown_after = Some(now + after);
        }
        if self
            .automation
            .shutdown_after
            .is_some_and(|deadline| now >= deadline)
        {
            self.automation.shutdown_after = None;
            tracing::info!("{} elapsed; exiting", asterune_env::EXIT_AFTER.name());
            self.session.leave_requested = true;
        }
        let role = if self.is_networked() {
            Role::Client
        } else {
            Role::Solo
        };
        let mut frame = Frame::new(dt, role);
        if !held {
            if self.world.borrow().camera_held() {
                self.world.borrow_mut().release_held_camera();
            }
            self.gui.release_weak_layouts();
            run_frame(self, &mut frame);
            self.inspector_ran();
        }
        let table_ms = clock.lap();
        let timings = *frame.timings();
        let ms = |system: HostSystem| f64::from(timings.get(EngineSystem::Host(system)));
        stages[Stage::AvatarPoll] = ms(HostSystem::ClientInput);
        stages[Stage::NetPoll] = ms(HostSystem::NetworkPoll);
        stages[Stage::GuiFocusScan] = ms(HostSystem::GuiFocus);
        stages[Stage::RemoteInterp] = ms(HostSystem::RemoteInterpolation);
        stages[Stage::Physics] = f64::from(timings.sum(|system| {
            system.stage() == ScheduleStage::Simulation
                && system != EngineSystem::Script(ScriptSystem::Touches)
        }));
        stages[Stage::Script] = (table_ms
            - stages[Stage::AvatarPoll]
            - stages[Stage::NetPoll]
            - stages[Stage::GuiFocusScan]
            - stages[Stage::RemoteInterp]
            - stages[Stage::Physics]
            - stages[Stage::VrWait])
            .max(0.0);
        self.clock.frame_timings = timings;
        if let Some(error) = self.clock.frame_error.take() {
            return Err(error);
        }

        if let Some(script) = &self.script {
            script.drain_logs();
            for record in crate::diagnostics::console_lines() {
                if !record.target.starts_with("asterune") && record.level != tracing::Level::ERROR {
                    continue;
                }
                script.console_engine_line(
                    record.level,
                    &format!("{}: {}", record.area, record.text()),
                );
            }
        }
        if let (Some(script), Some(prefix)) = (&self.script, crate::log_pipe())
            && self
                .clock
                .schedule_sent
                .is_none_or(|sent| now.duration_since(sent) >= SCHEDULE_EVERY)
        {
            self.clock.schedule_sent = Some(now);
            let role = if self.is_networked() {
                Role::Client
            } else {
                Role::Solo
            };
            let native: Vec<serde_json::Value> = self
                .world
                .borrow()
                .native()
                .map(|native| native.schedule_rows())
                .unwrap_or_default();
            #[cfg(feature = "astra")]
            let mut report =
                serde_json::to_value(script.schedule_report_for(role)).unwrap_or_default();
            #[cfg(not(feature = "astra"))]
            let mut report = {
                let world = self.world.borrow();
                serde_json::json!({
                    "Role": format!("{role:?}"),
                    "Systems": [],
                    "Conflicts": [],
                    "ConflictsDropped": 0,
                    "Entities": world.entities().report(world.instances()),
                })
            };
            if let Some(systems) = report["Systems"].as_array_mut() {
                for row in native {
                    let at = systems
                        .iter()
                        .rposition(|entry| entry["Stage"] == row["Stage"])
                        .map_or(systems.len(), |index| index + 1);
                    systems.insert(at, row);
                }
            }
            asterune_log::pipe_line(prefix, serde_json::json!({ "schedule": report }));
            #[cfg(not(feature = "astra"))]
            let _ = script;
        }
        self.asset_loader.poll();
        self.world
            .borrow_mut()
            .note_asset_stream(self.asset_loader.stream());
        let loading_ms = clock.lap();
        self.gfx.finish_gpu_work();
        stages[Stage::RenderWait] = clock.lap();
        self.sync_part_meshes(dt, &mut stages, &mut counters, &mut clock);
        stages[Stage::SyncParts] += loading_ms;
        stages[Stage::AvatarTransforms] = clock.lap();
        let status = if let Some(reason) = &self.session.disconnected_reason {
            SessionStatus::Failed {
                reason: reason.clone(),
                entered: self.session.join_loaded,
                retry: self.session.rejoin.is_some(),
            }
        } else if !self.session.join_loaded || (self.network.is_some() && !self.net_sync.replicated)
        {
            let (stage, progress) = match self.session.place_progress {
                Some((page, count)) if count > 0 => {
                    (JoinStage::Stream, Some(page as f32 / count as f32))
                }
                _ if self.session.connected => (JoinStage::Join, None),
                _ => (JoinStage::Connect, None),
            };
            SessionStatus::Loading { stage, progress }
        } else {
            SessionStatus::Playing
        };
        self.core_ui
            .sync(self.world.borrow_mut().instances_mut(), &status);
        self.world.borrow_mut().set_session_status(status);
        self.core_ui.sync_notices(&mut self.world.borrow_mut());
        stages[Stage::CoreUi] = clock.lap();

        if held {
            self.controls.pointer.hold();
        } else {
            self.flush_pending_pointer();
        }
        stages[Stage::GuiPointer] = clock.lap();

        self.inspector_report();
        self.frame_finish(frame_start, dt, interval, stages, counters, clock)
    }
}

impl FrameHost for EngineState {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        self.script
            .as_ref()
            .map(|script| script as &dyn asterune_game_core::schedule::ScriptRuntime)
    }

    fn world(&self) -> &WorldRef {
        &self.world
    }

    fn run(&mut self, system: HostSystem, frame: &mut Frame) {
        match system {
            HostSystem::ClientInput => {
                self.client_input();
                self.update_click_hover(frame.dt());
            }
            HostSystem::NetworkPoll => {
                if self.is_networked()
                    && self.session.disconnected_reason.is_none()
                    && let Err(error) = self.poll_network()
                {
                    self.clock.frame_error = Some(error);
                    frame.halt();
                }
            }
            HostSystem::GuiFocus => {
                self.gui.service_focus_requests(&gui_frame!(self));
                #[cfg(desktop)]
                if let Some(reader) = self.screen_reader.as_mut() {
                    let scale = f64::from(self.gfx.gui_scale());
                    crate::screen_reader::turn(reader, &mut self.gui, &gui_frame!(self), scale);
                }
            }
            HostSystem::RemoteInterpolation => {
                if self.is_networked() {
                    self.world
                        .borrow_mut()
                        .interpolate_remote(frame.dt(), Some(self.local_player_id));
                }
            }
            HostSystem::CameraBrain => {
                let mut world = self.world.borrow_mut();
                world.step_camera_brain(frame.dt(), Some(self.local_player_id));
                world.step_tracked_poses();
            }
            HostSystem::WorldSubsteps => self.world_substeps(frame),
            HostSystem::ClientRemotes => self.send_client_remotes(),
            HostSystem::ClientReplication => self.send_owned_physics(frame.dt()),
            HostSystem::PlaceRequests => self.follow_place_requests(),
            HostSystem::CoreRequests => self.process_core_action_requests(),
            HostSystem::ScriptCamera => self.take_script_camera(),
            HostSystem::ServiceRequests => self.settle_local_requests(),
            HostSystem::Lifecycle => {}
            HostSystem::ServerCommands
            | HostSystem::MotionBaseline
            | HostSystem::AuthoredMotion
            | HostSystem::RemoteImpulses
            | HostSystem::LateMotionBaseline
            | HostSystem::LateAuthoredMotion
            | HostSystem::ServerReplication
            | HostSystem::Broadcast => {}
        }
    }
}

impl EngineState {
    fn client_input(&mut self) {
        self.play_scripted_input();
        self.gamepads
            .poll(Gameplay::of(self.script.as_ref(), &self.world));
        if self.session.local_join.is_some_and(|join| {
            join.due(
                self.clock.frame_index,
                asterune_platform::time::Instant::now(),
            )
        }) {
            self.session.local_join = None;
            match &self.script {
                Some(script) => {
                    script.fire_player_added(self.local_player_id);
                    script.allow_local_scripts();
                }
                None => {
                    let joined = self.world.borrow().has_joined(self.local_player_id);
                    if !joined {
                        self.world
                            .borrow_mut()
                            .note_player_joined(self.local_player_id);
                    }
                }
            }
        }
    }

    fn take_script_camera(&mut self) {
        let menu_open = {
            let world = self.world.borrow();
            world
                .data_model
                .get_service(ClassId::UI)
                .and_then(|id| world.node(id))
                .is_some_and(|node| {
                    matches!(
                        &node.component,
                        InstanceComponent::UI(gui)
                            if gui.menu_open
                    )
                })
                || gui::modal_shown(world.instances())
        };
        self.sync_view_camera();
        self.apply_pointer_policy(menu_open);
    }

    fn send_owned_physics(&mut self, dt: f32) {
        if !(self.is_networked() && self.session.connected) {
            return;
        }
        self.net_sync.send_accumulator += dt;
        if self.net_sync.send_accumulator < SEND_INTERVAL {
            return;
        }
        self.net_sync.send_accumulator =
            (self.net_sync.send_accumulator - SEND_INTERVAL).min(SEND_INTERVAL);
        let Some(network) = &self.network else {
            return;
        };
        let graphs = self.world.borrow_mut().graph_changes();
        if !graphs.is_empty() {
            network.send(ClientMessage::Animation(graphs));
        }
        self.net_sync.owned_physics_rounds = self.net_sync.owned_physics_rounds.wrapping_add(1);
        let round = self.net_sync.owned_physics_rounds;
        use asterune_game_protocol::replication::MotionDelta;
        let mut current = HashMap::new();
        let mut changed: Vec<BodyMotion> = Vec::new();
        let local = asterune_game_core::NetworkOwner::Player(self.local_player_id);
        for body in self
            .world
            .borrow()
            .replicated_bodies()
            .into_iter()
            .filter(|body| body.owner == local)
        {
            let delta = MotionDelta::next(
                self.net_sync.owned_physics_sent.get(&body.id),
                body.to_motion(),
            );
            if delta.due(round, OWNED_PHYSICS_REFRESH_ROUNDS) {
                changed.push(delta.motion);
            }
            current.insert(body.id, delta);
        }
        self.net_sync.owned_physics_sent = current;
        let batches = asterune_game_protocol::batch_within_datagram(&changed);
        debug_assert!(batches.oversize.is_empty());
        for (slot, batch) in batches.batches.into_iter().enumerate() {
            self.net_sync.owned_physics_sequence =
                self.net_sync.owned_physics_sequence.wrapping_add(1);
            network.send_batch(
                ClientMessage::OwnedPhysics {
                    delivery: self.net_sync.delivery.current(),
                    sequence: self.net_sync.owned_physics_sequence,
                    bodies: batch.to_vec(),
                },
                slot as u32,
            );
        }
    }
}

impl EngineState {
    fn answer_snapshot_request(&mut self) {
        let Some(path) = &self.session.snapshot_request else {
            return;
        };
        let request = path.with_extension("request");
        if !asterune_platform::fs::exists(&request) {
            return;
        }
        let _ = asterune_platform::fs::remove_file(&request);
        let captured = self
            .world
            .borrow()
            .capture()
            .and_then(|snapshot| snapshot.to_bytes());
        let partial = path.with_extension("partial");
        match captured {
            Ok(bytes) => match asterune_platform::fs::write(&partial, bytes)
                .and_then(|()| asterune_platform::fs::rename(&partial, path))
            {
                Ok(()) => tracing::info!("Snapshot written to {}", path.display()),
                Err(error) => {
                    tracing::error!("Snapshot not written to {}: {error}", path.display())
                }
            },
            Err(error) => tracing::error!("Snapshot failed: {error}"),
        }
        self.session.leave_requested = true;
    }
}
