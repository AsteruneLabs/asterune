use std::sync::Arc;

use crate::providers::platform::{
    NoPlatform, OverlayPage, PlatformEvent, PlatformProvider, PlatformUser,
};
use crate::world::model::{EventLog, World};

const MAX_PRESENCE_KEY: usize = 64;
const MAX_PRESENCE_VALUE: usize = 256;

pub(crate) struct PlatformState {
    provider: Arc<dyn PlatformProvider>,
    overlay_open: bool,
    events: EventLog<PlatformEvent>,
}

impl Default for PlatformState {
    fn default() -> Self {
        Self {
            provider: Arc::new(NoPlatform),
            overlay_open: false,
            events: EventLog::default(),
        }
    }
}

fn refused(operation: &'static str, reason: impl Into<String>) -> crate::world_api::WorldError {
    crate::world_api::WorldError::Refused {
        operation,
        reason: reason.into(),
    }
}

type Answer<T> = Result<T, crate::world_api::WorldError>;

impl World {
    pub fn use_platform(&mut self, provider: Arc<dyn PlatformProvider>) {
        self.platform.provider = provider;
    }

    pub fn platform_name(&self) -> Option<String> {
        self.platform.provider.name().map(str::to_owned)
    }

    pub fn platform_user(&self) -> Option<PlatformUser> {
        self.platform.provider.user()
    }

    pub fn unlock_achievement(&mut self, id: &str) -> Answer<bool> {
        if id.trim().is_empty() {
            return Err(refused(
                "GamePlatform:UnlockAchievement",
                "names no achievement",
            ));
        }
        self.platform
            .provider
            .unlock_achievement(id)
            .map_err(|why| refused("GamePlatform:UnlockAchievement", why))
    }

    pub fn achievement_unlocked(&self, id: &str) -> Option<bool> {
        self.platform.provider.achievement(id)
    }

    pub fn clear_achievement(&mut self, id: &str) -> Answer<()> {
        self.platform
            .provider
            .clear_achievement(id)
            .map_err(|why| refused("GamePlatform:ClearAchievement", why))
    }

    pub fn set_presence(&mut self, key: &str, value: Option<&str>) -> Answer<()> {
        if key.is_empty() || key.len() > MAX_PRESENCE_KEY {
            return Err(refused(
                "GamePlatform:SetPresence",
                format!("a key is 1 to {MAX_PRESENCE_KEY} bytes"),
            ));
        }
        if value.is_some_and(|value| value.len() > MAX_PRESENCE_VALUE) {
            return Err(refused(
                "GamePlatform:SetPresence",
                format!("a value is at most {MAX_PRESENCE_VALUE} bytes"),
            ));
        }
        self.platform
            .provider
            .set_presence(key, value)
            .map_err(|why| refused("GamePlatform:SetPresence", why))
    }

    pub fn open_overlay(&mut self, page: OverlayPage) -> bool {
        self.platform.provider.open_overlay(page)
    }

    pub fn overlay_open(&self) -> bool {
        self.platform.overlay_open
    }

    pub fn poll_platform(&mut self) {
        for event in self.platform.provider.poll() {
            let PlatformEvent::OverlayChanged(open) = event;
            self.platform.overlay_open = open;
            self.platform.events.push(event);
        }
    }

    pub fn platform_events(&self) -> &EventLog<PlatformEvent> {
        &self.platform.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::platform::MemoryPlatform;

    #[test]
    fn unlock_reports_first_time_only() {
        let mut world = World::new();
        world.use_platform(Arc::new(MemoryPlatform::new("Test", &["WIN"])));
        assert_eq!(world.achievement_unlocked("WIN"), Some(false));
        assert!(world.unlock_achievement("WIN").unwrap());
        assert!(!world.unlock_achievement("WIN").unwrap());
        assert_eq!(world.achievement_unlocked("WIN"), Some(true));
        let error = world.unlock_achievement("LOSE").unwrap_err().to_string();
        assert!(error.contains("no achievement 'LOSE'"), "{error}");
    }

    #[test]
    fn missing_platform_returns_defaults() {
        let mut world = World::new();
        assert_eq!(world.platform_name(), None);
        assert!(!world.unlock_achievement("WIN").unwrap());
        assert_eq!(world.achievement_unlocked("WIN"), None);
        world.set_presence("status", Some("In menus")).unwrap();
        assert!(!world.open_overlay(OverlayPage::Friends));
    }

    #[test]
    fn presence_limits_refused() {
        let mut world = World::new();
        assert!(world.set_presence("", Some("x")).is_err());
        assert!(
            world
                .set_presence("status", Some(&"x".repeat(257)))
                .is_err()
        );
        assert!(
            world
                .set_presence(&"k".repeat(64), Some(&"x".repeat(256)))
                .is_ok()
        );
    }

    #[test]
    fn overlay_state_follows_platform_events() {
        let platform = Arc::new(MemoryPlatform::new("Test", &[]));
        let mut world = World::new();
        world.use_platform(platform.clone());
        assert!(world.open_overlay(OverlayPage::Achievements));
        assert!(!world.overlay_open(), "known only once polled");
        world.poll_platform();
        assert!(world.overlay_open());
        platform.close_overlay();
        world.poll_platform();
        assert!(!world.overlay_open());
        let events: Vec<_> = world.platform_events().since(0).cloned().collect();
        assert_eq!(
            events,
            [
                PlatformEvent::OverlayChanged(true),
                PlatformEvent::OverlayChanged(false)
            ]
        );
    }
}
