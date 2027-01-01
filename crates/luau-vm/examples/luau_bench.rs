use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Case {
    file: String,
    name: String,
    best_ms: f64,
    median_ms: f64,
    runs: u32,
}

#[derive(Default, Serialize, Deserialize)]
struct Report {
    backend: String,
    opt: u8,
    cases: Vec<Case>,
    failures: BTreeMap<String, String>,
}

struct Options {
    backend: String,
    opt: u8,
    budget: f64,
    filter: Option<String>,
    case: Option<String>,
    json: Option<PathBuf>,
    compare: Option<PathBuf>,
    profile: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

fn options() -> Options {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut options = Options {
        backend: "vm".into(),
        opt: 1,
        budget: 0.4,
        filter: None,
        case: None,
        json: None,
        compare: None,
        profile: None,
        paths: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--backend" => options.backend = value(),
            "--opt" => options.opt = value().parse().expect("--opt N"),
            "--budget" => options.budget = value().parse().expect("--budget SECONDS"),
            "--filter" => options.filter = Some(value()),
            "--case" => options.case = Some(value()),
            "--json" => options.json = Some(value().into()),
            "--compare" => options.compare = Some(value().into()),
            "--profile" => options.profile = Some(value().into()),
            _ => options.paths.push(arg.into()),
        }
    }
    if options.paths.is_empty() {
        options.paths = vec![root.join("bench/upstream"), root.join("bench/language")];
    }
    options
}

fn collect(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for entry in entries {
            collect(&entry, out);
        }
    } else if matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("lua" | "luau")
    ) && path
        .file_name()
        .is_some_and(|name| name != "bench_support.lua")
    {
        out.push(path.to_path_buf());
    }
}

struct Job<'a> {
    source: &'a str,
    chunk: &'a str,
    support: &'a str,
    budget: f64,
    opt: u8,
}

type Sink = Rc<RefCell<Vec<(String, f64, f64, u32)>>>;

#[cfg(feature = "bench")]
mod upstream {
    use super::*;
    use mlua::chunk::Compiler;
    use mlua::{Lua, Value};

    pub fn run(job: &Job, jit: bool, sink: &Sink) -> Result<(), String> {
        let lua = Lua::new();
        lua.enable_jit(jit);
        lua.set_compiler(Compiler::new().set_optimization_level(job.opt));
        let fail = |error: mlua::Error| error.to_string();
        let gc = lua
            .create_function(|lua, opt: Option<String>| match opt.as_deref() {
                None | Some("collect") => {
                    lua.gc_collect()?;
                    Ok(0.0f64)
                }
                Some("count") => Ok(lua.used_memory() as f64 / 1024.0),
                _ => Ok(0.0f64),
            })
            .map_err(fail)?;
        lua.globals().set("collectgarbage", gc).map_err(fail)?;
        lua.sandbox(true).map_err(fail)?;
        let globals = lua.globals();
        let report_sink = sink.clone();
        let report = lua
            .create_function(
                move |_, (name, best, median, runs): (String, f64, f64, u32)| {
                    report_sink.borrow_mut().push((name, best, median, runs));
                    Ok(())
                },
            )
            .map_err(fail)?;
        globals.set("__bench_report", report).map_err(fail)?;
        globals.set("__bench_budget", job.budget).map_err(fail)?;
        let support: Value = lua
            .load(job.support)
            .set_name("=bench_support")
            .eval()
            .map_err(fail)?;
        let require = lua
            .create_function(move |_, name: String| {
                if name.contains("bench_support") {
                    Ok(support.clone())
                } else {
                    Err(mlua::Error::runtime(format!("module '{name}' not found")))
                }
            })
            .map_err(fail)?;
        globals.set("require", require).map_err(fail)?;
        lua.load(job.source)
            .set_name(format!("={}", job.chunk))
            .exec()
            .map_err(fail)
    }
}

fn run_ours(job: &Job, sink: &Sink) -> Result<(), String> {
    let compile = |source: &str| {
        if std::env::var_os("LUAU_BENCH_MLUA_COMPILER").is_some() {
            return mlua::chunk::Compiler::new()
                .set_optimization_level(job.opt)
                .compile(source)
                .map_err(|e| e.to_string());
        }
        let options = asterune_luau_vm::compiler::CompileOptions {
            optimization_level: job.opt,
            ..Default::default()
        };
        asterune_luau_vm::compiler::compile_checked(source.as_bytes(), &options)
            .map_err(|e| e.to_string())
    };
    let bytecode = compile(job.source)?;
    let support = compile(job.support)?;
    asterune_luau_vm::bench_backend::run(
        &bytecode,
        job.chunk,
        &support,
        job.budget,
        &mut |name, best, median, runs| {
            sink.borrow_mut()
                .push((name.to_owned(), best, median, runs))
        },
    )
}

