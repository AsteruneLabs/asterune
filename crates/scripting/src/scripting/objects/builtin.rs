use glam::Vec3;
use mlua::{IntoLua, Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::instance::object::{BuiltinComponent, ColliderSource, ComponentKind, Fidelity};
use crate::reflection::{EnumValue, Variant};
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::ScriptLogLevel;
use crate::scripting::instances::tree::{instance_value, tree_instance_reference};
use crate::scripting::instances::universal::{attribute_value, variant_from_lua};
use crate::scripting::signals::LuaSignal;
use crate::scripting::values::identity::LuaEnumItem;
use crate::world::World;
use crate::world_api::{
    ComponentMut, ComponentRef, EngineEnum, Geometry, LightProbeVolume, ReflectionProbe, RigidBody,
    WorldError,
};

pub(crate) const DERIVED_MEMBERS: &[(Option<ComponentKind>, &str, &str, bool)] = &[
    (None, "Kind", "string", true),
    (None, "Object", "Object", true),
    (Some(ComponentKind::Collider), "Source", "string", false),
    (Some(ComponentKind::Collider), "Body", "Object?", true),
    (Some(ComponentKind::Collider), "Friction", "number", false),
    (Some(ComponentKind::Collider), "Elasticity", "number", false),
    (Some(ComponentKind::RigidBody), "Mass", "number", false),
    (
        Some(ComponentKind::RigidBody),
        "CenterOfMass",
        "Vector3",
        true,
    ),
    (
        Some(ComponentKind::EntitySpawner),
        "EntityCount",
        "number",
        true,
    ),
    (
        Some(ComponentKind::ReflectionProbe),
        "BakeState",
        "Enum.BakeState",
        true,
    ),
    (
        Some(ComponentKind::LightProbeVolume),
        "BakeState",
        "Enum.BakeState",
        true,
    ),
    (Some(ComponentKind::Geometry), "VertexCount", "number", true),
    (Some(ComponentKind::Geometry), "FaceCount", "number", true),
    (
        Some(ComponentKind::Geometry),
        "TriangleCount",
        "number",
        true,
    ),
    (
        Some(ComponentKind::Geometry),
        "CanSeparate",
        "boolean",
        true,
    ),
    (
        Some(ComponentKind::Renderable),
        "Surface",
        "{ [string]: any }?",
        false,
    ),
    (
        Some(ComponentKind::Layout),
        "AbsoluteContentSize",
        "Vector2",
        true,
    ),
    (Some(ComponentKind::WalkMode), "Grounded", "boolean", true),
    (Some(ComponentKind::FallMode), "Airtime", "number", true),
    (Some(ComponentKind::SwimMode), "Swimming", "boolean", true),
    (Some(ComponentKind::ClimbMode), "Climbing", "boolean", true),
    (Some(ComponentKind::FlyMode), "Flying", "boolean", true),
];

pub(crate) const METHODS: &[(Option<ComponentKind>, &str, &[(&str, &str)], Option<&str>)] = &[
    (
        None,
        "GetPropertyChangedSignal",
        &[("field", "string")],
        Some("AstScriptSignal"),
    ),
    (
        Some(ComponentKind::RigidBody),
        "ApplyImpulse",
        &[("impulse", "Vector3")],
        None,
    ),
    (
        Some(ComponentKind::RigidBody),
        "ApplyImpulseAtPosition",
        &[("impulse", "Vector3"), ("position", "Vector3")],
        None,
    ),
    (
        Some(ComponentKind::RigidBody),
        "ApplyAngularImpulse",
        &[("impulse", "Vector3")],
        None,
    ),
    (
        Some(ComponentKind::RigidBody),
        "GetVelocityAtPosition",
        &[("position", "Vector3")],
        Some("Vector3"),
    ),
    (
        Some(ComponentKind::RigidBody),
        "GetNetworkOwner",
        &[],
        Some("Player?"),
    ),
    (
        Some(ComponentKind::RigidBody),
        "GetNetworkOwnershipAuto",
        &[],
        Some("boolean"),
    ),
    (
        Some(ComponentKind::RigidBody),
        "SetNetworkOwner",
        &[("player", "Player?")],
        None,
    ),
    (
        Some(ComponentKind::RigidBody),
        "SetNetworkOwnershipAuto",
        &[],
        None,
    ),
    (Some(ComponentKind::Geometry), "MakeEditable", &[], None),
    (Some(ComponentKind::Geometry), "GetMesh", &[], Some("Mesh")),
    (
        Some(ComponentKind::Geometry),
        "SetMesh",
        &[("mesh", "Mesh")],
        None,
    ),
    (
        Some(ComponentKind::GravityField),
        "GetPullAt",
        &[("position", "Vector3")],
        Some("Vector3"),
    ),
    (Some(ComponentKind::ReflectionProbe), "Bake", &[], None),
    (Some(ComponentKind::LightProbeVolume), "Bake", &[], None),
    (
        Some(ComponentKind::Trigger),
        "GetInside",
        &[],
        Some("{ Object }"),
    ),
    (
        Some(ComponentKind::ProximityPrompt),
        "InputHoldBegin",
        &[],
        Some("boolean"),
    ),
    (
        Some(ComponentKind::ProximityPrompt),
        "InputHoldEnd",
        &[],
        Some("boolean"),
    ),
    (
        Some(ComponentKind::Trigger),
        "IsInside",
        &[("object", "Object")],
        Some("boolean"),
    ),
    (
        Some(ComponentKind::Animator),
        "LoadAnimation",
        &[("animation", "Animation")],
        Some("AnimationTrack"),
    ),
    (
        Some(ComponentKind::Animator),
        "LoadGraph",
        &[("graph", "AnimationGraph")],
        Some("AnimationGraphPlayer"),
    ),
    (
        Some(ComponentKind::Animator),
        "GetPlayingAnimationTracks",
        &[],
        Some("{ AnimationTrack }"),
    ),
    (
        Some(ComponentKind::Animator),
        "GetPlayingGraphs",
        &[],
        Some("{ AnimationGraphPlayer }"),
    ),
    (
        Some(ComponentKind::Animator),
        "IsAnimatedElsewhere",
        &[],
        Some("boolean"),
    ),
];

struct BuiltinCtx(Ctx);

fn lifecycle_hub(
    lua: &Lua,
    kind: ComponentKind,
    added: bool,
) -> mlua::Result<crate::scripting::signals::Hub> {
    let ctx = lua
        .app_data_ref::<BuiltinCtx>()
        .map(|found| found.0.clone())
        .ok_or_else(|| runtime("the components are not installed"))?;
    let known = || holders(ctx.world.borrow().instances(), kind);
    let mut lifecycles = ctx.builtin_lifecycle.borrow_mut();
    let entry =
        lifecycles
            .entry(kind)
            .or_insert_with(|| crate::scripting::context::BuiltinLifecycle {
                added: crate::scripting::signals::new_hub(),
                removed: crate::scripting::signals::new_hub(),
                known: known(),
            });
    Ok(if added {
        entry.added.clone()
    } else {
        entry.removed.clone()
    })
}

fn holders(
    instances: &crate::instance::InstanceArena,
    kind: ComponentKind,
) -> std::collections::HashSet<(InstanceId, u64)> {
    let ids: Vec<InstanceId> = if kind.gui().is_some() {
        let ids = instances.component_ids(crate::instance::ComponentClass::Gui);
        (0..ids.len()).map(|index| ids[index]).collect()
    } else {
        instances.builtin_ids(kind).iter().copied().collect()
    };
    ids.into_iter()
        .filter_map(|id| Some((id, instances.builtin_stamp(id, kind)?)))
        .collect()
}

pub(crate) fn dispatch_builtin_lifecycle(
    lua: &Lua,
    ctx: &crate::scripting::context::Ctx,
) -> mlua::Result<()> {
    if ctx.builtin_lifecycle.borrow().is_empty() {
        return Ok(());
    }
    let mut fires = Vec::new();
    {
        let world = ctx.world.borrow();
        let mut lifecycles = ctx.builtin_lifecycle.borrow_mut();
        for (kind, lifecycle) in lifecycles.iter_mut() {
            let now = holders(world.instances(), *kind);
            for (id, _) in lifecycle.known.difference(&now) {
                fires.push((lifecycle.removed.clone(), *id, None));
            }
            for (id, _) in now.difference(&lifecycle.known) {
                fires.push((lifecycle.added.clone(), *id, Some(*kind)));
            }
            lifecycle.known = now;
        }
    }
    for (hub, id, kind) in fires {
        let mut args = vec![instance_value(lua, ctx, id)?];
        if let Some(kind) = kind {
            args.push(builtin_value(lua, ctx, id, kind)?);
        }
        ctx.fire_from(lua, &hub, &args);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct LuaBuiltinDef {
    pub(crate) kind: ComponentKind,
}

impl UserData for LuaBuiltinDef {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Component");
        fields.add_field_method_get("Name", |_, this| Ok(this.kind.name()));
        fields.add_field_function_get("Added", |lua, this| {
            let kind = this.borrow::<Self>()?.kind;
            Ok(LuaSignal {
                hub: lifecycle_hub(lua, kind, true)?,
            })
        });
        fields.add_field_function_get("Removed", |lua, this| {
            let kind = this.borrow::<Self>()?.kind;
            Ok(LuaSignal {
                hub: lifecycle_hub(lua, kind, false)?,
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.kind.name()));
        methods.add_meta_function(
            MetaMethod::Call,
            |lua, (this, values): (mlua::AnyUserData, Option<Table>)| {
                let kind = this.borrow::<Self>()?.kind;
                super::spec::builtin_spec(lua, this, kind, values)
            },
        );
        methods.add_meta_function(
            MetaMethod::Eq,
            |_, (this, other): (mlua::AnyUserData, Value)| {
                let Value::UserData(other) = other else {
                    return Ok(false);
                };
                Ok(match (this.borrow::<Self>(), other.borrow::<Self>()) {
                    (Ok(a), Ok(b)) => a.kind == b.kind,
                    _ => false,
                })
            },
        );
    }
}

pub(crate) fn builtin_kind(value: &Value) -> Option<ComponentKind> {
    match value {
        Value::UserData(data) => data.borrow::<LuaBuiltinDef>().ok().map(|def| def.kind),
        Value::String(text) => {
            let name = text.to_str().ok()?;
            ComponentKind::from_saved_key(&name).or_else(|| ComponentKind::from_name(&name))
        }
        _ => None,
    }
}

pub(crate) struct LuaBuiltinHandle {
    pub(crate) ctx: Ctx,
    pub(crate) id: InstanceId,
    pub(crate) kind: ComponentKind,
    pub(crate) stamp: u64,
}

fn runtime(message: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(message.into())
}

pub(crate) fn field_names(kind: ComponentKind) -> impl Iterator<Item = &'static str> {
    let stops = matches!(
        kind,
        ComponentKind::Gradient | ComponentKind::Stroke | ComponentKind::Line
    )
    .then_some("Stops");
    kind.info()
        .fields
        .iter()
        .map(|field| field.name)
        .chain(crate::reflection::builtin_fields(kind).map(|(name, _, _)| name))
        .chain(
            DERIVED_MEMBERS
                .iter()
                .filter(move |(of, _, _, read_only)| *of == Some(kind) && !read_only)
                .map(|(_, name, _, _)| *name),
        )
        .chain(stops)
}

pub(crate) fn unknown_field(kind: ComponentKind, key: &str) -> mlua::Error {
    runtime(format!(
        "{key} is not a valid member of {}{}",
        kind.name(),
        crate::api::did_you_mean_hint(key, field_names(kind))
    ))
}

fn scene_error(error: WorldError) -> mlua::Error {
    match error {
        WorldError::Gone { .. } => runtime("Object is destroyed"),
        other => runtime(other.to_string()),
    }
}

impl LuaBuiltinHandle {
    fn check(&self, world: &World) -> mlua::Result<()> {
        if world.node(self.id).is_none() {
            return Err(runtime("its instance is destroyed"));
        }
        match world.instances().builtin_stamp(self.id, self.kind) {
            Some(stamp) if stamp == self.stamp => Ok(()),
            _ => Err(runtime(format!(
                "this {} was removed from its instance",
                self.kind.name()
            ))),
        }
    }

    fn prop(&self, field: &str) -> Option<&'static str> {
        crate::reflection::builtin_fields(self.kind)
            .find(|(name, _, _)| *name == field)
            .map(|(_, prop, _)| prop)
    }

    fn enum_of(&self, field: &str) -> Option<&'static str> {
        crate::reflection::builtin_fields(self.kind)
            .find(|(name, _, _)| *name == field)
            .and_then(|(_, _, enum_name)| enum_name)
    }

    fn read(&self, lua: &Lua, key: &str) -> mlua::Result<Value> {
        crate::scripting::parallel::gate::check_phase(
            self.kind.name(),
            key,
            crate::scripting::parallel::gate::Access::Read,
        )?;
        let world = self.ctx.world.borrow();
        if let Some(object) = world.object(self.id)
            && object.stamp(self.kind) == Some(self.stamp)
        {
            let fast = match (self.kind, key) {
                (ComponentKind::Geometry, "Size") => object
                    .geometry
                    .as_ref()
                    .map(|g| crate::scripting::values::spatial::LuaVec3(g.size).into_lua(lua)),
                (ComponentKind::Collider, "Friction") => object
                    .collider
                    .as_ref()
                    .map(|c| Ok(Value::Number(f64::from(c.physical_properties().friction)))),
                (ComponentKind::Collider, "Elasticity") => object
                    .collider
                    .as_ref()
                    .map(|c| Ok(Value::Number(f64::from(c.physical_properties().elasticity)))),
                (ComponentKind::Collider, "Sensor") => object
                    .collider
                    .as_ref()
                    .map(|c| Ok(Value::Boolean(c.sensor))),
                (ComponentKind::Collider, "CanTouch") => object
                    .collider
                    .as_ref()
                    .map(|c| Ok(Value::Boolean(c.can_touch))),
                (ComponentKind::Collider, "CanQuery") => object
                    .collider
                    .as_ref()
                    .map(|c| Ok(Value::Boolean(c.can_query))),
                (ComponentKind::Collider, "Enabled") => object
                    .collider
                    .as_ref()
                    .map(|c| Ok(Value::Boolean(c.enabled))),
                (ComponentKind::Collider, "Massless") => object
                    .collider
                    .as_ref()
                    .map(|c| Ok(Value::Boolean(c.massless))),
                (ComponentKind::Renderable, "Color") => object.renderable.as_ref().map(|r| {
                    let srgb = |v: f32| {
                        let v = v.clamp(0.0, 1.0);
                        if v >= 1.0 {
                            1.0
                        } else if v <= 0.0031308 {
                            v * 12.92
                        } else {
                            1.055 * v.powf(1.0 / 2.4) - 0.055
                        }
                    };
                    crate::scripting::values::color::LuaColor([
                        srgb(r.color[0]),
                        srgb(r.color[1]),
                        srgb(r.color[2]),
                    ])
                    .into_lua(lua)
                }),
                (ComponentKind::Renderable, "Transparency") => object
                    .renderable
                    .as_ref()
                    .map(|r| Ok(Value::Number(f64::from(r.transparency)))),
                (ComponentKind::Renderable, "Reflectance") => object
                    .renderable
                    .as_ref()
                    .map(|r| Ok(Value::Number(f64::from(r.reflectance)))),
                (ComponentKind::Renderable, "CastShadow") => object
                    .renderable
                    .as_ref()
                    .map(|r| Ok(Value::Boolean(r.cast_shadow))),
                (ComponentKind::Renderable, "Visible") => object
                    .renderable
                    .as_ref()
                    .map(|r| Ok(Value::Boolean(r.visible))),
                (ComponentKind::RigidBody, "LinearVelocity") => object.body.as_deref().map(|b| {
                    crate::scripting::values::spatial::LuaVec3(b.linear_velocity).into_lua(lua)
                }),
                (ComponentKind::RigidBody, "AngularVelocity") => object.body.as_deref().map(|b| {
                    crate::scripting::values::spatial::LuaVec3(b.angular_velocity).into_lua(lua)
                }),
                (ComponentKind::RigidBody, "GravityScale") => object
                    .body
                    .as_deref()
                    .map(|b| Ok(Value::Number(f64::from(b.gravity_scale)))),
                (ComponentKind::RigidBody, "Massless") => object
                    .body
                    .as_deref()
                    .map(|b| Ok(Value::Boolean(b.massless))),
                _ => None,
            };
            if let Some(value) = fast {
                return value;
            }
        }
        self.check(&world)?;
        if let Some(value) = self.derived(lua, &world, key)? {
            return Ok(value);
        }
        let Some(prop) = self.prop(key) else {
            return Err(unknown_field(self.kind, key));
        };
        let value = crate::reflection::read(world.instances(), self.id, prop);
        drop(world);
        match value {
            Ok(value) => variant_to_lua(lua, &self.ctx, &value),
            Err(_) => Ok(Value::Nil),
        }
    }

    fn derived(&self, lua: &Lua, world: &World, key: &str) -> mlua::Result<Option<Value>> {
        use crate::instance::object::ComponentKind as K;
        let in_mode = |name: &str| Some(Value::Boolean(world.movement_mode(self.id) == name));
        let live = match (self.kind, key) {
            (K::WalkMode, "Grounded") => in_mode("Walk"),
            (K::FallMode, "Airtime") => {
                Some(Value::Number(f64::from(world.movement_airtime(self.id))))
            }
            (K::SwimMode, "Swimming") => in_mode("Swim"),
            (K::ClimbMode, "Climbing") => in_mode("Climb"),
            (K::FlyMode, "Flying") => in_mode("Fly"),
            _ => None,
        };
        if live.is_some() {
            return Ok(live);
        }
        if let Some(event) = self.kind.info().event(key) {
            return Ok(Some(
                LuaSignal {
                    hub: crate::scripting::instances::tree::instance_hub(
                        &self.ctx, self.id, event.hub,
                    ),
                }
                .into_lua(lua)?,
            ));
        }
        if matches!(key, "Object" | "Instance") {
            return instance_value(lua, &self.ctx, self.id).map(Some);
        }
        if (self.kind, key) == (ComponentKind::Line, "Points") {
            let points = world
                .instances()
                .gui_components(self.id)
                .and_then(|components| components.get(crate::gui::GuiLayoutKind::Line))
                .map(|component| component.line_points.clone())
                .unwrap_or_default();
            let list = lua.create_table_with_capacity(points.len(), 0)?;
            for [x, y] in points {
                list.push(crate::scripting::values::dimensions::LuaVec2(
                    glam::Vec2::new(x, y),
                ))?;
            }
            return Ok(Some(Value::Table(list)));
        }
        if matches!(
            self.kind,
            ComponentKind::Gradient | ComponentKind::Stroke | ComponentKind::Line
        ) && key == "Stops"
        {
            let stops = self
                .kind
                .gui()
                .and_then(|gui| world.instances().gui_components(self.id)?.get(gui))
                .map(|component| component.gradient_stops.clone())
                .unwrap_or_default();
            return crate::scripting::gui_instances::fields_ui::stops_to_lua(lua, &stops)
                .map(|list| Some(Value::Table(list)));
        }
        if (self.kind, key) == (ComponentKind::Layout, "AbsoluteContentSize") {
            let (width, height) = world.gui_content_size(self.id);
            return crate::scripting::values::dimensions::LuaVec2(glam::Vec2::new(width, height))
                .into_lua(lua)
                .map(Some);
        }
        let Some(object) = world.object(self.id) else {
            return Ok(None);
        };
        Ok(Some(match (self.kind, key) {
            (ComponentKind::Collider, "Source") => {
                let source = object
                    .collider
                    .as_ref()
                    .map(|c| c.source.name())
                    .unwrap_or("");
                Value::String(lua.create_string(source)?)
            }
            (ComponentKind::Collider, "Body") => match world.instances().owning_body(self.id) {
                Some(body) => return instance_value(lua, &self.ctx, body).map(Some),
                None => Value::Nil,
            },
            (ComponentKind::Collider, "Friction" | "Elasticity") => {
                let physical = object
                    .collider
                    .as_ref()
                    .expect("checked")
                    .physical_properties();
                Value::Number(f64::from(if key == "Friction" {
                    physical.friction
                } else {
                    physical.elasticity
                }))
            }
            (ComponentKind::RigidBody, "Mass") => Value::Number(f64::from(
                world
                    .body_of(self.id)
                    .map(|body| body.mass)
                    .or_else(|| object.body.as_deref().and_then(|body| body.mass))
                    .unwrap_or(0.0),
            )),
            (ComponentKind::ReflectionProbe | ComponentKind::LightProbeVolume, "BakeState") => {
                let state = if self.kind == ComponentKind::ReflectionProbe {
                    ComponentRef::<ReflectionProbe>::found(world, self.id)
                        .expect("checked")
                        .bake_state()
                } else {
                    ComponentRef::<LightProbeVolume>::found(world, self.id)
                        .expect("checked")
                        .bake_state()
                };
                variant_to_lua(
                    lua,
                    &self.ctx,
                    &Variant::Enum(EnumValue {
                        enum_name: "BakeState",
                        value: state.value(),
                    }),
                )?
            }
            (ComponentKind::EntitySpawner, "EntityCount") => {
                Value::Number(world.entities().spawned_by(self.id) as f64)
            }
            (ComponentKind::RigidBody, "CenterOfMass") => {
                let center = world.body_of(self.id).map_or(Vec3::ZERO, |body| {
                    body.world.transform_point(body.center_of_mass)
                });
                crate::scripting::values::spatial::LuaVec3(center).into_lua(lua)?
            }
            (
                ComponentKind::Geometry,
                "VertexCount" | "FaceCount" | "TriangleCount" | "CanSeparate",
            ) => {
                let mesh = object.geometry.as_ref().and_then(|g| g.source.mesh());
                match key {
                    "VertexCount" => {
                        Value::Integer(mesh.map_or(0, |m| m.mesh().vertex_count()) as i32)
                    }
                    "FaceCount" => Value::Integer(mesh.map_or(0, |m| m.mesh().face_count()) as i32),
                    "TriangleCount" => {
                        Value::Integer(mesh.map_or(0, |m| m.triangle_count()) as i32)
                    }
                    _ => Value::Boolean(mesh.is_some_and(|m| m.can_separate())),
                }
            }
            (ComponentKind::Renderable, "Surface") => {
                match object
                    .renderable
                    .as_ref()
                    .and_then(|look| look.surface.as_deref())
                {
                    Some(surface) => surface_to_lua(lua, surface)?,
                    None => Value::Nil,
                }
            }
            _ => return Ok(None),
        }))
    }

    fn write(&self, key: &str, value: Value) -> mlua::Result<()> {
        crate::scripting::parallel::gate::check_phase(
            self.kind.name(),
            key,
            crate::scripting::parallel::gate::Access::Write,
        )?;
        {
            let world = self.ctx.world.borrow();
            self.check(&world)?;
        }
        match (self.kind, key) {
            (ComponentKind::Collider, "Source") => {
                let Value::String(source) = value else {
                    return Err(runtime(
                        "Collider.Source is \"FromGeometry\" or \"Primitive\"",
                    ));
                };
                return self.edit_collider_source(&source.to_str()?);
            }
            (ComponentKind::RigidBody, "Mass") => {
                let mass = match value {
                    Value::Nil => None,
                    Value::Integer(n) => Some(n as f32),
                    Value::Number(n) => Some(n as f32),
                    _ => return Err(runtime("Mass must be a number or nil")),
                };
                let mut world = self.ctx.world.borrow_mut();
                return ComponentMut::<RigidBody>::unchecked(&mut world, self.id)
                    .set_mass(mass)
                    .map_err(scene_error);
            }
            (ComponentKind::Renderable, "Surface") => {
                let surface = surface_from_lua(value)?;
                let mut world = self.ctx.world.borrow_mut();
                return ComponentMut::<crate::world_api::Renderable>::unchecked(
                    &mut world, self.id,
                )
                .edit("Renderable.Surface", |look| look.surface = surface)
                .map_err(scene_error);
            }
            (ComponentKind::Collider, "Friction" | "Elasticity") => {
                let number = match value {
                    Value::Integer(n) => n as f32,
                    Value::Number(n) => n as f32,
                    _ => return Err(runtime(format!("Collider.{key} must be a number"))),
                };
                let mut world = self.ctx.world.borrow_mut();
                let mut collider =
                    ComponentMut::<crate::world_api::Collider>::unchecked(&mut world, self.id);
                return if key == "Friction" {
                    collider.set_friction(number)
                } else {
                    collider.set_elasticity(number)
                }
                .map_err(scene_error);
            }
            _ => {}
        }
        let Some(prop) = self.prop(key) else {
            return Err(unknown_field(self.kind, key));
        };
        let variant = match gui_field(self.kind, key, &value)? {
            Some(variant) => variant,
            None => variant_for_field(self.enum_of(key), key, value)?,
        };
        let raised = crate::reflection::raised_size(prop, &variant);
        let mut world = self.ctx.world.borrow_mut();
        crate::reflection::write(world.instances_mut(), self.id, prop, variant).map_err(
            |error| {
                let text = error.to_string();
                runtime(if text.starts_with(prop) {
                    text
                } else {
                    format!("{}.{key}: {text}", self.kind.name())
                })
            },
        )?;
        world.instances_mut().notify_changed(self.id, prop);
        drop(world);
        if let Some(raised) = raised
            && !self.ctx.raised_size_told.replace(true)
        {
            self.ctx.record_log(ScriptLogLevel::Warning, raised);
        }
        Ok(())
    }

    fn edit_collider_source(&self, source: &str) -> mlua::Result<()> {
        let mut world = self.ctx.world.borrow_mut();
        let mut collider =
            ComponentMut::<crate::world_api::Collider>::unchecked(&mut world, self.id);
        match source {
            "FromGeometry" => collider.set_from_geometry(Fidelity::Exact),
            "Primitive" => {
                let size = collider.get().data().clone();
                let size = match size.source {
                    ColliderSource::Primitive { size, .. } => size,
                    ColliderSource::FromGeometry { .. } => Vec3::ONE,
                };
                collider.set_primitive(crate::instance::object::ColliderShape::Box, size)
            }
            other => {
                return Err(runtime(format!(
                    "Collider.Source is \"FromGeometry\" or \"Primitive\", not {other:?}"
                )));
            }
        }
        .map_err(scene_error)
    }
}

fn gui_field(kind: ComponentKind, field: &str, value: &Value) -> mlua::Result<Option<Variant>> {
    match (kind, field) {
        (ComponentKind::Line, "Points") => Ok(Some(Variant::String(points_text(value)?))),
        (ComponentKind::Gradient | ComponentKind::Stroke | ComponentKind::Line, "Stops") => {
            let stops = crate::scripting::gui_instances::fields_ui::stops_from_lua(value)?;
            let text = stops
                .iter()
                .flat_map(|stop| {
                    [
                        stop.at,
                        stop.color[0],
                        stop.color[1],
                        stop.color[2],
                        stop.opacity,
                    ]
                    .map(|n| n.to_string())
                })
                .collect::<Vec<_>>()
                .join(" ");
            Ok(Some(Variant::String(text)))
        }
        (ComponentKind::Layout, "Gap" | "LineGap")
        | (ComponentKind::Corner, "Radius")
        | (ComponentKind::Padding, "Left" | "Right" | "Top" | "Bottom") => {
            let pixels = match value {
                Value::Integer(n) => *n as f64,
                Value::Number(n) => *n,
                _ => return Ok(None),
            };
            Ok(Some(Variant::UDim(crate::reflection::UDimValue {
                scale: 0.0,
                offset: pixels.round() as i32,
            })))
        }
        _ => Ok(None),
    }
}

fn points_text(value: &Value) -> mlua::Result<String> {
    let Value::Table(list) = value else {
        return Err(runtime(
            "Line.Points takes a list of Vector2s, or of numbers in pairs",
        ));
    };
    let mut text = String::new();
    let mut push = |n: f32| {
        use std::fmt::Write;
        if !text.is_empty() {
            text.push(' ');
        }
        let _ = write!(text, "{n}");
    };
    for index in 1..=list.raw_len() {
        match list.raw_get::<Value>(index)? {
            Value::Integer(n) => push(n as f32),
            Value::Number(n) => push(n as f32),
            Value::UserData(data) => {
                let point = data
                    .borrow::<crate::scripting::values::dimensions::LuaVec2>()
                    .map_err(|_| runtime(format!("Line.Points[{index}] is not a Vector2")))?;
                push(point.0.x);
                push(point.0.y);
            }
            _ => {
                return Err(runtime(format!(
                    "Line.Points[{index}] is not a Vector2 or a number"
                )));
            }
        }
    }
    Ok(text)
}

fn variant_for_field(
    enum_name: Option<&'static str>,
    field: &str,
    value: Value,
) -> mlua::Result<Variant> {
    if let Some(enum_name) = enum_name {
        let item = match &value {
            Value::UserData(data) => data
                .borrow::<LuaEnumItem>()
                .ok()
                .filter(|item| item.enum_type == enum_name)
                .map(|item| (item.name, item.value)),
            Value::String(text) => {
                let name = text.to_str()?.to_owned();
                crate::enums::enum_items(enum_name)
                    .and_then(|items| items.iter().find(|(item, _)| *item == name))
                    .map(|(name, value)| (*name, *value))
            }
            Value::Integer(n) => Some(("", *n as u32)),
            _ => None,
        };
        let Some((_, value)) = item else {
            return Err(runtime(format!("{field} takes an Enum.{enum_name}")));
        };
        return Ok(Variant::Enum(EnumValue { enum_name, value }));
    }
    if let Value::UserData(data) = &value
        && let Ok(physical) =
            data.borrow::<crate::scripting::values::identity::LuaPhysicalProperties>()
    {
        return Ok(Variant::PhysicalProperties(physical.0));
    }
    variant_from_lua(field, value)
}

fn surface_from_lua(
    value: Value,
) -> mlua::Result<Option<Box<crate::instance::SurfaceAppearanceComponent>>> {
    use crate::instance::SurfaceAppearanceComponent;
    let table = match value {
        Value::Nil => return Ok(None),
        Value::Table(table) => table,
        _ => return Err(runtime("Surface takes a table of maps (or nil)")),
    };
    let mut json = serde_json::to_value(SurfaceAppearanceComponent::default())
        .map_err(|error| runtime(error.to_string()))?;
    overlay(&mut json, &table)?;
    serde_json::from_value::<SurfaceAppearanceComponent>(json)
        .map(|surface| Some(Box::new(surface)))
        .map_err(|error| runtime(format!("Surface: {error}")))
}

fn overlay(into: &mut serde_json::Value, table: &Table) -> mlua::Result<()> {
    let serde_json::Value::Object(map) = into else {
        return Err(runtime("Surface: a table goes where a table is"));
    };
    for pair in table.pairs::<String, Value>() {
        let (key, value) = pair?;
        let field = snake_case(&key);
        let Some(slot) = map.get_mut(&field) else {
            return Err(runtime(format!("Surface has no {key}")));
        };
        match value {
            Value::Table(inner) if slot.is_array() => {
                *slot = serde_json::Value::from(
                    inner
                        .sequence_values::<f64>()
                        .collect::<mlua::Result<Vec<f64>>>()
                        .map_err(|_| runtime(format!("Surface.{key} takes a list of numbers")))?,
                );
            }
            Value::Table(inner) => overlay(slot, &inner)?,
            Value::String(text) => *slot = serde_json::Value::from(text.to_str()?.to_owned()),
            Value::Boolean(flag) => *slot = serde_json::Value::from(flag),
            Value::Integer(number) => *slot = serde_json::Value::from(number),
            Value::Number(number) => *slot = serde_json::Value::from(number),
            Value::UserData(data) => {
                let color = data
                    .borrow::<crate::scripting::values::color::LuaColor>()
                    .map_err(|_| {
                        runtime(format!(
                            "Surface.{key} takes a Color, number, string or table"
                        ))
                    })?;
                *slot = serde_json::Value::from(color.0.to_vec());
            }
            _ => return Err(runtime(format!("Surface.{key} cannot hold that"))),
        }
    }
    Ok(())
}

fn surface_to_lua(
    lua: &Lua,
    surface: &crate::instance::SurfaceAppearanceComponent,
) -> mlua::Result<Value> {
    let json = serde_json::to_value(surface).map_err(|error| runtime(error.to_string()))?;
    json_to_lua(lua, None, &json)
}

fn json_to_lua(lua: &Lua, key: Option<&str>, json: &serde_json::Value) -> mlua::Result<Value> {
    Ok(match json {
        serde_json::Value::Null => Value::Nil,
        serde_json::Value::Bool(flag) => Value::Boolean(*flag),
        serde_json::Value::Number(number) => Value::Number(number.as_f64().unwrap_or_default()),
        serde_json::Value::String(text) => Value::String(lua.create_string(text)?),
        serde_json::Value::Array(items)
            if key.is_some_and(|key| key.ends_with("color") || key.ends_with("tint"))
                && items.len() == 3 =>
        {
            let channel = |index: usize| items[index].as_f64().unwrap_or_default() as f32;
            crate::scripting::values::color::LuaColor([channel(0), channel(1), channel(2)])
                .into_lua(lua)?
        }
        serde_json::Value::Array(items) => {
            let table = lua.create_table()?;
            for (index, item) in items.iter().enumerate() {
                table.set(index + 1, json_to_lua(lua, None, item)?)?;
            }
            Value::Table(table)
        }
        serde_json::Value::Object(map) => {
            let table = lua.create_table()?;
            for (field, item) in map {
                table.set(pascal_case(field), json_to_lua(lua, Some(field), item)?)?;
            }
            Value::Table(table)
        }
    })
}

fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            let after_lower = index > 0 && !chars[index - 1].is_ascii_uppercase();
            let ends_acronym = index > 0
                && chars[index - 1].is_ascii_uppercase()
                && chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_lowercase());
            if after_lower || ends_acronym {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(*ch);
        }
    }
    out
}

