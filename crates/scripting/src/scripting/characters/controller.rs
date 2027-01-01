use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::host::runtime::loading;
use crate::scripting::instances::tree;
use crate::scripting::instances::tree::{instance_hub, instance_value};
use crate::scripting::instances::universal::InstanceHandle;
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::signals::LuaSignal;
use crate::scripting::view_members::{astra_view, astra_view_method};
use crate::world::ControllerStep;
use crate::world_api::{ControllerMut, ControllerRef};

pub(crate) struct LuaMovement {
    pub(crate) ctx: Ctx,
    pub(crate) id: InstanceId,
    pub(crate) stamp: u64,
}

impl InstanceHandle for LuaMovement {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        Ok(self.id)
    }
    fn handle_attached(&self, member: &str) -> mlua::Result<()> {
        crate::scripting::instances::universal::component_attached(
            &self.ctx,
            self.id,
            crate::instance::object::ComponentKind::Movement,
            self.stamp,
            member,
        )
    }
}

macro_rules! astra_controller {
    ($fields:ident, $read:ty, $write:ty; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            <$read>::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, this.id, concat!("Movement.", $name)),
            })
        });
    };
    ($fields:ident, $read:ty, $write:ty; $($rest:tt)*) => {
        astra_view!($fields, $read, $write; $($rest)*);
    };
}

impl UserData for LuaMovement {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        fields.add_field_method_get("Object", |lua, this| {
            instance_value(lua, &this.ctx, this.id)
        });
        fields.add_field_method_get("Kind", |_, _this| Ok("Movement"));
        fields.add_field_method_get("Changed", |_, this| {
            Ok(component_changed_signal(&this.ctx, this.id))
        });
        crate::world_api::movement_tuning!(
            astra_view,
            fields,
            ControllerRef<'_>,
            ControllerMut<'_>
        );
        crate::world_api::movement_body!(astra_view, fields, ControllerRef<'_>, ControllerMut<'_>);
        crate::world_api::movement_drive!(astra_view, fields, ControllerRef<'_>, ControllerMut<'_>);
        crate::world_api::movement_motion!(
            astra_view,
            fields,
            ControllerRef<'_>,
            ControllerMut<'_>
        );
        crate::world_api::movement_simulation!(
            astra_controller,
            fields,
            ControllerRef<'_>,
            ControllerMut<'_>
        );
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        methods.add_method("GetPropertyChangedSignal", |_, this, field: String| {
            Ok(component_property_signal(&this.ctx, this.id, field))
        });
        crate::world_api::movement_drive!(
            astra_view_method,
            methods,
            ControllerRef<'_>,
            ControllerMut<'_>
        );
        crate::world_api::movement_motion!(
            astra_view_method,
            methods,
            ControllerRef<'_>,
            ControllerMut<'_>
        );
        crate::world_api::movement_simulation!(
            astra_view_method,
            methods,
            ControllerRef<'_>,
            ControllerMut<'_>
        );
        crate::world_api::movement_simulation_queries!(
            astra_view_method,
            methods,
            ControllerRef<'_>,
            ControllerMut<'_>
        );
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(this
                .ctx
                .world
                .borrow()
                .node(this.id)
                .map_or_else(|| "Movement".to_owned(), |node| node.name.clone()))
        });
        methods.add_meta_function(
            MetaMethod::Eq,
            |_, (this, other): (mlua::AnyUserData, Value)| {
                let Value::UserData(other) = other else {
                    return Ok(false);
                };
                let id =
                    |value: &mlua::AnyUserData| value.borrow::<LuaMovement>().ok().map(|c| c.id);
                Ok(id(&this).is_some() && id(&this) == id(&other))
            },
        );
    }
}

pub(crate) fn fire_controller_state_changes(ctx: &Ctx, _steps: Vec<ControllerStep>) {
    let Some(lua) = ctx.prompt_lua() else {
        return;
    };
    ctx.dispatch_controller_events(&lua);
}

