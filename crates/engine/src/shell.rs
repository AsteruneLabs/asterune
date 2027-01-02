use asterune_platform::time::{Duration, Instant};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use asterune_game_core::HostFailure;
use asterune_game_core::bundled::{self, BundledPackage};
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::gui::GuiLayerComponent;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::{HostBridge, Payload, ScriptHost, World};
use asterune_log::startup::{mark, mark_once};
use glam::{Mat4, Vec3};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::gui_host::{GuiFrame, GuiRouter, TextClipboard, WheelDelta};
use crate::render::effects::PostProcess;
use crate::render::gui_input::GuiPointerEvent;
use crate::render::{Gfx, GuiInteraction, GuiRenderData, ParticleBatcher, UiGfx};

mod document_view;
mod edit_world_views;
mod lighting;
mod offscreen;
mod play_view;
mod window_service;
use asterune_game_core::WorldRef;
use asterune_game_core::instance::InstanceOrigin;
use asterune_game_core::{gui, scripting};
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
pub use document_view::contract::{EntityInspection, EntityWorld};
use document_view::{DocumentView, Gesture, Hole};
pub use offscreen::{FocusStopView, ShellProbe, WindowFrame, probe};
pub use play_view::PLAY_VIEW;
use serde::Deserialize;
use window_service::ShellWindowService;
pub use window_service::WINDOW;

use crate::app::renderer_build::Building;
#[cfg(not(target_family = "wasm"))]
pub use crate::app::renderer_build::finish_process;
use crate::app::{keys, renderer_build, window_chrome};
use crate::gui_host::{SystemClipboard, TextModifiers};
use crate::render::{DeviceLost, FullRenderer, WorldLayerCamera};
use crate::settings::ClientSettings;
use crate::{diagnostics, settings};

pub const VIEWPORT_FRAME: &str = "EngineViewport";

#[derive(Clone)]
pub struct ShellConfig {
    pub title: String,
    pub size: (u32, u32),
    pub packages: &'static [&'static BundledPackage],
    pub entry: &'static str,
}

#[cfg(not(target_family = "wasm"))]
pub use crate::render::open_device_early;

#[cfg(target_family = "wasm")]
pub fn open_device_early() {}

pub fn run(config: ShellConfig, bridge: Rc<dyn HostBridge>) -> Result<()> {
    run_framed(config, bridge, WindowKind::Studio)
}

pub fn run_hidden(config: ShellConfig, bridge: Rc<dyn HostBridge>) -> Result<()> {
    run_framed(config, bridge, WindowKind::Hidden)
}

pub fn run_ui(config: ShellConfig, bridge: Rc<dyn HostBridge>) -> Result<()> {
    run_framed(config, bridge, WindowKind::Ui)
}

pub fn run_ui_hidden(config: ShellConfig, bridge: Rc<dyn HostBridge>) -> Result<()> {
    run_framed(config, bridge, WindowKind::UiHidden)
}

pub struct NextWindow {
    pub config: ShellConfig,
    pub bridge: Rc<dyn HostBridge>,
}

type Next = Box<dyn FnOnce() -> Option<NextWindow>>;

pub fn run_ui_then(
    config: ShellConfig,
    bridge: Rc<dyn HostBridge>,
    hidden: bool,
    next: impl FnOnce() -> Option<NextWindow> + 'static,
) -> Result<()> {
    let kind = if hidden {
        WindowKind::UiHidden
    } else {
        WindowKind::Ui
    };
    run_windows(config, bridge, kind, Some(Box::new(next)))
}

pub fn run_dialog(config: ShellConfig, bridge: Rc<dyn HostBridge>) -> Result<()> {
    run_framed(config, bridge, WindowKind::Dialog)
}

pub fn run_splash(config: ShellConfig, bridge: Rc<dyn HostBridge>) -> Result<()> {
    run_framed(config, bridge, WindowKind::Splash)
}

/// How long a hidden window waits to be revealed before it shows itself: an
/// interface whose scripts failed must not leave an invisible program.
const HIDDEN_AT_MOST: Duration = Duration::from_secs(15);
const UNDRAWN_AT_MOST: Duration = Duration::from_secs(5);
const FIRST_FRAME_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowKind {
    Studio,
    Hidden,
    Ui,
    UiHidden,
    Dialog,
    Splash,
}

impl WindowKind {
    fn ui_only(self) -> bool {
        matches!(
            self,
            Self::Ui | Self::UiHidden | Self::Dialog | Self::Splash
        )
    }

    fn starts_hidden(self) -> bool {
        matches!(self, Self::Hidden | Self::UiHidden)
    }

    fn placement_key(self) -> Option<&'static str> {
        use crate::app::window_placement::{STUDIO_HOME_KEY, STUDIO_KEY, allowed};
        let key = match self {
            Self::Studio | Self::Hidden => STUDIO_KEY,
            Self::Ui | Self::UiHidden => STUDIO_HOME_KEY,
            Self::Dialog | Self::Splash => return None,
        };
        allowed(asterune_env::HEADLESS.flag(), false, false).then_some(key)
    }
}

enum ShellGfx {
    Full(Box<Gfx>),
    Ui(UiGfx),
}

impl ShellGfx {
    fn full(&self) -> Option<&Gfx> {
        match self {
            Self::Full(gfx) => Some(gfx),
            Self::Ui(_) => None,
        }
    }

    fn full_mut(&mut self) -> Option<&mut Gfx> {
        match self {
            Self::Full(gfx) => Some(gfx),
            Self::Ui(_) => None,
        }
    }

    fn check_device(&self) -> Result<()> {
        match self {
            Self::Full(gfx) => gfx.check_device(),
            Self::Ui(ui) => ui.check_device(),
        }
    }

    fn frames_skipped(&self) -> u32 {
        match self {
            Self::Full(gfx) => gfx.frames_skipped(),
            Self::Ui(ui) => ui.frames_skipped(),
        }
    }

    fn set_gui_scale(&mut self, scale: f32) {
        match self {
            Self::Full(gfx) => gfx.set_gui_scale(scale),
            Self::Ui(ui) => ui.set_gui_scale(scale),
        }
    }

    fn gui_scale(&self) -> f32 {
        match self {
            Self::Full(gfx) => gfx.gui_scale(),
            Self::Ui(ui) => ui.gui_scale(),
        }
    }

    fn gui_viewport(&self) -> (u32, u32) {
        match self {
            Self::Full(gfx) => gfx.gui_viewport(),
            Self::Ui(ui) => ui.gui_viewport(),
        }
    }

    fn set_gui_pointer(&mut self, pointer: Option<(f32, f32)>) {
        let pointer = pointer.map(|(x, y)| [x, y]);
        match self {
            Self::Full(gfx) => gfx.set_gui_pointer(pointer),
            Self::Ui(ui) => ui.set_gui_pointer(pointer),
        }
    }

    fn gui_animating(&self) -> bool {
        match self {
            Self::Full(gfx) => gfx.gui_animating(),
            Self::Ui(ui) => ui.gui_animating(),
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        match self {
            Self::Full(gfx) => gfx.resize(width, height),
            Self::Ui(ui) => ui.resize(width, height),
        }
    }

    fn set_vsync(&mut self, vsync: bool) {
        match self {
            Self::Full(gfx) => gfx.set_vsync(vsync),
            Self::Ui(ui) => ui.set_vsync(vsync),
        }
    }

    fn set_window_shape(&self, shape: Option<crate::render::window_edge::WindowShape>) {
        match self {
            Self::Full(gfx) => gfx.set_window_shape(shape),
            Self::Ui(ui) => ui.set_window_shape(shape),
        }
    }

    fn transparent_window(&self) -> bool {
        match self {
            Self::Full(gfx) => gfx.transparent_window(),
            Self::Ui(ui) => ui.transparent_window(),
        }
    }

    fn gpu_error_count(&self) -> usize {
        match self {
            Self::Full(gfx) => gfx.gpu_error_count(),
            Self::Ui(ui) => ui.gpu_error_count(),
        }
    }

    fn lose_device_after(&self, after: Duration) {
        match self {
            Self::Full(gfx) => gfx.lose_device_after(after),
            Self::Ui(ui) => ui.lose_device_after(after),
        }
    }

    fn wait_for_gpu(&self, timeout: Duration) {
        match self {
            Self::Full(gfx) => {
                gfx.finish_gpu_work();
                let _ = gfx.device.poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(timeout),
                });
            }
            Self::Ui(ui) => ui.wait_for_gpu(timeout),
        }
    }
}

