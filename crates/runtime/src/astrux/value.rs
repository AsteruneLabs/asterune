use glam::{Vec2, Vec3};

use crate::reflection::{EnumValue, UDimValue, Variant};
use crate::world::UDim2;
use crate::world_api::Color;

pub trait IntoVariant {
    fn into_variant(self) -> Variant;
}

impl IntoVariant for Variant {
    fn into_variant(self) -> Variant {
        self
    }
}

impl IntoVariant for bool {
    fn into_variant(self) -> Variant {
        Variant::Bool(self)
    }
}

macro_rules! ints {
    ($($t:ty),*) => {$(
        impl IntoVariant for $t {
            fn into_variant(self) -> Variant {
                Variant::Int(i64::from(self))
            }
        }
    )*};
}
ints!(i8, i16, i32, i64, u8, u16, u32);

impl IntoVariant for f32 {
    fn into_variant(self) -> Variant {
        Variant::Float(f64::from(self))
    }
}

impl IntoVariant for f64 {
    fn into_variant(self) -> Variant {
        Variant::Float(self)
    }
}

impl IntoVariant for &str {
    fn into_variant(self) -> Variant {
        Variant::String(self.to_owned())
    }
}

impl IntoVariant for String {
    fn into_variant(self) -> Variant {
        Variant::String(self)
    }
}

impl IntoVariant for UDim2 {
    fn into_variant(self) -> Variant {
        Variant::UDim2([
            UDimValue {
                scale: self.x_scale,
                offset: self.x_offset,
            },
            UDimValue {
                scale: self.y_scale,
                offset: self.y_offset,
            },
        ])
    }
}

impl IntoVariant for UDimValue {
    fn into_variant(self) -> Variant {
        Variant::UDim(self)
    }
}

impl IntoVariant for Vec2 {
    fn into_variant(self) -> Variant {
        Variant::Vector2(self.to_array())
    }
}

impl IntoVariant for Vec3 {
    fn into_variant(self) -> Variant {
        Variant::Vector3(self.to_array())
    }
}

impl IntoVariant for Color {
    fn into_variant(self) -> Variant {
        Variant::Color(self.to_array())
    }
}

pub fn udim(scale: f32, offset: i32) -> UDimValue {
    UDimValue { scale, offset }
}

pub fn enum_item(enum_name: &str, item: &str) -> Variant {
    crate::enums::enum_types()
        .find(|(name, _)| *name == enum_name)
        .and_then(|(name, items)| {
            items
                .iter()
                .find(|(candidate, _)| *candidate == item)
                .map(|(_, value)| {
                    Variant::Enum(EnumValue {
                        enum_name: name,
                        value: *value,
                    })
                })
        })
        .unwrap_or_else(|| Variant::String(format!("{enum_name}.{item}")))
}
