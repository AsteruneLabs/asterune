use glam::{EulerRot, Mat3, Quat, Vec2, Vec3};
use mlua::{Lua, Value, Variadic};

use crate::scripting::context::Ctx;
use crate::scripting::host::helpers::{Coerced, value_as_f32};
use crate::scripting::objects::object::material_from_value;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use crate::scripting::values::identity::{LuaEnumItem, LuaPhysicalProperties};
use crate::scripting::values::query::{LuaOverlapParams, LuaRaycastParams};
use crate::scripting::values::spatial;
use crate::scripting::values::spatial::{LuaRay, LuaRegion3, LuaVec3};
use crate::scripting::values::transform::LuaTransform;
use crate::shared_state::Shared;
use crate::world::WorldQueryFilter;
use crate::{PhysicalProperties, enums};

unsafe extern "C-unwind" fn vector3_new(state: *mut mlua::ffi::lua_State) -> std::ffi::c_int {
    // SAFETY: the running call's own arguments and stack.
    unsafe {
        let x = Coerced::from_stack(state, 1).f32();
        let y = Coerced::from_stack(state, 2).f32();
        let z = Coerced::from_stack(state, 3).f32();
        mlua::ffi::lua_pushvector(state, x, y, z);
    }
    1
}

const LOOK_AT_DEGENERATE: f32 = 0.001;

pub(super) fn install_value_constructors(
    lua: &Lua,
    globals: &mlua::Table,
    ctx: &Ctx,
) -> mlua::Result<()> {
    install_pure_value_constructors(lua, globals)?;
    install_world_value_constructors(lua, globals, ctx)
}

