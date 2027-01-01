mod eval;
mod symbols;
mod values;

use asterune_platform::time::{Duration, Instant};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Result, anyhow, bail};
use windows_sys::Win32::Foundation::{
    CloseHandle, DBG_CONTINUE, DBG_EXCEPTION_NOT_HANDLED, EXCEPTION_BREAKPOINT,
    EXCEPTION_SINGLE_STEP, HANDLE,
};
use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
use windows_sys::Win32::System::Diagnostics::Debug::*;
use windows_sys::Win32::System::Threading::{CreateEventW, ResumeThread, SetEvent, SuspendThread};
use windows_sys::core::NTSTATUS;

use super::debugger::{Breakpoint, Event, Frame, Local, NativeDebugger, StopReason};
use symbols::{Context, Location, Symbols, WalkedFrame};
use values::{Kind, Memory, Prim, Ty, Value};

const PATIENCE: Duration = Duration::from_secs(20);
const TRAP_FLAG: u32 = 0x100;
const INT3: u8 = 0xcc;
const MOST_TICKS: u32 = 200_000;
const NOT_HERE: &str = "not available here";

type Command = Box<dyn FnOnce(&mut Session) + Send>;

pub struct WindowsDebugger {
    pid: u32,
    commands: Sender<Command>,
    events: Receiver<Event>,
    stopped: Arc<AtomicBool>,
    done: Receiver<()>,
    finished: bool,
}

impl WindowsDebugger {
    pub fn attach(pid: u32) -> Result<Self> {
        let (commands, inbox) = channel::<Command>();
        let (events_out, events) = channel();
        let (ready_out, ready) = channel();
        let (done_out, done) = channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        asterune_platform::thread::Builder::new()
            .name("studio-debugger".into())
            .spawn(move || {
                match Session::attach(pid, events_out, flag) {
                    Ok(mut session) => {
                        let _ = ready_out.send(Ok(()));
                        session.run(&inbox);
                        session.detach();
                    }
                    Err(error) => {
                        let _ = ready_out.send(Err(error));
                    }
                }
                let _ = done_out.send(());
            })?;
        match ready.recv_timeout(PATIENCE) {
            Ok(Ok(())) => Ok(Self {
                pid,
                commands,
                events,
                stopped,
                done,
                finished: false,
            }),
            Ok(Err(error)) => Err(error),
            Err(_) => bail!("process {pid} did not stop for the debugger"),
        }
    }

    fn ask<R: Send + 'static>(
        &self,
        request: impl FnOnce(&mut Session) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let (answer, answered) = channel();
        self.commands
            .send(Box::new(move |session| {
                let _ = answer.send(request(session));
            }))
            .map_err(|_| anyhow!("Debugger detached from the game"))?;
        answered
            .recv_timeout(PATIENCE)
            .map_err(|_| anyhow!("Debugger did not respond"))?
    }
}

impl Drop for WindowsDebugger {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.commands.send(Box::new(|session| session.quit = true));
            let _ = self.done.recv_timeout(Duration::from_secs(15));
        }
    }
}

impl NativeDebugger for WindowsDebugger {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn poll(&mut self) -> Vec<Event> {
        let mut events: Vec<Event> = self.events.try_iter().collect();
        if !self.finished && matches!(self.done.try_recv(), Ok(())) {
            self.finished = true;
            if !events.contains(&Event::Exited) {
                events.push(Event::Exited);
            }
        }
        events
    }

    fn set_breakpoints(&mut self, breakpoints: &[Breakpoint], on_panic: bool) -> Vec<Option<i64>> {
        let wanted = breakpoints.to_vec();
        let count = wanted.len();
        self.ask(move |session| Ok(session.set_breakpoints(wanted, on_panic)))
            .unwrap_or_else(|_| vec![None; count])
    }

    fn resume(&mut self) -> Result<()> {
        self.ask(Session::resume)
    }

    fn step_over(&mut self) -> Result<()> {
        self.ask(|session| session.start_step(StepKind::Over))
    }

    fn step_into(&mut self) -> Result<()> {
        self.ask(|session| session.start_step(StepKind::Into))
    }

    fn step_out(&mut self) -> Result<()> {
        self.ask(|session| session.start_step(StepKind::Out))
    }

    fn pause(&mut self) -> Result<()> {
        self.ask(Session::pause)
    }

    fn stack(&mut self) -> Result<Vec<Frame>> {
        self.ask(Session::stack)
    }

    fn locals(&mut self, level: u64) -> Result<Vec<Local>> {
        self.ask(move |session| session.locals(level as usize))
    }

    fn evaluate(&mut self, level: u64, expression: &str) -> Result<String> {
        let expression = expression.to_owned();
        self.ask(move |session| session.evaluate(level as usize, &expression))
    }

    fn instance(&mut self, level: u64, handle: &str) -> Option<String> {
        let handle = handle.to_owned();
        self.ask(move |session| session.instance(level as usize, &handle))
            .ok()
            .flatten()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepKind {
    Over,
    Into,
    Out,
}

struct Step {
    thread: u32,
    kind: StepKind,
    from: Option<symbols::LineAt>,
    cfa: Option<u64>,
    previous_rip: u64,
    previous_rsp: u64,
    returning: Option<u64>,
    ticks: u32,
}

struct Past {
    thread: u32,
    address: u64,
    held: Vec<HANDLE>,
}

enum Next {
    Go(NTSTATUS),
    Stop(Option<StopReason>, NTSTATUS),
}

struct Session {
    pid: u32,
    process: HANDLE,
    main_thread: u32,
    threads: BTreeMap<u32, HANDLE>,
    modules: BTreeMap<u64, PathBuf>,
    executable: Option<u64>,
    symbols: Option<Symbols>,
    placed: HashMap<u64, u8>,
    ever_placed: HashSet<u64>,
    user: HashMap<u64, Vec<Option<String>>>,
    panics: HashSet<u64>,
    temporary: Option<u64>,
    wanted: Vec<Breakpoint>,
    on_panic: bool,
    pending: Option<(u32, NTSTATUS)>,
    focus: Option<u32>,
    step: Option<Step>,
    past: Option<Past>,
    pausing: bool,
    attached: bool,
    exited: bool,
    quit: bool,
    events: Sender<Event>,
    stopped: Arc<AtomicBool>,
    frames: Option<Vec<WalkedFrame>>,
    kinds: RefCell<HashMap<Ty, Rc<Kind>>>,
    ready: HANDLE,
}

fn final_path(file: HANDLE) -> Option<PathBuf> {
    if file.is_null() {
        return None;
    }
    let mut buffer = vec![0u16; 1024];
    // SAFETY: the buffer's length is passed.
    let length =
        unsafe { GetFinalPathNameByHandleW(file, buffer.as_mut_ptr(), buffer.len() as u32, 0) }
            as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer[..length]);
    Some(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)))
}

