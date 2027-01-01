use asterune_platform::time::Duration;
use std::cell::Cell;
use std::ffi::{CStr, c_int};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use mlua::ffi;
use serde_json::{Value, json};

use super::inspect::Session;
use super::{Command, Debugger, ExceptionMode, Step, StepMode, for_state};

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn inside() -> bool {
    INSIDE.with(Cell::get)
}

pub(super) struct Inside;

impl Inside {
    pub(super) fn enter() -> Self {
        INSIDE.with(|inside| inside.set(true));
        Inside
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        INSIDE.with(|inside| inside.set(false));
    }
}

/// # Safety
/// `main` must be the VM's main thread.
pub(super) unsafe fn install(main: *mut ffi::lua_State) {
    // SAFETY: the VM's own callback table.
    unsafe {
        let callbacks = ffi::lua_callbacks(main);
        (*callbacks).debugbreak = Some(on_break);
        (*callbacks).debugprotectederror = Some(on_protected_error);
        let previous = (*callbacks).userthread;
        if previous.is_none() {
            (*callbacks).userthread = Some(on_thread);
        }
    }
}

/// # Safety
/// `state` must be a live thread of an attached VM, on its own thread.
pub(super) unsafe fn want_steps(state: *mut ffi::lua_State, on: bool) {
    // SAFETY: the VM's own callback table.
    unsafe {
        let callbacks = ffi::lua_callbacks(state);
        (*callbacks).debugstep = if on { Some(on_step) } else { None };
    }
}

/// Every new thread steps: Astra reads the flag when it enters a thread.
unsafe extern "C-unwind" fn on_thread(parent: *mut ffi::lua_State, thread: *mut ffi::lua_State) {
    if !parent.is_null() {
        // SAFETY: a thread the VM just made.
        unsafe { ffi::lua_singlestep(thread, 1) };
    }
}

fn line_of(ar: *mut ffi::lua_Debug) -> c_int {
    if ar.is_null() {
        return -1;
    }
    // SAFETY: the VM passes a filled-in record to its callbacks.
    unsafe { (*ar).currentline }
}

unsafe extern "C-unwind" fn on_break(state: *mut ffi::lua_State, ar: *mut ffi::lua_Debug) {
    if inside() {
        return;
    }
    let Some(debugger) = for_state(state) else {
        return;
    };
    let line = line_of(ar);
    // SAFETY: the VM is in its callback, on its thread.
    let Some((uid, _)) = (unsafe { Session::script_at(&debugger, state, 0) }) else {
        return;
    };
    let Some(breakpoint) = debugger.breakpoint_at_landed(state, uid, line) else {
        return;
    };
    if let Some(condition) = breakpoint
        .condition
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        // SAFETY: as above.
        let truthy = unsafe { Session::condition(state, 0, condition) };
        match truthy {
            Ok(false) => return,
            Ok(true) => {}
            Err(error) => {
                debugger.emit(json!({
                    "event": "output",
                    "severity": "warning",
                    "text": format!("Breakpoint condition `{condition}` failed: {error}"),
                    "script": uid.to_string(),
                    "line": line,
                }));
            }
        }
    }
    let hits = debugger.count_hit(uid, breakpoint.line);
    if breakpoint.hit_count.is_some_and(|wanted| hits < wanted) {
        return;
    }
    if let Some(message) = breakpoint.log.as_deref().filter(|text| !text.is_empty()) {
        // SAFETY: as above.
        let text = unsafe { Session::interpolate(state, 0, message) };
        debugger.emit(json!({
            "event": "output",
            "severity": "info",
            "text": text,
            "script": uid.to_string(),
            "line": line,
        }));
        return;
    }
    // SAFETY: as above.
    unsafe { pause(&debugger, state, "breakpoint", None, 0) };
}

unsafe extern "C-unwind" fn on_step(state: *mut ffi::lua_State, ar: *mut ffi::lua_Debug) {
    if inside() {
        return;
    }
    let Some(debugger) = for_state(state) else {
        return;
    };
    let line = line_of(ar);
    if line <= 0 {
        return;
    }
    let here = state as usize;
    let stepping = debugger.step_thread.load(Ordering::Acquire);
    if stepping != here && stepping != super::ANYWHERE {
        return;
    }
    let Some(step) = debugger.step.lock().ok().and_then(|step| *step) else {
        // SAFETY: on the VM's thread.
        unsafe { want_steps(state, false) };
        return;
    };
    // SAFETY: on the VM's thread.
    let depth = unsafe { ffi::lua_stackdepth(state) };
    let stop = match step.mode {
        StepMode::Anywhere => true,
        _ if step.thread != here => false,
        StepMode::Into => depth != step.depth || line != step.line,
        StepMode::Over => depth < step.depth || (depth == step.depth && line != step.line),
        StepMode::Out => depth < step.depth,
    };
    // Only a script's own code stops: an engine package steps through.
    // SAFETY: on the VM's thread.
    if !stop || unsafe { Session::script_at(&debugger, state, 0) }.is_none() {
        return;
    }
    let reason = if step.mode == StepMode::Anywhere {
        "pause"
    } else {
        "step"
    };
    // SAFETY: as above.
    unsafe { pause(&debugger, state, reason, None, 0) };
}

