mod arena;
mod helpers;
mod translate;

use crate::VResult;
use crate::object::*;
use crate::state::*;
use crate::vm;

pub use translate::{NotHeld, SITE_NUMBER_VECTOR, SITE_VECTOR_NUMBER, SITE_VECTORS};

pub use helpers::{CONTINUE, EXIT_DONE, EXIT_ENTRY, EXIT_FRAME, EXIT_RETURN, EXIT_STEP};

pub const HOT: u32 = 1000;

type Bridge = unsafe extern "C" fn(
    entry: *const u8,
    l: *mut State,
    base: *mut crate::value::Value,
    cl: *mut Closure,
    start: u32,
) -> u32;

pub struct NativeProto {
    pub entry: *const u8,
    pub code_start: *const Instruction,
    pub resume_table: *const u32,
    pub resume: Box<[u32]>,
    pub code_size: usize,
    pub exits: Box<[u8]>,
    pub sites: Vec<u8>,
}

struct Job {
    id: u64,
    source: translate::Source,
}

struct Finished {
    id: u64,
    result: Option<(Vec<u8>, Box<[u32]>)>,
    sites: Vec<u8>,
}

struct Worker {
    jobs: std::sync::mpsc::Sender<Job>,
    done: std::sync::mpsc::Receiver<Finished>,
    pending: std::collections::HashMap<u64, *mut Proto>,
    next_id: u64,
}

impl Worker {
    fn start(mut tr: translate::Translator) -> Option<Worker> {
        let (jobs, job_rx) = std::sync::mpsc::channel::<Job>();
        let (done_tx, done) = std::sync::mpsc::channel();
        asterune_platform::thread::Builder::new()
            .name("luau-native".into())
            .spawn(move || {
                pin_worker();
                asterune_platform::thread::lower_priority();
                while let Ok(job) = job_rx.recv() {
                    let result = tr.compile(&job.source);
                    if done_tx
                        .send(Finished {
                            id: job.id,
                            result,
                            sites: job.source.sites,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Worker {
            jobs,
            done,
            pending: Default::default(),
            next_id: 1,
        })
    }
}

#[cfg(all(feature = "bench", target_os = "linux"))]
fn pin_worker() {
    if let Some(cpu) = std::env::var("LUAU_NATIVE_WORKER_CPU")
        .ok()
        .and_then(|cpu| cpu.parse::<usize>().ok())
    {
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_SET(cpu, &mut set);
            libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &set);
        }
    }
}

#[cfg(not(all(feature = "bench", target_os = "linux")))]
fn pin_worker() {}

pub struct Compiler {
    tr: translate::Translator,
    worker: Option<Worker>,
    arena: arena::Arena,
    bridge: Option<Bridge>,
    pub functions: usize,
    pub code_bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Hot,
    Always,
    Off,
}

fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LUAU_NATIVE").as_deref() {
        Ok("always") => Mode::Always,
        Ok("off") => Mode::Off,
        _ => Mode::Hot,
    })
}

#[inline(always)]
pub fn enabled() -> bool {
    mode() != Mode::Off
}

#[inline(always)]
pub fn threshold() -> u32 {
    if mode() == Mode::Always { 0 } else { HOT }
}

pub fn supported() -> bool {
    cfg!(any(
        target_arch = "x86_64",
        all(target_arch = "aarch64", not(target_vendor = "apple"))
    )) && translate::Translator::available()
}

