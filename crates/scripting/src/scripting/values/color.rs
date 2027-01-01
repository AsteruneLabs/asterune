use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

#[derive(Clone, Copy)]
pub(crate) struct LuaColor(pub(crate) [f32; 3]);

impl mlua::FromLua for LuaColor {
    fn from_lua(value: Value, _lua: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(ud) => Ok(*ud.borrow::<LuaColor>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Color".to_owned(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaColor {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Color");
        fields.add_field_method_get("R", |_, this| Ok(this.0[0]));
        fields.add_field_method_get("G", |_, this| Ok(this.0[1]));
        fields.add_field_method_get("B", |_, this| Ok(this.0[2]));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("ToHSV", |_, this, ()| {
            let [red, green, blue] = this.0;
            let max = red.max(green).max(blue);
            let min = red.min(green).min(blue);
            let span = max - min;
            let hue = if span <= f32::EPSILON {
                0.0
            } else if max == red {
                ((green - blue) / span).rem_euclid(6.0)
            } else if max == green {
                (blue - red) / span + 2.0
            } else {
                (red - green) / span + 4.0
            } / 6.0;
            let saturation = if max <= f32::EPSILON { 0.0 } else { span / max };
            Ok((hue.rem_euclid(1.0), saturation, max))
        });
        methods.add_method("Lerp", |_, this, (other, alpha): (LuaColor, f32)| {
            Ok(LuaColor(std::array::from_fn(|i| {
                this.0[i] + (other.0[i] - this.0[i]) * alpha
            })))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{}, {}, {}", this.0[0], this.0[1], this.0[2]))
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(this.0 == other.0));
    }
}
