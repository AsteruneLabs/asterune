use crate::world_api::{BillboardMut, BillboardRef};
use mlua::{FromLua, IntoLua, UserDataFields, Value};

use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::access::not_a_member;
use crate::scripting::constraints::base::{
    constraint_class_matches, shared_constraint, shared_constraint_edit,
};
use crate::scripting::constraints::instances::{constraint_number, set_constraint_number};
use crate::scripting::gui_instances::gui_edit_error;
use crate::scripting::gui_instances::gui_error;
use crate::scripting::host::helpers::value_as_f32;
use crate::scripting::instances::tree::{LuaTreeInstance, property_or_child};
use crate::scripting::values::AstraValue;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2};
use crate::world::{GuiProperty, UDim2};
use crate::world_api::{GuiMut, GuiRef, ScreenGuiMut, ScreenGuiRef, WorldError};

pub(crate) fn corners_from_lua(value: &Value) -> mlua::Result<Option<[f32; 4]>> {
    let number = |value: &Value| -> Option<f32> {
        match value {
            Value::Integer(number) => Some(*number as f32),
            Value::Number(number) => Some(*number as f32),
            _ => None,
        }
    };
    if let Some(radius) = number(value) {
        return Ok(Some([radius.max(0.0); 4]));
    }
    if matches!(value, Value::Nil) {
        return Ok(None);
    }
    let Value::Table(table) = value else {
        return Err(mlua::Error::runtime(
            "Corners expects a number, a list of four, or a table of corner or side names",
        ));
    };
    if table.raw_len() == 4 {
        let mut radii = [0.0_f32; 4];
        for (index, slot) in radii.iter_mut().enumerate() {
            *slot = table.raw_get::<f32>(index + 1)?.max(0.0);
        }
        return Ok(Some(radii));
    }
    let side = |name: &str| -> mlua::Result<Option<f32>> { table.raw_get::<Option<f32>>(name) };
    let top = side("Top")?.or(side("top")?);
    let bottom = side("Bottom")?.or(side("bottom")?);
    let left = side("Left")?.or(side("left")?);
    let right = side("Right")?.or(side("right")?);
    let corner = |name: &str, first: Option<f32>, second: Option<f32>| -> mlua::Result<f32> {
        Ok(side(name)?.or(first).or(second).unwrap_or(0.0).max(0.0))
    };
    Ok(Some([
        corner("TopLeft", top, left)?,
        corner("TopRight", top, right)?,
        corner("BottomRight", bottom, right)?,
        corner("BottomLeft", bottom, left)?,
    ]))
}

fn add_gui_layer_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    crate::world_api::screen_gui_layer!(astra_screen_gui_property, fields);
    crate::scripting::instances::class_dispatch::for_class("ScreenGui", || {
        crate::world_api::screen_gui_toggle!(astra_screen_gui_property, fields);
    });
}

macro_rules! astra_billboard_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        billboard_property(
            $fields,
            $name,
            |billboard| $get(billboard),
            |billboard, value| $set(billboard, value),
        );
    };
}

fn billboard_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: AstraValue + 'static,
    G: for<'a> Fn(&BillboardRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut BillboardMut<'w>, V) -> Result<(), WorldError>
        + Send
        + Sync
        + 'static,
{
    use crate::scripting::bindings::shared::view_error;
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let billboard =
            BillboardRef::of(&world, this.id).map_err(|error| view_error(name, error))?;
        Ok(get(&billboard).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut BillboardMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|error| view_error(name, error))
    });
}

macro_rules! astra_screen_gui_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        screen_gui_property(
            $fields,
            $name,
            |layer| $get(layer),
            |layer, value| $set(layer, value),
        );
    };
}
use astra_screen_gui_property;

fn screen_gui_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: AstraValue + 'static,
    G: for<'a> Fn(&ScreenGuiRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut ScreenGuiMut<'w>, V) -> Result<(), WorldError>
        + Send
        + Sync
        + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let layer = ScreenGuiRef::of(&world, this.id).map_err(|_| gui_error(name))?;
        Ok(get(&layer).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut ScreenGuiMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|_| gui_error(name))
    });
}

