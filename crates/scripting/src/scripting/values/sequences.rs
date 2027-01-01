use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting::values::color::LuaColor;
use crate::scripting::values::identity::LuaEnumItem;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaNumberRange {
    pub(crate) min: f32,
    pub(crate) max: f32,
}

impl mlua::FromLua for LuaNumberRange {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaNumberRange>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "NumberRange".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaNumberRange {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "NumberRange");
        fields.add_field_method_get("Min", |_, this| Ok(this.min));
        fields.add_field_method_get("Max", |_, this| Ok(this.max));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{} {}", this.min, this.max))
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaNumberSequenceKeypoint {
    pub(crate) time: f32,
    pub(crate) value: f32,
    pub(crate) envelope: f32,
}

impl mlua::FromLua for LuaNumberSequenceKeypoint {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaNumberSequenceKeypoint>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "NumberSequenceKeypoint".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaNumberSequenceKeypoint {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "NumberSequenceKeypoint");
        fields.add_field_method_get("Time", |_, this| Ok(this.time));
        fields.add_field_method_get("Value", |_, this| Ok(this.value));
        fields.add_field_method_get("Envelope", |_, this| Ok(this.envelope));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{} {} {}", this.time, this.value, this.envelope))
        });
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct LuaNumberSequence {
    pub(crate) keypoints: Vec<LuaNumberSequenceKeypoint>,
}

impl mlua::FromLua for LuaNumberSequence {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(value.borrow::<LuaNumberSequence>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "NumberSequence".into(),
                message: None,
            }),
        }
    }
}

impl LuaNumberSequence {
    pub(crate) fn constant(value: f32) -> Self {
        Self {
            keypoints: vec![
                LuaNumberSequenceKeypoint {
                    time: 0.0,
                    value,
                    envelope: 0.0,
                },
                LuaNumberSequenceKeypoint {
                    time: 1.0,
                    value,
                    envelope: 0.0,
                },
            ],
        }
    }

    fn evaluate(&self, time: f32) -> f32 {
        let time = time.clamp(0.0, 1.0);
        let upper = self
            .keypoints
            .partition_point(|key| key.time < time)
            .clamp(1, self.keypoints.len());
        let previous = self.keypoints[upper - 1];
        if let Some(next) = self.keypoints.get(upper).copied()
            && time <= next.time
        {
            let span = (next.time - previous.time).max(f32::EPSILON);
            let alpha = ((time - previous.time) / span).clamp(0.0, 1.0);
            return previous.value + (next.value - previous.value) * alpha;
        }
        previous.value
    }
}

impl UserData for LuaNumberSequence {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "NumberSequence");
        fields.add_field_method_get("Keypoints", |lua, this| {
            let table = lua.create_table()?;
            for keypoint in &this.keypoints {
                table.push(*keypoint)?;
            }
            Ok(table)
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Evaluate", |_, this, time: f32| Ok(this.evaluate(time)));
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("NumberSequence"));
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaColorSequenceKeypoint {
    pub(crate) time: f32,
    pub(crate) value: [f32; 3],
    pub(crate) envelope: f32,
}

impl mlua::FromLua for LuaColorSequenceKeypoint {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaColorSequenceKeypoint>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "ColorSequenceKeypoint".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaColorSequenceKeypoint {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "ColorSequenceKeypoint");
        fields.add_field_method_get("Time", |_, this| Ok(this.time));
        fields.add_field_method_get("Value", |_, this| Ok(LuaColor(this.value)));
        fields.add_field_method_get("Envelope", |_, this| Ok(this.envelope));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{} Color {}", this.time, this.envelope))
        });
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct LuaColorSequence {
    pub(crate) keypoints: Vec<LuaColorSequenceKeypoint>,
}

impl mlua::FromLua for LuaColorSequence {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(value.borrow::<LuaColorSequence>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "ColorSequence".into(),
                message: None,
            }),
        }
    }
}

impl LuaColorSequence {
    pub(crate) fn constant(value: [f32; 3]) -> Self {
        Self {
            keypoints: vec![
                LuaColorSequenceKeypoint {
                    time: 0.0,
                    value,
                    envelope: 0.0,
                },
                LuaColorSequenceKeypoint {
                    time: 1.0,
                    value,
                    envelope: 0.0,
                },
            ],
        }
    }

    fn evaluate(&self, time: f32) -> [f32; 3] {
        let time = time.clamp(0.0, 1.0);
        let upper = self
            .keypoints
            .partition_point(|key| key.time < time)
            .clamp(1, self.keypoints.len());
        let previous = self.keypoints[upper - 1];
        if let Some(next) = self.keypoints.get(upper).copied()
            && time <= next.time
        {
            let span = (next.time - previous.time).max(f32::EPSILON);
            let alpha = ((time - previous.time) / span).clamp(0.0, 1.0);
            return [
                previous.value[0] + (next.value[0] - previous.value[0]) * alpha,
                previous.value[1] + (next.value[1] - previous.value[1]) * alpha,
                previous.value[2] + (next.value[2] - previous.value[2]) * alpha,
            ];
        }
        previous.value
    }
}

impl UserData for LuaColorSequence {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "ColorSequence");
        fields.add_field_method_get("Keypoints", |lua, this| {
            let table = lua.create_table()?;
            for keypoint in &this.keypoints {
                table.push(*keypoint)?;
            }
            Ok(table)
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Evaluate", |_, this, time: f32| {
            Ok(LuaColor(this.evaluate(time)))
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("ColorSequence"));
    }
}

pub(super) fn validate_number_sequence(
    mut keypoints: Vec<LuaNumberSequenceKeypoint>,
) -> mlua::Result<LuaNumberSequence> {
    validate_keypoint_times(
        keypoints.len(),
        keypoints.first().map(|key| key.time),
        keypoints.last().map(|key| key.time),
    )?;
    keypoints.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(LuaNumberSequence { keypoints })
}

pub(super) fn validate_color_sequence(
    mut keypoints: Vec<LuaColorSequenceKeypoint>,
) -> mlua::Result<LuaColorSequence> {
    validate_keypoint_times(
        keypoints.len(),
        keypoints.first().map(|key| key.time),
        keypoints.last().map(|key| key.time),
    )?;
    keypoints.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(LuaColorSequence { keypoints })
}

fn validate_keypoint_times(len: usize, first: Option<f32>, last: Option<f32>) -> mlua::Result<()> {
    if len < 2 {
        return Err(mlua::Error::runtime(
            "sequence requires at least 2 keypoints",
        ));
    }
    if first != Some(0.0) || last != Some(1.0) {
        return Err(mlua::Error::runtime(
            "sequence keypoints must start at 0 and end at 1",
        ));
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct LuaTweenInfo {
    pub(crate) time: f32,
    pub(crate) easing_style: LuaEnumItem,
    pub(crate) easing_direction: LuaEnumItem,
    pub(crate) repeat_count: i32,
    pub(crate) reverses: bool,
    pub(crate) delay_time: f32,
}

impl mlua::FromLua for LuaTweenInfo {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(value.borrow::<LuaTweenInfo>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "TweenInfo".into(),
                message: None,
            }),
        }
    }
}
