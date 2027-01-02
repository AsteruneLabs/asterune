use std::sync::Arc;
use std::sync::mpsc::SyncSender;

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
use desktop_settings::{gsettings_color_scheme, portal_color_scheme};
use winit::error::EventLoopError;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Icon, Theme, Window, WindowAttributes};

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
pub const APP_ID: &str = "com.asterune.Desktop";

pub const STUDIO_APP_ID: &str = asterune_version::BUILD.channel.app_id();

const ICON_RGBA: &[u8] = crate::assets::branding::ICON_RGBA;
const ICON_EDGE: u32 = 256;

pub fn attributes(
    title: String,
    application: Option<&crate::ApplicationMetadata>,
) -> WindowAttributes {
    let game = application.filter(|application| !application.is_asterune_client());
    let attributes = Window::default_attributes()
        .with_title(title)
        .with_decorations(true)
        .with_window_icon(
            game.and_then(|application| application.icon.as_ref())
                .and_then(game_icon)
                .or_else(icon),
        );
    match game {
        Some(application) => {
            with_app_id(attributes, &application.application_id).with_theme(session_theme())
        }
        None => identify(attributes),
    }
}

pub(crate) fn studio(
    attributes: WindowAttributes,
    event_loop: &ActiveEventLoop,
) -> WindowAttributes {
    with_app_id(
        studio_frame(attributes, event_loop)
            .with_window_icon(studio_icon())
            .with_theme(Some(Theme::Dark)),
        STUDIO_APP_ID,
    )
}

pub(crate) fn dialog(attributes: WindowAttributes) -> WindowAttributes {
    with_app_id(
        attributes
            .with_decorations(true)
            .with_resizable(false)
            .with_window_icon(studio_icon()),
        STUDIO_APP_ID,
    )
    .with_theme(session_theme())
}

pub(crate) fn splash(
    attributes: WindowAttributes,
    event_loop: &ActiveEventLoop,
    size: (u32, u32),
) -> WindowAttributes {
    let monitor = event_loop.primary_monitor();
    let attributes = with_app_id(
        frameless(attributes, event_loop)
            .with_resizable(false)
            .with_window_icon(studio_icon()),
        STUDIO_APP_ID,
    )
    .with_theme(session_theme());
    let Some(monitor) = monitor else {
        return attributes;
    };
    let scale = monitor.scale_factor();
    let screen = monitor.size();
    let origin = monitor.position();
    let width = f64::from(size.0) * scale;
    let height = f64::from(size.1) * scale;
    attributes.with_position(winit::dpi::PhysicalPosition::new(
        origin.x + ((f64::from(screen.width) - width) / 2.0).max(0.0) as i32,
        origin.y + ((f64::from(screen.height) - height) / 2.0).max(0.0) as i32,
    ))
}

#[cfg(target_os = "macos")]
fn studio_frame(attributes: WindowAttributes, _event_loop: &ActiveEventLoop) -> WindowAttributes {
    use winit::platform::macos::WindowAttributesExtMacOS;

    attributes
        .with_decorations(true)
        .with_titlebar_transparent(true)
        .with_title_hidden(true)
        .with_fullsize_content_view(true)
}

#[cfg(not(target_os = "macos"))]
fn studio_frame(attributes: WindowAttributes, event_loop: &ActiveEventLoop) -> WindowAttributes {
    frameless(attributes, event_loop)
}

#[cfg(target_os = "windows")]
fn frameless(attributes: WindowAttributes, _event_loop: &ActiveEventLoop) -> WindowAttributes {
    use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};

    attributes
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_corner_preference(CornerPreference::Round)
}

