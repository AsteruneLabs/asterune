#![cfg_attr(not(desktop), allow(dead_code))]

use std::ffi::OsString;
use std::path::PathBuf;

#[cfg(all(unix, desktop))]
pub(super) use unix::install;
#[cfg(windows)]
pub(super) use windows::install;

pub(super) struct Prepared {
    pub(super) report: PathBuf,
    pub(super) header: String,
    pub(super) dialog: Option<Vec<(&'static str, OsString)>>,
}

#[cfg(not(any(all(unix, desktop), windows)))]
pub(super) fn install(_prepared: Prepared) {}

#[cfg(any(all(unix, desktop), windows))]
struct Latest<T>(std::sync::atomic::AtomicPtr<T>);

#[cfg(any(all(unix, desktop), windows))]
impl<T: Sync> Latest<T> {
    const fn new() -> Self {
        Self(std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()))
    }

    fn set(&self, value: T) -> bool {
        let value = Box::into_raw(Box::new(value));
        self.0
            .swap(value, std::sync::atomic::Ordering::AcqRel)
            .is_null()
    }

    fn get(&self) -> Option<&'static T> {
        // SAFETY: null, or a box `set` leaked: valid and shared for good.
        unsafe { self.0.load(std::sync::atomic::Ordering::Acquire).as_ref() }
    }
}

#[cfg(all(unix, desktop))]
pub(super) fn describe_signal(signal: i32) -> &'static str {
    match signal {
        libc::SIGSEGV => "SIGSEGV (invalid memory access)",
        libc::SIGBUS => "SIGBUS (invalid memory access)",
        libc::SIGILL => "SIGILL (illegal instruction)",
        libc::SIGFPE => "SIGFPE (arithmetic fault)",
        libc::SIGABRT => "SIGABRT (aborted: out of memory, or a failed internal check)",
        _ => "a fatal signal",
    }
}

#[cfg(all(unix, desktop))]
mod unix {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::{Latest, Prepared, describe_signal};