fn run_framed(config: ShellConfig, bridge: Rc<dyn HostBridge>, kind: WindowKind) -> Result<()> {
    run_windows(config, bridge, kind, None)
}

fn run_windows(
    config: ShellConfig,
    bridge: Rc<dyn HostBridge>,
    kind: WindowKind,
    next: Option<Next>,
) -> Result<()> {
    #[cfg(target_os = "windows")]
    let _timer = crate::app::WindowsTimerGuard::acquire();
    crate::configure_allocator();
    crate::return_freed_memory();
    diagnostics::termination::install();
    window_chrome::name_unbundled_app(asterune_version::BUILD.app_name());
    let event_loop = match kind {
        WindowKind::Splash => window_chrome::event_loop_outside_dock(true),
        _ => EventLoop::new(),
    }
    .context("failed to create the Studio event loop")?;
    mark("event loop made");
    let app = ShellApplication {
        kind,
        proxy: event_loop.create_proxy(),
        started: Instant::now(),
        config: Some(config),
        bridge: Some(bridge),
        state: None,
        next,
        leaving: None,
        error: None,
        rebuild: None,
        recoveries: Vec::new(),
        just_built: false,
    };
    run_app(event_loop, app)
}

#[cfg(target_family = "wasm")]
fn run_app(event_loop: EventLoop<()>, app: ShellApplication) -> Result<()> {
    use winit::platform::web::EventLoopExtWebSys;
    event_loop.spawn_app(app);
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
fn run_app(event_loop: EventLoop<()>, mut app: ShellApplication) -> Result<()> {
    event_loop
        .run_app(&mut app)
        .context("the Studio event loop failed")?;
    let closing = Instant::now();
    drop((
        app.leaving.take(),
        app.state.take().map(ShellState::close_last),
    ));
    let elapsed = closing.elapsed();
    if elapsed > Duration::from_millis(250) {
        tracing::warn!(
            "Closing the interface and renderer took {:.2} s",
            elapsed.as_secs_f64()
        );
    } else {
        tracing::debug!(
            "Closed the interface and renderer in {} ms",
            elapsed.as_millis()
        );
    }
    match app.error.take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

struct ShellApplication {
    kind: WindowKind,
    proxy: EventLoopProxy<()>,
    started: Instant,
    config: Option<ShellConfig>,
    bridge: Option<Rc<dyn HostBridge>>,
    state: Option<ShellState>,
    next: Option<Next>,
    leaving: Option<(ShellState, Instant)>,
    error: Option<anyhow::Error>,
    rebuild: Option<ShellConfig>,
    recoveries: Vec<Instant>,
    just_built: bool,
}

const RECOVERY_LIMIT: usize = 3;
const RECOVERY_WINDOW: Duration = Duration::from_secs(120);
enum Device {
    New,
    ForNext,
    Kept(FullRenderer),
}

struct ShellState {
    window: Arc<Window>,
    #[cfg(desktop)]
    screen_reader: Option<crate::screen_reader::ScreenReader>,
    clipboard: Rc<SystemClipboard>,
    gfx: ShellGfx,
    world: WorldRef,
    script: ScriptHost,
    gui: GuiRouter,
    window_service: Rc<ShellWindowService>,
    placement: Option<crate::app::window_placement::PlacementMemory>,
    particles: Option<ParticleBatcher>,
    particles_animating: bool,
    last_frame: Instant,
    material_generation: u64,
    elapsed: f32,
    document: Rc<RefCell<DocumentView>>,
    reported_hole: Option<Hole>,
    settings: ClientSettings,
    modifiers: winit::keyboard::ModifiersState,
    bridge: Rc<dyn HostBridge>,
    pace: Pace,
    gc_held_since: Option<Instant>,
    lighting: lighting::LightingBaker,
    play: play_view::PlayRouting,
    display_frame: Option<Duration>,
    pending_size: Option<(u32, u32)>,
    resample_pending: bool,
    first_drawn: bool,
    building: Option<Building>,
    for_next: Option<FullRenderer>,
}

impl ShellState {
    #[cfg(not(target_family = "wasm"))]
    fn close_last(self) {
        let Self { gfx, .. } = self;
        match gfx {
            ShellGfx::Full(gfx) if cfg!(target_os = "macos") => {
                crate::app::renderer_build::leave_standing(gfx);
            }
            gfx => drop(gfx),
        }
    }
}

struct Pace {
    active_until: Instant,
    last_frame_at: Instant,
    last_drawn_at: Instant,
    drawn_layouts: u64,
    active: bool,
    focused: bool,
    occluded: bool,
    unfocused_lively: bool,
    /// Waits out a frame that showed nothing new, which no vsync paced.
    unpresented: bool,
}

const GC_HELD_AT_MOST: Duration = Duration::from_secs(3);
const ACTIVE_GRACE: Duration = Duration::from_millis(250);
const IDLE_HEARTBEAT: Duration = Duration::from_millis(100);
const IDLE_REDRAW: Duration = Duration::from_secs(1);
const FALLBACK_REFRESH: Duration = Duration::from_micros(16_667);

impl Pace {
    fn effects(&self, animating: bool) -> (bool, bool) {
        let shown = animating && !self.occluded;
        (shown && (self.focused || self.unfocused_lively), shown)
    }

    fn new(now: Instant) -> Self {
        Self {
            active_until: now + Duration::from_secs(2),
            last_frame_at: now,
            last_drawn_at: now,
            drawn_layouts: 0,
            active: true,
            focused: true,
            occluded: false,
            unfocused_lively: false,
            unpresented: false,
        }
    }

    fn note_input(&mut self, now: Instant) {
        self.active_until = now + ACTIVE_GRACE;
        self.active = true;
    }
}

pub struct ShellBridge {
    window: Rc<ShellWindowService>,
    document: Rc<RefCell<DocumentView>>,
    host: Rc<dyn HostBridge>,
    clipboard: Rc<SystemClipboard>,
}

impl ShellBridge {
    fn offscreen(
        window: Rc<ShellWindowService>,
        document: Rc<RefCell<DocumentView>>,
        host: Rc<dyn HostBridge>,
    ) -> Self {
        Self {
            window,
            document,
            host,
            clipboard: Rc::new(SystemClipboard::new()),
        }
    }
}

fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(format!("{url} is not a web link"));
    }
    #[cfg(target_family = "wasm")]
    return crate::web::open_link(url);
    #[cfg(not(target_family = "wasm"))]
    launch_link(url)
}

#[cfg(not(target_family = "wasm"))]
fn launch_link(url: &str) -> Result<(), String> {
    let launcher = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    let url = url.to_owned();
    asterune_platform::thread::Builder::new()
        .name("open-url".into())
        .spawn(move || {
            let mut command = std::process::Command::new(launcher);
            command.arg(&url);
            let started = match asterune_spawn::spawn(&command, asterune_spawn::Piped::NONE) {
                Err(error) if error.kind() == std::io::ErrorKind::NotConnected => {
                    command.spawn().map(|_| ())
                }
                other => other.map(|_| ()),
            };
            if let Err(error) = started {
                tracing::warn!("could not open {url}: {error}");
            }
        })
        .map(|_| ())
        .map_err(|error| format!("could not open the link: {error}"))
}

#[derive(Deserialize, AstraType)]
struct ClipboardText {
    #[serde(default)]
    text: String,
}

#[derive(Deserialize, AstraType)]
struct Url {
    url: String,
}

