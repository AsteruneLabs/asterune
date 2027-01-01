use glam::{Vec2, Vec3};
use mlua::{FromLua, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value, Variadic};

use crate::scripting::input;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::geometry::{
    LuaAxes, LuaFaces, LuaRegion2, LuaRegion3int16, LuaVec3int16, enum_arg, normal_id_axis_mask,
    normal_id_mask,
};
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::sequences::{
    LuaColorSequence, LuaColorSequenceKeypoint, LuaNumberRange, LuaNumberSequence,
    LuaNumberSequenceKeypoint, LuaTweenInfo, validate_color_sequence, validate_number_sequence,
};
use crate::scripting::values::spatial::LuaVec3;

impl UserData for LuaTweenInfo {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "TweenInfo");
        fields.add_field_method_get("Time", |_, this| Ok(this.time));
        fields.add_field_method_get("EasingStyle", |_, this| Ok(this.easing_style.clone()));
        fields.add_field_method_get("EasingDirection", |_, this| {
            Ok(this.easing_direction.clone())
        });
        fields.add_field_method_get("RepeatCount", |_, this| Ok(this.repeat_count));
        fields.add_field_method_get("Reverses", |_, this| Ok(this.reverses));
        fields.add_field_method_get("DelayTime", |_, this| Ok(this.delay_time));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("TweenInfo"));
    }
}

#[derive(Clone)]
pub(crate) struct LuaPathWaypoint {
    pub(crate) position: Vec3,
    pub(crate) action: LuaEnumItem,
    pub(crate) label: String,
}

impl UserData for LuaPathWaypoint {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "PathWaypoint");
        fields.add_field_method_get("Position", |_, this| Ok(LuaVec3(this.position)));
        fields.add_field_method_get("Action", |_, this| Ok(this.action.clone()));
        fields.add_field_method_get("Label", |_, this| Ok(this.label.clone()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("PathWaypoint"));
    }
}

#[derive(Clone)]
pub(crate) struct LuaFont {
    family: String,
    weight: LuaEnumItem,
    style: LuaEnumItem,
}

impl LuaFont {
    pub(crate) fn family(&self) -> &str {
        &self.family
    }

    pub(crate) fn weight(&self) -> u32 {
        self.weight.value
    }

    pub(crate) fn italic(&self) -> bool {
        self.style.name == "Italic"
    }

    pub(crate) fn from_parts(family: String, weight: u32, italic: bool) -> Self {
        const WEIGHTS: &[(&str, u32)] = &[
            ("Thin", 100),
            ("ExtraLight", 200),
            ("Light", 300),
            ("Regular", 400),
            ("Medium", 500),
            ("SemiBold", 600),
            ("Bold", 700),
            ("ExtraBold", 800),
            ("Heavy", 900),
        ];
        const STYLES: &[(&str, u32)] = &[("Normal", 0), ("Italic", 1)];
        let nearest = WEIGHTS
            .iter()
            .min_by_key(|(_, value)| value.abs_diff(weight))
            .map_or(400, |(_, value)| *value);
        Self {
            family,
            weight: input::enum_item_by_value("FontWeight", WEIGHTS, nearest, "Regular"),
            style: input::enum_item_by_value("FontStyle", STYLES, u32::from(italic), "Normal"),
        }
    }
}

impl mlua::FromLua for LuaFont {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(value.borrow::<LuaFont>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Font".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaFont {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Font");
        fields.add_field_method_get("Family", |_, this| Ok(this.family.clone()));
        fields.add_field_method_get("Weight", |_, this| Ok(this.weight.clone()));
        fields.add_field_method_get("Style", |_, this| Ok(this.style.clone()));
        fields.add_field_method_get("Bold", |_, this| Ok(this.weight.value >= 700));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| {
            Ok(this.family == other.family
                && this.weight.value == other.weight.value
                && this.style.value == other.style.value)
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.family.clone()));
    }
}

