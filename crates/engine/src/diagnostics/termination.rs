use std::sync::atomic::{AtomicI32, Ordering};

static REQUESTED: AtomicI32 = AtomicI32::new(0);

pub fn requested() -> Option<i32> {
    match REQUESTED.load(Ordering::Relaxed) {
        0 => None,
        signal => Some(signal),
    }
}

pub fn describe(signal: i32) -> &'static str {
    #[cfg(unix)]
    {
        match signal {
            libc::SIGTERM => "SIGTERM (asked to stop)",
            libc::SIGHUP => "SIGHUP (the terminal or program that started it went away)",
            libc::SIGINT => "SIGINT (interrupted)",
            _ => "a signal to stop",
        }
    }
    #[cfg(windows)]
    {
        windows::describe(signal)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = signal;
        "a request to stop"
    }
}

pub fn install() {
    #[cfg(all(unix, desktop))]
    unix::install();
    #[cfg(windows)]
    windows::install();
}

#[cfg(all(unix, desktop))]
mod unix {
    use std::ffi::c_int;
    use std::sync::Once;
    use std::sync::atomic::Ordering;

    use super::REQUESTED;

    const SIGNALS: [c_int; 3] = [libc::SIGTERM, libc::SIGHUP, libc::SIGINT];

    pub(super) fn install() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            for signal in SIGNALS {
                // Safety: a plain handler on a zeroed, then filled-in,
                // structure; the handler only touches an atomic and resets
                // and raises the signal, all async-signal-safe.
                unsafe {
                    let mut action: libc::sigaction = std::mem::zeroed();
                    action.sa_sigaction = on_signal as *const () as libc::sighandler_t;
                    libc::sigemptyset(&mut action.sa_mask);
                    action.sa_flags = libc::SA_RESTART;
                    libc::sigaction(signal, &action, std::ptr::null_mut());
                }
            }
        });
    }

    extern "C" fn on_signal(signal: c_int) {
        if REQUESTED
            .compare_exchange(0, signal, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            // Safety: `signal` and `raise` are async-signal-safe.
            unsafe {
                libc::signal(signal, libc::SIG_DFL);
                libc::raise(signal);
            }
        }
    }
}

#[cfg(windows)]
mod windows {
    use asterune_platform::time::Duration;
    use std::sync::Once;
    use std::sync::atomic::Ordering;

    use windows_sys::Win32::Foundation::{FALSE, TRUE};
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
        SetConsoleCtrlHandler,
    };
    use windows_sys::core::BOOL;

    use super::REQUESTED;

    pub(super) fn install() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // Safety: registers a handler that only touches an atomic and
            // sleeps.
            unsafe { SetConsoleCtrlHandler(Some(on_event), TRUE) };
        });
    }

    pub(super) fn describe(signal: i32) -> &'static str {
        match signal.wrapping_sub(1) as u32 {
            CTRL_C_EVENT => "Ctrl+C (interrupted)",
            CTRL_BREAK_EVENT => "Ctrl+Break (interrupted)",
            CTRL_CLOSE_EVENT => "its console window closing",
            CTRL_LOGOFF_EVENT => "the user signing out",
            CTRL_SHUTDOWN_EVENT => "Windows shutting down",
            _ => "a request to stop",
        }
    }

    pub(super) unsafe extern "system" fn on_event(event: u32) -> BOOL {
        if REQUESTED
            .compare_exchange(0, event as i32 + 1, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            return FALSE;
        }
        if matches!(
            event,
            CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT
        ) {
            asterune_platform::thread::sleep(Duration::from_secs(5));
        }
        TRUE
    }

    #[cfg(test)]
    mod tests {
        use windows_sys::Win32::Foundation::{FALSE, TRUE};
        use windows_sys::Win32::System::Console::CTRL_BREAK_EVENT;

        #[test]
        fn first_console_break_requests_shutdown() {
            // Safety: the handler is a plain function; called as Windows would.
            assert_eq!(
                unsafe { super::on_event(CTRL_BREAK_EVENT) },
                TRUE,
                "handled"
            );
            let signal = super::super::requested().expect("asked to stop");
            assert_eq!(super::describe(signal), "Ctrl+Break (interrupted)");
            assert_eq!(
                unsafe { super::on_event(CTRL_BREAK_EVENT) },
                FALSE,
                "a second ends it"
            );
        }
    }
}

#[cfg(all(test, unix, desktop))]
mod tests {
    #[test]
    fn first_stop_signal_requests_shutdown() {
        super::install();
        // Safety: raising a signal this process now handles.
        unsafe {
            libc::raise(libc::SIGHUP);
        }
        assert_eq!(super::requested(), Some(libc::SIGHUP));
        assert!(super::describe(libc::SIGHUP).starts_with("SIGHUP"));
    }
}
