mod hooks;
mod inspect;
#[cfg(test)]
mod tests;

use asterune_platform::time::Duration;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_int;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use mlua::ffi;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::log_pipe;

/// When a script error stops the game.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ExceptionMode {
    Never,
    #[default]
    Uncaught,
    All,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Breakpoint {
    pub line: i32,
    pub condition: Option<String>,
    pub hit_count: Option<u32>,
    pub log: Option<String>,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Command {
    Breakpoints {
        scripts: HashMap<String, Vec<Breakpoint>>,
    },
    Exceptions {
        mode: ExceptionMode,
    },
    Pause,
    Continue,
    StepOver,
    StepInto,
    StepOut,
    Stack {
        seq: u64,
    },
    Scopes {
        seq: u64,
        frame: u32,
    },
    Variables {
        seq: u64,
        reference: u64,
    },
    Evaluate {
        seq: u64,
        #[serde(default)]
        frame: u32,
        expression: String,
    },
    Detach,
}

#[derive(Deserialize)]
struct Envelope {
    debugger: Command,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StepMode {
    Into,
    Over,
    Out,
    Anywhere,
}

#[derive(Clone, Copy, Debug)]
struct Step {
    mode: StepMode,
    thread: usize,
    depth: c_int,
    line: c_int,
}

type Sink = Box<dyn Fn(Value) + Send + Sync>;

#[derive(Default)]
struct Settings {
    breakpoints: HashMap<u64, Vec<Breakpoint>>,
    exceptions: ExceptionMode,
}

struct Chunk {
    uid: u64,
    name: String,
    env: usize,
    function: c_int,
    lines: Vec<(i32, i32)>,
}

#[derive(Default)]
struct VmData {
    chunks: Vec<Chunk>,
    applied: u64,
}

pub struct Debugger {
    settings: Mutex<Settings>,
    generation: AtomicU64,
    pause_requested: AtomicBool,
    step: Mutex<Option<Step>>,
    step_thread: std::sync::atomic::AtomicUsize,
    commands: Mutex<VecDeque<Command>>,
    arrived: Condvar,
    holds: bool,
    said: AtomicBool,
    pausing: Mutex<()>,
    paused: AtomicBool,
    hits: Mutex<HashMap<(u64, i32), u32>>,
    vms: Mutex<HashMap<usize, VmData>>,
    sink: Sink,
}

static ATTACHED: OnceLock<Mutex<HashMap<usize, Arc<Debugger>>>> = OnceLock::new();
static ANY: AtomicBool = AtomicBool::new(false);
static EPOCH: AtomicU64 = AtomicU64::new(0);

const ANYWHERE: usize = usize::MAX;

thread_local! {
    static LAST: std::cell::RefCell<Option<(u64, usize, Arc<Debugger>)>> =
        const { std::cell::RefCell::new(None) };
}

static AROUND_PAUSES: OnceLock<fn(&mut dyn FnMut())> = OnceLock::new();

pub fn around_pauses(around: fn(&mut dyn FnMut())) {
    let _ = AROUND_PAUSES.set(around);
}

fn attached() -> &'static Mutex<HashMap<usize, Arc<Debugger>>> {
    ATTACHED.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn any() -> bool {
    ANY.load(Ordering::Acquire)
}

pub(crate) fn for_state(state: *mut ffi::lua_State) -> Option<Arc<Debugger>> {
    if !ANY.load(Ordering::Acquire) {
        return None;
    }
    // SAFETY: `state` is a live thread of its VM; its main thread outlives it.
    let main = unsafe { ffi::lua_mainthread(state) } as usize;
    let epoch = EPOCH.load(Ordering::Acquire);
    let cached = LAST.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(at, vm, _)| *at == epoch && *vm == main)
            .map(|(_, _, debugger)| Arc::clone(debugger))
    });
    if cached.is_some() {
        return cached;
    }
    let found = attached().lock().ok()?.get(&main).cloned()?;
    LAST.with(|last| *last.borrow_mut() = Some((epoch, main, Arc::clone(&found))));
    Some(found)
}