fn enum_item_from_table(
    lua: &Lua,
    enum_name: &'static str,
    item_name: &'static str,
) -> mlua::Result<LuaEnumItem> {
    lua.globals()
        .get::<mlua::Table>("Enum")?
        .get::<mlua::Table>(enum_name)?
        .get::<LuaEnumItem>(item_name)
}

fn enum_value_or_default(
    lua: &Lua,
    value: Option<Value>,
    enum_name: &'static str,
    item_name: &'static str,
) -> mlua::Result<LuaEnumItem> {
    match value {
        Some(Value::UserData(value)) => {
            let item = value.borrow::<LuaEnumItem>()?.clone();
            if item.enum_type == enum_name {
                Ok(item)
            } else {
                Err(mlua::Error::runtime(format!(
                    "Expected Enum.{enum_name}, got Enum.{}",
                    item.enum_type
                )))
            }
        }
        Some(Value::String(value)) => {
            let name = value.to_str()?.to_owned();
            lua.globals()
                .get::<mlua::Table>("Enum")?
                .get::<mlua::Table>(enum_name)?
                .get::<LuaEnumItem>(name.as_str())
        }
        Some(Value::Nil) | None => enum_item_from_table(lua, enum_name, item_name),
        Some(other) => Err(mlua::Error::FromLuaConversionError {
            from: other.type_name(),
            to: format!("Enum.{enum_name}"),
            message: None,
        }),
    }
}

