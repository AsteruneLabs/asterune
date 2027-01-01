use std::path::Path;

use asterune_game_core::project_settings::{self, SCHEMA, SettingKind, SettingsLayers};
use asterune_game_core::reflection::Variant;
use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum GameValue {
    Boolean { value: bool },
    Number { value: f64 },
    Choice { value: String, choices: Vec<String> },
    Text { value: String },
    Color { value: [f32; 3] },
    Vector2 { value: [f32; 2] },
    Vector3 { value: [f32; 3] },
    ReadOnly { value: String },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct GameSetting {
    id: String,
    member: String,
    service: String,
    value_type: String,
    docs: String,
    live: bool,
    stored: GameValue,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct GameGroup {
    service: String,
    settings: Vec<GameSetting>,
}

fn stored(kind: SettingKind, value: &Variant) -> GameValue {
    match (kind, value) {
        (SettingKind::Choice(words), Variant::String(value)) => GameValue::Choice {
            value: value.clone(),
            choices: words.iter().map(|word| (*word).to_owned()).collect(),
        },
        (SettingKind::Names, Variant::String(value)) => GameValue::Text {
            value: value.lines().collect::<Vec<_>>().join(", "),
        },
        (_, Variant::Bool(value)) => GameValue::Boolean { value: *value },
        (_, Variant::Int(value)) => GameValue::Number {
            value: *value as f64,
        },
        (_, Variant::Float(value)) => GameValue::Number { value: *value },
        (_, Variant::Vector3(value)) => GameValue::Vector3 { value: *value },
        (_, Variant::String(value)) => GameValue::Text {
            value: value.clone(),
        },
        (_, other) => GameValue::ReadOnly {
            value: format!("{other:?}"),
        },
    }
}

fn floats<const N: usize>(text: &str) -> Option<[f32; N]> {
    let parts: Vec<f32> = text
        .split(',')
        .map(|part| part.trim().parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn parse(kind: SettingKind, value: &Value) -> Option<Variant> {
    Some(match kind {
        SettingKind::Bool => Variant::Bool(value.as_bool()?),
        SettingKind::Integer { .. } => Variant::Int(value.as_f64()?.round() as i64),
        SettingKind::Number { .. } => {
            Variant::Float(value.as_f64().filter(|value| value.is_finite())?)
        }
        SettingKind::Vector3 => Variant::Vector3(floats(value.as_str()?)?),
        SettingKind::Choice(_) => Variant::String(value.as_str()?.to_owned()),
        SettingKind::Names => Variant::String(
            value
                .as_str()?
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    })
}

pub(super) fn game_settings_state(root: &Path) -> Vec<GameGroup> {
    let (layers, _) = SettingsLayers::read_project(root);
    let values = layers.resolve(project_settings::Platform::Desktop);
    let mut groups: Vec<GameGroup> = Vec::new();
    for (index, spec) in SCHEMA.iter().enumerate() {
        if spec.user {
            continue;
        }
        let row = GameSetting {
            id: spec.id.to_owned(),
            member: spec.name.to_owned(),
            service: spec.category.to_owned(),
            value_type: spec.astra_type(),
            docs: spec.docs.to_owned(),
            live: spec.live,
            stored: stored(spec.kind, values.value(index)),
        };
        match groups
            .iter_mut()
            .find(|group| group.service == spec.category)
        {
            Some(group) => group.settings.push(row),
            None => groups.push(GameGroup {
                service: spec.category.to_owned(),
                settings: vec![row],
            }),
        }
    }
    groups
}

pub(super) fn set_game_setting(root: &Path, id: &str, value: &Value) -> Result<(), String> {
    let (_, spec) =
        project_settings::find(id).ok_or_else(|| format!("Unknown project setting: {id}"))?;
    if spec.user {
        return Err(format!(
            "{id} is a per-player setting stored on the player's device"
        ));
    }
    let parsed =
        parse(spec.kind, value).ok_or_else(|| format!("Invalid value for {}: {value}", spec.id))?;
    let accepted = spec
        .accept(&parsed)
        .ok_or_else(|| format!("Invalid value for {}: {value}", spec.id))?;
    let (mut layers, problems) = SettingsLayers::read_project(root);
    if let Some(problem) = problems.first() {
        return Err(format!("settings.json: {} {}", problem.at, problem.reason));
    }
    if accepted == spec_default(spec) {
        layers.project.remove(spec.id);
    } else {
        layers.project.insert(spec.id, accepted);
    }
    layers
        .write_project(root)
        .map_err(|error| error.to_string())
}

fn spec_default(spec: &project_settings::SettingSpec) -> Variant {
    let index = SCHEMA
        .iter()
        .position(|other| other.id == spec.id)
        .expect("a schema entry");
    SettingsLayers::default()
        .resolve(project_settings::Platform::Desktop)
        .value(index)
        .clone()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn settings_editor_writes_schema_fields_to_file() {
        let root = asterune_testkit::scratch_path("game-settings");
        asterune_platform::fs::create_dir_all(&root).unwrap();
        let state = game_settings_state(&root);
        let groups: Vec<&str> = state.iter().map(|group| group.service.as_str()).collect();
        assert!(
            groups.contains(&"Physics") && !groups.contains(&"Graphics"),
            "{groups:?}"
        );
        set_game_setting(&root, "Physics.Gravity", &json!(18.5)).unwrap();
        let text = asterune_platform::fs::read_to_string(root.join("settings.json")).unwrap();
        assert!(text.contains("\"Gravity\": 18.5"), "{text}");
        assert!(set_game_setting(&root, "Physics.Gravity", &json!("dusk")).is_err());
        assert!(
            set_game_setting(&root, "Audio.Volume", &json!(0.5)).is_err(),
            "the player's own"
        );
        let gravity = game_settings_state(&root)
            .into_iter()
            .flat_map(|group| group.settings)
            .find(|row| row.id == "Physics.Gravity")
            .unwrap();
        assert!(matches!(gravity.stored, GameValue::Number { value } if value == 18.5));
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
