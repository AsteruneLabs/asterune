use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{TransformValue, UDimValue, Variant};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "t", content = "v")]
pub enum AttributeValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Vector2([f32; 2]),
    Vector3([f32; 3]),
    Color([f32; 3]),
    Transform {
        position: [f32; 3],
        rotation: [f32; 4],
    },
    UDim {
        scale: f32,
        offset: i32,
    },
    UDim2 {
        x: (f32, i32),
        y: (f32, i32),
    },
    NumberRange([f32; 2]),
    NumberSequence(Vec<(f32, f32, f32)>),
    ColorSequence(Vec<(f32, [f32; 3])>),
    Region3 {
        min: [f32; 3],
        max: [f32; 3],
    },
    Instance(Option<u64>),
}

impl AttributeValue {
    pub fn from_variant(value: &Variant) -> Option<Self> {
        Some(match value {
            Variant::Bool(value) => Self::Bool(*value),
            Variant::Int(value) => Self::Int(*value),
            Variant::Float(value) => Self::Float(*value),
            Variant::String(value) | Variant::ContentId(value) => Self::String(value.clone()),
            Variant::Vector2(value) => Self::Vector2(*value),
            Variant::Vector3(value) => Self::Vector3(*value),
            Variant::Color(value) => Self::Color(*value),
            Variant::Transform(value) => Self::Transform {
                position: value.position,
                rotation: value.rotation,
            },
            Variant::UDim(value) => Self::UDim {
                scale: value.scale,
                offset: value.offset,
            },
            Variant::UDim2(value) => Self::UDim2 {
                x: (value[0].scale, value[0].offset),
                y: (value[1].scale, value[1].offset),
            },
            Variant::NumberRange(value) => Self::NumberRange(*value),
            Variant::NumberSequence(keys) => Self::NumberSequence(keys.clone()),
            Variant::ColorSequence(keys) => Self::ColorSequence(keys.clone()),
            Variant::Array(values) => match values.as_slice() {
                [Variant::Vector3(min), Variant::Vector3(max)] => Self::Region3 {
                    min: *min,
                    max: *max,
                },
                _ => return None,
            },
            Variant::Instance(target) => Self::Instance(*target),
            _ => return None,
        })
    }

    pub fn into_variant(self) -> Variant {
        match self {
            Self::Bool(value) => Variant::Bool(value),
            Self::Int(value) => Variant::Int(value),
            Self::Float(value) => Variant::Float(value),
            Self::String(value) => Variant::String(value),
            Self::Vector2(value) => Variant::Vector2(value),
            Self::Vector3(value) => Variant::Vector3(value),
            Self::Color(value) => Variant::Color(value),
            Self::Transform { position, rotation } => {
                Variant::Transform(TransformValue { position, rotation })
            }
            Self::UDim { scale, offset } => Variant::UDim(UDimValue { scale, offset }),
            Self::UDim2 { x, y } => Variant::UDim2([
                UDimValue {
                    scale: x.0,
                    offset: x.1,
                },
                UDimValue {
                    scale: y.0,
                    offset: y.1,
                },
            ]),
            Self::NumberRange(value) => Variant::NumberRange(value),
            Self::NumberSequence(keys) => Variant::NumberSequence(keys),
            Self::ColorSequence(keys) => Variant::ColorSequence(keys),
            Self::Region3 { min, max } => {
                Variant::Array(vec![Variant::Vector3(min), Variant::Vector3(max)])
            }
            Self::Instance(target) => Variant::Instance(target),
        }
    }
}

pub(crate) fn remap_attribute_refs(
    attributes: &mut AttributeMap,
    map: &mut dyn FnMut(u64) -> Option<u64>,
) {
    for value in attributes.values_mut() {
        if let AttributeValue::Instance(Some(id)) = value {
            *value = AttributeValue::Instance(map(*id));
        }
    }
}

pub(crate) fn remap_variant_refs(
    attributes: &mut BTreeMap<String, Variant>,
    map: &mut dyn FnMut(u64) -> Option<u64>,
) {
    for value in attributes.values_mut() {
        if let Variant::Instance(Some(id)) = value {
            *value = Variant::Instance(map(*id));
        }
    }
}

pub type AttributeMap = BTreeMap<String, AttributeValue>;

