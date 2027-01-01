use winit::window::Window;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Progress {
    None,
    Indeterminate,
    Normal(f64),
    Error(f64),
}

impl Progress {
    pub(crate) fn parse(state: &str, fraction: Option<f64>) -> Self {
        let fraction = fraction
            .filter(|fraction| fraction.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        match state {
            "indeterminate" => Self::Indeterminate,
            "normal" => Self::Normal(fraction),
            "error" => Self::Error(fraction),
            _ => Self::None,
        }
    }
}

#[allow(unused_variables)]
pub(crate) fn show(window: &Window, app_id: &str, progress: Progress) {
    #[cfg(target_os = "windows")]
    windows::show(window, progress);
    #[cfg(target_os = "macos")]
    macos::show(window, progress);
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "android",
            target_family = "wasm"
        ))
    ))]
    unity::show(app_id, progress);
}

#[cfg(target_os = "windows")]
mod windows {

    use std::cell::OnceCell;
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows_sys::core::{GUID, HRESULT};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    use super::Progress;

    const CLSID_TASKBAR_LIST: GUID = GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
    const IID_ITASKBAR_LIST3: GUID = GUID::from_u128(0xea1afb91_9e28_4b86_90e9_9e9f8a5eefaf);

    const TBPF_NOPROGRESS: u32 = 0;
    const TBPF_INDETERMINATE: u32 = 1;
    const TBPF_NORMAL: u32 = 2;
    const TBPF_ERROR: u32 = 4;

    #[repr(C)]
    struct Vtable {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        hr_init: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        add_tab: usize,
        delete_tab: usize,
        activate_tab: usize,
        set_active_alt: usize,
        mark_fullscreen_window: usize,
        set_progress_value: unsafe extern "system" fn(*mut c_void, HWND, u64, u64) -> HRESULT,
        set_progress_state: unsafe extern "system" fn(*mut c_void, HWND, u32) -> HRESULT,
    }

    struct Taskbar {
        pointer: *mut c_void,
        apartment: bool,
    }

    impl Drop for Taskbar {
        fn drop(&mut self) {
            // SAFETY: the object and our COM initialization belong to this
            // thread, whose thread-local slot owns them until shutdown.
            unsafe {
                if !self.pointer.is_null() {
                    let vtable = &**(self.pointer as *const *const Vtable);
                    (vtable.release)(self.pointer);
                }
                if self.apartment {
                    CoUninitialize();
                }
            }
        }
    }

    thread_local! {
        static TASKBAR: OnceCell<Option<Taskbar>> = const { OnceCell::new() };
    }

    fn taskbar() -> Option<*mut c_void> {
        TASKBAR.with(|slot| {
            slot.get_or_init(|| {
                // SAFETY: COM is initialized on this thread. A different
                // apartment already installed by the shell is also usable;
                // only a successful initialization of ours is balanced.
                unsafe {
                    let mut taskbar = Taskbar {
                        pointer: std::ptr::null_mut(),
                        apartment: CoInitializeEx(
                            std::ptr::null(),
                            COINIT_APARTMENTTHREADED as u32,
                        ) >= 0,
                    };
                    let created = CoCreateInstance(
                        &CLSID_TASKBAR_LIST,
                        std::ptr::null_mut(),
                        CLSCTX_INPROC_SERVER,
                        &IID_ITASKBAR_LIST3,
                        &mut taskbar.pointer,
                    );
                    if created < 0 || taskbar.pointer.is_null() {
                        return None;
                    }
                    let vtable = &**(taskbar.pointer as *const *const Vtable);
                    ((vtable.hr_init)(taskbar.pointer) >= 0).then_some(taskbar)
                }
            })
            .as_ref()
            .map(|taskbar| taskbar.pointer)
        })
    }

