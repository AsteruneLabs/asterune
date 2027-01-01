use std::path::PathBuf;

use glam::Vec2;

use super::{WorldEdit, WorldError, WorldRead};
use crate::instance::{ClassId, InstanceId};
use crate::providers::files::{FileInfo, FileLocation, FileRoot, OpenMode};
use crate::providers::system::{HardwareInfo, PickRequest, PowerInfo, ProcessRequest};
use crate::world::{MonitorInfo, PickedFile, SystemResult, WindowEvent, WindowRequest, World};

super::engine_enum::engine_enum! {
    WindowMode = "WindowMode", crate::enums::WINDOW_MODES {
        Windowed = 0,
        Borderless = 1,
        Fullscreen = 2,
        ExclusiveFullscreen = 3,
    }
}

super::engine_enum::engine_enum! {
    Platform = "Platform", crate::enums::PLATFORMS {
        Windows = 0,
        MacOS = 1,
        Linux = 2,
        Android = 3,
        IOS = 4,
        Web = 5,
    }
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOS
        } else if cfg!(target_os = "android") {
            Self::Android
        } else if cfg!(target_os = "ios") {
            Self::IOS
        } else if cfg!(target_arch = "wasm32") {
            Self::Web
        } else {
            Self::Linux
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SystemCallId(pub u64);

impl PartialEq<u64> for SystemCallId {
    fn eq(&self, other: &u64) -> bool {
        self.0 == *other
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SocketId(pub u64);

impl PartialEq<u64> for SocketId {
    fn eq(&self, other: &u64) -> bool {
        self.0 == *other
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileHandleId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileWatchId(pub u64);

fn service(world: &World, id: InstanceId, class: ClassId) -> Result<(), WorldError> {
    match world.node(id) {
        Some(node) if node.class == class => Ok(()),
        _ => Err(super::component_view::wrong(world, id, class.name())),
    }
}

fn service_id(world: &World, class: ClassId) -> Result<InstanceId, WorldError> {
    world
        .data_model
        .get_service(class)
        .ok_or_else(|| WorldError::Refused {
            operation: class.name(),
            reason: format!("the place has no {}", class.name()),
        })
}

#[derive(Clone, Copy)]
pub struct WindowRef<'w> {
    world: &'w World,
}

impl<'w> WindowRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        service(world, id, ClassId::Window)?;
        Ok(Self { world })
    }

    fn state(&self) -> &'w crate::world::WindowState {
        self.world.window_state()
    }

    pub fn title(&self) -> String {
        self.state().title.clone()
    }
    pub fn icon(&self) -> Option<String> {
        self.state().icon.clone()
    }
    pub fn mode(&self) -> WindowMode {
        self.state().mode
    }
    pub fn size(&self) -> Vec2 {
        let [width, height] = self.state().size;
        Vec2::new(width as f32, height as f32)
    }
    pub fn position(&self) -> Option<Vec2> {
        self.state()
            .position
            .map(|[x, y]| Vec2::new(x as f32, y as f32))
    }
    pub fn min_size(&self) -> Option<Vec2> {
        self.state()
            .min_size
            .map(|[width, height]| Vec2::new(width as f32, height as f32))
    }
    pub fn resizable(&self) -> bool {
        self.state().resizable
    }
    pub fn maximized(&self) -> bool {
        self.state().maximized
    }
    pub fn minimized(&self) -> bool {
        self.state().minimized
    }
    pub fn focused(&self) -> bool {
        self.state().focused
    }
    pub fn monitor(&self) -> Option<String> {
        self.state().monitor.clone()
    }
    pub fn content_scale(&self) -> f64 {
        self.state().content_scale
    }
    pub fn shown(&self) -> bool {
        self.state().attached
    }
    pub fn monitors(&self) -> Vec<MonitorInfo> {
        self.state().monitors.clone()
    }
}

pub struct WindowMut<'w> {
    world: &'w mut World,
    #[allow(dead_code)]
    id: InstanceId,
}

impl<'w> WindowMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn request(&mut self, request: WindowRequest) -> Result<(), WorldError> {
        self.world.request_window(request);
        Ok(())
    }

    pub fn read(&self) -> WindowRef<'_> {
        WindowRef { world: self.world }
    }

    pub fn hold_close(&mut self, held: bool) {
        self.world.hold_window_close(held);
    }

    pub fn keep_open(&mut self) {
        self.world.close_request_answered();
    }

    pub fn capture(&mut self, max_size: Option<u32>) -> Result<SystemCallId, WorldError> {
        self.world.capture_window(max_size).map(SystemCallId)
    }
}

