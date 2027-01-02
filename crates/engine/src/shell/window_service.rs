use asterune_platform::time::{Duration, Instant};
use std::cell::Cell;
use std::sync::Arc;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use winit::dpi::PhysicalPosition;
use winit::window::{Fullscreen, ResizeDirection, Window};

use crate::app::titlebar_prefs::{self, TitlebarPrefs};
use crate::app::window_chrome;
use crate::color::srgb_channel_to_linear;
use crate::render::window_edge::WindowShape;

/// How long the interface has to take up a close request (open its "save
/// changes?" prompt) before the window closes without it: an interface whose
/// scripts have stopped answering must not keep a window open for good.
pub(super) const CLOSE_ANSWER: Duration = Duration::from_secs(3);

pub struct ShellWindowService {
    window: Option<Arc<Window>>,
    close_requested: Cell<bool>,
    close_asked: Cell<Option<Instant>>,
    title: std::cell::RefCell<String>,
    hidden: Cell<bool>,
    revealing: Cell<bool>,
    reveal_asked: Cell<bool>,
    fullscreen: Cell<bool>,
    background: Cell<[f32; 4]>,
    edge: Cell<[f32; 4]>,
    radius: Cell<f32>,
    titlebar: std::cell::RefCell<Option<TitlebarPrefs>>,
    cursor: Cell<PhysicalPosition<f64>>,
    unanswered: std::cell::RefCell<Vec<String>>,
    progress: Cell<crate::app::taskbar::Progress>,
    zoom: Cell<f32>,
    zoom_changed: Cell<bool>,
    cloaked_since: Cell<Option<Instant>>,
}

impl ShellWindowService {
    pub(super) fn new(window: Option<Arc<Window>>) -> Self {
        Self {
            window,
            close_requested: Cell::new(false),
            close_asked: Cell::new(None),
            title: std::cell::RefCell::new(String::new()),
            hidden: Cell::new(false),
            revealing: Cell::new(false),
            reveal_asked: Cell::new(false),
            fullscreen: Cell::new(false),
            background: Cell::new([0.002, 0.002, 0.003, 1.0]),
            edge: Cell::new([0.0; 4]),
            radius: Cell::new(0.0),
            titlebar: std::cell::RefCell::new(None),
            cursor: Cell::new(PhysicalPosition::new(0.0, 0.0)),
            unanswered: std::cell::RefCell::new(Vec::new()),
            progress: Cell::new(crate::app::taskbar::Progress::None),
            zoom: Cell::new(1.0),
            zoom_changed: Cell::new(false),
            cloaked_since: Cell::new(None),
        }
    }

    pub(super) fn show(&self) {
        let Some(window) = &self.window else {
            return;
        };
        if window_chrome::set_cloaked(window, true) {
            self.cloaked_since.set(Some(Instant::now()));
        }
        window.set_visible(true);
    }

    pub(super) fn cloaked_since(&self) -> Option<Instant> {
        self.cloaked_since.get()
    }

    pub(super) fn uncloak(&self) {
        if self.cloaked_since.take().is_some()
            && let Some(window) = &self.window
        {
            window_chrome::set_cloaked(window, false);
        }
    }

    pub(super) fn zoom(&self) -> f32 {
        self.zoom.get()
    }

    pub(super) fn take_zoom_changed(&self) -> bool {
        self.zoom_changed.replace(false)
    }

    pub(super) fn close_requested(&self) -> bool {
        self.close_requested.get()
    }

    pub(super) fn ask_close(&self, now: Instant) {
        if self.close_asked.get().is_none() {
            self.close_asked.set(Some(now));
        }
    }

    pub(super) fn hide(&self) {
        self.hidden.set(true);
    }

    pub(super) fn hidden(&self) -> bool {
        self.hidden.get()
    }

    pub(super) fn withdraw(&self) {
        if let Some(window) = &self.window {
            window.set_visible(false);
        }
    }

    pub(super) fn reveal_asked(&self) -> bool {
        self.reveal_asked.get()
    }

