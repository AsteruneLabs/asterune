mod enums_instance;
mod profiler;
mod remote_invoke;
mod values;

use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use anyhow::{Result, anyhow};
pub(crate) use enums_instance::{enum_root, enum_type_table};
use mlua::{Function, Lua, MultiValue, Value, Variadic, VmState};
pub(crate) use values::install_pure_value_constructors;

use crate::WorldRef;
use crate::instance::{ClassId, InstanceId};
use crate::profiler::sampler;
use crate::scripting::asset_preload::install_asset_preload;
use crate::scripting::bindings::geometry::install_mesh_type;
use crate::scripting::bindings::terrain_jobs;
use crate::scripting::components::query;
use crate::scripting::context::{
    Ctx, CtxState, LaneVms, Scheduler, SchedulerInner, ScriptIdentity, StepTimings,
};
use crate::scripting::debugger;
use crate::scripting::debugger::Debugger;
#[cfg(feature = "dev-tools")]
use crate::scripting::dev_tools::install_dev_tools;
use crate::scripting::host::runtime::loading::require_value;
use crate::scripting::host::setup::enums_instance::install_enums_and_instance;
use crate::scripting::host::setup::remote_invoke::install_remote_invoke;
use crate::scripting::host::setup::values::install_value_constructors;
use crate::scripting::http::install_http_service;
use crate::scripting::instances::tree::{InstanceValues, remote_value, tree_instance_reference};
use crate::scripting::mouse::MouseRegistry;
use crate::scripting::parallel::groups::{ParallelRuntime, current_group};
use crate::scripting::parallel::library::install_parallel_runtime;
use crate::scripting::script_identity::install_identity_tags;
use crate::scripting::services::datastore::install_storage_service;
use crate::scripting::services::game::LuaGame;
use crate::scripting::services::json::install_json_library;
use crate::scripting::services::log::LOG_HISTORY_LINES;
use crate::scripting::services::object::LuaServiceObject;
#[cfg(feature = "navigation")]
use crate::scripting::services::path;
use crate::scripting::services::players::LuaPlayers;
use crate::scripting::services::runtime::LuaTime;
use crate::scripting::services::sound::LuaAudio;
use crate::scripting::services::vr::VrHandHubs;
use crate::scripting::services::world::LuaWorld;
use crate::scripting::signals::{Hub, new_hub};
use crate::scripting::systems::define;
use crate::scripting::task_library::install_task_library;
use crate::scripting::values::random_time::install_random_and_time_types;
use crate::shared_state::{Shared, SharedCell};

