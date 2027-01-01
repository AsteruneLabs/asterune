use glam::Vec2;
use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::identity::LuaEnumItem;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LuaVec3int16 {
    pub(super) x: i16,
    pub(super) y: i16,
    pub(super) z: i16,
}

impl mlua::FromLua for LuaVec3int16 {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaVec3int16>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Vector3int16".into(),
                message: None,
            }),
        }
    }
}

fn vec3int16_value(value: &Value) -> mlua::Result<Option<LuaVec3int16>> {
    match value {
        Value::UserData(value) => Ok(Some(*value.borrow::<LuaVec3int16>()?)),
        _ => Ok(None),
    }
}

fn numeric_value(value: &Value) -> Option<f64> {
    match value {
        Value::Number(value) => Some(*value),
        Value::Integer(value) => Some(*value as f64),
        _ => None,
    }
}

impl UserData for LuaVec3int16 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Vector3int16");
        fields.add_field_method_get("X", |_, this| Ok(this.x));
        fields.add_field_method_get("Y", |_, this| Ok(this.y));
        fields.add_field_method_get("Z", |_, this| Ok(this.z));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Add, |_, this, other: Self| {
            Ok(Self {
                x: this.x.wrapping_add(other.x),
                y: this.y.wrapping_add(other.y),
                z: this.z.wrapping_add(other.z),
            })
        });
        methods.add_meta_method(MetaMethod::Sub, |_, this, other: Self| {
            Ok(Self {
                x: this.x.wrapping_sub(other.x),
                y: this.y.wrapping_sub(other.y),
                z: this.z.wrapping_sub(other.z),
            })
        });
        methods.add_meta_function(MetaMethod::Mul, |_, (left, right): (Value, Value)| {
            match (vec3int16_value(&left)?, vec3int16_value(&right)?) {
                (Some(a), Some(b)) => Ok(Self {
                    x: a.x.wrapping_mul(b.x),
                    y: a.y.wrapping_mul(b.y),
                    z: a.z.wrapping_mul(b.z),
                }),
                (Some(vector), None) => {
                    let scalar = numeric_value(&right).ok_or_else(|| {
                        mlua::Error::FromLuaConversionError {
                            from: right.type_name(),
                            to: "number".into(),
                            message: None,
                        }
                    })?;
                    Ok(Self {
                        x: (vector.x as f64 * scalar) as i16,
                        y: (vector.y as f64 * scalar) as i16,
                        z: (vector.z as f64 * scalar) as i16,
                    })
                }
                (None, Some(vector)) => {
                    let scalar = numeric_value(&left).ok_or_else(|| {
                        mlua::Error::FromLuaConversionError {
                            from: left.type_name(),
                            to: "number".into(),
                            message: None,
                        }
                    })?;
                    Ok(Self {
                        x: (scalar * vector.x as f64) as i16,
                        y: (scalar * vector.y as f64) as i16,
                        z: (scalar * vector.z as f64) as i16,
                    })
                }
                (None, None) => Err(mlua::Error::FromLuaConversionError {
                    from: left.type_name(),
                    to: "Vector3int16 or number".into(),
                    message: None,
                }),
            }
        });
        methods.add_meta_function(MetaMethod::Div, |_, (left, right): (Value, Value)| {
            match (vec3int16_value(&left)?, vec3int16_value(&right)?) {
                (Some(a), Some(b)) => {
                    if b.x == 0 || b.y == 0 || b.z == 0 {
                        return Err(mlua::Error::runtime("Divide by zero exception"));
                    }
                    Ok(Self {
                        x: a.x / b.x,
                        y: a.y / b.y,
                        z: a.z / b.z,
                    })
                }
                (Some(vector), None) => {
                    let scalar = numeric_value(&right).ok_or_else(|| {
                        mlua::Error::FromLuaConversionError {
                            from: right.type_name(),
                            to: "number".into(),
                            message: None,
                        }
                    })?;
                    if scalar == 0.0 {
                        return Err(mlua::Error::runtime("Divide by zero exception"));
                    }
                    Ok(Self {
                        x: (vector.x as f64 / scalar) as i16,
                        y: (vector.y as f64 / scalar) as i16,
                        z: (vector.z as f64 / scalar) as i16,
                    })
                }
                (None, Some(vector)) => {
                    if vector.x == 0 || vector.y == 0 || vector.z == 0 {
                        return Err(mlua::Error::runtime("Divide by zero exception"));
                    }
                    let scalar = numeric_value(&left).ok_or_else(|| {
                        mlua::Error::FromLuaConversionError {
                            from: left.type_name(),
                            to: "number".into(),
                            message: None,
                        }
                    })?;
                    Ok(Self {
                        x: (scalar / vector.x as f64) as i16,
                        y: (scalar / vector.y as f64) as i16,
                        z: (scalar / vector.z as f64) as i16,
                    })
                }
                (None, None) => Err(mlua::Error::FromLuaConversionError {
                    from: left.type_name(),
                    to: "Vector3int16 or number".into(),
                    message: None,
                }),
            }
        });
        methods.add_meta_method(MetaMethod::Unm, |_, this, ()| {
            Ok(Self {
                x: -this.x,
                y: -this.y,
                z: -this.z,
            })
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{}, {}, {}", this.x, this.y, this.z))
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LuaRegion3int16 {
    pub(super) min: LuaVec3int16,
    pub(super) max: LuaVec3int16,
}

impl mlua::FromLua for LuaRegion3int16 {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaRegion3int16>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Region3int16".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaRegion3int16 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Region3int16");
        fields.add_field_method_get("Min", |_, this| Ok(this.min));
        fields.add_field_method_get("Max", |_, this| Ok(this.max));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "{{{}, {}, {}}}, {{{}, {}, {}}}",
                this.min.x, this.min.y, this.min.z, this.max.x, this.max.y, this.max.z
            ))
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaRegion2 {
    pub(super) min: Vec2,
    pub(super) max: Vec2,
}