impl Ctx {
    pub(crate) fn dispatch_controller_events(&self, from: &mlua::Lua) {
        let goals: Vec<(InstanceId, u32, bool, String)> = {
            let world = self.world.borrow();
            world
                .controller_events()
                .since(self.controller_cursor.get())
                .filter_map(|event| match &event.kind {
                    crate::world::ControllerEventKind::GoalEnded {
                        id,
                        reached,
                        reason,
                    } => Some((event.controller, *id, *reached, reason.clone())),
                    _ => None,
                })
                .collect()
        };
        for (movement, id, reached, reason) in goals {
            fire_goal_ended(self, from, movement, id, reached, &reason);
        }
        let heard: Vec<(
            crate::scripting::signals::Hub,
            crate::world::ControllerEvent,
        )> = {
            let world = self.world.borrow();
            let log = world.controller_events();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.controller_cursor.get())
                .filter_map(|event| {
                    let name = match event.kind {
                        crate::world::ControllerEventKind::ModeChanged { .. } => {
                            "Movement.ModeChanged"
                        }
                        crate::world::ControllerEventKind::Corrected { .. } => "Movement.Corrected",
                        crate::world::ControllerEventKind::MoveEnded { .. } => "Movement.MoveEnded",
                        crate::world::ControllerEventKind::GoalEnded { .. } => "Movement.GoalEnded",
                    };
                    hubs.get(&(event.controller, name))
                        .map(|hub| (hub.clone(), event.clone()))
                })
                .collect();
            self.controller_cursor.set(log.end());
            heard
        };
        for (hub, event) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_controller_event {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
                ($event_ref:ident; $($rest:tt)*) => {};
            }
            let event_ref = &event;
            crate::world_api::movement_simulation!(decode_controller_event, event_ref);
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }
}

impl crate::scripting::values::AstraIn for crate::world_api::MovementIntent {
    type AstraIn = mlua::Table;

    fn from_astra_in(intent: mlua::Table, _: &Ctx) -> mlua::Result<Self> {
        for pair in intent.pairs::<Value, Value>() {
            let (key, _) = pair?;
            let known = matches!(&key, Value::String(name)
                if matches!(&name.as_bytes()[..], b"Move" | b"Jump" | b"Relative"));
            if !known {
                return Err(mlua::Error::runtime(format!(
                    "Intent: unknown field {key:?}; the fields are Move, Jump and Relative"
                )));
            }
        }
        let direction = intent
            .get::<Option<crate::scripting::values::spatial::LuaVec3>>("Move")
            .map_err(|_| mlua::Error::runtime("Intent.Move: expected a Vector3"))?
            .map_or(glam::Vec3::ZERO, |v| v.0);
        Ok(Self {
            direction,
            jump: intent.get::<Option<bool>>("Jump")?.unwrap_or(false),
            relative: intent.get::<Option<bool>>("Relative")?.unwrap_or(false),
        })
    }
}

impl crate::scripting::values::AstraOut for crate::world_api::MovementIntent {
    type Out = mlua::Table;

    fn to_astra_out(self, lua: &mlua::Lua, _: &Ctx) -> mlua::Result<mlua::Table> {
        let table = lua.create_table()?;
        table.set(
            "Move",
            crate::scripting::values::spatial::LuaVec3(self.direction),
        )?;
        table.set("Jump", self.jump)?;
        table.set("Relative", self.relative)?;
        Ok(table)
    }
}

impl crate::scripting::values::AstraIn for crate::world_api::LayeredMoveOptions {
    type AstraIn = mlua::Table;