fn whole(value: Vec2, what: &'static str) -> Result<[u32; 2], WorldError> {
    if !(value.x.is_finite() && value.y.is_finite() && value.x >= 1.0 && value.y >= 1.0) {
        return Err(WorldError::Invalid {
            property: what,
            reason: "takes a size of at least 1 by 1".into(),
        });
    }
    Ok([value.x.round() as u32, value.y.round() as u32])
}

#[asterune_macros::api(class = "Window", family = "window.state", read = WindowRef)]
impl WindowMut<'_> {
    /// The window's title.
    #[api(property = "Title", get = title, changed)]
    pub fn set_title(&mut self, title: String) -> Result<(), WorldError> {
        self.request(WindowRequest::Title(title))
    }

    /// Windowed, borderless (a window the size of its monitor), the
    /// platform's fullscreen, or exclusive fullscreen.
    #[api(property = "WindowMode", get = mode, ty = "Enum.WindowMode", changed)]
    pub fn set_mode(&mut self, mode: crate::world_api::WindowMode) -> Result<(), WorldError> {
        self.request(WindowRequest::Mode(mode))
    }

    /// The inside of the window, in logical pixels. A script's size is
    /// applied once; the window manager may then change it.
    #[api(property = "Size", get = size, changed)]
    pub fn set_size(&mut self, size: glam::Vec2) -> Result<(), WorldError> {
        let size = whole(size, "Size")?;
        self.request(WindowRequest::Size(size))
    }

    /// Where the window's corner is on the desktop, in physical pixels.
    /// `nil` on Wayland, where the compositor places windows (setting it
    /// does nothing there).
    #[api(property = "Position", get = position, ty = "Vector2?", changed)]
    pub fn set_position(&mut self, position: Option<glam::Vec2>) -> Result<(), WorldError> {
        let Some(position) = position else {
            return Ok(());
        };
        if !(position.x.is_finite() && position.y.is_finite()) {
            return Err(WorldError::Invalid {
                property: "Position",
                reason: "takes a finite position".into(),
            });
        }
        self.request(WindowRequest::Position([
            position.x.round() as i32,
            position.y.round() as i32,
        ]))
    }

    /// The smallest the player may make the window; `nil` for no limit.
    #[api(property = "MinSize", get = min_size, ty = "Vector2?", changed)]
    pub fn set_min_size(&mut self, size: Option<glam::Vec2>) -> Result<(), WorldError> {
        let size = size.map(|size| whole(size, "MinSize")).transpose()?;
        self.request(WindowRequest::MinSize(size))
    }

    /// Whether the player may resize the window.
    #[api(property = "Resizable", get = resizable, changed)]
    pub fn set_resizable(&mut self, resizable: bool) -> Result<(), WorldError> {
        self.request(WindowRequest::Resizable(resizable))
    }

    /// Whether the window fills its monitor's work area.
    #[api(property = "Maximized", get = maximized, changed)]
    pub fn set_maximized(&mut self, maximized: bool) -> Result<(), WorldError> {
        self.request(WindowRequest::Maximized(maximized))
    }

    /// Whether the window is minimized (setting it minimizes or restores).
    #[api(property = "Minimized", get = minimized, changed)]
    pub fn set_minimized(&mut self, minimized: bool) -> Result<(), WorldError> {
        self.request(WindowRequest::Minimized(minimized))
    }
}

#[asterune_macros::api(class = "Window", family = "window.status", read = WindowRef)]
impl WindowRef<'_> {
    /// Whether the window has the keyboard.
    #[api(property = "Focused", read_only)]
    pub fn focused_property(&self) -> bool {
        self.focused()
    }

    /// The name of the monitor the window is on.
    #[api(property = "Monitor", read_only, ty = "string?")]
    pub fn monitor_property(&self) -> Option<String> {
        self.monitor()
    }

    /// Physical pixels per logical pixel on the window's monitor.
    #[api(property = "ContentScale", read_only)]
    pub fn content_scale_property(&self) -> f64 {
        self.content_scale()
    }

    /// Whether a window is shown at all (false on a server, or headless).
    #[api(property = "Shown", read_only)]
    pub fn shown_property(&self) -> bool {
        self.shown()
    }
}

