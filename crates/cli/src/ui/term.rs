use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
    In,
}

pub fn is_terminal(stream: Stream) -> bool {
    match stream {
        Stream::Out => std::io::stdout().is_terminal(),
        Stream::Err => std::io::stderr().is_terminal(),
        Stream::In => std::io::stdin().is_terminal(),
    }
}

pub fn width(stream: Stream) -> Option<usize> {
    sys::width(stream).or_else(|| {
        std::env::var("COLUMNS")
            .ok()
            .and_then(|columns| columns.trim().parse().ok())
            .filter(|columns: &usize| *columns > 0)
    })
}

pub fn enable_ansi() -> bool {
    sys::enable_ansi()
}

static CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);
static HOLDING: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

pub fn hide_cursor() {
    if !CURSOR_HIDDEN.swap(true, Ordering::SeqCst) {
        sys::write_err(b"\x1b[?25l");
    }
}

pub fn show_cursor() {
    if CURSOR_HIDDEN.swap(false, Ordering::SeqCst) {
        sys::write_err(b"\x1b[?25h");
    }
}

pub fn install_restore_on_interrupt() {
    sys::install_handler();
}

pub struct HoldInterrupts(());

impl HoldInterrupts {
    pub fn start() -> HoldInterrupts {
        INTERRUPTED.store(false, Ordering::SeqCst);
        HOLDING.store(true, Ordering::SeqCst);
        HoldInterrupts(())
    }

    pub fn interrupted(&self) -> bool {
        INTERRUPTED.load(Ordering::SeqCst)
    }
}

impl Drop for HoldInterrupts {
    fn drop(&mut self) {
        HOLDING.store(false, Ordering::SeqCst);
    }
}

pub struct RawMode {
    #[cfg_attr(not(any(unix, windows)), allow(dead_code))]
    saved: sys::Saved,
}

impl RawMode {
    pub fn enter(signals: bool) -> Option<RawMode> {
        sys::enter_raw(signals).map(|saved| RawMode { saved })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        sys::leave_raw(&self.saved);
    }
}

#[cfg(unix)]
mod sys {
    use super::{CURSOR_HIDDEN, HOLDING, INTERRUPTED, Stream};
    use std::sync::atomic::{AtomicBool, Ordering};

    pub type Saved = libc::termios;

    static RAW: AtomicBool = AtomicBool::new(false);
    static mut HANDLER_SAVED: Option<libc::termios> = None;