    pub(super) fn show(window: &Window, progress: Progress) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as HWND;
        let Some(taskbar) = taskbar() else { return };
        // SAFETY: `taskbar` is a live ITaskbarList3 made on this thread, and
        // `hwnd` is the window winit keeps alive.
        unsafe {
            let vtable = &**(taskbar as *const *const Vtable);
            let (state, value) = match progress {
                Progress::None => (TBPF_NOPROGRESS, None),
                Progress::Indeterminate => (TBPF_INDETERMINATE, None),
                Progress::Normal(fraction) => (TBPF_NORMAL, Some(fraction)),
                Progress::Error(fraction) => (TBPF_ERROR, Some(fraction.max(0.01))),
            };
            (vtable.set_progress_state)(taskbar, hwnd, state);
            if let Some(fraction) = value {
                (vtable.set_progress_value)(taskbar, hwnd, (fraction * 1000.0) as u64, 1000);
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {

    use objc2_app_kit::NSApplication;
    use objc2_foundation::{MainThreadMarker, NSString};
    use winit::window::Window;

    use super::Progress;

    pub(super) fn show(_window: &Window, progress: Progress) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let label = match progress {
            Progress::None => None,
            Progress::Indeterminate => Some("…".to_owned()),
            Progress::Normal(fraction) => Some(format!("{}%", (fraction * 100.0).round() as u32)),
            Progress::Error(_) => Some("!".to_owned()),
        };
        // SAFETY: the application's Dock tile, read and set on the main thread.
        unsafe {
            let tile = NSApplication::sharedApplication(main).dockTile();
            tile.setBadgeLabel(label.map(|label| NSString::from_str(&label)).as_deref());
        }
    }
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_family = "wasm"
    ))
))]
mod unity {

    use asterune_platform::time::Duration;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::OnceLock;
    use std::sync::mpsc::{self, Receiver, Sender};

    use super::Progress;