fn pascal_case(name: &str) -> String {
    name.split('_')
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

fn variant_to_lua(lua: &Lua, ctx: &Ctx, value: &Variant) -> mlua::Result<Value> {
    match value {
        Variant::Enum(item) => {
            let name = crate::enums::enum_items(item.enum_name)
                .and_then(|items| items.iter().find(|(_, value)| *value == item.value))
                .map_or("", |(name, _)| *name);
            LuaEnumItem {
                enum_type: item.enum_name,
                name,
                value: item.value,
            }
            .into_lua(lua)
        }
        Variant::PhysicalProperties(physical) => {
            crate::scripting::values::identity::LuaPhysicalProperties(*physical).into_lua(lua)
        }
        other => attribute_value(lua, ctx, other),
    }
}

impl UserData for LuaBuiltinHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Kind", |_, this| Ok(this.kind.name()));
        fields.add_field_method_get("Changed", |_, this| {
            Ok(LuaSignal {
                hub: crate::scripting::instances::tree::instance_hub(
                    &this.ctx,
                    this.id,
                    this.kind.saved_key(),
                ),
            })
        });
        fields.add_field_method_get("Size", |lua, this| {
            if this.kind == ComponentKind::Geometry {
                crate::scripting::parallel::gate::check_phase(
                    "Geometry",
                    "Size",
                    crate::scripting::parallel::gate::Access::Read,
                )?;
                let world = this.ctx.world.borrow();
                if let Some(object) = world.object(this.id)
                    && object.stamp(ComponentKind::Geometry) == Some(this.stamp)
                    && let Some(g) = &object.geometry
                {
                    return crate::scripting::values::spatial::LuaVec3(g.size).into_lua(lua);
                }
            }
            this.read(lua, "Size")
        });
        fields.add_field_method_get("Friction", |lua, this| {
            if this.kind == ComponentKind::Collider {
                crate::scripting::parallel::gate::check_phase(
                    "Collider",
                    "Friction",
                    crate::scripting::parallel::gate::Access::Read,
                )?;
                let world = this.ctx.world.borrow();
                if let Some(object) = world.object(this.id)
                    && object.stamp(ComponentKind::Collider) == Some(this.stamp)
                    && let Some(c) = &object.collider
                {
                    return Ok(Value::Number(f64::from(c.physical_properties().friction)));
                }
            }
            this.read(lua, "Friction")
        });
        fields.add_field_method_get("Elasticity", |lua, this| {
            if this.kind == ComponentKind::Collider {
                crate::scripting::parallel::gate::check_phase(
                    "Collider",
                    "Elasticity",
                    crate::scripting::parallel::gate::Access::Read,
                )?;
                let world = this.ctx.world.borrow();
                if let Some(object) = world.object(this.id)
                    && object.stamp(ComponentKind::Collider) == Some(this.stamp)
                    && let Some(c) = &object.collider
                {
                    return Ok(Value::Number(f64::from(c.physical_properties().elasticity)));
                }
            }
            this.read(lua, "Elasticity")
        });
        fields.add_field_method_get("Transparency", |lua, this| {
            if this.kind == ComponentKind::Renderable {
                crate::scripting::parallel::gate::check_phase(
                    "Renderable",
                    "Transparency",
                    crate::scripting::parallel::gate::Access::Read,
                )?;
                let world = this.ctx.world.borrow();
                if let Some(object) = world.object(this.id)
                    && object.stamp(ComponentKind::Renderable) == Some(this.stamp)
                    && let Some(r) = &object.renderable
                {
                    return Ok(Value::Number(f64::from(r.transparency)));
                }
            }
            this.read(lua, "Transparency")
        });
        fields.add_field_method_get("LinearVelocity", |lua, this| {
            if this.kind == ComponentKind::RigidBody {
                crate::scripting::parallel::gate::check_phase(
                    "RigidBody",
                    "LinearVelocity",
                    crate::scripting::parallel::gate::Access::Read,
                )?;
                let world = this.ctx.world.borrow();
                if let Some(object) = world.object(this.id)
                    && object.stamp(ComponentKind::RigidBody) == Some(this.stamp)
                    && let Some(b) = object.body.as_deref()
                {
                    return crate::scripting::values::spatial::LuaVec3(b.linear_velocity)
                        .into_lua(lua);
                }
            }
            this.read(lua, "LinearVelocity")
        });
        fields.add_field_method_get("AngularVelocity", |lua, this| {
            if this.kind == ComponentKind::RigidBody {
                crate::scripting::parallel::gate::check_phase(
                    "RigidBody",
                    "AngularVelocity",
                    crate::scripting::parallel::gate::Access::Read,
                )?;
                let world = this.ctx.world.borrow();
                if let Some(object) = world.object(this.id)
                    && object.stamp(ComponentKind::RigidBody) == Some(this.stamp)
                    && let Some(b) = object.body.as_deref()
                {
                    return crate::scripting::values::spatial::LuaVec3(b.angular_velocity)
                        .into_lua(lua);
                }
            }
            this.read(lua, "AngularVelocity")
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("GetPropertyChangedSignal", |_, this, field: String| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "GetPropertyChangedSignal",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            let prop = this
                .prop(&field)
                .or(match (this.kind, field.as_str()) {
                    (ComponentKind::Collider, "Friction" | "Elasticity") => {
                        Some("Collider.CustomPhysicalProperties")
                    }
                    (ComponentKind::Renderable, "Surface") => Some("Renderable.Surface"),
                    _ => None,
                })
                .ok_or_else(|| unknown_field(this.kind, &field))?;
            Ok(LuaSignal {
                hub: crate::scripting::instances::universal::keyed_instance_hub(
                    &this.ctx,
                    this.id,
                    crate::scripting::context::KeyedSignal::Property,
                    prop.to_owned(),
                ),
            })
        });
        methods.add_method(
            "ApplyImpulse",
            |_, this, impulse: crate::scripting::values::spatial::LuaVec3| {
                crate::scripting::parallel::gate::check_phase(
                    this.kind.name(),
                    "ApplyImpulse",
                    crate::scripting::parallel::gate::Access::Call,
                )?;
                this.body(|body| body.apply_impulse(impulse.0))
            },
        );
        methods.add_method(
            "ApplyImpulseAtPosition",
            |_,
             this,
             (impulse, at): (
                crate::scripting::values::spatial::LuaVec3,
                crate::scripting::values::spatial::LuaVec3,
            )| {
                crate::scripting::parallel::gate::check_phase(
                    this.kind.name(),
                    "ApplyImpulseAtPosition",
                    crate::scripting::parallel::gate::Access::Call,
                )?;
                this.body(|body| body.apply_impulse_at_position(impulse.0, at.0))
            },
        );
        methods.add_method(
            "ApplyAngularImpulse",
            |_, this, impulse: crate::scripting::values::spatial::LuaVec3| {
                crate::scripting::parallel::gate::check_phase(
                    this.kind.name(),
                    "ApplyAngularImpulse",
                    crate::scripting::parallel::gate::Access::Call,
                )?;
                this.body(|body| body.apply_angular_impulse(impulse.0))
            },
        );
        methods.add_method(
            "GetVelocityAtPosition",
            |lua, this, at: crate::scripting::values::spatial::LuaVec3| {
                crate::scripting::parallel::gate::check_phase(
                    this.kind.name(),
                    "GetVelocityAtPosition",
                    crate::scripting::parallel::gate::Access::Call,
                )?;
                this.expect(ComponentKind::RigidBody, "GetVelocityAtPosition")?;
                let world = this.ctx.world.borrow();
                this.check(&world)?;
                let velocity = ComponentRef::<RigidBody>::found(&world, this.id)
                    .ok_or_else(|| runtime("Object is destroyed"))?
                    .velocity_at(at.0)
                    .map_err(scene_error)?;
                crate::scripting::values::spatial::LuaVec3(velocity).into_lua(lua)
            },
        );
        methods.add_method("GetNetworkOwner", |lua, this, ()| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "GetNetworkOwner",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.expect(ComponentKind::RigidBody, "GetNetworkOwner")?;
            let player = {
                let world = this.ctx.world.borrow();
                this.check(&world)?;
                ComponentRef::<RigidBody>::found(&world, this.id)
                    .and_then(|body| body.network_owner_player())
            };
            match player {
                Some(player) => {
                    let instance = this
                        .ctx
                        .world
                        .borrow()
                        .data_model
                        .player_instance(player.get());
                    match instance {
                        Some(id) => instance_value(lua, &this.ctx, id),
                        None => Ok(Value::Nil),
                    }
                }
                None => Ok(Value::Nil),
            }
        });
        methods.add_method("GetNetworkOwnershipAuto", |_, this, ()| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "GetNetworkOwnershipAuto",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.expect(ComponentKind::RigidBody, "GetNetworkOwnershipAuto")?;
            let world = this.ctx.world.borrow();
            this.check(&world)?;
            Ok(ComponentRef::<RigidBody>::found(&world, this.id)
                .is_some_and(|body| body.network_ownership_auto()))
        });
        methods.add_method("SetNetworkOwner", |_, this, player: Option<Value>| {
            crate::scripting::parallel::gate::check_phase(this.kind.name(), "SetNetworkOwner", crate::scripting::parallel::gate::Access::Call)?;
            let player = <Option<crate::world_api::PlayerId> as crate::scripting::values::AstraIn>::from_astra_in(
                player.unwrap_or(Value::Nil),
                &this.ctx,
            )?;
            this.body(|body| body.set_network_owner(player))
        });
        methods.add_method("SetNetworkOwnershipAuto", |_, this, ()| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "SetNetworkOwnershipAuto",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.body(|body| body.set_network_ownership_auto())
        });
        methods.add_method("LoadAnimation", |lua, this, animation: Value| {
            crate::scripting::parallel::gate::check_phase(this.kind.name(), "LoadAnimation", crate::scripting::parallel::gate::Access::Call)?;
            let target = this.animation_target()?;
            let animation = <crate::world_api::Handle<crate::world_api::Animation> as crate::scripting::values::AstraIn>::from_astra_in(animation, &this.ctx)?;
            let track = this
                .ctx
                .world
                .borrow_mut()
                .load_track(target, animation.id())
                .map_err(|_| runtime("LoadAnimation expects an Animation"))?;
            crate::scripting::values::AstraOut::to_astra_out(track, lua, &this.ctx)
        });
        methods.add_method("LoadGraph", |lua, this, graph: Value| {
            crate::scripting::parallel::gate::check_phase(this.kind.name(), "LoadGraph", crate::scripting::parallel::gate::Access::Call)?;
            let target = this.animation_target()?;
            let graph = <crate::world_api::Handle<crate::world_api::AnimationGraph> as crate::scripting::values::AstraIn>::from_astra_in(graph, &this.ctx)?;
            let player = this
                .ctx
                .world
                .borrow_mut()
                .load_graph(target, graph.id())
                .map_err(|_| runtime("LoadGraph expects an AnimationGraph"))?;
            crate::scripting::values::AstraOut::to_astra_out(player, lua, &this.ctx)
        });
        methods.add_method("GetPlayingAnimationTracks", |lua, this, ()| {
            let target = this.animation_target()?;
            let tracks = this.ctx.world.borrow().playing_tracks_on(target);
            crate::scripting::values::AstraOut::to_astra_out(tracks, lua, &this.ctx)
        });
        methods.add_method("IsAnimatedElsewhere", |_, this, ()| {
            let target = this.animation_target()?;
            let crate::animation::player::AnimationTarget::Model(id) = target;
            Ok(this.ctx.world.borrow().animated_elsewhere(id))
        });
        methods.add_method("GetPlayingGraphs", |lua, this, ()| {
            let target = this.animation_target()?;
            let graphs = this.ctx.world.borrow().playing_graphs_on(target);
            crate::scripting::values::AstraOut::to_astra_out(graphs, lua, &this.ctx)
        });
        methods.add_method(
            "GetPullAt",
            |lua, this, at: crate::scripting::values::spatial::LuaVec3| {
                crate::scripting::parallel::gate::check_phase(
                    this.kind.name(),
                    "GetPullAt",
                    crate::scripting::parallel::gate::Access::Call,
                )?;
                this.expect(ComponentKind::GravityField, "GetPullAt")?;
                if !at.0.is_finite() {
                    return Err(runtime("GetPullAt takes a finite Vector3"));
                }
                let world = this.ctx.world.borrow();
                this.check(&world)?;
                let pull = world
                    .gravity_field_sample(this.id)
                    .and_then(|sample| sample.pull_at(at.0))
                    .unwrap_or(glam::Vec3::ZERO);
                crate::scripting::values::spatial::LuaVec3(pull).into_lua(lua)
            },
        );
        methods.add_method("GetInside", |lua, this, ()| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "GetInside",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.expect(ComponentKind::Trigger, "GetInside")?;
            let inside: Vec<InstanceId> = {
                let world = this.ctx.world.borrow();
                this.check(&world)?;
                world
                    .inside_trigger(this.id)
                    .filter(|id| world.node(*id).is_some())
                    .collect()
            };
            let list = lua.create_table_with_capacity(inside.len(), 0)?;
            for id in inside {
                list.push(instance_value(lua, &this.ctx, id)?)?;
            }
            Ok(list)
        });
        methods.add_method("Bake", |_, this, ()| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "Bake",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            let mut world = this.ctx.world.borrow_mut();
            this.check(&world)?;
            match this.kind {
                ComponentKind::ReflectionProbe => {
                    ComponentMut::<ReflectionProbe>::unchecked(&mut world, this.id).bake()
                }
                ComponentKind::LightProbeVolume => {
                    ComponentMut::<LightProbeVolume>::unchecked(&mut world, this.id).bake()
                }
                _ => return Err(unknown_field(this.kind, "Bake")),
            }
            .map_err(scene_error)
        });
        methods.add_method("IsInside", |_, this, object: Value| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "IsInside",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.expect(ComponentKind::Trigger, "IsInside")?;
            let object = tree_instance_reference(object)?;
            let world = this.ctx.world.borrow();
            this.check(&world)?;
            Ok(world.inside_trigger(this.id).any(|id| Some(id) == object))
        });
        for (name, begin) in [("InputHoldBegin", true), ("InputHoldEnd", false)] {
            methods.add_method(name, move |lua, this, ()| {
                crate::scripting::parallel::gate::check_phase(
                    this.kind.name(),
                    name,
                    crate::scripting::parallel::gate::Access::Call,
                )?;
                this.expect(ComponentKind::ProximityPrompt, name)?;
                let changed = {
                    let mut world = this.ctx.world.borrow_mut();
                    this.check(&world)?;
                    let mut prompt = ComponentMut::<crate::world_api::ProximityPrompt>::unchecked(
                        &mut world, this.id,
                    );
                    if begin {
                        prompt.begin_hold()
                    } else {
                        prompt.end_hold()
                    }
                };
                this.ctx.dispatch_prompt_events(lua);
                Ok(changed)
            });
        }
        methods.add_method("MakeEditable", |_, this, ()| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "MakeEditable",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.expect(ComponentKind::Geometry, "MakeEditable")?;
            let mut world = this.ctx.world.borrow_mut();
            this.check(&world)?;
            ComponentMut::<Geometry>::unchecked(&mut world, this.id)
                .make_editable()
                .map_err(scene_error)
        });
        methods.add_method("GetMesh", |_, this, ()| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "GetMesh",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.expect(ComponentKind::Geometry, "GetMesh")?;
            let world = this.ctx.world.borrow();
            this.check(&world)?;
            if world
                .object(this.id)
                .and_then(|object| object.geometry.as_ref())
                .and_then(|geometry| geometry.source.mesh())
                .is_none()
            {
                return Err(runtime(
                    "Geometry has no editable mesh; call MakeEditable() first",
                ));
            }
            Ok(crate::scripting::bindings::geometry::LuaMesh::bound(
                &this.ctx, this.id,
            ))
        });
        methods.add_method("SetMesh", |_, this, mesh: mlua::AnyUserData| {
            crate::scripting::parallel::gate::check_phase(
                this.kind.name(),
                "SetMesh",
                crate::scripting::parallel::gate::Access::Call,
            )?;
            this.expect(ComponentKind::Geometry, "SetMesh")?;
            let mesh = mesh
                .borrow::<crate::scripting::bindings::geometry::LuaMesh>()
                .map_err(|_| runtime("SetMesh takes a Mesh"))?
                .copy()?;
            let mut world = this.ctx.world.borrow_mut();
            this.check(&world)?;
            ComponentMut::<Geometry>::unchecked(&mut world, this.id)
                .set_mesh(mesh)
                .map_err(scene_error)
        });
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: mlua::String| {
            this.read(lua, &key.to_str()?)
        });
        methods.add_meta_method(
            MetaMethod::NewIndex,
            |_, this, (key, value): (mlua::String, Value)| this.write(&key.to_str()?, value),
        );
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.kind.name()));
        methods.add_meta_function(
            MetaMethod::Eq,
            |_, (this, other): (mlua::AnyUserData, Value)| {
                let Value::UserData(other) = other else {
                    return Ok(false);
                };
                Ok(match (this.borrow::<Self>(), other.borrow::<Self>()) {
                    (Ok(a), Ok(b)) => a.id == b.id && a.kind == b.kind && a.stamp == b.stamp,
                    _ => false,
                })
            },
        );
    }
}