fn pin_to_first_allowed() {
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) == 0
            && let Some(cpu) =
                (0..libc::CPU_SETSIZE as usize).find(|&cpu| libc::CPU_ISSET(cpu, &set))
        {
            libc::CPU_ZERO(&mut set);
            libc::CPU_SET(cpu, &mut set);
            libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &set);
        }
    }
}

mod sampler {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    const CAPACITY: usize = 1 << 20;
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static SAMPLES: [AtomicU64; CAPACITY] = [const { AtomicU64::new(0) }; CAPACITY];

    extern "C" fn on_signal(_: i32, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
        let context = unsafe { &*(context as *const libc::ucontext_t) };
        let rip = context.uc_mcontext.gregs[libc::REG_RIP as usize] as u64;
        let at = NEXT.fetch_add(1, Ordering::Relaxed);
        if at < CAPACITY {
            SAMPLES[at].store(rip, Ordering::Relaxed);
        }
    }

    pub fn start() {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
            let every = libc::timeval {
                tv_sec: 0,
                tv_usec: 500,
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
        for sample in &SAMPLES[..count] {
            out += &format!("{:x}\n", sample.load(Ordering::Relaxed));
        }
        std::fs::write(path, out).unwrap();
    }
}

fn main() {
    let options = options();
    pin_to_first_allowed();
    if options.profile.is_some() {
        sampler::start();
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut support = std::fs::read_to_string(root.join("bench/support.luau")).unwrap();
    if let Some(case) = &options.case {
        support = support.replace("local only = nil", &format!("local only = {case:?}"));
    }
    let mut files = Vec::new();
    for path in &options.paths {
        collect(path, &mut files);
    }
    let mut report = Report {
        backend: options.backend.clone(),
        opt: options.opt,
        ..Report::default()
    };
    let started = Instant::now();
    for file in &files {
        let name = file
            .strip_prefix(root)
            .unwrap_or(file)
            .to_string_lossy()
            .into_owned();
        if let Some(filter) = &options.filter
            && !name.contains(filter.as_str())
        {
            continue;
        }
        let source = std::fs::read_to_string(file).unwrap();
        let sink: Sink = Rc::default();
        let job = Job {
            source: &source,
            chunk: &name,
            support: &support,
            budget: options.budget,
            opt: options.opt,
        };
        let result = match options.backend.as_str() {
            "mlua" => upstream::run(&job, false, &sink),
            "mlua-jit" => upstream::run(&job, true, &sink),
            "vm" => run_ours(&job, &sink),
            other => panic!("unknown backend {other}"),
        };
        if let Err(error) = result {
            eprintln!("FAIL {name}: {}", error.lines().next().unwrap_or(""));
            report.failures.insert(name.clone(), error);
        }
        for (case, best, median, runs) in sink.borrow_mut().drain(..) {
            println!("{:<58} {:<44} {:>10.3} ms", name, case, best * 1e3);
            report.cases.push(Case {
                file: name.clone(),
                name: case,
                best_ms: best * 1e3,
                median_ms: median * 1e3,
                runs,
            });
        }
    }
    eprintln!(
        "{} cases, {} failed files, {:.1}s",
        report.cases.len(),
        report.failures.len(),
        started.elapsed().as_secs_f64()
    );
    if let Some(path) = &options.compare {
        compare(&report, path);
    }
    if let Some(path) = &options.json {
        std::fs::write(path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
    }
    if let Some(path) = &options.profile {
        sampler::finish(path);
    }
    asterune_luau_vm::bench_backend::print_steps();
}

fn compare(report: &Report, path: &Path) {
    let base: Report = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let base: BTreeMap<(String, String), f64> = base
        .cases
        .into_iter()
        .map(|case| ((case.file, case.name), case.best_ms))
        .collect();
    let mut log_sum = 0.0;
    let mut count = 0;
    println!("\n{:<58} {:<44} {:>9}", "file", "case", "speedup");
    for case in &report.cases {
        if let Some(before) = base.get(&(case.file.clone(), case.name.clone())) {
            let speedup = before / case.best_ms.max(1e-9);
            log_sum += speedup.ln();
            count += 1;
            println!("{:<58} {:<44} {:>8.2}x", case.file, case.name, speedup);
        }
    }
    if count > 0 {
        println!(
            "geomean speedup over {count} cases: {:.3}x",
            (log_sum / count as f64).exp()
        );
    }
}
