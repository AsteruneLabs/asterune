use std::sync::Arc;

use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::images;
use crate::images::{EditableImage, MAX_EDITABLE_SIDE};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::LuaVec2;

pub(crate) struct LuaEditableImage {
    pub(crate) image: Arc<EditableImage>,
}

impl Drop for LuaEditableImage {
    fn drop(&mut self) {
        images::release(self.image.id);
    }
}

fn rgba(color: &LuaColor, transparency: Option<f32>) -> [u8; 4] {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        channel(color.0[0]),
        channel(color.0[1]),
        channel(color.0[2]),
        channel(1.0 - transparency.unwrap_or(0.0)),
    ]
}

fn whole(vector: &LuaVec2, member: &str) -> mlua::Result<(i64, i64)> {
    let (x, y) = (vector.0.x, vector.0.y);
    if !x.is_finite() || !y.is_finite() {
        return Err(mlua::Error::runtime(format!(
            "{member} takes finite positions"
        )));
    }
    Ok((x.round() as i64, y.round() as i64))
}

fn extent(vector: &LuaVec2, member: &str) -> mlua::Result<(u32, u32)> {
    let (w, h) = whole(vector, member)?;
    let side = i64::from(MAX_EDITABLE_SIDE);
    if !(0..=side).contains(&w) || !(0..=side).contains(&h) {
        return Err(mlua::Error::runtime(format!(
            "{member}'s size is 0 to {side} a side"
        )));
    }
    Ok((w as u32, h as u32))
}

impl UserData for LuaEditableImage {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "EditableImage");
        fields.add_field_method_get("Size", |_, this| {
            Ok(LuaVec2(glam::Vec2::new(
                this.image.width as f32,
                this.image.height as f32,
            )))
        });
        fields.add_field_method_get("ContentId", |_, this| Ok(this.image.content_id()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("WritePixels", |_, this, (position, size, pixels): (LuaVec2, LuaVec2, Value)| {
            let (x, y) = whole(&position, "WritePixels")?;
            let (w, h) = extent(&size, "WritePixels")?;
            let bytes = match pixels {
                Value::Buffer(buffer) => buffer.to_vec(),
                Value::Table(table) => table
                    .sequence_values::<f64>()
                    .map(|value| value.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8))
                    .collect::<mlua::Result<Vec<u8>>>()?,
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "WritePixels takes a buffer of RGBA bytes or a table of 0..1 numbers, not a {}",
                        other.type_name()
                    )));
                }
            };
            this.image
                .write_pixels(x, y, w, h, &bytes)
                .map_err(|error| mlua::Error::runtime(format!("WritePixels: {error}")))
        });
        methods.add_method(
            "ReadPixels",
            |lua, this, (position, size): (LuaVec2, LuaVec2)| {
                let (x, y) = whole(&position, "ReadPixels")?;
                let (w, h) = extent(&size, "ReadPixels")?;
                lua.create_buffer(this.image.read_pixels(x, y, w, h))
            },
        );
        methods.add_method(
            "DrawRectangle",
            |_, this, (position, size, color, transparency): (LuaVec2, LuaVec2, LuaColor, Option<f32>)| {
                this.image
                    .draw_rectangle(position.0.x, position.0.y, size.0.x, size.0.y, rgba(&color, transparency));
                Ok(())
            },
        );
        methods.add_method(
            "DrawCircle",
            |_, this, (center, radius, color, transparency): (LuaVec2, f32, LuaColor, Option<f32>)| {
                if !radius.is_finite() || radius < 0.0 {
                    return Err(mlua::Error::runtime("DrawCircle's radius is finite and at least 0"));
                }
                this.image
                    .draw_circle(center.0.x, center.0.y, radius.min(4096.0), rgba(&color, transparency));
                Ok(())
            },
        );
        methods.add_method(
            "DrawLine",
            |_,
             this,
             (from, to, color, transparency, thickness): (
                LuaVec2,
                LuaVec2,
                LuaColor,
                Option<f32>,
                Option<f32>,
            )| {
                this.image.draw_line(
                    (from.0.x, from.0.y),
                    (to.0.x, to.0.y),
                    thickness.unwrap_or(1.0).clamp(0.5, 256.0),
                    rgba(&color, transparency),
                );
                Ok(())
            },
        );
        methods.add_method(
            "Clear",
            |_, this, (color, transparency): (Option<LuaColor>, Option<f32>)| {
                let color = match color {
                    Some(color) => rgba(&color, transparency),
                    None => [0, 0, 0, 0],
                };
                this.image.fill(color);
                Ok(())
            },
        );
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "EditableImage ({}×{})",
                this.image.width, this.image.height
            ))
        });
    }
}

impl crate::scripting::values::AstraIn for Option<crate::world_api::EditableImageOptions> {
    type AstraIn = Option<mlua::Table>;

    fn from_astra_in(
        options: Option<mlua::Table>,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        let Some(options) = options else {
            return Ok(None);
        };
        let size = options.get::<Option<LuaVec2>>("Size")?.map(|size| size.0);
        Ok(Some(crate::world_api::EditableImageOptions { size }))
    }
}

impl crate::scripting::values::AstraOut for crate::world_api::EditableImageHandle {
    type Out = LuaEditableImage;

    fn to_astra_out(
        self,
        _: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<LuaEditableImage> {
        Ok(LuaEditableImage {
            image: self.into_inner(),
        })
    }
}
