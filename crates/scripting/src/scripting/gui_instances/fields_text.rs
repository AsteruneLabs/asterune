use mlua::{UserDataFields, Value};

use crate::gui;
use crate::gui::TextProperties;
use crate::instance::{InstanceComponent, InstanceId};
use crate::scripting::gui_instances::{gui_error, gui_value_or_child};
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::values::misc::LuaFont;
use crate::world::World;

fn edit_text_properties<R>(
    world: &mut World,
    id: InstanceId,
    member: &'static str,
    edit: impl FnOnce(&mut TextProperties) -> R,
) -> mlua::Result<R> {
    world
        .instances_mut()
        .edit_gui(id, |gui| {
            gui.text
                .as_deref_mut()
                .map(edit)
                .ok_or_else(|| gui_error(member))
        })
        .ok_or_else(|| gui_error(member))?
}

pub(super) fn add_gui_fields_text<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    add_gui_fields_text_modern(fields);

    fields.add_field_method_get("Text", |lua, this| {
        let value = {
            let world = this.ctx.world.borrow();
            world.node(this.id).and_then(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => {
                    gui.text.as_ref().map(|text| text.text.clone())
                }
                _ => None,
            })
        };
        gui_value_or_child(lua, &this.ctx, this.id, "Text", value)
    });
    fields.add_field_method_set("Text", |_, this, value: String| {
        let mut world = this.ctx.world.borrow_mut();
        let value = gui::limit_text(value);
        if matches!(
            world.node(this.id).map(|node| &node.component),
            Some(InstanceComponent::GuiObject(_))
        ) {
            return world
                .instances_mut()
                .edit_gui(this.id, |gui| {
                    crate::world::GuiProperty::Text(value)
                        .apply(gui)
                        .map_err(super::gui_edit_error)
                })
                .ok_or_else(|| gui_error("Text"))?;
        }
        Err(gui_error("Text"))
    });

    crate::scripting::instances::class_dispatch::for_class("ScrollingFrame", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{ScrollingFrameMut, ScrollingFrameRef};
        crate::world_api::scrolling_frame_canvas!(
            astra_view,
            fields,
            ScrollingFrameRef<'_>,
            ScrollingFrameMut<'_>
        );
    });
}

fn add_gui_fields_text_modern<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    fields.add_field_method_set("FontFace", |_, this, value: Value| {
        let (face, weight) = match &value {
            Value::Nil => (String::new(), None),
            Value::String(text) => (text.to_str()?.to_string(), None),
            Value::UserData(data) => {
                let font = data
                    .borrow::<LuaFont>()
                    .map_err(|_| mlua::Error::runtime("FontFace takes a Font or a content id"))?;
                let family = if font.family() == "Legacy" {
                    String::new()
                } else {
                    font.family().to_owned()
                };
                (family, Some((font.weight(), font.italic())))
            }
            _ => {
                return Err(mlua::Error::runtime(
                    "FontFace takes a Font or a content id",
                ));
            }
        };
        let mut world = this.ctx.world.borrow_mut();
        edit_text_properties(&mut world, this.id, "FontFace", |text| {
            text.font_face = face;
            if let Some((weight, italic)) = weight {
                text.font_weight = weight;
                text.font_italic = italic;
            }
        })?;
        Ok(())
    });
}
