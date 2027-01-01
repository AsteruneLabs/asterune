use asterune_game_core::World;
use asterune_game_core::world::{MonitorInfo, WindowRequest, WindowState};
use asterune_game_core::world_api::WindowMode;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::window::{Fullscreen, Window};

use crate::app::state::EngineState;

fn monitors(window: &Window) -> Vec<MonitorInfo> {
    let primary = window.primary_monitor().and_then(|monitor| monitor.name());
    window
        .available_monitors()
        .map(|monitor| {
            let name = monitor.name().unwrap_or_default();
            MonitorInfo {
                primary: primary.as_deref() == Some(name.as_str()),
                position: [monitor.position().x, monitor.position().y],
                resolution: [monitor.size().width, monitor.size().height],
                refresh_rates: monitor
                    .refresh_rate_millihertz()
                    .map(|rate| vec![rate as f32 / 1000.0])
                    .unwrap_or_default(),
                scale: monitor.scale_factor(),
                name,
            }
        })
        .collect()
}

fn logical_size(window: &Window) -> [u32; 2] {
    let size: LogicalSize<f64> = window.inner_size().to_logical(window.scale_factor());
    [size.width.round() as u32, size.height.round() as u32]
}

fn mode_of(window: &Window) -> WindowMode {
    match window.fullscreen() {
        Some(Fullscreen::Exclusive(_)) => WindowMode::ExclusiveFullscreen,
        Some(Fullscreen::Borderless(_)) => WindowMode::Borderless,
        None => WindowMode::Windowed,
    }
}

pub(crate) fn window_state(window: &Window) -> WindowState {
    WindowState {
        attached: true,
        title: window.title(),
        size: logical_size(window),
        position: window.outer_position().ok().map(|at| [at.x, at.y]),
        resizable: window.is_resizable(),
        maximized: window.is_maximized(),
        minimized: window.is_minimized().unwrap_or(false),
        focused: window.has_focus(),
        mode: mode_of(window),
        monitor: window.current_monitor().and_then(|monitor| monitor.name()),
        content_scale: window.scale_factor(),
        monitors: monitors(window),
        ..WindowState::default()
    }
}

pub(crate) fn on_wayland(event_loop: &winit::event_loop::ActiveEventLoop) -> bool {
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_family = "wasm"
    )))]
    {
        use winit::platform::wayland::ActiveEventLoopExtWayland;
        event_loop.is_wayland()
    }
    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_family = "wasm"
    ))]
    {
        let _ = event_loop;
        false
    }
}

fn wayland_ignores(what: &str) {
    static WARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !warned.iter().any(|said| said == what) {
        warned.push(what.to_owned());
        tracing::warn!("Window: {what} cannot be set on Wayland (the compositor decides); ignored");
    }
}

fn image(asset: &str) -> Result<Option<image::RgbaImage>, u64> {
    use asterune_game_core::assets::{self, AssetError, AssetKind};
    let seen = assets::made_count();
    let bytes = match assets::read_content(asset, AssetKind::Image) {
        Ok(bytes) => bytes,
        Err(AssetError::StillMaking) => return Err(seen),
        Err(error) => {
            tracing::warn!("Window: cannot read {asset}: {error}");
            return Ok(None);
        }
    };
    match crate::project_assets::decode_image(&bytes) {
        Ok(image) => Ok(Some(image.into_rgba8())),
        Err(error) => {
            tracing::warn!("Window: {asset} is not an image: {error:#}");
            Ok(None)
        }
    }
}

fn capture_next_frame(max_size: Option<u32>, reply: asterune_game_core::world::CaptureReply) {
    crate::remote::request_screenshot(move |pixels| {
        asterune_platform::thread::later(move || {
            reply.send(pixels.and_then(|pixels| frame_png(pixels, max_size)))
        });
    });
}

fn frame_png(
    (width, height, rgba): crate::remote::Pixels,
    max_size: Option<u32>,
) -> Result<Vec<u8>, String> {
    let mut frame = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "the frame's size and pixels disagree".to_owned())?;
    if let Some(most) = max_size
        && width.max(height) > most
    {
        let scale = f64::from(most) / f64::from(width.max(height));
        let fit = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
        frame = image::imageops::thumbnail(&frame, fit(width), fit(height));
    }
    let (width, height) = frame.dimensions();
    crate::remote::encode_png(&(width, height, frame.into_raw()))
}

