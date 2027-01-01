use asterune_game_core::bundled::{BundledPackage, BundledRoot};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};

mod assets;
pub mod native;
pub use assets::{CONSOLE, CORE, DEVTOOLS, GAME_UI, SHELL, UI};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CoreRoot {
    CoreScripts,
    AstGui,
}

impl CoreRoot {
    pub const fn name(self) -> &'static str {
        match self {
            Self::CoreScripts => "CoreScripts",
            Self::AstGui => "AstGui",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CoreScriptDefault {
    pub id: &'static str,
    pub class: ClassId,
    pub runs_on: u8,
    pub name: &'static str,
    pub parent: Option<&'static str>,
    pub root: CoreRoot,
    pub source: &'static str,
}

pub const PACKAGES: [&BundledPackage; 2] = [&GAME_UI, &CORE];

fn rows_of(root: &'static BundledRoot) -> impl Iterator<Item = CoreScriptDefault> {
    let (core_root, top_is_row) = match root.at {
        [_, (name, _)] => (
            if *name == "AstGui" {
                CoreRoot::AstGui
            } else {
                CoreRoot::CoreScripts
            },
            false,
        ),
        _ => (CoreRoot::CoreScripts, true),
    };
    root.scripts().map(move |node| {
        let parent = match node.parent_path() {
            None => None,
            Some("") if top_is_row => Some(root.name()),
            Some("") => None,
            Some(path) => Some(path.rsplit('/').next().unwrap_or(path)),
        };
        CoreScriptDefault {
            id: node.id,
            class: node.class_id(),
            runs_on: node.runs_on,
            name: if node.path.is_empty() {
                root.name()
            } else {
                node.name()
            },
            parent,
            root: core_root,
            source: node.source.get(),
        }
    })
}

pub fn defaults() -> Vec<CoreScriptDefault> {
    defaults_except(&std::collections::HashSet::new())
}

pub fn defaults_except(deleted: &std::collections::HashSet<String>) -> Vec<CoreScriptDefault> {
    let all: Vec<CoreScriptDefault> = PACKAGES
        .iter()
        .flat_map(|package| package.roots.iter())
        .flat_map(rows_of)
        .collect();
    if deleted.is_empty() {
        return all;
    }
    let by_name: std::collections::HashMap<(CoreRoot, &str), &CoreScriptDefault> =
        all.iter().map(|row| ((row.root, row.name), row)).collect();
    let gone = |row: &CoreScriptDefault| {
        let mut at = Some(row);
        while let Some(current) = at {
            if deleted.contains(current.id) {
                return true;
            }
            at = current
                .parent
                .and_then(|parent| by_name.get(&(current.root, parent)).copied());
        }
        false
    };
    let kept: Vec<bool> = all.iter().map(|row| !gone(row)).collect();
    all.into_iter()
        .zip(kept)
        .filter_map(|(row, keep)| keep.then_some(row))
        .collect()
}

pub fn baseline() -> String {
    static BASELINE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BASELINE
        .get_or_init(|| {
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            for row in defaults() {
                hasher.update(row.id.as_bytes());
                hasher.update([0]);
                hasher.update(row.source.as_bytes());
                hasher.update([0]);
            }
            format!("sha256:{}", hex::encode(hasher.finalize()))
        })
        .clone()
}

pub fn source_hash(source: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{}", hex::encode(Sha256::digest(source.as_bytes())))
}

pub const OVERLAY_ATTRIBUTE: &str = "CoreOverlay";

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreOverlay {
    pub schema_version: u16,
    #[serde(default)]
    pub baseline: String,
    #[serde(default)]
    pub deleted: Vec<String>,
    #[serde(default)]
    pub overrides: std::collections::BTreeMap<String, CoreOverride>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreOverride {
    pub base_hash: String,
    #[serde(default)]
    pub base_source: String,
}

impl CoreOverlay {
    pub const SCHEMA_VERSION: u16 = 1;

    pub fn new() -> Self {
        Self {
            schema_version: Self::SCHEMA_VERSION,
            baseline: baseline(),
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.deleted.is_empty() && self.overrides.is_empty()
    }

    pub fn deleted_set(&self) -> std::collections::HashSet<String> {
        self.deleted.iter().cloned().collect()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("the overlay is plain JSON")
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let overlay: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        if overlay.schema_version > Self::SCHEMA_VERSION {
            return Err(format!(
                "core overlay schema {} is newer than this engine reads ({})",
                overlay.schema_version,
                Self::SCHEMA_VERSION
            ));
        }
        Ok(overlay)
    }

    pub fn read(arena: &InstanceArena, engine_ui: InstanceId) -> Option<Self> {
        match Self::state(arena, engine_ui) {
            OverlayState::Known(overlay) => Some(overlay),
            OverlayState::Absent => None,
            OverlayState::Unsupported { reason, .. } => {
                tracing::warn!(
                    "EngineUI.{OVERLAY_ATTRIBUTE} was written by a newer Asterune and cannot be read ({reason}); reinstalling default core scripts"
                );
                None
            }
        }
    }

    pub fn state(arena: &InstanceArena, engine_ui: InstanceId) -> OverlayState {
        let Some(asterune_game_core::reflection::Variant::String(json)) =
            arena.attribute(engine_ui, OVERLAY_ATTRIBUTE)
        else {
            return OverlayState::Absent;
        };
        match Self::from_json(json) {
            Ok(overlay) => OverlayState::Known(overlay),
            Err(reason) => OverlayState::Unsupported {
                json: json.clone(),
                reason,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayState {
    Absent,
    Known(CoreOverlay),
    Unsupported { json: String, reason: String },
}

impl OverlayState {
    pub fn known(&self) -> Option<&CoreOverlay> {
        match self {
            Self::Known(overlay) => Some(overlay),
            _ => None,
        }
    }

    pub fn refusal(&self) -> Option<String> {
        match self {
            Self::Unsupported { reason, .. } => Some(format!(
                "this project records something about the engine's core scripts that this Asterune \
                 does not read ({reason}). Its `EngineUI.{OVERLAY_ATTRIBUTE}` is left exactly as it \
                 is; open the project in a newer Asterune Studio to change its core scripts"
            )),
            _ => None,
        }
    }
}

#[cfg(all(test, feature = "astra"))]
mod astra_twins_tests;
#[cfg(test)]
mod interface_check_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_script_parents_share_root() {
        let rows = defaults();
        for row in &rows {
            if let Some(parent) = row.parent {
                assert!(
                    rows.iter()
                        .any(|other| other.name == parent && other.root == row.root),
                    "{} names parent {parent}, which is not declared under {:?}",
                    row.name,
                    row.root
                );
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for row in &rows {
            assert!(
                seen.insert((row.root, row.parent, row.name)),
                "{} is declared twice",
                row.name
            );
            assert!(!row.id.is_empty(), "{} has no stable id", row.name);
            assert!(
                ids.insert(row.id),
                "{} has the same id as another row",
                row.name
            );
        }
        assert!(
            rows.iter()
                .any(|row| row.root == CoreRoot::AstGui && row.name == "StarterScript")
        );
        assert!(rows.iter().any(|row| row.name == "GameUI"));
        assert!(!rows.iter().any(|row| row.name == "AsteruneUI"));
    }

    #[test]
    fn tombstone_removes_row_and_children() {
        let deleted: std::collections::HashSet<String> =
            ["@asterune/core/CoreScripts/TopbarController".to_owned()]
                .into_iter()
                .collect();
        let rows = defaults_except(&deleted);
        assert!(!rows.iter().any(|row| row.name == "TopbarController"));
        assert!(
            !rows.iter().any(|row| row.name == "TopbarView"),
            "a child of a deleted row is not declared"
        );
        assert!(
            rows.iter().any(|row| row.name == "ChatController"),
            "and nothing else moved"
        );
        assert_eq!(
            defaults_except(&std::collections::HashSet::new()).len(),
            defaults().len()
        );
        let stranger: std::collections::HashSet<String> =
            ["core.not.a.row".to_owned()].into_iter().collect();
        assert_eq!(defaults_except(&stranger).len(), defaults().len());
    }

    #[test]
    fn overlay_round_trips_and_rejects_future_schema() {
        let mut overlay = CoreOverlay::new();
        assert!(overlay.is_empty());
        assert_eq!(overlay.baseline, baseline());
        overlay
            .deleted
            .push("@asterune/core/CoreScripts/TopbarController/TopbarView".to_owned());
        overlay.overrides.insert(
            "@asterune/core/CoreScripts/ChatController".to_owned(),
            CoreOverride {
                base_hash: source_hash("-- old"),
                base_source: "-- old".to_owned(),
            },
        );
        assert!(!overlay.is_empty());
        let json = overlay.to_json();
        assert_eq!(CoreOverlay::from_json(&json).unwrap(), overlay);
        assert!(json.contains("\"schemaVersion\""), "{json}");
        assert!(
            overlay
                .deleted_set()
                .contains("@asterune/core/CoreScripts/TopbarController/TopbarView")
        );

        assert!(CoreOverlay::from_json("not json").is_err());
        let future = json.replace("\"schemaVersion\":1", "\"schemaVersion\":999");
        let error = CoreOverlay::from_json(&future).unwrap_err();
        assert!(error.contains("999"), "{error}");
    }

    #[test]
    fn unreadable_overlay_distinct_from_absent() {
        use asterune_game_core::instance::ClassId;
        let mut arena = asterune_game_core::datamodel::DataModel::new(
            asterune_game_core::datamodel::RuntimeContext::Client,
        )
        .instances;
        let engine_ui = arena
            .iter()
            .find(|node| node.class == ClassId::EngineUI)
            .map(|node| node.id)
            .unwrap();
        assert_eq!(CoreOverlay::state(&arena, engine_ui), OverlayState::Absent);
        assert!(CoreOverlay::state(&arena, engine_ui).refusal().is_none());

        let mut overlay = CoreOverlay::new();
        overlay
            .deleted
            .push("@asterune/core/CoreScripts/TopbarController/TopbarView".to_owned());
        let future = overlay
            .to_json()
            .replace("\"schemaVersion\":1", "\"schemaVersion\":97");
        arena
            .set_attribute(
                engine_ui,
                OVERLAY_ATTRIBUTE,
                asterune_game_core::reflection::Variant::String(future.clone()),
            )
            .unwrap();

        match CoreOverlay::state(&arena, engine_ui) {
            OverlayState::Unsupported { json, reason } => {
                assert_eq!(json, future, "the text a newer Asterune wrote was not kept");
                assert!(reason.contains("97"), "{reason}");
            }
            other => panic!("a schema from the future read as {other:?}"),
        }
        assert!(
            CoreOverlay::state(&arena, engine_ui)
                .refusal()
                .is_some_and(|text| text.contains("newer")),
            "an editor is not told why it cannot change the defaults"
        );
        assert!(CoreOverlay::state(&arena, engine_ui).known().is_none());
        assert!(CoreOverlay::read(&arena, engine_ui).is_none());
    }
}
