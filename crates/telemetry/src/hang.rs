use asterune_platform::time::{Duration, Instant};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::schema::HANG_SECONDS;

const REPORTS: usize = 3;
const LOOK_EVERY: Duration = Duration::from_millis(500);

static EPOCH: OnceLock<Instant> = OnceLock::new();
static BUSY_SINCE: AtomicU64 = AtomicU64::new(0);
static WATCHING: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

pub fn busy() {
    if WATCHING.load(Ordering::Relaxed) {
        sampler::note_main();
        BUSY_SINCE.store(now_ms(), Ordering::Relaxed);
    }
}

pub fn idle() {
    BUSY_SINCE.store(0, Ordering::Relaxed);
}

pub fn waiting<T>(wait: impl FnOnce() -> T) -> T {
    let was = BUSY_SINCE.swap(0, Ordering::Relaxed);
    let value = wait();
    if was != 0 {
        BUSY_SINCE.store(now_ms(), Ordering::Relaxed);
    }
    value
}

pub(crate) fn watch(on: bool) {
    WATCHING.store(on, Ordering::Relaxed);
    if !on {
        BUSY_SINCE.store(0, Ordering::Relaxed);
        return;
    }
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    sampler::install();
    let spawned = asterune_platform::thread::Builder::new()
        .name("telemetry-watchdog".into())
        .spawn(watchdog);
    if let Err(error) = spawned {
        tracing::debug!("Cannot start the hang watchdog: {error}");
    }
}

fn watchdog() {
    let hang_ms = (HANG_SECONDS * 1000.0) as u64;
    let mut reported: u64 = 0;
    let mut reports = 0;
    loop {
        asterune_platform::thread::sleep(LOOK_EVERY);
        let since = BUSY_SINCE.load(Ordering::Relaxed);
        if reported != 0 && since != reported {
            crate::client::hang_ended(Duration::from_millis(now_ms().saturating_sub(reported)));
            reported = 0;
        }
        if !WATCHING.load(Ordering::Relaxed) || since == 0 || since == reported {
            continue;
        }
        if now_ms().saturating_sub(since) < hang_ms {
            continue;
        }
        if crate::client::hang(reports < REPORTS, sampler::sample) {
            reported = since;
            reports += 1;
        }
    }
}

fn symbolize(ips: &[usize]) -> Sample {
    let resolved: Vec<Vec<(String, Option<String>)>> =
        ips.iter().map(|&ip| crate::stack::here(&[ip])).collect();
    let named =
        |at: usize, test: &dyn Fn(&str) -> bool| resolved[at].iter().any(|(name, _)| test(name));
    let trampoline = (0..ips.len()).find(|&at| {
        named(at, &|name| {
            name.contains("__restore_rt") || name.contains("_sigtramp")
        })
    });
    let skip = match trampoline {
        Some(at) => at + 1,
        None => (0..ips.len())
            .take_while(|&at| {
                named(at, &|name| {
                    name.starts_with("backtrace::") || name.contains("hang::sampler")
                })
            })
            .count(),
    };
    Sample {
        backtrace: crate::crash::backtrace_lines(&crate::stack::text(
            resolved.into_iter().skip(skip).flatten(),
        )),
        stack: crate::stack::addresses_here(&ips[skip.min(ips.len())..]),
    }
}

