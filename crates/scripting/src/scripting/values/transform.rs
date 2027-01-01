use glam::{EulerRot, Mat3, Quat, Vec3};
use mlua::{
    IntoLua, Lua, MetaMethod, MultiValue, UserData, UserDataFields, UserDataMethods, Value,
    Variadic,
};

use crate::scripting::values::spatial::LuaVec3;

#[derive(Clone, Copy)]
pub(crate) struct LuaTransform {
    pub(crate) position: Vec3,
    #[allow(dead_code, reason = "never read: it is there to be zero")]
    pub(crate) zero: f32,
    pub(crate) rotation: Quat,
}

impl LuaTransform {
    pub(crate) const IDENTITY: Self = Self {
        position: Vec3::ZERO,
        zero: 0.0,
        rotation: Quat::IDENTITY,
    };

    pub(crate) fn identity_at(position: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            ..LuaTransform::IDENTITY
        }
    }

    fn inverse(self) -> Self {
        let rotation = self.rotation.conjugate();
        Self {
            position: rotation * -self.position,
            rotation,
            ..LuaTransform::IDENTITY
        }
    }

    #[inline]
    fn compose(self, other: Self) -> Self {
        Self {
            position: self.position + self.rotation * other.position,
            rotation: (self.rotation * other.rotation).normalize(),
            ..LuaTransform::IDENTITY
        }
    }
}