pub(super) fn add_gui_fields_core<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    {
        use crate::scripting::instances::class_dispatch::for_class;
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{GuiButtonRef, GuiRef, TextBoxRef};
        crate::world_api::gui_object_input!(
            astra_view,
            fields,
            GuiRef<'_>,
            crate::world_api::GuiMut<'_>
        );
        crate::world_api::gui_object_focus_signals!(
            astra_view,
            fields,
            GuiRef<'_>,
            crate::world_api::GuiMut<'_>
        );
        for_class("GuiButton", || {
            crate::world_api::gui_button_press!(
                astra_view,
                fields,
                GuiButtonRef<'_>,
                crate::world_api::GuiMut<'_>
            );
            crate::world_api::gui_button_activation!(
                astra_view,
                fields,
                GuiButtonRef<'_>,
                crate::world_api::GuiMut<'_>
            );
        });
        for_class("TextBox", || {
            crate::world_api::text_box_press!(
                astra_view,
                fields,
                TextBoxRef<'_>,
                crate::world_api::GuiMut<'_>
            );
        });
        for class in ["TextLabel", "TextButton", "TextBox"] {
            for_class(class, || {
                crate::world_api::gui_object_links!(
                    astra_view,
                    fields,
                    GuiRef<'_>,
                    crate::world_api::GuiMut<'_>
                );
            });
        }
    }

    fields.add_field_method_get("Position", |lua, this| {
        let node = this.node()?;
        let gui = match &node.component {
            InstanceComponent::GuiObject(gui) => gui,
            _ => {
                drop(node);
                return property_or_child(lua, &this.ctx, this.id, "Position");
            }
        };
        LuaUDim2 {
            x: LuaUDim {
                scale: gui.position[0].scale,
                offset: gui.position[0].offset,
            },
            y: LuaUDim {
                scale: gui.position[1].scale,
                offset: gui.position[1].offset,
            },
        }
        .into_lua(lua)
    });
    fields.add_field_method_get("Size", |lua, this| {
        if constraint_class_matches(
            &this.ctx,
            this.id,
            &[ClassId::PrismaticConstraint, ClassId::CylindricalConstraint],
        ) {
            let component = shared_constraint(&this.ctx, this.id)
                .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
            let value = constraint_number(&component, "Size").unwrap_or_default();
            return Ok(Value::Number(f64::from(value)));
        }
        let node = this.node()?;
        if let InstanceComponent::Particle(value) = &node.component {
            return Ok(Value::Number(f64::from(value.size)));
        }
        let InstanceComponent::GuiObject(gui) = &node.component else {
            return Err(not_a_member("Size", node.class.name()));
        };
        Ok(Value::UserData(lua.create_userdata(LuaUDim2 {
            x: LuaUDim {
                scale: gui.size[0].scale,
                offset: gui.size[0].offset,
            },
            y: LuaUDim {
                scale: gui.size[1].scale,
                offset: gui.size[1].offset,
            },
        })?))
    });
    fields.add_field_method_set("Size", |lua, this, value: Value| {
        if constraint_class_matches(
            &this.ctx,
            this.id,
            &[ClassId::PrismaticConstraint, ClassId::CylindricalConstraint],
        ) {
            let scale = value_as_f32(&value).ok_or_else(|| {
                mlua::Error::runtime("Size expects a number on a sliding constraint")
            })?;
            let _ = lua;
            return shared_constraint_edit(&this.ctx, this.id, "Size", |component| {
                set_constraint_number(component, "Size", scale)
            });
        }
        let mut world = this.ctx.world.borrow_mut();
        let node = world.node_mut(this.id).ok_or_else(|| gui_error("Size"))?;
        if let InstanceComponent::Particle(effect) = &mut node.component {
            effect.set_size(f32::from_lua(value, lua)?.max(0.0));
            return Ok(());
        }
        let value = LuaUDim2::from_lua(value, lua)?;
        if !matches!(node.component, InstanceComponent::GuiObject(_)) {
            return Err(gui_error("Size"));
        }
        world
            .instances_mut()
            .edit_gui(this.id, |gui| {
                GuiProperty::Size(UDim2::new(
                    value.x.scale,
                    value.x.offset,
                    value.y.scale,
                    value.y.offset,
                ))
                .apply(gui)
            })
            .ok_or_else(|| gui_error("Size"))?
            .map_err(gui_edit_error)
    });
    crate::world_api::gui_object_style!(astra_gui_property, fields);
    crate::scripting::instances::class_dispatch::for_class("GuiObject", || {
        crate::world_api::gui_object_layout!(astra_gui_property, fields);
    });
    for class in ["TextLabel", "TextButton", "TextBox"] {
        crate::scripting::instances::class_dispatch::for_class(class, || {
            crate::world_api::gui_object_text!(astra_gui_property, fields);
        });
    }
    {
        use crate::scripting::view_members::astra_view;
        for class in ["TextLabel", "TextButton", "TextBox"] {
            crate::scripting::instances::class_dispatch::for_class(class, || {
                crate::world_api::gui_object_typography!(
                    astra_view,
                    fields,
                    GuiRef<'_>,
                    crate::world_api::GuiMut<'_>
                );
                crate::world_api::gui_object_text_layout!(
                    astra_view,
                    fields,
                    GuiRef<'_>,
                    crate::world_api::GuiMut<'_>
                );
            });
        }
        crate::scripting::instances::class_dispatch::for_class("TextBox", || {
            use crate::world_api::TextBoxRef;
            crate::world_api::text_box_editing!(
                astra_view,
                fields,
                TextBoxRef<'_>,
                crate::world_api::GuiMut<'_>
            );
            crate::world_api::text_box_selection!(
                astra_view,
                fields,
                TextBoxRef<'_>,
                crate::world_api::GuiMut<'_>
            );
        });
    }
    for class in ["ImageLabel", "ImageButton"] {
        crate::scripting::instances::class_dispatch::for_class(class, || {
            crate::world_api::gui_object_image!(astra_gui_property, fields);
        });
    }

    {
        use crate::scripting::view_members::astra_view;
        crate::scripting::instances::class_dispatch::for_class("GuiObject", || {
            crate::world_api::gui_object_frame!(
                astra_view,
                fields,
                GuiRef<'_>,
                crate::world_api::GuiMut<'_>
            );
            crate::world_api::gui_object_focus!(
                astra_view,
                fields,
                GuiRef<'_>,
                crate::world_api::GuiMut<'_>
            );
            fields.add_field_method_get("OnKey", |_, this| {
                Ok(this
                    .ctx
                    .key_callbacks
                    .borrow()
                    .get(&this.id)
                    .map(|callback| callback.function.clone()))
            });
            fields.add_field_method_set("OnKey", |lua, this, value: Value| {
                match value {
                    Value::Function(callback) => {
                        this.ctx.note_scripted(this.id);
                        this.ctx.key_callbacks.borrow_mut().insert(
                            this.id,
                            crate::scripting::signals::VmFunction::from_caller(lua, callback),
                        );
                    }
                    Value::Nil => {
                        this.ctx.key_callbacks.borrow_mut().remove(&this.id);
                    }
                    _ => return Err(mlua::Error::runtime("OnKey must be a function or nil")),
                }
                Ok(())
            });
            crate::world_api::gui_object_state!(
                astra_view,
                fields,
                GuiRef<'_>,
                crate::world_api::GuiMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("GuiBase2d", || {
            use crate::world_api::GuiBaseRef;
            crate::world_api::gui_base2d_geometry!(
                astra_view,
                fields,
                GuiBaseRef<'_>,
                crate::world_api::GuiBaseMut<'_>
            );
        });
    }

    fields.add_field_method_get("Active", |_, this| {
        let world = this.ctx.world.borrow();
        let node = world.node(this.id).ok_or_else(|| gui_error("Active"))?;
        match &node.component {
            InstanceComponent::GuiObject(gui) => Ok(gui.active),
            _ => Err(gui_error("Active")),
        }
    });
    fields.add_field_method_set("Active", |_, this, value: bool| {
        let mut world = this.ctx.world.borrow_mut();
        if world
            .instances_mut()
            .edit_gui(this.id, |gui| gui.active = value)
            .is_some()
        {
            return Ok(());
        }
        Err(gui_error("Active"))
    });
    crate::world_api::gui_object_behavior!(astra_gui_property, fields);
    for class in ["TextButton", "ImageButton"] {
        crate::scripting::instances::class_dispatch::for_class(class, || {
            crate::world_api::gui_button_behavior!(astra_gui_property, fields);
        });
    }
    add_gui_layer_fields(fields);

    crate::scripting::instances::class_dispatch::for_class("BillboardGui", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{BillboardMut, BillboardRef};
        crate::world_api::billboard_gui_placement!(astra_billboard_property, fields);
        crate::world_api::billboard_gui_layer!(
            astra_view,
            fields,
            BillboardRef<'_>,
            BillboardMut<'_>
        );
    });
    crate::scripting::instances::class_dispatch::for_class("SurfaceGui", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{SurfaceGuiMut, SurfaceGuiRef};
        crate::world_api::surface_gui_surface!(
            astra_view,
            fields,
            SurfaceGuiRef<'_>,
            SurfaceGuiMut<'_>
        );
    });
}