unsafe extern "C-unwind" fn on_protected_error(state: *mut ffi::lua_State) {
    if inside() {
        return;
    }
    let Some(debugger) = for_state(state) else {
        return;
    };
    if debugger.exception_mode() != ExceptionMode::All {
        return;
    }
    // SAFETY: the VM's callback; the error value is on top of the stack.
    let message = unsafe { super::inspect::top_string(state) };
    // SAFETY: as above.
    unsafe { pause(&debugger, state, "exception", message, 0) };
}

impl Debugger {
    fn breakpoint_at_landed(
        &self,
        state: *mut ffi::lua_State,
        uid: u64,
        landed: c_int,
    ) -> Option<super::Breakpoint> {
        // SAFETY: reads the main thread pointer.
        let main = unsafe { ffi::lua_mainthread(state) } as usize;
        let asked: Vec<i32> = {
            let vms = self.vms.lock().ok()?;
            let chunks = &vms.get(&main)?.chunks;
            chunks
                .iter()
                .filter(|chunk| chunk.uid == uid)
                .flat_map(|chunk| chunk.lines.iter())
                .filter(|(_, at)| *at == landed)
                .map(|(asked, _)| *asked)
                .collect()
        };
        asked
            .iter()
            .find_map(|line| self.breakpoint_at(uid, *line))
            .or_else(|| self.breakpoint_at(uid, landed))
    }
}

///
/// # Safety
/// `state` must be a live (or errored) thread of an attached VM, on the VM's
/// own OS thread, inside one of its callbacks or with nothing else running.
pub(super) unsafe fn pause(
    debugger: &Arc<Debugger>,
    state: *mut ffi::lua_State,
    reason: &str,
    message: Option<String>,
    level: c_int,
) {
    if !debugger.holds {
        if reason != "exception" {
            debugger.say_it_cannot_pause();
        }
        return;
    }
    let Ok(_guard) = debugger.pausing.lock() else {
        return;
    };
    let _inside = Inside::enter();
    // SAFETY: as the caller promises.
    unsafe {
        let top = ffi::lua_gettop(state);
        if ffi::lua_checkstack(state, 64) == 0 {
            return;
        }
        want_steps(state, false);
        if let Ok(mut step) = debugger.step.lock() {
            *step = None;
        }
        debugger.step_thread.store(0, Ordering::Release);
        debugger.paused.store(true, Ordering::Release);
        if let Ok(mut commands) = debugger.commands.lock() {
            commands.clear();
        }
        let mut session = Session::open(debugger, state, level);
        let frames = session.stack();
        let top_frame = frames.first().cloned().unwrap_or(Value::Null);
        debugger.emit(json!({
            "event": "paused",
            "reason": reason,
            "message": message,
            "script": top_frame.get("script").cloned().unwrap_or(Value::Null),
            "line": top_frame.get("line").cloned().unwrap_or(Value::Null),
            "frames": frames,
        }));
        let mut resume = None;
        let mut wait = || {
            resume = loop {
                let Some(command) = debugger.next_command(Duration::from_millis(250)) else {
                    continue;
                };
                debugger.sync_vm(state);
                match command {
                    Command::Continue | Command::Detach => break None,
                    Command::StepInto => break Some(StepMode::Into),
                    Command::StepOver => break Some(StepMode::Over),
                    Command::StepOut => break Some(StepMode::Out),
                    Command::Stack { seq } => {
                        if seq != 0 {
                            let body = json!(session.stack());
                            debugger.emit(reply(seq, Ok(body)));
                        }
                    }
                    Command::Scopes { seq, frame } => {
                        let body = session.scopes(frame as c_int);
                        debugger.emit(reply(seq, body));
                    }
                    Command::Variables { seq, reference } => {
                        let body = session.variables(reference);
                        debugger.emit(reply(seq, body));
                    }
                    Command::Evaluate {
                        seq,
                        frame,
                        expression,
                    } => {
                        let body = session.evaluate(frame as c_int, &expression);
                        debugger.emit(reply(seq, body));
                    }
                    Command::Pause | Command::Breakpoints { .. } | Command::Exceptions { .. } => {}
                }
            };
        };
        match super::AROUND_PAUSES.get() {
            Some(around) => around(&mut wait),
            None => wait(),
        }
        session.close();
        if let Some(mode) = resume {
            let depth = ffi::lua_stackdepth(state);
            let line = session.line_at(level);
            let dead = ffi::lua_status(state) != 0 && ffi::lua_status(state) != ffi::LUA_YIELD;
            if !dead {
                if let Ok(mut step) = debugger.step.lock() {
                    *step = Some(Step {
                        mode,
                        thread: state as usize,
                        depth: depth - level,
                        line,
                    });
                }
                debugger
                    .step_thread
                    .store(state as usize, Ordering::Release);
                want_steps(state, true);
            }
        }
        ffi::lua_settop(state, top);
        debugger.paused.store(false, Ordering::Release);
        debugger.emit(json!({ "event": "continued" }));
    }
}

fn reply(seq: u64, body: Result<Value, String>) -> Value {
    match body {
        Ok(body) => json!({ "event": "reply", "seq": seq, "body": body }),
        Err(error) => json!({ "event": "reply", "seq": seq, "error": error }),
    }
}

pub(super) fn text(pointer: *const std::ffi::c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the VM hands out NUL-terminated strings.
    Some(
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned(),
    )
}
