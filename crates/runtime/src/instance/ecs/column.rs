use glam::{Quat, Vec2, Vec3};

use super::schema::{FieldType, FieldValue};
use crate::instance::InstanceId;

#[derive(Clone, Debug, PartialEq)]
pub enum Column {
    Number(Vec<f64>),
    Integer(Vec<i64>),
    Bool(Vec<bool>),
    Text(Vec<String>),
    Enum(Vec<u32>),
    Vector2(Vec<Vec2>),
    Vector3(Vec<Vec3>),
    Color(Vec<[f32; 3]>),
    UDim2(Vec<[(f32, i32); 2]>),
    Transform(Vec<(Vec3, Quat)>),
    Ref(Vec<Option<InstanceId>>),
    Values(Vec<FieldValue>),
}

impl Column {
    pub(crate) fn for_type(ty: &FieldType) -> Self {
        match ty {
            FieldType::Number { .. } => Self::Number(Vec::new()),
            FieldType::Integer { .. } => Self::Integer(Vec::new()),
            FieldType::Boolean => Self::Bool(Vec::new()),
            FieldType::String { .. } => Self::Text(Vec::new()),
            FieldType::Enum(_) => Self::Enum(Vec::new()),
            FieldType::Vector2 => Self::Vector2(Vec::new()),
            FieldType::Vector3 => Self::Vector3(Vec::new()),
            FieldType::Color => Self::Color(Vec::new()),
            FieldType::UDim2 => Self::UDim2(Vec::new()),
            FieldType::Transform => Self::Transform(Vec::new()),
            FieldType::Ref { .. } => Self::Ref(Vec::new()),
            FieldType::List { .. }
            | FieldType::Map { .. }
            | FieldType::Struct(_)
            | FieldType::Optional(_)
            | FieldType::Buffer { .. } => Self::Values(Vec::new()),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Number(values) => values.len(),
            Self::Integer(values) => values.len(),
            Self::Bool(values) => values.len(),
            Self::Text(values) => values.len(),
            Self::Enum(values) => values.len(),
            Self::Vector2(values) => values.len(),
            Self::Vector3(values) => values.len(),
            Self::Color(values) => values.len(),
            Self::UDim2(values) => values.len(),
            Self::Transform(values) => values.len(),
            Self::Ref(values) => values.len(),
            Self::Values(values) => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn push(&mut self, ty: &FieldType, value: &FieldValue) {
        match (self, value) {
            (Self::Number(values), FieldValue::Float(value)) => values.push(*value),
            (Self::Integer(values), FieldValue::Int(value)) => values.push(*value),
            (Self::Bool(values), FieldValue::Bool(value)) => values.push(*value),
            (Self::Text(values), FieldValue::String(value)) => values.push(value.clone()),
            (Self::Enum(values), FieldValue::Enum(name)) => values.push(enum_index(ty, name)),
            (Self::Vector2(values), FieldValue::Vector2(value)) => values.push(Vec2::from(*value)),
            (Self::Vector3(values), FieldValue::Vector3(value)) => values.push(Vec3::from(*value)),
            (Self::Color(values), FieldValue::Color(value)) => values.push(*value),
            (Self::UDim2(values), FieldValue::UDim2 { x, y }) => values.push([*x, *y]),
            (Self::Transform(values), FieldValue::Transform { position, rotation }) => {
                values.push((Vec3::from(*position), Quat::from_array(*rotation)));
            }
            (Self::Ref(values), FieldValue::Ref(target)) => values.push(*target),
            (Self::Values(values), value) => values.push(value.clone()),
            (column, value) => unreachable!(
                "a {} column was handed a {} that coerce did not produce",
                column.kind(),
                value.type_name()
            ),
        }
    }

    pub(crate) fn set(&mut self, row: usize, ty: &FieldType, value: &FieldValue) -> bool {
        fn put<T: PartialEq>(slot: &mut T, value: T) -> bool {
            if *slot == value {
                return false;
            }
            *slot = value;
            true
        }
        match (self, value) {
            (Self::Number(values), FieldValue::Float(value)) => {
                if values[row].to_bits() == value.to_bits() {
                    return false;
                }
                values[row] = *value;
                true
            }
            (Self::Integer(values), FieldValue::Int(value)) => put(&mut values[row], *value),
            (Self::Bool(values), FieldValue::Bool(value)) => put(&mut values[row], *value),
            (Self::Text(values), FieldValue::String(value)) => {
                if values[row] == *value {
                    return false;
                }
                value.clone_into(&mut values[row]);
                true
            }
            (Self::Enum(values), FieldValue::Enum(name)) => {
                put(&mut values[row], enum_index(ty, name))
            }
            (Self::Vector2(values), FieldValue::Vector2(value)) => {
                put(&mut values[row], Vec2::from(*value))
            }
            (Self::Vector3(values), FieldValue::Vector3(value)) => {
                put(&mut values[row], Vec3::from(*value))
            }
            (Self::Color(values), FieldValue::Color(value)) => put(&mut values[row], *value),
            (Self::UDim2(values), FieldValue::UDim2 { x, y }) => put(&mut values[row], [*x, *y]),
            (Self::Transform(values), FieldValue::Transform { position, rotation }) => put(
                &mut values[row],
                (Vec3::from(*position), Quat::from_array(*rotation)),
            ),
            (Self::Ref(values), FieldValue::Ref(target)) => put(&mut values[row], *target),
            (Self::Values(values), value) => {
                if values[row] == *value {
                    return false;
                }
                values[row] = value.clone();
                true
            }
            (column, value) => unreachable!(
                "a {} column was handed a {} that coerce did not produce",
                column.kind(),
                value.type_name()
            ),
        }
    }

    pub fn get(&self, row: usize, ty: &FieldType) -> FieldValue {
        match self {
            Self::Number(values) => FieldValue::Float(values[row]),
            Self::Integer(values) => FieldValue::Int(values[row]),
            Self::Bool(values) => FieldValue::Bool(values[row]),
            Self::Text(values) => FieldValue::String(values[row].clone()),
            Self::Enum(values) => FieldValue::Enum(match ty {
                FieldType::Enum(members) => {
                    members.name_at(values[row]).unwrap_or_default().to_owned()
                }
                _ => String::new(),
            }),
            Self::Vector2(values) => FieldValue::Vector2(values[row].to_array()),
            Self::Vector3(values) => FieldValue::Vector3(values[row].to_array()),
            Self::Color(values) => FieldValue::Color(values[row]),
            Self::UDim2(values) => {
                let [x, y] = values[row];
                FieldValue::UDim2 { x, y }
            }
            Self::Transform(values) => {
                let (position, rotation) = values[row];
                FieldValue::Transform {
                    position: position.to_array(),
                    rotation: rotation.to_array(),
                }
            }
            Self::Ref(values) => FieldValue::Ref(values[row]),
            Self::Values(values) => values[row].clone(),
        }
    }

    pub(crate) fn swap_remove(&mut self, row: usize) {
        match self {
            Self::Number(values) => drop(values.swap_remove(row)),
            Self::Integer(values) => drop(values.swap_remove(row)),
            Self::Bool(values) => drop(values.swap_remove(row)),
            Self::Text(values) => drop(values.swap_remove(row)),
            Self::Enum(values) => drop(values.swap_remove(row)),
            Self::Vector2(values) => drop(values.swap_remove(row)),
            Self::Vector3(values) => drop(values.swap_remove(row)),
            Self::Color(values) => drop(values.swap_remove(row)),
            Self::UDim2(values) => drop(values.swap_remove(row)),
            Self::Transform(values) => drop(values.swap_remove(row)),
            Self::Ref(values) => drop(values.swap_remove(row)),
            Self::Values(values) => drop(values.swap_remove(row)),
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Number(_) => "number",
            Self::Integer(_) => "integer",
            Self::Bool(_) => "boolean",
            Self::Text(_) => "string",
            Self::Enum(_) => "enum",
            Self::Vector2(_) => "vector2",
            Self::Vector3(_) => "vector3",
            Self::Color(_) => "color",
            Self::UDim2(_) => "udim2",
            Self::Transform(_) => "transform",
            Self::Ref(_) => "ref",
            Self::Values(_) => "collection",
        }
    }

    pub fn as_refs(&self) -> Option<&[Option<InstanceId>]> {
        match self {
            Self::Ref(values) => Some(values),
            _ => None,
        }
    }

    pub fn as_numbers(&self) -> Option<&[f64]> {
        match self {
            Self::Number(values) => Some(values),
            _ => None,
        }
    }
}

fn enum_index(ty: &FieldType, name: &str) -> u32 {
    match ty {
        FieldType::Enum(members) => members.index_of(name).expect("coerce checked the member"),
        _ => unreachable!("an enum column belongs to an enum field"),
    }
}