macro_rules! astra_gui_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        gui_style_property(
            $fields,
            $name,
            |gui| $get(gui),
            |gui, value| $set(gui, value),
        );
    };
}
use astra_gui_property;

fn gui_style_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: AstraValue + 'static,
    G: for<'a> Fn(&GuiRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut GuiMut<'w>, V) -> Result<(), WorldError> + Send + Sync + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        match GuiRef::of(&world, this.id) {
            Ok(gui) => Ok(get(&gui).to_astra()),
            Err(WorldError::WrongClass { found, .. }) => Err(not_a_member(name, found)),
            Err(_) => Err(crate::scripting::access::destroyed()),
        }
    });
    crate::scripting::instances::changed_fields::journaled_by_operation(|| {
        gui_style_setter(fields, name, set);
    });
}

fn gui_style_setter<F, V, S>(fields: &mut F, name: &'static str, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: AstraValue + 'static,
    S: for<'a, 'w> Fn(&'a mut GuiMut<'w>, V) -> Result<(), WorldError> + Send + Sync + 'static,
{
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut GuiMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|error| match error {
            WorldError::Invalid { property, reason } if reason == "must be finite" => {
                mlua::Error::runtime(format!("{property} expects a number"))
            }
            _ => gui_error(name),
        })
    });
}