#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
))]
fn frameless(attributes: WindowAttributes, _event_loop: &ActiveEventLoop) -> WindowAttributes {
    attributes.with_decorations(false)
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
fn frameless(attributes: WindowAttributes, event_loop: &ActiveEventLoop) -> WindowAttributes {
    use winit::platform::wayland::ActiveEventLoopExtWayland;

    let attributes = attributes.with_decorations(false);
    if !event_loop.is_wayland() {
        return attributes;
    }
    WAYLAND.store(true, Ordering::Relaxed);
    let style = frame_style();
    sctk_adwaita::bare::set_style(style);
    FRAME_RADIUS.store(style.map_or(0, |style| style.radius), Ordering::Relaxed);
    crate::render::window_edge::set_window_transparency(style.is_some());
    attributes.with_transparent(style.is_some())
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
static WAYLAND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
static FRAME_RADIUS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
use std::sync::atomic::Ordering;

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
fn frame_style() -> Option<sctk_adwaita::bare::BareStyle> {
    use crate::app::titlebar_prefs::linux::desktop_is;
    use sctk_adwaita::bare::{BareStyle, ShadowLook};

    let pick = asterune_env::WINDOW_FRAME
        .string()
        .map(|value| value.to_ascii_lowercase());
    let pick = pick.as_deref().unwrap_or(if desktop_is("KDE") {
        "kde"
    } else if desktop_is("GNOME") {
        "gnome"
    } else {
        "plain"
    });
    match pick {
        "kde" => Some(BareStyle {
            radius: 6,
            shadow: ShadowLook::BREEZE,
        }),
        "gnome" => Some(BareStyle {
            radius: 15,
            shadow: ShadowLook::ADWAITA,
        }),
        "plain" => None,
        other => {
            tracing::warn!("Unknown ASTERUNE_WINDOW_FRAME {other:?}; expected kde, gnome or plain");
            None
        }
    }
}

pub(crate) fn corner_radius() -> f32 {
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_family = "wasm"
    )))]
    {
        let radius = FRAME_RADIUS.load(Ordering::Relaxed);
        if radius > 0 && sctk_adwaita::bare::rounded() {
            return radius as f32;
        }
    }
    0.0
}

pub(crate) struct Chrome {
    pub native_buttons: bool,
    pub style: &'static str,
    pub title: &'static str,
    pub inset_left: f32,
    pub inset_right: f32,
    pub edge: bool,
    pub resize: bool,
    pub menu: bool,
}

