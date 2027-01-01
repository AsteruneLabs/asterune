use mlua::{Function, IntoLua, Lua, Thread, Value};

use crate::instance::{ExecutionGroupComponent, InstanceComponent, InstanceId};
use crate::scripting::context::{Ctx, VmThread};
use crate::scripting::host::setup::{ScriptLogLevel, lane_count_of_this_machine};
use crate::scripting::parallel::shared_table::{SharedTable, SharedValue};
use crate::scripting::signals::{Hub, VmFunction};
use crate::shared_state::{Shared, SharedCell};

const GROUP_TAGS: &str = "asterune_group_tags";

const STATE_ID: &str = "asterune_state_id";

pub(super) fn install_state_id(lua: &Lua) -> mlua::Result<()> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    lua.set_named_registry_value(STATE_ID, id)
}

pub(crate) fn state_id(lua: &Lua) -> u32 {
    lua.named_registry_value::<u32>(STATE_ID).unwrap_or(0)
}

pub(crate) enum ParallelWork {
    Resume(VmThread),
    Call {
        callback: VmFunction,
        arguments: Vec<Value>,
    },
    System {
        id: InstanceId,
        position: u32,
        run: VmFunction,
        dt: f64,
    },
    EntitySystem(crate::scripting::bindings::entities::systems::ParallelEntityWork),
}

impl ParallelWork {
    pub(super) fn state(&self) -> Option<u32> {
        let vm = match self {
            Self::Resume(thread) => thread.vm()?,
            Self::Call { callback, .. } => callback.vm()?,
            Self::System { run, .. } => run.vm()?,
            Self::EntitySystem(work) => return work.state(),
        };
        Some(state_id(&vm))
    }
}

pub(crate) struct ParallelRuntime {
    pub(crate) queued: Shared<std::collections::BTreeMap<InstanceId, Vec<ParallelWork>>>,
    pub(crate) resynchronizing: Shared<Vec<VmThread>>,
    pub(super) posted: Shared<Vec<PostedMessage>>,
    pub(crate) globals: Shared<std::collections::BTreeMap<InstanceId, GroupGlobals>>,
    pub(super) registry: Shared<std::collections::BTreeMap<String, SharedTable>>,
    pub(crate) last_barrier: SharedCell<ParallelBarrierStats>,
    pub(crate) lane_count: usize,
    pub(crate) placement: Shared<std::collections::BTreeMap<InstanceId, usize>>,
    pub(crate) rng: Shared<std::collections::BTreeMap<InstanceId, u64>>,
}

pub(crate) struct GroupGlobals {
    state: u32,
    globals: mlua::Table,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ParallelBarrierStats {
    pub groups: usize,
    pub items: usize,
    pub resynchronized: usize,
    pub lanes: usize,
    pub worker_threads: usize,
}

pub(super) struct PostedMessage {
    pub(super) group: InstanceId,
    pub(super) topic: String,
    pub(super) arguments: Vec<Option<SharedValue>>,
}

impl Default for ParallelRuntime {
    fn default() -> Self {
        Self {
            queued: Shared::new(std::collections::BTreeMap::new()),
            resynchronizing: Shared::new(Vec::new()),
            posted: Shared::new(Vec::new()),
            globals: Shared::new(std::collections::BTreeMap::new()),
            registry: Shared::new(std::collections::BTreeMap::new()),
            last_barrier: SharedCell::new(ParallelBarrierStats::default()),
            lane_count: lane_count_of_this_machine(),
            placement: Shared::new(std::collections::BTreeMap::new()),
            rng: Shared::new(std::collections::BTreeMap::new()),
        }
    }
}

pub(super) fn install_group_tags(lua: &Lua) -> mlua::Result<()> {
    let tags = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__mode", "k")?;
    tags.try_set_metatable(Some(meta))?;
    lua.set_named_registry_value(GROUP_TAGS, tags)
}

fn group_tags(lua: &Lua) -> Option<mlua::Table> {
    lua.named_registry_value::<mlua::Table>(GROUP_TAGS).ok()
}

pub(crate) fn tag_group(lua: &Lua, value: impl IntoLua, group: Option<InstanceId>) {
    let (Some(group), Some(tags)) = (group, group_tags(lua)) else {
        return;
    };
    let _ = tags.set(value, group);
}

pub(crate) fn tagged_group(lua: &Lua, value: impl IntoLua) -> Option<InstanceId> {
    group_tags(lua)?
        .get::<Option<InstanceId>>(value)
        .ok()
        .flatten()
}

pub(crate) fn current_group(lua: &Lua) -> Option<InstanceId> {
    tagged_group(lua, lua.current_thread())
}

pub(crate) fn inherit_group(lua: &Lua, thread: &Thread, callback: &Function) {
    let group = tagged_group(lua, callback.clone()).or_else(|| current_group(lua));
    tag_group(lua, thread.clone(), group);
}

impl Ctx {
    pub(crate) fn report_uncrossable_argument(&self) {
        self.record_log(
            ScriptLogLevel::Error,
            "a handler in another ExecutionGroup was not called: one of the signal's arguments \
             cannot cross a group boundary. Instances, numbers, strings, booleans and the \
             SharedTable value types can; functions, coroutines and tables holding them cannot. \
             Send a name or an id and let the handler look it up."
                .to_owned(),
        );
    }

