use asterune_platform::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use winit::window::Window;

pub const GAME_KEY: &str = "window";
pub const STUDIO_KEY: &str = "studioWindow";
pub const STUDIO_HOME_KEY: &str = "studioHomeWindow";

/// How much of a restored window's title area must stay on its monitor for
/// its position to be kept, in physical pixels.
const VISIBLE_TITLE: i64 = 64;
const TITLE_HEIGHT: i64 = 32;
const DEBOUNCE: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowPlacement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[i32; 2]>,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: Option<String>,
    pub position: [i32; 2],
    pub size: [u32; 2],
    pub scale: f64,
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Restored {
    pub size: [f64; 2],
    pub position: Option<[i32; 2]>,
    pub maximized: bool,
    pub fullscreen: bool,
    pub monitor: Option<usize>,
}

pub fn restore(
    saved: Option<&WindowPlacement>,
    monitors: &[Monitor],
    default_size: [f64; 2],
) -> Restored {
    let primary = monitors
        .iter()
        .position(|monitor| monitor.primary)
        .or((!monitors.is_empty()).then_some(0));
    let named = saved
        .and_then(|saved| saved.monitor.as_deref())
        .and_then(|name| {
            monitors
                .iter()
                .position(|monitor| monitor.name.as_deref() == Some(name))
        });
    let monitor = named.or(primary);
    let size = saved
        .and_then(|saved| saved.size)
        .map_or(default_size, |[width, height]| {
            [f64::from(width), f64::from(height)]
        });
    let Some(index) = monitor else {
        return Restored {
            size,
            position: saved.and_then(|saved| saved.position),
            maximized: saved.is_some_and(|saved| saved.maximized),
            fullscreen: saved.is_some_and(|saved| saved.fullscreen),
            monitor: None,
        };
    };
    let screen = &monitors[index];
    let scale = screen.scale.max(0.1);
    let width = (size[0] * scale)
        .round()
        .clamp(1.0, f64::from(screen.size[0].max(1)));
    let height = (size[1] * scale)
        .round()
        .clamp(1.0, f64::from(screen.size[1].max(1)));
    let physical = [width as i64, height as i64];
    let kept = saved
        .filter(|_| named.is_some())
        .and_then(|saved| saved.position)
        .filter(|position| title_shows(*position, physical, screen));
    let position = kept.unwrap_or_else(|| centred(physical, screen));
    Restored {
        size: [width / scale, height / scale],
        position: Some(position),
        maximized: saved.is_some_and(|saved| saved.maximized),
        fullscreen: saved.is_some_and(|saved| saved.fullscreen),
        monitor,
    }
}

fn title_shows(position: [i32; 2], size: [i64; 2], screen: &Monitor) -> bool {
    let (left, top) = (i64::from(position[0]), i64::from(position[1]));
    let (screen_left, screen_top) = (i64::from(screen.position[0]), i64::from(screen.position[1]));
    let screen_right = screen_left + i64::from(screen.size[0]);
    let screen_bottom = screen_top + i64::from(screen.size[1]);
    let across = (left + size[0]).min(screen_right) - left.max(screen_left);
    across >= VISIBLE_TITLE && top >= screen_top && top + TITLE_HEIGHT <= screen_bottom
}

fn centred(size: [i64; 2], screen: &Monitor) -> [i32; 2] {
    let x = i64::from(screen.position[0]) + (i64::from(screen.size[0]) - size[0]).max(0) / 2;
    let y = i64::from(screen.position[1]) + (i64::from(screen.size[1]) - size[1]).max(0) / 2;
    [x as i32, y as i32]
}

pub fn allowed(headless: bool, embedded: bool, headset: bool) -> bool {
    allowed_with(
        headless,
        embedded,
        headset,
        asterune_env::RESOLUTION.string().is_some(),
    )
}

fn allowed_with(headless: bool, embedded: bool, headset: bool, resolution_override: bool) -> bool {
    !(headless || embedded || headset || resolution_override)
}

