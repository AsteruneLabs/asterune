use crate::world_api::{DecalMut, DecalRef, LightMut, LightRef};
use mlua::{FromLua, UserDataFields, UserDataMethods, Value, Variadic};

use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::access::not_a_member;
use crate::scripting::constraints::base::{
    constraint_class_matches, shared_constraint, shared_constraint_edit,
};
use crate::scripting::constraints::instances::{constraint_number, set_constraint_number};
use crate::scripting::instances::tree::{LuaTreeInstance, fire_hub_in, property_or_child};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::LuaUDim2;

macro_rules! astra_decal_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        decal_property(
            $fields,
            $name,
            |decal| $get(decal),
            |decal, value| $set(decal, value),
        );
    };
}

fn decal_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: crate::scripting::values::AstraValue + 'static,
    G: for<'a> Fn(&DecalRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut DecalMut<'w>, V) -> Result<(), crate::world_api::WorldError>
        + Send
        + Sync
        + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let decal = DecalRef::of(&world, this.id).map_err(|error| view_error(name, error))?;
        Ok(get(&decal).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut DecalMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|error| view_error(name, error))
    });
}

macro_rules! astra_light_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        light_property(
            $fields,
            $name,
            |light| $get(light),
            |light, value| $set(light, value),
        );
    };
}