    pub(crate) fn owning_group(&self, id: InstanceId) -> Option<InstanceId> {
        let world = self.world.borrow();
        let instances = world.instances();
        let mut current = Some(id);
        while let Some(node_id) = current {
            let node = instances.get(node_id)?;
            if node.class == crate::instance::ClassId::ExecutionGroup {
                return Some(node_id);
            }
            current = node.parent;
        }
        None
    }

    pub(crate) fn group_mode(&self, group: InstanceId) -> Option<ExecutionGroupComponent> {
        match self.world.borrow().node(group)?.component {
            InstanceComponent::ExecutionGroup(component) => Some(component),
            _ => None,
        }
    }

    fn group_name(&self, group: InstanceId) -> String {
        self.world
            .borrow()
            .node(group)
            .map(|node| node.name.clone())
            .unwrap_or_else(|| "ExecutionGroup".to_owned())
    }

    pub(crate) fn queue_parallel(&self, group: InstanceId, work: ParallelWork) {
        if self.world.borrow().node(group).is_none() {
            return;
        }
        self.parallel
            .queued
            .borrow_mut()
            .entry(group)
            .or_default()
            .push(work);
    }

    pub(crate) fn queue_parallel_listeners(&self, hub: &Hub, arguments: &[Value]) {
        self.queue_parallel_listeners_before(hub, arguments, u64::MAX);
    }

    pub(crate) fn queue_parallel_listeners_before(
        &self,
        hub: &Hub,
        arguments: &[Value],
        before: u64,
    ) {
        let handlers: Vec<VmFunction> = {
            let hub = hub.borrow();
            if hub.parallel.is_empty() {
                return;
            }
            hub.parallel
                .iter()
                .filter(|(id, _)| *id < before)
                .map(|(_, callback)| callback.clone())
                .collect()
        };
        for callback in handlers {
            let Some(vm) = callback.vm() else { continue };
            let Some(group) = tagged_group(&vm, callback.function.clone()) else {
                continue;
            };
            self.queue_parallel(
                group,
                ParallelWork::Call {
                    callback,
                    arguments: arguments.to_vec(),
                },
            );
        }
    }

    pub(crate) fn group_globals(&self, lua: &Lua, group: InstanceId) -> mlua::Result<mlua::Table> {
        let state = state_id(lua);
        if let Some(existing) = self.parallel.globals.borrow().get(&group)
            && existing.state == state
        {
            return Ok(existing.globals.clone());
        }
        let globals = lua.create_table()?;
        self.parallel.globals.borrow_mut().insert(
            group,
            GroupGlobals {
                state,
                globals: globals.clone(),
            },
        );
        Ok(globals)
    }

    pub(crate) fn invalidate_group_state(&self, group: InstanceId) {
        self.parallel.globals.borrow_mut().remove(&group);
        self.module_cache
            .borrow_mut()
            .retain(|(owner, _), _| *owner != Some(group));
    }