pub fn monitors(event_loop: &winit::event_loop::ActiveEventLoop) -> Vec<Monitor> {
    let primary = event_loop.primary_monitor();
    event_loop
        .available_monitors()
        .map(|handle| Monitor {
            name: handle.name(),
            position: [handle.position().x, handle.position().y],
            size: [handle.size().width, handle.size().height],
            scale: handle.scale_factor(),
            primary: primary.as_ref() == Some(&handle),
        })
        .collect()
}

pub fn saved(key: &str) -> Option<WindowPlacement> {
    let stored = crate::settings::player::stored(key)?;
    serde_json::from_value(stored).ok()
}

pub fn apply_to_attributes(
    attributes: winit::window::WindowAttributes,
    restored: &Restored,
    wayland: bool,
) -> winit::window::WindowAttributes {
    let mut attributes = attributes.with_inner_size(winit::dpi::LogicalSize::new(
        restored.size[0],
        restored.size[1],
    ));
    if wayland {
        attributes = if restored.fullscreen {
            attributes.with_fullscreen(Some(winit::window::Fullscreen::Borderless(None)))
        } else {
            attributes.with_maximized(restored.maximized)
        };
    }
    match restored.position {
        Some([x, y]) => attributes.with_position(winit::dpi::PhysicalPosition::new(x, y)),
        None => attributes,
    }
}

pub fn apply_after_creation(window: &Window, restored: &Restored, wayland: bool) {
    if wayland {
        return;
    }
    if restored.fullscreen {
        window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(
            window.current_monitor(),
        )));
    } else if restored.maximized {
        window.set_maximized(true);
    }
}

pub struct PlacementMemory {
    key: &'static str,
    changed_at: Option<Instant>,
    last: WindowPlacement,
}

impl PlacementMemory {
    pub fn new(key: &'static str, window: &Window) -> Self {
        let last = saved(key).unwrap_or_default();
        let mut memory = Self {
            key,
            changed_at: None,
            last,
        };
        memory.last = memory.capture(window);
        memory
    }

    pub fn note_change(&mut self, now: Instant) {
        self.changed_at.get_or_insert(now);
    }

    pub fn tick(&mut self, now: Instant, window: &Window) {
        if let Some(changed) = self.changed_at
            && now.duration_since(changed) >= DEBOUNCE
        {
            self.changed_at = None;
            self.save(window, false);
        }
    }

    pub fn save_now(&mut self, window: &Window) {
        self.changed_at = None;
        self.save(window, true);
    }

    fn save(&mut self, window: &Window, flush: bool) {
        let placement = self.capture(window);
        if placement != self.last
            && let Ok(value) = serde_json::to_value(&placement)
        {
            crate::settings::player::store_deferred(self.key, value);
            self.last = placement;
        }
        if flush {
            crate::settings::player::flush();
        }
    }

    fn capture(&self, window: &Window) -> WindowPlacement {
        let maximized = window.is_maximized();
        let fullscreen = window.fullscreen().is_some();
        let monitor = window.current_monitor().and_then(|monitor| monitor.name());
        let mut placement = WindowPlacement {
            maximized,
            fullscreen,
            monitor: monitor.or_else(|| self.last.monitor.clone()),
            ..self.last.clone()
        };
        if !maximized && !fullscreen {
            let size = window.inner_size().to_logical::<f64>(window.scale_factor());
            placement.size = Some([size.width.round() as u32, size.height.round() as u32]);
            placement.position = window
                .outer_position()
                .ok()
                .map(|position| [position.x, position.y]);
        }
        placement
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, position: [i32; 2], size: [u32; 2], primary: bool) -> Monitor {
        Monitor {
            name: Some(name.to_owned()),
            position,
            size,
            scale: 1.0,
            primary,
        }
    }

    fn placed(monitor: &str, position: [i32; 2], size: [u32; 2]) -> WindowPlacement {
        WindowPlacement {
            size: Some(size),
            position: Some(position),
            monitor: Some(monitor.to_owned()),
            ..WindowPlacement::default()
        }
    }

