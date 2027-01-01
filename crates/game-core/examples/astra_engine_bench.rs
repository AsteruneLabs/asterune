use std::collections::BTreeMap;

use asterune_game_core::WorldRef;
use asterune_game_core::schedule::{Frame, Role, run_frame};
use asterune_game_core::scripting::HeadlessHost;
use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel, set_script_stdio_echo};
use asterune_game_core::world::{SimulationAuthority, World};

const BENCH: &str = include_str!("astra_engine_bench.astra");

fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|arg| arg != name).nth(1)
}

fn main() {
    let json = arg("--json");
    let only = arg("--only").unwrap_or_default();
    let repeat: u32 = arg("--repeat").map_or(1, |n| n.parse().expect("--repeat N"));
    let profile = arg("--profile");
    set_script_stdio_echo(false);
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_with_body(7, "bench", glam::Vec3::ZERO)
        .expect("the body scene");
    let host = ScriptHost::new(world, "AstraEngineBench").expect("script host");
    host.set_instruction_budget(u64::MAX);
    host.set_time_limit(None);
    let source = BENCH
        .replace("local ONLY = \"\"", &format!("local ONLY = {only:?}"))
        .replace("local REPEAT = 1", &format!("local REPEAT = {repeat}"));
    let loader = format!(
        "local m = Instance.new('ModuleScript'); m.Source = [=====[{source}]=====]; m.Parent = game:GetService('World'); require(m)()"
    );
    if profile.is_some() {
        sampler::start();
    }
    host.run(&loader, "astra-engine-bench")
        .expect("bench script");
    let mut results = BTreeMap::new();
    let mut done = false;
    for _ in 0..600 {
        for log in host.drain_logs() {
            if log.level == ScriptLogLevel::Error {
                panic!("{}", log.message);
            }
            if log.message.starts_with("BENCH-DONE") {
                done = true;
            } else if let Some(line) = log.message.strip_prefix("BENCH ") {
                let (name, value) = line.rsplit_once(' ').unwrap();
                let ns: f64 = value.trim().parse().unwrap();
                println!("{:<36} {ns:>9.2} ns/op", name.trim());
                results.insert(name.trim().to_owned(), ns);
            }
        }
        if done {
            break;
        }
        let dt = 1.0 / 60.0;
        let mut frame =
            Frame::new(dt, Role::Server).with_world_step(dt, SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(&host), &mut frame);
    }
    assert!(done, "the bench script did not finish");
    if let Some(path) = profile {
        sampler::finish(std::path::Path::new(&path));
    }
    if let Some(path) = json {
        std::fs::write(path, serde_json::to_string_pretty(&results).unwrap()).unwrap();
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod sampler {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    const DEPTH: usize = 48;
    const CAPACITY: usize = 1 << 16;
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static STACK_LO: AtomicU64 = AtomicU64::new(0);
    static STACK_HI: AtomicU64 = AtomicU64::new(0);
    static THREAD: AtomicU64 = AtomicU64::new(0);
    static SAMPLES: [[AtomicU64; DEPTH]; CAPACITY] =
        [const { [const { AtomicU64::new(0) }; DEPTH] }; CAPACITY];

    extern "C" fn on_signal(_: i32, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
        // the profiling timer may land on any thread: keep the measured one's
        if unsafe { libc::gettid() } as u64 != THREAD.load(Ordering::Relaxed) {
            return;
        }
        let context = unsafe { &*(context as *const libc::ucontext_t) };
        let at = NEXT.fetch_add(1, Ordering::Relaxed);
        if at >= CAPACITY {
            return;
        }
        let row = &SAMPLES[at];
        row[0].store(
            context.uc_mcontext.gregs[libc::REG_RIP as usize] as u64,
            Ordering::Relaxed,
        );
        let (lo, hi) = (
            STACK_LO.load(Ordering::Relaxed),
            STACK_HI.load(Ordering::Relaxed),
        );
        let mut fp = context.uc_mcontext.gregs[libc::REG_RBP as usize] as u64;
        for slot in row.iter().skip(1) {
            if fp < lo || fp + 16 > hi || !fp.is_multiple_of(8) {
                break;
            }
            let ret = unsafe { *((fp + 8) as *const u64) };
            let next = unsafe { *(fp as *const u64) };
            slot.store(ret, Ordering::Relaxed);
            if next <= fp {
                break;
            }
            fp = next;
        }
    }

    pub fn start() {
        unsafe {
            let mut attr: libc::pthread_attr_t = std::mem::zeroed();
            libc::pthread_getattr_np(libc::pthread_self(), &mut attr);
            let (mut base, mut size) = (std::ptr::null_mut(), 0usize);
            libc::pthread_attr_getstack(&attr, &mut base, &mut size);
            libc::pthread_attr_destroy(&mut attr);
            STACK_LO.store(base as u64, Ordering::Relaxed);
            STACK_HI.store(base as u64 + size as u64, Ordering::Relaxed);
            THREAD.store(libc::gettid() as u64, Ordering::Relaxed);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
            let every = libc::timeval {
                tv_sec: 0,
                tv_usec: 250,
            };
            let timer = libc::itimerval {
                it_interval: every,
                it_value: every,
            };
            libc::setitimer(libc::ITIMER_PROF, &timer, std::ptr::null_mut());
        }
    }

    pub fn finish(path: &std::path::Path) {
        unsafe {
            let off: libc::itimerval = std::mem::zeroed();
            libc::setitimer(libc::ITIMER_PROF, &off, std::ptr::null_mut());
        }
        let count = NEXT.load(Ordering::Relaxed).min(CAPACITY);
        let mut out = String::new();
        for line in std::fs::read_to_string("/proc/self/maps").unwrap().lines() {
            out += &format!("map {line}\n");
        }
        for row in &SAMPLES[..count] {
            let frames: Vec<String> = row
                .iter()
                .map(|v| v.load(Ordering::Relaxed))
                .take_while(|&v| v != 0)
                .map(|v| format!("{v:x}"))
                .collect();
            out += &frames.join(" ");
            out += "\n";
        }
        std::fs::write(path, out).unwrap();
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
mod sampler {
    pub fn start() {
        panic!("--profile samples on Linux x86-64 only");
    }
    pub fn finish(_: &std::path::Path) {}
}
