use std::path::PathBuf;

use crate::world::model::{EventLog, World};
pub use crate::world_api::WindowMode;

pub const CLOSE_ANSWER_SECONDS: f64 = 5.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MonitorInfo {
    pub name: String,
    pub position: [i32; 2],
    pub resolution: [u32; 2],
    pub refresh_rates: Vec<f32>,
    pub scale: f64,
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowState {
    pub attached: bool,
    pub title: String,
    pub icon: Option<String>,
    pub mode: WindowMode,
    pub size: [u32; 2],
    pub position: Option<[i32; 2]>,
    pub min_size: Option<[u32; 2]>,
    pub resizable: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub focused: bool,
    pub monitor: Option<String>,
    pub content_scale: f64,
    pub monitors: Vec<MonitorInfo>,
    pub close_listeners: usize,
    pub close_held: bool,
    pub close_asked_at: Option<f64>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            attached: false,
            title: String::new(),
            icon: None,
            mode: WindowMode::Windowed,
            size: [1280, 720],
            position: None,
            min_size: None,
            resizable: true,
            maximized: false,
            minimized: false,
            focused: true,
            monitor: None,
            content_scale: 1.0,
            monitors: Vec::new(),
            close_listeners: 0,
            close_held: false,
            close_asked_at: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WindowRequest {
    Title(String),
    Icon(Option<String>),
    Mode(WindowMode),
    Size([u32; 2]),
    Position([i32; 2]),
    MinSize(Option<[u32; 2]>),
    Resizable(bool),
    Maximized(bool),
    Minimized(bool),
    RequestAttention,
    CursorImage(Option<(String, [u32; 2])>),
    Capture {
        max_size: Option<u32>,
        reply: CaptureReply,
    },
}

#[derive(Clone)]
pub struct CaptureReply(
    std::sync::Arc<std::sync::Mutex<Option<std::sync::mpsc::Sender<Result<Vec<u8>, String>>>>>,
);

impl CaptureReply {
    pub fn send(&self, png: Result<Vec<u8>, String>) {
        let sender = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(sender) = sender {
            let _ = sender.send(png);
        }
    }
}

impl std::fmt::Debug for CaptureReply {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CaptureReply")
    }
}

impl PartialEq for CaptureReply {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    Resized([u32; 2]),
    FocusChanged(bool),
    MonitorChanged(Option<String>),
    FilesDropped(Vec<crate::world::PickedFile>),
    CloseRequested,
}

#[derive(Debug, Default)]
pub(crate) struct WindowRecord {
    pub(crate) state: WindowState,
    requests: Vec<WindowRequest>,
    pub(super) events: EventLog<WindowEvent>,
}

impl std::ops::Deref for WindowRecord {
    type Target = WindowState;

    fn deref(&self) -> &WindowState {
        &self.state
    }
}

impl World {
    pub fn window_state(&self) -> &WindowState {
        &self.window.state
    }

    pub fn window_events(&self) -> &EventLog<WindowEvent> {
        &self.window.events
    }

    pub fn request_window(&mut self, request: WindowRequest) {
        let state = &mut self.window.state;
        match &request {
            WindowRequest::Title(title) => state.title = title.clone(),
            WindowRequest::Icon(icon) => state.icon = icon.clone(),
            WindowRequest::Mode(mode) => state.mode = *mode,
            WindowRequest::Size(size) => state.size = *size,
            WindowRequest::Position(position) => state.position = Some(*position),
            WindowRequest::MinSize(size) => state.min_size = *size,
            WindowRequest::Resizable(resizable) => state.resizable = *resizable,
            WindowRequest::Maximized(maximized) => state.maximized = *maximized,
            WindowRequest::Minimized(minimized) => state.minimized = *minimized,
            WindowRequest::RequestAttention
            | WindowRequest::CursorImage(_)
            | WindowRequest::Capture { .. } => {}
        }
        self.window.requests.push(request);
    }

    pub fn drain_window_requests(&mut self) -> Vec<WindowRequest> {
        std::mem::take(&mut self.window.requests)
    }

    pub fn attach_window(&mut self, state: WindowState) {
        let listeners = self.window.state.close_listeners;
        let held = self.window.state.close_held;
        self.window.state = WindowState {
            attached: true,
            close_listeners: listeners,
            close_held: held,
            ..state
        };
    }

    pub fn window_resized(&mut self, size: [u32; 2], content_scale: f64) {
        let state = &mut self.window.state;
        state.content_scale = content_scale;
        if state.size != size {
            state.size = size;
            self.window.events.push(WindowEvent::Resized(size));
        }
    }

    pub fn window_moved(&mut self, position: Option<[i32; 2]>) {
        self.window.state.position = position;
    }

    pub fn window_focus_changed(&mut self, focused: bool) {
        if self.window.state.focused != focused {
            self.window.state.focused = focused;
            self.window.events.push(WindowEvent::FocusChanged(focused));
        }
    }

    pub fn window_monitor_changed(&mut self, monitor: Option<String>) {
        if self.window.state.monitor != monitor {
            self.window.state.monitor = monitor.clone();
            self.window
                .events
                .push(WindowEvent::MonitorChanged(monitor));
        }
    }

    pub fn window_shown_as(&mut self, maximized: bool, minimized: bool, mode: WindowMode) {
        let state = &mut self.window.state;
        state.maximized = maximized;
        state.minimized = minimized;
        state.mode = mode;
    }

    pub fn set_monitors(&mut self, monitors: Vec<MonitorInfo>) {
        self.window.state.monitors = monitors;
    }

    pub fn window_files_dropped(&mut self, paths: Vec<PathBuf>) {
        let picked = paths
            .into_iter()
            .map(|path| self.grant_picked(path))
            .collect();
        self.window.events.push(WindowEvent::FilesDropped(picked));
    }

    pub fn set_close_listeners(&mut self, count: usize) {
        self.window.state.close_listeners = count;
    }

    pub fn hold_window_close(&mut self, held: bool) {
        self.window.state.close_held = held;
    }

    pub fn window_close_requested(&mut self) -> bool {
        let state = &self.window.state;
        if state.close_listeners == 0 && !state.close_held {
            return true;
        }
        if state.close_asked_at.is_none() {
            let now = self.clock.unix_time();
            self.window.state.close_asked_at = Some(now);
            self.window.events.push(WindowEvent::CloseRequested);
        }
        false
    }

    pub fn close_request_answered(&mut self) {
        self.window.state.close_asked_at = None;
        if self.system.quit_after_close {
            self.request_quit();
        }
    }

    pub fn capture_window(
        &mut self,
        max_size: Option<u32>,
    ) -> Result<u64, crate::world_api::WorldError> {
        if self.data_model.context() == crate::datamodel::RuntimeContext::Server {
            return Err(crate::world_api::WorldError::Refused {
                operation: "Window:CaptureAsync",
                reason: "a server draws no frames".into(),
            });
        }
        let (sender, answer) = std::sync::mpsc::channel();
        self.request_window(WindowRequest::Capture {
            max_size: max_size.filter(|size| *size > 0),
            reply: CaptureReply(std::sync::Arc::new(std::sync::Mutex::new(Some(sender)))),
        });
        let answer = std::sync::Mutex::new(answer);
        Ok(self.start_system_job(move || {
            let answer = answer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match answer.recv_timeout(asterune_platform::time::Duration::from_secs(10)) {
                Ok(png) => png.map(crate::world::SystemValue::Bytes),
                Err(_) => {
                    Err("Window:CaptureAsync: no frame was drawn (is the window shown?)".into())
                }
            }
        }))
    }

    pub fn close_overdue(&self) -> bool {
        self.window
            .state
            .close_asked_at
            .is_some_and(|asked| self.clock.unix_time() - asked > CLOSE_ANSWER_SECONDS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datamodel::RuntimeContext;
    use crate::providers::FixedClock;

    #[test]
    fn window_mode_request_reaches_host() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.request_window(WindowRequest::Mode(WindowMode::Borderless));
        world.request_window(WindowRequest::Title("Level 2".into()));
        assert_eq!(world.window_state().mode, WindowMode::Borderless);
        assert_eq!(
            world.drain_window_requests(),
            [
                WindowRequest::Mode(WindowMode::Borderless),
                WindowRequest::Title("Level 2".into())
            ]
        );
        assert!(world.drain_window_requests().is_empty());
    }

    #[test]
    fn close_requested_cancels_quit() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        assert!(world.window_close_requested());
        world.set_close_listeners(1);
        assert!(!world.window_close_requested());
        assert!(!world.window_close_requested());
        let fired: Vec<_> = world.window_events().since(0).cloned().collect();
        assert_eq!(fired, [WindowEvent::CloseRequested]);
        assert!(!world.quit_requested());
        world.request_quit();
        assert!(world.quit_requested());
    }

    #[test]
    fn quit_fires_close_requested_first() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.set_close_listeners(1);
        world.request_quit();
        assert!(!world.quit_requested(), "the handlers hear it first");
        let fired: Vec<_> = world.window_events().since(0).cloned().collect();
        assert_eq!(fired, [WindowEvent::CloseRequested]);
        world.request_quit();
        assert!(world.quit_requested());
    }

    #[test]
    fn returning_close_handler_allows_quit() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.set_close_listeners(1);
        world.request_quit();
        world.close_request_answered();
        assert!(world.quit_requested(), "a quit cannot be kept open");
    }

    #[test]
    fn quit_without_close_handlers_is_immediate() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.request_quit();
        assert!(world.quit_requested());
        assert_eq!(world.window_events().since(0).count(), 0);
    }

    #[test]
    fn close_handler_timeout_quits() {
        let clock = FixedClock::at(100.0);
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.use_time_and_entropy(
            std::sync::Arc::new(clock.clone()),
            std::sync::Arc::new(crate::providers::FixedEntropy::new(1)),
        );
        world.set_close_listeners(1);
        assert!(!world.window_close_requested());
        clock.advance(CLOSE_ANSWER_SECONDS - 0.5);
        assert!(!world.close_overdue());
        clock.advance(1.0);
        assert!(world.close_overdue());
    }

    #[test]
    fn resize_event_only_on_change() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.window_resized([1280, 720], 1.0);
        world.window_resized([800, 600], 2.0);
        let fired: Vec<_> = world.window_events().since(0).cloned().collect();
        assert_eq!(fired, [WindowEvent::Resized([800, 600])]);
        assert_eq!(world.window_state().content_scale, 2.0);
    }
}