    pub(super) fn reveal(&self) {
        self.reveal_asked.set(true);
        if self.hidden.replace(false) {
            self.revealing.set(true);
            self.show();
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    pub(super) fn take_revealing(&self) -> bool {
        self.revealing.replace(false)
    }

    pub(super) fn title(&self) -> String {
        self.title.borrow().clone()
    }

    pub(super) fn close_pending(&self) -> bool {
        self.close_asked.get().is_some()
    }

    pub(super) fn close_overdue(&self, now: Instant) -> bool {
        self.close_asked
            .get()
            .is_some_and(|asked| now.duration_since(asked) > CLOSE_ANSWER)
    }

    pub(super) fn background(&self) -> [f32; 4] {
        self.background.get()
    }

    pub(super) fn shape(&self, radius: f32) -> Option<WindowShape> {
        let window = self.window.as_deref()?;
        let scale = window.scale_factor() as f32;
        let radius = radius * scale;
        self.radius.set(radius);
        let filling = window.is_maximized() || self.is_fullscreen(window);
        let edged = window_chrome::chrome().edge && !filling;
        Some(WindowShape {
            radius,
            edge_width: if edged { scale.round().max(1.0) } else { 0.0 },
            edge_color: self.edge.get(),
        })
    }

    fn is_fullscreen(&self, window: &Window) -> bool {
        self.fullscreen.get() || window.fullscreen().is_some()
    }

    pub(super) fn note_cursor(&self, position: PhysicalPosition<f64>) {
        self.cursor.set(position);
    }

    fn titlebar(&self) -> TitlebarPrefs {
        let prefs = if self.window.is_none() {
            TitlebarPrefs::default()
        } else {
            self.titlebar
                .borrow_mut()
                .get_or_insert_with(titlebar_prefs::read)
                .clone()
        };
        if window_chrome::chrome().menu {
            prefs
        } else {
            prefs.without_menu()
        }
    }

    fn window(&self) -> Result<&Window, String> {
        self.window
            .as_deref()
            .ok_or_else(|| "this host has no window".to_owned())
    }

    pub(super) fn unanswered(&self) -> Vec<String> {
        self.unanswered.borrow().clone()
    }

    fn needed(&self, operation: &str) -> Result<&Window, Refused> {
        self.window().map_err(|problem| {
            self.unanswered.borrow_mut().push(operation.to_owned());
            Refused::NoWindow(problem)
        })
    }

    fn set_background(&self, colour: Colour) {
        let read = |value: Option<f64>, fallback: f32| {
            value.map_or(fallback, |value| value.clamp(0.0, 1.0) as f32)
        };
        self.background.set([
            srgb_channel_to_linear(read(colour.r, 0.02)),
            srgb_channel_to_linear(read(colour.g, 0.02)),
            srgb_channel_to_linear(read(colour.b, 0.03)),
            1.0,
        ]);
    }

    fn set_edge(&self, colour: Colour) {
        let read =
            |value: Option<f64>, fallback: f64| value.unwrap_or(fallback).clamp(0.0, 1.0) as f32;
        self.edge.set([
            read(colour.r, 0.0),
            read(colour.g, 0.0),
            read(colour.b, 0.0),
            read(colour.a, 1.0),
        ]);
    }

    fn set_progress(&self, request: SetProgress) {
        let progress = crate::app::taskbar::Progress::parse(&request.state, request.progress);
        if self.progress.get() != progress {
            self.progress.set(progress);
            if let Some(window) = &self.window {
                crate::app::taskbar::show(
                    window,
                    request
                        .app
                        .as_deref()
                        .unwrap_or(window_chrome::STUDIO_APP_ID),
                    progress,
                );
            }
        }
    }

    fn set_zoom(&self, zoom: f64) {
        let zoom = (zoom as f32).clamp(0.5, 3.0);
        if (zoom - self.zoom.get()).abs() > f32::EPSILON {
            self.zoom.set(zoom);
            self.zoom_changed.set(true);
        }
    }

    fn state(&self) -> Result<WindowState, String> {
        let window = self.window()?;
        let size = window.inner_size();
        Ok(WindowState {
            width: size.width,
            height: size.height,
            scale: window.scale_factor(),
            maximized: window.is_maximized(),
            minimized: window.is_minimized().unwrap_or(false),
            fullscreen: self.is_fullscreen(window),
            focused: window.has_focus(),
            radius: window_chrome::platform_corner_radius(window).unwrap_or(self.radius.get())
                / (window_chrome::interface_scale(window) * self.zoom.get()),
        })
    }

    fn monitor(&self) -> Result<Option<Monitor>, String> {
        let Some(monitor) = self.window()?.current_monitor() else {
            return Ok(None);
        };
        let size = monitor.size();
        let position = monitor.position();
        Ok(Some(Monitor {
            name: monitor.name(),
            width: size.width,
            height: size.height,
            x: position.x,
            y: position.y,
            scale: monitor.scale_factor(),
            refresh: monitor.refresh_rate_millihertz(),
        }))
    }
}

impl ShellWindowService {
    fn chrome(&self) -> Chrome {
        let chrome = window_chrome::chrome();
        let titlebar = self.titlebar();
        Chrome {
            platform: if cfg!(target_family = "wasm") {
                "web"
            } else {
                std::env::consts::OS
            }
            .to_owned(),
            native_buttons: chrome.native_buttons,
            style: chrome.style.to_owned(),
            title: chrome.title.to_owned(),
            inset: Inset {
                left: chrome.inset_left,
                right: chrome.inset_right,
            },
            resize: chrome.resize,
            menu: chrome.menu,
            titlebar: Titlebar {
                left: titlebar
                    .left
                    .iter()
                    .map(|button| button.name().to_owned())
                    .collect(),
                right: titlebar
                    .right
                    .iter()
                    .map(|button| button.name().to_owned())
                    .collect(),
                double_click: titlebar.double_click.name().to_owned(),
                right_click: titlebar.right_click.name().to_owned(),
            },
        }
    }
}

fn resize_direction(edge: Edge) -> ResizeDirection {
    match edge {
        Edge::Left => ResizeDirection::West,
        Edge::Right => ResizeDirection::East,
        Edge::Top => ResizeDirection::North,
        Edge::Bottom => ResizeDirection::South,
        Edge::TopLeft => ResizeDirection::NorthWest,
        Edge::TopRight => ResizeDirection::NorthEast,
        Edge::BottomLeft => ResizeDirection::SouthWest,
        Edge::BottomRight => ResizeDirection::SouthEast,
    }
}

/// The window, as the interface lays itself out in it.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct WindowState {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub maximized: bool,
    pub minimized: bool,
    pub fullscreen: bool,
    pub focused: bool,
    /// Corner radius in UI pixels.
    pub radius: f32,
}

/// The screen the window is on.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct Monitor {
    pub name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    /// In millihertz.
    pub refresh: Option<u32>,
}

