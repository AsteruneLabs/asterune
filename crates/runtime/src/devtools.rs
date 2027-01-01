use std::sync::Mutex;

use serde::Deserialize;
use serde_json::{Value, json};

pub const DEBUG_VIEWS: &[(u32, &str)] = &[
    (0, "Lit"),
    (VIEW_UNLIT, "Unlit"),
    (VIEW_WIREFRAME, "Wireframe"),
    (VIEW_LIT_WIREFRAME, "Lit + wireframe"),
    (4, "Albedo"),
    (3, "Normals"),
    (7, "Roughness"),
    (VIEW_VERTEX_COLORS, "Vertex colours"),
    (VIEW_MATERIAL_IDS, "Material IDs"),
    (VIEW_UV_CHECKER, "UV checker"),
    (VIEW_TEXEL_DENSITY, "Texel density"),
    (VIEW_LIGHTMAP_DENSITY, "Lightmap density"),
    (VIEW_LOD, "LOD"),
    (VIEW_TRIANGLE_DENSITY, "Triangle density"),
    (VIEW_OVERDRAW, "Overdraw"),
    (VIEW_COLLISION, "Collision"),
    (VIEW_PHYSICS_SLEEP, "Physics bodies"),
    (5, "Lighting only"),
    (13, "Indirect light"),
    (14, "Probe volume light"),
    (15, "Probe sky share"),
    (16, "Reflection probes"),
    (6, "Sky visibility"),
    (11, "Screen-space occlusion"),
    (12, "Screen bounce light"),
    (1, "Shadow cascades"),
    (2, "Sun shadow"),
    (9, "Local light shadows"),
    (10, "Motion vectors"),
];

pub const VIEW_UNLIT: u32 = 30;
pub const VIEW_UV_CHECKER: u32 = 31;
pub const VIEW_TEXEL_DENSITY: u32 = 32;
pub const VIEW_MATERIAL_IDS: u32 = 33;
pub const VIEW_VERTEX_COLORS: u32 = 34;
pub const VIEW_LIGHTMAP_DENSITY: u32 = 35;
pub const VIEW_OBJECT_TINT: u32 = 36;
pub const VIEW_WIREFRAME: u32 = 37;
pub const VIEW_LIT_WIREFRAME: u32 = 38;
pub const VIEW_OVERDRAW: u32 = 39;
pub const VIEW_COLLISION: u32 = 40;
pub const VIEW_LOD: u32 = 41;
pub const VIEW_TRIANGLE_DENSITY: u32 = 42;
pub const VIEW_PHYSICS_SLEEP: u32 = 43;
pub const VIEW_CLAY: u32 = 44;
pub const VIEW_BLACK: u32 = 45;

pub fn view_group(view: u32) -> &'static str {
    match view {
        0 | VIEW_UNLIT | VIEW_WIREFRAME | VIEW_LIT_WIREFRAME => "Shading",
        3 | 4 | 7 | VIEW_VERTEX_COLORS | VIEW_MATERIAL_IDS => "Surfaces",
        VIEW_UV_CHECKER | VIEW_TEXEL_DENSITY | VIEW_LIGHTMAP_DENSITY => "Textures",
        VIEW_LOD | VIEW_TRIANGLE_DENSITY | VIEW_OVERDRAW => "Geometry",
        VIEW_COLLISION | VIEW_PHYSICS_SLEEP => "Physics",
        5 | 6 | 11 | 12 | 13 | 14 | 15 | 16 => "Lighting",
        _ => "Renderer",
    }
}