pub struct ScriptHost {
    pub(crate) lua: Lua,
    pub(super) lanes: Arc<LaneVms>,
    pub(crate) ctx: Ctx,
    surface: HostSurface,
    pub(crate) identity: ScriptIdentity,
    pub(super) player_added: Hub,
    pub(super) player_removing: Hub,
    pub(super) logs: Shared<VecDeque<ScriptLog>>,
    pub(super) instruction_budget: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub(super) time_limit: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

const DEFAULT_INSTRUCTION_BUDGET: u64 = 50_000_000;

const DEFAULT_MEMORY_LIMIT: usize = 512 * 1024 * 1024;

static SCRIPT_STDIO_ECHO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_script_stdio_echo(echo: bool) {
    SCRIPT_STDIO_ECHO.store(echo, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn script_stdio_echo() -> bool {
    SCRIPT_STDIO_ECHO.load(std::sync::atomic::Ordering::Relaxed) && !asterune_log::is_active()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScriptLogLevel {
    Output,
    Warning,
    Error,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptLog {
    pub level: ScriptLogLevel,
    pub message: String,
}

impl ScriptLogLevel {
    pub const fn wire(self) -> u32 {
        match self {
            Self::Output => 0,
            Self::Warning => 1,
            Self::Error => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogRecord {
    pub level: ScriptLogLevel,
    pub message: String,
    pub time: f64,
}

pub(crate) fn lua_err(error: mlua::Error) -> anyhow::Error {
    anyhow!("{error}")
}

impl ScriptHost {
    pub fn new(world: WorldRef, game_name: &str) -> Result<Self> {
        Self::build(world, game_name, ScriptIdentity::Server).map_err(lua_err)
    }

    pub fn new_client(world: WorldRef, game_name: &str) -> Result<Self> {
        Self::build(world, game_name, ScriptIdentity::Client).map_err(lua_err)
    }

    pub fn new_studio(world: WorldRef, game_name: &str) -> Result<Self> {
        Self::build(world, game_name, ScriptIdentity::Studio).map_err(lua_err)
    }

    pub fn allow_local_scripts(&self) {
        self.ctx.run_local_scripts.set(true);
        self.ctx.last_script_scan_revision.set(None);
    }

    pub fn allow_early_scripts(&self) {
        self.ctx.run_early_scripts.set(true);
        self.ctx.last_script_scan_revision.set(None);
    }

    pub fn hold_place_scripts(&self) {
        self.ctx.place_scripts_held.set(true);
        self.ctx.last_script_scan_revision.set(None);
    }

    pub fn release_place_scripts(&self) {
        if self.ctx.place_scripts_held.replace(false) {
            self.ctx.last_script_scan_revision.set(None);
        }
    }

    fn build(world: WorldRef, game_name: &str, identity: ScriptIdentity) -> mlua::Result<Self> {
        world.borrow_mut().places_mut().set_lone_name(game_name);
        let lua = Lua::new();
        let scheduler: Scheduler = Shared::new(SchedulerInner {
            deferred: Vec::new(),
            time: 0.0,
            sleeping: BinaryHeap::new(),
            request_deadlines: BinaryHeap::new(),
            sleep_serial: 0,
        });
        let player_added = new_hub();
        let player_removing = new_hub();
        let user_input_began = new_hub();
        let user_input_ended = new_hub();
        let user_input_changed = new_hub();
        let logs = Shared::new(VecDeque::with_capacity(1000));
        let lanes = Arc::new(LaneVms::default());
        let ctx = Ctx::new(CtxState {
            mouse: Shared::new(MouseRegistry::default()),
            vr_hands: Shared::new(<[VrHandHubs; 2]>::default()),
            vr_navigation_cursor: SharedCell::new(0),
            vr_event_cursor: SharedCell::new(0),
            close_callbacks: Shared::new(Vec::new()),
            close_tasks: Shared::new(Vec::new()),
            invoke_results: Shared::new(Vec::new()),
            invocations: Shared::new(HashMap::new()),
            host_invoke_results: Shared::new(Vec::new()),
            last_script_scan_revision: SharedCell::new(None),
            interface_waits: SharedCell::new(false),
            script_eligibility_revision: SharedCell::new(0),
            world,
            touched: Shared::new(Default::default()),
            touch_ended: Shared::new(Default::default()),
            instance_events: Shared::new(Default::default()),
            join_filter: Shared::new(None),
            player_connections: Shared::new(HashMap::new()),
            admin_commands: Shared::new(HashMap::new()),
            notices: Shared::new(Vec::new()),
            remote_callbacks: Shared::new(HashMap::new()),
            key_callbacks: Shared::new(HashMap::new()),
            remote_outbox: Shared::new(Vec::new()),
            pending_invocations: Shared::new(HashMap::new()),
            next_call_id: SharedCell::new(0),
            tween_hubs: Shared::new(HashMap::new()),
            tween_cursor: SharedCell::new(0),
            animation_handles: Shared::new(Default::default()),
            animation_cursor: SharedCell::new(0),
            sound_cursor: SharedCell::new(0),
            video_cursor: SharedCell::new(0),
            prompt_cursor: SharedCell::new(0),
            gui_service_cursor: SharedCell::new(0),
            click_cursor: SharedCell::new(0),
            trigger_cursor: SharedCell::new(0),
            network_cursor: SharedCell::new(0),
            gui_input_cursor: SharedCell::new(0),
            instance_signal_cursor: SharedCell::new(0),
            bubble_cursor: SharedCell::new(0),
            departure_cursor: SharedCell::new(0),
            player_notice_cursor: SharedCell::new(0),
            action_hubs: Shared::new(Default::default()),
            action_event_cursor: Shared::new(Default::default()),
            controller_cursor: SharedCell::new(0),
            remote_event_cursor: SharedCell::new(0),
            bindable_origin: {
                static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            bindable_cursor: SharedCell::new(0),
            bindable_call_cursor: SharedCell::new(0),
            bindable_answers: Shared::new(Vec::new()),
            remote_rejection_cursor: SharedCell::new(0),
            explosion_cursor: SharedCell::new(0),
            break_cursor: SharedCell::new(0),
            player_cursor: SharedCell::new(0),
            scheduler,
            host_identity: identity,
            run_local_scripts: SharedCell::new(false),
            drawing: SharedCell::new(false),
            run_early_scripts: SharedCell::new(false),
            place_scripts_held: SharedCell::new(false),
            auto_started_scripts: Shared::new(HashSet::new()),
            script_runs: Shared::new(Default::default()),
            module_cache: Shared::new(Default::default()),
            precompiled_scripts: Shared::default(),
            deferred_native: Shared::new(None),
            running_modules: Shared::new(HashSet::new()),
            pre_render: new_hub(),
            pre_animation: new_hub(),
            pre_simulation: new_hub(),
            post_simulation: new_hub(),
            fixed_pre_simulation: new_hub(),
            fixed_post_simulation: new_hub(),
            bound_render_steps: Shared::new(Vec::new()),
            next_render_binding: SharedCell::new(0),
            keyed_instance_events: Shared::new(Default::default()),
            parallel: Arc::new(ParallelRuntime::default()),
            pending_child_waits: Shared::new(Vec::new()),
            collection_added: Shared::new(HashMap::new()),
            component_signals: Shared::new(HashMap::new()),
            builtin_lifecycle: Shared::new(HashMap::new()),
            component_migrations: Shared::new(HashMap::new()),
            systems: Shared::new(Default::default()),
            entity_scripts: Shared::new(Default::default()),
            collection_removed: Shared::new(HashMap::new()),
            user_input_began: user_input_began.clone(),
            user_input_ended: user_input_ended.clone(),
            user_input_changed: user_input_changed.clone(),
            #[cfg(feature = "navigation")]
            path_signals: Shared::new(Default::default()),
            #[cfg(feature = "navigation")]
            path_cursor: SharedCell::new(0),
            terrain_job_signals: Shared::new(Default::default()),
            terrain_job_cursor: SharedCell::new(0),
            scene_signals: Shared::new(Default::default()),
            scene_event_cursor: SharedCell::new(0),
            core_setters: Shared::new(HashMap::new()),
            core_getters: Shared::new(HashMap::new()),
            touch: Shared::default(),
            data_store_cursor: SharedCell::new(0),
            pending_data_stores: Shared::new(HashMap::new()),
            data_store_operations: Shared::new(HashMap::new()),
            pending_content_preloads: Shared::new(HashMap::new()),
            content_cursor: SharedCell::new(0),
            pending_http: Shared::new(HashMap::new()),
            http_cursor: SharedCell::new(0),
            system_calls: Shared::new(Default::default()),
            unshipped_chunks: Shared::new(Default::default()),
            authored_chunks: Shared::new(Default::default()),
            http_objects: Shared::new(Default::default()),
            http_stream_cursor: SharedCell::new(0),
            web_socket_cursor: SharedCell::new(0),
            history: Shared::new(None),
            log_history: Shared::new(VecDeque::with_capacity(LOG_HISTORY_LINES)),
            console: Shared::new(Default::default()),
            log_message: new_hub(),
            log_message_firing: SharedCell::new(false),
            test_checks: SharedCell::new(0),
            test_failures: SharedCell::new(0),
            test_failed: Shared::new(Vec::new()),
            test_finished: SharedCell::new(false),
            test_checked: new_hub(),
            test_finished_hub: new_hub(),
            free_script_id: Shared::new(None),
            step_timings: SharedCell::new(StepTimings::default()),
            lua: lua.weak(),
            lanes: Arc::downgrade(&lanes),
            state_memory_limit: SharedCell::new(DEFAULT_MEMORY_LIMIT),
            scripted_instances: Shared::new(Default::default()),
            signal_waits: Shared::new(HashMap::new()),
            raised_size_told: SharedCell::new(false),
            logs: logs.clone(),
        });
        let surface = HostSurface {
            ctx: ctx.clone(),
            game_name: game_name.to_owned(),
            identity,
            player_added: player_added.clone(),
            player_removing: player_removing.clone(),
            instruction_budget: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
                DEFAULT_INSTRUCTION_BUDGET,
            )),
            time_limit: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };
        install_surface(&lua, &surface)?;
        if identity != ScriptIdentity::Studio
            && let Some(debugger) = debugger::process()
        {
            debugger::attach(&lua, &debugger)?;
        }
        let instruction_budget = surface.instruction_budget.clone();
        let time_limit = surface.time_limit.clone();

        Ok(Self {
            lua,
            lanes,
            ctx,
            surface,
            identity,
            player_added,
            player_removing,
            logs,
            instruction_budget,
            time_limit,
        })
    }
}

thread_local! {
    static INSTRUCTIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static RESUMED_AT: std::cell::Cell<Option<asterune_platform::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

fn add_instructions(ticks: u64) {
    INSTRUCTIONS.with(|count| count.set(count.get().wrapping_add(ticks)));
}

fn instruction_count() -> u64 {
    INSTRUCTIONS.with(std::cell::Cell::get)
}

const INTERRUPT_STRIDE: u64 = 4096;

static MLUA_INTERRUPT: std::sync::OnceLock<
    unsafe extern "C-unwind" fn(*mut mlua::ffi::lua_State, std::ffi::c_int),
> = std::sync::OnceLock::new();

unsafe extern "C-unwind" fn counted_interrupt(
    state: *mut mlua::ffi::lua_State,
    gc: std::ffi::c_int,
) {
    if gc >= 0 {
        return;
    }
    let sampling = sampler::sampling();
    if sampling {
        // SAFETY: the state the VM is interrupting, as the sampler requires.
        unsafe { profiler::interrupt(state) };
    }
    // This call stands for the safepoints since the last one. The sampler wants
    // every safepoint for accuracy; the rest of the time they're just counted.
    // SAFETY: the state the VM is interrupting.
    let ticks = unsafe { mlua::ffi::lua_getinterruptstride(state) } as u64;
    add_instructions(ticks);
    let stride = if sampling { 1 } else { INTERRUPT_STRIDE };
    if stride != ticks {
        // SAFETY: as above.
        unsafe { mlua::ffi::lua_setinterruptstride(state, stride as std::ffi::c_int) };
    }
    if let Some(inner) = MLUA_INTERRUPT.get() {
        // SAFETY: called as the VM calls an interrupt, with its arguments.
        unsafe { inner(state, gc) }
    }
}

pub(super) struct InstructionFrame {
    previous: u64,
    resumed_at: Option<asterune_platform::time::Instant>,
}

impl InstructionFrame {
    pub(super) fn open() -> Self {
        sampler::enter();
        Self {
            previous: INSTRUCTIONS.with(|count| count.replace(0)),
            resumed_at: RESUMED_AT
                .with(|at| at.replace(Some(asterune_platform::time::Instant::now()))),
        }
    }
}

impl Drop for InstructionFrame {
    fn drop(&mut self) {
        INSTRUCTIONS.with(|count| count.set(self.previous));
        RESUMED_AT.with(|at| at.set(self.resumed_at));
        sampler::leave();
    }
}

fn past_time_limit(limit: u64) -> bool {
    limit != 0
        && RESUMED_AT
            .with(std::cell::Cell::get)
            .is_some_and(|at| at.elapsed() > asterune_platform::time::Duration::from_nanos(limit))
}

fn instructions_restart() {
    INSTRUCTIONS.with(|count| count.set(0));
}

fn install_profiler_scopes(lua: &Lua) -> mlua::Result<()> {
    let debug: mlua::Table = lua.globals().get("debug")?;
    debug.set(
        "profilebegin",
        lua.create_function(|_, label: mlua::String| {
            if sampler::scopes() {
                sampler::scope_begin(&label.to_str()?);
            }
            Ok(())
        })?,
    )?;
    debug.set(
        "profileend",
        lua.create_function(|_, ()| {
            sampler::scope_end();
            Ok(())
        })?,
    )?;
    Ok(())
}

#[derive(Clone)]
struct HostSurface {
    ctx: Ctx,
    game_name: String,
    identity: ScriptIdentity,
    player_added: Hub,
    player_removing: Hub,
    instruction_budget: std::sync::Arc<std::sync::atomic::AtomicU64>,
    time_limit: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

fn install_surface(lua: &Lua, surface: &HostSurface) -> mlua::Result<()> {
    {
        let globals = lua.globals();
        install_value_constructors(lua, &globals, &surface.ctx)?;
        install_enums_and_instance(lua, &globals, &surface.ctx)?;
        crate::scripting::components::api::install_component_global(lua, &globals)?;
        query::install_query_global(lua, &globals, &surface.ctx)?;
        define::install_system_global(lua, &globals)?;
        crate::scripting::bindings::entities::install_entities_global(lua, &globals, &surface.ctx)?;
        let services: Shared<rustc_hash::FxHashMap<String, Value>> = Shared::default();

        let world_ud = lua.create_userdata(LuaWorld {
            ctx: surface.ctx.clone(),
        })?;
        lua.set_named_registry_value("asterune_world", &world_ud)?;
        services
            .borrow_mut()
            .insert("World".into(), Value::UserData(world_ud.clone()));

        let players_ud = lua.create_userdata(LuaPlayers {
            ctx: surface.ctx.clone(),
            player_added: surface.player_added.clone(),
            player_removing: surface.player_removing.clone(),
        })?;
        services
            .borrow_mut()
            .insert("Players".into(), Value::UserData(players_ud));

        let run_service_ud = lua.create_userdata(LuaTime {
            ctx: surface.ctx.clone(),
        })?;
        services
            .borrow_mut()
            .insert("Time".into(), Value::UserData(run_service_ud));

        let sound_service = lua.create_userdata(LuaAudio {
            ctx: surface.ctx.clone(),
        })?;
        services
            .borrow_mut()
            .insert("Audio".into(), Value::UserData(sound_service));

        const OWN_USERDATA: &[&str] = &["World", "Players", "Time", "Audio"];
        for (class_name, class_id) in crate::api::classes()
            .filter(|spec| spec.is_service())
            .filter_map(|spec| spec.id().map(|id| (spec.name(), id)))
            .filter(|(name, _)| !OWN_USERDATA.contains(name))
        {
            let Some(id) = surface.ctx.world.borrow().data_model.get_service(class_id) else {
                continue;
            };
            let service = lua.create_userdata(LuaServiceObject {
                ctx: surface.ctx.clone(),
                id,
                class: class_id,
            })?;
            services
                .borrow_mut()
                .insert(class_name.to_owned(), Value::UserData(service));
        }

        {
            let by_id = lua.create_table()?;
            for (class_name, value) in services.borrow().iter() {
                let Some(id) = ClassId::from_name(class_name)
                    .and_then(|class| surface.ctx.world.borrow().data_model.get_service(class))
                else {
                    continue;
                };
                by_id.set(id, value.clone())?;
            }
            lua.set_named_registry_value("asterune_service_instances", by_id)?;
        }

        {
            let cache = lua.create_table()?;
            let meta = lua.create_table()?;
            meta.set("__mode", "v")?;
            cache.try_set_metatable(Some(meta.clone()))?;
            let builtins = lua.create_table()?;
            builtins.try_set_metatable(Some(meta))?;
            lua.set_named_registry_value("asterune_instance_values", &cache)?;
            lua.set_app_data(InstanceValues {
                cache,
                builtins,
                services: lua.named_registry_value("asterune_service_instances")?,
                world_root: lua.named_registry_value("asterune_world")?,
            });
        }

        let game_ud = lua.create_userdata(LuaGame {
            ctx: surface.ctx.clone(),
            name: surface.game_name.clone(),
            services: services.clone(),
        })?;
        globals.set("game", &game_ud)?;
        globals.set("world", &world_ud)?;

        let _ = surface.identity;
        for (name, level) in [
            ("print", ScriptLogLevel::Output),
            ("warn", ScriptLogLevel::Warning),
        ] {
            let ctx = surface.ctx.clone();
            let tostring: mlua::Function = globals.get("tostring")?;
            globals.set(
                name,
                lua.create_function(move |lua, args: Variadic<Value>| {
                    let joined: Vec<String> = args
                        .iter()
                        .map(|value| match value {
                            Value::Vector(_) => tostring.call::<String>(value.clone()),
                            _ => value.to_string(),
                        })
                        .map(Result::unwrap_or_default)
                        .collect();
                    let message: String = joined.join(" ").chars().take(16_384).collect();
                    let source = crate::scripting::console::caller(lua, 1);
                    ctx.record_log_from(level, message.clone(), source);
                    if script_stdio_echo() {
                        if level == ScriptLogLevel::Warning {
                            eprintln!("[warn] {message}");
                        } else {
                            println!("{message}");
                        }
                    }
                    Ok(())
                })?,
            )?;
        }

        lua.load(
            r#"
                function __asterune_wait(seconds)
                    return coroutine.yield("__asterune_wait", seconds)
                end

                function __asterune_wait_for_child(instance, name, timeout)
                    if type(name) ~= "string" then
                        error("WaitForChild expects a child name", 2)
                    end
                    local existing = instance:FindFirstChild(name)
                    if existing then
                        return existing
                    end
                    return coroutine.yield("__asterune_wait_for_child", instance, name, timeout)
                end

                function __asterune_signal_wait(signal)
                    return coroutine.yield("__asterune_signal_wait", signal)
                end
                "#,
        )
        .set_name("=host")
        .exec()?;

        for (results, key) in [
            (surface.ctx.invoke_results.clone(), "asterune_local_invoke"),
            (
                surface.ctx.bindable_answers.clone(),
                "asterune_bindable_answer",
            ),
        ] {
            let complete = lua.create_function(
                move |lua, (call_id, ok, values): (u64, bool, Variadic<Value>)| {
                    let result = if ok {
                        values
                            .into_iter()
                            .map(|value| remote_value(value, 0))
                            .collect::<mlua::Result<Vec<_>>>()
                            .map_err(|error| error.to_string())
                    } else {
                        Err(values
                            .first()
                            .map(|value| match value {
                                Value::String(text) => {
                                    text.to_str().map(|s| s.to_owned()).unwrap_or_default()
                                }
                                other => lua
                                    .globals()
                                    .get::<Function>("tostring")
                                    .and_then(|tostring| tostring.call::<String>(other.clone()))
                                    .unwrap_or_else(|_| format!("{other:?}")),
                            })
                            .unwrap_or_else(|| "InvokeServer handler failed".to_owned()))
                    };
                    results.borrow_mut().push((call_id, result));
                    Ok(())
                },
            )?;
            let wrapper: Function = lua
                .load(
                    r#"
                        local complete = ...
                        return function(callback, callId, ...)
                            local results = table.pack(pcall(callback, ...))
                            complete(callId, table.unpack(results, 1, results.n))
                        end
                        "#,
                )
                .set_name("=host")
                .call(complete)?;
            lua.set_named_registry_value(key, wrapper)?;
        }

        {
            let callbacks = surface.ctx.remote_callbacks.clone();
            let lookup = lua.create_function(move |lua, instance: Value| {
                let Some(id) = tree_instance_reference(instance)? else {
                    return Ok(Value::Nil);
                };
                let Some(callback) = callbacks.borrow().get(&id).cloned() else {
                    return Ok(Value::Nil);
                };
                if !callback.lives_in(lua) {
                    return Err(mlua::Error::runtime(
                        "BindableFunction:Invoke cannot call an OnInvoke set from another \
                             ExecutionGroup's Astra state; use ExecutionGroup:Message or a \
                             SharedTable to cross a group boundary",
                    ));
                }
                Ok(Value::Function(callback.function.clone()))
            })?;
            let wrapper: Function = lua
                .load(
                    r#"
                        local lookup = ...
                        return function(instance, ...)
                            local callback = lookup(instance)
                            if callback == nil then
                                error("BindableFunction has no OnInvoke callback", 2)
                            end
                            return callback(...)
                        end
                        "#,
                )
                .set_name("=host")
                .call(lookup)?;
            lua.set_named_registry_value("asterune_bindable_invoke", wrapper)?;
        }

        lua.set_named_registry_value(
            "asterune_wait_for_child",
            globals.get::<Function>("__asterune_wait_for_child")?,
        )?;
        globals.set("__asterune_wait_for_child", Value::Nil)?;
        lua.set_named_registry_value(
            "asterune_signal_wait",
            globals.get::<Function>("__asterune_signal_wait")?,
        )?;
        globals.set("__asterune_signal_wait", Value::Nil)?;

        install_task_library(lua, &globals, &surface.ctx)?;
        install_parallel_runtime(lua, &globals, &surface.ctx)?;
        install_json_library(lua, &globals)?;
        globals.set("__asterune_wait", Value::Nil)?;
        install_random_and_time_types(lua, &globals, &surface.ctx)?;
        install_mesh_type(lua, &globals)?;

        let bootstrap_script = lua.create_table()?;
        bootstrap_script.set("Name", "Script")?;
        bootstrap_script.set("ClassName", "Script")?;
        bootstrap_script.set("Parent", &world_ud)?;
        globals.set("script", bootstrap_script)?;

        let require_ctx = surface.ctx.clone();
        globals.set(
            "require",
            lua.create_function(move |lua, value: Value| {
                require_value(lua, &require_ctx, None, value)
            })?,
        )?;
    }

    install_remote_invoke(lua, &surface.ctx)?;
    install_http_service(lua, &surface.ctx)?;
    crate::scripting::system::install(lua, &surface.ctx)?;
    #[cfg(feature = "navigation")]
    path::install_path_functions(lua)?;
    terrain_jobs::install_terrain_job_wait(lua)?;
    install_storage_service(lua, &surface.ctx)?;
    install_asset_preload(lua, &surface.ctx)?;

    install_profiler_scopes(lua)?;
    lua.sandbox(true)?;

    {
        let globals = lua.globals();
        globals.set_readonly(false);
        globals.set("_G", lua.create_table()?)?;
    }

    {
        let budget = surface.instruction_budget.clone();
        let time_limit = surface.time_limit.clone();
        lua.set_interrupt(move |_| {
            if instruction_count() > budget.load(std::sync::atomic::Ordering::Relaxed)
                || past_time_limit(time_limit.load(std::sync::atomic::Ordering::Relaxed))
            {
                instructions_restart();
                return Err(mlua::Error::runtime("Game script timeout"));
            }
            Ok(VmState::Continue)
        });
        // SAFETY: the callbacks are the state's own, and this runs before any
        // script: mlua's interrupt is kept and called from `counted_interrupt`
        // exactly as the VM would have called it.
        unsafe {
            lua.exec_raw::<()>((), |state| {
                let callbacks = mlua::ffi::lua_callbacks(state);
                if let Some(inner) = (*callbacks).interrupt {
                    let _ = MLUA_INTERRUPT.set(inner);
                    if MLUA_INTERRUPT.get() == Some(&inner) {
                        (*callbacks).interrupt = Some(counted_interrupt);
                    }
                }
            })?;
        }
    }

    lua.set_memory_limit(surface.ctx.state_memory_limit.get())?;

    install_identity_tags(lua)?;
    crate::scripting::console::install_console(lua, &surface.ctx)?;
    #[cfg(feature = "dev-tools")]
    install_dev_tools(lua, &surface.ctx)?;
    Ok(())
}

impl ScriptHost {
    pub fn open_vm(&self) -> mlua::Result<Lua> {
        let lua = Lua::new();
        install_surface(&lua, &self.surface)?;
        install_group_rng(&lua, &self.ctx)?;
        if let Some(debugger) = debugger::for_lua(&self.lua) {
            debugger::attach(&lua, &debugger)?;
        }
        Ok(lua)
    }

    pub fn attach_debugger(&self, debugger: &std::sync::Arc<Debugger>) -> Result<()> {
        debugger::attach(&self.lua, debugger).map_err(lua_err)?;
        for lane in self.lanes.borrow().values() {
            debugger::attach(lane, debugger).map_err(lua_err)?;
        }
        Ok(())
    }

    pub(crate) fn sync_debugger(&self) {
        debugger::sync(&self.lua);
        if debugger::any() {
            for lane in self.lanes.borrow().values() {
                debugger::sync(lane);
            }
        }
    }
}

impl Drop for ScriptHost {
    fn drop(&mut self) {
        if debugger::any() {
            debugger::detach(&self.lua);
            for lane in self.lanes.borrow().values() {
                debugger::detach(lane);
            }
        }
    }
}

mod pcg32 {
    const INCREMENT: u64 = 105;

    pub(super) fn next(state: &mut u64) -> u32 {
        let old = *state;
        *state = old
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(INCREMENT | 1);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rotation = (old >> 59) as u32;
        xorshifted.rotate_right(rotation)
    }

    pub(super) fn seed(state: &mut u64, seed: u64) {
        *state = 0;
        next(state);
        *state = state.wrapping_add(seed);
        next(state);
    }
}

fn random_bound(value: &Value, position: usize) -> mlua::Result<i32> {
    match value {
        Value::Integer(bound) => Ok(*bound),
        Value::Number(bound) => Ok(*bound as i32),
        other => Err(mlua::Error::runtime(format!(
            "invalid argument #{position} to 'random' (number expected, got {})",
            other.type_name()
        ))),
    }
}

fn install_group_rng(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
    let math: mlua::Table = lua.globals().get("math")?;
    let builtin_random: Function = math.get("random")?;
    let builtin_randomseed: Function = math.get("randomseed")?;

    fn with_group_rng<R>(lua: &Lua, ctx: &Ctx, roll: impl FnOnce(&mut u64) -> R) -> Option<R> {
        let group = current_group(lua)?;
        let mut streams = ctx.parallel.rng.borrow_mut();
        let state = streams.entry(group).or_insert_with(|| {
            let mut state = 0;
            pcg32::seed(&mut state, GOLDEN.wrapping_mul(group.wrapping_add(1)) >> 11);
            state
        });
        Some(roll(state))
    }

    let random_ctx = ctx.clone();
    let random = lua.create_function(move |lua, arguments: MultiValue| {
        let arguments: Vec<Value> = arguments.into_iter().collect();
        let rolled = match arguments.as_slice() {
            [] => with_group_rng(lua, &random_ctx, |state| {
                let low = u64::from(pcg32::next(state));
                let high = u64::from(pcg32::next(state));
                Value::Number((low | (high << 32)) as f64 * 2f64.powi(-64))
            }),
            [upper] => {
                let upper = random_bound(upper, 1)?;
                if upper < 1 {
                    return Err(mlua::Error::runtime(
                        "invalid argument #1 to 'random' (interval is empty)",
                    ));
                }
                with_group_rng(lua, &random_ctx, |state| {
                    let x = upper as u64 * u64::from(pcg32::next(state));
                    Value::Integer((1 + (x >> 32)) as i32)
                })
            }
            [lower, upper] => {
                let lower = random_bound(lower, 1)?;
                let upper = random_bound(upper, 2)?;
                if lower > upper {
                    return Err(mlua::Error::runtime(
                        "invalid argument #2 to 'random' (interval is empty)",
                    ));
                }
                let span = (upper as u32).wrapping_sub(lower as u32);
                if span == u32::MAX {
                    return Err(mlua::Error::runtime(
                        "invalid argument #2 to 'random' (interval is too large)",
                    ));
                }
                with_group_rng(lua, &random_ctx, |state| {
                    let x = u64::from(span + 1) * u64::from(pcg32::next(state));
                    Value::Integer((i64::from(lower) + (x >> 32) as i64) as i32)
                })
            }
            _ => {
                return Err(mlua::Error::runtime("wrong number of arguments"));
            }
        };
        match rolled {
            Some(value) => Ok(value),
            None => builtin_random.call::<Value>(MultiValue::from_iter(arguments)),
        }
    })?;

    let seed_ctx = ctx.clone();
    let randomseed = lua.create_function(move |lua, seed: Value| {
        let seed = match &seed {
            Value::Integer(seed) => i64::from(*seed),
            Value::Number(seed) => i64::from(*seed as i32),
            other => {
                return Err(mlua::Error::runtime(format!(
                    "invalid argument #1 to 'randomseed' (number expected, got {})",
                    other.type_name()
                )));
            }
        };
        match with_group_rng(lua, &seed_ctx, |state| pcg32::seed(state, seed as u64)) {
            Some(()) => Ok(()),
            None => builtin_randomseed.call::<()>(seed),
        }
    })?;

    math.set_readonly(false);
    math.set("random", random)?;
    math.set("randomseed", randomseed)?;
    math.set_readonly(true);
    Ok(())
}

pub(crate) fn lane_count_of_this_machine() -> usize {
    asterune_platform::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
        .clamp(1, 8)
}

fn seed_lane_rng(vm: &Lua, lane: usize) {
    const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
    let seed = GOLDEN.wrapping_mul(lane as u64 + 1) >> 11;
    if let Err(error) = vm
        .load("local seed = ... math.randomseed(seed)")
        .call::<()>(seed as f64)
    {
        tracing::warn!("Cannot seed RNG of lane {lane}: {error}");
    }
}

impl ScriptHost {
    pub fn open_group_vm_count(&self) -> usize {
        self.lanes.borrow().len()
    }

    pub fn lane_count(&self) -> usize {
        self.ctx.parallel.lane_count
    }

    pub fn lane_of_group(&self, group: InstanceId) -> Option<usize> {
        self.ctx.parallel.placement.borrow().get(&group).copied()
    }

    fn vm_for_group(&self, group: InstanceId) -> mlua::Result<Lua> {
        let lane = self.lane_for_group(group);
        if let Some(existing) = self.lanes.borrow().get(&lane) {
            return Ok(existing.clone());
        }
        let vm = self.open_vm()?;
        seed_lane_rng(&vm, lane);
        self.lanes.borrow_mut().insert(lane, vm.clone());
        Ok(vm)
    }

    fn lane_for_group(&self, group: InstanceId) -> usize {
        let mut placement = self.ctx.parallel.placement.borrow_mut();
        if let Some(lane) = placement.get(&group) {
            return *lane;
        }
        let lane_count = self.ctx.parallel.lane_count;
        let mut occupancy = vec![0usize; lane_count];
        for lane in placement.values() {
            if let Some(count) = occupancy.get_mut(*lane) {
                *count += 1;
            }
        }
        let lane = (0..lane_count)
            .min_by_key(|lane| occupancy[*lane])
            .unwrap_or(0);
        placement.insert(group, lane);
        lane
    }

    pub(super) fn vm_for_script(&self, script: Option<InstanceId>) -> Lua {
        let Some(script) = script else {
            return self.lua.clone();
        };
        let Some(group) = self.ctx.owning_group(script) else {
            return self.lua.clone();
        };
        if !self
            .ctx
            .group_mode(group)
            .is_some_and(|mode| mode.is_parallel())
        {
            return self.lua.clone();
        }
        match self.vm_for_group(group) {
            Ok(vm) => vm,
            Err(error) => {
                self.push_error_log(format!(
                    "could not open an Astra state for the ExecutionGroup: {error}. The script \
                     will run in the main state, which is correct but not concurrent."
                ));
                self.lua.clone()
            }
        }
    }
}

const _: () = {
    const fn assert_sync<T: Sync>() {}
    let _ = assert_sync::<ScriptHost>;
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;

    #[test]
    fn dropping_script_host_releases_main_and_lane_vms() {
        let host = ScriptHost::new(WorldRef::new(World::new()), "Test").unwrap();
        let main = host.lua.weak();
        let lane = host.vm_for_group(1).unwrap().weak();

        assert!(main.try_upgrade().is_some());
        assert!(lane.try_upgrade().is_some());
        drop(host);

        assert!(main.try_upgrade().is_none(), "main VM outlived its host");
        assert!(lane.try_upgrade().is_none(), "lane VM outlived its host");
    }
}