pub(crate) fn register_misc_value_types(lua: &Lua, globals: &mlua::Table) -> mlua::Result<()> {
    let number_range = lua.create_table()?;
    number_range.set(
        "new",
        lua.create_function(|_, (min, max): (f32, Option<f32>)| {
            let max = max.unwrap_or(min);
            if min > max {
                return Err(mlua::Error::runtime("NumberRange: invalid range"));
            }
            Ok(LuaNumberRange { min, max })
        })?,
    )?;
    globals.set("NumberRange", number_range)?;

    let number_sequence_keypoint = lua.create_table()?;
    number_sequence_keypoint.set(
        "new",
        lua.create_function(|_, (time, value, envelope): (f32, f32, Option<f32>)| {
            Ok(LuaNumberSequenceKeypoint {
                time: time.clamp(0.0, 1.0),
                value,
                envelope: envelope.unwrap_or(0.0),
            })
        })?,
    )?;
    globals.set("NumberSequenceKeypoint", number_sequence_keypoint)?;

    let number_sequence = lua.create_table()?;
    number_sequence.set(
        "new",
        lua.create_function(|_, args: Variadic<Value>| {
            if args.len() == 1 {
                match &args[0] {
                    Value::Number(value) => Ok(LuaNumberSequence::constant(*value as f32)),
                    Value::Integer(value) => Ok(LuaNumberSequence::constant(*value as f32)),
                    Value::Table(table) => {
                        let mut keypoints = Vec::new();
                        for value in table.sequence_values::<LuaNumberSequenceKeypoint>() {
                            keypoints.push(value?);
                        }
                        validate_number_sequence(keypoints)
                    }
                    other => Err(mlua::Error::FromLuaConversionError {
                        from: other.type_name(),
                        to: "number or {NumberSequenceKeypoint}".into(),
                        message: None,
                    }),
                }
            } else if args.is_empty() {
                Ok(LuaNumberSequence::constant(0.0))
            } else if args.len() == 2 {
                let number = |value: &Value| match value {
                    Value::Number(value) => Ok(*value as f32),
                    Value::Integer(value) => Ok(*value as f32),
                    other => Err(mlua::Error::FromLuaConversionError {
                        from: other.type_name(),
                        to: "number".into(),
                        message: None,
                    }),
                };
                let (start, end) = (number(&args[0])?, number(&args[1])?);
                validate_number_sequence(vec![
                    LuaNumberSequenceKeypoint {
                        time: 0.0,
                        value: start,
                        envelope: 0.0,
                    },
                    LuaNumberSequenceKeypoint {
                        time: 1.0,
                        value: end,
                        envelope: 0.0,
                    },
                ])
            } else {
                Err(mlua::Error::runtime(
                    "NumberSequence.new expects a number, two numbers or a keypoint table",
                ))
            }
        })?,
    )?;
    globals.set("NumberSequence", number_sequence)?;

    let color_sequence_keypoint = lua.create_table()?;
    color_sequence_keypoint.set(
        "new",
        lua.create_function(|_, (time, value, envelope): (f32, LuaColor, Option<f32>)| {
            Ok(LuaColorSequenceKeypoint {
                time: time.clamp(0.0, 1.0),
                value: value.0,
                envelope: envelope.unwrap_or(0.0),
            })
        })?,
    )?;
    globals.set("ColorSequenceKeypoint", color_sequence_keypoint)?;

    let color_sequence = lua.create_table()?;
    color_sequence.set(
        "new",
        lua.create_function(|lua, args: Variadic<Value>| match args.len() {
            0 => Ok(LuaColorSequence::constant([1.0; 3])),
            1 => match &args[0] {
                Value::UserData(value) if value.is::<LuaColor>() => {
                    Ok(LuaColorSequence::constant(value.borrow::<LuaColor>()?.0))
                }
                Value::Table(table) => {
                    let mut keypoints = Vec::new();
                    for value in table.sequence_values::<LuaColorSequenceKeypoint>() {
                        keypoints.push(value?);
                    }
                    validate_color_sequence(keypoints)
                }
                other => Err(mlua::Error::FromLuaConversionError {
                    from: other.type_name(),
                    to: "Color or {ColorSequenceKeypoint}".into(),
                    message: None,
                }),
            },
            2 => {
                let a = LuaColor::from_lua(args[0].clone(), lua)?.0;
                let b = LuaColor::from_lua(args[1].clone(), lua)?.0;
                Ok(LuaColorSequence {
                    keypoints: vec![
                        LuaColorSequenceKeypoint {
                            time: 0.0,
                            value: a,
                            envelope: 0.0,
                        },
                        LuaColorSequenceKeypoint {
                            time: 1.0,
                            value: b,
                            envelope: 0.0,
                        },
                    ],
                })
            }
            _ => Err(mlua::Error::runtime(
                "ColorSequence.new expects Color, two Color values, or a keypoint table",
            )),
        })?,
    )?;
    globals.set("ColorSequence", color_sequence)?;

    let vector3int16 = lua.create_table()?;
    vector3int16.set(
        "new",
        lua.create_function(|_, (x, y, z): (Option<i16>, Option<i16>, Option<i16>)| {
            Ok(LuaVec3int16 {
                x: x.unwrap_or(0),
                y: y.unwrap_or(0),
                z: z.unwrap_or(0),
            })
        })?,
    )?;
    globals.set("Vector3int16", vector3int16)?;

    let region3int16 = lua.create_table()?;
    region3int16.set(
        "new",
        lua.create_function(
            |_, (min, max): (Option<LuaVec3int16>, Option<LuaVec3int16>)| {
                let zero = LuaVec3int16 { x: 0, y: 0, z: 0 };
                Ok(LuaRegion3int16 {
                    min: min.unwrap_or(zero),
                    max: max.unwrap_or(zero),
                })
            },
        )?,
    )?;
    globals.set("Region3int16", region3int16)?;

    let region2 = lua.create_table()?;
    region2.set(
        "new",
        lua.create_function(|_, (min, max): (Option<LuaVec2>, Option<LuaVec2>)| {
            Ok(LuaRegion2 {
                min: min.unwrap_or(LuaVec2(Vec2::ZERO)).0,
                max: max.unwrap_or(LuaVec2(Vec2::ZERO)).0,
            })
        })?,
    )?;
    globals.set("Region2", region2)?;

    let faces = lua.create_table()?;
    faces.set(
        "new",
        lua.create_function(|_, args: Variadic<Value>| {
            let mut mask = 0;
            for value in args.into_iter().take(6) {
                let item = enum_arg(value)?;
                if item.enum_type != "NormalId" {
                    return Err(mlua::Error::runtime(
                        "Faces.new expects Enum.NormalId inputs",
                    ));
                }
                mask |= normal_id_mask(item.value)
                    .ok_or_else(|| mlua::Error::runtime("Invalid NormalId"))?;
            }
            Ok(LuaFaces(mask))
        })?,
    )?;
    globals.set("Faces", faces)?;

    let axes = lua.create_table()?;
    axes.set(
        "new",
        lua.create_function(|_, args: Variadic<Value>| {
            let mut mask = 0;
            for value in args.into_iter().take(6) {
                let item = enum_arg(value)?;
                mask |= match item.enum_type {
                    "Axis" => match item.value {
                        0 => 0x01,
                        1 => 0x02,
                        2 => 0x04,
                        _ => return Err(mlua::Error::runtime("Invalid Axis")),
                    },
                    "NormalId" => normal_id_axis_mask(item.value)
                        .ok_or_else(|| mlua::Error::runtime("Invalid NormalId"))?,
                    _ => {
                        return Err(mlua::Error::runtime(
                            "Axes.new expects Enum.Axis or Enum.NormalId inputs",
                        ));
                    }
                };
            }
            Ok(LuaAxes(mask))
        })?,
    )?;
    globals.set("Axes", axes)?;

    let tween_info = lua.create_table()?;
    tween_info.set(
        "new",
        lua.create_function(
            |lua,
             (time, easing_style, easing_direction, repeat_count, reverses, delay_time): (
                Option<f32>,
                Option<Value>,
                Option<Value>,
                Option<i32>,
                Option<bool>,
                Option<f32>,
            )| {
                Ok(LuaTweenInfo {
                    time: time.unwrap_or(1.0).max(0.0),
                    easing_style: enum_value_or_default(lua, easing_style, "EasingStyle", "Quad")?,
                    easing_direction: enum_value_or_default(
                        lua,
                        easing_direction,
                        "EasingDirection",
                        "Out",
                    )?,
                    repeat_count: repeat_count.unwrap_or(0),
                    reverses: reverses.unwrap_or(false),
                    delay_time: delay_time.unwrap_or(0.0).max(0.0),
                })
            },
        )?,
    )?;
    globals.set("TweenInfo", tween_info)?;

    let path_waypoint = lua.create_table()?;
    path_waypoint.set(
        "new",
        lua.create_function(
            |lua, (position, action, label): (Option<LuaVec3>, Option<Value>, Option<String>)| {
                Ok(LuaPathWaypoint {
                    position: position.unwrap_or(LuaVec3(Vec3::ZERO)).0,
                    action: enum_value_or_default(lua, action, "PathWaypointAction", "Walk")?,
                    label: label.unwrap_or_default(),
                })
            },
        )?,
    )?;
    globals.set("PathWaypoint", path_waypoint)?;

    let font = lua.create_table()?;
    font.set(
        "new",
        lua.create_function(
            |lua, (family, weight, style): (Option<String>, Option<Value>, Option<Value>)| {
                Ok(LuaFont {
                    family: family.unwrap_or_else(|| "Legacy".to_owned()),
                    weight: enum_value_or_default(lua, weight, "FontWeight", "Regular")?,
                    style: enum_value_or_default(lua, style, "FontStyle", "Normal")?,
                })
            },
        )?,
    )?;
    font.set(
        "fromName",
        lua.create_function(
            |lua, (family, weight, style): (String, Option<Value>, Option<Value>)| {
                Ok(LuaFont {
                    family,
                    weight: enum_value_or_default(lua, weight, "FontWeight", "Regular")?,
                    style: enum_value_or_default(lua, style, "FontStyle", "Normal")?,
                })
            },
        )?,
    )?;
    globals.set("Font", font)?;

    Ok(())
}