#[cfg(target_os = "macos")]
pub(crate) fn chrome() -> Chrome {
    Chrome {
        native_buttons: true,
        style: "circle",
        title: "center",
        inset_left: 76.0,
        inset_right: 0.0,
        edge: false,
        resize: false,
        menu: false,
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn chrome() -> Chrome {
    Chrome {
        native_buttons: false,
        style: "square",
        title: "left",
        inset_left: 0.0,
        inset_right: 0.0,
        edge: !windows_rounds_corners(),
        resize: true,
        menu: true,
    }
}

#[cfg(any(target_os = "ios", target_os = "android", target_family = "wasm"))]
pub(crate) fn chrome() -> Chrome {
    Chrome {
        native_buttons: true,
        style: "circle",
        title: "center",
        inset_left: 0.0,
        inset_right: 0.0,
        edge: false,
        resize: false,
        menu: false,
    }
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
pub(crate) fn chrome() -> Chrome {
    let bare = FRAME_RADIUS.load(Ordering::Relaxed) > 0;
    Chrome {
        native_buttons: false,
        style: "circle",
        title: "center",
        inset_left: 0.0,
        inset_right: 0.0,
        edge: true,
        resize: !bare,
        menu: WAYLAND.load(Ordering::Relaxed),
    }
}

#[cfg(target_os = "windows")]
fn windows_rounds_corners() -> bool {
    static ROUNDS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ROUNDS.get_or_init(|| windows_build().is_some_and(|build| build >= 22_000))
}

#[cfg(target_os = "windows")]
fn windows_build() -> Option<u32> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let name = wide("CurrentBuildNumber");
    let mut buffer = [0_u16; 32];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: the strings are NUL-terminated, and `size` is the buffer's size
    // in bytes, which the call does not write past.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
    String::from_utf16(&buffer[..length])
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub(crate) fn interface_scale(window: &Window) -> f32 {
    let size = window.inner_size();
    asterune_env::GUI_SCALE
        .string()
        .and_then(|value| parse_gui_scale(&value, (size.width, size.height)))
        .unwrap_or_else(|| {
            if cfg!(any(
                target_os = "android",
                target_os = "ios",
                target_os = "macos",
                target_family = "wasm"
            )) {
                window.scale_factor() as f32
            } else {
                1.0
            }
        })
}

pub(crate) fn parse_gui_scale(value: &str, window: (u32, u32)) -> Option<f32> {
    let value = value.trim();
    let scale = match value.strip_prefix("fit:") {
        Some(size) => {
            let (width, height) = size.split_once(['x', 'X'])?;
            let (width, height): (f32, f32) =
                (width.trim().parse().ok()?, height.trim().parse().ok()?);
            if width <= 0.0 || height <= 0.0 || window.0 == 0 || window.1 == 0 {
                return None;
            }
            (window.0 as f32 / width).min(window.1 as f32 / height)
        }
        None => value.parse::<f32>().ok()?,
    };
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

#[cfg(test)]
mod gui_scale_tests {
    use super::parse_gui_scale;

    #[test]
    fn scale_accepts_number_or_screen_fit() {
        assert_eq!(parse_gui_scale("2", (100, 100)), Some(2.0));
        assert_eq!(parse_gui_scale("fit:914x411", (1828, 822)), Some(2.0));
        assert_eq!(
            parse_gui_scale("fit:914x411", (1280, 1000)),
            Some(1280.0 / 914.0)
        );
        assert_eq!(parse_gui_scale("fit:0x411", (1280, 576)), None);
        assert_eq!(parse_gui_scale("-1", (1, 1)), None);
        assert_eq!(parse_gui_scale("big", (1, 1)), None);
    }
}

pub const STUDIO_HEADER: f64 = 44.0;

#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_LEFT: f64 = 16.0;
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_PITCH: f64 = 20.0;

#[cfg(target_os = "macos")]
pub(crate) fn ns_window(window: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use objc2_app_kit::NSView;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: winit hands out the content view of a window it is keeping alive, and
    // this runs on the main thread, inside the event loop that owns that window.
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    view.window()
}

#[cfg(target_os = "macos")]
pub(crate) fn platform_corner_radius(window: &Window) -> Option<f32> {
    use objc2::runtime::NSObjectProtocol;
    use objc2_app_kit::NSWindowStyleMask;

    let ns_window = ns_window(window)?;
    if ns_window
        .styleMask()
        .contains(NSWindowStyleMask::FullScreen)
    {
        return Some(0.0);
    }
    if !ns_window.respondsToSelector(objc2::sel!(_cornerRadius)) {
        return None;
    }
    // SAFETY: a getter taking nothing and returning a CGFloat, on the main
    // thread (the window is the event loop's).
    let points: f64 = unsafe { objc2::msg_send![&*ns_window, _cornerRadius] };
    Some((points.max(0.0) * window.scale_factor()) as f32)
}

#[cfg(target_os = "windows")]
pub(crate) fn platform_corner_radius(window: &Window) -> Option<f32> {
    if !windows_rounds_corners() {
        return None;
    }
    let square = window.is_maximized() || window.fullscreen().is_some();
    Some(if square {
        0.0
    } else {
        (8.0 * window.scale_factor()) as f32
    })
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn platform_corner_radius(_window: &Window) -> Option<f32> {
    None
}

#[cfg(target_os = "windows")]
pub(crate) fn set_cloaked(window: &Window, cloaked: bool) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return false;
    };
    let value = i32::from(cloaked);
    // SAFETY: `hwnd` is the window winit keeps alive, and the attribute is a
    // BOOL, read from `value` for exactly its size.
    let result = unsafe {
        DwmSetWindowAttribute(
            win32.hwnd.get() as HWND,
            DWMWA_CLOAK as u32,
            (&raw const value).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    result >= 0
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn set_cloaked(_window: &Window, _cloaked: bool) -> bool {
    false
}

#[cfg(target_os = "windows")]
static WINIT_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[cfg(target_os = "windows")]
pub(crate) fn fill_frameless_client(window: &Window) {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
    use windows_sys::Win32::UI::Controls::MARGINS;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWLP_WNDPROC, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowLongPtrW, SetWindowPos,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as HWND;
    let margins = MARGINS {
        cxLeftWidth: 0,
        cxRightWidth: 0,
        cyTopHeight: 1,
        cyBottomHeight: 0,
    };
    // SAFETY: `hwnd` is a live window of this thread's event loop. The
    // procedure set here passes every message on to the one it replaces,
    // which is stored before any message can reach it.
    unsafe {
        let ours = frameless_proc as *const () as isize;
        let previous = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, ours);
        if previous == 0 {
            return;
        }
        if previous != ours {
            WINIT_PROC.store(previous, Ordering::Release);
        }
        DwmExtendFrameIntoClientArea(hwnd, &margins);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn fill_frameless_client(_window: &Window) {}

#[cfg(target_os = "windows")]
unsafe extern "system" fn frameless_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, IsZoomed, WM_NCCALCSIZE, WNDPROC,
    };

    // The rectangle proposed for the window, left as it is, is the client
    // area. Maximized, winit's own answer fits the window to the work area.
    // SAFETY: called by Windows for a live window.
    if message == WM_NCCALCSIZE && wparam != 0 && unsafe { IsZoomed(hwnd) } == 0 {
        return 0;
    }
    let previous = WINIT_PROC.load(Ordering::Acquire);
    // SAFETY: `previous` is the window procedure `SetWindowLongPtrW` returned,
    // a function of this signature for as long as the program runs.
    unsafe {
        let previous: WNDPROC = std::mem::transmute::<isize, WNDPROC>(previous);
        CallWindowProcW(previous, hwnd, message, wparam, lparam)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn seat_traffic_lights(window: &Window) {
    use objc2_app_kit::{NSWindowButton, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let Some(ns_window) = ns_window(window) else {
        return;
    };
    if ns_window
        .styleMask()
        .contains(NSWindowStyleMask::FullScreen)
    {
        return;
    }
    let buttons = [
        NSWindowButton::NSWindowCloseButton,
        NSWindowButton::NSWindowMiniaturizeButton,
        NSWindowButton::NSWindowZoomButton,
    ]
    .map(|kind| ns_window.standardWindowButton(kind));
    let [Some(close), Some(minimize), Some(zoom)] = buttons else {
        return;
    };
    // SAFETY: plain view-hierarchy reads on the main thread.
    let Some(titlebar) = (unsafe { close.superview() }) else {
        return;
    };
    let Some(container) = (unsafe { titlebar.superview() }) else {
        return;
    };
    let outer = ns_window.frame();
    let band = NSRect::new(
        NSPoint::new(0.0, outer.size.height - STUDIO_HEADER),
        NSSize::new(outer.size.width, STUDIO_HEADER),
    );
    if container.frame() != band {
        // SAFETY: resizing a view AppKit created, on the main thread.
        unsafe { container.setFrame(band) };
    }
    let inner = NSRect::new(NSPoint::new(0.0, 0.0), band.size);
    if titlebar.frame() != inner {
        // SAFETY: as above.
        unsafe { titlebar.setFrame(inner) };
    }
    for (index, button) in [close, minimize, zoom].iter().enumerate() {
        let frame = button.frame();
        let origin = NSPoint::new(
            TRAFFIC_LIGHT_LEFT + index as f64 * TRAFFIC_LIGHT_PITCH,
            ((STUDIO_HEADER - frame.size.height) / 2.0).round(),
        );
        if frame.origin != origin {
            // SAFETY: as above.
            unsafe { button.setFrameOrigin(origin) };
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn seat_traffic_lights(_window: &Window) {}

/// Every process started from Studio's bundle gets a Dock icon of its own unless it declines one.
#[cfg(target_os = "macos")]
pub(crate) fn event_loop_outside_dock(activate: bool) -> Result<EventLoop<()>, EventLoopError> {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

    let event_loop = EventLoop::builder()
        .with_activation_policy(ActivationPolicy::Accessory)
        .with_activate_ignoring_other_apps(activate)
        .build()?;
    // Winit applies its policy only after launching, when the icon has already shown.
    set_in_dock(false);
    Ok(event_loop)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn event_loop_outside_dock(_activate: bool) -> Result<EventLoop<()>, EventLoopError> {
    EventLoop::new()
}

#[cfg(target_os = "macos")]
pub(crate) fn set_in_dock(shown: bool) {
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

    let Some(main) = objc2_foundation::MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    let policy = if shown {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    };
    // SAFETY: reads and sets the application's policy on the main thread.
    if unsafe { app.activationPolicy() } != policy {
        app.setActivationPolicy(policy);
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn set_in_dock(_shown: bool) {}

#[cfg(target_os = "macos")]
pub(crate) fn name_unbundled_app(name: &str) {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let key = NSString::from_str("CFBundleName");
    let value = NSString::from_str(name);
    // SAFETY: Foundation calls on the main thread before AppKit starts; the
    // main bundle's info dictionary is mutable for an unbundled program
    // (checked before writing).
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        if bundle.is_null() {
            return;
        }
        let info: *mut AnyObject = msg_send![bundle, infoDictionary];
        if info.is_null() {
            return;
        }
        let named: *mut AnyObject = msg_send![info, objectForKey: &*key];
        let mutable: bool = msg_send![info, isKindOfClass: class!(NSMutableDictionary)];
        if named.is_null() && mutable {
            let _: () = msg_send![info, setObject: &*value, forKey: &*key];
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn name_unbundled_app(_name: &str) {}

fn game_icon(icon: &crate::AppIcon) -> Option<Icon> {
    let (bytes, what) = match icon {
        crate::AppIcon::File(path) => match asterune_platform::fs::read(path) {
            Ok(bytes) => (std::borrow::Cow::Owned(bytes), path.display().to_string()),
            Err(error) => {
                tracing::warn!("Cannot read game icon {}: {error}", path.display());
                return None;
            }
        },
        crate::AppIcon::Png(bytes) => (std::borrow::Cow::Borrowed(&bytes[..]), "icon".to_owned()),
    };
    let decoded = match image::load_from_memory(&bytes) {
        Ok(image) => image.into_rgba8(),
        Err(error) => {
            tracing::warn!("Game icon {what} is not a valid image: {error}");
            return None;
        }
    };
    let (width, height) = decoded.dimensions();
    match Icon::from_rgba(decoded.into_raw(), width, height) {
        Ok(icon) => Some(icon),
        Err(error) => {
            tracing::warn!("Game icon {what} rejected: {error}");
            None
        }
    }
}

fn icon() -> Option<Icon> {
    rgba_icon(ICON_RGBA)
}

const STUDIO_ICON_RGBA: &[u8] = match asterune_version::BUILD.channel {
    asterune_version::Channel::Beta => {
        include_bytes!("../../../../engine/assets/branding/asterune-icon-256-beta.rgba")
    }
    asterune_version::Channel::Nightly => {
        include_bytes!("../../../../engine/assets/branding/asterune-icon-256-nightly.rgba")
    }
    asterune_version::Channel::Stable | asterune_version::Channel::Dev => ICON_RGBA,
};

fn studio_icon() -> Option<Icon> {
    rgba_icon(STUDIO_ICON_RGBA)
}

fn rgba_icon(rgba: &[u8]) -> Option<Icon> {
    match Icon::from_rgba(rgba.to_vec(), ICON_EDGE, ICON_EDGE) {
        Ok(icon) => Some(icon),
        Err(error) => {
            tracing::warn!("Window icon rejected: {error}");
            None
        }
    }
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
pub(crate) fn with_app_id(attributes: WindowAttributes, app_id: &str) -> WindowAttributes {
    use winit::platform::x11::WindowAttributesExtX11;

    attributes.with_name(app_id, app_id)
}

#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
))]
pub(crate) fn with_app_id(attributes: WindowAttributes, _app_id: &str) -> WindowAttributes {
    attributes
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
fn identify(attributes: WindowAttributes) -> WindowAttributes {
    with_app_id(attributes, APP_ID).with_theme(session_theme())
}

#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
))]
fn identify(attributes: WindowAttributes) -> WindowAttributes {
    attributes.with_theme(session_theme())
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
pub fn session_theme() -> Option<Theme> {
    if let Some(value) = asterune_env::THEME.string() {
        let value = value.trim();
        if value.eq_ignore_ascii_case("dark") {
            return Some(Theme::Dark);
        }
        if value.eq_ignore_ascii_case("light") {
            return Some(Theme::Light);
        }
    }
    portal_color_scheme().or_else(gsettings_color_scheme)
}

#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
))]
pub fn session_theme() -> Option<Theme> {
    None
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
mod desktop_settings {
    use std::process::Command;

    use super::Theme;

    pub(super) fn portal_color_scheme() -> Option<Theme> {
        let output = asterune_spawn::output(Command::new("dbus-send").args([
            "--reply-timeout=1000",
            "--print-reply=literal",
            "--dest=org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings.Read",
            "string:org.freedesktop.appearance",
            "string:color-scheme",
        ]))
        .ok()?;
        if !output.status.success() {
            return None;
        }
        parse_portal_color_scheme(&String::from_utf8(output.stdout).ok()?)
    }

    pub(super) fn gsettings_color_scheme() -> Option<Theme> {
        let output = asterune_spawn::output(Command::new("gsettings").args([
            "get",
            "org.gnome.desktop.interface",
            "color-scheme",
        ]))
        .ok()?;
        if !output.status.success() {
            return None;
        }
        parse_gsettings_color_scheme(&String::from_utf8(output.stdout).ok()?)
    }

    fn parse_portal_color_scheme(reply: &str) -> Option<Theme> {
        match reply.split_whitespace().last()?.parse::<u32>().ok()? {
            1 => Some(Theme::Dark),
            0 | 2 => Some(Theme::Light),
            _ => None,
        }
    }

    fn parse_gsettings_color_scheme(value: &str) -> Option<Theme> {
        match value.trim().trim_matches('\'') {
            "prefer-dark" => Some(Theme::Dark),
            "prefer-light" | "default" => Some(Theme::Light),
            _ => None,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn dark_theme_parsed_from_either_source() {
            assert_eq!(
                parse_portal_color_scheme("   variant       variant          uint32 1\n"),
                Some(Theme::Dark)
            );
            assert_eq!(
                parse_gsettings_color_scheme("'prefer-dark'\n"),
                Some(Theme::Dark)
            );
        }

        #[test]
        fn light_or_default_theme_is_light() {
            assert_eq!(
                parse_portal_color_scheme("   variant       variant          uint32 2\n"),
                Some(Theme::Light)
            );
            assert_eq!(
                parse_portal_color_scheme("   variant       variant          uint32 0\n"),
                Some(Theme::Light)
            );
            assert_eq!(
                parse_gsettings_color_scheme("'default'\n"),
                Some(Theme::Light)
            );
            assert_eq!(
                parse_gsettings_color_scheme("'prefer-light'\n"),
                Some(Theme::Light)
            );
        }

        #[test]
        fn unreadable_theme_returns_none() {
            assert_eq!(parse_portal_color_scheme(""), None);
            assert_eq!(parse_portal_color_scheme("Error: no such key"), None);
            assert_eq!(parse_gsettings_color_scheme("No such schema\n"), None);
        }
    }
}

pub fn system_dark() -> Option<bool> {
    use asterune_platform::time::{Duration, Instant};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    static KNOWN: Mutex<(Option<bool>, Option<Instant>)> = Mutex::new((None, None));
    static READING: AtomicBool = AtomicBool::new(false);
    const FRESH: Duration = Duration::from_secs(4);

    let (known, read_at) = *KNOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stale = read_at.is_none_or(|at| at.elapsed() >= FRESH);
    if stale && !READING.swap(true, Ordering::AcqRel) {
        let spawned = asterune_platform::thread::Builder::new()
            .name("asterune-system-theme".to_owned())
            .spawn(|| {
                let dark = read_system_dark();
                let mut known = KNOWN
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *known = (dark.or(known.0), Some(Instant::now()));
                READING.store(false, Ordering::Release);
            });
        if spawned.is_err() {
            READING.store(false, Ordering::Release);
        }
    }
    known
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
pub(crate) fn read_system_dark() -> Option<bool> {
    session_theme().map(|theme| theme == Theme::Dark)
}

#[cfg(target_os = "macos")]
pub(crate) fn read_system_dark() -> Option<bool> {
    let output = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output()
        .ok()?;
    Some(output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "Dark")
}

#[cfg(target_os = "windows")]
pub(crate) fn read_system_dark() -> Option<bool> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut light: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: the strings are NUL-terminated, and `size` is the value's size
    // in bytes, which the call does not write past.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut light as *mut u32).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(light == 0)
}

#[cfg(any(target_os = "ios", target_os = "android", target_family = "wasm"))]
pub(crate) fn read_system_dark() -> Option<bool> {
    None
}

pub struct ThemeWatch(Option<SyncSender<()>>);

impl ThemeWatch {
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_family = "wasm"
    )))]
    pub fn spawn(window: &Arc<Window>) -> Self {
        use asterune_platform::time::Duration;
        use std::sync::mpsc::{RecvTimeoutError, sync_channel};

        let (nudge, nudged) = sync_channel(1);
        let window = Arc::downgrade(window);
        let watching = asterune_platform::thread::Builder::new()
            .name("asterune-theme".to_owned())
            .spawn(move || {
                let mut applied = session_theme();
                loop {
                    match nudged.recv_timeout(Duration::from_secs(60)) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    let Some(window) = window.upgrade() else {
                        return;
                    };
                    let Some(theme) = session_theme() else {
                        continue;
                    };
                    if applied != Some(theme) {
                        applied = Some(theme);
                        window.set_theme(applied);
                    }
                }
            });
        match watching {
            Ok(_) => Self(Some(nudge)),
            Err(error) => {
                tracing::info!("Desktop theme unavailable: {error}");
                Self(None)
            }
        }
    }

    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_family = "wasm"
    ))]
    pub fn spawn(_window: &Arc<Window>) -> Self {
        Self(None)
    }

    pub fn recheck(&self) {
        if let Some(nudge) = &self.0 {
            let _ = nudge.try_send(());
        }
    }
}