pub(crate) fn install_pure_value_constructors(
    lua: &Lua,
    globals: &mlua::Table,
) -> mlua::Result<()> {
    spatial::install_vector_metatable(lua)?;
    let vector2 = lua.create_table()?;
    vector2.set(
        "new",
        lua.create_function(|_, (x, y): (Coerced, Coerced)| {
            Ok(LuaVec2(Vec2::new(x.f32(), y.f32())))
        })?,
    )?;
    vector2.set("zero", LuaVec2(Vec2::ZERO))?;
    vector2.set("one", LuaVec2(Vec2::ONE))?;
    globals.set("Vector2", vector2)?;

    let udim = lua.create_table()?;
    udim.set(
        "new",
        lua.create_function(|_, (scale, offset): (Coerced, Coerced)| {
            Ok(LuaUDim {
                scale: scale.f32(),
                offset: offset.i32(),
            })
        })?,
    )?;
    globals.set("UDim", udim)?;

    let udim2 = lua.create_table()?;
    udim2.set(
        "new",
        lua.create_function(|_, args: Variadic<Coerced>| {
            let at = |index: usize| args.get(index).copied().unwrap_or_default();
            Ok(LuaUDim2 {
                x: LuaUDim {
                    scale: at(0).f32(),
                    offset: at(1).i32(),
                },
                y: LuaUDim {
                    scale: at(2).f32(),
                    offset: at(3).i32(),
                },
            })
        })?,
    )?;
    udim2.set(
        "fromScale",
        lua.create_function(|_, (x, y): (Coerced, Coerced)| {
            Ok(LuaUDim2 {
                x: LuaUDim {
                    scale: x.f32(),
                    offset: 0,
                },
                y: LuaUDim {
                    scale: y.f32(),
                    offset: 0,
                },
            })
        })?,
    )?;
    udim2.set(
        "fromOffset",
        lua.create_function(|_, (x, y): (Coerced, Coerced)| {
            Ok(LuaUDim2 {
                x: LuaUDim {
                    scale: 0.0,
                    offset: x.i32(),
                },
                y: LuaUDim {
                    scale: 0.0,
                    offset: y.i32(),
                },
            })
        })?,
    )?;
    globals.set("UDim2", udim2)?;

    let vector3 = lua.create_table()?;
    // SAFETY: `vector3_new` reads its arguments with the raw API and never
    // raises.
    vector3.set("new", unsafe { lua.create_c_function(vector3_new)? })?;
    vector3.set("zero", LuaVec3(Vec3::ZERO))?;
    vector3.set("one", LuaVec3(Vec3::ONE))?;
    vector3.set("xAxis", LuaVec3(Vec3::X))?;
    vector3.set("yAxis", LuaVec3(Vec3::Y))?;
    vector3.set("zAxis", LuaVec3(Vec3::Z))?;
    vector3.set(
        "FromNormalId",
        lua.create_function(|_, face: LuaEnumItem| {
            if face.enum_type != "NormalId" {
                return Err(mlua::Error::runtime(
                    "Vector3.FromNormalId expects an Enum.NormalId",
                ));
            }
            Ok(LuaVec3(match face.value {
                0 => Vec3::X,
                1 => Vec3::Y,
                2 => Vec3::Z,
                3 => Vec3::NEG_X,
                4 => Vec3::NEG_Y,
                _ => Vec3::NEG_Z,
            }))
        })?,
    )?;
    vector3.set(
        "FromAxis",
        lua.create_function(|_, axis: LuaEnumItem| {
            if axis.enum_type != "Axis" {
                return Err(mlua::Error::runtime(
                    "Vector3.FromAxis expects an Enum.Axis",
                ));
            }
            Ok(LuaVec3(match axis.value {
                0 => Vec3::X,
                1 => Vec3::Y,
                _ => Vec3::Z,
            }))
        })?,
    )?;
    globals.set("Vector3", vector3)?;

    let ray = lua.create_table()?;
    ray.set(
        "new",
        lua.create_function(
            |_, (origin, direction): (Option<LuaVec3>, Option<LuaVec3>)| {
                Ok(LuaRay {
                    origin: origin.unwrap_or(LuaVec3(Vec3::ZERO)).0,
                    direction: direction.unwrap_or(LuaVec3(Vec3::ZERO)).0,
                })
            },
        )?,
    )?;
    globals.set("Ray", ray)?;

    let region3 = lua.create_table()?;
    region3.set(
        "new",
        lua.create_function(|_, (min, max): (Option<LuaVec3>, Option<LuaVec3>)| {
            Ok(LuaRegion3 {
                min: min.unwrap_or(LuaVec3(Vec3::ZERO)).0,
                max: max.unwrap_or(LuaVec3(Vec3::ZERO)).0,
            })
        })?,
    )?;
    globals.set("Region3", region3)?;

    let color3 = lua.create_table()?;
    color3.set(
        "new",
        lua.create_function(|_, (r, g, b): (Coerced, Coerced, Coerced)| {
            Ok(LuaColor([
                r.f32().clamp(0.0, 1.0),
                g.f32().clamp(0.0, 1.0),
                b.f32().clamp(0.0, 1.0),
            ]))
        })?,
    )?;
    color3.set(
        "fromRGB",
        lua.create_function(|_, (r, g, b): (Coerced, Coerced, Coerced)| {
            Ok(LuaColor([
                r.f32().clamp(0.0, 255.0) / 255.0,
                g.f32().clamp(0.0, 255.0) / 255.0,
                b.f32().clamp(0.0, 255.0) / 255.0,
            ]))
        })?,
    )?;
    color3.set(
        "fromHex",
        lua.create_function(|_, hex: String| {
            let digits = hex.trim().trim_start_matches('#');
            let channels: Vec<u8> = match digits.len() {
                3 => digits
                    .chars()
                    .map(|digit| digit.to_digit(16).map(|value| (value * 17) as u8).ok_or(()))
                    .collect::<Result<_, ()>>(),
                6 => (0..3)
                    .map(|index| {
                        u8::from_str_radix(&digits[index * 2..index * 2 + 2], 16).map_err(|_| ())
                    })
                    .collect::<Result<_, ()>>(),
                _ => Err(()),
            }
            .map_err(|()| {
                mlua::Error::runtime(format!(
                    "Color.fromHex expects '#RGB' or '#RRGGBB', got '{hex}'"
                ))
            })?;
            Ok(LuaColor([
                f32::from(channels[0]) / 255.0,
                f32::from(channels[1]) / 255.0,
                f32::from(channels[2]) / 255.0,
            ]))
        })?,
    )?;
    color3.set(
        "toHex",
        lua.create_function(|_, color: LuaColor| {
            let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            Ok(format!(
                "#{:02X}{:02X}{:02X}",
                channel(color.0[0]),
                channel(color.0[1]),
                channel(color.0[2])
            ))
        })?,
    )?;
    color3.set(
        "fromHSV",
        lua.create_function(|_, (hue, saturation, value): (f32, f32, f32)| {
            if !hue.is_finite() || !saturation.is_finite() || !value.is_finite() {
                return Err(mlua::Error::runtime("HSV components must be finite"));
            }
            let sector = hue.rem_euclid(1.0) * 6.0;
            let saturation = saturation.clamp(0.0, 1.0);
            let value = value.clamp(0.0, 1.0);
            let fraction = sector.fract();
            let low = value * (1.0 - saturation);
            let falling = value * (1.0 - saturation * fraction);
            let rising = value * (1.0 - saturation * (1.0 - fraction));
            Ok(LuaColor(match sector as u32 {
                0 => [value, rising, low],
                1 => [falling, value, low],
                2 => [low, value, rising],
                3 => [low, falling, value],
                4 => [rising, low, value],
                _ => [value, low, falling],
            }))
        })?,
    )?;
    globals.set("Color", color3)?;

    let transform = lua.create_table()?;
    transform.set(
        "new",
        lua.create_function(|_, args: Variadic<Value>| {
            let number = |index: usize| Coerced::from_value(&args[index]).f32();
            let position = |start: usize| -> mlua::Result<Vec3> {
                let value = Vec3::new(number(start), number(start + 1), number(start + 2));
                if value.is_finite() {
                    Ok(value)
                } else {
                    Err(mlua::Error::runtime("Transform position must be finite"))
                }
            };

            match args.len() {
                0 => Ok(LuaTransform::identity_at(Vec3::ZERO)),
                1 => {
                    let Some(position) = spatial::vec3_of(&args[0]) else {
                        return Err(mlua::Error::runtime("Transform.new expects one Vector3"));
                    };
                    if !position.is_finite() {
                        return Err(mlua::Error::runtime("Transform position must be finite"));
                    }
                    Ok(LuaTransform::identity_at(position))
                }
                2 => {
                    let vector = crate::scripting::values::spatial::vec3_of;
                    let (Some(position), Some(target)) = (vector(&args[0]), vector(&args[1]))
                    else {
                        return Err(mlua::Error::runtime(
                            "Transform.new expects two Vector3 values",
                        ));
                    };
                    if !position.is_finite() || !target.is_finite() {
                        return Err(mlua::Error::runtime(
                            "Transform look-at vectors must be finite",
                        ));
                    }
                    let back = (position - target).normalize_or_zero();
                    if back.length_squared() == 0.0 {
                        return Ok(LuaTransform::identity_at(position));
                    }
                    let mut right = Vec3::Y.cross(back).normalize_or_zero();
                    if right.length_squared() == 0.0 {
                        right = Vec3::X;
                    }
                    let up = back.cross(right).normalize();
                    Ok(LuaTransform {
                        position,
                        rotation: Quat::from_mat3(&Mat3::from_cols(right, up, back)),
                        ..LuaTransform::IDENTITY
                    })
                }
                3 => Ok(LuaTransform::identity_at(position(0)?)),
                7 => {
                    let rotation = Quat::from_xyzw(number(3), number(4), number(5), number(6));
                    if !rotation.is_finite() || rotation.length_squared() <= 1e-12 {
                        return Err(mlua::Error::runtime(
                            "Transform quaternion must be finite and non-zero",
                        ));
                    }
                    Ok(LuaTransform {
                        position: position(0)?,
                        rotation: rotation.normalize(),
                        ..LuaTransform::IDENTITY
                    })
                }
                12 => {
                    let rotation = Mat3::from_cols(
                        Vec3::new(number(3), number(6), number(9)),
                        Vec3::new(number(4), number(7), number(10)),
                        Vec3::new(number(5), number(8), number(11)),
                    );
                    if !rotation.is_finite() || rotation.determinant().abs() <= 1e-6 {
                        return Err(mlua::Error::runtime(
                            "Transform rotation matrix must be finite and invertible",
                        ));
                    }
                    Ok(LuaTransform {
                        position: position(0)?,
                        rotation: Quat::from_mat3(&rotation).normalize(),
                        ..LuaTransform::IDENTITY
                    })
                }
                count => Err(mlua::Error::runtime(format!(
                    "Invalid number of arguments: {count}"
                ))),
            }
        })?,
    )?;
    let angles = lua.create_function(|_, (x, y, z): (f32, f32, f32)| {
        Ok(LuaTransform {
            position: Vec3::ZERO,
            rotation: Quat::from_euler(EulerRot::XYZ, x, y, z),
            ..LuaTransform::IDENTITY
        })
    })?;
    transform.set("Angles", angles.clone())?;
    transform.set("fromEulerAnglesXYZ", angles)?;
    transform.set(
        "fromAxisAngle",
        lua.create_function(|_, (axis, angle): (LuaVec3, f32)| {
            if !axis.0.is_finite() || !angle.is_finite() || axis.0.length_squared() == 0.0 {
                return Err(mlua::Error::runtime(
                    "Transform.fromAxisAngle expects a finite non-zero axis and angle",
                ));
            }
            Ok(LuaTransform {
                position: Vec3::ZERO,
                rotation: Quat::from_axis_angle(axis.0.normalize(), angle),
                ..LuaTransform::IDENTITY
            })
        })?,
    )?;
    transform.set(
        "lookAt",
        lua.create_function(
            |_, (origin, target, up): (LuaVec3, LuaVec3, Option<LuaVec3>)| {
                look_at(origin.0, target.0, up.map_or(Vec3::Y, |up| up.0))
            },
        )?,
    )?;
    transform.set(
        "lookAlong",
        lua.create_function(
            |_, (origin, direction, up): (LuaVec3, LuaVec3, Option<LuaVec3>)| {
                look_at(
                    origin.0,
                    origin.0 + direction.0,
                    up.map_or(Vec3::Y, |up| up.0),
                )
            },
        )?,
    )?;
    transform.set(
        "identity",
        LuaTransform {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            ..LuaTransform::IDENTITY
        },
    )?;
    let orientation = lua.create_function(|_, (x, y, z): (f32, f32, f32)| {
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return Err(mlua::Error::runtime("Transform angles must be finite"));
        }
        Ok(LuaTransform {
            position: Vec3::ZERO,
            rotation: Quat::from_euler(EulerRot::YXZ, y, x, z),
            ..LuaTransform::IDENTITY
        })
    })?;
    transform.set("fromOrientation", orientation.clone())?;
    transform.set("fromEulerAnglesYXZ", orientation)?;
    transform.set(
        "fromEulerAngles",
        lua.create_function(
            |_, (x, y, z, order): (f32, f32, f32, Option<LuaEnumItem>)| {
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    return Err(mlua::Error::runtime("Transform angles must be finite"));
                }
                let order = match order {
                    None => "XYZ",
                    Some(item) if item.enum_type == "RotationOrder" => item.name,
                    Some(_) => {
                        return Err(mlua::Error::runtime(
                            "Transform.fromEulerAngles expects an Enum.RotationOrder",
                        ));
                    }
                };
                let (axis, angles) = match order {
                    "XZY" => (EulerRot::XZY, (x, z, y)),
                    "YXZ" => (EulerRot::YXZ, (y, x, z)),
                    "YZX" => (EulerRot::YZX, (y, z, x)),
                    "ZXY" => (EulerRot::ZXY, (z, x, y)),
                    "ZYX" => (EulerRot::ZYX, (z, y, x)),
                    _ => (EulerRot::XYZ, (x, y, z)),
                };
                Ok(LuaTransform {
                    position: Vec3::ZERO,
                    rotation: Quat::from_euler(axis, angles.0, angles.1, angles.2),
                    ..LuaTransform::IDENTITY
                })
            },
        )?,
    )?;
    transform.set(
        "fromMatrix",
        lua.create_function(
            |_, (position, x, y, z): (LuaVec3, LuaVec3, LuaVec3, Option<LuaVec3>)| {
                let z = z.map_or_else(|| x.0.cross(y.0), |z| z.0);
                if ![position.0, x.0, y.0, z].iter().all(|v| v.is_finite())
                    || x.0.length_squared() == 0.0
                    || y.0.length_squared() == 0.0
                    || z.length_squared() == 0.0
                {
                    return Err(mlua::Error::runtime(
                        "Transform.fromMatrix expects a finite position and non-zero axes",
                    ));
                }
                let x = x.0.normalize();
                let z = z.normalize();
                let y = z.cross(x).normalize();
                Ok(LuaTransform {
                    position: position.0,
                    rotation: Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize(),
                    ..LuaTransform::IDENTITY
                })
            },
        )?,
    )?;
    globals.set("Transform", transform)?;
    Ok(())
}