pub static DESKTOP: Domain<ShellBridge, HostFailure> = Domain {
    name: "Desktop",
    doc: "Reads and writes clipboard text and opens links in the default browser.",
    source: "crates/engine/src/shell.rs",
    codes: &["malformed"],
    operations: &[
        operation!("shell.clipboardRead" => "clipboardText", "Clipboard contents, if text is available.", () => Option<String>,
            |bridge: &ShellBridge, (): ()| Ok::<_, HostFailure>(bridge.clipboard.read()), HostFailure::malformed),
        operation!("shell.clipboardWrite" => "setClipboardText", "Puts text on the clipboard.", ClipboardText => Nothing,
            |bridge: &ShellBridge, request: ClipboardText| {
                bridge.clipboard.write(&request.text);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("shell.openUrl" => "openUrl", "Opens the link in the default browser.", Url => Nothing,
            |_: &ShellBridge, request: Url| open_url(&request.url).map(|()| Nothing).map_err(HostFailure::from), HostFailure::malformed),
    ],
    events: &[],
};

pub fn viewport_client() -> (&'static str, String) {
    let domain = &document_view::contract::VIEWPORT;
    (domain.name, asterune_luau_contract::generate(domain))
}

impl HostBridge for ShellBridge {
    fn invoke(
        &self,
        method: &str,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, HostFailure> {
        if let Some(answer) = window_service::WINDOW.dispatch(&self.window, method, payload) {
            return answer;
        }
        if let Some(answer) =
            document_view::contract::VIEWPORT.dispatch(&self.document, method, payload)
        {
            return answer;
        }
        if method == "plugins.call"
            && let Some(inner_method) = payload
                .text("method")
                .filter(|inner| inner.starts_with("viewport."))
        {
            let grant = self.host.invoke("plugins.allow", payload)?;
            let inner = payload
                .get("payload")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let mut answer = document_view::contract::VIEWPORT
                .dispatch(&self.document, inner_method, &inner)
                .unwrap_or_else(|| {
                    Err(HostFailure::new(
                        "failed",
                        format!("{inner_method} is not a viewport operation"),
                    ))
                })?;
            if grant.boolean("read") != Some(true)
                && let Some(object) = answer.as_object_mut()
            {
                object.remove("id");
            }
            return Ok(answer);
        }
        if let Some(answer) = DESKTOP.dispatch(self, method, payload) {
            return answer;
        }
        self.host.invoke(method, payload)
    }

    fn poll(&self) -> Vec<serde_json::Value> {
        self.host.poll()
    }
}

macro_rules! shell_frame {
    ($state:expr) => {
        GuiFrame {
            world: &$state.world,
            script: Some(&$state.script),
            viewport: $state.gfx.gui_viewport(),
            inset: (0.0, 0.0, 0.0, 0.0),
            window: Some(&$state.window),
            cursor_locked: false,
            clipboard: Some($state.clipboard.as_ref()),
        }
    };
}

impl ShellState {
    fn new(
        event_loop: &ActiveEventLoop,
        config: ShellConfig,
        host: Rc<dyn HostBridge>,
        window: Option<Arc<Window>>,
        #[cfg(desktop)] mut screen_reader: Option<crate::screen_reader::ScreenReader>,
        kind: WindowKind,
        device: Device,
        proxy: &EventLoopProxy<()>,
    ) -> Result<Self> {
        let (width, height) = config.size;
        let hide = kind.starts_hidden() && window.is_none();
        let (window, shown) = match window {
            Some(window) => (window, false),
            None => {
                let attributes = Window::default_attributes()
                    .with_title(&config.title)
                    .with_inner_size(LogicalSize::new(f64::from(width), f64::from(height)));
                let restored = kind.placement_key().map(|key| {
                    crate::app::window_placement::restore(
                        crate::app::window_placement::saved(key).as_ref(),
                        &crate::app::window_placement::monitors(event_loop),
                        [f64::from(width), f64::from(height)],
                    )
                });
                let wayland = crate::app::system_window::on_wayland(event_loop);
                let attributes = match &restored {
                    Some(restored) => crate::app::window_placement::apply_to_attributes(
                        attributes, restored, wayland,
                    ),
                    None => attributes,
                };
                let attributes = match kind {
                    WindowKind::Studio | WindowKind::Ui => {
                        window_chrome::studio(attributes, event_loop)
                    }
                    WindowKind::Hidden | WindowKind::UiHidden => {
                        window_chrome::studio(attributes, event_loop).with_visible(false)
                    }
                    WindowKind::Dialog => window_chrome::dialog(attributes),
                    WindowKind::Splash => {
                        window_chrome::splash(attributes, event_loop, config.size)
                    }
                };
                #[cfg(target_family = "wasm")]
                let attributes = crate::web::in_page(attributes);
                // Shown once its screen-reader bridge is made: the bridge
                // must come first.
                let shown = attributes.visible;
                let window = Arc::new(
                    event_loop
                        .create_window(attributes.with_visible(false))
                        .context("failed to create the Studio window")?,
                );
                if kind != WindowKind::Dialog {
                    window_chrome::fill_frameless_client(&window);
                }
                if let Some(restored) = &restored {
                    crate::app::window_placement::apply_after_creation(&window, restored, wayland);
                }
                #[cfg(desktop)]
                {
                    screen_reader =
                        Some(crate::screen_reader::ScreenReader::new(event_loop, &window));
                }
                (window, shown)
            }
        };
        let placement = kind
            .placement_key()
            .map(|key| crate::app::window_placement::PlacementMemory::new(key, &window));
        let window_service = Rc::new(ShellWindowService::new(Some(Arc::clone(&window))));
        if shown {
            window_service.show();
        }
        mark("window made");
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Studio));
        install_interface_tree(&mut world.borrow_mut(), &config)?;
        mark("interface installed");

        let script = ScriptHost::new_client(world.clone(), &config.title)?;
        script.allow_local_scripts();
        if hide {
            window_service.hide();
        }
        let document = Rc::new(RefCell::new(DocumentView::new()));
        let clipboard = Rc::new(SystemClipboard::new());
        script.set_host_bridge(Rc::new(ShellBridge {
            window: Rc::clone(&window_service),
            document: Rc::clone(&document),
            host: Rc::clone(&host),
            clipboard: Rc::clone(&clipboard),
        }))?;
        let compiling = script.start_precompiling();
        mark("script host made");
        let current_settings = settings::current();
        let wants_filter =
            current_settings.color_mode.as_index() != 0.0 || current_settings.high_contrast;
        let size = window.inner_size().into();
        let mut building = None;
        let mut for_next = None;
        let mut gfx = if wants_filter {
            ShellGfx::Full(Box::new(renderer_build::responsive(|| {
                Gfx::new(Arc::clone(&window), size)
            })?))
        } else if kind.ui_only() {
            let shared = matches!(device, Device::ForNext)
                .then(|| UiGfx::new_before_full(Arc::clone(&window), size));
            match shared {
                Some(Ok((ui, full))) => {
                    for_next = Some(full);
                    ShellGfx::Ui(ui)
                }
                _ => ShellGfx::Ui(UiGfx::new(Arc::clone(&window), size)?),
            }
        } else {
            let kept = match device {
                Device::Kept(full) => UiGfx::new_on(Arc::clone(&window), size, full)
                    .inspect_err(|error| tracing::warn!("Starting on a new device: {error:#}"))
                    .ok(),
                _ => None,
            };
            let (ui, full) = match kept {
                Some(kept) => kept,
                None => UiGfx::new_before_full(Arc::clone(&window), size)?,
            };
            let proxy = proxy.clone();
            let started = Building::start(full, move || {
                let _ = proxy.send_event(());
            });
            building = Some(started.context("failed to start the renderer's thread")?);
            ShellGfx::Ui(ui)
        };
        document.borrow_mut().set_opening(building.is_some());
        mark("interface renderer made");
        crate::telemetry::note_gpu();
        crate::telemetry::note_display(&window);
        crate::telemetry::note_graphics(&settings::current());
        gfx.set_gui_scale(window_chrome::interface_scale(&window));
        static LOSE_ONCE: std::sync::Once = std::sync::Once::new();
        LOSE_ONCE.call_once(|| {
            if let Some(seconds) = asterune_env::TEST_LOSE_DEVICE_AFTER.parse::<u64>() {
                gfx.lose_device_after(Duration::from_secs(seconds));
            }
        });
        let particles = gfx.full().map(crate::app::particle_batcher);

        script.set_gui_viewport(gfx.gui_viewport());
        if let Some(full) = gfx.full() {
            world
                .borrow_mut()
                .set_material_library(full.material_library());
        }

        if let Ok(compiling) = compiling {
            script.finish_precompiling(compiling);
        }
        mark("scripts compiled");
        script.defer_native_code();
        script.hold_gc(true);
        {
            let window = Arc::downgrade(&window);
            crate::app::native_menu::on_chosen(move || {
                if let Some(window) = window.upgrade() {
                    window.request_redraw();
                }
            });
        }

        Ok(Self {
            #[cfg(desktop)]
            screen_reader,
            clipboard,
            gfx,
            world,
            script,
            gui: GuiRouter::default(),
            window_service,
            placement,
            particles,
            particles_animating: false,
            last_frame: Instant::now(),
            material_generation: host.material_generation(),
            elapsed: 0.0,
            document,
            reported_hole: None,
            settings: settings::current(),
            modifiers: winit::keyboard::ModifiersState::empty(),
            bridge: host,
            pace: Pace {
                unfocused_lively: kind == WindowKind::Splash,
                ..Pace::new(Instant::now())
            },
            gc_held_since: Some(Instant::now()),
            lighting: Default::default(),
            play: Default::default(),
            display_frame: display_frame(&window),
            pending_size: None,
            resample_pending: false,
            first_drawn: false,
            window,
            building,
            for_next,
        })
    }

    fn save_placement(&mut self) {
        if let Some(placement) = self.placement.as_mut() {
            placement.save_now(&self.window);
        }
    }

    #[cfg(desktop)]
    fn speak(&mut self) {
        let Some(reader) = self.screen_reader.as_mut() else {
            return;
        };
        let scale = f64::from(self.gfx.gui_scale());
        crate::screen_reader::turn(reader, &mut self.gui, &shell_frame!(self), scale);
    }

    fn apply_scale(&mut self) {
        self.display_frame = display_frame(&self.window);
        self.gfx.set_gui_scale(
            window_chrome::interface_scale(&self.window) * self.window_service.zoom(),
        );
        self.script.set_gui_viewport(self.gfx.gui_viewport());
    }

    fn flush_pointer(&mut self) {
        self.gui.flush_pending_pointer(&shell_frame!(self));
    }

    fn release_studio_text_focus(&mut self) {
        self.gui.release_text_focus(&shell_frame!(self));
    }

    fn interface_point(&self, x: f64, y: f64) -> (f32, f32) {
        let scale = self.gfx.gui_scale();
        (x as f32 / scale, y as f32 / scale)
    }

    fn next_frame_at(&self) -> Option<Instant> {
        if self.pace.active {
            let asked = self.settings.frame_interval();
            let refresh = self.display_frame.unwrap_or(FALLBACK_REFRESH);
            let interval = if self.pace.unpresented {
                Some(asked.map_or(refresh, |asked| asked.max(refresh)))
            } else {
                asked
            };
            interval.map(|interval| self.pace.last_frame_at + interval)
        } else {
            Some(self.pace.last_frame_at + IDLE_HEARTBEAT)
        }
    }

    fn apply_settings_changes(&mut self) {
        let settings = settings::current();
        crate::render::set_reduced_motion(settings.reduce_motion);
        if settings == self.settings {
            return;
        }
        let previous = std::mem::replace(&mut self.settings, settings);
        if settings.vsync != previous.vsync || settings.vsync_mode != previous.vsync_mode {
            self.gfx.set_vsync(settings.vsync);
        }
        if (settings.profile() != previous.profile()
            || settings.anti_aliasing() != previous.anti_aliasing())
            && let Some(gfx) = self.gfx.full_mut()
        {
            gfx.apply_quality(settings.profile());
        }
        self.resample_pending |=
            self.gfx.full().is_some() && !crate::render::sampling_is_current(settings);
    }

    fn resample_renderer(&mut self) {
        if !self.resample_pending {
            return;
        }
        let ShellGfx::Full(gfx) = &mut self.gfx else {
            self.resample_pending = false;
            return;
        };
        if gfx.baking().is_some() {
            return;
        }
        self.resample_pending = false;
        if crate::render::sampling_is_current(settings::current()) {
            return;
        }
        let started = Instant::now();
        let previous = crate::render::forget_sampling();
        let set = crate::render::builtin_shaders::current()
            .unwrap_or_else(|| Arc::new(crate::shaders::ShaderSet::new(Vec::new())));
        let next = match renderer_build::responsive(|| gfx.rebuilt(set)) {
            Ok(next) => next,
            Err(error) => {
                crate::render::restore_sampling(previous);
                tracing::error!("multisampling changed: {error:#}");
                if let Err(error) =
                    gfx.attach_surface(self.window.clone(), self.window.inner_size().into())
                {
                    tracing::error!(
                        "multisampling changed: the window's surface is lost: {error:#}"
                    );
                }
                return;
            }
        };
        **gfx = next;
        let gfx: &Gfx = gfx;
        gfx.begin_model_updates();
        self.particles = Some(crate::app::particle_batcher(gfx));
        self.particles_animating = false;
        self.document.borrow_mut().upload_again(gfx);
        self.world
            .borrow_mut()
            .set_material_library(gfx.material_library());
        self.pace.note_input(Instant::now());
        tracing::info!(
            "multisampling changed: the renderer was made again in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }

    fn take_renderer(&mut self) -> Result<()> {
        let Some(building) = self.building.take_if(|building| building.finished()) else {
            return Ok(());
        };
        self.gfx.check_device()?;
        let (next, particles) = building.finish()?;
        let interface = std::mem::replace(&mut self.gfx, ShellGfx::Full(Box::new(next)));
        let (ShellGfx::Ui(interface), ShellGfx::Full(gfx)) = (interface, &mut self.gfx) else {
            anyhow::bail!("a renderer was built for a window that has one");
        };
        interface.hand_over(gfx);
        self.particles = Some(particles);
        self.world
            .borrow_mut()
            .set_material_library(gfx.material_library());
        self.resample_pending |= !crate::render::sampling_is_current(settings::current());
        self.pace.note_input(Instant::now());
        mark("renderer taken");
        Ok(())
    }

    fn frame(&mut self) -> Result<()> {
        let started = Instant::now();
        let mut stages = StageMarks::new(started);
        let drew = self.frame_parts(&mut stages)?;
        let work_ms = (started.elapsed().as_secs_f32() * 1_000.0 - stages.waited).max(0.0);
        if drew || work_ms >= asterune_telemetry::schema::HITCH_MS {
            let gpu_ms = drew
                .then(|| self.gfx.full().and_then(|gfx| gfx.render_timings().gpu))
                .flatten()
                .map(|gpu| gpu.total_ms());
            if drew {
                asterune_telemetry::milestone("firstFrame");
            }
            asterune_telemetry::frame(work_ms, gpu_ms, || stages.list());
            asterune_telemetry::tally("gpuErrors", self.gfx.gpu_error_count() as u64);
        }
        Ok(())
    }

    fn frame_parts(&mut self, stages: &mut StageMarks) -> Result<bool> {
        if self
            .window_service
            .cloaked_since()
            .is_some_and(|since| since.elapsed() > UNDRAWN_AT_MOST)
        {
            tracing::warn!("The window drew no frame in {UNDRAWN_AT_MOST:?}; showing it anyway");
            self.window_service.uncloak();
        }
        if let Some((width, height)) = self.pending_size.take() {
            self.gfx.resize(width, height);
            self.apply_scale();
        }
        self.take_renderer()?;
        if let Some(gfx) = self.gfx.full() {
            gfx.begin_model_updates();
        }
        self.apply_settings_changes();
        self.resample_renderer();
        window_chrome::seat_traffic_lights(&self.window);
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        self.elapsed += dt;
        self.pace.last_frame_at = now;
        let mut active = self.pace.active_until > now;
        // What changes the world's picture, as against the interface over
        // it: only this lets go of the settled anti-aliasing
        // (`Gfx::set_temporal_hold`). Input alone (a pointer crossing a
        // panel) redraws, but holds.
        let mut world_active = false;

        {
            let owns_keyboard = self.document.borrow().navigating()
                || self.pointer_in_viewport()
                || self.viewport_focused();
            let mut document = self.document.borrow_mut();
            if !owns_keyboard {
                document.release_fly_keys();
            }
            world_active |= document.advance(dt);
            world_active |= document.navigating();
        }

        for id in crate::app::native_menu::take_chosen() {
            let _ = self
                .bridge
                .invoke("shell.menu", &serde_json::json!({ "id": id }));
        }
        stages.mark("input");
        self.script.step(dt);
        mark_once("scripts stepped");
        active |= self.script.has_timed_work();
        active |= self.script.compile_deferred_native(NATIVE_BUDGET);
        self.script.drain_logs();
        stages.mark("script");

        self.gui.flush_pending_pointer(&shell_frame!(self));
        self.gui.service_focus_requests(&shell_frame!(self));
        {
            let hovered = self.gui.active_hovered();
            let mut document = self.document.borrow_mut();
            document.set_drilling(self.modifiers.alt_key());
            let on_hole = hovered.is_none() || document.is_hole(hovered);
            document.refresh_hover(on_hole);
            active |= document.take_gizmo_dirty();
            let cursor = document.gui_cursor(on_hole);
            drop(document);
            self.gui.set_cursor_override(Some(&self.window), cursor);
        }
        {
            let mut world = self.world.borrow_mut();
            active |= gui::advance_scene_orbits(world.instances_mut(), dt);
        }
        self.gui.refresh_layouts(&shell_frame!(self));
        #[cfg(desktop)]
        self.speak();
        stages.mark("layout");
        mark_once("interface laid out");
        if let Some(gfx) = self.gfx.full() {
            gfx.finish_gpu_work();
        }
        let world_changed = if self.gfx.full().is_some() {
            let changed = self.sync_document()?
                | self
                    .gfx
                    .full()
                    .is_some_and(|gfx| self.document.borrow_mut().sync_terrain(gfx, dt));
            if let Some(gfx) = self.gfx.full() {
                gfx.note_world_change(changed);
            }
            changed
        } else {
            false
        };
        world_active |= world_changed;
        // The selection is drawn over the finished picture (boxes, handles,
        // probe dots), so it redraws without the world counting as changed,
        // which would set the anti-aliasing settling again.
        active |= self
            .document
            .borrow_mut()
            .set_selected(self.bridge.document_selection());
        self.sync_viewport_hole();
        self.sync_play_view();
        if let Some(covered) = self.game_covers_view()
            && let Some(gfx) = self.gfx.full_mut()
        {
            self.document.borrow_mut().set_covered(gfx, covered);
        }
        stages.mark("document");
        world_active |= self.play.showing();
        if let Some(gfx) = self.gfx.full_mut() {
            gfx.set_low_latency(self.play.showing());
        }
        world_active |= self.particles_animating;
        active |= self.gui.focused_text_box().is_some();
        let (effects_active, effects) = self.pace.effects(self.gfx.gui_animating());
        active |= effects_active;
        // Anti-aliasing settles over a few frames after the camera stops;
        // after that, a frame drawn for the interface alone keeps the
        // settled picture (`Gfx::set_temporal_hold`).
        let world_shown = {
            let document = self.document.borrow();
            document.has_document() && document.hole().is_some()
        };
        if let Some(gfx) = self.gfx.full() {
            world_active |= world_shown && gfx.temporal_settling();
            gfx.set_temporal_hold(!world_active);
        }
        active |= world_active;

        self.pace.active = active;
        self.script.set_gc_idle(!active);
        if self
            .gc_held_since
            .is_some_and(|since| !active || since.elapsed() >= GC_HELD_AT_MOST)
        {
            self.gc_held_since = None;
            self.script.hold_gc(false);
        }
        if self.window_service.hidden() {
            return Ok(false);
        }
        if self.window_service.take_zoom_changed() {
            self.apply_scale();
        }
        let revealing = self.window_service.take_revealing();
        if revealing {
            mark("revealing");
        }
        let layouts = self.gui.layout_generation();
        let overdue = now.duration_since(self.pace.last_drawn_at) >= IDLE_REDRAW;
        let draw = revealing || active || effects || layouts != self.pace.drawn_layouts || overdue;
        self.pace.unpresented = !draw;
        if !draw {
            return Ok(false);
        }
        self.pace.drawn_layouts = layouts;

        let radius = if self.gfx.transparent_window() {
            window_chrome::corner_radius()
        } else {
            0.0
        };
        self.gfx.set_window_shape(self.window_service.shape(radius));

        let viewport = self.gfx.gui_viewport();
        let gui_render_data = interface_picture(
            &self.world.borrow(),
            &self.gui,
            viewport,
            ((self.elapsed * 2.0) as u32).is_multiple_of(2),
        );

        let background = self.window_service.background();
        let skipped = self.gfx.frames_skipped();
        let (animating, acquire_ms) = match &mut self.gfx {
            ShellGfx::Full(gfx) => {
                let particles = self
                    .particles
                    .as_mut()
                    .expect("full shell renderer owns a particle batcher");
                let (_, animating) = render_document(
                    gfx,
                    &self.document.borrow(),
                    particles,
                    dt,
                    &gui_render_data,
                    background,
                    self.play.showing(),
                )?;
                (animating, gfx.render_timings().acquire_ms as f32)
            }
            ShellGfx::Ui(ui) => {
                let force = revealing || overdue || !self.first_drawn;
                let presented = ui.render_gui(&gui_render_data, background, force)?;
                self.pace.unpresented = !presented;
                (
                    false,
                    if presented {
                        ui.acquire_ms() as f32
                    } else {
                        0.0
                    },
                )
            }
        };
        if !self.pace.unpresented {
            self.pace.last_drawn_at = now;
        }
        self.particles_animating = animating;
        if self.gfx.frames_skipped() == skipped {
            self.trace_first_frames();
            self.first_drawn = true;
        }
        if self.window_service.cloaked_since().is_some() {
            self.gfx.wait_for_gpu(FIRST_FRAME_WAIT);
            self.window_service.uncloak();
        }
        stages.mark("render");
        stages.waited_in_last(acquire_ms);
        if let Some(gfx) = self.gfx.full_mut() {
            let interacting = self.pace.active_until > now || self.document.borrow().navigating();
            self.lighting
                .set_interaction(interacting, self.display_frame);
            self.lighting
                .step(gfx, &self.document.borrow(), self.bridge.as_ref());
        }
        stages.mark("lighting");
        if revealing {
            let _ = self
                .bridge
                .invoke("shell.revealed", &serde_json::Value::Null);
        }
        Ok(true)
    }

    fn trace_first_frames(&self) {
        if !self.first_drawn {
            mark("first frame");
        }
        let document = self.document.borrow();
        if self.gfx.full().is_some() && document.has_document() && document.hole().is_some() {
            mark_once("first scene frame");
        }
    }

    fn sync_document(&mut self) -> Result<bool> {
        let Some(gfx) = self.gfx.full_mut() else {
            return Ok(false);
        };
        let mut changed = false;
        let generation = self.bridge.material_generation();
        if generation != self.material_generation {
            self.material_generation = generation;
            gfx.reload_materials();
            self.script
                .world_ref()
                .borrow_mut()
                .set_material_library(gfx.material_library());
            changed = true;
        }
        if let Some(scene) = self.bridge.document_scene() {
            changed = true;
            let mut document = self.document.borrow_mut();
            if let Err(error) = document.load(gfx, scene) {
                tracing::error!("Viewport cannot read the document: {error:#}");
            }
            mark_once("scene loaded");
        }
        self.document.borrow_mut().set_opening(false);
        let transforms = self.bridge.document_transforms();
        if !transforms.is_empty() {
            changed = true;
            self.document
                .borrow_mut()
                .update_transforms(gfx, transforms);
        }
        if let Some(terrain) = self.bridge.document_terrain() {
            changed = true;
            self.document.borrow_mut().apply_terrain(terrain);
        }
        if let Some(ghosts) = self.bridge.document_ghosts() {
            changed = true;
            self.document.borrow_mut().set_ghosts(ghosts);
        }
        Ok(changed)
    }

    fn sync_viewport_hole(&mut self) {
        let hole = {
            let world = self.world.borrow();
            self.gui.layouts().iter().find_map(|layout| {
                let node = world.node(layout.instance_id)?;
                (node.name == VIEWPORT_FRAME).then_some(Hole {
                    id: layout.instance_id,
                    rect: [layout.x, layout.y, layout.w, layout.h],
                })
            })
        };
        {
            let mut document = self.document.borrow_mut();
            document.set_hole(hole);
            document.set_gui_zoom(self.window_service.zoom());
        }
        if hole == self.reported_hole {
            return;
        }
        self.reported_hole = hole;
        let payload = match hole {
            Some(hole) => {
                let [x, y, w, h] = hole.rect;
                serde_json::json!({
                    "x": x,
                    "y": y,
                    "width": w,
                    "height": h,
                    "scale": self.gfx.gui_scale(),
                    "interfaceScale": window_chrome::interface_scale(&self.window),
                })
            }
            None => serde_json::Value::Null,
        };
        if let Err(error) = self.bridge.invoke("viewport.rect", &payload) {
            tracing::warn!("Host rejected viewport rect: {error}");
        }
    }
}

fn interface_picture(
    world: &World,
    gui: &GuiRouter,
    viewport: (u32, u32),
    caret_visible: bool,
) -> GuiRenderData {
    let layouts = gui.layouts();
    GuiRenderData::from_screen_layouts_with_world_layers(
        world.instances(),
        &layouts.layers().collect::<Vec<_>>(),
        viewport,
        GuiInteraction {
            hovered: gui.active_hovered(),
            pressed: gui.pressed(),
            focused: gui.focused_text_box(),
            focus_ring: crate::render::GuiFocusRing::of(world),
            caret_visible,
            composition: gui.composition(),
        },
        Mat4::IDENTITY,
        &WorldLayerCamera::unobstructed(Vec3::ZERO),
    )
}

struct StageMarks {
    last: Instant,
    marks: [(&'static str, f32); 8],
    len: usize,
    waited: f32,
}

impl StageMarks {
    fn new(started: Instant) -> Self {
        Self {
            last: started,
            marks: [("", 0.0); 8],
            len: 0,
            waited: 0.0,
        }
    }

    fn waited_in_last(&mut self, ms: f32) {
        if let Some((_, last)) = self.marks[..self.len].last_mut() {
            let waited = ms.clamp(0.0, *last);
            *last -= waited;
            self.waited += waited;
        }
    }

    fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        if self.len < self.marks.len() {
            self.marks[self.len] = (name, now.duration_since(self.last).as_secs_f32() * 1_000.0);
            self.len += 1;
        }
        self.last = now;
    }

    fn list(&self) -> Vec<(&'static str, f32)> {
        self.marks[..self.len].to_vec()
    }
}

fn display_frame(window: &Window) -> Option<Duration> {
    let millihertz = window.current_monitor()?.refresh_rate_millihertz()?;
    (millihertz > 0).then(|| Duration::from_secs_f64(1000.0 / f64::from(millihertz)))
}

pub(crate) const NATIVE_BUDGET: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_millis(3);

pub(crate) fn prepare_interface_scripts(script: &ScriptHost) {
    script.precompile_scripts();
    script.defer_native_code();
}

fn missing_dependencies(packages: &[&BundledPackage]) -> Vec<String> {
    let mut missing = Vec::new();
    for (index, package) in packages.iter().enumerate() {
        for dependency in package.dependencies() {
            let implicit = scripting::ASTERUNE_PACKAGES
                .iter()
                .any(|known| known.name == dependency);
            if !implicit
                && !packages[..index]
                    .iter()
                    .any(|earlier| earlier.name == dependency)
            {
                missing.push(format!("{} needs {dependency}", package.name));
            }
        }
    }
    missing
}

fn install_interface_tree(world: &mut World, config: &ShellConfig) -> Result<()> {
    let engine_ui = world
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap_or_else(|| {
            let id = world.instances_mut().allocate(
                ClassId::EngineUI,
                "EngineUI",
                InstanceComponent::None,
            );
            let _ = world
                .data_model
                .instances
                .set_parent(id, Some(world.data_model.root));
            id
        });

    let screen = world.instances_mut().allocate(
        ClassId::ScreenGui,
        "AstGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    world
        .instances_mut()
        .set_parent(screen, Some(engine_ui))
        .map_err(|error| anyhow::anyhow!("failed to parent the Studio screen: {error:?}"))?;

    let missing = missing_dependencies(config.packages);
    anyhow::ensure!(
        missing.is_empty(),
        "the interface's packages leave out what they need: {}",
        missing.join(", ")
    );
    scripting::install_asterune_packages(world);
    let origin = InstanceOrigin::ToolTrusted;
    let entry = config.entry;
    for package in config.packages {
        bundled::install(world, package, origin, |node| {
            node.class == "Script" && node.name() != entry
        });
    }
    Ok(())
}

impl ApplicationHandler for ShellApplication {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, _cause: winit::event::StartCause) {
        asterune_telemetry::busy();
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(state) = &mut self.state {
            state.save_placement();
        }
        let left = self.leaving.iter().map(|(left, _)| left);
        for state in left.chain(&self.state) {
            state.window_service.withdraw();
        }
        #[cfg(target_family = "wasm")]
        crate::web::ended(self.error.take());
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, (): ()) {
        if let Some(state) = &self.state {
            state.window.request_redraw();
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let (Some(state), winit::event::DeviceEvent::MouseMotion { delta }) =
            (self.state.as_mut(), event)
        {
            state.play_motion(delta.0, delta.1);
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let (Some(config), Some(bridge)) = (self.config.take(), self.bridge.take()) else {
            return;
        };
        self.rebuild = Some(config.clone());
        match ShellState::new(
            event_loop,
            config,
            bridge,
            None,
            #[cfg(desktop)]
            None,
            self.kind,
            if self.next.is_some() {
                Device::ForNext
            } else {
                Device::New
            },
            &self.proxy,
        ) {
            Ok(state) => {
                self.state = Some(state);
                self.just_built = true;
            }
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if window_id != state.window.id() {
            return;
        }
        if !matches!(event, WindowEvent::RedrawRequested) {
            state.pace.note_input(Instant::now());
        }
        #[cfg(desktop)]
        if let Some(reader) = state.screen_reader.as_mut() {
            reader.process_event(&state.window, &event);
        }
        if state.route_to_game(&event) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                let asked = state
                    .bridge
                    .invoke("shell.closeRequested", &serde_json::Value::Null)
                    .ok()
                    .and_then(|answer| answer.boolean("handled"))
                    == Some(true);
                if asked {
                    state.window_service.ask_close(Instant::now());
                } else {
                    event_loop.exit();
                }
            }
            WindowEvent::HoveredFile(path) => {
                let _ = state.bridge.invoke(
                    "shell.fileDrop",
                    &serde_json::json!({ "stage": "hover", "path": path.display().to_string() }),
                );
            }
            WindowEvent::HoveredFileCancelled => {
                let _ = state
                    .bridge
                    .invoke("shell.fileDrop", &serde_json::json!({ "stage": "cancel" }));
            }
            WindowEvent::DroppedFile(path) => {
                let _ = state.bridge.invoke(
                    "shell.fileDrop",
                    &serde_json::json!({ "stage": "drop", "path": path.display().to_string() }),
                );
            }
            WindowEvent::Resized(size) => {
                state.pending_size = Some((size.width, size.height));
                if let Some(placement) = state.placement.as_mut() {
                    placement.note_change(Instant::now());
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                state.apply_scale();
            }
            WindowEvent::Moved(_) => {
                state.display_frame = display_frame(&state.window);
                if let Some(placement) = state.placement.as_mut() {
                    placement.note_change(Instant::now());
                }
            }
            WindowEvent::Ime(ime) => {
                state.gui.process_ime(&shell_frame!(state), &ime);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers = modifiers.state();
                state.gui.set_modifiers(TextModifiers::of(state.modifiers));
                state
                    .document
                    .borrow_mut()
                    .set_fly_modifiers(state.modifiers.shift_key(), state.modifiers.alt_key());
                report_modifiers(state);
            }
            WindowEvent::Focused(true) => state.pace.focused = true,
            WindowEvent::Occluded(occluded) => state.pace.occluded = occluded,
            WindowEvent::Focused(false) => {
                state.pace.focused = false;
                state.script.release_all_inputs();
                state.modifiers = winit::keyboard::ModifiersState::empty();
                state.gui.set_modifiers(TextModifiers::default());
                state.gui.forget_held_keys(&shell_frame!(state));
                report_modifiers(state);
                {
                    let mut document = state.document.borrow_mut();
                    let _ = document.end_gesture();
                    document.release_fly_keys();
                }
                state
                    .gui
                    .process_pointer(&shell_frame!(state), GuiPointerEvent::Cancel);
            }
            WindowEvent::CursorMoved { position, .. } => {
                state.window_service.note_cursor(position);
                let position = state.interface_point(position.x, position.y);
                state.gfx.set_gui_pointer(Some(position));
                state.document.borrow_mut().note_pointer(position);
                if state.document.borrow_mut().drag_to(position) {
                    return;
                }
                state.gui.note_pointer_moved(position);
            }
            WindowEvent::CursorLeft { .. } => {
                state.gfx.set_gui_pointer(None);
                state
                    .gui
                    .process_pointer(&shell_frame!(state), GuiPointerEvent::LeftViewport);
            }
            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => {
                let pressed = button_state == ElementState::Pressed;
                state.gui.flush_pending_pointer(&shell_frame!(state));
                if pressed && let Some((x, y)) = state.gui.mouse_position() {
                    let _ = state.bridge.invoke(
                        "shell.pointer",
                        &serde_json::json!({
                            "x": x,
                            "y": y,
                            "button": match button {
                                MouseButton::Left => "left",
                                MouseButton::Right => "right",
                                MouseButton::Middle => "middle",
                                _ => "other",
                            },
                        }),
                    );
                }
                let ended_gesture = if !pressed {
                    state.document.borrow_mut().end_gesture()
                } else {
                    None
                };
                if let Some((gesture, travel)) = ended_gesture {
                    if travel <= CONTEXT_CLICK_SLOP
                        && let Some(position) = state.gui.mouse_position()
                        && state.pointer_in_viewport()
                    {
                        match gesture {
                            Gesture::Look => state.report_context(position),
                            Gesture::Orbit => state.report_pick(position),
                            _ => {}
                        }
                    }
                    return;
                }
                let position = state.gui.mouse_position();
                let in_viewport = state.pointer_in_viewport();
                let on_hole = state.document.borrow().is_hole(state.gui.active_hovered());
                if pressed
                    && let Some(position) = position
                    && let Some(gesture) = match (button, state.modifiers.alt_key()) {
                        (MouseButton::Right, false) if in_viewport => Some(Gesture::Look),
                        (MouseButton::Right, true) if in_viewport => Some(Gesture::Dolly),
                        (MouseButton::Middle, _) if in_viewport => Some(Gesture::Pan),
                        (MouseButton::Left, true) if on_hole => Some(Gesture::Orbit),
                        _ => None,
                    }
                {
                    state.document.borrow_mut().begin_gesture(gesture, position);
                    return;
                }
                let event = match (button, pressed) {
                    (MouseButton::Left, true) => GuiPointerEvent::Button1Pressed,
                    (MouseButton::Left, false) => GuiPointerEvent::Button1Released,
                    (MouseButton::Right, true) => GuiPointerEvent::Button2Pressed,
                    (MouseButton::Right, false) => GuiPointerEvent::Button2Released,
                    _ => return,
                };
                state.gui.process_pointer(&shell_frame!(state), event);
                if pressed
                    && button == MouseButton::Left
                    && on_hole
                    && let Some(position) = position
                    && state.document.borrow().press_picks(position)
                {
                    state.report_pick(position);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let wheel = match delta {
                    MouseScrollDelta::LineDelta(x, y) => WheelDelta::lines(x, y),
                    MouseScrollDelta::PixelDelta(position) => {
                        let (x, y) = state.interface_point(position.x, position.y);
                        WheelDelta::pixels(x, y)
                    }
                };
                let lines = wheel.lines;
                state.gui.flush_pending_pointer(&shell_frame!(state));
                if state.document.borrow().navigating() {
                    state.document.borrow_mut().nudge_fly_speed(lines);
                    return;
                }
                if state.pointer_in_viewport() && !state.play.showing() {
                    state.document.borrow_mut().zoom(lines);
                    return;
                }
                state.gui.process_scroll(&shell_frame!(state), wheel);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                let mut flew = false;
                if !state.modifiers.control_key()
                    && !state.modifiers.super_key()
                    && let Some(direction) = fly_direction(event.physical_key)
                {
                    let flying = !state.play.showing()
                        && (state.document.borrow().navigating()
                            || state.pointer_in_viewport()
                            || state.viewport_focused());
                    if flying || !pressed {
                        state.document.borrow_mut().set_fly_key(direction, pressed);
                    }
                    flew = flying;
                }
                let typed = state.gui.process_keyboard(
                    &shell_frame!(state),
                    event.physical_key,
                    event.text.as_deref(),
                    pressed,
                    TextModifiers::of(state.modifiers),
                    &mut |_| false,
                );
                let payload = serde_json::json!({
                    "key": key_name(event.physical_key),
                    "pressed": pressed,
                    "ctrl": keys::command_held(state.modifiers),
                    "shift": state.modifiers.shift_key(),
                    "alt": state.modifiers.alt_key(),
                    "meta": keys::other_held(state.modifiers),
                    "viewport": flew,
                    "consumed": typed,
                    "text": if pressed { event.text.as_deref() } else { None },
                    "repeat": event.repeat,
                });
                let _ = state.bridge.invoke("shell.key", &payload);
            }
            #[cfg(target_family = "wasm")]
            WindowEvent::RedrawRequested if !crate::web::ready_to_draw() => {
                state.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = state.frame() {
                    if error.downcast_ref::<DeviceLost>().is_some()
                        && self.recover_device(event_loop, &error)
                    {
                        return;
                    }
                    diagnostics::report_failure(&format!("{error:#}"));
                    self.error = Some(error);
                    event_loop.exit();
                    return;
                }
                if state.window_service.close_requested() {
                    self.leave(event_loop);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let _idle = crate::telemetry::Idle;
        #[cfg(target_family = "wasm")]
        crate::web::between_frames();
        let started = self.started;
        let Some(state) = self.state.as_mut() else {
            return;
        };
        state.send_play_motion();
        if std::mem::take(&mut self.just_built) {
            go_on(event_loop);
            return;
        }
        if let Some((left, _)) = self
            .leaving
            .take_if(|(_, since)| state.first_drawn || since.elapsed() > UNDRAWN_AT_MOST)
        {
            left.window_service.withdraw();
        }
        if let Some(placement) = state.placement.as_mut() {
            placement.tick(Instant::now(), &state.window);
        }
        if state.window_service.hidden() {
            if started.elapsed() > HIDDEN_AT_MOST {
                tracing::warn!("Interface did not show the window in time; showing it");
                state.window_service.reveal();
            } else {
                if let Err(error) = state.frame() {
                    diagnostics::report_failure(&format!("{error:#}"));
                    self.error = Some(error);
                    event_loop.exit();
                    return;
                }
                if state.window_service.close_requested() {
                    event_loop.exit();
                    return;
                }
                if !state.window_service.hidden() {
                    go_on(event_loop);
                } else {
                    let next = Instant::now() + Duration::from_millis(4);
                    event_loop.set_control_flow(ControlFlow::WaitUntil(next));
                }
                return;
            }
        }
        if let Some(signal) = diagnostics::termination::requested() {
            tracing::info!("Stopping on {}", diagnostics::termination::describe(signal));
            event_loop.exit();
            return;
        }
        if state.window_service.close_overdue(Instant::now()) {
            tracing::warn!("Interface did not answer the close request; closing");
            event_loop.exit();
            return;
        }
        match state.next_frame_at() {
            Some(at) if at > Instant::now() => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(at));
            }
            _ => {
                event_loop.set_control_flow(crate::app::BETWEEN_FRAMES);
                state.window.request_redraw();
            }
        }
    }
}

fn go_on(event_loop: &ActiveEventLoop) {
    event_loop.set_control_flow(if cfg!(target_family = "wasm") {
        ControlFlow::WaitUntil(Instant::now())
    } else {
        ControlFlow::Poll
    });
}

impl ShellApplication {
    fn leave(&mut self, event_loop: &ActiveEventLoop) {
        let next = self.next.take().and_then(|next| next());
        let Some((next, mut old)) = next.and_then(|next| Some((next, self.state.take()?))) else {
            event_loop.exit();
            return;
        };
        mark("next window");
        old.save_placement();
        let device = old.for_next.take().map_or(Device::New, Device::Kept);
        self.kind = WindowKind::Studio;
        self.rebuild = Some(next.config.clone());
        let made = ShellState::new(
            event_loop,
            next.config,
            next.bridge,
            None,
            #[cfg(desktop)]
            None,
            self.kind,
            device,
            &self.proxy,
        );
        self.leaving = Some((old, Instant::now()));
        match made {
            Ok(state) => {
                self.state = Some(state);
                self.just_built = true;
            }
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn recover_device(&mut self, event_loop: &ActiveEventLoop, error: &anyhow::Error) -> bool {
        let now = Instant::now();
        self.recoveries
            .retain(|at| now.duration_since(*at) < RECOVERY_WINDOW);
        let (Some(config), Some(old)) = (self.rebuild.clone(), self.state.as_ref()) else {
            return false;
        };
        let bridge = Rc::clone(&old.bridge);
        asterune_telemetry::count("deviceLost", 1);
        let _ = bridge.invoke(
            "shell.deviceLost",
            &serde_json::json!({ "reason": format!("{error:#}") }),
        );
        if self.recoveries.len() >= RECOVERY_LIMIT {
            tracing::error!("Graphics device lost repeatedly; giving up");
            return false;
        }
        self.recoveries.push(now);
        tracing::warn!("{error:#}; rebuilding the interface on a new device");
        let window = Arc::clone(&old.window);
        // The old renderer goes before the new one is made, so the two never
        // hold a device each; the screen reader's bridge goes on.
        #[cfg(desktop)]
        let screen_reader = self
            .state
            .as_mut()
            .and_then(|state| state.screen_reader.take());
        self.state = None;
        match ShellState::new(
            event_loop,
            config,
            Rc::clone(&bridge),
            Some(window),
            #[cfg(desktop)]
            screen_reader,
            self.kind,
            Device::New,
            &self.proxy,
        ) {
            Ok(state) => {
                let _ = bridge.invoke("shell.deviceRecovered", &serde_json::Value::Null);
                state.window.request_redraw();
                self.state = Some(state);
                true
            }
            Err(rebuild) => {
                tracing::error!("Cannot rebuild the interface: {rebuild:#}");
                false
            }
        }
    }
}

impl ShellState {
    fn viewport_focused(&self) -> bool {
        let world = self.world.borrow();
        let focused = world.gui_focus();
        focused.is_some()
            && self
                .document
                .borrow()
                .is_inside_hole(focused, world.instances())
    }

    fn pointer_in_viewport(&self) -> bool {
        let hovered = self.gui.active_hovered();
        let world = self.world.borrow();
        self.document
            .borrow()
            .is_inside_hole(hovered, world.instances())
    }

    fn report_pick(&self, position: (f32, f32)) {
        let mut document = self.document.borrow_mut();
        let picked = document.pick(position);
        let target = document.pick_target(position);
        let entity = document.pick_entity(position);
        document.mark_entity(entity.as_ref());
        drop(document);
        let (picked, target) = if entity.is_some() {
            (None, None)
        } else {
            (picked, target)
        };
        let payload = serde_json::json!({
            "x": position.0,
            "y": position.1,
            "id": picked,
            "target": target,
            "entity": entity,
            "alt": self.modifiers.alt_key(),
            "ctrl": keys::command_held(self.modifiers),
            "shift": self.modifiers.shift_key(),
        });
        if let Err(error) = self.bridge.invoke("viewport.pick", &payload) {
            tracing::warn!("Host rejected viewport pick: {error}");
        }
    }

    fn report_context(&self, position: (f32, f32)) {
        let document = self.document.borrow();
        let picked = document.pick(position);
        let target = document.pick_target(position);
        drop(document);
        let payload = serde_json::json!({
            "x": position.0,
            "y": position.1,
            "id": picked,
            "target": target,
        });
        if let Err(error) = self.bridge.invoke("viewport.context", &payload) {
            tracing::warn!("Host rejected viewport context request: {error}");
        }
    }
}

fn render_document(
    gfx: &mut Gfx,
    document: &DocumentView,
    particles: &mut ParticleBatcher,
    dt: f32,
    gui: &GuiRenderData,
    background: [f32; 4],
    covered: bool,
) -> Result<(Option<Vec<u8>>, bool)> {
    let hole = document
        .hole()
        .filter(|_| document.has_document() && !covered);
    let gui = &document.with_screen_guis(gui, covered);
    let scene = document.scene();
    #[cfg_attr(not(feature = "particles"), allow(unused_mut))]
    let mut animating = false;
    let (eye, view_projection, post, surfaces) = match hole {
        Some(_) => {
            scene.sync_sky(gfx);
            scene.sync_fog_textures(gfx);
            scene.sync_entities(gfx);
            let (eye, view_projection) = scene.prepare(gfx);
            #[cfg(feature = "particles")]
            {
                animating = scene.sync_particles(gfx, particles, dt, eye, view_projection);
            }
            let post = scene.prepare_effects(gfx, eye, view_projection);
            (eye, view_projection, post, scene.world_surfaces())
        }
        None => {
            gfx.set_view_pass(None);
            (
                Vec3::ZERO,
                Mat4::IDENTITY,
                PostProcess::default(),
                Vec::new(),
            )
        }
    };
    let surface_views: Vec<crate::render::GuiSceneView> = surfaces
        .iter()
        .flat_map(|surface| &surface.data.scene_views)
        .filter(|view| view.world.is_some())
        .cloned()
        .collect();
    if let Err(error) = gfx.prepare_world_surfaces(surfaces) {
        tracing::warn!("Cannot draw document GUIs: {error:#}");
    }
    let scale = gfx.gui_scale();
    let viewport = hole.map(|hole| hole.rect.map(|value| value * scale));
    gfx.set_world_viewport(viewport);
    gfx.set_interface_only(hole.is_none());
    gfx.set_world_clear(background);
    #[cfg(not(feature = "particles"))]
    let _ = dt;
    let world_in_interface =
        !surface_views.is_empty() || gui.scene_views.iter().any(|view| view.world.is_some());
    gfx.allow_held_world(hole.is_some() && !animating && !world_in_interface);
    let meshes: Vec<_> = scene
        .meshes()
        .take(match hole {
            Some(_) if !gfx.world_held() => usize::MAX,
            _ => 0,
        })
        .collect();
    let frame = gfx.render_with_terrain(
        meshes.iter().copied(),
        None,
        hole.and_then(|_| scene.terrain()),
        particles,
        gui,
        eye,
        view_projection,
        post,
        None,
    )?;
    let world_views: Vec<&crate::render::GuiSceneView> = gui
        .scene_views
        .iter()
        .chain(&surface_views)
        .filter(|view| view.world.is_some())
        .collect();
    if hole.is_some()
        && let Some((camera, sky)) = scene.frame_uniforms()
    {
        let world_frame = crate::render::world_views::WorldViewFrame {
            camera,
            sky,
            post,
            meshes: &meshes,
            part_bundle: None,
            terrain: scene.terrain(),
            particles,
        };
        animating |= document.world_views().render(
            gfx,
            &world_views,
            &world_frame,
            scene.document_revision(),
            viewport,
        );
    }
    Ok((frame, animating))
}

const CONTEXT_CLICK_SLOP: f32 = 5.0;

fn report_modifiers(state: &ShellState) {
    let payload = serde_json::json!({
        "key": "Modifier",
        "pressed": false,
        "ctrl": keys::command_held(state.modifiers),
        "meta": keys::other_held(state.modifiers),
        "shift": state.modifiers.shift_key(),
        "alt": state.modifiers.alt_key(),
        "viewport": false,
        "consumed": false,
    });
    let _ = state.bridge.invoke("shell.key", &payload);
}

fn key_name(key: PhysicalKey) -> String {
    match key {
        PhysicalKey::Code(code) => format!("{code:?}"),
        PhysicalKey::Unidentified(_) => "Unidentified".to_owned(),
    }
}

fn fly_direction(key: PhysicalKey) -> Option<crate::editor_view::FlyDirection> {
    use crate::editor_view::FlyDirection;
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    Some(match code {
        KeyCode::KeyW | KeyCode::ArrowUp => FlyDirection::Forward,
        KeyCode::KeyS | KeyCode::ArrowDown => FlyDirection::Back,
        KeyCode::KeyA | KeyCode::ArrowLeft => FlyDirection::Left,
        KeyCode::KeyD | KeyCode::ArrowRight => FlyDirection::Right,
        KeyCode::KeyE | KeyCode::Space => FlyDirection::Up,
        KeyCode::KeyQ => FlyDirection::Down,
        _ => return None,
    })
}

#[cfg(test)]
mod dependency_tests {
    use super::*;

    #[test]
    fn missing_dependency_error_names_package_and_dependency() {
        use asterune_core_scripts::{SHELL, UI};
        assert!(missing_dependencies(&[&UI, &SHELL]).is_empty());
        assert_eq!(
            missing_dependencies(&[&SHELL]),
            ["@asterune/shell needs @asterune/ui"]
        );
        assert_eq!(
            missing_dependencies(&[&SHELL, &UI]),
            ["@asterune/shell needs @asterune/ui"]
        );
    }
}

#[cfg(test)]
mod pace_tests {
    use super::*;

    #[test]
    fn effects_animate_only_when_focused() {
        let mut pace = Pace::new(Instant::now());
        assert_eq!(pace.effects(true), (true, true));
        assert_eq!(pace.effects(false), (false, false));
        pace.focused = false;
        assert_eq!(
            pace.effects(true),
            (false, true),
            "behind others: drawn at the heartbeat"
        );
        pace.occluded = true;
        assert_eq!(pace.effects(true), (false, false), "unseen: not drawn");
    }

    #[test]
    fn splash_effects_animate_unfocused() {
        let mut pace = Pace {
            unfocused_lively: true,
            ..Pace::new(Instant::now())
        };
        pace.focused = false;
        assert_eq!(pace.effects(true), (true, true));
        pace.occluded = true;
        assert_eq!(pace.effects(true), (false, false), "unseen: not drawn");
    }
}