pub fn ready_event(pid: u32) -> String {
    format!(r"Local\AsteruneDebuggerReady-{pid}")
}

fn system_module(path: &Path) -> bool {
    let windows =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    symbols::path_key(path).starts_with(&symbols::path_key(&windows))
}

impl Session {
    fn attach(pid: u32, events: Sender<Event>, stopped: Arc<AtomicBool>) -> Result<Self> {
        // SAFETY: plain calls; this thread owns the debugging session.
        unsafe {
            if DebugActiveProcess(pid) == 0 {
                bail!(
                    "cannot debug process {pid}: {}",
                    std::io::Error::last_os_error()
                );
            }
            // Studio ending must not end the game.
            DebugSetProcessKillOnExit(0);
        }
        let mut session = Self {
            pid,
            process: std::ptr::null_mut(),
            main_thread: 0,
            threads: BTreeMap::new(),
            modules: BTreeMap::new(),
            executable: None,
            symbols: None,
            placed: HashMap::new(),
            ever_placed: HashSet::new(),
            user: HashMap::new(),
            panics: HashSet::new(),
            temporary: None,
            wanted: Vec::new(),
            on_panic: false,
            pending: None,
            focus: None,
            step: None,
            past: None,
            pausing: false,
            attached: false,
            exited: false,
            quit: false,
            events,
            stopped,
            frames: None,
            kinds: RefCell::default(),
            ready: std::ptr::null_mut(),
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.attached && !session.exited {
            if Instant::now() > deadline {
                session.detach();
                bail!("process {pid} did not stop for the debugger");
            }
            session.wait(50);
        }
        if session.exited {
            bail!("process {pid} ended");
        }
        if session.symbols.is_none() {
            session.detach();
            bail!("cannot read the symbols of process {pid}");
        }
        Ok(session)
    }

    fn run(&mut self, inbox: &Receiver<Command>) {
        while !self.exited && !self.quit {
            if self.pending.is_some() {
                match inbox.recv() {
                    Ok(command) => command(self),
                    Err(_) => return,
                }
                continue;
            }
            loop {
                match inbox.try_recv() {
                    Ok(command) => command(self),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                }
                if self.quit || self.pending.is_some() {
                    break;
                }
            }
            if !self.quit && self.pending.is_none() {
                self.wait(10);
            }
        }
    }

    fn wait(&mut self, milliseconds: u32) -> bool {
        // SAFETY: plain data, filled in by the call.
        let mut event: DEBUG_EVENT = unsafe { std::mem::zeroed() };
        if unsafe { WaitForDebugEvent(&mut event, milliseconds) } == 0 {
            return false;
        }
        let thread = event.dwThreadId;
        let next = self.take(&event);
        match next {
            Next::Go(status) => self.go(thread, status),
            Next::Stop(reason, status) => self.stop(thread, reason, status),
        }
        true
    }

    fn take(&mut self, event: &DEBUG_EVENT) -> Next {
        let thread = event.dwThreadId;
        // SAFETY: each arm reads the union member its event code names.
        unsafe {
            match event.dwDebugEventCode {
                CREATE_PROCESS_DEBUG_EVENT => {
                    let info = event.u.CreateProcessInfo;
                    self.process = info.hProcess;
                    self.main_thread = thread;
                    self.threads.insert(thread, info.hThread);
                    let base = info.lpBaseOfImage as u64;
                    if let Some(path) = final_path(info.hFile) {
                        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
                        self.symbols = Symbols::new(self.process, &folder);
                        self.load_symbols(&path, base);
                        self.modules.insert(base, path);
                    }
                    self.executable = Some(base);
                    if !info.hFile.is_null() {
                        CloseHandle(info.hFile);
                    }
                }
                CREATE_THREAD_DEBUG_EVENT => {
                    self.threads.insert(thread, event.u.CreateThread.hThread);
                }
                EXIT_THREAD_DEBUG_EVENT => {
                    self.threads.remove(&thread);
                }
                LOAD_DLL_DEBUG_EVENT => {
                    let info = event.u.LoadDll;
                    let base = info.lpBaseOfDll as u64;
                    if let Some(path) = final_path(info.hFile) {
                        self.load_symbols(&path, base);
                        let fresh = !system_module(&path);
                        self.modules.insert(base, path);
                        if fresh && self.attached && !self.wanted.is_empty() {
                            let wanted = self.wanted.clone();
                            let on_panic = self.on_panic;
                            self.set_breakpoints(wanted, on_panic);
                        }
                    }
                    if !info.hFile.is_null() {
                        CloseHandle(info.hFile);
                    }
                }
                UNLOAD_DLL_DEBUG_EVENT => {
                    let base = event.u.UnloadDll.lpBaseOfDll as u64;
                    if self.modules.remove(&base).is_some()
                        && let Some(symbols) = &self.symbols
                    {
                        symbols.unload_module(base);
                    }
                }
                EXIT_PROCESS_DEBUG_EVENT => {
                    self.exited = true;
                    let _ = self.events.send(Event::Exited);
                }
                EXCEPTION_DEBUG_EVENT => return self.exception(thread, &event.u.Exception),
                _ => {}
            }
        }
        Next::Go(DBG_CONTINUE)
    }

    fn in_ntdll(&self, address: u64) -> bool {
        self.modules
            .range(..=address)
            .next_back()
            .is_some_and(|(_, path)| {
                path.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("ntdll.dll"))
            })
    }