thread_local! {
    static TIERING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn tiering() -> bool {
    TIERING.with(|depth| depth.get() > 0)
}

struct Tiering(());

impl Tiering {
    fn begin() -> Self {
        TIERING.with(|depth| depth.set(depth.get() + 1));
        Tiering(())
    }
}

impl Drop for Tiering {
    fn drop(&mut self) {
        TIERING.with(|depth| depth.set(depth.get() - 1));
    }
}

#[inline(never)]
pub unsafe fn ready(l: *mut State, p: *mut Proto) -> bool {
    unsafe {
        if !(*p).native.is_null() {
            return true;
        }
        compile(l, p)
    }
}

const MAX_INSTRUCTIONS: usize = 40_000;

const MAX_COMPILES: u8 = 32;

unsafe fn note_upvalues(l: *mut State, p: *mut Proto) {
    unsafe {
        if (*(*l).ci).p == p && (*p).native_by_ref.is_empty() {
            let cl = crate::state::curr_func(l);
            (*p).native_by_ref = (0..(*p).nups as usize)
                .map(|i| (*(*cl).upval(i)).tt == crate::value::T_UPVAL)
                .collect();
        }
    }
}

unsafe fn compile(l: *mut State, p: *mut Proto) -> bool {
    unsafe {
        let _tiering = Tiering::begin();
        (*p).execcount = 0;
        note_upvalues(l, p);
        let g = (*l).global;
        if (*p).native_job == 0
            && (mode() == Mode::Off
                || (*p).native_failed
                || !(*p).debuginsn.is_empty()
                || (*p).code.len() > MAX_INSTRUCTIONS
                || (*p).native_compiles >= MAX_COMPILES
                || !supported())
        {
            if (*p).native.is_null() {
                (*p).native_failed = true;
            }
            return false;
        }
        let compiler = (*g).native.get_or_insert_with(|| {
            Box::new(Compiler {
                tr: translate::Translator::new(),
                worker: None,
                arena: arena::Arena::default(),
                bridge: None,
                functions: 0,
                code_bytes: 0,
            })
        });
        if compiler.bridge.is_none() {
            let bridge = compiler
                .tr
                .compile_bridge()
                .and_then(|code| compiler.arena.install(&code));
            let Some(bridge) = bridge else {
                (*p).native_failed = true;
                return false;
            };
            compiler.bridge = Some(std::mem::transmute::<*const u8, Bridge>(bridge));
        }
        if mode() == Mode::Always || std::env::var_os("LUAU_NATIVE_SYNC").is_some() {
            (*p).native_compiles = (*p).native_compiles.saturating_add(1);
            let started = asterune_platform::time::Instant::now();
            let source = translate::Source::of(p, g);
            let result = compiler.tr.compile(&source);
            if trace() {
                eprintln!(
                    "native: compile line {} {} insns {:?}",
                    (*p).linedefined,
                    (*p).code.len(),
                    started.elapsed()
                );
            }
            return install(compiler, p, result, source.sites);
        }
        if compiler.worker.is_none() {
            compiler.worker = Worker::start(translate::Translator::new());
        }
        let Some(worker) = &mut compiler.worker else {
            (*p).native_failed = true;
            return false;
        };
        if (*p).native_job == 0 {
            submit(worker, p, g);
        }
        poll(compiler, g);
        !(*p).native.is_null()
    }
}

unsafe fn submit(worker: &mut Worker, p: *mut Proto, g: *mut Global) {
    unsafe {
        let _tiering = Tiering::begin();
        let id = worker.next_id;
        worker.next_id += 1;
        if worker
            .jobs
            .send(Job {
                id,
                source: translate::Source::of(p, g),
            })
            .is_err()
        {
            (*p).native_failed = true;
            return;
        }
        worker.pending.insert(id, p);
        (*p).native_job = id;
        (*p).native_stale = false;
        (*p).native_entry_dirty = false;
        (*p).native_compiles = (*p).native_compiles.saturating_add(1);
    }
}

unsafe fn poll(compiler: &mut Compiler, g: *mut Global) {
    unsafe {
        let _tiering = Tiering::begin();
        let Some(worker) = &mut compiler.worker else {
            return;
        };
        let mut finished = Vec::new();
        while let Ok(done) = worker.done.try_recv() {
            if let Some(p) = worker.pending.remove(&done.id) {
                finished.push((p, done.result, done.sites));
            }
        }
        for (p, result, sites) in finished {
            (*p).native_job = 0;
            install(compiler, p, result, sites);
            if (*p).native_stale
                && !(*p).native_failed
                && (*p).native_compiles < MAX_COMPILES
                && let Some(worker) = &mut compiler.worker
            {
                submit(worker, p, g);
            }
        }
    }
}

/// Puts compiled code in place. The old version's frames, if any, carry on in
/// its machine code until they next pass through `run` or a frame dispatch.
unsafe fn install(
    compiler: &mut Compiler,
    p: *mut Proto,
    result: Option<(Vec<u8>, Box<[u32]>)>,
    sites: Vec<u8>,
) -> bool {
    unsafe {
        let Some((bytes, resume)) = result else {
            (*p).native_failed = true;
            return false;
        };
        let Some(code) = compiler.arena.install(&bytes) else {
            (*p).native_failed = true;
            return false;
        };
        compiler.functions += 1;
        compiler.code_bytes += bytes.len();
        release_code(p);
        let exits = vec![0u8; (*p).code.len()].into_boxed_slice();
        (*p).native = Box::into_raw(Box::new(NativeProto {
            entry: code,
            code_start: (*p).code.as_ptr(),
            resume_table: resume.as_ptr(),
            resume,
            code_size: bytes.len(),
            exits,
            sites,
        }));
        true
    }
}

pub unsafe fn idle(l: *mut State) -> bool {
    unsafe {
        let g = (*l).global;
        let Some(compiler) = (*g).native.as_deref_mut() else {
            return true;
        };
        poll(compiler, g);
        compiler
            .worker
            .as_ref()
            .is_none_or(|w| w.pending.is_empty())
    }
}

fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("LUAU_NATIVE_TRACE").is_some())
}

