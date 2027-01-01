use asterune_platform::time::Instant;
use std::collections::{BTreeMap, HashMap};

use mlua::{MultiValue, Value};

use crate::instance::InstanceId;
use crate::phase;
use crate::phase::PhaseGuard;
use crate::scripting::components::recorded::{self, RecordedWrite, Writer};
use crate::scripting::context::{KeyedSignal, VmThread};
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::instances::tree::args_for;
use crate::scripting::parallel::groups::{
    ParallelBarrierStats, ParallelWork, inherit_group, tag_group,
};
use crate::scripting::parallel::shared_lua::from_shared;
use crate::scripting::script_identity::inherit_identity;
use crate::scripting::signals::{Hub, VmFunction};
use crate::scripting::systems::order::tree_key;
use crate::scripting::systems::runtime::SystemRun;
use crate::scripting::systems::tracking;
use crate::system_phase::SystemPhase;
use crate::world::ParallelWorld;

#[derive(Default)]
struct LaneReport {
    lane: usize,
    items: usize,
    thread: Option<asterune_platform::thread::ThreadId>,
    groups_gone: usize,
    errors: Vec<String>,
    writes: Vec<String>,
    writes_dropped: usize,
    rebuilds: Vec<String>,
    rebuilds_dropped: usize,
    recorded: Vec<RecordedWrite>,
    systems: Vec<SystemRun>,
    panicked: Option<String>,
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&'static str>() {
        return (*message).to_owned();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "panicked with a payload that is not a message".to_owned()
}