    fn exception(&mut self, thread: u32, info: &EXCEPTION_DEBUG_INFO) -> Next {
        let record = &info.ExceptionRecord;
        let address = record.ExceptionAddress as u64;
        match record.ExceptionCode {
            EXCEPTION_BREAKPOINT => {
                if self.placed.contains_key(&address) {
                    self.set_rip(thread, address);
                    return self.at_breakpoint(thread, address);
                }
                if self.ever_placed.contains(&address) && self.read(address, 1) != Some(vec![INT3])
                {
                    self.set_rip(thread, address);
                    return Next::Go(DBG_CONTINUE);
                }
                if !self.attached {
                    self.attached = true;
                    return Next::Stop(None, DBG_CONTINUE);
                }
                if self.pausing {
                    self.pausing = false;
                    self.step = None;
                    self.focus = Some(if self.threads.contains_key(&self.main_thread) {
                        self.main_thread
                    } else {
                        thread
                    });
                    return Next::Stop(Some(StopReason::Pause), DBG_CONTINUE);
                }
                if self.in_ntdll(address) {
                    return Next::Go(DBG_CONTINUE);
                }
                self.focus = Some(thread);
                Next::Stop(Some(StopReason::Pause), DBG_CONTINUE)
            }
            EXCEPTION_SINGLE_STEP => {
                if self.past.as_ref().is_some_and(|past| past.thread == thread) {
                    let past = self.past.take().expect("checked");
                    if self.placed.contains_key(&past.address) {
                        self.write(past.address, &[INT3]);
                    }
                    for held in past.held {
                        // SAFETY: suspended for the step past.
                        unsafe { ResumeThread(held) };
                    }
                    if self
                        .step
                        .as_ref()
                        .is_some_and(|step| step.thread == thread && step.returning.is_none())
                    {
                        return self.step_tick(thread);
                    }
                    self.set_trap(thread, false);
                    return Next::Go(DBG_CONTINUE);
                }
                if self.step.as_ref().is_some_and(|step| step.thread == thread) {
                    return self.step_tick(thread);
                }
                Next::Go(DBG_EXCEPTION_NOT_HANDLED)
            }
            _ if info.dwFirstChance != 0 => Next::Go(DBG_EXCEPTION_NOT_HANDLED),
            _ => {
                self.step = None;
                self.focus = Some(thread);
                Next::Stop(Some(StopReason::Exception), DBG_EXCEPTION_NOT_HANDLED)
            }
        }
    }

    fn at_breakpoint(&mut self, thread: u32, address: u64) -> Next {
        if self.temporary == Some(address)
            && let Some(step) = self.step.as_mut().filter(|step| step.thread == thread)
            && let Some(back_at) = step.returning
        {
            let rsp = self.context(thread).map_or(0, |context| context.0.Rsp);
            if rsp >= back_at {
                self.temporary = None;
                self.release(address);
                let step = self.step.as_mut().expect("checked");
                step.returning = None;
                if step.kind == StepKind::Out {
                    self.step = None;
                    self.focus = Some(thread);
                    return Next::Stop(Some(StopReason::Step), DBG_CONTINUE);
                }
                step.previous_rip = address;
                step.previous_rsp = rsp;
                self.set_trap(thread, true);
                return Next::Go(DBG_CONTINUE);
            }
        }
        let panic = self.panics.contains(&address);
        let conditions = self.user.get(&address).cloned();
        if panic || conditions.is_some() {
            let stops = panic
                || conditions
                    .unwrap_or_default()
                    .iter()
                    .any(|condition| match condition {
                        None => true,
                        Some(condition) => self.condition_holds(thread, condition).unwrap_or(true),
                    });
            if stops {
                if let Some(temporary) = self.temporary.take() {
                    self.release(temporary);
                }
                self.step = None;
                self.focus = Some(thread);
                let reason = if panic {
                    StopReason::Panic
                } else {
                    StopReason::Breakpoint
                };
                return Next::Stop(Some(reason), DBG_CONTINUE);
            }
        }
        Next::Go(DBG_CONTINUE)
    }

    fn condition_holds(&mut self, thread: u32, condition: &str) -> Result<bool, String> {
        let context = self.context(thread).ok_or("no registers")?;
        let frame = self
            .walk(thread, &context, 1)
            .into_iter()
            .next()
            .ok_or("no frame")?;
        let scope = self.scope(&frame, false);
        eval::holds(&scope, condition)
    }

