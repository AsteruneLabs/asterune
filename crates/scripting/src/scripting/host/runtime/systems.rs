use asterune_platform::time::Instant;

use mlua::{MultiValue, ThreadStatus, Value};

use super::loading::{load_script, script_environment};
use crate::instance::{InstanceComponent, InstanceId};
use crate::schedule::Role;
use crate::scripting::context::{Ctx, ScriptIdentity, VmThread};
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::parallel::groups;
use crate::scripting::parallel::groups::inherit_group;
use crate::scripting::script_identity::{inherit_identity, tag_identity, tag_run};
use crate::scripting::signals::VmFunction;
use crate::scripting::systems::runtime::{SystemEntry, SystemRun};
use crate::scripting::systems::{ScheduleReport, define, report, tracking};
use crate::system_phase::INERT_SYSTEM;
use crate::system_phase::SystemPhase;
use crate::system_phase::SystemPlace;
use crate::system_phase::system_place;

impl ScriptHost {
    pub(super) fn start_system(
        &self,
        id: InstanceId,
        name: &str,
        source: &str,
        identity: ScriptIdentity,
    ) {
        let vm = self.vm_for_script(Some(id));
        let run = self.ctx.start_script_run(id);
        let chunk = match script_environment(&vm, &self.ctx, Some(id)).and_then(|environment| {
            tag_run(&vm, environment.clone(), Some(run));
            load_script(
                &vm,
                &self.ctx,
                source,
                format!("System.{name}"),
                environment,
                Some(id),
            )
        }) {
            Ok(chunk) => chunk,
            Err(error) => {
                self.push_error_log(format!("System '{name}' failed to compile: {error}"));
                return;
            }
        };
        let server = identity == ScriptIdentity::Server;
        let ctx = self.ctx.clone();
        let started = define::starter(&vm).and_then(|starter| {
            let register = vm.create_function(move |lua, returned: MultiValue| {
                define::register(lua, &ctx, id, server, returned)
            })?;
            Ok((vm.create_thread(starter)?, register))
        });
        let (thread, register) = match started {
            Ok(started) => started,
            Err(error) => {
                self.push_error_log(format!("System '{name}' failed to start: {error}"));
                return;
            }
        };
        tag_identity(&vm, thread.clone(), Some(identity));
        tag_run(&vm, thread.clone(), Some(run));
        groups::tag_group(&vm, thread.clone(), self.ctx.owning_group(id));
        self.resume_thread(
            VmThread::new(&vm, thread),
            MultiValue::from_iter([Value::Function(chunk), Value::Function(register)]),
        );
    }

    pub(super) fn refresh_system_schedule(&self) {
        let (topology, eligibility) = (
            self.ctx.world.borrow().instances().topology_revision(),
            self.ctx.script_eligibility_revision.get(),
        );
        {
            let systems = self.ctx.systems.borrow();
            if !systems.needs_build(topology, eligibility)
                || (systems.is_empty() && systems.schedule.is_empty())
            {
                return;
            }
        }
        let messages = {
            let world = self.ctx.world.borrow();
            let arena = world.instances();
            let runs = |entry: &SystemEntry| -> Result<(), String> {
                let node = arena.get(entry.id).ok_or_else(|| "destroyed".to_owned())?;
                if let InstanceComponent::Script(script) = &node.component
                    && script.disabled
                {
                    return Err("Disabled".to_owned());
                }
                let expected = if entry.server {
                    SystemPlace::Server
                } else {
                    SystemPlace::Client
                };
                match system_place(arena, entry.id) {
                    Some(place) if place == expected => Ok(()),
                    _ => Err(format!("moved: {}", INERT_SYSTEM)),
                }
            };
            self.ctx
                .systems
                .borrow_mut()
                .build(arena, topology, eligibility, runs)
        };
        self.say_system_messages(messages);
    }

    fn say_system_messages(&self, messages: Vec<(bool, String)>) {
        for (error, text) in messages {
            if error {
                self.push_error_log(text);
            } else {
                self.ctx.record_log(ScriptLogLevel::Warning, text);
            }
        }
    }

    pub(super) fn run_astra_systems(&self, phase: SystemPhase, dt: f32) {
        let (due, refused) = {
            let mut systems = self.ctx.systems.borrow_mut();
            if systems.is_empty() {
                return;
            }
            systems.due(phase, f64::from(dt), |_| Ok(()))
        };
        self.say_system_messages(refused);
        if due.is_empty() {
            return;
        }
        let mut runs = Vec::with_capacity(due.len());
        for system in due {
            let tracking = tracking::begin();
            let started = Instant::now();
            let error = self.run_system_function(&system.run, system.dt).err();
            runs.push(SystemRun {
                id: system.id,
                ms: started.elapsed().as_secs_f64() * 1000.0,
                tracking: tracking.finish(),
                error,
            });
        }
        let messages = {
            let world = self.ctx.world.borrow();
            self.ctx
                .systems
                .borrow_mut()
                .finish(phase, runs, world.instances())
        };
        self.say_system_messages(messages);
    }

    pub(crate) fn run_system_function(&self, run: &VmFunction, dt: f64) -> Result<(), String> {
        let Some(vm) = run.vm() else {
            return Err(
                "its ExecutionGroup has been destroyed, and its Astra state with it".into(),
            );
        };
        let thread = vm
            .create_thread(run.function.clone())
            .map_err(|error| error.to_string())?;
        inherit_identity(&vm, &thread, &run.function);
        inherit_group(&vm, &thread, &run.function);
        let thread = VmThread::new(&vm, thread);
        let outcome = self
            .ctx
            .resume_thread_for(&thread, MultiValue::from_iter([Value::Number(dt)]));
        match outcome {
            Some(Err(error)) => Err(error.to_string()),
            _ if thread.status() == ThreadStatus::Resumable => {
                if let Ok(noop) = vm.create_function(|_, _: MultiValue| Ok(())) {
                    let _ = thread.thread.reset(noop);
                }
                Err(
                    "run waited (task.wait, WaitForChild, :Wait() or another call that \
                     yields). A System's run is called every frame and has to return: use \
                     interval = seconds to run less often, or keep waiting work in a Script"
                        .to_owned(),
                )
            }
            _ => Ok(()),
        }
    }

    pub fn schedule_report(&self) -> ScheduleReport {
        self.schedule_report_for(self.frame_role())
    }

    pub fn schedule_report_for(&self, role: Role) -> ScheduleReport {
        self.ctx.schedule_report(role)
    }
}

impl Ctx {
    pub(crate) fn frame_role(&self) -> Role {
        let local = self.host_identity == ScriptIdentity::Client || self.run_local_scripts.get();
        if !local {
            Role::Server
        } else if self.host_identity == ScriptIdentity::Client {
            Role::Client
        } else {
            Role::Solo
        }
    }

    pub(crate) fn schedule_report(&self, role: Role) -> ScheduleReport {
        let timings = self.step_timings.get().systems;
        let world = self.world.borrow();
        let systems = self.systems.borrow();
        report::build(
            &systems,
            world.instances(),
            world.entities(),
            role,
            &timings,
        )
    }
}