/// Room the platform keeps at the title bar's ends.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct Inset {
    pub left: f32,
    pub right: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Titlebar {
    /// The buttons at each end, in order (`minimize`, `maximize`, `close`).
    pub left: Vec<String>,
    pub right: Vec<String>,
    /// Title bar actions for double-click and right-click.
    pub double_click: String,
    pub right_click: String,
}

/// Window frame style for the current platform.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Chrome {
    pub platform: String,
    pub native_buttons: bool,
    pub style: String,
    pub title: String,
    pub inset: Inset,
    pub resize: bool,
    pub menu: bool,
    pub titlebar: Titlebar,
}

/// Whether the desktop is set to dark (none until it is known).
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct SystemTheme {
    pub dark: Option<bool>,
}

/// A colour, each channel 0–1.
#[derive(Clone, Copy, Debug, Deserialize, AstraType)]
pub struct Colour {
    pub r: Option<f64>,
    pub g: Option<f64>,
    pub b: Option<f64>,
    pub a: Option<f64>,
}

#[derive(Deserialize, AstraType)]
pub struct SetFullscreen {
    pub fullscreen: Option<bool>,
}

/// An edge or corner of the window.
#[derive(Clone, Copy, Debug, Deserialize, AstraType)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Deserialize, AstraType)]
pub struct BeginResize {
    pub edge: Edge,
}

