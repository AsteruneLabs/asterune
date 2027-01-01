use std::path::PathBuf;

use crate::{i18n, settings};

pub use asterune_update::client::studio::project_key;

pub mod history;
pub mod lock;
pub mod recovery;
pub mod watch;

pub fn crash_note() -> String {
    i18n::tr!("session.messages.crash_note")
}

thread_local! {
    static PINNED: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn pin_state_for_test(directory: Option<PathBuf>) {
    PINNED.with(|pinned| *pinned.borrow_mut() = directory);
}

pub fn state_directory() -> Option<PathBuf> {
    if let Some(pinned) = PINNED.with(|pinned| pinned.borrow().clone()) {
        return Some(pinned);
    }
    if let Some(directory) = asterune_env::STUDIO_STATE_DIR.os() {
        let directory = PathBuf::from(directory);
        return (!directory.as_os_str().is_empty()).then_some(directory);
    }
    if cfg!(any(test, feature = "test-support")) {
        return None;
    }
    Some(settings::location()?.parent()?.join("studio"))
}

pub fn locks_directory() -> Option<PathBuf> {
    if PINNED.with(|pinned| pinned.borrow().is_some()) || cfg!(any(test, feature = "test-support"))
    {
        return Some(state_directory()?.join("locks"));
    }
    asterune_update::client::studio::locks_directory()
}

pub fn now_seconds() -> u64 {
    asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

pub fn process_alive(pid: u32) -> bool {
    if pid == asterune_platform::process_id() {
        return true;
    }
    #[cfg(unix)]
    {
        // Safety: signal 0 only asks whether the process exists.
        let answer = unsafe { libc::kill(pid as libc::pid_t, 0) };
        answer == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE,
        };
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // Safety: the handle is checked, read once and closed.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
            let mut code = 0u32;
            let read = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            read != 0 && code == STILL_ACTIVE as u32
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_key_is_stable_and_readable() {
        let root = asterune_testkit::scratch("session-key");
        let key = project_key(&root);
        assert_eq!(key, project_key(&root.join(".")));
        assert!(key.starts_with("session-key-"), "{key}");
        assert_ne!(key, project_key(&root.join("other")));
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn process_liveness_tracks_exit() {
        let mut child = std::process::Command::new("sort")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("sort starts");
        assert!(process_alive(child.id()));
        drop(child.stdin.take());
        child.wait().unwrap();
        // The child's handle is still held here: an exited process must not count.
        assert!(!process_alive(child.id()));
    }
}
