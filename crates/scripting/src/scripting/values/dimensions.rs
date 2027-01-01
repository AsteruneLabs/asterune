use glam::Vec2;
use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

#[derive(Clone, Copy)]
pub(crate) struct LuaVec2(pub(crate) Vec2);

impl mlua::FromLua for LuaVec2 {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaVec2>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Vector2".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaVec2 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Vector2");
        fields.add_field_method_get("X", |_, this| Ok(this.0.x));
        fields.add_field_method_get("Y", |_, this| Ok(this.0.y));
        fields.add_field_method_get("Magnitude", |_, this| Ok(this.0.length()));
        fields.add_field_method_get("Unit", |_, this| Ok(Self(this.0.normalize_or_zero())));
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Dot", |_, this, other: Self| Ok(this.0.dot(other.0)));
        methods.add_method("Lerp", |_, this, (other, alpha): (Self, f32)| {
            Ok(Self(this.0.lerp(other.0, alpha)))
        });
        methods.add_meta_method(MetaMethod::Add, |_, this, other: Self| {
            Ok(Self(this.0 + other.0))
        });
        methods.add_meta_method(MetaMethod::Sub, |_, this, other: Self| {
            Ok(Self(this.0 - other.0))
        });
        methods.add_meta_method(MetaMethod::Mul, |_, this, value: f32| {
            Ok(Self(this.0 * value))
        });
        methods.add_meta_method(MetaMethod::Div, |_, this, value: f32| {
            Ok(Self(this.0 / value))
        });
        methods.add_meta_method(MetaMethod::Unm, |_, this, ()| Ok(Self(-this.0)));
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(this.0 == other.0));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{}, {}", this.0.x, this.0.y))
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaUDim {
    pub(crate) scale: f32,
    pub(crate) offset: i32,
}

impl mlua::FromLua for LuaUDim {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaUDim>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "UDim".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaUDim {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "UDim");
        fields.add_field_method_get("Scale", |_, this| Ok(this.scale));
        fields.add_field_method_get("Offset", |_, this| Ok(this.offset));
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Add, |_, this, other: Self| {
            Ok(Self {
                scale: this.scale + other.scale,
                offset: this.offset + other.offset,
            })
        });
        methods.add_meta_method(MetaMethod::Sub, |_, this, other: Self| {
            Ok(Self {
                scale: this.scale - other.scale,
                offset: this.offset - other.offset,
            })
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{{{}, {}}}", this.scale, this.offset))
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaUDim2 {
    pub(crate) x: LuaUDim,
    pub(crate) y: LuaUDim,
}

impl mlua::FromLua for LuaUDim2 {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaUDim2>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "UDim2".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaUDim2 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "UDim2");
        fields.add_field_method_get("X", |_, this| Ok(this.x));
        fields.add_field_method_get("Y", |_, this| Ok(this.y));
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Add, |_, this, other: Self| {
            Ok(Self {
                x: LuaUDim {
                    scale: this.x.scale + other.x.scale,
                    offset: this.x.offset + other.x.offset,
                },
                y: LuaUDim {
                    scale: this.y.scale + other.y.scale,
                    offset: this.y.offset + other.y.offset,
                },
            })
        });
        methods.add_meta_method(MetaMethod::Sub, |_, this, other: Self| {
            Ok(Self {
                x: LuaUDim {
                    scale: this.x.scale - other.x.scale,
                    offset: this.x.offset - other.x.offset,
                },
                y: LuaUDim {
                    scale: this.y.scale - other.y.scale,
                    offset: this.y.offset - other.y.offset,
                },
            })
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "{{{}, {}}}, {{{}, {}}}",
                this.x.scale, this.x.offset, this.y.scale, this.y.offset
            ))
        });
    }
}