pub unsafe fn invalidate(p: *mut Proto, g: *mut Global) {
    unsafe {
        free(p, g);
        (*p).native_failed = true;
    }
}

pub unsafe fn invalidate_tree(p: *mut Proto, g: *mut Global) {
    unsafe {
        invalidate(p, g);
        for &child in (*p).p.iter() {
            invalidate_tree(child, g);
        }
    }
}

pub unsafe fn free(p: *mut Proto, g: *mut Global) {
    unsafe {
        release_code(p);
        if (*p).native_job != 0 {
            if let Some(worker) = (*g).native.as_mut().and_then(|c| c.worker.as_mut()) {
                worker.pending.remove(&(*p).native_job);
            }
            (*p).native_job = 0;
        }
    }
}

unsafe fn release_code(p: *mut Proto) {
    unsafe {
        if !(*p).native.is_null() {
            drop(Box::from_raw((*p).native));
            (*p).native = std::ptr::null_mut();
        }
    }
}

#[inline(always)]
pub unsafe fn observing(p: *const Proto) -> bool {
    unsafe { (*p).native.is_null() && !(*p).native_failed && enabled() }
}

#[cold]
#[inline(never)]
pub unsafe fn note_site(p: *mut Proto, pc: *const u32, kind: u8) {
    unsafe {
        let offset = pc.offset_from((*p).code.as_ptr()) as usize;
        if (*p).native_sites.is_empty() {
            (*p).native_sites = vec![translate::SITE_NUMBERS; (*p).code.len()];
        }
        let cur = (*p).native_sites[offset];
        if cur == translate::SITE_NUMBERS {
            (*p).native_sites[offset] = kind;
        } else if cur != kind {
            (*p).native_sites[offset] = translate::SITE_GENERIC;
        }
    }
}

#[inline(always)]
pub unsafe fn observing_calls(p: *const Proto) -> bool {
    unsafe { (*p).execcount >= HOT / 2 && observing(p) }
}

#[cold]
#[inline(never)]
pub unsafe fn note_callee(p: *mut Proto, call_pc: *const u32, callee_uid: u64) {
    unsafe {
        let offset = call_pc.offset_from((*p).code.as_ptr()) as usize;
        if (*p).native_callees.is_empty() {
            (*p).native_callees = vec![0; (*p).code.len()];
        }
        let slot = &mut (*p).native_callees[offset];
        if *slot == 0 {
            *slot = callee_uid;
        } else if *slot != callee_uid {
            *slot = u64::MAX;
        }
    }
}

const EXITS_TO_RECORD: u8 = 4;
const EXITS_TO_RECOMPILE: u8 = 16;