fn look_at(origin: Vec3, target: Vec3, up: Vec3) -> mlua::Result<LuaTransform> {
    if !origin.is_finite() || !target.is_finite() || !up.is_finite() {
        return Err(mlua::Error::runtime(
            "Transform look-at vectors must be finite",
        ));
    }
    let back = (origin - target).normalize_or(Vec3::Z);
    let mut right = up.cross(back).normalize_or_zero();
    if right.length_squared() < LOOK_AT_DEGENERATE {
        let fallback = if back.y.abs() < 0.99 {
            Vec3::Y
        } else {
            Vec3::X
        };
        right = fallback.cross(back).normalize();
    }
    Ok(LuaTransform {
        position: origin,
        rotation: Quat::from_mat3(&Mat3::from_cols(right, back.cross(right), back)),
        ..LuaTransform::IDENTITY
    })
}

fn install_world_value_constructors(
    lua: &Lua,
    globals: &mlua::Table,
    ctx: &Ctx,
) -> mlua::Result<()> {
    let raycast_params = lua.create_table()?;
    let params_ctx = ctx.clone();
    raycast_params.set(
        "new",
        lua.create_function(move |_, ()| {
            Ok(LuaRaycastParams {
                ctx: params_ctx.clone(),
                filter: Shared::new(WorldQueryFilter::default()),
            })
        })?,
    )?;
    globals.set("RaycastParams", raycast_params)?;

    let overlap_params = lua.create_table()?;
    let params_ctx = ctx.clone();
    overlap_params.set(
        "new",
        lua.create_function(move |_, ()| {
            Ok(LuaOverlapParams {
                ctx: params_ctx.clone(),
                filter: Shared::new(WorldQueryFilter::default()),
            })
        })?,
    )?;
    globals.set("OverlapParams", overlap_params)?;

    let physical_properties = lua.create_table()?;
    physical_properties.set(
                "new",
                lua.create_function(|_, args: Variadic<Value>| {
                    let properties = match args.len() {
                        1 => {
                            let material = material_from_value(args[0].clone())?;
                            enums::material_physical_properties(material)
                        }
                        3 | 5 => {
                            let number = |index: usize| {
                                args.get(index).and_then(value_as_f32).ok_or_else(|| {
                                    mlua::Error::runtime(format!(
                                        "PhysicalProperties.new argument {} must be a number",
                                        index + 1
                                    ))
                                })
                            };
                            PhysicalProperties::custom(
                                number(0)?,
                                number(1)?,
                                number(2)?,
                                if args.len() == 5 { number(3)? } else { 1.0 },
                                if args.len() == 5 { number(4)? } else { 1.0 },
                            )
                        }
                        count => {
                            return Err(mlua::Error::runtime(format!(
                                "Invalid number of arguments: {count}, PhysicalProperties objects expect 1, 3 or 5"
                            )));
                        }
                    };
                    Ok(LuaPhysicalProperties(properties))
                })?,
            )?;
    globals.set("PhysicalProperties", physical_properties)?;

    Ok(())
}