impl ScriptHost {
    pub(crate) fn run_parallel_phase(&self, dt: f32) {
        assert!(
            !self.ctx.world.session_open(),
            "the parallel phase began inside a world session"
        );
        self.deliver_group_messages();
        let mut queued: BTreeMap<InstanceId, Vec<ParallelWork>> =
            std::mem::take(&mut *self.ctx.parallel.queued.borrow_mut());
        let (due, refused) = {
            let mut systems = self.ctx.systems.borrow_mut();
            if systems.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                systems.due(SystemPhase::Parallel, f64::from(dt), |entry| {
                    let Some(group) = entry.group else {
                        return Err("a parallel System has no ExecutionGroup".to_owned());
                    };
                    match self.ctx.group_mode(group) {
                        Some(mode) if mode.is_parallel() => Ok(()),
                        _ => Err(format!(
                            "{} has parallel = true, and its ExecutionGroup no longer has \
                             ExecutionMode Parallel, so it did not run. Set the group's \
                             ExecutionMode back to Parallel, or remove parallel = true",
                            self.ctx
                                .world
                                .borrow()
                                .instances()
                                .full_name(entry.id)
                                .unwrap_or_default()
                        )),
                    }
                })
            }
        };
        for (error, text) in refused {
            if error {
                self.push_error_log(text);
            }
        }
        let gathering = Instant::now();
        let entity_systems = crate::scripting::bindings::entities::systems::queue_parallel(
            &self.ctx,
            dt,
            |group, work| {
                queued
                    .entry(group)
                    .or_default()
                    .push(ParallelWork::EntitySystem(work))
            },
        );
        let gathered_ms = gathering.elapsed().as_secs_f32() * 1000.0;
        let system_count = due.len();
        for system in due {
            let Some(group) = system.group else { continue };
            queued.entry(group).or_default().push(ParallelWork::System {
                id: system.id,
                position: system.position,
                run: system.run,
                dt: system.dt,
            });
        }
        let batches: Vec<(InstanceId, Vec<ParallelWork>)> = queued
            .into_iter()
            .map(|(group, work)| {
                let work = work
                    .into_iter()
                    .filter_map(|item| self.lane_work(item))
                    .collect();
                (group, work)
            })
            .filter(|(_, work): &(InstanceId, Vec<ParallelWork>)| !work.is_empty())
            .collect();
        let ranks: HashMap<InstanceId, u32> = {
            let world = self.ctx.world.borrow();
            let arena = world.instances();
            let mut groups: Vec<(Vec<u32>, InstanceId)> = batches
                .iter()
                .map(|(group, _)| (tree_key(arena, *group), *group))
                .collect();
            groups.sort();
            groups
                .into_iter()
                .enumerate()
                .map(|(rank, (_, group))| (group, rank as u32))
                .collect()
        };
        let mut recorded_writes: Vec<RecordedWrite> = Vec::new();
        let mut system_runs: Vec<SystemRun> = Vec::with_capacity(system_count);
        let mut stats = ParallelBarrierStats::default();
        if !batches.is_empty() {
            stats.groups = batches.len();
            {
                let world = self.ctx.world.borrow();
                let _view = ParallelWorld::open(&world);
            }
            let lanes = self.lanes_for(batches);
            let reports: Vec<LaneReport> = if lanes.len() < 2 {
                lanes
                    .into_iter()
                    .map(|(lane, work)| self.run_lane(lane, work, &ranks))
                    .collect()
            } else {
                let mut slots: Vec<Option<LaneReport>> = (0..lanes.len()).map(|_| None).collect();
                let ranks = &ranks;
                crate::entities::pool().install(|| {
                    rayon::scope(|scope| {
                        for (slot, (lane, work)) in slots.iter_mut().zip(lanes) {
                            scope.spawn(move |_| {
                                *slot = Some(
                                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                        || self.run_lane(lane, work, ranks),
                                    )) {
                                        Ok(report) => report,
                                        Err(payload) => LaneReport {
                                            lane,
                                            panicked: Some(panic_message(&payload)),
                                            ..LaneReport::default()
                                        },
                                    },
                                );
                            });
                        }
                    })
                });
                slots.into_iter().flatten().collect()
            };
            stats.lanes = reports.len();
            let mut threads: Vec<asterune_platform::thread::ThreadId> =
                Vec::with_capacity(reports.len());
            for mut report in reports {
                recorded_writes.append(&mut report.recorded);
                system_runs.append(&mut report.systems);
                stats.groups -= report.groups_gone;
                stats.items += report.items;
                if let Some(thread) = report.thread
                    && !threads.contains(&thread)
                {
                    threads.push(thread);
                }
                self.report_lane(report);
            }
            stats.worker_threads = threads.len();
        }
        if !entity_systems.is_empty() {
            let collecting = Instant::now();
            let (slowest, errors) = crate::scripting::bindings::entities::systems::collect_parallel(
                &self.ctx,
                entity_systems,
            );
            for error in errors {
                self.push_error_log(error);
            }
            let ms = gathered_ms + slowest + collecting.elapsed().as_secs_f32() * 1000.0;
            self.ctx
                .world
                .borrow_mut()
                .entities_mut()
                .add_phase_ms(SystemPhase::Parallel, ms);
        }
        self.apply_recorded_writes(recorded_writes, system_runs, &ranks);
        let (writes, writes_dropped) = phase::drain_datamodel_writes();
        let (rebuilds, rebuilds_dropped) = phase::drain_cache_rebuilds();
        self.report_lane(LaneReport {
            errors: phase::drain_deferred_errors(),
            writes,
            writes_dropped,
            rebuilds,
            rebuilds_dropped,
            ..LaneReport::default()
        });
        self.ctx.parallel.last_barrier.set(stats);
    }

    pub(crate) fn resynchronize(&self) {
        let resuming = std::mem::take(&mut *self.ctx.parallel.resynchronizing.borrow_mut());
        let mut stats = self.ctx.parallel.last_barrier.get();
        stats.resynchronized = resuming.len();
        self.ctx.parallel.last_barrier.set(stats);
        for thread in resuming {
            self.resume_thread(thread, MultiValue::new());
        }
    }

    fn lanes_for(
        &self,
        batches: Vec<(InstanceId, Vec<ParallelWork>)>,
    ) -> std::collections::BTreeMap<usize, Vec<(InstanceId, Vec<ParallelWork>)>> {
        let mut by_state: std::collections::BTreeMap<
            usize,
            std::collections::BTreeMap<InstanceId, Vec<ParallelWork>>,
        > = std::collections::BTreeMap::new();
        for (group, work) in batches {
            for item in work {
                let Some(state) = item.state() else { continue };
                by_state
                    .entry(state as usize)
                    .or_default()
                    .entry(group)
                    .or_default()
                    .push(item);
            }
        }
        by_state
            .into_iter()
            .map(|(state, groups)| (state, groups.into_iter().collect()))
            .collect()
    }

    fn run_lane(
        &self,
        lane: usize,
        batches: Vec<(InstanceId, Vec<ParallelWork>)>,
        ranks: &HashMap<InstanceId, u32>,
    ) -> LaneReport {
        let _phase = PhaseGuard::parallel();
        let report = std::cell::RefCell::new(LaneReport {
            lane,
            thread: Some(asterune_platform::thread::current().id()),
            ..LaneReport::default()
        });
        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.ctx.world.hold(|| {
                for (group, work) in batches {
                    if self.ctx.world.borrow().node(group).is_none() {
                        report.borrow_mut().groups_gone += 1;
                        continue;
                    }
                    report.borrow_mut().items += work.len();
                    let rank = ranks.get(&group).copied().unwrap_or(u32::MAX);
                    for item in work {
                        match item {
                            ParallelWork::System {
                                id,
                                position,
                                run,
                                dt,
                            } => {
                                let run = recorded::as_writer(Writer::system(position), || {
                                    let tracking = tracking::begin();
                                    let started = Instant::now();
                                    let error = self.run_system_function(&run, dt).err();
                                    SystemRun {
                                        id,
                                        ms: started.elapsed().as_secs_f64() * 1000.0,
                                        tracking: tracking.finish(),
                                        error,
                                    }
                                });
                                report.borrow_mut().systems.push(run);
                            }
                            ParallelWork::EntitySystem(work) => work.run(&self.ctx),
                            item => recorded::as_writer(Writer::group(rank), || {
                                self.run_parallel_item(group, item)
                            }),
                        }
                    }
                }
            })
        }));
        let (writes, writes_dropped) = phase::drain_datamodel_writes();
        let (rebuilds, rebuilds_dropped) = phase::drain_cache_rebuilds();
        let mut report = report.into_inner();
        report.recorded = recorded::drain();
        report.errors = phase::drain_deferred_errors();
        report.writes = writes;
        report.writes_dropped = writes_dropped;
        report.rebuilds = rebuilds;
        report.rebuilds_dropped = rebuilds_dropped;
        if let Err(payload) = died {
            report.panicked = Some(panic_message(&payload));
        }
        report
    }

    fn lane_work(&self, item: ParallelWork) -> Option<ParallelWork> {
        let ParallelWork::Call {
            callback,
            arguments,
        } = item
        else {
            return Some(item);
        };
        let vm = callback.vm()?;
        let Some(arguments) = args_for(&self.lua, &vm, &self.ctx, &arguments) else {
            self.push_error_log(
                "a parallel handler could not be given its arguments: only values a \
                 SharedTable can hold cross a group boundary"
                    .to_owned(),
            );
            return None;
        };
        Some(ParallelWork::Call {
            callback,
            arguments,
        })
    }

    fn run_parallel_item(&self, group: InstanceId, item: ParallelWork) {
        match item {
            ParallelWork::System { .. } | ParallelWork::EntitySystem(_) => {}
            ParallelWork::Resume(thread) => self.resume_thread(thread, MultiValue::new()),
            ParallelWork::Call {
                callback,
                arguments,
            } => {
                let Some(vm) = callback.vm() else { return };
                match vm.create_thread(callback.function.clone()) {
                    Ok(thread) => {
                        inherit_identity(&vm, &thread, &callback);
                        tag_group(&vm, thread.clone(), Some(group));
                        self.resume_thread(
                            VmThread::new(&vm, thread),
                            MultiValue::from_iter(arguments),
                        );
                    }
                    Err(error) => {
                        self.push_error_log(format!("parallel handler failed to start: {error}"))
                    }
                }
            }
        }
    }

    fn deliver_group_messages(&self) {
        let posted = std::mem::take(&mut *self.ctx.parallel.posted.borrow_mut());
        for message in posted {
            let hub = self
                .ctx
                .keyed_instance_events
                .borrow()
                .get(&(message.group, KeyedSignal::Message))
                .and_then(|hubs| hubs.get(message.topic.as_str()))
                .cloned();
            let Some(hub) = hub else { continue };
            let mut arguments = Vec::with_capacity(message.arguments.len());
            for argument in &message.arguments {
                let value = match argument {
                    Some(value) => match from_shared(&self.lua, value) {
                        Ok(value) => value,
                        Err(error) => {
                            self.push_error_log(format!(
                                "ExecutionGroup message '{}' could not be delivered: {error}",
                                message.topic
                            ));
                            Value::Nil
                        }
                    },
                    None => Value::Nil,
                };
                arguments.push(value);
            }
            self.ctx.drop_ended_listeners(&hub);
            self.ctx.queue_parallel_listeners(&hub, &arguments);
            self.fire_serial_listeners(&hub, &arguments);
        }
    }

    fn fire_serial_listeners(&self, hub: &Hub, arguments: &[Value]) {
        let listeners: Vec<VmFunction> = hub
            .borrow()
            .listeners
            .iter()
            .map(|(_, callback)| callback.clone())
            .collect();
        for listener in listeners {
            let Some(vm) = listener.vm() else { continue };
            let Some(arguments) = args_for(&self.lua, &vm, &self.ctx, arguments) else {
                continue;
            };
            match vm.create_thread(listener.function.clone()) {
                Ok(thread) => {
                    inherit_identity(&vm, &thread, &listener);
                    inherit_group(&vm, &thread, &listener);
                    self.resume_thread(
                        VmThread::new(&vm, thread),
                        MultiValue::from_iter(arguments),
                    );
                }
                Err(error) => tracing::warn!("Failed to start message handler: {error}"),
            }
        }
    }

    fn report_lane(&self, report: LaneReport) {
        for error in report.errors {
            self.push_error_log(error);
        }
        if let Some(panicked) = report.panicked {
            self.push_error_log(format!(
                "parallel phase: worker lane {} panicked: {panicked}; remaining queued work for \
                 this frame was skipped (engine bug)",
                report.lane
            ));
        }
        for rebuild in report.rebuilds {
            self.push_error_log(format!(
                "parallel phase: {rebuild} triggered a cache rebuild on a worker thread (possible \
                 data race)"
            ));
        }
        if report.rebuilds_dropped > 0 {
            self.push_error_log(format!(
                "parallel phase: {} further cache rebuilds this frame were not listed",
                report.rebuilds_dropped
            ));
        }
        for write in report.writes {
            self.push_error_log(format!(
                "parallel phase: {write} wrote to the DataModel. The parallel phase holds it \
                 frozen; call task.synchronize() before writing, or send the result to serial \
                 code with ExecutionGroup:Message."
            ));
        }
        if report.writes_dropped > 0 {
            self.push_error_log(format!(
                "parallel phase: {} further DataModel writes this frame were not listed",
                report.writes_dropped
            ));
        }
    }

    fn apply_recorded_writes(
        &self,
        writes: Vec<RecordedWrite>,
        runs: Vec<SystemRun>,
        ranks: &HashMap<InstanceId, u32>,
    ) {
        if writes.is_empty() && runs.is_empty() {
            return;
        }
        let applied = {
            let mut world = self.ctx.world.borrow_mut();
            recorded::apply(world.instances_mut(), writes)
        };
        for refused in applied.refused {
            self.push_error_log(format!(
                "parallel phase: a component write recorded during the phase could not be \
                 applied when it ended: {refused}"
            ));
        }
        let messages = {
            let world = self.ctx.world.borrow();
            let arena = world.instances();
            let mut systems = self.ctx.systems.borrow_mut();
            let mut messages = systems.finish(SystemPhase::Parallel, runs, arena);
            let order = systems.schedule.phases[SystemPhase::Parallel.index()].clone();
            messages.extend(systems.finish_parallel_conflicts(
                &applied.conflicts,
                arena,
                |writer| {
                    if writer.is_system() {
                        let id = *order.get(writer.position() as usize)?;
                        Some((arena.full_name(id)?, Some(id)))
                    } else {
                        let group = ranks
                            .iter()
                            .find(|(_, rank)| **rank == writer.position())
                            .map(|(group, _)| *group)?;
                        Some((
                            format!("code in the ExecutionGroup {}", arena.full_name(group)?),
                            None,
                        ))
                    }
                },
            ));
            messages
        };
        for (error, text) in messages {
            if error {
                self.push_error_log(text);
            } else {
                self.ctx.record_log(ScriptLogLevel::Warning, text);
            }
        }
    }

    pub fn parallel_barrier_stats(&self) -> ParallelBarrierStats {
        self.ctx.parallel.last_barrier.get()
    }
}
