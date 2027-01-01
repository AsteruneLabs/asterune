use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::instance::{ClassId, InstanceArena, InstanceId};
use crate::{api, enums};

pub const RESERVED_FIELDS: &[&str] = &["Get", "Set", "Instance"];

pub const MAX_FIELDS: usize = 64;

pub const DEFAULT_MAX_LENGTH: usize = 1024;

pub const DEFAULT_MAX_ITEMS: usize = 1024;

pub const DEFAULT_MAX_BYTES: usize = 4096;

pub const MAX_NESTING: usize = 4;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ComponentKey(pub(crate) u32);

impl ComponentKey {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "t", content = "v")]
pub enum FieldValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Enum(String),
    Vector2([f32; 2]),
    Vector3([f32; 3]),
    Color([f32; 3]),
    UDim2 {
        x: (f32, i32),
        y: (f32, i32),
    },
    Transform {
        position: [f32; 3],
        rotation: [f32; 4],
    },
    Ref(Option<InstanceId>),
    Nil,
    List(Vec<FieldValue>),
    Map(Vec<(FieldValue, FieldValue)>),
    Struct(Vec<(String, FieldValue)>),
    Buffer(Vec<u8>),
}

impl FieldValue {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "boolean",
            Self::Int(_) => "integer",
            Self::Float(_) => "number",
            Self::String(_) => "string",
            Self::Enum(_) => "enum item",
            Self::Vector2(_) => "Vector2",
            Self::Vector3(_) => "Vector3",
            Self::Color(_) => "Color",
            Self::UDim2 { .. } => "UDim2",
            Self::Transform { .. } => "Transform",
            Self::Ref(_) => "Instance",
            Self::Nil => "nil",
            Self::List(_) => "list",
            Self::Map(_) => "map",
            Self::Struct(_) => "struct",
            Self::Buffer(_) => "buffer",
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => value.to_string(),
            Self::String(value) | Self::Enum(value) => format!("{value:?}"),
            Self::Vector2([x, y]) => format!("({x}, {y})"),
            Self::Vector3([x, y, z]) | Self::Color([x, y, z]) => format!("({x}, {y}, {z})"),
            Self::UDim2 { x, y } => format!("{{{}, {}}}, {{{}, {}}}", x.0, x.1, y.0, y.1),
            Self::Transform { position, .. } => format!("Transform at {position:?}"),
            Self::Ref(Some(id)) => format!("instance {id}"),
            Self::Ref(None) | Self::Nil => "nil".to_owned(),
            Self::List(items) => format!("a list of {}", items.len()),
            Self::Map(entries) => format!("a map of {}", entries.len()),
            Self::Struct(fields) => format!("a struct of {}", fields.len()),
            Self::Buffer(bytes) => format!("a buffer of {} bytes", bytes.len()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum OnDestroy {
    #[default]
    Clear,
    Remove,
    Destroy,
}

impl OnDestroy {
    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Remove => "remove",
            Self::Destroy => "destroy",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "clear" => Self::Clear,
            "remove" => Self::Remove,
            "destroy" => Self::Destroy,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EnumMembers {
    Custom(Arc<[String]>),
    Engine(&'static str),
}

impl EnumMembers {
    fn engine_items(name: &str) -> Option<&'static [(&'static str, u32)]> {
        enums::enum_items(name)
    }

    pub fn names(&self) -> Vec<&str> {
        match self {
            Self::Custom(members) => members.iter().map(String::as_str).collect(),
            Self::Engine(name) => Self::engine_items(name)
                .unwrap_or_default()
                .iter()
                .map(|(item, _)| *item)
                .collect(),
        }
    }

    pub fn index_of(&self, name: &str) -> Option<u32> {
        match self {
            Self::Custom(members) => members.iter().position(|member| member == name),
            Self::Engine(enum_name) => Self::engine_items(enum_name)?
                .iter()
                .position(|(item, _)| *item == name),
        }
        .map(|index| index as u32)
    }

    pub fn name_at(&self, index: u32) -> Option<&str> {
        match self {
            Self::Custom(members) => members.get(index as usize).map(String::as_str),
            Self::Engine(enum_name) => Self::engine_items(enum_name)?
                .get(index as usize)
                .map(|(item, _)| *item),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Custom(members) => members.len(),
            Self::Engine(name) => Self::engine_items(name).map_or(0, <[_]>::len),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldType {
    Number {
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
    },
    Integer {
        min: Option<i64>,
        max: Option<i64>,
    },
    Boolean,
    String {
        max_length: usize,
    },
    Enum(EnumMembers),
    Vector2,
    Vector3,
    Color,
    UDim2,
    Transform,
    Ref {
        class: Option<String>,
        on_destroy: OnDestroy,
    },
    List {
        item: Box<FieldType>,
        max_items: usize,
    },
    Map {
        key: Box<FieldType>,
        value: Box<FieldType>,
        max_items: usize,
    },
    Struct(Arc<[StructField]>),
    Optional(Box<FieldType>),
    Buffer {
        max_bytes: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructField {
    pub name: String,
    pub ty: FieldType,
    pub default: FieldValue,
}

impl FieldType {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Number { .. } => "number",
            Self::Integer { .. } => "integer",
            Self::Boolean => "boolean",
            Self::String { .. } => "string",
            Self::Enum(_) => "enum",
            Self::Vector2 => "vector2",
            Self::Vector3 => "vector3",
            Self::Color => "color",
            Self::UDim2 => "udim2",
            Self::Transform => "transform",
            Self::Ref { .. } => "ref",
            Self::List { .. } => "list",
            Self::Map { .. } => "map",
            Self::Struct(_) => "struct",
            Self::Optional(_) => "optional",
            Self::Buffer { .. } => "buffer",
        }
    }

    pub fn is_composite(&self) -> bool {
        matches!(
            self,
            Self::List { .. }
                | Self::Map { .. }
                | Self::Struct(_)
                | Self::Optional(_)
                | Self::Buffer { .. }
        )
    }

    pub(crate) fn holds_ref(&self) -> bool {
        match self {
            Self::Ref { .. } => true,
            Self::List { item, .. } | Self::Optional(item) => item.holds_ref(),
            Self::Map { key, value, .. } => key.holds_ref() || value.holds_ref(),
            Self::Struct(fields) => fields.iter().any(|field| field.ty.holds_ref()),
            _ => false,
        }
    }

    fn depth(&self) -> usize {
        match self {
            Self::List { item, .. } | Self::Optional(item) => 1 + item.depth(),
            Self::Map { value, .. } => 1 + value.depth(),
            Self::Struct(fields) => {
                1 + fields
                    .iter()
                    .map(|field| field.ty.depth())
                    .max()
                    .unwrap_or(0)
            }
            _ => 0,
        }
    }

    pub fn zero(&self) -> FieldValue {
        match self {
            Self::Number { min, max, .. } => FieldValue::Float(
                0.0_f64
                    .max(min.unwrap_or(f64::NEG_INFINITY))
                    .min(max.unwrap_or(f64::INFINITY)),
            ),
            Self::Integer { min, max } => FieldValue::Int(
                0_i64
                    .max(min.unwrap_or(i64::MIN))
                    .min(max.unwrap_or(i64::MAX)),
            ),
            Self::Boolean => FieldValue::Bool(false),
            Self::String { .. } => FieldValue::String(String::new()),
            Self::Enum(members) => {
                FieldValue::Enum(members.name_at(0).unwrap_or_default().to_owned())
            }
            Self::Vector2 => FieldValue::Vector2([0.0; 2]),
            Self::Vector3 => FieldValue::Vector3([0.0; 3]),
            Self::Color => FieldValue::Color([0.0; 3]),
            Self::UDim2 => FieldValue::UDim2 {
                x: (0.0, 0),
                y: (0.0, 0),
            },
            Self::Transform => FieldValue::Transform {
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
            Self::Ref { .. } => FieldValue::Ref(None),
            Self::List { .. } => FieldValue::List(Vec::new()),
            Self::Map { .. } => FieldValue::Map(Vec::new()),
            Self::Struct(fields) => FieldValue::Struct(
                fields
                    .iter()
                    .map(|field| (field.name.clone(), field.default.clone()))
                    .collect(),
            ),
            Self::Optional(_) => FieldValue::Nil,
            Self::Buffer { .. } => FieldValue::Buffer(Vec::new()),
        }
    }

    pub(crate) fn coerce_value(
        &self,
        component: &str,
        path: &str,
        value: FieldValue,
    ) -> Result<FieldValue, ComponentError> {
        let field = FieldDef {
            name: path.to_owned(),
            ty: self.clone(),
            default: FieldValue::Nil,
            doc: String::new(),
            renamed_from: Vec::new(),
            predicted: false,
        };
        field.coerce(component, value)
    }

    #[doc(hidden)]
    pub fn expected(&self) -> &'static str {
        match self {
            Self::Number { .. } => "a number",
            Self::Integer { .. } => "a whole number",
            Self::Boolean => "a boolean",
            Self::String { .. } => "a string",
            Self::Enum(_) => "one of its members",
            Self::Vector2 => "a Vector2",
            Self::Vector3 => "a Vector3",
            Self::Color => "a Color",
            Self::UDim2 => "a UDim2",
            Self::Transform => "a Transform",
            Self::Ref { .. } => "an Instance or nil",
            Self::List { .. } => "a list (an array table)",
            Self::Map { .. } => "a map (a table keyed by its key type)",
            Self::Struct(_) => "a table of the struct's fields",
            Self::Optional(inner) => inner.expected(),
            Self::Buffer { .. } => "a buffer",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDef {
    pub name: String,
    pub ty: FieldType,
    pub default: FieldValue,
    pub doc: String,
    pub renamed_from: Vec<String>,
    pub predicted: bool,
}

impl FieldDef {
    fn new(name: &str, ty: FieldType, default: FieldValue) -> Self {
        Self {
            name: name.to_owned(),
            ty,
            default,
            doc: String::new(),
            renamed_from: Vec::new(),
            predicted: false,
        }
    }

    pub fn number(name: &str, default: f64) -> Self {
        Self::new(
            name,
            FieldType::Number {
                min: None,
                max: None,
                step: None,
            },
            FieldValue::Float(default),
        )
    }

    pub fn integer(name: &str, default: i64) -> Self {
        Self::new(
            name,
            FieldType::Integer {
                min: None,
                max: None,
            },
            FieldValue::Int(default),
        )
    }

    pub fn boolean(name: &str, default: bool) -> Self {
        Self::new(name, FieldType::Boolean, FieldValue::Bool(default))
    }

    pub fn string(name: &str, default: &str) -> Self {
        Self::new(
            name,
            FieldType::String {
                max_length: DEFAULT_MAX_LENGTH,
            },
            FieldValue::String(default.to_owned()),
        )
    }

    pub fn enumeration(name: &str, members: &[&str], default: Option<&str>) -> Self {
        let members: Arc<[String]> = members.iter().map(|member| (*member).to_owned()).collect();
        let default = default
            .map(str::to_owned)
            .or_else(|| members.first().cloned())
            .unwrap_or_default();
        Self::new(
            name,
            FieldType::Enum(EnumMembers::Custom(members)),
            FieldValue::Enum(default),
        )
    }

    pub fn engine_enum(name: &str, enum_name: &'static str, default: Option<&str>) -> Self {
        let members = EnumMembers::Engine(enum_name);
        let default = default
            .map(str::to_owned)
            .or_else(|| members.name_at(0).map(str::to_owned))
            .unwrap_or_default();
        Self::new(name, FieldType::Enum(members), FieldValue::Enum(default))
    }

    pub fn vector2(name: &str, default: [f32; 2]) -> Self {
        Self::new(name, FieldType::Vector2, FieldValue::Vector2(default))
    }

    pub fn vector3(name: &str, default: [f32; 3]) -> Self {
        Self::new(name, FieldType::Vector3, FieldValue::Vector3(default))
    }

    pub fn color(name: &str, default: [f32; 3]) -> Self {
        Self::new(name, FieldType::Color, FieldValue::Color(default))
    }

    pub fn udim2(name: &str, x: (f32, i32), y: (f32, i32)) -> Self {
        Self::new(name, FieldType::UDim2, FieldValue::UDim2 { x, y })
    }

    pub fn transform(name: &str, position: [f32; 3], rotation: [f32; 4]) -> Self {
        Self::new(
            name,
            FieldType::Transform,
            FieldValue::Transform { position, rotation },
        )
    }

    pub fn reference(name: &str, class: Option<&str>, on_destroy: OnDestroy) -> Self {
        Self::new(
            name,
            FieldType::Ref {
                class: class.map(str::to_owned),
                on_destroy,
            },
            FieldValue::Ref(None),
        )
    }

    pub fn min(mut self, bound: f64) -> Self {
        match &mut self.ty {
            FieldType::Number { min, .. } => *min = Some(bound),
            FieldType::Integer { min, .. } => *min = Some(bound.ceil() as i64),
            _ => {}
        }
        self
    }

    pub fn max(mut self, bound: f64) -> Self {
        match &mut self.ty {
            FieldType::Number { max, .. } => *max = Some(bound),
            FieldType::Integer { max, .. } => *max = Some(bound.floor() as i64),
            _ => {}
        }
        self
    }

    pub fn step(mut self, value: f64) -> Self {
        if let FieldType::Number { step, .. } = &mut self.ty {
            *step = Some(value);
        }
        self
    }

    pub fn max_length(mut self, value: usize) -> Self {
        if let FieldType::String { max_length } = &mut self.ty {
            *max_length = value;
        }
        self
    }

    pub fn doc(mut self, doc: &str) -> Self {
        doc.clone_into(&mut self.doc);
        self
    }

    pub fn renamed_from(mut self, name: &str) -> Self {
        self.renamed_from.push(name.to_owned());
        self
    }

    pub fn predicted(mut self) -> Self {
        self.predicted = true;
        self
    }

    pub fn coerce(&self, component: &str, value: FieldValue) -> Result<FieldValue, ComponentError> {
        let wrong = |value: &FieldValue| ComponentError::WrongType {
            component: component.to_owned(),
            field: self.name.clone(),
            expected: self.ty.expected(),
            got: format!("{} ({})", value.type_name(), value.describe()),
        };
        Ok(match (&self.ty, value) {
            (
                FieldType::Number { min, max, .. },
                value @ (FieldValue::Float(_) | FieldValue::Int(_)),
            ) => {
                let number = match value {
                    FieldValue::Float(number) => number,
                    FieldValue::Int(number) => number as f64,
                    _ => unreachable!(),
                };
                if !number.is_finite() {
                    return Err(ComponentError::NotFinite {
                        component: component.to_owned(),
                        field: self.name.clone(),
                    });
                }
                let number = min.map_or(number, |min| number.max(min));
                FieldValue::Float(max.map_or(number, |max| number.min(max)))
            }
            (
                FieldType::Integer { min, max },
                value @ (FieldValue::Float(_) | FieldValue::Int(_)),
            ) => {
                let integer = match value {
                    FieldValue::Int(integer) => integer,
                    FieldValue::Float(number)
                        if number.is_finite()
                            && number.fract() == 0.0
                            && number.abs() <= (1u64 << 53) as f64 =>
                    {
                        number as i64
                    }
                    FieldValue::Float(number) => {
                        return Err(ComponentError::NotInteger {
                            component: component.to_owned(),
                            field: self.name.clone(),
                            value: number,
                        });
                    }
                    _ => unreachable!(),
                };
                let integer = min.map_or(integer, |min| integer.max(min));
                FieldValue::Int(max.map_or(integer, |max| integer.min(max)))
            }
            (FieldType::Boolean, value @ FieldValue::Bool(_)) => value,
            (FieldType::String { max_length }, FieldValue::String(text)) => {
                let length = text.chars().count();
                if length > *max_length {
                    return Err(ComponentError::TooLong {
                        component: component.to_owned(),
                        field: self.name.clone(),
                        max_length: *max_length,
                        length,
                    });
                }
                FieldValue::String(text)
            }
            (FieldType::Enum(members), FieldValue::Enum(name) | FieldValue::String(name)) => {
                if members.index_of(&name).is_none() {
                    return Err(ComponentError::NotAMember {
                        component: component.to_owned(),
                        field: self.name.clone(),
                        value: name,
                        members: members.names().join(", "),
                    });
                }
                FieldValue::Enum(name)
            }
            (FieldType::Vector2, value @ FieldValue::Vector2(_))
            | (FieldType::Vector3, value @ FieldValue::Vector3(_))
            | (FieldType::Color, value @ FieldValue::Color(_))
            | (FieldType::UDim2, value @ FieldValue::UDim2 { .. })
            | (FieldType::Transform, value @ FieldValue::Transform { .. })
            | (FieldType::Ref { .. }, value @ FieldValue::Ref(_)) => value,
            (FieldType::Optional(_), FieldValue::Nil | FieldValue::Ref(None)) => FieldValue::Nil,
            (FieldType::Optional(inner), value) => {
                inner.coerce_value(component, &self.name, value)?
            }
            (FieldType::Buffer { max_bytes }, FieldValue::Buffer(bytes)) => {
                if bytes.len() > *max_bytes {
                    return Err(ComponentError::TooLong {
                        component: component.to_owned(),
                        field: self.name.clone(),
                        max_length: *max_bytes,
                        length: bytes.len(),
                    });
                }
                FieldValue::Buffer(bytes)
            }
            (FieldType::List { item, max_items }, FieldValue::List(items)) => {
                if items.len() > *max_items {
                    return Err(ComponentError::TooLong {
                        component: component.to_owned(),
                        field: self.name.clone(),
                        max_length: *max_items,
                        length: items.len(),
                    });
                }
                FieldValue::List(
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(index, value)| {
                            item.coerce_value(
                                component,
                                &format!("{}[{}]", self.name, index + 1),
                                value,
                            )
                        })
                        .collect::<Result<_, _>>()?,
                )
            }
            (FieldType::Map { .. }, FieldValue::List(items)) if items.is_empty() => {
                FieldValue::Map(Vec::new())
            }
            (
                FieldType::Map {
                    key,
                    value: item,
                    max_items,
                },
                FieldValue::Map(entries),
            ) => {
                if entries.len() > *max_items {
                    return Err(ComponentError::TooLong {
                        component: component.to_owned(),
                        field: self.name.clone(),
                        max_length: *max_items,
                        length: entries.len(),
                    });
                }
                let mut coerced: Vec<(FieldValue, FieldValue)> = entries
                    .into_iter()
                    .map(|(entry_key, entry)| {
                        let entry_key =
                            key.coerce_value(component, &format!("{} key", self.name), entry_key)?;
                        let label = format!("{}[{}]", self.name, entry_key.describe());
                        Ok((entry_key, item.coerce_value(component, &label, entry)?))
                    })
                    .collect::<Result<_, ComponentError>>()?;
                coerced.sort_by(|a, b| map_key_order(&a.0, &b.0));
                coerced.dedup_by(|a, b| a.0 == b.0);
                FieldValue::Map(coerced)
            }
            (FieldType::Struct(fields), FieldValue::Struct(mut given)) => {
                if let Some((unknown, _)) = given
                    .iter()
                    .find(|(name, _)| !fields.iter().any(|field| field.name == *name))
                {
                    return Err(ComponentError::UnknownField {
                        component: component.to_owned(),
                        field: format!("{}.{unknown}", self.name),
                        fields: fields
                            .iter()
                            .map(|field| field.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                    });
                }
                FieldValue::Struct(
                    fields
                        .iter()
                        .map(|field| {
                            let value = match given.iter().position(|(name, _)| *name == field.name)
                            {
                                Some(at) => given.swap_remove(at).1,
                                None => field.default.clone(),
                            };
                            let label = format!("{}.{}", self.name, field.name);
                            Ok((
                                field.name.clone(),
                                field.ty.coerce_value(component, &label, value)?,
                            ))
                        })
                        .collect::<Result<_, ComponentError>>()?,
                )
            }
            (_, value) => return Err(wrong(&value)),
        })
    }

    pub fn collection(name: &str, ty: FieldType) -> Self {
        let default = ty.zero();
        Self::new(name, ty, default)
    }

    pub(crate) fn convert(
        &self,
        component: &str,
        value: FieldValue,
    ) -> Result<FieldValue, ComponentError> {
        let value = match (&self.ty, value) {
            (FieldType::String { .. }, FieldValue::Enum(name)) => FieldValue::String(name),
            (_, value) => value,
        };
        self.coerce(component, value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Replicate {
    All,
    Owner,
    None,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ComponentWorld {
    #[default]
    Instances,
    Entities,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComponentOptions {
    pub world: ComponentWorld,
    pub on: Vec<String>,
    pub replicate: Option<Replicate>,
    pub doc: String,
    pub renamed_from: Vec<String>,
    pub requires: Vec<String>,
    pub version: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComponentDef {
    pub name: String,
    pub fields: Vec<FieldDef>,
    pub options: ComponentOptions,
}

impl ComponentDef {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            fields: Vec::new(),
            options: ComponentOptions::default(),
        }
    }

    pub fn field(mut self, field: FieldDef) -> Self {
        self.fields.push(field);
        self
    }

    pub fn on<'a>(mut self, classes: impl IntoIterator<Item = &'a str>) -> Self {
        self.options.on = classes.into_iter().map(str::to_owned).collect();
        self
    }

    pub fn doc(mut self, doc: &str) -> Self {
        doc.clone_into(&mut self.options.doc);
        self
    }

    pub fn replicate(mut self, replicate: Replicate) -> Self {
        self.options.replicate = Some(replicate);
        self
    }

    pub fn renamed_from(mut self, name: &str) -> Self {
        self.options.renamed_from.push(name.to_owned());
        self
    }

    pub fn requires(mut self, name: &str) -> Self {
        self.options.requires.push(name.to_owned());
        self
    }

    pub fn version(&self) -> u32 {
        self.options.version.max(1)
    }

    pub fn ref_fields(&self) -> impl Iterator<Item = (usize, &FieldDef)> {
        self.fields
            .iter()
            .enumerate()
            .filter(|(_, field)| matches!(field.ty, FieldType::Ref { .. }))
    }

    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field.name == name)
    }

    pub fn allows(&self, class: ClassId) -> bool {
        self.options.on.is_empty() || self.options.on.iter().any(|name| class.is_a(name))
    }

    pub fn validate(&self) -> Result<(), ComponentError> {
        if !is_valid_name(&self.name) {
            return Err(ComponentError::InvalidName {
                name: self.name.clone(),
            });
        }
        if crate::instance::object::ComponentKind::from_name(&self.name).is_some() {
            return Err(ComponentError::BuiltinName {
                name: self.name.clone(),
            });
        }
        if self.fields.is_empty() {
            return Err(ComponentError::NoFields {
                component: self.name.clone(),
            });
        }
        if self.fields.len() > MAX_FIELDS {
            return Err(ComponentError::TooManyFields {
                component: self.name.clone(),
                count: self.fields.len(),
            });
        }
        for (index, field) in self.fields.iter().enumerate() {
            if !is_valid_name(&field.name) {
                return Err(ComponentError::InvalidFieldName {
                    component: self.name.clone(),
                    field: field.name.clone(),
                });
            }
            if RESERVED_FIELDS.contains(&field.name.as_str()) {
                return Err(ComponentError::ReservedField {
                    component: self.name.clone(),
                    field: field.name.clone(),
                });
            }
            if self.fields[..index]
                .iter()
                .any(|other| other.name == field.name)
            {
                return Err(ComponentError::DuplicateField {
                    component: self.name.clone(),
                    field: field.name.clone(),
                });
            }
            let bad_default = |reason: String| ComponentError::BadDefault {
                component: self.name.clone(),
                field: field.name.clone(),
                reason,
            };
            if let FieldType::Enum(members) = &field.ty
                && members.is_empty()
            {
                return Err(bad_default("the enum has no members".into()));
            }
            if let FieldType::Ref {
                class: Some(class), ..
            } = &field.ty
                && api::class_by_name(class).is_none()
            {
                return Err(ComponentError::UnknownRefClass {
                    component: self.name.clone(),
                    field: field.name.clone(),
                    class: class.clone(),
                });
            }
            if field.ty.is_composite() && field.ty.holds_ref() {
                return Err(bad_default(
                    "a collection cannot hold Instances: a reference lives in a field of its own \
                     (Component.ref), where what happens when its target is destroyed is defined. \
                     Keep ids or names in the collection, or give each reference its own component"
                        .into(),
                ));
            }
            if field.ty.depth() > MAX_NESTING {
                return Err(bad_default(format!(
                    "collections nest at most {MAX_NESTING} deep inside one field"
                )));
            }
            if matches!(field.ty, FieldType::Ref { .. }) && field.default != FieldValue::Ref(None) {
                return Err(bad_default("a reference field starts as nil".into()));
            }
            match field.coerce(&self.name, field.default.clone()) {
                Ok(coerced) if coerced == field.default => {}
                Ok(coerced) => {
                    return Err(bad_default(format!(
                        "{} is outside the field's range (it would read as {})",
                        field.default.describe(),
                        coerced.describe()
                    )));
                }
                Err(error) => return Err(bad_default(error.to_string())),
            }
        }
        for class in &self.options.on {
            if api::class_by_name(class).is_none() {
                return Err(ComponentError::UnknownClass {
                    component: self.name.clone(),
                    class: class.clone(),
                });
            }
        }
        Ok(())
    }
}

pub fn map_key_order(a: &FieldValue, b: &FieldValue) -> std::cmp::Ordering {
    let rank = |value: &FieldValue| match value {
        FieldValue::Int(_) | FieldValue::Float(_) => 0,
        _ => 1,
    };
    let number = |value: &FieldValue| match value {
        FieldValue::Int(value) => *value as f64,
        FieldValue::Float(value) => *value,
        _ => 0.0,
    };
    rank(a).cmp(&rank(b)).then_with(|| match (a, b) {
        (FieldValue::String(a), FieldValue::String(b)) => a.cmp(b),
        _ => number(a).total_cmp(&number(b)),
    })
}

pub fn is_valid_name(name: &str) -> bool {
    InstanceArena::is_valid_attribute_name(name)
}

#[derive(Clone, Debug, PartialEq)]
pub enum ComponentError {
    InvalidName {
        name: String,
    },
    BuiltinName {
        name: String,
    },
    InvalidFieldName {
        component: String,
        field: String,
    },
    NoFields {
        component: String,
    },
    TooManyFields {
        component: String,
        count: usize,
    },
    DuplicateField {
        component: String,
        field: String,
    },
    ReservedField {
        component: String,
        field: String,
    },
    BadDefault {
        component: String,
        field: String,
        reason: String,
    },
    UnknownClass {
        component: String,
        class: String,
    },
    Unknown {
        name: String,
    },
    Undefined {
        component: String,
    },
    OrphanRow {
        component: String,
        instance: String,
    },
    ClassNotAllowed {
        component: String,
        class: String,
        allowed: String,
    },
    NotPresent {
        component: String,
        instance: String,
    },
    UnknownField {
        component: String,
        field: String,
        fields: String,
    },
    WrongType {
        component: String,
        field: String,
        expected: &'static str,
        got: String,
    },
    NotFinite {
        component: String,
        field: String,
    },
    NotInteger {
        component: String,
        field: String,
        value: f64,
    },
    NotAMember {
        component: String,
        field: String,
        value: String,
        members: String,
    },
    TooLong {
        component: String,
        field: String,
        max_length: usize,
        length: usize,
    },
    Missing,
    Requirement {
        component: String,
        required: String,
        cause: Box<ComponentError>,
    },
    RequiredBy {
        component: String,
        instance: String,
        by: String,
    },
    UnknownRefClass {
        component: String,
        field: String,
        class: String,
    },
    RefClass {
        component: String,
        field: String,
        class: String,
        target: String,
        target_class: String,
    },
    RefDestroyed {
        component: String,
        field: String,
        target: String,
    },
    ParallelPhase {
        component: String,
    },
}

impl std::fmt::Display for ComponentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BuiltinName { name } => write!(
                f,
                "{name:?} is a built-in component's name: use the built-in {name}, or \
                 rename the ComponentDefinition"
            ),
            Self::InvalidName { name } => write!(
                f,
                "{name:?} is not a valid component name: a component is named like an \
                 attribute (letters, digits and _, at most 100 characters, not starting with \
                 AST). Rename the ComponentDefinition"
            ),
            Self::InvalidFieldName { component, field } => write!(
                f,
                "{component} declares a field named {field:?}, which is not a valid field name: \
                 use letters, digits and _ (at most 100 characters)"
            ),
            Self::NoFields { component } => write!(
                f,
                "{component} declares no fields. A component with no fields is a tag: use \
                 instance:AddTag(\"{component}\") and query it with :with(\"{component}\") instead"
            ),
            Self::TooManyFields { component, count } => write!(
                f,
                "{component} declares {count} fields, and a component holds at most {MAX_FIELDS}. \
                 Split it into two components"
            ),
            Self::DuplicateField { component, field } => write!(
                f,
                "{component} declares the field {field} twice. Remove one of them"
            ),
            Self::ReservedField { component, field } => write!(
                f,
                "{component} declares a field named {field}, which a component handle already \
                 answers to (handle:Get(), handle:Set(t) and handle.Instance). Rename the field"
            ),
            Self::BadDefault {
                component,
                field,
                reason,
            } => write!(
                f,
                "the default of {component}.{field} does not fit the field: {reason}. Change \
                 the default or the field's type"
            ),
            Self::UnknownClass { component, class } => write!(
                f,
                "{component} lists {class:?} in `on`, and there is no class of that name. Use a \
                 class name such as \"Object\" or \"Folder\""
            ),
            Self::Unknown { name } => write!(
                f,
                "there is no component named {name} in this place. Define it with a \
                 ComponentDefinition named {name}"
            ),
            Self::Undefined { component } => write!(
                f,
                "{component} has no definition in this place: its saved values are kept, but \
                 nothing can read or write them until a ComponentDefinition named {component} \
                 defines it again"
            ),
            Self::OrphanRow {
                component,
                instance,
            } => write!(
                f,
                "{instance} carries saved {component} values its class may not have (the \
                 definition's `on` option). They are kept as they were saved; remove them, or \
                 add the class to `on`"
            ),
            Self::ClassNotAllowed {
                component,
                class,
                allowed,
            } => write!(
                f,
                "{component} cannot be added to {}: its definition allows only \
                 {allowed} (the `on` option). Add {class} to `on`, or put {component} on one \
                 of those",
                article(class)
            ),
            Self::NotPresent {
                component,
                instance,
            } => write!(f, "{component} was removed from {instance}"),
            Self::UnknownField {
                component,
                field,
                fields,
            } => write!(
                f,
                "{component} has no field {field}{}. Its fields are {fields}",
                crate::api::did_you_mean_hint(
                    field.rsplit('.').next().unwrap_or(field),
                    fields.split(", ")
                )
            ),
            Self::WrongType {
                component,
                field,
                expected,
                got,
            } => write!(f, "{component}.{field} expects {expected}, got a {got}"),
            Self::NotFinite { component, field } => write!(
                f,
                "{component}.{field} must be a finite number: NaN and infinity cannot be saved"
            ),
            Self::NotInteger {
                component,
                field,
                value,
            } => write!(
                f,
                "{component}.{field} is an integer field, and {value} is not a whole number. \
                 Round it first (math.floor, math.round)"
            ),
            Self::NotAMember {
                component,
                field,
                value,
                members,
            } => write!(
                f,
                "{component}.{field} is an enum, and {value:?} is not one of its members \
                 ({members})"
            ),
            Self::TooLong {
                component,
                field,
                max_length,
                length,
            } => write!(
                f,
                "{component}.{field} holds at most {max_length} characters, and the value has \
                 {length}. Shorten it, or raise the field's maxLength"
            ),
            Self::Missing => f.write_str("the instance no longer exists"),
            Self::Requirement {
                component,
                required,
                cause,
            } => write!(
                f,
                "{component} requires {required} (the `requires` option), which cannot be added \
                 with it: {cause}"
            ),
            Self::RequiredBy {
                component,
                instance,
                by,
            } => write!(
                f,
                "{component} cannot be removed from {instance}: {by} requires it (the `requires` \
                 option of {by}'s definition). Remove {by} first"
            ),
            Self::UnknownRefClass {
                component,
                field,
                class,
            } => write!(
                f,
                "{component}.{field} may point only at a {class:?}, and there is no class of that \
                 name. Use a class name such as \"Object\" or \"Folder\", or leave it out to allow \
                 any instance"
            ),
            Self::RefClass {
                component,
                field,
                class,
                target,
                target_class,
            } => write!(
                f,
                "{component}.{field} may point only at {}, and {target} is {}. Point it at {}, \
                 or widen the field's class in its definition",
                article(class),
                article(target_class),
                article(class)
            ),
            Self::RefDestroyed {
                component,
                field,
                target,
            } => write!(
                f,
                "{component}.{field} cannot point at {target}: it has been destroyed. Point it at \
                 a live instance, or set it to nil"
            ),
            Self::ParallelPhase { component } => write!(
                f,
                "{component} cannot be changed in the parallel phase: component writes are \
                 serial. Call task.synchronize() before writing"
            ),
        }
    }
}

impl std::error::Error for ComponentError {}

fn article(class: &str) -> String {
    let vowel = class
        .chars()
        .next()
        .is_some_and(|first| "AEIOU".contains(first.to_ascii_uppercase()));
    format!("{} {class}", if vowel { "an" } else { "a" })
}
