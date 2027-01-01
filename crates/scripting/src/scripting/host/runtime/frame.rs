use mlua::{MultiValue, Value};

use crate::WorldRef;
use crate::schedule::{
    EngineSystem, Frame, Role, ScriptRuntime, ScriptSystem, Stage, SystemTimings, run_frame,
};
use crate::scripting::HeadlessHost;

use crate::scripting::bindings::terrain_jobs;
use crate::scripting::characters::controller;
use crate::scripting::components::api;
use crate::scripting::context::{ScriptIdentity, StepTimings};
use crate::scripting::host::setup::ScriptHost;
#[cfg(feature = "navigation")]
use crate::scripting::services::pathfinding;
use crate::scripting::services::stats::refresh_stats;
use crate::scripting::signals::Hub;
use crate::system_phase::SystemPhase;

impl ScriptHost {
    pub fn world_ref(&self) -> &WorldRef {
        &self.ctx.world
    }

    pub fn frame_role(&self) -> Role {
        if !self.runs_local_scripts() {
            Role::Server
        } else if self.identity == ScriptIdentity::Client {
            Role::Client
        } else {
            Role::Solo
        }
    }

    pub fn step(&self, dt: f32) {
        self.run_scripts_only(Frame::scripts_only(dt, self.frame_role()));
    }

    pub fn step_with_world(&self, dt: f32) {
        let mut frame = Frame::new(dt, self.frame_role())
            .with_world_step(dt, crate::world::SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(self), &mut frame);
    }

    pub fn step_simulation(&self, dt: f32) {
        self.run_scripts_only(
            Frame::scripts_only(dt, self.frame_role()).stages(Stage::Input, Stage::Replication),
        );
    }

    pub fn render_step(&self, dt: f32) {
        self.run_scripts_only(
            Frame::scripts_only(dt, self.frame_role()).stages(Stage::Render, Stage::Render),
        );
    }

    pub(crate) fn collect_between_frames(&self) {
        self.lua.gc_frame_boundary();
    }

    pub fn set_gc_idle(&self, idle: bool) {
        self.lua.gc_set_idle(idle);
    }

    pub fn hold_gc(&self, hold: bool) {
        if hold {
            self.lua.gc_stop();
        } else {
            self.lua.gc_restart();
        }
    }

    fn run_scripts_only(&self, mut frame: Frame) {
        run_frame(&mut HeadlessHost(self), &mut frame);
    }

    pub(crate) fn run_script_system(&self, system: ScriptSystem, frame: &mut Frame) {
        if system == ScriptSystem::ParallelPhase {
            self.run_script_system_in(system, frame);
        } else {
            self.ctx
                .world
                .session(|| self.run_script_system_in(system, frame));
        }
    }