pub(crate) struct Sample {
    pub backtrace: Vec<String>,
    pub stack: Vec<crate::schema::Address>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod sampler {
    use asterune_platform::time::{Duration, Instant};
    use std::ffi::{c_int, c_void};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const DEPTH: usize = 128;

    static MAIN: AtomicUsize = AtomicUsize::new(0);
    static FRAMES: [AtomicUsize; DEPTH] = [const { AtomicUsize::new(0) }; DEPTH];
    static TAKEN_DEPTH: AtomicUsize = AtomicUsize::new(0);
    static TAKEN: AtomicBool = AtomicBool::new(false);
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    #[cfg(target_os = "linux")]
    fn signal() -> c_int {
        libc::SIGRTMIN() + 6
    }

    #[cfg(target_os = "macos")]
    fn signal() -> c_int {
        libc::SIGUSR2
    }

    pub(super) fn note_main() {
        if MAIN.load(Ordering::Relaxed) == 0 {
            // Safety: no arguments; returns the calling thread's handle.
            MAIN.store(unsafe { libc::pthread_self() } as usize, Ordering::Relaxed);
        }
    }

    pub(super) fn install() {
        // Safety: plain libc calls on a zeroed, then filled-in, structure.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as *const () as libc::sighandler_t;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_ONSTACK;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(signal(), &action, std::ptr::null_mut()) == 0 {
                INSTALLED.store(true, Ordering::Relaxed);
            }
        }
    }

    #[cfg(target_os = "linux")]
    unsafe fn errno() -> *mut c_int {
        unsafe { libc::__errno_location() }
    }

    #[cfg(target_os = "macos")]
    unsafe fn errno() -> *mut c_int {
        unsafe { libc::__error() }
    }

    extern "C" fn on_signal(_signal: c_int, _info: *mut libc::siginfo_t, _context: *mut c_void) {
        // Safety: errno is this thread's; it is put back as it was.
        let saved = unsafe { *errno() };
        let mut depth = 0;
        // Safety: no other thread walks this stack, and the closure stores
        // into atomics only.
        unsafe {
            backtrace::trace_unsynchronized(|frame| {
                FRAMES[depth].store(frame.ip() as usize, Ordering::Relaxed);
                depth += 1;
                depth < DEPTH
            });
        }
        TAKEN_DEPTH.store(depth, Ordering::Relaxed);
        TAKEN.store(true, Ordering::Release);
        unsafe { *errno() = saved };
    }

    pub(super) fn sample() -> Option<super::Sample> {
        let main = MAIN.load(Ordering::Relaxed);
        if main == 0 || !INSTALLED.load(Ordering::Relaxed) {
            return None;
        }
        TAKEN.store(false, Ordering::Relaxed);
        // Safety: `main` is the live main thread's handle (it is hung, not
        // gone: the process would have ended with it).
        if unsafe { libc::pthread_kill(main as libc::pthread_t, signal()) } != 0 {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while !TAKEN.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                return None;
            }
            asterune_platform::thread::sleep(Duration::from_millis(2));
        }
        let ips: Vec<usize> = FRAMES[..TAKEN_DEPTH.load(Ordering::Relaxed)]
            .iter()
            .map(|frame| frame.load(Ordering::Relaxed))
            .collect();
        Some(super::symbolize(&ips))
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod sampler {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use windows_sys::Win32::System::Diagnostics::Debug::{
        CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind,
        UNW_FLAG_NHANDLER,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, GetCurrentThreadStackLimits, OpenThread, ResumeThread, SuspendThread,
        THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    const DEPTH: usize = 128;

    static MAIN: AtomicUsize = AtomicUsize::new(0);
    static LOW: AtomicUsize = AtomicUsize::new(0);
    static HIGH: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn note_main() {
        if MAIN.load(Ordering::Relaxed) != 0 {
            return;
        }
        // Safety: opens this thread's own handle, and reads its own stack's
        // limits into two locals.
        unsafe {
            let handle = OpenThread(
                THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION,
                0,
                GetCurrentThreadId(),
            );
            if handle.is_null() {
                return;
            }
            let (mut low, mut high) = (0usize, 0usize);
            GetCurrentThreadStackLimits(&mut low, &mut high);
            LOW.store(low, Ordering::Relaxed);
            HIGH.store(high, Ordering::Relaxed);
            MAIN.store(handle as usize, Ordering::Relaxed);
        }
    }

    pub(super) fn install() {}

    pub(super) fn sample() -> Option<super::Sample> {
        let main = MAIN.load(Ordering::Relaxed) as *mut c_void;
        let (low, high) = (LOW.load(Ordering::Relaxed), HIGH.load(Ordering::Relaxed));
        if main.is_null() || high <= low {
            return None;
        }
        let mut copy: Vec<u64> = vec![0; (high - low) / 8];
        let copy_low = copy.as_mut_ptr() as usize;
        let copy_high = copy_low + copy.len() * 8;
        // Safety: CONTEXT is plain data; zeroed, then filled in by Windows.
        let mut context: CONTEXT = unsafe { std::mem::zeroed() };
        context.ContextFlags = CONTEXT_FULL_AMD64;
        // Safety: `main` is the live main thread's handle. While it is
        // stopped only its registers are read and its stack copied, from
        // its stack pointer up to the top, which is committed memory.
        let copied = unsafe {
            if SuspendThread(main) == u32::MAX {
                return None;
            }
            let read = GetThreadContext(main, &mut context) != 0;
            let sp = context.Rsp as usize;
            let copied = read && sp >= low && sp < high && sp.is_multiple_of(8);
            if copied {
                std::ptr::copy_nonoverlapping(
                    sp as *const u8,
                    (copy_low + (sp - low)) as *mut u8,
                    high - sp,
                );
            }
            ResumeThread(main);
            copied
        };
        if !copied {
            return None;
        }
        let moved = |value: u64| {
            let value = value as usize;
            if (low..high).contains(&value) {
                (value - low + copy_low) as u64
            } else {
                value as u64
            }
        };
        let first = (context.Rsp as usize - low) / 8;
        for word in &mut copy[first..] {
            *word = moved(*word);
        }
        context.Rsp = moved(context.Rsp);
        context.Rbp = moved(context.Rbp);
        let mut ips = Vec::with_capacity(DEPTH);
        while ips.len() < DEPTH && context.Rip != 0 {
            let ip = context.Rip;
            ips.push(ip as usize);
            let mut image_base = 0u64;
            // Safety: looks up and unwinds one frame of this process's
            // code, reading the stack only through the copy.
            unsafe {
                let entry = RtlLookupFunctionEntry(ip, &mut image_base, std::ptr::null_mut());
                if entry.is_null() {
                    let sp = context.Rsp as usize;
                    if sp < copy_low || sp + 8 > copy_high {
                        break;
                    }
                    context.Rip = *(sp as *const u64);
                    context.Rsp += 8;
                } else {
                    let mut handler_data = std::ptr::null_mut();
                    let mut establisher = 0u64;
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        image_base,
                        ip,
                        entry,
                        &mut context,
                        &mut handler_data,
                        &mut establisher,
                        std::ptr::null_mut(),
                    );
                }
            }
            let sp = context.Rsp as usize;
            if sp < copy_low || sp >= copy_high {
                break;
            }
        }
        Some(super::symbolize(&ips))
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    all(windows, target_arch = "x86_64")
)))]
mod sampler {
    pub(super) fn note_main() {}