#[asterune_macros::api(class = "Window", family = "window.actions", read = WindowRef)]
impl WindowMut<'_> {
    /// Flashes the window's taskbar entry (or bounces its dock icon) until
    /// the player looks.
    #[api(method = "RequestAttention", parallel = "SerialOnly")]
    pub fn request_attention(&mut self) -> Result<(), WorldError> {
        self.request(WindowRequest::RequestAttention)
    }

    /// The window's picture (its title bar and taskbar entry): an image
    /// asset, or `nil` for the game's own icon.
    #[api(
        method = "SetIcon",
        args = "image",
        arg_types = "string?",
        parallel = "SerialOnly"
    )]
    pub fn set_icon(&mut self, image: Option<String>) -> Result<(), WorldError> {
        self.request(WindowRequest::Icon(image))
    }

    /// Draws the pointer as an image asset with its hot spot in pixels
    /// (`nil` gives back the system's arrow).
    #[api(
        method = "SetCursorImage",
        args = "image, hotspot",
        arg_types = "string?, Vector2?",
        parallel = "SerialOnly"
    )]
    pub fn set_cursor_image(
        &mut self,
        image: Option<String>,
        hotspot: Option<glam::Vec2>,
    ) -> Result<(), WorldError> {
        let hotspot = hotspot.unwrap_or(Vec2::ZERO).max(Vec2::ZERO);
        self.request(WindowRequest::CursorImage(
            image.map(|image| (image, [hotspot.x as u32, hotspot.y as u32])),
        ))
    }
}

#[asterune_macros::api(class = "Window", family = "window.signals", read = WindowRef)]
impl WindowRef<'_> {
    /// The window's inside changed size (logical pixels).
    #[api(event = "Resized", args = "size", arg_types = "Vector2")]
    pub fn resized(event: &crate::world::WindowEvent) -> Option<(glam::Vec2,)> {
        match event {
            WindowEvent::Resized([width, height]) => {
                Some((Vec2::new(*width as f32, *height as f32),))
            }
            _ => None,
        }
    }

    /// The window gained or lost the keyboard.
    #[api(event = "FocusChanged", args = "focused", arg_types = "boolean")]
    pub fn focus_changed(event: &crate::world::WindowEvent) -> Option<(bool,)> {
        match event {
            WindowEvent::FocusChanged(focused) => Some((*focused,)),
            _ => None,
        }
    }

    /// The window moved to another monitor.
    #[api(event = "MonitorChanged", args = "monitor", arg_types = "string?")]
    pub fn monitor_changed(event: &crate::world::WindowEvent) -> Option<(Option<String>,)> {
        match event {
            WindowEvent::MonitorChanged(monitor) => Some((monitor.clone(),)),
            _ => None,
        }
    }

    /// The player asked to close the window. While a script listens, the
    /// window stays open until `OS:Quit()`; a handler that errors or
    /// runs longer than 5 seconds does not keep it open.
    #[api(event = "CloseRequested", args = "", arg_types = "")]
    pub fn close_requested(event: &crate::world::WindowEvent) -> Option<()> {
        matches!(event, WindowEvent::CloseRequested).then_some(())
    }
}

impl<'w> WorldRead<'w> {
    pub fn window(&self) -> Option<WindowRef<'w>> {
        let id = self.world.data_model.get_service(ClassId::Window)?;
        WindowRef::of(self.world, id).ok()
    }

    pub fn window_events_since(&self, cursor: u64) -> (Vec<WindowEvent>, u64) {
        let log = self.world.window_events();
        (log.since(cursor).cloned().collect(), log.end())
    }

    pub fn system_results_since(&self, cursor: u64) -> (Vec<SystemResult>, u64) {
        let log = self.world.system_results();
        (log.since(cursor).cloned().collect(), log.end())
    }

    pub fn file_changes_since(&self, cursor: u64) -> (Vec<crate::world::FileChange>, u64) {
        let log = self.world.file_changes();
        (log.since(cursor).cloned().collect(), log.end())
    }

    pub fn platform_events_since(
        &self,
        cursor: u64,
    ) -> (Vec<crate::providers::platform::PlatformEvent>, u64) {
        let log = self.world.platform_events();
        (log.since(cursor).cloned().collect(), log.end())
    }

    pub fn socket_events_since(&self, cursor: u64) -> (Vec<crate::world::SocketEvent>, u64) {
        let log = self.world.socket_events();
        (log.since(cursor).cloned().collect(), log.end())
    }
}