    pub(super) fn show(app_id: &str, progress: Progress) {
        static SENDER: OnceLock<Option<Sender<(String, Progress)>>> = OnceLock::new();
        let sender = SENDER.get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            asterune_platform::thread::Builder::new()
                .name("taskbar-progress".into())
                .spawn(move || run(receiver))
                .ok()
                .map(|_| sender)
        });
        if let Some(sender) = sender {
            let _ = sender.send((app_id.to_owned(), progress));
        }
    }

    fn run(receiver: Receiver<(String, Progress)>) {
        let mut bus: Option<Bus> = None;
        while let Ok(mut latest) = receiver.recv() {
            while let Ok(newer) = receiver.try_recv() {
                latest = newer;
            }
            let (app_id, progress) = latest;
            if bus.is_none() {
                bus = Bus::connect();
            }
            let Some(connected) = bus.as_mut() else {
                continue;
            };
            if connected.update(&app_id, progress).is_err() {
                bus = None;
            }
        }
    }

    struct Bus {
        stream: UnixStream,
        serial: u32,
    }

    fn session_path() -> Option<String> {
        let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
        for entry in address.iter().flat_map(|address| address.split(';')) {
            let Some(rest) = entry.strip_prefix("unix:") else {
                continue;
            };
            for pair in rest.split(',') {
                if let Some(path) = pair.strip_prefix("path=") {
                    return Some(path.to_owned());
                }
                if let Some(name) = pair.strip_prefix("abstract=") {
                    return Some(format!("\0{name}"));
                }
            }
        }
        std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .map(|dir| format!("{dir}/bus"))
    }

    impl Bus {
        fn connect() -> Option<Self> {
            let path = session_path()?;
            let stream = if let Some(name) = path.strip_prefix('\0') {
                #[cfg(target_os = "linux")]
                {
                    use std::os::linux::net::SocketAddrExt;
                    let address = std::os::unix::net::SocketAddr::from_abstract_name(name).ok()?;
                    UnixStream::connect_addr(&address).ok()?
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = name;
                    return None;
                }
            } else {
                UnixStream::connect(&path).ok()?
            };
            stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .ok()?;
            let mut bus = Self { stream, serial: 0 };
            bus.authenticate().ok()?;
            bus.hello().ok()?;
            Some(bus)
        }

        fn authenticate(&mut self) -> std::io::Result<()> {
            // SAFETY: getuid cannot fail.
            let uid = unsafe { libc::getuid() }.to_string();
            let hex: String = uid.bytes().map(|byte| format!("{byte:02x}")).collect();
            self.stream.write_all(b"\0")?;
            self.stream
                .write_all(format!("AUTH EXTERNAL {hex}\r\n").as_bytes())?;
            let mut reply = Vec::new();
            let mut byte = [0u8; 1];
            while !reply.ends_with(b"\r\n") && reply.len() < 512 {
                self.stream.read_exact(&mut byte)?;
                reply.push(byte[0]);
            }
            if !reply.starts_with(b"OK ") {
                return Err(std::io::Error::other("the session bus refused us"));
            }
            self.stream.write_all(b"BEGIN\r\n")
        }

        fn hello(&mut self) -> std::io::Result<()> {
            let message = message(
                &mut self.serial,
                1,
                &[
                    (1, 'o', "/org/freedesktop/DBus"),
                    (2, 's', "org.freedesktop.DBus"),
                    (3, 's', "Hello"),
                    (6, 's', "org.freedesktop.DBus"),
                ],
                &[],
            );
            self.stream.write_all(&message)
        }

        fn update(&mut self, app_id: &str, progress: Progress) -> std::io::Result<()> {
            let (value, visible) = match progress {
                Progress::None => (0.0, false),
                Progress::Indeterminate => (0.02, true),
                Progress::Normal(fraction) | Progress::Error(fraction) => (fraction, true),
            };
            let urgent = matches!(progress, Progress::Error(_));
            let mut body = Writer::default();
            body.string(&format!("application://{app_id}.desktop"));
            body.array(8, |entries| {
                entries.align(8);
                entries.string("progress");
                entries.signature("d");
                entries.align(8);
                entries.buffer.extend_from_slice(&value.to_le_bytes());
                entries.align(8);
                entries.string("progress-visible");
                entries.signature("b");
                entries.u32(u32::from(visible));
                entries.align(8);
                entries.string("urgent");
                entries.signature("b");
                entries.u32(u32::from(urgent));
            });
            let message = message(
                &mut self.serial,
                4,
                &[
                    (1, 'o', "/com/asterune/Taskbar"),
                    (2, 's', "com.canonical.Unity.LauncherEntry"),
                    (3, 's', "Update"),
                    (8, 'g', "sa{sv}"),
                ],
                &body.buffer,
            );
            self.stream.write_all(&message)?;
            self.drain();
            Ok(())
        }

        fn drain(&mut self) {
            let _ = self.stream.set_nonblocking(true);
            let mut scratch = [0u8; 4096];
            while matches!(self.stream.read(&mut scratch), Ok(read) if read > 0) {}
            let _ = self.stream.set_nonblocking(false);
        }
    }

    /// D-Bus's wire format, little-endian, as far as these messages need.
    #[derive(Default)]
    struct Writer {
        buffer: Vec<u8>,
    }

    impl Writer {
        fn align(&mut self, to: usize) {
            while !self.buffer.len().is_multiple_of(to) {
                self.buffer.push(0);
            }
        }

        fn u32(&mut self, value: u32) {
            self.align(4);
            self.buffer.extend_from_slice(&value.to_le_bytes());
        }

        fn string(&mut self, text: &str) {
            self.u32(text.len() as u32);
            self.buffer.extend_from_slice(text.as_bytes());
            self.buffer.push(0);
        }

        fn signature(&mut self, text: &str) {
            self.buffer.push(text.len() as u8);
            self.buffer.extend_from_slice(text.as_bytes());
            self.buffer.push(0);
        }

        fn array(&mut self, element: usize, fill: impl FnOnce(&mut Self)) {
            self.u32(0);
            let length_at = self.buffer.len() - 4;
            self.align(element);
            let start = self.buffer.len();
            fill(self);
            let length = (self.buffer.len() - start) as u32;
            self.buffer[length_at..length_at + 4].copy_from_slice(&length.to_le_bytes());
        }
    }

    fn message(serial: &mut u32, kind: u8, fields: &[(u8, char, &str)], body: &[u8]) -> Vec<u8> {
        *serial += 1;
        let mut writer = Writer::default();
        writer.buffer.extend_from_slice(&[b'l', kind, 1, 1]);
        writer.u32(body.len() as u32);
        writer.u32(*serial);
        writer.array(8, |fields_out| {
            for (code, kind, value) in fields {
                fields_out.align(8);
                fields_out.buffer.push(*code);
                fields_out.signature(&kind.to_string());
                match kind {
                    'g' => fields_out.signature(value),
                    _ => fields_out.string(value),
                }
            }
        });
        writer.align(8);
        writer.buffer.extend_from_slice(body);
        writer.buffer
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn signal_matches_dbus_layout() {
            let mut serial = 0;
            let message = message(&mut serial, 4, &[(3, 's', "Update")], &[]);
            assert_eq!(&message[..4], &[b'l', 4, 1, 1]);
            assert_eq!(u32::from_le_bytes(message[8..12].try_into().unwrap()), 1);
            let fields = u32::from_le_bytes(message[12..16].try_into().unwrap());
            assert_eq!(fields, 1 + 3 + 4 + 7);
            assert_eq!(message.len() % 8, 0);
        }
    }
}