#[derive(Deserialize, AstraType)]
pub struct SetTitle {
    #[serde(default)]
    pub title: String,
}

#[derive(Deserialize, AstraType)]
pub struct SetProgress {
    pub state: String,
    pub progress: Option<f64>,
    pub app: Option<String>,
}

#[derive(Deserialize, AstraType)]
pub struct SetZoom {
    pub zoom: f64,
}

#[derive(Deserialize, AstraType)]
pub struct SetSystemFont {
    pub on: bool,
}

/// The platform's menu bar, as the interface describes it: `{ title,
/// items, keys?, role? }` each, each item `{ id, title, key?, enabled?,
/// checked?, hint?, header?, role?, items? }` and `{}` a rule.
#[derive(Deserialize, AstraType)]
pub struct MenuBar {
    pub menus: Value,
}

enum Refused {
    NoWindow(String),
    Platform(String),
}

impl From<Refused> for HostFailure {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::NoWindow(problem) => HostFailure::new("noWindow", problem),
            Refused::Platform(problem) => HostFailure::from(problem),
        }
    }
}

fn null(answer: Result<(), Refused>) -> Result<Nothing, HostFailure> {
    answer.map(|()| Nothing).map_err(HostFailure::from)
}

pub static WINDOW: Domain<ShellWindowService, HostFailure> = Domain {
    name: "Window",
    doc: "Controls window placement, title bar actions, menus, taskbar progress and UI scale.",
    source: "crates/engine/src/shell/window_service.rs",
    codes: &["malformed", "noWindow"],
    operations: &[
        operation!("window.state" => "state", "The window, as the interface lays itself out in it.", () => WindowState,
            |service: &ShellWindowService, (): ()| service.state().map_err(HostFailure::from), HostFailure::malformed),
        operation!("window.minimize" => "minimize", "Minimises the window.", () => Nothing,
            |service: &ShellWindowService, (): ()| null(service.needed("minimize").map(|window| window.set_minimized(true))), HostFailure::malformed),
        operation!("window.maximize" => "maximize", "Maximises the window.", () => Nothing,
            |service: &ShellWindowService, (): ()| null(service.needed("maximize").map(|window| window.set_maximized(true))), HostFailure::malformed),
        operation!("window.restore" => "restore", "Puts the window back from minimised or maximised.", () => Nothing,
            |service: &ShellWindowService, (): ()| null(service.needed("restore").map(|window| {
                window.set_minimized(false);
                window.set_maximized(false);
            })), HostFailure::malformed),
        operation!("window.toggleMaximize" => "toggleMaximize", "Maximises or restores the window: whether it is maximised now.", () => bool,
            |service: &ShellWindowService, (): ()| {
                let window = service.needed("toggleMaximize")?;
                let maximized = !window.is_maximized();
                window.set_maximized(maximized);
                Ok::<_, HostFailure>(maximized)
            }, HostFailure::malformed),
        operation!("window.close" => "close", "Closes the window (the interface has answered for unsaved work).", () => Nothing,
            |service: &ShellWindowService, (): ()| {
                service.close_requested.set(true);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.reveal" => "reveal", "Shows the interface (it was built behind the splash).", () => Nothing,
            |service: &ShellWindowService, (): ()| {
                service.reveal();
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.holdClose" => "holdClose", "The UI has accepted the close request and is waiting for user confirmation.", () => Nothing,
            |service: &ShellWindowService, (): ()| {
                service.close_asked.set(None);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.cancelClose" => "cancelClose", "The person kept the window open.", () => Nothing,
            |service: &ShellWindowService, (): ()| {
                service.close_asked.set(None);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.setFullscreen" => "setFullscreen", "Fullscreen on or off: whether it is on now.", SetFullscreen => bool,
            |service: &ShellWindowService, request: SetFullscreen| {
                let on = request.fullscreen.unwrap_or(!service.fullscreen.get());
                service.needed("setFullscreen")?.set_fullscreen(on.then(|| Fullscreen::Borderless(None)));
                service.fullscreen.set(on);
                Ok::<_, HostFailure>(on)
            }, HostFailure::malformed),
        operation!("window.beginDrag" => "beginDrag", "Moves the window with the pointer (a press on a drawn title bar).", () => Nothing,
            |service: &ShellWindowService, (): ()| null(service.needed("beginDrag").and_then(|window| window
                .drag_window()
                .map_err(|error| Refused::Platform(format!("the platform refused a window drag: {error}"))))), HostFailure::malformed),
        operation!("window.beginResize" => "beginResize", "Resizes the window from an edge with the pointer.", BeginResize => Nothing,
            |service: &ShellWindowService, request: BeginResize| null(service.needed("beginResize").and_then(|window| window
                .drag_resize_window(resize_direction(request.edge))
                .map_err(|error| Refused::Platform(format!("the platform refused a window resize: {error}"))))), HostFailure::malformed),
        operation!("window.setTitle" => "setTitle", "The window's title.", SetTitle => Nothing,
            |service: &ShellWindowService, request: SetTitle| {
                *service.title.borrow_mut() = request.title.clone();
                null(service.needed("setTitle").map(|window| window.set_title(&request.title)))
            }, HostFailure::malformed),
        operation!("window.setBackground" => "setBackground", "Background color before the first UI frame, in sRGB from 0 to 1.", Colour => Nothing,
            |service: &ShellWindowService, colour: Colour| {
                service.set_background(colour);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.setEdge" => "setEdge", "The hairline around a frameless window.", Colour => Nothing,
            |service: &ShellWindowService, colour: Colour| {
                service.set_edge(colour);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.showMenu" => "showMenu", "The platform's window menu, where the pointer is.", () => Nothing,
            |service: &ShellWindowService, (): ()| null(service.needed("showMenu").map(|window| window.show_window_menu(service.cursor.get()))), HostFailure::malformed),
        operation!("window.setProgress" => "setProgress", "Background work's progress on the taskbar button or dock icon.", SetProgress => Nothing,
            |service: &ShellWindowService, request: SetProgress| {
                service.set_progress(request);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.setMenu" => "setMenu", "The platform's menu bar (macOS's): whether there is one to set.", MenuBar => bool,
            |service: &ShellWindowService, menu: MenuBar| {
                if service.window.is_none() {
                    return Ok::<_, HostFailure>(false);
                }
                crate::app::native_menu::set(&serde_json::json!({ "menus": menu.menus }))
                    .map_err(HostFailure::from)
            }, HostFailure::malformed),
        operation!("window.chrome" => "chrome", "Returns platform window frame settings.", () => Chrome,
            |service: &ShellWindowService, (): ()| Ok::<_, HostFailure>(service.chrome()), HostFailure::malformed),
        operation!("window.refreshChrome" => "refreshChrome", "Reads the desktop's title bar settings again.", () => Chrome,
            |service: &ShellWindowService, (): ()| {
                service.titlebar.replace(None);
                Ok::<_, HostFailure>(service.chrome())
            }, HostFailure::malformed),
        operation!("window.monitor" => "monitor", "The screen the window is on.", () => Option<Monitor>,
            |service: &ShellWindowService, (): ()| service.monitor().map_err(HostFailure::from), HostFailure::malformed),
        operation!("window.setZoom" => "setZoom", "Studio's interface size, on top of the screen's (0.5–3).", SetZoom => Nothing,
            |service: &ShellWindowService, request: SetZoom| {
                service.set_zoom(request.zoom);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.setSystemFont" => "setSystemFont", "Draws Studio's interface in the system's fonts, or in IBM Plex.", SetSystemFont => Nothing,
            |_: &ShellWindowService, request: SetSystemFont| {
                asterune_game_core::text_metrics::set_system_fonts(request.on);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("window.systemTheme" => "systemTheme", "Whether the desktop is set to dark.", () => SystemTheme,
            |_: &ShellWindowService, (): ()| Ok::<_, HostFailure>(SystemTheme { dark: window_chrome::system_dark() }), HostFailure::malformed),
    ],
    events: &[],
};
