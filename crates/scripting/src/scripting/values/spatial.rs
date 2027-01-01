use glam::{Quat, Vec3};
use mlua::{IntoLua, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting::values::transform::LuaTransform;

#[derive(Clone, Copy)]
pub(crate) struct LuaVec3(pub(crate) Vec3);

pub(crate) fn vec3_of(value: &Value) -> Option<Vec3> {
    match value {
        Value::Vector(vector) => Some(Vec3::new(vector.x(), vector.y(), vector.z())),
        _ => None,
    }
}

impl mlua::FromLua for LuaVec3 {
    fn from_lua(value: Value, _lua: &Lua) -> mlua::Result<Self> {
        vec3_of(&value)
            .map(LuaVec3)
            .ok_or_else(|| mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "Vector3".to_owned(),
                message: None,
            })
    }
}

impl IntoLua for LuaVec3 {
    fn into_lua(self, _lua: &Lua) -> mlua::Result<Value> {
        Ok(Value::Vector(mlua::Vector::new(
            self.0.x, self.0.y, self.0.z,
        )))
    }
}

pub(crate) fn install_vector_metatable(lua: &Lua) -> mlua::Result<()> {
    let lerp = lua.create_function(|_, (this, other, t): (LuaVec3, LuaVec3, f32)| {
        Ok(LuaVec3(this.0.lerp(other.0, t)))
    })?;
    let environment = lua.create_table()?;
    environment.raw_set("vector", lua.globals().get::<mlua::Table>("vector")?)?;
    environment.raw_set("math", lua.globals().get::<mlua::Table>("math")?)?;
    environment.set_safeenv(true);
    let index: mlua::Function = lua
        .load(VECTOR3_INDEX)
        .set_name("=Vector3")
        .set_environment(environment)
        .call(lerp)?;
    let metatable = lua.create_table()?;
    metatable.set("__type", "Vector3")?;
    metatable.set("__index", index)?;
    metatable.set(
        "__tostring",
        lua.create_function(|_, this: LuaVec3| {
            Ok(format!("{}, {}, {}", this.0.x, this.0.y, this.0.z))
        })?,
    )?;
    lua.set_type_metatable::<mlua::Vector>(Some(metatable));
    Ok(())
}

const VECTOR3_INDEX: &str = r#"
local Lerp = ...
local ZERO = vector.create(0, 0, 0)
local HUGE = math.huge
local function fold(pick)
    return function(first, ...)
        local result = first
        for index = 1, select('#', ...) do
            result = pick(result, (select(index, ...)))
        end
        return result
    end
end
local members = {
    Dot = function(a, b) return vector.dot(a, b) end,
    Cross = function(a, b) return vector.cross(a, b) end,
    Lerp = Lerp,
    Min = fold(vector.min),
    Max = fold(vector.max),
    Abs = function(v) return vector.abs(v) end,
    Ceil = function(v) return vector.ceil(v) end,
    Floor = function(v) return vector.floor(v) end,
    Sign = function(v) return vector.sign(v) end,
    FuzzyEq = function(a, b, epsilon)
        return vector.magnitude(a - b) <= (epsilon or 1e-5)
    end,
    Angle = function(a, b, axis)
        return vector.angle(a, b, axis)
    end,
}
return function(v, key)
    if key == "X" then
        return v.x
    elseif key == "Y" then
        return v.y
    elseif key == "Z" then
        return v.z
    elseif key == "x" then
        return v.x
    elseif key == "y" then
        return v.y
    elseif key == "z" then
        return v.z
    elseif key == "Magnitude" then
        return vector.magnitude(v)
    elseif key == "Unit" then
        local length = vector.magnitude(v)
        if length > 0 and length < HUGE then
            return vector.normalize(v)
        end
        return ZERO
    end
    return members[key]
end
"#;

pub(crate) mod documented {
    use super::*;

    #[derive(Clone, Copy)]
    pub(crate) struct LuaVec3(pub(crate) Vec3);

    impl mlua::FromLua for LuaVec3 {
        fn from_lua(value: Value, _lua: &Lua) -> mlua::Result<Self> {
            match value {
                Value::UserData(ud) => Ok(*ud.borrow::<LuaVec3>()?),
                other => Err(mlua::Error::FromLuaConversionError {
                    from: other.type_name(),
                    to: "Vector3".to_owned(),
                    message: None,
                }),
            }
        }
    }

    impl UserData for LuaVec3 {
        fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
            fields.add_meta_field("__type", "Vector3");
            fields.add_field_method_get("X", |_, this| Ok(this.0.x));
            fields.add_field_method_get("Y", |_, this| Ok(this.0.y));
            fields.add_field_method_get("Z", |_, this| Ok(this.0.z));
            fields.add_field_method_get("Magnitude", |_, this| Ok(this.0.length()));
            fields.add_field_method_get("Unit", |_, this| Ok(LuaVec3(this.0.normalize_or_zero())));
        }

        fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
            methods.add_method("Dot", |_, this, other: LuaVec3| Ok(this.0.dot(other.0)));
            methods.add_method("Cross", |_, this, other: LuaVec3| {
                Ok(LuaVec3(this.0.cross(other.0)))
            });
            methods.add_method("Lerp", |_, this, (other, t): (LuaVec3, f32)| {
                Ok(LuaVec3(this.0.lerp(other.0, t)))
            });
            methods.add_method("Min", |_, this, others: mlua::Variadic<LuaVec3>| {
                Ok(LuaVec3(others.iter().fold(this.0, |a, b| a.min(b.0))))
            });
            methods.add_method("Max", |_, this, others: mlua::Variadic<LuaVec3>| {
                Ok(LuaVec3(others.iter().fold(this.0, |a, b| a.max(b.0))))
            });
            methods.add_method("Abs", |_, this, ()| Ok(LuaVec3(this.0.abs())));
            methods.add_method("Ceil", |_, this, ()| Ok(LuaVec3(this.0.ceil())));
            methods.add_method("Floor", |_, this, ()| Ok(LuaVec3(this.0.floor())));
            methods.add_method("Sign", |_, this, ()| Ok(LuaVec3(this.0.signum())));
            methods.add_method(
                "FuzzyEq",
                |_, this, (other, epsilon): (LuaVec3, Option<f32>)| {
                    Ok(this.0.distance(other.0) <= epsilon.unwrap_or(1e-5))
                },
            );
            methods.add_method(
                "Angle",
                |_, this, (other, axis): (LuaVec3, Option<LuaVec3>)| {
                    let angle = this.0.angle_between(other.0);
                    Ok(match axis {
                        Some(axis) if this.0.cross(other.0).dot(axis.0) < 0.0 => -angle,
                        _ => angle,
                    })
                },
            );
            methods.add_meta_method(MetaMethod::Add, |_, this, other: LuaVec3| {
                Ok(LuaVec3(this.0 + other.0))
            });
            methods.add_meta_method(MetaMethod::Sub, |_, this, other: LuaVec3| {
                Ok(LuaVec3(this.0 - other.0))
            });
            methods.add_meta_method(MetaMethod::Mul, |_, this, value: Value| match value {
                Value::Number(n) => Ok(LuaVec3(this.0 * n as f32)),
                Value::Integer(n) => Ok(LuaVec3(this.0 * n as f32)),
                Value::UserData(ud) => Ok(LuaVec3(this.0 * ud.borrow::<LuaVec3>()?.0)),
                other => Err(mlua::Error::FromLuaConversionError {
                    from: other.type_name(),
                    to: "number or Vector3".to_owned(),
                    message: None,
                }),
            });
            methods.add_meta_method(MetaMethod::Div, |_, this, value: Value| match value {
                Value::Number(n) => Ok(LuaVec3(this.0 / n as f32)),
                Value::Integer(n) => Ok(LuaVec3(this.0 / n as f32)),
                other => Err(mlua::Error::FromLuaConversionError {
                    from: other.type_name(),
                    to: "number".to_owned(),
                    message: None,
                }),
            });
            methods.add_meta_method(MetaMethod::Unm, |_, this, ()| Ok(LuaVec3(-this.0)));
            methods.add_meta_method(MetaMethod::Eq, |_, this, other: LuaVec3| {
                Ok(this.0 == other.0)
            });
            methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
                Ok(format!("{}, {}, {}", this.0.x, this.0.y, this.0.z))
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaRay {
    pub(crate) origin: Vec3,
    pub(crate) direction: Vec3,
}

impl mlua::FromLua for LuaRay {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaRay>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Ray".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaRay {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Ray");
        fields.add_field_method_get("Origin", |_, this| Ok(LuaVec3(this.origin)));
        fields.add_field_method_get("Direction", |_, this| Ok(LuaVec3(this.direction)));
        let unit = |_: &Lua, this: &Self| {
            Ok(Self {
                origin: this.origin,
                direction: this.direction.normalize_or_zero(),
            })
        };
        fields.add_field_method_get("Unit", unit);
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("ClosestPoint", |_, this, point: LuaVec3| {
            let t = this.direction.dot(point.0 - this.origin);
            Ok(LuaVec3(if t < 0.0 {
                this.origin
            } else {
                this.origin + this.direction * t
            }))
        });
        methods.add_method("Distance", |_, this, point: LuaVec3| {
            let t = this.direction.dot(point.0 - this.origin);
            let closest = if t < 0.0 {
                this.origin
            } else {
                this.origin + this.direction * t
            };
            Ok(closest.distance(point.0))
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "{{{}, {}, {}}}, {{{}, {}, {}}}",
                this.origin.x,
                this.origin.y,
                this.origin.z,
                this.direction.x,
                this.direction.y,
                this.direction.z
            ))
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaRegion3 {
    pub(crate) min: Vec3,
    pub(crate) max: Vec3,
}

impl mlua::FromLua for LuaRegion3 {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaRegion3>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Region3".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaRegion3 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Region3");
        fields.add_field_method_get("Transform", |_, this| {
            Ok(LuaTransform {
                position: (this.min + this.max) * 0.5,
                rotation: Quat::IDENTITY,
                ..LuaTransform::IDENTITY
            })
        });
        fields.add_field_method_get("Size", |_, this| Ok(LuaVec3(this.max - this.min)));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("ExpandToGrid", |_, this, resolution: f32| {
            if !resolution.is_finite() || resolution <= 0.0 {
                return Err(mlua::Error::runtime(
                    "Resolution has to be a positive number",
                ));
            }
            Ok(Self {
                min: (this.min / resolution).floor() * resolution,
                max: (this.max / resolution).ceil() * resolution,
            })
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            let center = (this.min + this.max) * 0.5;
            let size = this.max - this.min;
            Ok(format!(
                "{}, {}, {}, 1, 0, 0, 0, 1, 0, 0, 0, 1; {}, {}, {}",
                center.x, center.y, center.z, size.x, size.y, size.z
            ))
        });
    }
}