    const SIGNALS: [c_int; 5] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
    ];

    struct Ready {
        report: CString,
        header: Vec<u8>,
        dialog: Option<Spawn>,
    }

    struct Spawn {
        executable: CString,
        _strings: Vec<CString>,
        argv: Vec<*const c_char>,
        envp: Vec<*const c_char>,
    }

    // The pointers point into `_strings` and `executable`, which live (unmoved,
    // unchanged) as long as the process does.
    unsafe impl Send for Spawn {}
    unsafe impl Sync for Spawn {}

    static READY: Latest<Ready> = Latest::new();
    static PREVIOUS: OnceLock<Vec<(c_int, libc::sigaction)>> = OnceLock::new();
    static HANDLING: AtomicBool = AtomicBool::new(false);
    static FRAMES: [AtomicUsize; DEPTH] = [const { AtomicUsize::new(0) }; DEPTH];
    const DEPTH: usize = 128;

    fn c_string(bytes: &[u8]) -> Option<CString> {
        CString::new(bytes.to_vec()).ok()
    }

    fn spawn(prepared: &Prepared) -> Option<Spawn> {
        let extra = prepared.dialog.as_ref()?;
        let executable = c_string(std::env::current_exe().ok()?.as_os_str().as_bytes())?;
        let mut strings = vec![executable.clone()];
        let mut environment: Vec<CString> = std::env::vars_os()
            .filter(|(name, _)| !extra.iter().any(|(extra, _)| name == *extra))
            .filter_map(|(name, value)| {
                let mut entry = name.as_bytes().to_vec();
                entry.push(b'=');
                entry.extend_from_slice(value.as_bytes());
                c_string(&entry)
            })
            .collect();
        for (name, value) in extra {
            let mut entry = name.as_bytes().to_vec();
            entry.push(b'=');
            entry.extend_from_slice(value.as_bytes());
            environment.push(c_string(&entry)?);
        }
        let argv = vec![strings[0].as_ptr(), std::ptr::null()];
        let mut envp: Vec<*const c_char> = environment.iter().map(|entry| entry.as_ptr()).collect();
        envp.push(std::ptr::null());
        strings.extend(environment);
        Some(Spawn {
            executable,
            _strings: strings,
            argv,
            envp,
        })
    }

    pub(in super::super) fn install(prepared: Prepared) {
        let Some(report) = c_string(prepared.report.as_os_str().as_bytes()) else {
            return;
        };
        let ready = Ready {
            report,
            header: prepared.header.clone().into_bytes(),
            dialog: spawn(&prepared),
        };
        if !READY.set(ready) {
            return;
        }
        // Binds libgcc's lazy symbols now: doing it in the handler saves the
        // AVX-512 registers too, which overflows the signal stack.
        backtrace::trace(|_| true);
        let mut previous = Vec::new();
        for signal in SIGNALS {
            // Safety: plain libc calls on zeroed, then filled-in, structures.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_signal as *const () as libc::sighandler_t;
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut action.sa_mask);
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, &action, &mut old) == 0 {
                    previous.push((signal, old));
                }
            }
        }
        let _ = PREVIOUS.set(previous);
    }

    fn write_all(fd: c_int, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            // Safety: `bytes` is a live slice; `write` is async-signal-safe.
            let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
            if written <= 0 {
                return;
            }
            bytes = &bytes[written as usize..];
        }
    }

    fn hex(value: usize, buffer: &mut [u8; 18]) -> &[u8] {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        buffer[0] = b'0';
        buffer[1] = b'x';
        for (index, slot) in buffer[2..].iter_mut().enumerate() {
            let shift = (15 - index) * 4;
            *slot = DIGITS[(value >> shift) & 0xf];
        }
        &buffer[..]
    }

    extern "C" fn on_signal(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
        let first = !HANDLING.swap(true, Ordering::SeqCst);
        if first && let Some(ready) = READY.get() {
            record(ready, signal, info, context);
            if let Some(dialog) = &ready.dialog {
                // Safety: `fork` and `execve` are async-signal-safe, and the
                // child does nothing else before it replaces itself.
                unsafe {
                    if libc::fork() == 0 {
                        libc::setsid();
                        libc::execve(
                            dialog.executable.as_ptr(),
                            dialog.argv.as_ptr(),
                            dialog.envp.as_ptr(),
                        );
                        libc::_exit(127);
                    }
                }
            }
        }
        // Safety: restores the action this one replaced (or the default).
        unsafe {
            let restored = PREVIOUS
                .get()
                .and_then(|previous| previous.iter().find(|(which, _)| *which == signal))
                .map(|(_, action)| libc::sigaction(signal, action, std::ptr::null_mut()) == 0)
                .unwrap_or(false);
            if !restored {
                libc::signal(signal, libc::SIG_DFL);
            }
            if info.is_null() || (*info).si_code <= 0 {
                libc::raise(signal);
            }
        }
    }

    fn record(ready: &Ready, signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
        // Safety: async-signal-safe calls on a path made before the crash.
        let fd = unsafe {
            libc::open(
                ready.report.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
                0o644,
            )
        };
        let what = describe_signal(signal).as_bytes();
        if fd >= 0 {
            write_all(fd, &ready.header);
            write_all(fd, b"\n\nnative crash: ");
            write_all(fd, what);
            #[cfg(target_os = "linux")]
            if !info.is_null() && matches!(signal, libc::SIGSEGV | libc::SIGBUS) {
                let mut buffer = [0u8; 18];
                // Safety: `info` came from the kernel for a fault signal.
                let address = unsafe { (*info).si_addr() } as usize;
                write_all(fd, b" at address ");
                write_all(fd, hex(address, &mut buffer));
            }
            write_all(fd, b"\n");
            in_child(fd, fault_pc(context), write_stack);
            write_images(fd);
            // Safety: closes the descriptor opened above.
            unsafe {
                libc::close(fd);
            }
        }
        write_all(2, b"engine: native crash: ");
        write_all(2, what);
        write_all(2, b"; the report was written to ");
        write_all(2, ready.report.as_bytes());
        write_all(2, b"\n");
        let _ = info;
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn fault_pc(context: *mut c_void) -> Option<usize> {
        let context = context.cast::<libc::ucontext_t>();
        // Safety: an SA_SIGINFO handler's third argument is its ucontext_t.
        (!context.is_null())
            .then(|| unsafe { (*context).uc_mcontext.gregs[libc::REG_RIP as usize] as usize })
    }

    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    fn fault_pc(context: *mut c_void) -> Option<usize> {
        let context = context.cast::<libc::ucontext_t>();
        // Safety: an SA_SIGINFO handler's third argument is its ucontext_t.
        (!context.is_null()).then(|| unsafe { (*context).uc_mcontext.pc as usize })
    }

    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    fn fault_pc(context: *mut c_void) -> Option<usize> {
        let context = context.cast::<libc::ucontext_t>();
        // Safety: an SA_SIGINFO handler's third argument is its ucontext_t,
        // whose machine context the kernel filled in.
        unsafe {
            (!context.is_null() && !(*context).uc_mcontext.is_null())
                .then(|| (*(*context).uc_mcontext).__ss.__rip as usize)
        }
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn fault_pc(context: *mut c_void) -> Option<usize> {
        let context = context.cast::<libc::ucontext_t>();
        // Safety: an SA_SIGINFO handler's third argument is its ucontext_t,
        // whose machine context the kernel filled in.
        unsafe {
            (!context.is_null() && !(*context).uc_mcontext.is_null())
                .then(|| (*(*context).uc_mcontext).__ss.__pc as usize)
        }
    }

    #[cfg(not(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
    )))]
    fn fault_pc(_context: *mut c_void) -> Option<usize> {
        None
    }

    fn write_frame(fd: c_int, ip: usize) {
        let mut line = *b"frame 0x0000000000000000\n";
        let mut buffer = [0u8; 18];
        line[6..24].copy_from_slice(hex(ip, &mut buffer));
        write_all(fd, &line);
    }

    const WALK_MS: i64 = 2_000;

    fn in_child(fd: c_int, pc: Option<usize>, walk: fn(c_int, Option<usize>)) {
        // Written first: a walk that fails must not lose it.
        if let Some(pc) = pc {
            write_frame(fd, pc);
        }
        // Safety: async-signal-safe calls. The child, this thread alone,
        // takes no signal of its own (a fault ends it, dumping no core) and
        // ends without running anything of the process's.
        unsafe {
            let child = libc::fork();
            if child == 0 {
                for signal in SIGNALS {
                    libc::signal(signal, libc::SIG_DFL);
                }
                let none = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                libc::setrlimit(libc::RLIMIT_CORE, &none);
                walk(fd, pc);
                libc::_exit(0);
            }
            if child < 0 {
                return;
            }
            let mut status = 0;
            let tick = libc::timespec {
                tv_sec: 0,
                tv_nsec: 10_000_000,
            };
            for _ in 0..WALK_MS / 10 {
                if libc::waitpid(child, &mut status, libc::WNOHANG) != 0 {
                    return;
                }
                libc::nanosleep(&tick, std::ptr::null_mut());
            }
            libc::kill(child, libc::SIGKILL);
            libc::waitpid(child, &mut status, 0);
        }
    }

    fn write_stack(fd: c_int, pc: Option<usize>) {
        let mut depth = 0;
        let mut below_fault = false;
        // Safety: this thread's own stack, walked once (the first crash
        // only); the closure only stores into atomics and writes to `fd`.
        unsafe {
            backtrace::trace_unsynchronized(|frame| {
                let ip = frame.ip() as usize;
                if below_fault {
                    // One at a time: a walk cut short keeps what it found.
                    write_frame(fd, ip);
                } else {
                    FRAMES[depth].store(ip, Ordering::Relaxed);
                    below_fault = pc == Some(ip);
                }
                depth += 1;
                depth < DEPTH
            });
        }
        if !below_fault {
            for frame in &FRAMES[..depth] {
                write_frame(fd, frame.load(Ordering::Relaxed));
            }
        }
    }

    #[cfg(target_os = "linux")]
    const MAPS_BUDGET: usize = 256 * 1024;

    #[cfg(target_os = "linux")]
    fn wanted_mapping(line: &[u8]) -> bool {
        let mut fields = line
            .split(|&byte| byte == b' ')
            .filter(|field| !field.is_empty());
        let (Some(_range), Some(perms), Some(offset), Some(path)) =
            (fields.next(), fields.next(), fields.next(), fields.nth(2))
        else {
            return false;
        };
        let first = perms.starts_with(b"r-")
            && perms.get(3) == Some(&b'p')
            && offset.iter().all(|&digit| digit == b'0');
        path.starts_with(b"/") && (perms.get(2) == Some(&b'x') || first)
    }

    #[cfg(target_os = "linux")]
    fn write_images(fd: c_int) {
        write_all(fd, b"maps:\n");
        // Safety: `open`, `read` and `close` are async-signal-safe.
        unsafe {
            let maps = libc::open(
                c"/proc/self/maps".as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC,
            );
            if maps < 0 {
                return;
            }
            let mut buffer = [0u8; 512];
            let mut line = [0u8; 512];
            let mut length = 0;
            let mut written = 0;
            'read: loop {
                let read = libc::read(maps, buffer.as_mut_ptr().cast(), buffer.len());
                if read <= 0 {
                    break;
                }
                for &byte in &buffer[..read as usize] {
                    if byte != b'\n' {
                        if length < line.len() {
                            line[length] = byte;
                        }
                        length = length.saturating_add(1);
                        continue;
                    }
                    if length < line.len() && wanted_mapping(&line[..length]) {
                        line[length] = b'\n';
                        write_all(fd, &line[..=length]);
                        written += length + 1;
                        if written >= MAPS_BUDGET {
                            break 'read;
                        }
                    }
                    length = 0;
                }
            }
            libc::close(maps);
        }
    }

    #[cfg(target_os = "macos")]
    fn write_images(fd: c_int) {
        unsafe extern "C" {
            fn _dyld_image_count() -> u32;
            fn _dyld_get_image_header(index: u32) -> *const c_void;
            fn _dyld_get_image_name(index: u32) -> *const c_char;
        }
        let mut buffer = [0u8; 18];
        // Safety: dyld's image list is read without locks; each name is a
        // NUL-terminated string dyld keeps for the image's life.
        unsafe {
            for index in 0.._dyld_image_count() {
                let header = _dyld_get_image_header(index);
                let name = _dyld_get_image_name(index);
                if header.is_null() || name.is_null() {
                    continue;
                }
                write_all(fd, b"image ");
                write_all(fd, hex(header as usize, &mut buffer));
                write_all(fd, b" ");
                write_all(fd, std::ffi::CStr::from_ptr(name).to_bytes());
                write_all(fd, b"\n");
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn write_images(_fd: c_int) {}

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;

        #[test]
        fn hex_is_fixed_width() {
            let mut buffer = [0u8; 18];
            assert_eq!(super::hex(0xdead_beef, &mut buffer), b"0x00000000deadbeef");
        }

        #[test]
        fn stack_walk_fault_terminates_only_child() {
            use std::os::fd::AsRawFd;
            fn faults(fd: std::ffi::c_int, _pc: Option<usize>) {
                // Safety: none; it is the fault this test is about.
                unsafe { std::ptr::without_provenance_mut::<u8>(16).write_volatile(1) };
                super::write_frame(fd, 2);
            }
            let path = asterune_testkit::scratch("native-walk").join("walk.log");
            let file = asterune_platform::fs::File::create(&path).unwrap();
            super::in_child(file.as_raw_fd(), Some(1), faults);
            super::write_frame(file.as_raw_fd(), 3);
            assert_eq!(
                asterune_platform::fs::read_to_string(&path).unwrap(),
                "frame 0x0000000000000001\nframe 0x0000000000000003\n"
            );
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn report_keeps_only_mappings_used_by_frames() {
            let wanted = |line: &str| super::wanted_mapping(line.as_bytes());
            assert!(wanted("55d0-55d1 r--p 00000000 103:02 7 /usr/bin/studio"));
            assert!(wanted("55d1-55e1 r-xp 00001000 103:02 7 /usr/bin/studio"));
            assert!(wanted(
                "7f00-7f01 r-xp 00002000 103:02 9 /a path/with spaces.so"
            ));
            assert!(!wanted("55e1-55f1 r--p 00011000 103:02 7 /usr/bin/studio"));
            assert!(!wanted("7f10-7f20 rw-s 00000000 00:05 3 /dev/nvidia0"));
            assert!(!wanted(
                "7f30-7f40 r--s 00000000 103:02 5 /home/a/geometry.bin"
            ));
            assert!(!wanted("7f20-7f30 rw-p 00000000 00:00 0 "));
            assert!(!wanted("7ffd-7ffe r-xp 00000000 00:00 0 [vdso]"));
        }

        const CHILD: asterune_env::Var = asterune_env::TEST_NATIVE_CRASH_REPORT;

        /// A real segfault, in a copy of this test run as a child process:
        /// its report reads back into a backtrace that names where it was.
        #[test]
        fn segfault_report_includes_backtrace() {
            if let Some(report) = CHILD.os() {
                super::install(super::super::Prepared {
                    report: PathBuf::from(report),
                    header: "Asterune Studio 0.0.0\nengine 0.0.0 (test)\ntelemetry s1 editor debug"
                        .to_owned(),
                    dialog: None,
                });
                fault_here();
                unreachable!("the write faults");
            }
            let report = asterune_testkit::scratch("native-crash").join("crash-native.log");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "diagnostics::native::unix::tests::segfault_report_includes_backtrace",
                ])
                .env(CHILD.name(), &report)
                .stderr(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(!status.success());
            let text = asterune_platform::fs::read_to_string(&report).expect("a report");
            assert!(text.contains("native crash: SIGSEGV"), "{text}");
            let modules = if cfg!(target_os = "macos") {
                "\nimage 0x"
            } else {
                "\nmaps:\n"
            };
            assert!(text.contains(modules), "{text}");
            let mut parsed = asterune_telemetry::crash::parse(
                "crash-native.log",
                &text,
                "install",
                &asterune_telemetry::schema::System::default(),
            )
            .expect("a crash");
            parsed.read_native_stack(true);
            let backtrace = &parsed.crash.backtrace;
            assert!(
                backtrace
                    .iter()
                    .take(5)
                    .any(|frame| frame.contains("fault_here")),
                "{backtrace:#?}\n{text}"
            );
            assert!(
                backtrace
                    .iter()
                    .any(|frame| frame.contains("segfault_report_includes_backtrace")),
                "{backtrace:#?}\n{text}"
            );
            let mut other = asterune_telemetry::crash::parse(
                "crash-native.log",
                &text,
                "install",
                &asterune_telemetry::schema::System::default(),
            )
            .unwrap();
            other.read_native_stack(false);
            assert!(
                other.crash.backtrace[0].contains(" +0x"),
                "{:#?}",
                other.crash.backtrace
            );
        }

        #[inline(never)]
        fn fault_here() {
            // Safety: none; it faults on purpose (not null, which a debug
            // build checks for before writing).
            unsafe { std::ptr::without_provenance_mut::<u8>(16).write_volatile(1) };
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    use super::{Latest, Prepared};

    type Filter = unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
    }

    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    const DEPTH: usize = 128;

    static READY: Latest<Prepared> = Latest::new();
    static HANDLING: AtomicBool = AtomicBool::new(false);

    pub(in super::super) fn install(prepared: Prepared) {
        if !READY.set(prepared) {
            return;
        }
        // Safety: installs a filter function with the signature Windows calls.
        unsafe {
            SetUnhandledExceptionFilter(Some(on_exception));
        }
    }

    fn describe(code: i32) -> &'static str {
        match code as u32 {
            0xC000_0005 => "an access violation",
            0xC000_00FD => "a stack overflow",
            0xC000_001D | 0xC000_0096 => "an illegal instruction",
            0xC000_0094 => "an integer division by zero",
            0xC000_0409 => "a fail-fast exit (a failed internal check, or an abort)",
            0x8000_0003 => "a breakpoint",
            _ => "an unhandled exception",
        }
    }

    /// Runs on the faulting thread, outside any signal restrictions; then
    /// Windows' own error reporting ends the process.
    unsafe extern "system" fn on_exception(info: *const EXCEPTION_POINTERS) -> i32 {
        if !HANDLING.swap(true, Ordering::SeqCst)
            && let Some(ready) = READY.get()
        {
            // Safety: Windows passes the exception's record, live while the
            // filter runs.
            let record = unsafe { info.as_ref().and_then(|info| info.ExceptionRecord.as_ref()) };
            let what = record.map_or("an unhandled exception", |record| {
                describe(record.ExceptionCode)
            });
            let at = record.map(|record| record.ExceptionAddress as usize);
            let header = format!("{}\n\nnative crash: {what}\n", ready.header);
            let _ = asterune_platform::fs::write(&ready.report, &header);
            eprintln!(
                "engine: native crash; the report was written to {}",
                ready.report.display()
            );
            if let (Some(extra), Ok(executable)) = (&ready.dialog, std::env::current_exe()) {
                let _ = std::process::Command::new(executable)
                    .envs(extra.iter().map(|(name, value)| (*name, value)))
                    .spawn();
            }
            let stack = stack(at);
            if let Ok(mut report) = asterune_platform::fs::OpenOptions::new()
                .append(true)
                .open(&ready.report)
            {
                let _ = std::io::Write::write_all(&mut report, stack.as_bytes());
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    fn stack(at: Option<usize>) -> String {
        let mut ips = Vec::with_capacity(DEPTH);
        // Safety: this thread's own stack, walked once (the first crash only).
        unsafe {
            backtrace::trace_unsynchronized(|frame| {
                ips.push(frame.ip() as usize);
                ips.len() < DEPTH
            });
        }
        let frames = match (at.and_then(|at| ips.iter().position(|&ip| ip == at)), at) {
            (Some(index), _) => ips.split_off(index),
            (None, Some(at)) => std::iter::once(at).chain(ips).collect(),
            (None, None) => ips,
        };
        let mut text = String::new();
        let mut images: Vec<(usize, String)> = Vec::new();
        for &ip in &frames {
            text.push_str(&format!("frame {ip:#018x}\n"));
            if let Some(image) = module_of(ip)
                && !images.contains(&image)
            {
                images.push(image);
            }
        }
        for (base, path) in images {
            text.push_str(&format!("image {base:#018x} {path}\n"));
        }
        text
    }

    fn module_of(ip: usize) -> Option<(usize, String)> {
        let mut module = std::ptr::null_mut();
        // Safety: finds the module an address is in without holding it, and
        // reads its file name into a local buffer.
        unsafe {
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                ip as *const u16,
                &mut module,
            ) == 0
            {
                return None;
            }
            let mut name = [0u16; 1024];
            let length = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
            Some((module as usize, String::from_utf16_lossy(&name[..length])))
        }
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;

        const CHILD: asterune_env::Var = asterune_env::TEST_NATIVE_CRASH_REPORT;

        #[test]
        fn access_violation_report_includes_backtrace() {
            if let Some(report) = CHILD.os() {
                super::install(super::super::Prepared {
                    report: PathBuf::from(report),
                    header: "Asterune Studio 0.0.0\nengine 0.0.0 (test)\ntelemetry s1 editor debug"
                        .to_owned(),
                    dialog: None,
                });
                fault_here();
                unreachable!("the write faults");
            }
            let report = asterune_testkit::scratch("native-crash-windows").join("crash-native.log");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "diagnostics::native::windows::tests::access_violation_report_includes_backtrace",
                ])
                .env(CHILD.name(), &report)
                .stderr(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(0xC000_0005_u32 as i32));
            let text = asterune_platform::fs::read_to_string(&report).expect("a report");
            assert!(text.contains("native crash: an access violation"), "{text}");
            assert!(text.contains("\nimage 0x"), "{text}");
            let mut parsed = asterune_telemetry::crash::parse(
                "crash-native.log",
                &text,
                "install",
                &asterune_telemetry::schema::System::default(),
            )
            .expect("a crash");
            parsed.read_native_stack(true);
            let backtrace = &parsed.crash.backtrace;
            assert!(
                backtrace
                    .iter()
                    .take(5)
                    .any(|frame| frame.contains("fault_here")),
                "{backtrace:#?}"
            );
            assert!(
                backtrace
                    .iter()
                    .any(|frame| frame.contains("access_violation_report_includes_backtrace")),
                "{backtrace:#?}"
            );
        }

        #[inline(never)]
        fn fault_here() {
            // Safety: none; it faults on purpose (not null, which a debug
            // build checks for before writing).
            unsafe { std::ptr::without_provenance_mut::<u8>(16).write_volatile(1) };
        }
    }
}
