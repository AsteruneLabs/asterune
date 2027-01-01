use std::collections::BTreeMap;

use crate::PhysicalProperties;
use crate::instance::InstanceId;

#[derive(Clone, Debug, PartialEq)]
pub struct TransformValue {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UDimValue {
    pub scale: f32,
    pub offset: i32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct EnumValue {
    pub enum_name: &'static str,
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Variant {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Vector2([f32; 2]),
    Vector3([f32; 3]),
    Color([f32; 3]),
    Transform(TransformValue),
    UDim(UDimValue),
    UDim2([UDimValue; 2]),
    Rect([f32; 4]),
    Ray {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    Enum(EnumValue),
    ContentId(String),
    PhysicalProperties(PhysicalProperties),
    NumberRange([f32; 2]),
    NumberSequence(Vec<(f32, f32, f32)>),
    ColorSequence(Vec<(f32, [f32; 3])>),
    Array(Vec<Variant>),
    Map(BTreeMap<String, Variant>),
    Instance(Option<InstanceId>),
}

impl Variant {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => Some(*value as f64),
            _ => None,
        }
    }

    pub fn display_text(&self) -> String {
        fn number(value: f64) -> String {
            if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
                format!("{}", value as i64)
            } else {
                format!("{value}")
            }
        }
        let triple = |[x, y, z]: [f32; 3]| {
            format!(
                "{}, {}, {}",
                number(x.into()),
                number(y.into()),
                number(z.into())
            )
        };
        match self {
            Self::Nil | Self::Instance(None) => "nil".to_owned(),
            Self::Instance(Some(id)) => format!("Instance {id}"),
            Self::Bool(value) => value.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => number(*value),
            Self::String(value) | Self::ContentId(value) => value.clone(),
            Self::Vector3(value) | Self::Color(value) => triple(*value),
            Self::Vector2([x, y]) => format!("{}, {}", number((*x).into()), number((*y).into())),
            Self::Transform(frame) => triple(frame.position),
            Self::Enum(value) => value.value.to_string(),
            other => format!("{other:?}"),
        }
    }
}