pub(crate) fn attach_system(
    world: &mut World,
    options: &crate::config::SystemOptions,
    window: Option<&Window>,
) {
    world.set_capabilities(options.capabilities.clone(), options.shipped.clone());
    world.set_launch_arguments(options.arguments.clone());
    if let Some(adapter) = crate::render::current_adapter() {
        world.set_gpu_info(adapter.name.clone(), format!("{:?}", adapter.backend), None);
    }
    if let Some(window) = window {
        world.attach_window(window_state(window));
    }
}

impl EngineState {
    pub(super) fn owns_window(&self) -> bool {
        !(self.is_embedded() || self.headless)
    }

    pub(super) fn sync_system(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let dropped = std::mem::take(&mut self.dropped_files);
        self.note_files_dropped(dropped);
        let requests = {
            let mut world = self.world.borrow_mut();
            if world.quit_requested() || world.close_overdue() {
                self.session.leave_requested = true;
            }
            world.drain_window_requests()
        };
        let (captures, requests): (Vec<_>, Vec<_>) = requests
            .into_iter()
            .partition(|request| matches!(request, WindowRequest::Capture { .. }));
        for capture in captures {
            if let WindowRequest::Capture { max_size, reply } = capture {
                capture_next_frame(max_size, reply);
            }
        }
        if !self.owns_window() {
            return;
        }
        let made = asterune_game_core::assets::made_count();
        let due: Vec<_> = self
            .later_window_images
            .extract_if(.., |(_, seen)| *seen != made)
            .map(|(request, _)| request)
            .collect();
        for request in due.into_iter().chain(requests) {
            self.apply_window_request(event_loop, request);
        }
        let monitor = self
            .window
            .current_monitor()
            .and_then(|monitor| monitor.name());
        let mut world = self.world.borrow_mut();
        if world.window_state().monitor != monitor {
            world.window_monitor_changed(monitor);
            world.set_monitors(monitors(&self.window));
        }
        let (maximized, minimized, mode) = (
            self.window.is_maximized(),
            self.window.is_minimized().unwrap_or(false),
            mode_of(&self.window),
        );
        world.window_shown_as(maximized, minimized, mode);
    }

    fn apply_window_request(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        request: WindowRequest,
    ) {
        let asset = match &request {
            WindowRequest::Icon(asset) => Some(asset.as_deref()),
            WindowRequest::CursorImage(cursor) => {
                Some(cursor.as_ref().map(|(asset, _)| asset.as_str()))
            }
            _ => None,
        };
        let mut picture = None;
        if let Some(asset) = asset {
            let kind = std::mem::discriminant(&request);
            self.later_window_images
                .retain(|(older, _)| std::mem::discriminant(older) != kind);
            match asset.map_or(Ok(None), image) {
                Ok(image) => picture = image,
                Err(seen) => {
                    self.later_window_images.push((request, seen));
                    return;
                }
            }
        }
        let window = &self.window;
        match request {
            WindowRequest::Title(title) => window.set_title(&title),
            WindowRequest::Icon(_) => {
                let icon = picture.and_then(|image| {
                    let (width, height) = image.dimensions();
                    winit::window::Icon::from_rgba(image.into_raw(), width, height).ok()
                });
                window.set_window_icon(icon);
            }
            WindowRequest::Mode(mode) => {
                let monitor = window.current_monitor();
                let fullscreen = match mode {
                    WindowMode::Windowed => None,
                    WindowMode::Borderless => Some(Fullscreen::Borderless(monitor)),
                    WindowMode::Fullscreen => {
                        if cfg!(target_os = "macos") {
                            Some(Fullscreen::Borderless(None))
                        } else {
                            Some(Fullscreen::Borderless(monitor))
                        }
                    }
                    WindowMode::ExclusiveFullscreen if on_wayland(event_loop) => {
                        wayland_ignores("exclusive fullscreen (borderless fullscreen instead)");
                        Some(Fullscreen::Borderless(monitor))
                    }
                    WindowMode::ExclusiveFullscreen => monitor
                        .as_ref()
                        .and_then(|monitor| {
                            monitor.video_modes().max_by_key(|mode| {
                                (
                                    mode.size().width * mode.size().height,
                                    mode.refresh_rate_millihertz(),
                                )
                            })
                        })
                        .map(Fullscreen::Exclusive)
                        .or(Some(Fullscreen::Borderless(monitor))),
                };
                window.set_fullscreen(fullscreen);
            }
            WindowRequest::Size([width, height]) => {
                let _ = window.request_inner_size(LogicalSize::new(width, height));
            }
            WindowRequest::Position(_) if on_wayland(event_loop) => wayland_ignores("Position"),
            WindowRequest::Position([x, y]) => {
                window.set_outer_position(PhysicalPosition::new(x, y))
            }
            WindowRequest::MinSize(size) => {
                window.set_min_inner_size(
                    size.map(|[width, height]| LogicalSize::new(width, height)),
                );
            }
            WindowRequest::Resizable(resizable) => window.set_resizable(resizable),
            WindowRequest::Maximized(maximized) => window.set_maximized(maximized),
            WindowRequest::Minimized(minimized) => window.set_minimized(minimized),
            WindowRequest::Capture { .. } => {}
            WindowRequest::RequestAttention => {
                window
                    .request_user_attention(Some(winit::window::UserAttentionType::Informational));
            }
            WindowRequest::CursorImage(cursor) => {
                let custom = cursor.zip(picture).and_then(|((asset, [x, y]), image)| {
                    let (width, height) = image.dimensions();
                    let source = winit::window::CustomCursor::from_rgba(
                        image.into_raw(),
                        width.min(u16::MAX as u32) as u16,
                        height.min(u16::MAX as u32) as u16,
                        x.min(width.saturating_sub(1)) as u16,
                        y.min(height.saturating_sub(1)) as u16,
                    )
                    .map_err(|error| tracing::warn!("Window: cursor {asset} rejected: {error}"))
                    .ok()?;
                    Some(event_loop.create_custom_cursor(source))
                });
                match custom {
                    Some(cursor) => window.set_cursor(cursor),
                    None => window.set_cursor(winit::window::CursorIcon::Default),
                }
            }
        }
    }

