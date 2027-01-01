use crate::project_settings;
use crate::reflection::Variant;
use crate::world::World;

#[derive(Clone, Debug, PartialEq)]
pub enum SettingError {
    Unknown(String),
    Refused(String),
}

impl std::fmt::Display for SettingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(id) => write!(f, "no setting is named {id}"),
            Self::Refused(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for SettingError {}

impl World {
    pub fn setting(&self, id: &str) -> Result<Variant, SettingError> {
        let (index, _) =
            project_settings::find(id).ok_or_else(|| SettingError::Unknown(id.to_owned()))?;
        Ok(self.project_settings().value(index).clone())
    }

    pub fn set_setting(&mut self, id: &str, value: Variant) -> Result<Variant, SettingError> {
        let (index, _) =
            project_settings::find(id).ok_or_else(|| SettingError::Unknown(id.to_owned()))?;
        self.set_project_setting(index, &value)
            .map_err(SettingError::Refused)
    }
}

fn numbers(values: &[f32]) -> String {
    values
        .iter()
        .map(|value| {
            let value = f64::from(*value);
            if value.fract() == 0.0 {
                format!("{}", value as i64)
            } else {
                format!("{value:.4}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn shown(value: &Variant) -> String {
    match value {
        Variant::Bool(value) => value.to_string(),
        Variant::Int(value) => value.to_string(),
        Variant::Float(value) => numbers(&[*value as f32]),
        Variant::Vector3(value) => numbers(value),
        Variant::Color(rgb) => numbers(&rgb.map(|channel| (channel * 255.0).round())),
        Variant::Enum(value) => crate::enums::enum_item_name(value.enum_name, value.value)
            .unwrap_or_default()
            .to_owned(),
        Variant::String(value) => value.clone(),
        Variant::Transform(frame) => numbers(&frame.position),
        other => format!("{other:?}"),
    }
}

pub fn parse_text(text: &str, current: &Variant) -> Option<Variant> {
    use crate::reflection::{EnumValue, TransformValue};
    let floats = |text: &str| -> Option<[f32; 3]> {
        let parts: Vec<f32> = text
            .split(',')
            .map(|part| part.trim().parse().ok())
            .collect::<Option<_>>()?;
        parts.try_into().ok()
    };
    let text = text.trim();
    Some(match current {
        Variant::Bool(_) => Variant::Bool(text.parse().ok()?),
        Variant::Int(_) => Variant::Int(text.parse::<f64>().ok()?.round() as i64),
        Variant::Float(_) => {
            Variant::Float(text.parse::<f64>().ok().filter(|value| value.is_finite())?)
        }
        Variant::Vector3(_) => Variant::Vector3(floats(text)?),
        Variant::Color(_) => Variant::Color(floats(text)?.map(|channel| channel / 255.0)),
        Variant::Enum(current) => Variant::Enum(EnumValue {
            enum_name: current.enum_name,
            value: crate::enums::enum_items(current.enum_name)?
                .iter()
                .find(|(item, _)| item.eq_ignore_ascii_case(text))?
                .1,
        }),
        Variant::String(_) => Variant::String(text.to_owned()),
        Variant::Transform(frame) => Variant::Transform(TransformValue {
            position: floats(text)?,
            rotation: frame.rotation,
        }),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_by_id_read_and_set() {
        let mut world = World::new();
        assert_eq!(
            world
                .set_setting("physics.gravity", Variant::Int(5000))
                .unwrap(),
            Variant::Float(1000.0)
        );
        assert_eq!(world.gravity, 1000.0, "the world falls by it");
        assert!(matches!(
            world.set_setting("physics.gravity", Variant::Bool(true)),
            Err(SettingError::Refused(_))
        ));
        assert!(matches!(
            world.set_setting("Players.MaxPlayers", Variant::Int(4)),
            Err(SettingError::Refused(_))
        ));
        assert!(matches!(
            world.setting("physics.nothing"),
            Err(SettingError::Unknown(_))
        ));
        assert_eq!(shown(&Variant::Vector3([0.0, -1.0, 0.5])), "0, -1, 0.5");
        assert_eq!(
            parse_text("12.5", &Variant::Float(0.0)),
            Some(Variant::Float(12.5))
        );
    }
}