pub(crate) fn for_lua(lua: &mlua::Lua) -> Option<Arc<Debugger>> {
    if !ANY.load(Ordering::Acquire) {
        return None;
    }
    // SAFETY: reads the state's main thread pointer; the stack is untouched.
    let main = unsafe {
        lua.exec_raw::<mlua::LightUserData>((), |state| {
            ffi::lua_pushlightuserdata(state, ffi::lua_mainthread(state).cast());
        })
    }
    .ok()?
    .0 as usize;
    attached().lock().ok()?.get(&main).cloned()
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Launch {
    breakpoints: HashMap<String, Vec<Breakpoint>>,
    exceptions: ExceptionMode,
}

pub fn process() -> Option<Arc<Debugger>> {
    static PROCESS: OnceLock<Option<Arc<Debugger>>> = OnceLock::new();
    PROCESS
        .get_or_init(|| {
            let value = asterune_env::DEBUG.string()?;
            if value == "0" {
                return None;
            }
            let prefix = log_pipe::log_pipe()?;
            let debugger = Debugger::new(Box::new(move |event: Value| {
                asterune_log::pipe_line(prefix, json!({ "debug": event }));
            }));
            if value.starts_with('{') {
                match serde_json::from_str::<Launch>(&value) {
                    Ok(launch) => {
                        debugger.command(Command::Exceptions {
                            mode: launch.exceptions,
                        });
                        debugger.command(Command::Breakpoints {
                            scripts: launch.breakpoints,
                        });
                    }
                    Err(error) => {
                        tracing::warn!("Unreadable {}: {error}", asterune_env::DEBUG.name())
                    }
                }
            }
            Some(debugger)
        })
        .clone()
}

inventory::submit! {
    crate::profiler::control::DebuggerReceiver(receive)
}

pub fn receive(record: &str) -> bool {
    if !record.starts_with("{\"debugger\"") {
        return false;
    }
    let Some(debugger) = process() else {
        return true;
    };
    match serde_json::from_str::<Envelope>(record) {
        Ok(envelope) => debugger.command(envelope.debugger),
        Err(error) => tracing::warn!("Unreadable debugger command: {error}"),
    }
    true
}

impl Debugger {
    pub fn new(sink: Sink) -> Arc<Self> {
        Self::holding(asterune_platform::HAS_THREADS, sink)
    }

    fn holding(holds: bool, sink: Sink) -> Arc<Self> {
        Arc::new(Self {
            holds,
            said: AtomicBool::new(false),
            settings: Mutex::new(Settings::default()),
            generation: AtomicU64::new(1),
            pause_requested: AtomicBool::new(false),
            step: Mutex::new(None),
            step_thread: std::sync::atomic::AtomicUsize::new(0),
            commands: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            pausing: Mutex::new(()),
            paused: AtomicBool::new(false),
            hits: Mutex::new(HashMap::new()),
            vms: Mutex::new(HashMap::new()),
            sink,
        })
    }

    fn emit(&self, event: Value) {
        (self.sink)(event);
    }

    pub fn command(&self, command: Command) {
        match command {
            Command::Breakpoints { scripts } => {
                let parsed: HashMap<u64, Vec<Breakpoint>> = scripts
                    .into_iter()
                    .filter_map(|(key, list)| Some((key.parse().ok()?, list)))
                    .collect();
                if let Ok(mut settings) = self.settings.lock() {
                    settings.breakpoints = parsed;
                }
                if let Ok(mut hits) = self.hits.lock() {
                    hits.clear();
                }
                self.generation.fetch_add(1, Ordering::AcqRel);
                self.queue(Command::Stack { seq: 0 });
            }
            Command::Exceptions { mode } => {
                if let Ok(mut settings) = self.settings.lock() {
                    settings.exceptions = mode;
                }
            }
            Command::Pause if !self.holds => self.say_it_cannot_pause(),
            Command::Pause => {
                if !self.paused.load(Ordering::Acquire) {
                    self.pause_requested.store(true, Ordering::Release);
                    self.emit(json!({ "event": "pausing" }));
                }
            }
            Command::Detach => {
                if let Ok(mut settings) = self.settings.lock() {
                    settings.breakpoints.clear();
                    settings.exceptions = ExceptionMode::Never;
                }
                self.generation.fetch_add(1, Ordering::AcqRel);
                self.pause_requested.store(false, Ordering::Release);
                self.queue(Command::Continue);
            }
            other => self.queue(other),
        }
    }

    fn say_it_cannot_pause(&self) {
        if !self.said.swap(true, Ordering::AcqRel) {
            self.emit(json!({
                "event": "output",
                "severity": "warning",
                "text": "Scripts can't be paused in a browser, so breakpoints don't stop the game. A log point prints values without stopping.",
            }));
        }
    }

    fn queue(&self, command: Command) {
        if let Ok(mut commands) = self.commands.lock() {
            if !self.paused.load(Ordering::Acquire) {
                commands.clear();
                return;
            }
            commands.push_back(command);
            self.arrived.notify_all();
        }
    }

    fn next_command(&self, wait: Duration) -> Option<Command> {
        let mut commands = self.commands.lock().ok()?;
        if commands.is_empty() {
            commands = self.arrived.wait_timeout(commands, wait).ok()?.0;
        }
        commands.pop_front()
    }

    fn exception_mode(&self) -> ExceptionMode {
        self.settings
            .lock()
            .map(|settings| settings.exceptions)
            .unwrap_or_default()
    }

    fn breakpoint_at(&self, uid: u64, line: i32) -> Option<Breakpoint> {
        let settings = self.settings.lock().ok()?;
        settings
            .breakpoints
            .get(&uid)?
            .iter()
            .find(|breakpoint| breakpoint.line == line && breakpoint.enabled)
            .cloned()
    }

    fn count_hit(&self, uid: u64, line: i32) -> u32 {
        let Ok(mut hits) = self.hits.lock() else {
            return 1;
        };
        let count = hits.entry((uid, line)).or_default();
        *count += 1;
        *count
    }
}

pub(crate) fn attach(lua: &mlua::Lua, debugger: &Arc<Debugger>) -> mlua::Result<()> {
    // SAFETY: the callbacks are the VM's own and the stack is left as found.
    let main = unsafe {
        lua.exec_raw::<mlua::LightUserData>((), |state| {
            let main = ffi::lua_mainthread(state);
            hooks::install(main);
            ffi::lua_singlestep(main, 1);
            ffi::lua_singlestep(state, 1);
            ffi::lua_pushlightuserdata(state, main.cast());
        })?
    }
    .0 as usize;
    if let Ok(mut map) = attached().lock() {
        map.insert(main, Arc::clone(debugger));
    }
    if let Ok(mut vms) = debugger.vms.lock() {
        vms.entry(main).or_default();
    }
    EPOCH.fetch_add(1, Ordering::AcqRel);
    ANY.store(true, Ordering::Release);
    Ok(())
}

pub(crate) fn detach(lua: &mlua::Lua) {
    if !ANY.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: reads the main thread pointer only.
    let main = unsafe {
        lua.exec_raw::<mlua::LightUserData>((), |state| {
            ffi::lua_pushlightuserdata(state, ffi::lua_mainthread(state).cast());
        })
    }
    .map(|pointer| pointer.0 as usize);
    if let (Ok(main), Ok(mut map)) = (main, attached().lock())
        && let Some(debugger) = map.remove(&main)
        && let Ok(mut vms) = debugger.vms.lock()
    {
        vms.remove(&main);
    }
    EPOCH.fetch_add(1, Ordering::AcqRel);
}

/// Called by `load_script` with the loaded root function at `function` on
/// `state`'s stack and the script's environment at `env`.
///
/// # Safety
/// `state` must be a live thread of an attached VM, with an Astra function at
/// `function` and a table at `env`.
pub(crate) unsafe fn register_chunk(
    debugger: &Debugger,
    state: *mut ffi::lua_State,
    function: c_int,
    env: c_int,
    uid: u64,
    name: &str,
) {
    // SAFETY: as the caller promises.
    unsafe {
        let main = ffi::lua_mainthread(state) as usize;
        let env = ffi::lua_topointer(state, env) as usize;
        ffi::lua_pushvalue(state, function);
        let reference = ffi::lua_ref(state, -1);
        ffi::lua_pop(state, 1);
        let wanted = debugger.lines_for(uid);
        let Ok(mut vms) = debugger.vms.lock() else {
            return;
        };
        let vm = vms.entry(main).or_default();
        vm.chunks.retain(|chunk| {
            let stale = chunk.env == env;
            if stale {
                ffi::lua_unref(state, chunk.function);
            }
            !stale
        });
        let mut chunk = Chunk {
            uid,
            name: name.to_owned(),
            env,
            function: reference,
            lines: Vec::new(),
        };
        patch(state, &mut chunk, &wanted);
        if !chunk.lines.is_empty() {
            debugger.emit(verified(&chunk));
        }
        vm.chunks.push(chunk);
    }
}

fn verified(chunk: &Chunk) -> Value {
    json!({
        "event": "verified",
        "script": chunk.uid.to_string(),
        "lines": chunk.lines.iter().map(|(asked, landed)| json!([asked, landed])).collect::<Vec<_>>(),
    })
}

impl Debugger {
    fn lines_for(&self, uid: u64) -> Vec<i32> {
        self.settings
            .lock()
            .ok()
            .and_then(|settings| {
                settings
                    .breakpoints
                    .get(&uid)
                    .map(|list| list.iter().filter(|b| b.enabled).map(|b| b.line).collect())
            })
            .unwrap_or_default()
    }

    /// Brings one VM's patches in line with the settings; on the VM's thread.
    ///
    /// # Safety
    /// `state` must be a live thread of the VM, which nothing else runs now.
    unsafe fn sync_vm(&self, state: *mut ffi::lua_State) {
        let generation = self.generation.load(Ordering::Acquire);
        // SAFETY: as the caller promises.
        let main = unsafe { ffi::lua_mainthread(state) } as usize;
        let wanted: HashMap<u64, Vec<i32>> = match self.settings.lock() {
            Ok(settings) => settings
                .breakpoints
                .iter()
                .map(|(uid, list)| {
                    (
                        *uid,
                        list.iter().filter(|b| b.enabled).map(|b| b.line).collect(),
                    )
                })
                .collect(),
            Err(_) => return,
        };
        let mut events = Vec::new();
        {
            let Ok(mut vms) = self.vms.lock() else { return };
            let Some(vm) = vms.get_mut(&main) else { return };
            if vm.applied == generation {
                return;
            }
            vm.applied = generation;
            for chunk in &mut vm.chunks {
                let lines = wanted.get(&chunk.uid).cloned().unwrap_or_default();
                let before = chunk.lines.clone();
                // SAFETY: the chunk's function lives in this VM's registry.
                unsafe { patch(state, chunk, &lines) };
                if chunk.lines != before {
                    events.push(verified(chunk));
                }
            }
        }
        for event in events {
            self.emit(event);
        }
    }

    fn script_of_env(&self, main: usize, env: usize) -> Option<(u64, String)> {
        let vms = self.vms.lock().ok()?;
        let chunk = vms
            .get(&main)?
            .chunks
            .iter()
            .rev()
            .find(|chunk| chunk.env == env)?;
        Some((chunk.uid, chunk.name.clone()))
    }
}

/// Patches `chunk` so exactly `lines` break.
///
/// # Safety
/// `state` must be a thread of the VM the chunk's function lives in.
unsafe fn patch(state: *mut ffi::lua_State, chunk: &mut Chunk, lines: &[i32]) {
    // SAFETY: the reference is to an Astra function in this VM's registry.
    unsafe {
        if ffi::lua_checkstack(state, 2) == 0 {
            return;
        }
        ffi::lua_rawgeti(
            state,
            ffi::LUA_REGISTRYINDEX,
            chunk.function as ffi::lua_Integer,
        );
        if ffi::lua_isfunction(state, -1) == 0 {
            ffi::lua_pop(state, 1);
            return;
        }
        for (asked, landed) in std::mem::take(&mut chunk.lines) {
            if !lines.contains(&asked) {
                ffi::lua_breakpoint(state, -1, landed, 0);
            } else {
                chunk.lines.push((asked, landed));
            }
        }
        for line in lines {
            if chunk.lines.iter().any(|(asked, _)| asked == line) {
                continue;
            }
            let landed = ffi::lua_breakpoint(state, -1, *line, 1);
            if landed > 0 {
                chunk.lines.push((*line, landed));
            }
        }
        ffi::lua_pop(state, 1);
    }
}

pub(crate) fn sync(lua: &mlua::Lua) {
    if !ANY.load(Ordering::Acquire) {
        return;
    }
    let Some(debugger) = for_lua(lua) else { return };
    // SAFETY: on the VM's own thread, between script runs.
    let _ = unsafe {
        lua.exec_raw::<()>((), |state| {
            debugger.sync_vm(state);
            if debugger.pause_requested.swap(false, Ordering::AcqRel) {
                if let Ok(mut step) = debugger.step.lock() {
                    *step = Some(Step {
                        mode: StepMode::Anywhere,
                        thread: ANYWHERE,
                        depth: 0,
                        line: 0,
                    });
                }
                debugger.step_thread.store(ANYWHERE, Ordering::Release);
                hooks::want_steps(state, true);
            }
        })
    };
}

pub(crate) fn uncaught_error(thread: &mlua::Thread, message: &str) {
    if !ANY.load(Ordering::Acquire) {
        return;
    }
    let state = thread.to_pointer() as *mut ffi::lua_State;
    if state.is_null() {
        return;
    }
    let Some(debugger) = for_state(state) else {
        return;
    };
    if debugger.exception_mode() == ExceptionMode::Never {
        return;
    }
    // SAFETY: the thread is dead with its frames intact, on its VM's thread.
    unsafe { hooks::pause(&debugger, state, "exception", Some(message.to_owned()), 0) };
}