impl mlua::FromLua for LuaRegion2 {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaRegion2>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Region2".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaRegion2 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Region2");
        fields.add_field_method_get("Min", |_, this| Ok(LuaVec2(this.min)));
        fields.add_field_method_get("Max", |_, this| Ok(LuaVec2(this.max)));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "{{{}, {}}}, {{{}, {}}}",
                this.min.x, this.min.y, this.max.x, this.max.y
            ))
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LuaFaces(pub(super) u8);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LuaAxes(pub(super) u8);

impl mlua::FromLua for LuaFaces {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaFaces>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Faces".into(),
                message: None,
            }),
        }
    }
}

impl mlua::FromLua for LuaAxes {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaAxes>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Axes".into(),
                message: None,
            }),
        }
    }
}

pub(super) fn normal_id_mask(value: u32) -> Option<u8> {
    match value {
        0 => Some(0x01),
        1 => Some(0x02),
        2 => Some(0x04),
        3 => Some(0x08),
        4 => Some(0x10),
        5 => Some(0x20),
        _ => None,
    }
}

pub(super) fn normal_id_axis_mask(value: u32) -> Option<u8> {
    match value {
        0 | 3 => Some(0x01),
        1 | 4 => Some(0x02),
        2 | 5 => Some(0x04),
        _ => None,
    }
}

pub(super) fn enum_arg(value: Value) -> mlua::Result<LuaEnumItem> {
    match value {
        Value::UserData(value) => Ok(value.borrow::<LuaEnumItem>()?.clone()),
        other => Err(mlua::Error::FromLuaConversionError {
            from: other.type_name(),
            to: "EnumItem".into(),
            message: None,
        }),
    }
}

impl UserData for LuaFaces {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Faces");
        fields.add_field_method_get("Right", |_, this| Ok((this.0 & 0x01) != 0));
        fields.add_field_method_get("Top", |_, this| Ok((this.0 & 0x02) != 0));
        fields.add_field_method_get("Back", |_, this| Ok((this.0 & 0x04) != 0));
        fields.add_field_method_get("Left", |_, this| Ok((this.0 & 0x08) != 0));
        fields.add_field_method_get("Bottom", |_, this| Ok((this.0 & 0x10) != 0));
        fields.add_field_method_get("Front", |_, this| Ok((this.0 & 0x20) != 0));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("Faces({:#04x})", this.0))
        });
    }
}

impl UserData for LuaAxes {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Axes");
        fields.add_field_method_get("X", |_, this| Ok((this.0 & 0x01) != 0));
        fields.add_field_method_get("Y", |_, this| Ok((this.0 & 0x02) != 0));
        fields.add_field_method_get("Z", |_, this| Ok((this.0 & 0x04) != 0));
        fields.add_field_method_get("Right", |_, this| Ok((this.0 & 0x01) != 0));
        fields.add_field_method_get("Left", |_, this| Ok((this.0 & 0x01) != 0));
        fields.add_field_method_get("Top", |_, this| Ok((this.0 & 0x02) != 0));
        fields.add_field_method_get("Bottom", |_, this| Ok((this.0 & 0x02) != 0));
        fields.add_field_method_get("Back", |_, this| Ok((this.0 & 0x04) != 0));
        fields.add_field_method_get("Front", |_, this| Ok((this.0 & 0x04) != 0));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("Axes({:#04x})", this.0))
        });
    }
}