impl WorldEdit<'_> {
    pub fn window(&mut self) -> Result<WindowMut<'_>, WorldError> {
        let id = service_id(self.world, ClassId::Window)?;
        Ok(WindowMut::unchecked(self.world, id))
    }

    pub fn files(&mut self) -> FilesMut<'_> {
        FilesMut { world: self.world }
    }

    pub fn os(&mut self) -> OsMut<'_> {
        OsMut { world: self.world }
    }

    pub fn sockets(&mut self) -> SocketsMut<'_> {
        SocketsMut { world: self.world }
    }

    pub fn platform(&mut self) -> GamePlatformMut<'_> {
        GamePlatformMut { world: self.world }
    }
}

pub struct GamePlatformMut<'w> {
    world: &'w mut World,
}

impl GamePlatformMut<'_> {
    pub fn name(&self) -> Option<String> {
        self.world.platform_name()
    }

    pub fn user(&self) -> Option<crate::providers::platform::PlatformUser> {
        self.world.platform_user()
    }

    pub fn unlock_achievement(&mut self, id: &str) -> Result<bool, WorldError> {
        self.world.unlock_achievement(id)
    }

    pub fn achievement_unlocked(&self, id: &str) -> Option<bool> {
        self.world.achievement_unlocked(id)
    }

    pub fn clear_achievement(&mut self, id: &str) -> Result<(), WorldError> {
        self.world.clear_achievement(id)
    }

    pub fn set_presence(&mut self, key: &str, value: Option<&str>) -> Result<(), WorldError> {
        self.world.set_presence(key, value)
    }

    pub fn open_overlay(&mut self, page: crate::providers::platform::OverlayPage) -> bool {
        self.world.open_overlay(page)
    }

    pub fn overlay_open(&self) -> bool {
        self.world.overlay_open()
    }
}

pub struct SocketsMut<'w> {
    world: &'w mut World,
}

impl SocketsMut<'_> {
    pub fn bind_udp(&mut self, port: u16, broadcast: bool) -> Result<SocketId, WorldError> {
        self.world.bind_udp(port, broadcast).map(SocketId)
    }

    pub fn port(&self, socket: SocketId) -> Option<u16> {
        self.world.udp_port(socket.0)
    }

    pub fn send_to(
        &mut self,
        socket: SocketId,
        host: &str,
        port: u16,
        data: &[u8],
    ) -> Result<(), WorldError> {
        self.world.udp_send(socket.0, host, port, data)
    }

    pub fn broadcast(
        &mut self,
        socket: SocketId,
        port: u16,
        data: &[u8],
    ) -> Result<(), WorldError> {
        self.world.udp_broadcast(socket.0, port, data)
    }

    pub fn connect_tcp(
        &mut self,
        host: &str,
        port: u16,
        timeout: asterune_platform::time::Duration,
    ) -> Result<SystemCallId, WorldError> {
        self.world
            .connect_tcp(host, port, timeout)
            .map(SystemCallId)
    }

    pub fn send(&mut self, socket: SocketId, data: &[u8]) -> Result<(), WorldError> {
        self.world.tcp_send(socket.0, data)
    }

    pub fn close(&mut self, socket: SocketId) -> bool {
        self.world.close_socket(socket.0)
    }

    pub fn is_open(&self, socket: SocketId) -> bool {
        self.world.socket_open(socket.0)
    }
}

pub struct FilesMut<'w> {
    world: &'w mut World,
}