    pub(super) fn install() {}

    pub(super) fn sample() -> Option<super::Sample> {
        None
    }
}

#[cfg(all(
    test,
    any(
        target_os = "linux",
        target_os = "macos",
        all(windows, target_arch = "x86_64")
    )
))]
mod tests {
    use super::*;

    #[test]
    fn crash_capture_uses_main_thread_stack() {
        sampler::install();
        let (ready, wait) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let busy_thread = asterune_platform::thread::spawn(move || {
            sampler::note_main();
            ready.send(()).unwrap();
            spin_for_the_sampler(&stopping);
        });
        wait.recv().unwrap();
        asterune_platform::thread::sleep(Duration::from_millis(50));
        let sample = sampler::sample().expect("a stack");
        stop.store(true, Ordering::Relaxed);
        busy_thread.join().unwrap();
        let symbols = crate::stack::symbols().expect("a test binary has a build id");
        assert!(
            sample
                .stack
                .iter()
                .any(|frame| frame.module == symbols.module),
            "{:?}",
            sample.stack
        );
        let stack = sample.backtrace;
        assert!(
            stack
                .iter()
                .any(|frame| frame.contains("spin_for_the_sampler")),
            "{stack:#?}"
        );
        assert!(
            !stack[0].contains("trace_unsynchronized"),
            "the handler is left off: {stack:#?}"
        );
    }

    #[inline(never)]
    fn spin_for_the_sampler(stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            std::hint::spin_loop();
        }
    }
}