pub fn attributes_to_wire(attributes: &BTreeMap<String, Variant>) -> AttributeMap {
    attributes
        .iter()
        .filter_map(|(name, value)| match AttributeValue::from_variant(value) {
            Some(value) => Some((name.clone(), value)),
            None => {
                tracing::warn!("Attribute '{name}' holds unsupported value {value:?}; not saved");
                None
            }
        })
        .collect()
}

pub fn attributes_from_wire(wire: AttributeMap) -> BTreeMap<String, Variant> {
    wire.into_iter()
        .map(|(name, value)| (name, value.into_variant()))
        .collect()
}

pub fn encode_attributes(attributes: &BTreeMap<String, Variant>) -> Option<String> {
    let wire = attributes_to_wire(attributes);
    if wire.is_empty() {
        return None;
    }
    serde_json::to_string(&wire).ok()
}

pub fn decode_attributes(json: &str) -> Result<BTreeMap<String, Variant>, serde_json::Error> {
    serde_json::from_str::<AttributeMap>(json).map(attributes_from_wire)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::{ArenaError, ClassId, InstanceArena, InstanceComponent};

    fn every_supported() -> Vec<Variant> {
        vec![
            Variant::Bool(true),
            Variant::Int(-3),
            Variant::Float(2.5),
            Variant::String("spike".into()),
            Variant::ContentId("astassetid://1".into()),
            Variant::Vector2([1.0, 2.0]),
            Variant::Vector3([1.0, 2.0, 3.0]),
            Variant::Color([0.1, 0.2, 0.3]),
            Variant::Transform(TransformValue {
                position: [1.0, 2.0, 3.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            }),
            Variant::UDim(UDimValue {
                scale: 0.5,
                offset: 4,
            }),
            Variant::UDim2([
                UDimValue {
                    scale: 0.5,
                    offset: 4,
                },
                UDimValue {
                    scale: 0.25,
                    offset: 8,
                },
            ]),
            Variant::NumberRange([1.0, 2.0]),
            Variant::NumberSequence(vec![(0.0, 1.0, 0.0), (1.0, 0.0, 0.0)]),
            Variant::ColorSequence(vec![(0.0, [1.0, 0.0, 0.0]), (1.0, [0.0, 0.0, 1.0])]),
            Variant::Array(vec![Variant::Vector3([0.0; 3]), Variant::Vector3([1.0; 3])]),
            Variant::Instance(Some(4)),
            Variant::Instance(None),
        ]
    }

    fn every_unsupported() -> Vec<Variant> {
        vec![
            Variant::Enum(crate::reflection::EnumValue {
                enum_name: "Material",
                value: 1,
            }),
            Variant::Map(BTreeMap::new()),
            Variant::Array(vec![Variant::Int(1)]),
            Variant::Rect([0.0; 4]),
            Variant::Ray {
                origin: [0.0; 3],
                direction: [0.0, 1.0, 0.0],
            },
        ]
    }

    #[test]
    fn arena_rejects_unserializable_attributes() {
        let mut arena = InstanceArena::new();
        let id = arena.allocate(ClassId::Folder, "Tagged", InstanceComponent::None);
        for (index, value) in every_supported().into_iter().enumerate() {
            let name = format!("Supported{index}");
            arena.set_attribute(id, &name, value.clone()).unwrap();
            let expected = match value {
                Variant::ContentId(text) => Variant::String(text),
                other => other,
            };
            let wire = attributes_to_wire(&arena.attributes(id));
            let back = attributes_from_wire(wire);
            assert_eq!(back.get(&name), Some(&expected), "{name} round trip");
        }
        for (index, value) in every_unsupported().into_iter().enumerate() {
            let name = format!("Unsupported{index}");
            assert_eq!(
                arena.set_attribute(id, &name, value.clone()),
                Err(ArenaError::InvalidAttributeValue),
                "{value:?} must be refused"
            );
            assert!(arena.attribute(id, &name).is_none());
        }
        let json = encode_attributes(&arena.attributes(id)).unwrap();
        let expected: BTreeMap<String, Variant> = arena
            .attributes(id)
            .into_iter()
            .map(|(name, value)| match value {
                Variant::ContentId(text) => (name, Variant::String(text)),
                other => (name, other),
            })
            .collect();
        assert_eq!(decode_attributes(&json).unwrap(), expected);
        assert!(
            decode_attributes("not json").is_err(),
            "corruption is reported, not erased"
        );
        assert!(decode_attributes(r#"{"A":{"t":"Nope","v":1}}"#).is_err());
    }
}