impl FilesMut<'_> {
    pub fn at(root: FileRoot, path: &str) -> Result<FileLocation, WorldError> {
        FileLocation::in_root(root, path).map_err(|reason| WorldError::Refused {
            operation: "Files",
            reason,
        })
    }

    pub fn read(&self, at: &FileLocation) -> Result<Vec<u8>, WorldError> {
        self.world.read_file(at)
    }

    pub fn read_text(&self, at: &FileLocation) -> Result<String, WorldError> {
        let bytes = self.read(at)?;
        String::from_utf8(bytes).map_err(|_| WorldError::Refused {
            operation: "Files:ReadText",
            reason: format!("{} is not UTF-8 text", at.display()),
        })
    }

    pub fn write(&mut self, at: &FileLocation, bytes: &[u8]) -> Result<(), WorldError> {
        self.world.write_file(at, bytes, false)
    }

    pub fn append(&mut self, at: &FileLocation, bytes: &[u8]) -> Result<(), WorldError> {
        self.world.write_file(at, bytes, true)
    }

    pub fn info(&self, at: &FileLocation) -> Result<Option<FileInfo>, WorldError> {
        self.world.file_info(at)
    }

    pub fn exists(&self, at: &FileLocation) -> bool {
        matches!(self.world.file_info(at), Ok(Some(_)))
    }

    pub fn list(&self, at: &FileLocation) -> Result<Vec<FileInfo>, WorldError> {
        self.world.list_files(at)
    }

    pub fn make_folder(&mut self, at: &FileLocation) -> Result<(), WorldError> {
        self.world.make_folder(at)
    }

    pub fn remove(&mut self, at: &FileLocation, recursive: bool) -> Result<bool, WorldError> {
        self.world.remove_file(at, recursive)
    }

    pub fn rename(&mut self, from: &FileLocation, to: &FileLocation) -> Result<(), WorldError> {
        self.world.move_file(from, to)
    }

    pub fn copy(&mut self, from: &FileLocation, to: &FileLocation) -> Result<(), WorldError> {
        self.world.copy_file(from, to)
    }

    pub fn read_async(&mut self, at: FileLocation) -> SystemCallId {
        SystemCallId(self.world.read_file_async(at))
    }

    pub fn write_async(
        &mut self,
        at: FileLocation,
        bytes: Vec<u8>,
    ) -> Result<SystemCallId, WorldError> {
        self.world
            .write_file_async(at, bytes, false)
            .map(SystemCallId)
    }

    pub fn append_async(
        &mut self,
        at: FileLocation,
        bytes: Vec<u8>,
    ) -> Result<SystemCallId, WorldError> {
        self.world
            .write_file_async(at, bytes, true)
            .map(SystemCallId)
    }

    pub fn list_async(&mut self, at: FileLocation) -> SystemCallId {
        SystemCallId(self.world.list_files_async(at))
    }

    pub fn copy_async(
        &mut self,
        from: FileLocation,
        to: FileLocation,
    ) -> Result<SystemCallId, WorldError> {
        self.world.copy_file_async(from, to).map(SystemCallId)
    }

    pub fn cancel(&mut self, call: SystemCallId) -> bool {
        self.world.cancel_system_job(call.0)
    }

    pub fn open(&mut self, at: &FileLocation, mode: OpenMode) -> Result<FileHandleId, WorldError> {
        self.world.open_file(at, mode).map(FileHandleId)
    }

    pub fn read_from(&mut self, handle: FileHandleId, count: usize) -> Result<Vec<u8>, WorldError> {
        self.world.with_open_file(handle.0, |file| file.read(count))
    }

    pub fn write_to(&mut self, handle: FileHandleId, bytes: &[u8]) -> Result<(), WorldError> {
        self.world
            .with_open_file(handle.0, |file| file.write(bytes))
    }

    pub fn seek(&mut self, handle: FileHandleId, to: std::io::SeekFrom) -> Result<u64, WorldError> {
        self.world.with_open_file(handle.0, |file| file.seek(to))
    }

    pub fn close(&mut self, handle: FileHandleId) -> bool {
        self.world.close_file(handle.0)
    }

    pub fn watch(&mut self, at: FileLocation) -> FileWatchId {
        FileWatchId(self.world.watch_file(at))
    }

    pub fn unwatch(&mut self, watch: FileWatchId) -> bool {
        self.world.unwatch_file(watch.0)
    }

    pub fn pick_open(&mut self, request: PickRequest) -> SystemCallId {
        SystemCallId(self.world.pick_open_files(request))
    }

    pub fn pick_save(&mut self, request: PickRequest) -> SystemCallId {
        SystemCallId(self.world.pick_save_file(request))
    }

    pub fn pick_folder(&mut self, request: PickRequest) -> SystemCallId {
        SystemCallId(self.world.pick_folder(request))
    }

    pub fn picked(&self, id: u64) -> Option<PickedFile> {
        self.world.picked_file(id).cloned()
    }

    pub fn root_path(&self, root: FileRoot) -> Option<PathBuf> {
        self.world.file_root_path(root)
    }
}