    fn step_tick(&mut self, thread: u32) -> Next {
        let Some(context) = self.context(thread) else {
            self.step = None;
            return Next::Go(DBG_CONTINUE);
        };
        let (rip, rsp) = (context.0.Rip, context.0.Rsp);
        let step = self.step.as_mut().expect("stepping");
        step.ticks += 1;
        if step.ticks > MOST_TICKS {
            self.step = None;
            self.set_trap(thread, false);
            return Next::Go(DBG_CONTINUE);
        }
        let (previous_rip, previous_rsp, kind) = (step.previous_rip, step.previous_rsp, step.kind);
        if rsp == previous_rsp.wrapping_sub(8)
            && let Some(back) = self
                .read(rsp, 8)
                .map(|bytes| u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
            && back > previous_rip
            && back <= previous_rip + 16
            && !(previous_rip..back).contains(&rip)
        {
            let has_source = self
                .symbols
                .as_ref()
                .and_then(|symbols| symbols.line_at(rip))
                .is_some();
            if kind == StepKind::Into && has_source {
                return self.end_step(thread);
            }
            self.run_back_to(thread, back, rsp + 8);
            return Next::Go(DBG_CONTINUE);
        }
        let step = self.step.as_mut().expect("stepping");
        step.previous_rip = rip;
        step.previous_rsp = rsp;
        let start_cfa = step.cfa;
        let from = step.from.clone();
        let line = self
            .symbols
            .as_ref()
            .and_then(|symbols| symbols.line_at(rip));
        let cfa = self.cfa(thread, &context);
        match (cfa, start_cfa) {
            (Some(cfa), Some(start)) if cfa > start => {
                if line.is_some() {
                    return self.end_step(thread);
                }
                self.step = None;
                self.set_trap(thread, false);
                Next::Go(DBG_CONTINUE)
            }
            (Some(cfa), Some(start)) if cfa < start => {
                self.set_trap(thread, true);
                Next::Go(DBG_CONTINUE)
            }
            _ => {
                if let Some(line) = line
                    && line.start == rip
                {
                    let new_line = match &from {
                        Some(from) => {
                            line.line != from.line
                                || line.file != from.file
                                || (line.start != from.start && rip < previous_rip)
                        }
                        None => true,
                    };
                    if new_line {
                        return self.end_step(thread);
                    }
                }
                self.set_trap(thread, true);
                Next::Go(DBG_CONTINUE)
            }
        }
    }

    fn end_step(&mut self, thread: u32) -> Next {
        self.step = None;
        self.set_trap(thread, false);
        self.focus = Some(thread);
        Next::Stop(Some(StopReason::Step), DBG_CONTINUE)
    }

    fn run_back_to(&mut self, thread: u32, address: u64, back_at: u64) {
        if let Some(old) = self.temporary.take() {
            self.release(old);
        }
        self.temporary = Some(address);
        self.place(address);
        if let Some(step) = self.step.as_mut() {
            step.returning = Some(back_at);
        }
        self.set_trap(thread, false);
    }

    fn cfa(&self, thread: u32, context: &Context) -> Option<u64> {
        self.walk(thread, context, 2)
            .get(1)
            .map(|frame| frame.context.0.Rsp)
    }

    fn walk(&self, thread: u32, context: &Context, most: usize) -> Vec<WalkedFrame> {
        match (&self.symbols, self.threads.get(&thread)) {
            (Some(symbols), Some(handle)) => symbols.walk(*handle, context, most),
            _ => Vec::new(),
        }
    }

    fn go(&mut self, thread: u32, status: NTSTATUS) {
        if let Some(context) = self.context(thread)
            && self.placed.contains_key(&context.0.Rip)
            && self.past.is_none()
        {
            let address = context.0.Rip;
            let original = self.placed[&address];
            self.write(address, &[original]);
            self.set_trap(thread, true);
            let held = self
                .threads
                .iter()
                .filter(|(id, _)| **id != thread)
                // SAFETY: a thread of the game; resumed when the step is done.
                .filter(|(_, handle)| unsafe { SuspendThread(**handle) } != u32::MAX)
                .map(|(_, handle)| *handle)
                .collect();
            self.past = Some(Past {
                thread,
                address,
                held,
            });
        }
        // SAFETY: answers the event this thread took.
        unsafe { ContinueDebugEvent(self.pid, thread, status) };
        self.pending = None;
        self.frames = None;
        self.stopped.store(false, Ordering::Release);
    }

    fn stop(&mut self, thread: u32, reason: Option<StopReason>, status: NTSTATUS) {
        self.pending = Some((thread, status));
        self.frames = None;
        self.stopped.store(true, Ordering::Release);
        if let Some(reason) = reason {
            let _ = self.events.send(Event::Stopped(reason));
        }
    }

    fn resume(&mut self) -> Result<()> {
        let Some((thread, status)) = self.pending else {
            return Ok(());
        };
        self.step = None;
        if let Some(temporary) = self.temporary.take() {
            self.release(temporary);
        }
        self.go(thread, status);
        let _ = self.events.send(Event::Running);
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        self.pausing = true;
        // SAFETY: the game's process handle, from the debugging session.
        if unsafe { DebugBreakProcess(self.process) } == 0 {
            self.pausing = false;
            bail!("cannot pause the game: {}", std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn start_step(&mut self, kind: StepKind) -> Result<()> {
        let Some((pending, status)) = self.pending else {
            bail!("the game is running");
        };
        let thread = self
            .focus
            .filter(|focus| self.threads.contains_key(focus))
            .unwrap_or(pending);
        let context = self
            .context(thread)
            .ok_or_else(|| anyhow!("cannot read the thread's registers"))?;
        if let Some(temporary) = self.temporary.take() {
            self.release(temporary);
        }
        let mut step = Step {
            thread,
            kind,
            from: self
                .symbols
                .as_ref()
                .and_then(|symbols| symbols.line_at(context.0.Rip)),
            cfa: None,
            previous_rip: context.0.Rip,
            previous_rsp: context.0.Rsp,
            returning: None,
            ticks: 0,
        };
        let frames = self.walk(thread, &context, 2);
        step.cfa = frames.get(1).map(|frame| frame.context.0.Rsp);
        self.step = Some(step);
        if kind == StepKind::Out {
            let caller = frames
                .get(1)
                .ok_or_else(|| anyhow!("this frame has no caller"))?;
            self.run_back_to(thread, caller.pc, caller.context.0.Rsp);
        } else {
            self.set_trap(thread, true);
        }
        self.go(pending, status);
        let _ = self.events.send(Event::Running);
        Ok(())
    }

    fn set_breakpoints(&mut self, wanted: Vec<Breakpoint>, on_panic: bool) -> Vec<Option<i64>> {
        let old: Vec<u64> = self
            .user
            .keys()
            .chain(self.panics.iter())
            .copied()
            .collect();
        self.user.clear();
        self.panics.clear();
        for address in old {
            self.release(address);
        }
        let landed = wanted
            .iter()
            .map(|breakpoint| self.resolve(breakpoint))
            .collect();
        if on_panic
            && let Some((address, _, _)) = self.symbols.as_ref().and_then(|symbols| {
                symbols
                    .named("std::panicking::rust_panic")
                    .or_else(|| symbols.named("rust_panic"))
            })
        {
            self.panics.insert(address);
            self.place(address);
        }
        self.wanted = wanted;
        self.on_panic = on_panic;
        self.signal_ready();
        landed
    }

    fn signal_ready(&mut self) {
        if self.ready.is_null() {
            let name: Vec<u16> = ready_event(self.pid).encode_utf16().chain([0]).collect();
            // SAFETY: `name` is NUL-terminated and outlives the call.
            self.ready = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
        }
        if !self.ready.is_null() {
            // SAFETY: an event handle this session owns.
            unsafe { SetEvent(self.ready) };
        }
    }

    fn resolve(&mut self, breakpoint: &Breakpoint) -> Option<i64> {
        let symbols = self.symbols.as_ref()?;
        let records: Vec<(u64, u32)> = self
            .modules
            .iter()
            .filter(|(_, path)| !system_module(path))
            .flat_map(|(base, _)| symbols.lines_in(*base, &breakpoint.file))
            .collect();
        let wanted = u32::try_from(breakpoint.line).ok()?;
        let line = records
            .iter()
            .map(|(_, line)| *line)
            .filter(|line| *line >= wanted)
            .min()?;
        let mut first: BTreeMap<u64, u64> = BTreeMap::new();
        for (address, _) in records.iter().filter(|(_, at)| *at == line) {
            let function = symbols
                .function_at(*address)
                .map_or(*address, |(_, start)| start);
            let entry = first.entry(function).or_insert(*address);
            *entry = (*entry).min(*address);
        }
        let condition = breakpoint
            .condition
            .clone()
            .filter(|condition| !condition.trim().is_empty());
        for address in first.into_values() {
            self.user
                .entry(address)
                .or_default()
                .push(condition.clone());
            self.place(address);
        }
        Some(i64::from(line))
    }

    fn place(&mut self, address: u64) {
        if self.placed.contains_key(&address) {
            return;
        }
        let Some(original) = self.read(address, 1) else {
            return;
        };
        if self.write(address, &[INT3]) {
            self.placed.insert(address, original[0]);
            self.ever_placed.insert(address);
        }
    }

    fn release(&mut self, address: u64) {
        let wanted = self.user.contains_key(&address)
            || self.panics.contains(&address)
            || self.temporary == Some(address);
        if !wanted && let Some(original) = self.placed.remove(&address) {
            self.write(address, &[original]);
        }
    }

    fn context(&self, thread: u32) -> Option<Context> {
        let handle = *self.threads.get(&thread)?;
        let mut context = Context::full();
        // SAFETY: the game is stopped (or the thread held) while this runs.
        (unsafe { GetThreadContext(handle, &mut context.0) } != 0).then_some(context)
    }

    fn set_context(&self, thread: u32, context: &Context) -> bool {
        let Some(handle) = self.threads.get(&thread) else {
            return false;
        };
        // SAFETY: as above.
        unsafe { SetThreadContext(*handle, &context.0) != 0 }
    }

    fn set_rip(&self, thread: u32, rip: u64) {
        if let Some(mut context) = self.context(thread) {
            context.0.Rip = rip;
            self.set_context(thread, &context);
        }
    }

    fn set_trap(&self, thread: u32, on: bool) {
        if let Some(mut context) = self.context(thread) {
            if on {
                context.0.EFlags |= TRAP_FLAG;
            } else {
                context.0.EFlags &= !TRAP_FLAG;
            }
            self.set_context(thread, &context);
        }
    }

    fn write(&self, address: u64, bytes: &[u8]) -> bool {
        let mut written = 0;
        // SAFETY: writes the game's memory through the debugging handle.
        unsafe {
            WriteProcessMemory(
                self.process,
                address as *const c_void,
                bytes.as_ptr() as *const c_void,
                bytes.len(),
                &mut written,
            ) != 0
                && FlushInstructionCache(self.process, address as *const c_void, bytes.len()) != 0
        }
    }

    fn frames(&mut self) -> Result<Vec<WalkedFrame>> {
        if let Some(frames) = &self.frames {
            return Ok(frames.clone());
        }
        let (pending, _) = self.pending.ok_or_else(|| anyhow!("the game is running"))?;
        let thread = self
            .focus
            .filter(|focus| self.threads.contains_key(focus))
            .unwrap_or(pending);
        let context = self
            .context(thread)
            .ok_or_else(|| anyhow!("cannot read the thread's registers"))?;
        let frames = self.walk(thread, &context, 64);
        self.frames = Some(frames.clone());
        Ok(frames)
    }

    fn stack(&mut self) -> Result<Vec<Frame>> {
        let frames = self.frames()?;
        let symbols = self.symbols.as_ref().ok_or_else(|| anyhow!("no symbols"))?;
        Ok(frames
            .iter()
            .enumerate()
            .map(|(level, frame)| {
                let at = if level == 0 { frame.pc } else { frame.pc - 1 };
                let line = symbols.line_at(at);
                Frame {
                    level: level as u64,
                    function: symbols
                        .function_at(at)
                        .map_or_else(|| format!("{:#x}", frame.pc), |(name, _)| name),
                    file: line.as_ref().map(|line| line.file.clone()),
                    line: line.map(|line| i64::from(line.line)),
                }
            })
            .collect())
    }

    fn frame(&mut self, level: usize) -> Result<WalkedFrame> {
        self.frames()?
            .get(level)
            .copied()
            .ok_or_else(|| anyhow!("Stack frame {level} not found"))
    }

    fn scope<'a>(&'a self, frame: &WalkedFrame, caller: bool) -> FrameScope<'a> {
        let locals = self
            .symbols
            .as_ref()
            .map(|symbols| symbols.locals(frame, caller))
            .unwrap_or_default()
            .into_iter()
            .map(|local| {
                let ty = Ty::Pdb {
                    module: local.module,
                    id: local.type_id,
                };
                let value = match local.location {
                    Location::Address(address) => Ok(Value::Place { address, ty }),
                    Location::Register(register) => {
                        match (frame.context.register(register), &*self.kind(ty)) {
                            (Some(bits), Kind::Prim(prim)) => {
                                Ok(values::prim_value(*prim, u128::from(bits)))
                            }
                            (Some(bits), Kind::Pointer { .. }) => Ok(Value::Int(i128::from(bits))),
                            _ => Err("Value stored in a register Studio cannot read".to_owned()),
                        }
                    }
                    Location::Unavailable => Err(NOT_HERE.to_owned()),
                };
                (local.name, ty, value)
            })
            .collect();
        FrameScope {
            session: self,
            locals,
        }
    }

    fn locals(&mut self, level: usize) -> Result<Vec<Local>> {
        let frame = self.frame(level)?;
        let scope = self.scope(&frame, level > 0);
        Ok(scope
            .locals
            .iter()
            .filter(|(_, _, value)| !matches!(value, Err(why) if why == NOT_HERE))
            .map(|(name, ty, value)| Local {
                name: name.clone(),
                kind: values::type_name(self, *ty),
                value: match value {
                    Ok(value) => values::display(self, value),
                    Err(why) => format!("<{why}>"),
                },
            })
            .collect())
    }

    fn evaluate(&mut self, level: usize, expression: &str) -> Result<String> {
        let frame = self.frame(level)?;
        let scope = self.scope(&frame, level > 0);
        let value = eval::evaluate(&scope, expression).map_err(|error| anyhow!(error))?;
        Ok(values::display(self, &value))
    }

    fn instance(&mut self, level: usize, handle: &str) -> Result<Option<String>> {
        let frame = self.frame(level)?;
        let id = {
            let scope = self.scope(&frame, level > 0);
            let value =
                eval::evaluate(&scope, &format!("{handle}.id")).map_err(|error| anyhow!(error))?;
            match values::load(self, &value).map_err(|error| anyhow!(error))? {
                Value::Int(id) => id as u64,
                _ => bail!("{handle}.id is not a number"),
            }
        };
        let function = self
            .symbols
            .as_ref()
            .and_then(|symbols| symbols.named("asterune_debug_instance"))
            .ok_or_else(|| anyhow!("the game has no asterune_debug_instance"))?
            .0;
        let text = self.call(function, id)?;
        if text == 0 {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        while bytes.len() < 1024 {
            match self.read(text + bytes.len() as u64, 1) {
                Some(byte) if byte[0] != 0 => bytes.push(byte[0]),
                _ => break,
            }
        }
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    fn call(&mut self, function: u64, argument: u64) -> Result<u64> {
        let Some((pending, status)) = self.pending else {
            bail!("the game is running");
        };
        if status != DBG_CONTINUE {
            bail!("the game is ending");
        }
        let thread = self
            .focus
            .filter(|focus| self.threads.contains_key(focus))
            .unwrap_or(pending);
        let saved = self
            .context(thread)
            .ok_or_else(|| anyhow!("cannot read the thread's registers"))?;
        let trap = self
            .entry_point()
            .ok_or_else(|| anyhow!("cannot find the game's entry point"))?;
        let rsp = ((saved.0.Rsp - 0x400) & !0xf) - 8;
        if !self.write(rsp, &trap.to_le_bytes()) {
            bail!("cannot write the thread's stack");
        }
        let mut calling = saved;
        calling.0.Rsp = rsp;
        calling.0.Rip = function;
        calling.0.Rcx = argument;
        calling.0.EFlags &= !TRAP_FLAG;
        if !self.set_context(thread, &calling) {
            bail!("cannot set the thread's registers");
        }
        let had_trap = self.placed.contains_key(&trap);
        self.place(trap);
        let held: Vec<HANDLE> = self
            .threads
            .iter()
            .filter(|(id, _)| **id != thread)
            // SAFETY: a thread of the game; resumed below.
            .filter(|(_, handle)| unsafe { SuspendThread(**handle) } != u32::MAX)
            .map(|(_, handle)| *handle)
            .collect();
        // SAFETY: answers the event the game is stopped at.
        unsafe { ContinueDebugEvent(self.pid, pending, status) };
        self.pending = None;
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut result = Err(anyhow!("the call did not return"));
        let mut stopped_at = None;
        let mut broke_in = false;
        while stopped_at.is_none() && !self.exited {
            if !broke_in && Instant::now() > deadline {
                broke_in = true;
                // Stuck (waiting on a lock a held thread has): break in.
                // SAFETY: as in `pause`.
                unsafe { DebugBreakProcess(self.process) };
            }
            // SAFETY: plain data, filled in by the call.
            let mut event: DEBUG_EVENT = unsafe { std::mem::zeroed() };
            if unsafe { WaitForDebugEvent(&mut event, 50) } == 0 {
                continue;
            }
            let at = event.dwThreadId;
            if event.dwDebugEventCode == EXCEPTION_DEBUG_EVENT {
                // SAFETY: the union member its event code names.
                let record = unsafe { event.u.Exception.ExceptionRecord };
                if at == thread
                    && record.ExceptionCode == EXCEPTION_BREAKPOINT
                    && record.ExceptionAddress as u64 == trap
                {
                    result = self
                        .context(thread)
                        .map(|context| context.0.Rax)
                        .ok_or_else(|| anyhow!("no registers"));
                }
                if at == thread || record.ExceptionCode == EXCEPTION_BREAKPOINT {
                    stopped_at = Some(at);
                    continue;
                }
                // SAFETY: answers that event.
                unsafe { ContinueDebugEvent(self.pid, at, DBG_EXCEPTION_NOT_HANDLED) };
                continue;
            }
            let _ = self.take(&event);
            if !self.exited {
                // SAFETY: as above.
                unsafe { ContinueDebugEvent(self.pid, at, DBG_CONTINUE) };
            }
        }
        if !had_trap {
            self.placed
                .remove(&trap)
                .map(|original| self.write(trap, &[original]));
        }
        self.set_context(thread, &saved);
        for handle in held {
            // SAFETY: suspended above.
            unsafe { ResumeThread(handle) };
        }
        if let Some(at) = stopped_at {
            self.pending = Some((at, DBG_CONTINUE));
            self.stopped.store(true, Ordering::Release);
        }
        result
    }

    fn entry_point(&self) -> Option<u64> {
        let base = self.executable?;
        Some(base + u64::from(self.image_header(base, 0x28)?))
    }

    fn image_header(&self, base: u64, offset: u64) -> Option<u32> {
        let header = u64::from(u32::from_le_bytes(
            self.read(base + 0x3c, 4)?.try_into().ok()?,
        ));
        Some(u32::from_le_bytes(
            self.read(base + header + offset, 4)?.try_into().ok()?,
        ))
    }

    /// Gives dbghelp the image at `base`. Its size must come along, or no
    /// address maps to it until something else loads it.
    fn load_symbols(&self, path: &Path, base: u64) {
        let size = self.image_header(base, 0x50).unwrap_or(0);
        if let Some(symbols) = &self.symbols {
            symbols.load_module(path, base, size);
        }
    }

    fn detach(&mut self) {
        if !self.ready.is_null() {
            // SAFETY: the session's own handle, closed once.
            unsafe { CloseHandle(self.ready) };
            self.ready = std::ptr::null_mut();
        }
        if self.exited {
            return;
        }
        if self.pending.is_none() && !self.process.is_null() {
            self.pausing = true;
            // SAFETY: as in `pause`.
            unsafe { DebugBreakProcess(self.process) };
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.pending.is_none() && !self.exited && Instant::now() < deadline {
                self.wait(50);
            }
        }
        if self.exited {
            return;
        }
        for (address, original) in std::mem::take(&mut self.placed) {
            self.write(address, &[original]);
        }
        self.user.clear();
        self.panics.clear();
        self.temporary = None;
        self.step = None;
        if let Some(past) = self.past.take() {
            for held in past.held {
                // SAFETY: suspended for the step past.
                unsafe { ResumeThread(held) };
            }
        }
        let threads: Vec<u32> = self.threads.keys().copied().collect();
        for thread in threads {
            self.set_trap(thread, false);
        }
        if let Some((thread, status)) = self.pending.take() {
            // SAFETY: answers the event the game is stopped at.
            unsafe { ContinueDebugEvent(self.pid, thread, status) };
        }
        for _ in 0..10 {
            // SAFETY: plain data, filled in by the call.
            let mut event: DEBUG_EVENT = unsafe { std::mem::zeroed() };
            if unsafe { WaitForDebugEvent(&mut event, 20) } == 0 {
                break;
            }
            let thread = event.dwThreadId;
            let status = match event.dwDebugEventCode {
                EXCEPTION_DEBUG_EVENT => {
                    // SAFETY: the union member its event code names.
                    let record = unsafe { event.u.Exception.ExceptionRecord };
                    let address = record.ExceptionAddress as u64;
                    match record.ExceptionCode {
                        EXCEPTION_BREAKPOINT if self.ever_placed.contains(&address) => {
                            self.set_rip(thread, address);
                            DBG_CONTINUE
                        }
                        EXCEPTION_BREAKPOINT | EXCEPTION_SINGLE_STEP => DBG_CONTINUE,
                        _ => DBG_EXCEPTION_NOT_HANDLED,
                    }
                }
                _ => {
                    let _ = self.take(&event);
                    DBG_CONTINUE
                }
            };
            // SAFETY: answers that event.
            unsafe { ContinueDebugEvent(self.pid, thread, status) };
            if self.exited {
                return;
            }
        }
        self.stopped.store(false, Ordering::Release);
        self.symbols = None;
        // SAFETY: this thread attached.
        unsafe { DebugActiveProcessStop(self.pid) };
    }
}

impl Memory for Session {
    fn read(&self, address: u64, length: usize) -> Option<Vec<u8>> {
        let mut buffer = vec![0u8; length];
        let mut read = 0;
        // SAFETY: reads into a buffer of `length` bytes.
        let ok = unsafe {
            ReadProcessMemory(
                self.process,
                address as *const c_void,
                buffer.as_mut_ptr() as *mut c_void,
                length,
                &mut read,
            )
        };
        if ok == 0 || read != length {
            return None;
        }
        for (offset, byte) in buffer.iter_mut().enumerate() {
            if let Some(original) = self.placed.get(&(address + offset as u64)) {
                *byte = *original;
            }
        }
        Some(buffer)
    }

    fn kind(&self, ty: Ty) -> Rc<Kind> {
        if let Some(kind) = self.kinds.borrow().get(&ty) {
            return kind.clone();
        }
        let kind = Rc::new(self.work_out_kind(ty));
        self.kinds.borrow_mut().insert(ty, kind.clone());
        kind
    }

    fn type_named(&self, near: Ty, name: &str) -> Option<Ty> {
        let module = match near {
            Ty::Pdb { module, .. } => module,
            Ty::Prim(_) => self.executable?,
        };
        let id = self.symbols.as_ref()?.type_by_name(module, name)?;
        Some(Ty::Pdb { module, id })
    }

    fn symbol(&self, address: u64) -> Option<String> {
        self.symbols
            .as_ref()?
            .function_at(address)
            .map(|(name, _)| name)
    }
}

const TAG_FUNCTION_TYPE: u32 = 13;
const TAG_DATA: u32 = 7;
const TAG_UDT: u32 = 11;
const TAG_ENUM: u32 = 12;
const TAG_POINTER: u32 = 14;
const TAG_ARRAY: u32 = 15;
const TAG_BASE: u32 = 16;
const TAG_TYPEDEF: u32 = 17;
const DATA_MEMBER: u32 = 7;

fn base_prim(basic: u32, size: u64) -> Option<Prim> {
    let size = u8::try_from(size).ok()?;
    Some(match basic {
        1 => Prim::Unit,
        10 => Prim::Bool,
        33 => Prim::Char,
        2 | 6 | 13 => Prim::Int(size),
        7 | 14 | 34 => Prim::Uint(size),
        3 | 32 => Prim::Uint(2),
        8 => Prim::Float(size),
        _ => return None,
    })
}

impl Session {
    fn work_out_kind(&self, ty: Ty) -> Kind {
        let (module, id) = match ty {
            Ty::Prim(prim) => return Kind::Prim(prim),
            Ty::Pdb { module, id } => (module, id),
        };
        let Some(symbols) = &self.symbols else {
            return Kind::Opaque("?".into());
        };
        let tag = symbols.type_u32(module, id, TI_GET_SYMTAG).unwrap_or(0);
        let name = || symbols.type_name(module, id).unwrap_or_default();
        let length = symbols.type_u64(module, id, TI_GET_LENGTH).unwrap_or(0);
        let inner = || {
            symbols
                .type_u32(module, id, TI_GET_TYPEID)
                .map(|inner| Ty::Pdb { module, id: inner })
        };
        match tag {
            TAG_BASE => symbols
                .type_u32(module, id, TI_GET_BASETYPE)
                .and_then(|basic| base_prim(basic, length))
                .map_or_else(|| Kind::Opaque(name()), Kind::Prim),
            TAG_POINTER => match inner() {
                Some(to) => {
                    let function = matches!(to, Ty::Pdb { id, .. } if symbols.type_u32(module, id, TI_GET_SYMTAG) == Some(TAG_FUNCTION_TYPE));
                    Kind::Pointer { to, function }
                }
                None => Kind::Opaque(name()),
            },
            TAG_TYPEDEF => match inner() {
                Some(inner) => (*self.kind(inner)).clone(),
                None => Kind::Opaque(name()),
            },
            TAG_FUNCTION_TYPE => Kind::Function,
            TAG_ARRAY => match inner() {
                Some(element) => Kind::Array {
                    element,
                    count: u64::from(symbols.type_u32(module, id, TI_GET_COUNT).unwrap_or(0)),
                },
                None => Kind::Opaque(name()),
            },
            TAG_UDT => {
                let fields = symbols
                    .children(module, id)
                    .into_iter()
                    .filter(|child| {
                        symbols.type_u32(module, *child, TI_GET_SYMTAG) == Some(TAG_DATA)
                    })
                    .filter_map(|child| {
                        let member =
                            symbols.type_u32(module, child, TI_GET_DATAKIND) == Some(DATA_MEMBER);
                        Some(values::Field {
                            name: symbols.type_name(module, child)?,
                            offset: if member {
                                Some(u64::from(symbols.type_u32(module, child, TI_GET_OFFSET)?))
                            } else {
                                None
                            },
                            ty: Ty::Pdb {
                                module,
                                id: symbols.type_u32(module, child, TI_GET_TYPEID)?,
                            },
                            constant: if member {
                                None
                            } else {
                                symbols.constant(module, child)
                            },
                        })
                    })
                    .collect();
                Kind::Struct {
                    name: name(),
                    size: length,
                    fields,
                }
            }
            TAG_ENUM => {
                let prim = symbols
                    .type_u32(module, id, TI_GET_BASETYPE)
                    .and_then(|basic| base_prim(basic, length))
                    .unwrap_or(Prim::Uint(length.clamp(1, 8) as u8));
                let values = symbols
                    .children(module, id)
                    .into_iter()
                    .filter_map(|child| {
                        Some((
                            symbols.type_name(module, child)?,
                            symbols.constant(module, child)?,
                        ))
                    })
                    .collect();
                Kind::Enum {
                    name: name(),
                    prim,
                    values,
                }
            }
            _ => Kind::Opaque(name()),
        }
    }
}

struct FrameScope<'a> {
    session: &'a Session,
    locals: Vec<(String, Ty, Result<Value, String>)>,
}

impl Memory for FrameScope<'_> {
    fn read(&self, address: u64, length: usize) -> Option<Vec<u8>> {
        self.session.read(address, length)
    }

    fn kind(&self, ty: Ty) -> Rc<Kind> {
        self.session.kind(ty)
    }

    fn type_named(&self, near: Ty, name: &str) -> Option<Ty> {
        self.session.type_named(near, name)
    }

    fn symbol(&self, address: u64) -> Option<String> {
        self.session.symbol(address)
    }
}

impl eval::Scope for FrameScope<'_> {
    fn local(&self, name: &str) -> Option<Result<Value, String>> {
        self.locals
            .iter()
            .find(|(local, _, _)| local == name)
            .map(|(_, _, value)| value.clone())
    }

    fn global(&self, name: &str) -> Option<Value> {
        let (address, module, id) = self.session.symbols.as_ref()?.named(name)?;
        (id != 0).then_some(Value::Place {
            address,
            ty: Ty::Pdb { module, id },
        })
    }
}

#[cfg(test)]
mod tests;