    fn run_script_system_in(&self, system: ScriptSystem, frame: &mut Frame) {
        self.sync_debugger();
        let dt = frame.dt();
        let dt_value = || [Value::Number(f64::from(dt))];
        match system {
            ScriptSystem::RefreshStats => refresh_stats(&self.ctx),
            ScriptSystem::ComponentDefinitions => self.ctx.sync_component_definitions(),
            ScriptSystem::InstanceEvents | ScriptSystem::InteractionEvents => {
                {
                    let mut world = self.ctx.world.borrow_mut();
                    world.settle_lighting_record();
                    world.settle_project_settings();
                }
                crate::scripting::services::vr::dispatch_vr_navigation(&self.lua, &self.ctx);
                self.ctx.dispatch_gui_service_events(&self.lua);
                self.ctx.dispatch_bubbles(&self.lua);
                self.ctx.dispatch_departures(&self.lua);
                self.ctx.dispatch_player_notices(&self.lua);
                self.ctx.dispatch_action_events(&self.lua);
                crate::scripting::services::object::engine_ui::run_pressed_menu_entries(
                    &self.lua, &self.ctx,
                );
                self.ctx.dispatch_remote_events(&self.lua);
                self.ctx.dispatch_bindable_fires(&self.lua);
                self.answer_bindable_invocations();
                self.ctx.dispatch_instance_signals(&self.lua);
                self.ctx.dispatch_gui_input(&self.lua);
                self.dispatch_instance_events()
            }
            ScriptSystem::RenderEvents => {
                if self.runs_local_scripts() {
                    self.dispatch_instance_events();
                }
            }
            ScriptSystem::CameraBehaviours => self.step_camera_behaviours(dt),
            ScriptSystem::StartScripts => {
                self.start_eligible_scripts();
                self.refresh_system_schedule();
            }
            ScriptSystem::Sounds => self.step_sounds(dt),
            ScriptSystem::Videos => self.step_videos(dt),
            ScriptSystem::PreAnimationSignal => self.fire(&self.ctx.pre_animation, &dt_value()),
            ScriptSystem::PreAnimationSystems => {
                self.run_entity_phase(SystemPhase::BeforeAnimation, dt);
                self.run_astra_systems(SystemPhase::BeforeAnimation, dt)
            }
            ScriptSystem::PreSimulationSystems => {
                self.run_entity_phase(SystemPhase::BeforeSimulation, dt);
                self.run_astra_systems(SystemPhase::BeforeSimulation, dt)
            }
            ScriptSystem::PostSimulationSystems => {
                self.run_entity_phase(SystemPhase::Update, dt);
                self.run_astra_systems(SystemPhase::Update, dt)
            }
            ScriptSystem::PreRenderSystems => {
                self.run_entity_phase(SystemPhase::Render, dt);
                if self.runs_local_scripts() {
                    self.ctx.drawing.set(true);
                    self.run_astra_systems(SystemPhase::Render, dt);
                    self.ctx.drawing.set(false);
                }
            }
            ScriptSystem::Animations => self.step_animations(dt),
            ScriptSystem::Tweens => self.step_tweens(dt),
            ScriptSystem::CameraInterpolation => self.step_camera_interpolation(dt),
            ScriptSystem::Jobs => self.step_jobs(dt),
            ScriptSystem::Clock => self.ctx.scheduler.borrow_mut().time += f64::from(dt),
            ScriptSystem::TimedDestroys => self.expire_timed_destroys(),
            ScriptSystem::Sleepers => {
                self.resume_answers();
                self.wake_sleepers()
            }
            ScriptSystem::Deferred | ScriptSystem::LateDeferred => self.drain_deferred(),
            ScriptSystem::PreSimulationSignal => self.fire(&self.ctx.pre_simulation, &dt_value()),
            ScriptSystem::ParallelPhase => {
                self.run_entity_phase(SystemPhase::Parallel, dt);
                self.run_parallel_phase(dt)
            }
            ScriptSystem::Resynchronize => self.resynchronize(),
            ScriptSystem::Touches => self.dispatch_touches(),
            ScriptSystem::PostSimulationSignal => self.fire(&self.ctx.post_simulation, &dt_value()),
            ScriptSystem::PhysicsStep | ScriptSystem::AfterPhysicsStep => {
                let pre = system == ScriptSystem::PhysicsStep;
                let tick = self.ctx.world.borrow().fixed_tick();
                let hub = if pre {
                    &self.ctx.fixed_pre_simulation
                } else {
                    &self.ctx.fixed_post_simulation
                };
                self.fire(
                    hub,
                    &[Value::Number(f64::from(dt)), Value::Number(tick as f64)],
                );
                let phase = if pre {
                    SystemPhase::PhysicsStep
                } else {
                    SystemPhase::AfterPhysicsStep
                };
                self.run_entity_phase(phase, dt);
                self.run_astra_systems(phase, dt);
            }
            ScriptSystem::RequestExpiry => {
                let now = self.ctx.scheduler.borrow().time;
                self.expire_overdue_requests(now);
            }
            ScriptSystem::ChildWaits => self.resume_child_waits(),
            ScriptSystem::ComponentLifecycle => {
                let _ = crate::scripting::objects::builtin::dispatch_builtin_lifecycle(
                    &self.lua, &self.ctx,
                );
            }
            ScriptSystem::ProximityPrompts => self.dispatch_proximity_prompts(),
            ScriptSystem::LocalRemotes => {
                if self.identity == ScriptIdentity::Server && self.ctx.run_local_scripts.get() {
                    let local_player = self.ctx.resolve_local_player_id();
                    self.ctx
                        .world
                        .borrow_mut()
                        .deliver_local_remotes(local_player);
                    let pending = self.deliver_local_remotes();
                    self.ctx.remote_outbox.borrow_mut().extend(pending);
                }
            }
            ScriptSystem::SettleInvocations => self.settle_remote_invocations(),
            ScriptSystem::PreRenderSignal => self.fire_pre_render(dt),
        }
    }

    fn run_entity_phase(&self, phase: SystemPhase, dt: f32) {
        use crate::scripting::bindings::entities;
        if phase == SystemPhase::BeforeSimulation {
            for sent in self
                .ctx
                .entity_scripts
                .borrow_mut()
                .frame_events
                .values_mut()
            {
                sent.clear();
            }
        }
        self.ctx.world.borrow_mut().run_entity_phase(phase, dt);
        let started = asterune_platform::time::Instant::now();
        if phase == SystemPhase::BeforeSimulation {
            entities::queue_engine_events(&self.lua, &self.ctx);
        }
        for error in entities::systems::run_phase(&self.ctx, phase, dt) {
            self.push_error_log(error);
        }
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        for (hub, value, vm) in entities::take_pending_events(&self.ctx) {
            if let Some(vm) = vm.try_upgrade() {
                self.ctx.fire_from(&vm, &hub, &[value]);
            }
        }
        self.ctx
            .world
            .borrow_mut()
            .entities_mut()
            .add_phase_ms(phase, ms);
    }