pub struct OsMut<'w> {
    world: &'w mut World,
}

impl OsMut<'_> {
    pub fn set_clipboard(&mut self, text: &str) -> Result<(), WorldError> {
        self.world.set_clipboard(text)
    }

    pub fn read_clipboard(&mut self) -> SystemCallId {
        SystemCallId(self.world.read_clipboard())
    }

    pub fn open_url(&mut self, url: &str) -> Result<SystemCallId, WorldError> {
        self.world.open_url(url).map(SystemCallId)
    }

    pub fn notify(&mut self, title: &str, body: &str) -> Result<bool, WorldError> {
        self.world.notify_desktop(title, body)
    }

    pub fn run(&mut self, request: ProcessRequest) -> Result<SystemCallId, WorldError> {
        self.world.run_process(request).map(SystemCallId)
    }

    pub fn quit(&mut self) {
        self.world.request_quit();
    }

    pub fn arguments(&self) -> Vec<String> {
        self.world.launch_arguments().to_vec()
    }

    pub fn platform(&self) -> Platform {
        Platform::current()
    }

    pub fn locale(&self) -> String {
        self.world.system_provider().locale()
    }

    pub fn time_zone(&self) -> String {
        self.world.system_provider().time_zone()
    }

    pub fn hardware(&self) -> HardwareInfo {
        self.world.hardware_info()
    }

    pub fn power(&self) -> Option<PowerInfo> {
        self.world.system_provider().power()
    }
}

#[derive(Clone, Copy)]
pub struct OsRef<'w> {
    world: &'w World,
}

impl<'w> OsRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        service(world, id, ClassId::OS)?;
        Ok(Self { world })
    }
}

#[asterune_macros::api(class = "OS", family = "os.info", read = OsRef)]
impl OsRef<'_> {
    /// Which system the game runs on.
    #[api(property = "Platform", read_only, ty = "Enum.Platform")]
    pub fn platform_property(&self) -> crate::world_api::Platform {
        crate::world_api::Platform::current()
    }

    /// The player's language and region, as a BCP 47 tag (`en-US`).
    #[api(property = "Locale", read_only)]
    pub fn locale_property(&self) -> String {
        self.world.system_provider().locale()
    }

    /// The player's time zone (`Europe/Amsterdam`).
    #[api(property = "TimeZone", read_only)]
    pub fn time_zone_property(&self) -> String {
        self.world.system_provider().time_zone()
    }

    /// What the game was started with after `--`.
    #[api(property = "Arguments", read_only, ty = "{ string }")]
    pub fn arguments_property(&self) -> Vec<String> {
        self.world.launch_arguments().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datamodel::RuntimeContext;
    use crate::providers::{MemoryFiles, ScriptedSystem};
    use std::sync::Arc;

    #[test]
    fn rust_scene_writes_and_lists_saves() {
        let files = MemoryFiles::new();
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.use_system_providers(Arc::new(files.clone()), Arc::new(ScriptedSystem::new()));
        let mut scene = WorldEdit::new(&mut world);
        let slot = FilesMut::at(FileRoot::Saves, "slots/1.json").unwrap();
        scene.files().write(&slot, b"{}").unwrap();
        let listed = scene
            .files()
            .list(&FilesMut::at(FileRoot::Saves, "slots").unwrap())
            .unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|info| info.name.as_str())
                .collect::<Vec<_>>(),
            ["1.json"]
        );
        assert_eq!(files.get("Saves/slots/1.json").unwrap(), b"{}");
    }

    #[test]
    fn rust_window_size_rejects_zero() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        let mut scene = WorldEdit::new(&mut world);
        assert!(
            scene
                .window()
                .unwrap()
                .set_size(Vec2::new(0.0, 600.0))
                .is_err()
        );
        scene
            .window()
            .unwrap()
            .set_size(Vec2::new(800.4, 600.0))
            .unwrap();
        assert_eq!(world.window_state().size, [800, 600]);
    }
}