#[cold]
unsafe fn note_exit(l: *mut State, p: *mut Proto) {
    unsafe {
        let Some((offset, exits)) = count_exit(p, l) else {
            return;
        };
        let always = mode() == Mode::Always;
        if exits < EXITS_TO_RECORD && !always {
            return;
        }
        if (*p).native_sites.is_empty() {
            (*p).native_sites = vec![translate::SITE_NUMBERS; (*p).code.len()];
        }
        let was = (*p).native_sites[offset];
        let running = (*(*p).native)
            .sites
            .get(offset)
            .copied()
            .unwrap_or(translate::SITE_NUMBERS);
        if running == was {
            let now = if was == translate::SITE_NUMBERS {
                site_kind(l, p, offset)
            } else {
                translate::SITE_GENERIC
            };
            if now != was {
                (*p).native_sites[offset] = now;
            }
        }
        let cur = (*p).native_sites[offset];
        if cur != running && (exits == EXITS_TO_RECOMPILE || always) {
            recompile(l, p, offset, running, cur);
        }
    }
}

#[cold]
unsafe fn note_entry_miss(l: *mut State, p: *mut Proto) {
    unsafe {
        let Some((offset, exits)) = count_exit(p, l) else {
            return;
        };
        if (*p).native_not_held.is_empty() {
            (*p).native_not_held = vec![Default::default(); (*p).code.len() + 1];
        }
        let base = (*l).base;
        let mut seen = (*p).native_not_held[offset];
        for r in 0..(*p).maxstacksize as u32 {
            let tag = (*base.add(r as usize)).tt;
            if tag != crate::value::T_NUMBER {
                seen[0].add(r);
            }
            if tag != crate::value::T_TABLE {
                seen[1].add(r);
            }
            let value = &*base.add(r as usize);
            if tag != crate::value::T_LIGHTUSERDATA || value.extra != crate::value::LU_TAG_ITERATOR
            {
                seen[3].add(r);
            }
            let n = (*base.add(r as usize)).n();
            if tag == crate::value::T_NUMBER
                && (((n as i64) as f64).to_bits() != n.to_bits()
                    || n.abs() >= (1u64 << translate::LOOP_BITS) as f64)
            {
                seen[2].add(r);
            }
        }
        if seen != (*p).native_not_held[offset] {
            (*p).native_not_held[offset] = seen;
            (*p).native_entry_dirty = true;
        }
        if (*p).native_entry_dirty && (exits >= EXITS_TO_RECOMPILE || mode() == Mode::Always) {
            (*p).native_entry_dirty = false;
            recompile(l, p, offset, 0, 0);
        }
    }
}

unsafe fn count_exit(p: *mut Proto, l: *mut State) -> Option<(usize, u8)> {
    unsafe {
        let g = (*l).global;
        if let Some(compiler) = (*g).native.as_deref_mut() {
            poll(compiler, g);
        }
        let native = (*p).native;
        if native.is_null() {
            return None;
        }
        let offset = (*(*l).ci).savedpc.offset_from((*p).code.as_ptr()) as usize;
        let exits = &mut (&mut (*native).exits)[offset];
        *exits = exits.saturating_add(1);
        Some((offset, *exits))
    }
}

unsafe fn recompile(l: *mut State, p: *mut Proto, offset: usize, was: u8, now: u8) {
    unsafe {
        if trace() {
            eprintln!(
                "native: recompile line {} pc {offset} op {} site {was} -> {now}",
                (*p).linedefined,
                crate::bytecode::insn_op((*p).code[offset])
            );
        }
        if mode() == Mode::Always {
            release_code(p);
        }
        (*p).native_stale = (*p).native_job != 0;
        compile(l, p);
    }
}