impl LuaBuiltinHandle {
    fn expect(&self, kind: ComponentKind, member: &str) -> mlua::Result<()> {
        if self.kind == kind {
            Ok(())
        } else {
            Err(runtime(format!(
                "{member} is not a valid member of {}",
                self.kind.name()
            )))
        }
    }

    fn animation_target(&self) -> mlua::Result<crate::world_api::AnimationTarget> {
        self.expect(ComponentKind::Animator, "this method")?;
        let world = self.ctx.world.borrow();
        self.check(&world)?;
        world
            .animator_target(self.id)
            .ok_or_else(|| runtime("this Animator has no rig to play on"))
    }

    fn body(
        &self,
        act: impl FnOnce(&mut ComponentMut<'_, RigidBody>) -> Result<(), WorldError>,
    ) -> mlua::Result<()> {
        self.expect(ComponentKind::RigidBody, "this method")?;
        let mut world = self.ctx.world.borrow_mut();
        self.check(&world)?;
        act(&mut ComponentMut::<RigidBody>::unchecked(
            &mut world, self.id,
        ))
        .map_err(scene_error)
    }
}

pub(crate) fn builtin_cache_key(id: InstanceId, kind: ComponentKind) -> Option<i64> {
    const ID_BITS: u32 = 44;
    const CLIENT_IDS: u64 = 1 << 52;
    let (low, client) = match id.checked_sub(CLIENT_IDS) {
        Some(low) => (low, 1),
        None => (id, 0),
    };
    (low < 1 << ID_BITS).then(|| (((low | client << ID_BITS) << 8) | u64::from(kind as u8)) as i64)
}

pub(crate) fn builtin_value(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    kind: ComponentKind,
) -> mlua::Result<Value> {
    let stamp = ctx.world.borrow().instances().builtin_stamp(id, kind);
    use crate::scripting::instances::tree::{InstanceValues, controller_value};
    let Some(stamp) = stamp else {
        return Ok(Value::Nil);
    };
    if kind == ComponentKind::Movement {
        return controller_value(lua, ctx, id);
    }
    if let Some(key) = builtin_cache_key(id, kind) {
        let builtins_on_miss = {
            let Some(values) = lua.app_data_ref::<InstanceValues>() else {
                return LuaBuiltinHandle {
                    ctx: ctx.clone(),
                    id,
                    kind,
                    stamp,
                }
                .into_lua(lua);
            };
            if let Value::UserData(ud) = values.builtins.raw_get::<Value>(key)?
                && ud.borrow::<LuaBuiltinHandle>().is_ok_and(|handle| {
                    handle.id == id && handle.kind == kind && handle.stamp == stamp
                })
            {
                return Ok(Value::UserData(ud));
            }
            values.builtins.clone()
        };
        let value = LuaBuiltinHandle {
            ctx: ctx.clone(),
            id,
            kind,
            stamp,
        }
        .into_lua(lua)?;
        builtins_on_miss.raw_set(key, value.clone())?;
        return Ok(value);
    }
    LuaBuiltinHandle {
        ctx: ctx.clone(),
        id,
        kind,
        stamp,
    }
    .into_lua(lua)
}

pub(crate) fn add_builtin(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    kind: ComponentKind,
    init: Option<Table>,
) -> mlua::Result<Value> {
    let primitive = kind == ComponentKind::Collider && {
        let source = init
            .as_ref()
            .and_then(|init| init.get::<Option<String>>("Source").ok().flatten());
        let sized = init.as_ref().is_some_and(|init| {
            !init.get::<Value>("Shape").unwrap_or(Value::Nil).is_nil()
                || !init.get::<Value>("Size").unwrap_or(Value::Nil).is_nil()
        });
        match source.as_deref() {
            Some(source) => source == "Primitive",
            None => {
                sized
                    || ctx.world.borrow().object(id).is_some_and(|object| {
                        matches!(
                            BuiltinComponent::default_on(kind, object),
                            BuiltinComponent::Collider(collider) if !collider.needs_geometry()
                        )
                    })
            }
        }
    };
    let builtin = if primitive {
        BuiltinComponent::Collider(crate::instance::object::Collider::primitive(
            crate::instance::object::ColliderShape::Box,
            Vec3::ONE,
        ))
    } else {
        BuiltinComponent::default_of(kind)
    };
    if let Some(init) = &init {
        check_fields(kind, init)?;
    }
    let (before, children) = {
        let mut world = ctx.world.borrow_mut();
        let before = world.instances().builtin_kinds(id);
        let children = world.instances().children(id);
        world
            .add_builtin(id, builtin)
            .map_err(|error| runtime(format!("AddComponent({}): {error}", kind.name())))?;
        (before, children)
    };
    write_init(lua, ctx, id, kind, init, primitive).inspect_err(|_| {
        let mut world = ctx.world.borrow_mut();
        let added: Vec<ComponentKind> = world
            .instances()
            .builtin_kinds(id)
            .into_iter()
            .filter(|held| !before.contains(held))
            .collect();
        for held in std::iter::once(kind).chain(added.into_iter().filter(|held| *held != kind)) {
            let _ = world.remove_builtin(id, held);
        }
        let built: Vec<InstanceId> = world
            .instances()
            .children(id)
            .into_iter()
            .filter(|child| !children.contains(child))
            .collect();
        for child in built {
            let _ = world.instances_mut().destroy(child);
        }
    })
}

pub(crate) fn check_fields(kind: ComponentKind, init: &Table) -> mlua::Result<()> {
    for pair in init.pairs::<Value, Value>() {
        let (key, _) = pair?;
        let Value::String(key) = key else {
            return Err(runtime(format!(
                "{}'s fields are named ({} {{ Field = value }}), and one is keyed by a {}",
                kind.name(),
                kind.name(),
                key.type_name()
            )));
        };
        let key = key.to_str()?;
        if !field_names(kind).any(|name| name == &*key) {
            return Err(unknown_field(kind, &key));
        }
    }
    Ok(())
}

fn write_init(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    kind: ComponentKind,
    init: Option<Table>,
    primitive: bool,
) -> mlua::Result<Value> {
    let handle = builtin_value(lua, ctx, id, kind)?;
    if let (Some(init), Value::UserData(data)) = (&init, &handle)
        && !data.is::<LuaBuiltinHandle>()
    {
        use mlua::ObjectLike;
        for pair in init.pairs::<String, Value>() {
            let (key, value) = pair?;
            data.set(key, value)?;
        }
        return Ok(handle);
    }
    if let (Some(init), Value::UserData(data)) = (init, &handle) {
        let builtin = data.borrow::<LuaBuiltinHandle>()?;
        if let Ok(source) = init.get::<Value>("Source")
            && !source.is_nil()
            && !primitive
        {
            builtin.write("Source", source)?;
        }
        for pair in init.pairs::<String, Value>() {
            let (key, value) = pair?;
            if key == "Source" {
                continue;
            }
            builtin.write(&key, value)?;
        }
    }
    Ok(handle)
}

pub(crate) fn remove_builtin(ctx: &Ctx, id: InstanceId, kind: ComponentKind) -> mlua::Result<bool> {
    let mut world = ctx.world.borrow_mut();
    if !world.instances().has_builtin(id, kind) {
        return Ok(false);
    }
    world
        .remove_builtin(id, kind)
        .map(|_| true)
        .map_err(|error| runtime(format!("RemoveComponent({}): {error}", kind.name())))
}

pub(crate) fn install_globals(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    let globals = lua.globals();
    lua.set_app_data(BuiltinCtx(ctx.clone()));
    for kind in ComponentKind::ALL {
        globals.set(kind.name(), LuaBuiltinDef { kind })?;
    }
    let object = lua.create_table()?;
    for info in crate::instance::object::RECIPES
        .iter()
        .filter(|info| info.recipe.class() == crate::instance::ClassId::Object)
    {
        let ctx = ctx.clone();
        let (name, recipe) = (info.astra, info.recipe);
        object.set(
            name,
            lua.create_function(move |lua, options: Option<Table>| {
                if crate::phase::in_parallel() {
                    return Err(runtime(format!(
                        "Object.{name}() cannot run in the parallel phase: making an Object \
                         writes the DataModel, which the phase holds frozen. Build what you \
                         need in serial and hand it to the parallel code, or call \
                         task.synchronize() first."
                    )));
                }
                let options = match options {
                    Some(options) => options,
                    None => lua.create_table()?,
                };
                super::spec::construct(
                    lua,
                    &ctx,
                    &format!("Object.{name}"),
                    super::spec::Base::Recipe(recipe),
                    options,
                )
            })?,
        )?;
    }
    let new_ctx = ctx.clone();
    object.set(
        "new",
        lua.create_function(move |lua, options: Option<Table>| {
            if crate::phase::in_parallel() {
                return Err(runtime(
                    "Object.new cannot run in the parallel phase: making an Object writes the \
                     DataModel, which the phase holds frozen. Build what you need in serial and \
                     hand it to the parallel code, or call task.synchronize() first.",
                ));
            }
            let options = match options {
                Some(options) => options,
                None => lua.create_table()?,
            };
            super::spec::construct(
                lua,
                &new_ctx,
                "Object.new",
                super::spec::Base::Class(crate::instance::ClassId::Object),
                options,
            )
        })?,
    )?;
    globals.set("Object", object)?;
    Ok(())
}