pub fn shader_view(view: u32) -> u32 {
    match view {
        VIEW_WIREFRAME | VIEW_COLLISION => VIEW_CLAY,
        VIEW_LIT_WIREFRAME => 0,
        VIEW_OVERDRAW => VIEW_BLACK,
        VIEW_LOD | VIEW_TRIANGLE_DENSITY | VIEW_PHYSICS_SLEEP => VIEW_OBJECT_TINT,
        other => other,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewPass {
    Wireframe,
    Overdraw,
}

pub fn view_pass(view: u32) -> Option<ViewPass> {
    match view {
        VIEW_WIREFRAME | VIEW_LIT_WIREFRAME => Some(ViewPass::Wireframe),
        VIEW_OVERDRAW => Some(ViewPass::Overdraw),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewTint {
    Lod,
    TriangleDensity,
    PhysicsSleep,
}

pub fn view_tint(view: u32) -> Option<ViewTint> {
    match view {
        VIEW_LOD => Some(ViewTint::Lod),
        VIEW_TRIANGLE_DENSITY => Some(ViewTint::TriangleDensity),
        VIEW_PHYSICS_SLEEP => Some(ViewTint::PhysicsSleep),
        _ => None,
    }
}

pub fn view_shows_colliders(view: u32) -> bool {
    view == VIEW_COLLISION
}

pub mod tint {
    pub const LOD: [[f32; 3]; 4] = [
        [0.10, 0.75, 0.20],
        [0.90, 0.85, 0.10],
        [0.95, 0.45, 0.05],
        [0.85, 0.08, 0.08],
    ];
    pub const STATIC: [f32; 3] = [0.35, 0.35, 0.38];
    pub const ASLEEP: [f32; 3] = [0.10, 0.30, 0.90];
    pub const AWAKE: [f32; 3] = [0.95, 0.45, 0.05];
    pub const KINEMATIC: [f32; 3] = [0.60, 0.20, 0.85];

    pub fn density(triangles_per_pixel: f32) -> [f32; 3] {
        let t = ((triangles_per_pixel.max(1e-6).log10() + 1.0) / 1.0).clamp(0.0, 1.0);
        let green = [0.10, 0.75, 0.20];
        let red = [0.85, 0.08, 0.08];
        std::array::from_fn(|i| green[i] * (1.0 - t) + red[i] * t)
    }

    pub fn lod(level: usize) -> [f32; 3] {
        LOD[level.min(LOD.len() - 1)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    Fps,
    Unit,
    UnitGraph,
    Gpu,
    Game,
    Scene,
    Memory,
    Net,
}

impl Overlay {
    pub const ALL: [Overlay; 8] = [
        Self::Fps,
        Self::Unit,
        Self::UnitGraph,
        Self::Gpu,
        Self::Game,
        Self::Scene,
        Self::Memory,
        Self::Net,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fps => "fps",
            Self::Unit => "unit",
            Self::UnitGraph => "unitgraph",
            Self::Gpu => "gpu",
            Self::Game => "game",
            Self::Scene => "scene",
            Self::Memory => "memory",
            Self::Net => "net",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|overlay| overlay.name() == name)
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    pub enabled: bool,
    pub panel: bool,
    overlays: u16,
    pub debug_view: u32,
}

impl State {
    pub fn shows(&self, overlay: Overlay) -> bool {
        self.overlays & overlay.bit() != 0
    }

    pub fn overlays(&self) -> impl Iterator<Item = Overlay> + '_ {
        Overlay::ALL
            .into_iter()
            .filter(|overlay| self.shows(*overlay))
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "panel": self.panel,
            "overlays": self.overlays().map(Overlay::name).collect::<Vec<_>>(),
            "debugView": self.debug_view,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Console(Option<bool>),
    StartAt {
        position: [f32; 3],
        yaw: Option<f32>,
    },
}

#[derive(Default)]
struct Inner {
    state: State,
    revision: u64,
    actions: Vec<Action>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Patch {
    enabled: Option<bool>,
    panel: Option<bool>,
    /// Every overlay to show; the rest are hidden.
    overlays: Option<Vec<String>>,
    /// Toggles one overlay, as `stat <name>` does; `none` hides them all.
    stat: Option<String>,
    debug_view: Option<f64>,
    console: Option<Value>,
    start_at: Option<Vec<f32>>,
}

#[derive(Deserialize)]
struct Envelope {
    devtools: Value,
}

fn inner() -> std::sync::MutexGuard<'static, Inner> {
    static INNER: std::sync::OnceLock<Mutex<Inner>> = std::sync::OnceLock::new();
    INNER
        .get_or_init(|| {
            let mut inner = Inner::default();
            if let Some(text) = asterune_env::DEV_TOOLS.string() {
                inner.state.enabled = available();
                let patch = serde_json::from_str::<Value>(&text)
                    .map_err(|error| error.to_string())
                    .and_then(|value| apply_whole(&mut inner, &value));
                if let Err(error) = patch {
                    let name = asterune_env::DEV_TOOLS.name();
                    tracing::warn!("Invalid {name} ({error}): {text}");
                }
            }
            Mutex::new(inner)
        })
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn available() -> bool {
    crate::modules::has(crate::modules::LinkedModule::DevTools)
}

fn overlay(name: &str) -> Result<Overlay, String> {
    Overlay::parse(name).ok_or_else(|| {
        let known: Vec<_> = Overlay::ALL.iter().map(|overlay| overlay.name()).collect();
        format!("{name} is not a stat; try {}", known.join(", "))
    })
}

fn apply_to(inner: &mut Inner, value: &Value) -> Result<(), String> {
    let patch: Patch = serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let before = inner.state;
    let state = &mut inner.state;
    if let Some(enabled) = patch.enabled {
        state.enabled = enabled && available();
    }
    if let Some(panel) = patch.panel {
        state.panel = panel;
    }
    if let Some(names) = &patch.overlays {
        state.overlays = 0;
        for name in names {
            state.overlays |= overlay(name)?.bit();
        }
    }
    if let Some(name) = &patch.stat {
        if name.trim().eq_ignore_ascii_case("none") {
            state.overlays = 0;
        } else {
            state.overlays ^= overlay(name)?.bit();
        }
    }
    if let Some(view) = patch.debug_view {
        if !DEBUG_VIEWS
            .iter()
            .any(|(known, _)| f64::from(*known) == view)
        {
            return Err(format!("{view} is not a debug view"));
        }
        state.debug_view = view as u32;
    }
    if let Some(console) = &patch.console {
        inner.actions.push(Action::Console(match console {
            Value::Bool(on) => Some(*on),
            Value::String(text) if text == "toggle" => None,
            other => return Err(format!("{other} is not true, false or \"toggle\"")),
        }));
    }
    if let Some(at) = patch.start_at {
        if !matches!(at.len(), 3 | 4) {
            return Err("startAt is [x, y, z] or [x, y, z, yaw]".to_owned());
        }
        if !at.iter().all(|value| value.is_finite()) {
            return Err("startAt must be finite".to_owned());
        }
        inner.actions.push(Action::StartAt {
            position: [at[0], at[1], at[2]],
            yaw: at.get(3).copied(),
        });
    }
    if inner.state != before {
        inner.revision += 1;
    }
    Ok(())
}

fn apply_whole(inner: &mut Inner, patch: &Value) -> Result<(), String> {
    let mut draft = Inner {
        state: inner.state,
        revision: inner.revision,
        actions: Vec::new(),
    };
    apply_to(&mut draft, patch)?;
    inner.state = draft.state;
    inner.revision = draft.revision;
    inner.actions.append(&mut draft.actions);
    Ok(())
}

pub fn apply(patch: &Value) -> Result<(), String> {
    apply_whole(&mut inner(), patch)
}

pub fn validate(patch: &Value) -> Result<(), String> {
    apply_to(&mut Inner::default(), patch)
}

pub fn receive(record: &str) -> bool {
    if !record.starts_with("{\"devtools\"") {
        return false;
    }
    match serde_json::from_str::<Envelope>(record) {
        Ok(envelope) => {
            if let Err(error) = apply(&envelope.devtools) {
                tracing::warn!("Dev tools control rejected: {error}");
            }
        }
        Err(error) => tracing::warn!("Unreadable dev tools control line: {error}"),
    }
    true
}

pub fn state() -> State {
    snapshot().0
}

pub fn snapshot() -> (State, u64) {
    let inner = inner();
    let state = inner.state;
    if state.enabled {
        (state, inner.revision)
    } else {
        (State::default(), inner.revision)
    }
}

pub fn revision() -> u64 {
    inner().revision
}

pub fn take_actions() -> Vec<Action> {
    let mut inner = inner();
    let enabled = inner.state.enabled;
    let mut actions = std::mem::take(&mut inner.actions);
    if !enabled {
        actions.retain(|action| matches!(action, Action::StartAt { .. }));
    }
    actions
}

pub fn retry_start(position: [f32; 3], yaw: Option<f32>) {
    inner().actions.push(Action::StartAt { position, yaw });
}

pub fn debug_view() -> Option<u32> {
    let state = state();
    state.enabled.then_some(state.debug_view)
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    *inner() = Inner::default();
}

#[cfg(test)]
mod tests;