unsafe fn site_kind(l: *mut State, p: *mut Proto, offset: usize) -> u8 {
    unsafe {
        use crate::bytecode::*;
        use crate::value::{T_NUMBER, T_STRING, T_TABLE, T_VECTOR};
        let insn = (*p).code[offset];
        let base = (*l).base;
        let tag = |r: u32| (*base.add(r as usize)).tt;
        let (b, c) = (insn_b(insn), insn_c(insn));
        let whole_index = |r: u32| {
            let index = &*base.add(r as usize);
            index.tt == T_NUMBER && (index.n() as i32) as f64 == index.n()
        };
        let kinds = |x, y| match (x, y) {
            (T_VECTOR, T_VECTOR) => translate::SITE_VECTORS,
            (T_VECTOR, T_NUMBER) => translate::SITE_VECTOR_NUMBER,
            (T_NUMBER, T_VECTOR) => translate::SITE_NUMBER_VECTOR,
            _ => translate::SITE_GENERIC,
        };
        match insn_op(insn) {
            LOP_ADD | LOP_SUB => {
                if (tag(b), tag(c)) == (T_VECTOR, T_VECTOR) {
                    translate::SITE_VECTORS
                } else {
                    translate::SITE_GENERIC
                }
            }
            LOP_MUL | LOP_DIV => kinds(tag(b), tag(c)),
            LOP_MULK | LOP_DIVK if tag(b) == T_VECTOR => translate::SITE_VECTOR_NUMBER,
            LOP_DIVRK if tag(c) == T_VECTOR => translate::SITE_NUMBER_VECTOR,
            LOP_MINUS if tag(b) == T_VECTOR => translate::SITE_VECTORS,
            LOP_GETTABLEKS if tag(b) == T_VECTOR && is_vector_field(p, offset) => {
                translate::SITE_VECTORS
            }
            LOP_GETTABLEKS | LOP_SETTABLEKS | LOP_GETTABLEN | LOP_SETTABLEN
                if tag(b) == T_TABLE =>
            {
                translate::SITE_REJOIN
            }
            LOP_GETTABLE | LOP_SETTABLE if tag(b) == T_TABLE && whole_index(c) => {
                translate::SITE_REJOIN
            }
            LOP_LENGTH if tag(b) == T_TABLE || tag(b) == T_STRING => translate::SITE_REJOIN,
            _ => translate::SITE_GENERIC,
        }
    }
}

unsafe fn is_vector_field(p: *mut Proto, offset: usize) -> bool {
    unsafe {
        let key = (*p).k[(*p).code[offset + 1] as usize].ts();
        (*key).len == 1 && ((*key).byte0() | b' ').wrapping_sub(b'x') < 3
    }
}

const NEST_FRAMES: isize = 12;

const NEST_BYTES: usize = 256 * 1024;

fn stack_is_low() -> bool {
    thread_local! {
        static LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let here = 0u8;
    let here = &raw const here as usize;
    LIMIT.with(|limit| {
        if limit.get() == 0 {
            limit.set(here.saturating_sub(NEST_BYTES).max(1));
        }
        here < limit.get()
    })
}

#[inline(always)]
pub unsafe fn run(l: *mut State) -> VResult<bool> {
    unsafe {
        let outer = (*l).native_ci_limit;
        let outer = (!outer.is_null()).then(|| outer.offset_from((*l).base_ci));
        let outer_nest = (*l).native_nest;
        (*l).native_nest = if stack_is_low() {
            0
        } else {
            NEST_FRAMES * size_of::<CallInfo>() as isize
        };
        let result = run_frames(l);
        (*l).native_nest = outer_nest;
        (*l).native_ci_limit = match outer {
            Some(offset) => (*l).base_ci.offset(offset).min((*l).end_ci),
            None => std::ptr::null_mut(),
        };
        result
    }
}

#[inline(always)]
unsafe fn run_frames(l: *mut State) -> VResult<bool> {
    unsafe {
        loop {
            let ci = (*l).ci;
            (*l).native_ci_limit = ci.byte_offset((*l).native_nest).min((*l).end_ci);
            let p = (*ci).p;
            let native = (*p).native;
            if native.is_null() {
                return Ok(false);
            }
            let offset = (*ci).savedpc.offset_from((*p).code.as_ptr()) as usize;
            let index = *(*native).resume.get_unchecked(offset);
            if index == 0 {
                if vm::step(l)? {
                    return Ok(true);
                }
                continue;
            }
            let bridge = (*(*l).global)
                .native
                .as_ref()
                .unwrap_unchecked()
                .bridge
                .unwrap_unchecked();
            let code = bridge((*native).entry, l, (*l).base, curr_func(l), index - 1);
            match code {
                EXIT_FRAME | EXIT_RETURN => {}
                EXIT_STEP => {
                    note_exit(l, (*(*l).ci).p);
                    if vm::step(l)? {
                        return Ok(true);
                    }
                }
                EXIT_ENTRY => {
                    note_entry_miss(l, (*(*l).ci).p);
                    if vm::step(l)? {
                        return Ok(true);
                    }
                }
                EXIT_DONE => return Ok(true),
                error => return Err(helpers::error_status(error)),
            }
        }
    }
}