    pub(crate) fn drop_instance_script_state(&self, id: InstanceId) {
        use crate::instance::ClassId;
        if self.scripted_instances.borrow_mut().remove(&id) {
            let mut hubs = Vec::new();
            self.instance_events.borrow_mut().retain(|(owner, _), hub| {
                let keep = *owner != id;
                if !keep {
                    hubs.push(hub.clone());
                }
                keep
            });
            self.keyed_instance_events
                .borrow_mut()
                .retain(|(owner, _), keyed| {
                    let keep = *owner != id;
                    if !keep {
                        hubs.extend(keyed.values().cloned());
                    }
                    keep
                });
            for touch_hubs in [&self.touched, &self.touch_ended] {
                if let Some(hub) = touch_hubs.borrow_mut().remove(&id) {
                    hubs.push(hub);
                }
            }
            for hub in &hubs {
                for waiter in &hub.borrow().waiters {
                    self.signal_waits.borrow_mut().remove(&waiter.key());
                }
            }
            self.remote_callbacks.borrow_mut().remove(&id);
            self.key_callbacks.borrow_mut().remove(&id);
        }
        let class = self
            .world
            .borrow()
            .instances()
            .get_including_destroyed(id)
            .map(|node| node.class);
        match class {
            Some(ClassId::Script) => {
                self.auto_started_scripts.borrow_mut().remove(&id);
                self.end_script_run(id);
            }
            Some(ClassId::System) => {
                self.auto_started_scripts.borrow_mut().remove(&id);
                self.end_script_run(id);
                self.systems.borrow_mut().remove(id);
            }
            Some(ClassId::ModuleScript) => {
                self.module_cache
                    .borrow_mut()
                    .retain(|(_, module), _| *module != id);
            }
            Some(ClassId::ExecutionGroup) => {
                self.invalidate_group_state(id);
                self.parallel.queued.borrow_mut().remove(&id);
                self.parallel
                    .posted
                    .borrow_mut()
                    .retain(|message| message.group != id);
                self.parallel.placement.borrow_mut().remove(&id);
                self.parallel.rng.borrow_mut().remove(&id);
            }
            _ => {}
        }
    }
}

const GROUP_MODE_QUERY: &str = "asterune_group_mode";

pub(super) fn install_group_mode_query(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    let ctx = ctx.clone();
    let query = lua.create_function(move |_, group: InstanceId| {
        let mode = match ctx.group_mode(group) {
            None => GROUP_GONE,
            Some(mode) if mode.is_parallel() => GROUP_PARALLEL,
            Some(_) => GROUP_SERIAL,
        };
        Ok((mode, ctx.group_name(group)))
    })?;
    lua.set_named_registry_value(GROUP_MODE_QUERY, query)
}

const GROUP_GONE: u8 = 0;
const GROUP_SERIAL: u8 = 1;
const GROUP_PARALLEL: u8 = 2;

fn group_mode_of(lua: &Lua, group: InstanceId) -> (u8, String) {
    lua.named_registry_value::<Function>(GROUP_MODE_QUERY)
        .and_then(|query| query.call::<(u8, String)>(group))
        .unwrap_or((GROUP_GONE, "ExecutionGroup".to_owned()))
}

pub(super) fn group_is_parallel(lua: &Lua, group: InstanceId) -> (bool, String) {
    let (mode, name) = group_mode_of(lua, group);
    (mode == GROUP_PARALLEL, name)
}

pub(crate) fn require_parallel_group(lua: &Lua, what: &str) -> mlua::Result<InstanceId> {
    let Some(group) = current_group(lua) else {
        return Err(mlua::Error::runtime(format!(
            "{what} requires the calling script to be inside an ExecutionGroup. Put the script \
             under one and set that group's ExecutionMode to Parallel."
        )));
    };
    match group_mode_of(lua, group) {
        (GROUP_PARALLEL, _) => Ok(group),
        (GROUP_GONE, name) => Err(mlua::Error::runtime(format!(
            "{what} failed: ExecutionGroup '{name}' has been destroyed."
        ))),
        (_, name) => Err(mlua::Error::runtime(format!(
            "{what} requires ExecutionGroup '{name}' to have ExecutionMode Parallel (currently Serial)."
        ))),
    }
}