    fn from_astra_in(options: mlua::Table, _: &Ctx) -> mlua::Result<Self> {
        for pair in options.pairs::<Value, Value>() {
            let (key, _) = pair?;
            let known = matches!(&key, Value::String(name)
                if matches!(&name.as_bytes()[..], b"Name" | b"Velocity" | b"Duration" | b"Mix" | b"Gravity" | b"Control"));
            if !known {
                return Err(mlua::Error::runtime(format!(
                    "AddMove: unknown option {key:?}; the options are Name, Velocity, \
                     Duration, Mix, Gravity and Control"
                )));
            }
        }
        let velocity = options
            .get::<crate::scripting::values::spatial::LuaVec3>("Velocity")
            .map_err(|_| mlua::Error::runtime("AddMove: Velocity is a Vector3"))?
            .0;
        let mix = match options.get::<Option<String>>("Mix")? {
            None => None,
            Some(name) => Some(crate::instance::MoveMix::from_name(&name).ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "AddMove: Mix is \"Override\" or \"Add\", not {name:?}"
                ))
            })?),
        };
        Ok(Self {
            name: options.get("Name")?,
            velocity,
            duration: options.get("Duration")?,
            mix,
            gravity: options.get("Gravity")?,
            control: options.get("Control")?,
        })
    }
}

impl crate::scripting::values::AstraIn for crate::world_api::MoveTarget {
    type AstraIn = Value;

    fn from_astra_in(value: Value, _: &Ctx) -> mlua::Result<Self> {
        if let Some(point) = crate::scripting::values::spatial::vec3_of(&value) {
            return Ok(Self::Point(point));
        }
        match tree::tree_instance_reference(value) {
            Ok(Some(id)) => Ok(Self::Object(id)),
            _ => Err(mlua::Error::runtime(
                "MoveTo: the target is a Vector3 or an Object",
            )),
        }
    }
}

impl crate::scripting::values::AstraIn for Option<crate::world_api::MoveToOptions> {
    type AstraIn = Option<mlua::Table>;

    fn from_astra_in(options: Option<mlua::Table>, _: &Ctx) -> mlua::Result<Self> {
        let Some(options) = options else {
            return Ok(None);
        };
        for pair in options.pairs::<Value, Value>() {
            let (key, _) = pair?;
            let known = matches!(&key, Value::String(k) if matches!(&k.as_bytes()[..], b"Tolerance" | b"Pathfind"));
            if !known {
                return Err(mlua::Error::runtime(format!(
                    "MoveTo: unknown option {key:?}; the options are Tolerance and Pathfind"
                )));
            }
        }
        Ok(Some(crate::world_api::MoveToOptions {
            tolerance: options.get("Tolerance")?,
            pathfind: options.get("Pathfind")?,
        }))
    }
}

#[cfg(feature = "navigation")]
impl crate::scripting::values::AstraIn for crate::world::paths::PathId {
    type AstraIn = mlua::AnyUserData;

    fn from_astra_in(path: mlua::AnyUserData, _: &Ctx) -> mlua::Result<Self> {
        path.borrow::<crate::scripting::services::types::LuaPath>()
            .map(|path| path.id)
            .map_err(|_| mlua::Error::runtime("Follow: the path is a Path (Navigation:CreatePath)"))
    }
}

#[cfg(not(feature = "navigation"))]
impl crate::scripting::values::AstraIn for crate::world::paths::PathId {
    type AstraIn = Value;

    fn from_astra_in(_: Value, _: &Ctx) -> mlua::Result<Self> {
        Err(mlua::Error::runtime("Follow: this build has no navigation"))
    }
}

pub(crate) struct LuaMovementGoal {
    ctx: Ctx,
    goal: crate::world_api::MovementGoal,
}

const GOAL_SIGNALS: &str = "asterune_movement_goal_signals";

fn goal_key(goal: crate::world_api::MovementGoal) -> String {
    format!("{:?}:{}", goal.movement, goal.id)
}

fn goal_signals(
    lua: &mlua::Lua,
    goal: crate::world_api::MovementGoal,
) -> mlua::Result<mlua::Table> {
    let all: mlua::Table = match lua.named_registry_value::<Value>(GOAL_SIGNALS)? {
        Value::Table(all) => all,
        _ => {
            let all = lua.create_table()?;
            lua.set_named_registry_value(GOAL_SIGNALS, &all)?;
            all
        }
    };
    let key = goal_key(goal);
    if let Value::Table(signals) = all.raw_get::<Value>(key.as_str())? {
        return Ok(signals);
    }
    let signals = lua.create_table()?;
    signals.raw_set(
        "Reached",
        crate::scripting::signals::signal(crate::scripting::signals::hub()),
    )?;
    signals.raw_set(
        "Failed",
        crate::scripting::signals::signal(crate::scripting::signals::hub()),
    )?;
    all.raw_set(key.as_str(), &signals)?;
    Ok(signals)
}

