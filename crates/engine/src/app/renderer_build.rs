#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(target_family = "wasm"))]
use anyhow::Result;

#[cfg(not(target_family = "wasm"))]
mod aside;
#[cfg(target_family = "wasm")]
mod page;

#[cfg(not(target_family = "wasm"))]
pub(crate) use aside::Building;
#[cfg(target_family = "wasm")]
pub(crate) use page::Building;

#[cfg(not(target_family = "wasm"))]
static LEFT_STANDING: AtomicBool = AtomicBool::new(false);

#[cfg(not(target_family = "wasm"))]
pub(crate) fn leave_standing<T>(renderer: T) {
    std::mem::forget(renderer);
    LEFT_STANDING.store(true, Ordering::Release);
}

#[cfg(not(target_family = "wasm"))]
pub fn finish_process(result: Result<()>) -> Result<()> {
    if !aside::under_way() && !LEFT_STANDING.load(Ordering::Acquire) {
        return result;
    }
    if let Err(error) = &result {
        eprintln!("Error: {error:?}");
    }
    end_now(i32::from(result.is_err()))
}

#[cfg(not(target_family = "wasm"))]
fn end_now(code: i32) -> ! {
    #[cfg(unix)]
    // SAFETY: ends the process; nothing of it is used after.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: the pseudo handle of this process is always valid.
        unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
        std::process::abort()
    }
    #[cfg(not(any(unix, windows)))]
    std::process::exit(code)
}

#[cfg(target_os = "windows")]
pub(crate) fn responsive<T>(build: impl FnOnce() -> T) -> T {
    use asterune_platform::time::{Duration, Instant};

    const LONGEST: Duration = Duration::from_secs(120);

    let started = Instant::now();
    crate::render::while_waiting(
        move || {
            handle_messages();
            if started.elapsed() < LONGEST {
                asterune_telemetry::busy();
            }
        },
        build,
    )
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn responsive<T>(build: impl FnOnce() -> T) -> T {
    build()
}

#[cfg(target_os = "windows")]
fn handle_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_QS_INPUT, PM_QS_POSTMESSAGE, PM_QS_SENDMESSAGE, PM_REMOVE,
        PeekMessageW, TranslateMessage,
    };

    let taken = PM_REMOVE | PM_QS_INPUT | PM_QS_POSTMESSAGE | PM_QS_SENDMESSAGE;
    // SAFETY: MSG is plain data that PeekMessageW fills in; each message is
    // dispatched on the thread it was taken on.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, taken) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_WNDPROC, HWND_MESSAGE, PostMessageW,
        SetWindowLongPtrW, WM_APP,
    };

    static HANDLED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    unsafe extern "system" fn count(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_APP {
            HANDLED.fetch_add(wparam, std::sync::atomic::Ordering::SeqCst);
            return 0;
        }
        // SAFETY: the arguments Windows called this procedure with.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    #[test]
    fn message_handler_drains_queue() {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a message-only window of a system class, used and destroyed
        // on this thread; `count` has a window procedure's signature.
        unsafe {
            let window = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!window.is_null());
            SetWindowLongPtrW(window, GWLP_WNDPROC, count as *const () as isize);
            PostMessageW(window, WM_APP, 1, 0);
            PostMessageW(window, WM_APP, 10, 0);
            super::handle_messages();
            DestroyWindow(window);
        }
        assert_eq!(HANDLED.load(std::sync::atomic::Ordering::SeqCst), 11);
    }
}