    #[test]
    fn wayland_window_opens_in_restored_state() {
        let opened = |maximized, fullscreen, wayland| {
            let restored = Restored {
                size: [800.0, 600.0],
                position: None,
                maximized,
                fullscreen,
                monitor: None,
            };
            let attributes = winit::window::WindowAttributes::default();
            let attributes = apply_to_attributes(attributes, &restored, wayland);
            (attributes.maximized, attributes.fullscreen.is_some())
        };
        assert_eq!(opened(true, false, true), (true, false));
        assert_eq!(opened(true, true, true), (false, true));
        assert_eq!(opened(false, false, true), (false, false));
        assert_eq!(opened(true, true, false), (false, false));
    }

    #[test]
    fn placement_kept_when_title_on_monitor() {
        let monitors = [monitor("A", [0, 0], [1920, 1080], true)];
        let saved = placed("A", [100, 50], [800, 600]);
        let restored = restore(Some(&saved), &monitors, [1280.0, 720.0]);
        assert_eq!(restored.position, Some([100, 50]));
        assert_eq!(restored.size, [800.0, 600.0]);
        assert_eq!(restored.monitor, Some(0));
    }

    #[test]
    fn placement_offscreen_recentres() {
        let monitors = [monitor("A", [0, 0], [1920, 1080], true)];
        let saved = placed("A", [1880, 100], [800, 600]);
        let restored = restore(Some(&saved), &monitors, [1280.0, 720.0]);
        assert_eq!(restored.position, Some([560, 240]));
        let saved = placed("A", [100, -20], [800, 600]);
        let restored = restore(Some(&saved), &monitors, [1280.0, 720.0]);
        assert_eq!(restored.position, Some([560, 240]));
    }

    #[test]
    fn placement_missing_monitor_uses_primary() {
        let monitors = [
            monitor("Left", [-1280, 0], [1280, 1024], false),
            monitor("Main", [0, 0], [2560, 1440], true),
        ];
        let saved = placed("Gone", [3000, 100], [1000, 700]);
        let restored = restore(Some(&saved), &monitors, [1280.0, 720.0]);
        assert_eq!(restored.monitor, Some(1));
        assert_eq!(restored.position, Some([780, 370]));
        assert_eq!(restored.size, [1000.0, 700.0]);
    }

    #[test]
    fn placement_size_clamped_to_monitor() {
        let monitors = [Monitor {
            scale: 2.0,
            ..monitor("Laptop", [0, 0], [2880, 1800], true)
        }];
        let saved = placed("Laptop", [0, 0], [2000, 1200]);
        let restored = restore(Some(&saved), &monitors, [1280.0, 720.0]);
        assert_eq!(restored.size, [1440.0, 900.0]);
        assert_eq!(restored.position, Some([0, 0]));
    }

    #[test]
    fn placement_unsaved_centres_default_size() {
        let monitors = [monitor("A", [0, 0], [1920, 1080], true)];
        let restored = restore(None, &monitors, [1280.0, 720.0]);
        assert_eq!(restored.size, [1280.0, 720.0]);
        assert_eq!(restored.position, Some([320, 180]));
        assert!(!restored.maximized && !restored.fullscreen);
    }

    #[test]
    fn placement_restores_maximized_and_fullscreen() {
        let monitors = [monitor("A", [0, 0], [1920, 1080], true)];
        let saved = WindowPlacement {
            maximized: true,
            ..placed("A", [10, 10], [800, 600])
        };
        assert!(restore(Some(&saved), &monitors, [1280.0, 720.0]).maximized);
        let saved = WindowPlacement {
            fullscreen: true,
            ..saved
        };
        assert!(restore(Some(&saved), &monitors, [1280.0, 720.0]).fullscreen);
    }

    #[test]
    fn resolution_override_skips_placement() {
        assert!(allowed_with(false, false, false, false));
        assert!(!allowed_with(false, false, false, true));
        assert!(!allowed_with(true, false, false, false));
        assert!(!allowed_with(false, true, false, false));
        assert!(!allowed_with(false, false, true, false));
    }

    #[test]
    fn placement_round_trips_through_json() {
        let saved = WindowPlacement {
            maximized: true,
            ..placed("DP-1", [-5, 30], [1024, 768])
        };
        let value = serde_json::to_value(&saved).unwrap();
        assert_eq!(value["size"], serde_json::json!([1024, 768]));
        assert_eq!(
            serde_json::from_value::<WindowPlacement>(value).unwrap(),
            saved
        );
    }
}