    pub fn width(stream: Stream) -> Option<usize> {
        let fd = match stream {
            Stream::Out => libc::STDOUT_FILENO,
            Stream::Err => libc::STDERR_FILENO,
            Stream::In => libc::STDIN_FILENO,
        };
        // SAFETY: TIOCGWINSZ fills a winsize we own.
        let mut size: libc::winsize = unsafe { std::mem::zeroed() };
        let ok = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut size) } == 0;
        (ok && size.ws_col > 0).then_some(usize::from(size.ws_col))
    }

    pub fn enable_ansi() -> bool {
        true
    }

    pub fn write_err(bytes: &[u8]) {
        // SAFETY: write(2) on stderr from a buffer we own; async-signal-safe.
        unsafe {
            libc::write(libc::STDERR_FILENO, bytes.as_ptr().cast(), bytes.len());
        }
    }

    extern "C" fn on_signal(signal: libc::c_int) {
        if signal == libc::SIGINT && HOLDING.load(Ordering::SeqCst) {
            INTERRUPTED.store(true, Ordering::SeqCst);
            return;
        }
        if CURSOR_HIDDEN.load(Ordering::SeqCst) {
            write_err(b"\r\x1b[2K\x1b[?25h");
        }
        if RAW.load(Ordering::SeqCst) {
            // SAFETY: tcsetattr(3) is async-signal-safe; the copy was made
            // before raw mode began and is not written while it lasts.
            unsafe {
                if let Some(saved) = &*std::ptr::addr_of!(HANDLER_SAVED) {
                    libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, saved);
                }
            }
        }
        // SAFETY: back to the default action, then the same signal again,
        // so the program ends as the signal says (and its parent sees it).
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    pub fn install_handler() {
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: a handler that only touches atomics and async-signal-safe
            // calls.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
                libc::sigemptyset(&mut action.sa_mask);
                action.sa_flags = libc::SA_RESTART;
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
    }

    pub fn enter_raw(signals: bool) -> Option<Saved> {
        // SAFETY: tcgetattr/tcsetattr on stdin with termios values we own.
        unsafe {
            let mut saved: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut saved) != 0 {
                return None;
            }
            let mut raw = saved;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO);
            if !signals {
                raw.c_lflag &= !libc::ISIG;
            }
            raw.c_iflag &= !(libc::IXON | libc::ICRNL);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            HANDLER_SAVED = Some(saved);
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) != 0 {
                return None;
            }
            RAW.store(true, Ordering::SeqCst);
            Some(saved)
        }
    }

    pub fn leave_raw(saved: &Saved) {
        RAW.store(false, Ordering::SeqCst);
        // SAFETY: as above.
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, saved);
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::{CURSOR_HIDDEN, HOLDING, INTERRUPTED, Stream};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use windows_sys::Win32::System::Console::{
        CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
        ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
        GetConsoleScreenBufferInfo, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetConsoleCtrlHandler, SetConsoleMode, SetConsoleOutputCP,
    };

    pub type Saved = u32;

    static RAW: AtomicBool = AtomicBool::new(false);
    static SAVED_MODE: AtomicU32 = AtomicU32::new(0);

    fn handle(stream: Stream) -> windows_sys::Win32::Foundation::HANDLE {
        // SAFETY: GetStdHandle takes a constant and returns a handle or null.
        unsafe {
            GetStdHandle(match stream {
                Stream::Out => STD_OUTPUT_HANDLE,
                Stream::Err => STD_ERROR_HANDLE,
                Stream::In => STD_INPUT_HANDLE,
            })
        }
    }

    pub fn width(stream: Stream) -> Option<usize> {
        // SAFETY: fills a CONSOLE_SCREEN_BUFFER_INFO we own.
        unsafe {
            let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
            if GetConsoleScreenBufferInfo(handle(stream), &mut info) == 0 {
                return None;
            }
            let columns = i32::from(info.srWindow.Right) - i32::from(info.srWindow.Left) + 1;
            usize::try_from(columns).ok().filter(|columns| *columns > 0)
        }
    }

    pub fn enable_ansi() -> bool {
        // SAFETY: console mode calls on our own standard handles.
        unsafe {
            SetConsoleOutputCP(65001);
            let mut any = false;
            for stream in [Stream::Out, Stream::Err] {
                let handle = handle(stream);
                let mut mode = 0;
                if GetConsoleMode(handle, &mut mode) != 0
                    && SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
                {
                    any = true;
                }
            }
            any
        }
    }

    pub fn write_err(bytes: &[u8]) {
        use std::io::Write;
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(bytes);
        let _ = stderr.flush();
    }

    unsafe extern "system" fn on_control(_kind: u32) -> windows_sys::core::BOOL {
        if HOLDING.load(Ordering::SeqCst) {
            INTERRUPTED.store(true, Ordering::SeqCst);
            return 1;
        }
        if CURSOR_HIDDEN.load(Ordering::SeqCst) {
            write_err(b"\r\x1b[2K\x1b[?25h");
        }
        if RAW.load(Ordering::SeqCst) {
            // SAFETY: restoring our own console's input mode.
            unsafe {
                SetConsoleMode(handle(Stream::In), SAVED_MODE.load(Ordering::SeqCst));
            }
        }
        0
    }

    pub fn install_handler() {
        // SAFETY: registers a handler that lives for the whole program.
        unsafe {
            SetConsoleCtrlHandler(Some(on_control), 1);
        }
    }

    pub fn enter_raw(signals: bool) -> Option<Saved> {
        // SAFETY: console mode calls on our own standard input.
        unsafe {
            let input = handle(Stream::In);
            let mut mode = 0;
            if GetConsoleMode(input, &mut mode) == 0 {
                return None;
            }
            let mut raw =
                (mode & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT;
            if !signals {
                raw &= !ENABLE_PROCESSED_INPUT;
            }
            SAVED_MODE.store(mode, Ordering::SeqCst);
            if SetConsoleMode(input, raw) == 0 {
                return None;
            }
            RAW.store(true, Ordering::SeqCst);
            Some(mode)
        }
    }

    pub fn leave_raw(saved: &Saved) {
        RAW.store(false, Ordering::SeqCst);
        // SAFETY: as above.
        unsafe {
            SetConsoleMode(handle(Stream::In), *saved);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    use super::Stream;

    pub type Saved = ();

    pub fn width(_: Stream) -> Option<usize> {
        None
    }
    pub fn enable_ansi() -> bool {
        true
    }
    pub fn write_err(bytes: &[u8]) {
        use std::io::Write;
        let _ = std::io::stderr().write_all(bytes);
    }
    pub fn install_handler() {}
    pub fn enter_raw(_: bool) -> Option<Saved> {
        None
    }
    pub fn leave_raw(_: &Saved) {}
}