    pub(crate) fn record_frame_timings(&self, frame: &Frame, total_ms: f32) {
        let systems = *frame.timings();
        let physics_ms = self.ctx.world.borrow().last_step_millis();
        let script_ms = systems.sum(|system| matches!(system, EngineSystem::Script(_)));
        self.ctx.step_timings.set(StepTimings {
            script_ms,
            physics_ms,
            total_ms,
            delta_seconds: frame.dt(),
            systems,
        });
    }

    pub fn frame_timings(&self) -> SystemTimings {
        self.ctx.step_timings.get().systems
    }

    pub fn wants_fixed_ticks(&self) -> bool {
        let listened = |hub: &Hub| {
            let hub = hub.borrow();
            !hub.listeners.is_empty() || !hub.parallel.is_empty() || !hub.waiters.is_empty()
        };
        listened(&self.ctx.fixed_pre_simulation)
            || listened(&self.ctx.fixed_post_simulation)
            || self.ctx.systems.borrow().has_fixed()
    }

    fn step_jobs(&self, dt: f32) {
        #[cfg(not(feature = "navigation"))]
        let _ = dt;
        #[cfg(feature = "navigation")]
        pathfinding::poll(&self.ctx, &self.lua, dt);
        terrain_jobs::poll(&self.ctx, &self.lua);
        if crate::scripting::bindings::scenes::poll(&self.ctx, &self.lua) {
            self.dispatch_instance_events();
        }
        if !self.ctx.component_migrations.borrow().is_empty() {
            api::run_migrations(&self.ctx);
        }
        let controller_steps = self.ctx.world.borrow_mut().drain_controller_steps();
        controller::fire_controller_state_changes(&self.ctx, controller_steps);
        self.ctx.dispatch_explosion_hits(&self.lua);
        self.ctx.dispatch_break_events(&self.lua);
    }

    fn expire_timed_destroys(&self) {
        let expired = self.ctx.world.borrow_mut().expire_timed_destroys();
        let mut touched = self.ctx.touched.borrow_mut();
        for item in expired {
            touched.remove(&item);
        }
    }

    fn wake_sleepers(&self) {
        let (due, now) = {
            let mut scheduler = self.ctx.scheduler.borrow_mut();
            let now = scheduler.time;
            let mut due = Vec::new();
            while scheduler
                .sleeping
                .peek()
                .is_some_and(|sleeping| sleeping.wake <= now)
            {
                due.push(scheduler.sleeping.pop().expect("peeked"));
            }
            (due, now)
        };
        for sleeping in due {
            let elapsed = now - sleeping.started;
            let arguments = if sleeping.arguments.is_empty() {
                MultiValue::from_iter([Value::Number(elapsed), Value::Number(now)])
            } else {
                MultiValue::from_vec(sleeping.arguments)
            };
            self.resume_thread(sleeping.thread, arguments);
        }
    }

    fn fire_pre_render(&self, dt: f32) {
        if !self.runs_local_scripts() {
            return;
        }
        let mut bound = self.ctx.bound_render_steps.borrow().clone();
        self.ctx.drawing.set(true);
        self.fire(&self.ctx.pre_render, &[Value::Number(f64::from(dt))]);
        bound.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.id.cmp(&b.id)));
        for binding in bound {
            let outcome = self.ctx.call_callback::<()>(&binding.callback, |_| {
                Ok(MultiValue::from_iter([Value::Number(f64::from(dt))]))
            });
            if let Err(error) = outcome {
                self.push_error_log(format!("BindRender callback failed: {error}"));
            }
        }
        self.ctx.drawing.set(false);
    }
}

impl ScriptRuntime for ScriptHost {
    fn run_script_system(&self, system: ScriptSystem, frame: &mut Frame) {
        ScriptHost::run_script_system(self, system, frame);
    }

    fn wants_fixed_ticks(&self) -> bool {
        ScriptHost::wants_fixed_ticks(self)
    }

    fn step_movement_modes(&self, dt: f32) {
        self.ctx
            .world
            .session(|| ScriptHost::step_movement_modes(self, dt));
    }

    fn collect_between_frames(&self) {
        ScriptHost::collect_between_frames(self);
    }

    fn record_frame_timings(&self, frame: &Frame, total_ms: f32) {
        ScriptHost::record_frame_timings(self, frame, total_ms);
    }
}