fn light_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: crate::scripting::values::AstraValue + 'static,
    G: for<'a> Fn(&LightRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut LightMut<'w>, V) -> Result<(), crate::world_api::WorldError>
        + Send
        + Sync
        + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let light = LightRef::of(&world, this.id).map_err(|error| view_error(name, error))?;
        Ok(get(&light).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut LightMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|error| view_error(name, error))
    });
}

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    crate::scripting::instances::class_dispatch::for_class("FaceInstance", || {
        crate::world_api::face_instance_look!(astra_decal_property, fields);
    });
    {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{DecalMut, DecalRef};
        crate::scripting::instances::class_dispatch::for_class("Decal", || {
            crate::world_api::decal_face!(astra_view, fields, DecalRef<'_>, DecalMut<'_>);
            crate::world_api::decal_tiling!(astra_view, fields, DecalRef<'_>, DecalMut<'_>);
        });
    }
    crate::scripting::instances::class_dispatch::for_class("Light", || {
        crate::world_api::light_output!(astra_light_property, fields);
    });
    {
        use crate::scripting::instances::class_dispatch::for_class;
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{LightMut, LightRef};
        for_class("Light", || {
            crate::world_api::light_emission!(astra_view, fields, LightRef<'_>, LightMut<'_>);
        });
        for class in ["SpotLight", "SurfaceLight"] {
            for_class(class, || {
                crate::world_api::spot_light_cone!(astra_view, fields, LightRef<'_>, LightMut<'_>);
            });
        }
        for_class("AreaLight", || {
            crate::world_api::area_light_shape!(astra_view, fields, LightRef<'_>, LightMut<'_>);
        });
    }
    fields.add_field_method_set("Position", |lua, this, value: Value| {
        let mut world = this.ctx.world.borrow_mut();
        if world
            .node(this.id)
            .is_some_and(|node| matches!(node.component, InstanceComponent::GuiObject(_)))
        {
            let value = LuaUDim2::from_lua(value, lua)?;
            world.instances_mut().edit_gui(this.id, |gui| {
                crate::world::GuiProperty::Position(crate::world::UDim2::new(
                    value.x.scale,
                    value.x.offset,
                    value.y.scale,
                    value.y.offset,
                ))
                .apply(gui)
            });
            return Ok(());
        }
        let _ = world
            .node(this.id)
            .ok_or_else(|| mlua::Error::runtime("destroyed"))?;
        Err(mlua::Error::runtime(
            "Position is not valid on this Instance",
        ))
    });
    fields.add_field_method_get("Enabled", |_, this| {
        let node = this.node()?;
        match &node.component {
            InstanceComponent::Particle(v) => Ok(v.enabled),
            _ => Err(not_a_member("Enabled", node.class.name())),
        }
    });
    fields.add_field_method_set("Enabled", |_, this, value: bool| {
        let node = &mut *this.node_mut()?;
        match &mut node.component {
            InstanceComponent::Particle(v) => v.enabled = value,
            _ => {
                return Err(not_a_member("Enabled", node.class.name()));
            }
        }
        Ok(())
    });
    for (name, secondary) in [
        ("Color", false),
        ("SecondaryColor", true),
        ("TintColor", false),
    ] {
        fields.add_field_method_get(name, move |lua, this| {
            let world = this.ctx.world.borrow();
            let node = world
                .node(this.id)
                .ok_or_else(|| mlua::Error::runtime("destroyed"))?;
            match &node.component {
                InstanceComponent::Particle(v) if name == "Color" => Ok(LuaColor(v.color)),
                InstanceComponent::Particle(v) if secondary => Ok(LuaColor(v.secondary_color)),
                _ => Err(mlua::Error::runtime(format!(
                    "{name} is not valid on this Instance"
                ))),
            }
            .and_then(|color| Ok(Value::UserData(lua.create_userdata(color)?)))
        });
        fields.add_field_method_set(name, move |_, this, raw: Value| {
            let value = match &raw {
                Value::UserData(data) => *data.borrow::<LuaColor>()?,
                other => {
                    return Err(mlua::Error::FromLuaConversionError {
                        from: other.type_name(),
                        to: "Color".to_owned(),
                        message: None,
                    });
                }
            };
            let mut world = this.ctx.world.borrow_mut();
            let node = world
                .node_mut(this.id)
                .ok_or_else(|| mlua::Error::runtime("destroyed"))?;
            match &mut node.component {
                InstanceComponent::Particle(v) if name == "Color" => v.set_color(value.0),
                InstanceComponent::Particle(v) if secondary => v.secondary_color = value.0,
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "{name} is not valid on this Instance"
                    )));
                }
            }
            Ok(())
        });
    }
    for name in [
        "Rate",
        "Lifetime",
        "Speed",
        "Heat",
        "Opacity",
        "RiseVelocity",
    ] {
        fields.add_field_method_get(name, move |lua, this| {
            if name == "Speed"
                && constraint_class_matches(
                    &this.ctx,
                    this.id,
                    &[ClassId::PrismaticConstraint, ClassId::CylindricalConstraint],
                )
            {
                let component = shared_constraint(&this.ctx, this.id)
                    .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
                return Ok(Value::Number(f64::from(
                    constraint_number(&component, "Speed").unwrap_or_default(),
                )));
            }
            let world = this.ctx.world.borrow();
            let node = world
                .node(this.id)
                .ok_or_else(|| mlua::Error::runtime("destroyed"))?;
            let value = match &node.component {
                InstanceComponent::Particle(v) => match name {
                    "Rate" => v.rate,
                    "Lifetime" => v.lifetime,
                    "Speed" => v.speed,
                    "Heat" => v.heat,
                    "Opacity" => v.opacity,
                    "RiseVelocity" => v.rise_velocity,
                    _ => {
                        return Err(not_a_member(name, node.class.name()));
                    }
                },
                _ => {
                    drop(world);
                    return property_or_child(lua, &this.ctx, this.id, name);
                }
            };
            Ok(Value::Number(f64::from(value)))
        });
        fields.add_field_method_set(name, move |_, this, value: f32| {
            if name == "Speed"
                && constraint_class_matches(
                    &this.ctx,
                    this.id,
                    &[ClassId::PrismaticConstraint, ClassId::CylindricalConstraint],
                )
            {
                return shared_constraint_edit(&this.ctx, this.id, "Speed", |component| {
                    set_constraint_number(component, "Speed", value)
                });
            }
            let mut world = this.ctx.world.borrow_mut();
            let node = world
                .node_mut(this.id)
                .ok_or_else(|| mlua::Error::runtime("destroyed"))?;
            let class = node.class;
            match &mut node.component {
                InstanceComponent::Particle(v) => match name {
                    "Rate" => v.rate = value.max(0.0),
                    "Lifetime" => v.set_lifetime(value.max(0.0)),
                    "Speed" => v.set_speed(value.max(0.0)),
                    "Heat" => v.heat = value.max(0.0),
                    "Opacity" => v.opacity = value.max(0.0),
                    "RiseVelocity" => v.rise_velocity = value.max(0.0),
                    _ => {
                        return Err(not_a_member(name, class.name()));
                    }
                },
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "{name} is not valid on this Instance"
                    )));
                }
            }
            Ok(())
        });
    }
    fields.add_field_method_get("Visible", |_, this| {
        let world = this.ctx.world.borrow();
        let node = world
            .node(this.id)
            .ok_or_else(|| mlua::Error::runtime("destroyed"))?;
        match &node.component {
            InstanceComponent::GuiObject(v) => Ok(v.visible),
            _ => Err(not_a_member("Visible", node.class.name())),
        }
    });
    fields.add_field_method_set("Visible", |_, this, value: bool| {
        let mut world = this.ctx.world.borrow_mut();
        let changed = if let Some(was_changed) = world.instances_mut().edit_gui(this.id, |gui| {
            let changed = gui.visible != value;
            let _ = crate::world::GuiProperty::Visible(value).apply(gui);
            changed
        }) {
            was_changed
        } else {
            let node = world
                .node(this.id)
                .ok_or_else(|| mlua::Error::runtime("destroyed"))?;
            return Err(not_a_member("Visible", node.class.name()));
        };
        if changed {
            world.instances_mut().notify_changed(this.id, "Visible");
        }
        Ok(())
    });
    fields.add_field_method_get("MinLength", |_, this| {
        if !constraint_class_matches(&this.ctx, this.id, &[ClassId::SpringConstraint]) {
            return Err(not_a_member("MinLength", this.node()?.class.name()));
        }
        let component = shared_constraint(&this.ctx, this.id)
            .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
        Ok(constraint_number(&component, "MinLength").unwrap_or_default())
    });
    fields.add_field_method_set("MinLength", |_, this, value: f32| {
        if !constraint_class_matches(&this.ctx, this.id, &[ClassId::SpringConstraint]) {
            return Err(not_a_member("MinLength", this.node()?.class.name()));
        }
        shared_constraint_edit(&this.ctx, this.id, "MinLength", |component| {
            set_constraint_number(component, "MinLength", value)
        })
    });
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    methods.add_method("Fire", |_, this, args: Variadic<Value>| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class == Some(ClassId::BindableEvent) {
            let values = args.into_iter().collect::<Vec<_>>();
            if let Ok(arguments) =
                crate::scripting::instances::tree::remote_arguments(Variadic::from(values.clone()))
            {
                this.ctx.world.borrow_mut().fire_bindable(
                    this.id,
                    arguments,
                    this.ctx.bindable_origin,
                );
            }
            let hub = this
                .ctx
                .instance_events
                .borrow()
                .get(&(this.id, "Event"))
                .cloned();
            if let Some(hub) = hub {
                fire_hub_in(&this.ctx, &hub, &values);
            }
            return Ok(());
        }
        Err(mlua::Error::runtime(
            "Fire is only valid on a BindableEvent",
        ))
    });
}

pub(crate) fn view_error(name: &str, error: crate::world_api::WorldError) -> mlua::Error {
    use crate::world_api::WorldError;
    match error {
        WorldError::Invalid { property, reason } => {
            mlua::Error::runtime(format!("{property} {reason}"))
        }
        WorldError::WrongClass { found, .. } => crate::scripting::access::not_a_member(name, found),
        _ => crate::scripting::access::destroyed(),
    }
}