    pub(super) fn close_requested(&mut self) -> bool {
        if !self.owns_window() {
            return true;
        }
        self.world.borrow_mut().window_close_requested()
    }

    pub(super) fn note_window_resized(&mut self) {
        if self.owns_window() {
            let size = logical_size(&self.window);
            let scale = self.window.scale_factor();
            self.world.borrow_mut().window_resized(size, scale);
        }
    }

    pub(super) fn note_window_moved(&mut self, position: PhysicalPosition<i32>) {
        if self.owns_window() {
            self.world
                .borrow_mut()
                .window_moved(Some([position.x, position.y]));
        }
    }

    pub(super) fn note_window_focus(&mut self, focused: bool) {
        if self.owns_window() {
            self.world.borrow_mut().window_focus_changed(focused);
        }
    }

    fn note_files_dropped(&mut self, paths: Vec<std::path::PathBuf>) {
        if self.owns_window() && !paths.is_empty() {
            self.world.borrow_mut().window_files_dropped(paths);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::frame_png;

    fn size_of(png: &[u8]) -> (u32, u32) {
        let image = image::load_from_memory(png).unwrap();
        (image.width(), image.height())
    }

    #[test]
    fn capture_fits_longer_side_to_max_size() {
        let frame = (200, 100, vec![255; 200 * 100 * 4]);
        assert_eq!(
            size_of(&frame_png(frame.clone(), Some(50)).unwrap()),
            (50, 25)
        );
        assert_eq!(
            size_of(&frame_png(frame.clone(), Some(400)).unwrap()),
            (200, 100)
        );
        assert_eq!(size_of(&frame_png(frame, None).unwrap()), (200, 100));
        assert!(frame_png((2, 2, vec![0; 3]), None).is_err());
    }

    #[test]
    fn window_images_support_async_graph_loading() {
        use crate::app::asset_loader::touch_tests::LATE;
        use asterune_game_core::assets;
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = asterune_testkit::scratch_path("window-late");
        asterune_platform::fs::create_dir_all(root.join("volumes")).unwrap();
        asterune_platform::fs::write(root.join("volumes/Late.ktx2"), b"volume").unwrap();
        assets::set_project_root(Some(root));
        let late = "asset://volumes/Late.ktx2";
        assert_eq!(super::image(late), Err(assets::made_count()));

        let pixels = [[10, 200, 30, 255], [0, 0, 255, 128]];
        let graph = asterune_texture::dds_with_mips(
            asterune_texture::Format::Rgba8,
            2,
            1,
            pixels.as_flattened(),
        );
        *LATE.lock().unwrap() = graph;
        let picture = super::image(late).unwrap().unwrap();
        assert_eq!(picture.dimensions(), (2, 1));
        assert_eq!(picture.into_raw(), pixels.as_flattened());
        *LATE.lock().unwrap() = None;
        assets::set_project_root(None);
    }
}
