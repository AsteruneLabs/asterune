use parking_lot::Mutex;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayPage {
    Friends,
    Achievements,
    Community,
    Players,
    Settings,
    Stats,
}

impl OverlayPage {
    pub const ALL: [Self; 6] = [
        Self::Friends,
        Self::Achievements,
        Self::Community,
        Self::Players,
        Self::Settings,
        Self::Stats,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Friends => "Friends",
            Self::Achievements => "Achievements",
            Self::Community => "Community",
            Self::Players => "Players",
            Self::Settings => "Settings",
            Self::Stats => "Stats",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|page| page.name().eq_ignore_ascii_case(text))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformUser {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlatformEvent {
    OverlayChanged(bool),
}

pub trait PlatformProvider: Send + Sync {
    fn name(&self) -> Option<&str>;

    fn user(&self) -> Option<PlatformUser>;

    fn unlock_achievement(&self, id: &str) -> Result<bool, String>;

    fn achievement(&self, id: &str) -> Option<bool>;

    fn clear_achievement(&self, id: &str) -> Result<(), String>;

    fn set_presence(&self, key: &str, value: Option<&str>) -> Result<(), String>;

    fn open_overlay(&self, page: OverlayPage) -> bool;

    fn poll(&self) -> Vec<PlatformEvent>;
}

pub struct NoPlatform;

impl PlatformProvider for NoPlatform {
    fn name(&self) -> Option<&str> {
        None
    }

    fn user(&self) -> Option<PlatformUser> {
        None
    }

    fn unlock_achievement(&self, _: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn achievement(&self, _: &str) -> Option<bool> {
        None
    }

    fn clear_achievement(&self, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn set_presence(&self, _: &str, _: Option<&str>) -> Result<(), String> {
        Ok(())
    }

    fn open_overlay(&self, _: OverlayPage) -> bool {
        false
    }

    fn poll(&self) -> Vec<PlatformEvent> {
        Vec::new()
    }
}

pub struct MemoryPlatform {
    name: String,
    user: Option<PlatformUser>,
    state: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    known: BTreeSet<String>,
    unlocked: BTreeSet<String>,
    presence: BTreeMap<String, String>,
    overlay: Option<OverlayPage>,
    events: Vec<PlatformEvent>,
}

impl MemoryPlatform {
    pub fn new(name: &str, achievements: &[&str]) -> Self {
        Self {
            name: name.to_owned(),
            user: Some(PlatformUser {
                id: "1".into(),
                name: "Player".into(),
            }),
            state: Mutex::new(MemoryState {
                known: achievements.iter().map(|id| (*id).to_owned()).collect(),
                ..Default::default()
            }),
        }
    }

    pub fn presence(&self) -> BTreeMap<String, String> {
        self.state.lock().presence.clone()
    }

    pub fn unlocked(&self) -> Vec<String> {
        self.state.lock().unlocked.iter().cloned().collect()
    }

    pub fn overlay(&self) -> Option<OverlayPage> {
        self.state.lock().overlay
    }

    pub fn close_overlay(&self) {
        let mut state = self.state.lock();
        if state.overlay.take().is_some() {
            state.events.push(PlatformEvent::OverlayChanged(false));
        }
    }
}

impl PlatformProvider for MemoryPlatform {
    fn name(&self) -> Option<&str> {
        Some(&self.name)
    }

    fn user(&self) -> Option<PlatformUser> {
        self.user.clone()
    }

    fn unlock_achievement(&self, id: &str) -> Result<bool, String> {
        let mut state = self.state.lock();
        if !state.known.contains(id) {
            return Err(format!("{} has no achievement '{id}'", self.name));
        }
        Ok(state.unlocked.insert(id.to_owned()))
    }

    fn achievement(&self, id: &str) -> Option<bool> {
        let state = self.state.lock();
        state
            .known
            .contains(id)
            .then(|| state.unlocked.contains(id))
    }

    fn clear_achievement(&self, id: &str) -> Result<(), String> {
        let mut state = self.state.lock();
        if !state.known.contains(id) {
            return Err(format!("{} has no achievement '{id}'", self.name));
        }
        state.unlocked.remove(id);
        Ok(())
    }

    fn set_presence(&self, key: &str, value: Option<&str>) -> Result<(), String> {
        let mut state = self.state.lock();
        match value {
            Some(value) => state.presence.insert(key.to_owned(), value.to_owned()),
            None => state.presence.remove(key),
        };
        Ok(())
    }

    fn open_overlay(&self, page: OverlayPage) -> bool {
        let mut state = self.state.lock();
        if state.overlay.replace(page).is_none() {
            state.events.push(PlatformEvent::OverlayChanged(true));
        }
        true
    }

    fn poll(&self) -> Vec<PlatformEvent> {
        std::mem::take(&mut self.state.lock().events)
    }
}