impl mlua::FromLua for LuaTransform {
    fn from_lua(value: Value, _lua: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(ud) => Ok(*ud.borrow::<LuaTransform>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Transform".to_owned(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaTransform {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Transform");
        fields.add_field_method_get("Position", |_, this| Ok(LuaVec3(this.position)));
        fields.add_field_method_get("X", |_, this| Ok(this.position.x));
        fields.add_field_method_get("Y", |_, this| Ok(this.position.y));
        fields.add_field_method_get("Z", |_, this| Ok(this.position.z));
        let look = |_: &Lua, this: &Self| Ok(LuaVec3(this.rotation * -Vec3::Z));
        let right = |_: &Lua, this: &Self| Ok(LuaVec3(this.rotation * Vec3::X));
        let up = |_: &Lua, this: &Self| Ok(LuaVec3(this.rotation * Vec3::Y));
        fields.add_field_method_get("LookVector", look);
        fields.add_field_method_get("RightVector", right);
        fields.add_field_method_get("UpVector", up);
        fields.add_field_method_get("XVector", right);
        fields.add_field_method_get("YVector", up);
        fields.add_field_method_get("ZVector", |_, this| Ok(LuaVec3(this.rotation * Vec3::Z)));
        fields.add_field_method_get("Rotation", |_, this| {
            Ok(LuaTransform {
                position: Vec3::ZERO,
                rotation: this.rotation,
                ..LuaTransform::IDENTITY
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Add, |_, this, other: LuaVec3| {
            Ok(LuaTransform {
                position: this.position + other.0,
                rotation: this.rotation,
                ..LuaTransform::IDENTITY
            })
        });
        methods.add_meta_method(MetaMethod::Sub, |_, this, other: LuaVec3| {
            Ok(LuaTransform {
                position: this.position - other.0,
                rotation: this.rotation,
                ..LuaTransform::IDENTITY
            })
        });
        methods.add_meta_method(MetaMethod::Mul, |lua, this, value: Value| match value {
            Value::Vector(vector) => {
                let vector = glam::Vec3::new(vector.x(), vector.y(), vector.z());
                mlua::IntoLua::into_lua(LuaVec3(this.position + this.rotation * vector), lua)
            }
            Value::UserData(ud) => {
                if let Ok(other) = ud.borrow::<LuaTransform>() {
                    let result = this.compose(*other);
                    drop(other);
                    Ok(Value::UserData(lua.create_userdata(result)?))
                } else {
                    Err(mlua::Error::runtime(
                        "Transform can only be multiplied by a Transform or Vector3",
                    ))
                }
            }
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Transform or Vector3".to_owned(),
                message: None,
            }),
        });
        methods.add_method("Inverse", |_, this, ()| Ok(this.inverse()));
        methods.add_method("ToWorldSpace", |_, this, other: LuaTransform| {
            Ok(this.compose(other))
        });
        methods.add_method("ToObjectSpace", |_, this, other: LuaTransform| {
            Ok(this.inverse().compose(other))
        });
        {
            methods.add_method(
                "PointToWorldSpace",
                |lua, this, points: Variadic<LuaVec3>| {
                    if points.is_empty() {
                        return Ok(MultiValue::from_iter([
                            LuaVec3(this.position).into_lua(lua)?
                        ]));
                    }
                    points
                        .into_iter()
                        .map(|point| LuaVec3(this.position + this.rotation * point.0).into_lua(lua))
                        .collect::<mlua::Result<MultiValue>>()
                },
            );
        }
        {
            methods.add_method(
                "PointToObjectSpace",
                |lua, this, points: Variadic<LuaVec3>| {
                    let inverse = this.rotation.conjugate();
                    let points: Vec<LuaVec3> = if points.is_empty() {
                        vec![LuaVec3(Vec3::ZERO)]
                    } else {
                        points.into_iter().collect()
                    };
                    points
                        .into_iter()
                        .map(|point| LuaVec3(inverse * (point.0 - this.position)).into_lua(lua))
                        .collect::<mlua::Result<MultiValue>>()
                },
            );
        }
        {
            methods.add_method(
                "VectorToWorldSpace",
                |lua, this, vectors: Variadic<LuaVec3>| {
                    let vectors: Vec<LuaVec3> = if vectors.is_empty() {
                        vec![LuaVec3(Vec3::ZERO)]
                    } else {
                        vectors.into_iter().collect()
                    };
                    vectors
                        .into_iter()
                        .map(|vector| LuaVec3(this.rotation * vector.0).into_lua(lua))
                        .collect::<mlua::Result<MultiValue>>()
                },
            );
        }
        {
            methods.add_method(
                "VectorToObjectSpace",
                |lua, this, vectors: Variadic<LuaVec3>| {
                    let inverse = this.rotation.conjugate();
                    let vectors: Vec<LuaVec3> = if vectors.is_empty() {
                        vec![LuaVec3(Vec3::ZERO)]
                    } else {
                        vectors.into_iter().collect()
                    };
                    vectors
                        .into_iter()
                        .map(|vector| LuaVec3(inverse * vector.0).into_lua(lua))
                        .collect::<mlua::Result<MultiValue>>()
                },
            );
        }
        methods.add_method("Lerp", |_, this, (other, alpha): (LuaTransform, f32)| {
            Ok(LuaTransform {
                position: this.position.lerp(other.position, alpha),
                rotation: this.rotation.slerp(other.rotation, alpha).normalize(),
                ..LuaTransform::IDENTITY
            })
        });
        methods.add_method("ToEulerAnglesXYZ", |_, this, ()| {
            Ok(this.rotation.to_euler(EulerRot::XYZ))
        });
        methods.add_method("ToEulerAnglesYXZ", |_, this, ()| {
            let (y, x, z) = this.rotation.to_euler(EulerRot::YXZ);
            Ok((x, y, z))
        });
        methods.add_method("ToOrientation", |_, this, ()| {
            let (y, x, z) = this.rotation.to_euler(EulerRot::YXZ);
            Ok((x, y, z))
        });
        methods.add_method("ToAxisAngle", |lua, this, ()| {
            let (axis, angle) = this.rotation.to_axis_angle();
            Ok(MultiValue::from_iter([
                LuaVec3(axis).into_lua(lua)?,
                Value::Number(f64::from(angle)),
            ]))
        });
        methods.add_method("Orthonormalize", |_, this, ()| {
            Ok(LuaTransform {
                position: this.position,
                rotation: this.rotation.normalize(),
                ..LuaTransform::IDENTITY
            })
        });
        methods.add_method(
            "FuzzyEq",
            |_, this, (other, epsilon): (LuaTransform, Option<f32>)| {
                let epsilon = epsilon.unwrap_or(1e-5).abs();
                Ok(this.position.abs_diff_eq(other.position, epsilon)
                    && this.rotation.dot(other.rotation).abs() >= 1.0 - epsilon)
            },
        );
        methods.add_method("GetComponents", |_, this, ()| {
            let matrix = Mat3::from_quat(this.rotation);
            Ok(MultiValue::from_iter(
                [
                    this.position.x,
                    this.position.y,
                    this.position.z,
                    matrix.x_axis.x,
                    matrix.y_axis.x,
                    matrix.z_axis.x,
                    matrix.x_axis.y,
                    matrix.y_axis.y,
                    matrix.z_axis.y,
                    matrix.x_axis.z,
                    matrix.y_axis.z,
                    matrix.z_axis.z,
                ]
                .map(|value| Value::Number(f64::from(value))),
            ))
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: LuaTransform| {
            Ok(this.position == other.position
                && this.rotation.dot(other.rotation).abs() > 0.999_999)
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            let matrix = Mat3::from_quat(this.rotation);
            Ok(format!(
                "{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}",
                this.position.x,
                this.position.y,
                this.position.z,
                matrix.x_axis.x,
                matrix.y_axis.x,
                matrix.z_axis.x,
                matrix.x_axis.y,
                matrix.y_axis.y,
                matrix.z_axis.y,
                matrix.x_axis.z,
                matrix.y_axis.z,
                matrix.z_axis.z,
            ))
        });
    }
}