fn fire_goal_ended(
    ctx: &Ctx,
    lua: &mlua::Lua,
    movement: InstanceId,
    id: u32,
    reached: bool,
    reason: &str,
) {
    let goal = crate::world_api::MovementGoal { movement, id };
    let Ok(Value::Table(all)) = lua.named_registry_value::<Value>(GOAL_SIGNALS) else {
        return;
    };
    let key = goal_key(goal);
    let Ok(Value::Table(signals)) = all.raw_get::<Value>(key.as_str()) else {
        return;
    };
    let _ = all.raw_set(key.as_str(), Value::Nil);
    let name = if reached { "Reached" } else { "Failed" };
    let Ok(signal) = signals.raw_get::<mlua::AnyUserData>(name) else {
        return;
    };
    let Some(hub) = crate::scripting::signals::hub_of(&signal) else {
        return;
    };
    let args = if reached {
        Vec::new()
    } else {
        lua.create_string(reason)
            .map(|s| vec![Value::String(s)])
            .unwrap_or_default()
    };
    ctx.fire_from(lua, &hub, &args);
}

impl UserData for LuaMovementGoal {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "MovementGoal");
        fields.add_field_method_get("Id", |_, this| Ok(this.goal.id));
        fields.add_field_method_get("Active", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .movement_goal(this.goal.movement)
                .is_some_and(|goal| goal.id == this.goal.id))
        });
        fields.add_field_method_get("Reached", |lua, this| {
            goal_signals(lua, this.goal)?.raw_get::<Value>("Reached")
        });
        fields.add_field_method_get("Failed", |lua, this| {
            goal_signals(lua, this.goal)?.raw_get::<Value>("Failed")
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Cancel", |_, this, ()| {
            Ok(this
                .ctx
                .world
                .borrow_mut()
                .cancel_movement_goal(this.goal.movement, this.goal.id))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("MovementGoal {}", this.goal.id))
        });
    }
}

impl crate::scripting::values::AstraOut for crate::world_api::MovementGoal {
    type Out = LuaMovementGoal;

    fn to_astra_out(self, lua: &mlua::Lua, ctx: &Ctx) -> mlua::Result<LuaMovementGoal> {
        goal_signals(lua, self)?;
        Ok(LuaMovementGoal {
            ctx: ctx.clone(),
            goal: self,
        })
    }
}

impl crate::scripting::values::AstraIn for Option<asterune_game_protocol::RemoteValue> {
    type AstraIn = Value;

    fn from_astra_in(value: Value, _: &Ctx) -> mlua::Result<Self> {
        if value.is_nil() {
            Ok(None)
        } else {
            tree::remote_value(value, 0).map(Some)
        }
    }
}

impl crate::scripting::values::AstraOut for Option<asterune_game_protocol::RemoteValue> {
    type Out = Value;

    fn to_astra_out(self, lua: &mlua::Lua, ctx: &Ctx) -> mlua::Result<Value> {
        match self {
            Some(value) => loading::protocol_value_to_lua(lua, ctx, &value),
            None => Ok(Value::Nil),
        }
    }
}

pub(crate) fn component_changed_signal(
    ctx: &crate::scripting::context::Ctx,
    id: crate::instance::InstanceId,
) -> crate::scripting::signals::LuaSignal {
    crate::scripting::signals::LuaSignal {
        hub: crate::scripting::instances::tree::instance_hub(ctx, id, "Changed"),
    }
}

pub(crate) fn component_property_signal(
    ctx: &crate::scripting::context::Ctx,
    id: crate::instance::InstanceId,
    field: String,
) -> crate::scripting::signals::LuaSignal {
    crate::scripting::signals::LuaSignal {
        hub: crate::scripting::instances::universal::keyed_instance_hub(
            ctx,
            id,
            crate::scripting::context::KeyedSignal::Property,
            field,
        ),
    }
}
