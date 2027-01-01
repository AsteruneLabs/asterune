use std::collections::HashSet;
use std::sync::Arc;

use glam::Vec3;
use mlua::{Function, Lua, Table, Value};

use crate::instance::InstanceId;
use crate::scripting::components::api::LuaComponentDef;
use crate::scripting::context::ScriptIdentity;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::script_identity::current_identity;
use crate::scripting::values::spatial::LuaVec3;

#[derive(Clone)]
struct AstraMode {
    name: Arc<str>,
    priority: i32,
    active: Function,
    step: Function,
    identity: Option<ScriptIdentity>,
}

#[derive(Default)]
struct AstraModes(Vec<AstraMode>);

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(AstraModes::default());
    let modes = lua.create_table()?;
    modes.set(
        "Define",
        lua.create_function(|lua, (definition, mode): (Value, Table)| {
            let name: Arc<str> = match &definition {
                Value::UserData(data) => data
                    .borrow::<LuaComponentDef>()
                    .map_err(|_| mlua::Error::runtime("MovementModes.Define: the mode is a component definition"))?
                    .name
                    .clone(),
                _ => return Err(mlua::Error::runtime("MovementModes.Define: the mode is a component definition")),
            };
            for pair in mode.pairs::<Value, Value>() {
                let (key, _) = pair?;
                let known = matches!(&key, Value::String(k) if matches!(&k.as_bytes()[..], b"Priority" | b"Active" | b"Step"));
                if !known {
                    return Err(mlua::Error::runtime(format!(
                        "MovementModes.Define: unknown field {key:?}; the fields are Priority, Active and Step"
                    )));
                }
            }
            let function = |field: &str| {
                mode.get::<Function>(field).map_err(|_| {
                    mlua::Error::runtime(format!("MovementModes.Define: {field} is a function"))
                })
            };
            let defined = AstraMode {
                name: name.clone(),
                priority: mode.get::<Option<i32>>("Priority")?.unwrap_or(0),
                active: function("Active")?,
                step: function("Step")?,
                identity: current_identity(lua),
            };
            let mut modes = lua
                .app_data_mut::<AstraModes>()
                .ok_or_else(|| mlua::Error::runtime("MovementModes is not installed"))?;
            modes.0.retain(|known| known.name != name);
            modes.0.push(defined);
            modes.0.sort_by_key(|mode| std::cmp::Reverse(mode.priority));
            Ok(())
        })?,
    )?;
    lua.globals().set("MovementModes", modes)
}

struct Candidate {
    id: InstanceId,
    position: Vec3,
    velocity: Vec3,
    up: Vec3,
    grounded: bool,
    gravity: f32,
    mode: String,
    intent: crate::world_api::MovementIntent,
    root_motion: Option<Vec3>,
}

impl ScriptHost {
    pub fn step_movement_modes(&self, dt: f32) {
        let modes: Vec<AstraMode> = match self.lua.app_data_ref::<AstraModes>() {
            Some(modes) if !modes.0.is_empty() => modes.0.clone(),
            _ => return,
        };
        let mut claimed = HashSet::new();
        for mode in modes {
            let candidates: Vec<Candidate> = {
                let world = self.ctx.world.borrow();
                let Some(key) = world.instances().component_key(&mode.name) else {
                    continue;
                };
                world
                    .instances()
                    .component_instances(key)
                    .into_iter()
                    .filter(|id| !claimed.contains(id) && world.movement_in(*id).is_some())
                    .filter_map(|id| {
                        let motor = world.controller_motion(id)?;
                        let intent = crate::world_api::ControllerRef::of(&world, id)
                            .ok()?
                            .intent();
                        Some(Candidate {
                            id,
                            position: motor.position,
                            velocity: motor.velocity,
                            up: motor.up,
                            grounded: motor.grounded,
                            gravity: world.gravity_at(motor.position).length(),
                            mode: world.movement_mode(id).into_owned(),
                            intent,
                            root_motion: world
                                .root_motion_velocity(id)
                                .map(|v| motor.orientation() * v),
                        })
                    })
                    .collect()
            };
            for candidate in candidates {
                match self.call_mode(&mode, &candidate, dt) {
                    Ok(Some(velocity)) => {
                        claimed.insert(candidate.id);
                        self.ctx.world.borrow_mut().set_custom_move(
                            candidate.id,
                            mode.name.clone(),
                            velocity,
                        );
                    }
                    Ok(None) => {}
                    Err(error) => {
                        self.push_error_log(format!("movement mode {} failed: {error}", mode.name));
                    }
                }
            }
        }
    }

    fn call_mode(
        &self,
        mode: &AstraMode,
        candidate: &Candidate,
        dt: f32,
    ) -> mlua::Result<Option<Vec3>> {
        let lua = &self.lua;
        let state = lua.create_table()?;
        state.raw_set("Object", instance_value(lua, &self.ctx, candidate.id)?)?;
        state.raw_set("Position", LuaVec3(candidate.position))?;
        state.raw_set("Velocity", LuaVec3(candidate.velocity))?;
        state.raw_set("Up", LuaVec3(candidate.up))?;
        state.raw_set("Grounded", candidate.grounded)?;
        state.raw_set("Gravity", candidate.gravity)?;
        state.raw_set("Mode", candidate.mode.as_str())?;
        if let Some(root_motion) = candidate.root_motion {
            state.raw_set("RootMotion", LuaVec3(root_motion))?;
        }
        let intent = lua.create_table()?;
        intent.raw_set("Move", LuaVec3(candidate.intent.direction))?;
        intent.raw_set("Jump", candidate.intent.jump)?;
        intent.raw_set("Relative", candidate.intent.relative)?;
        let identity = mode.identity.or(Some(self.identity));
        let active = self.ctx.with_identity(identity, || {
            mode.active.call::<bool>((state.clone(), intent.clone()))
        })?;
        if !active {
            return Ok(None);
        }
        self.ctx.with_identity(identity, || {
            mode.step.call::<()>((state.clone(), intent, dt))
        })?;
        let velocity = state
            .raw_get::<LuaVec3>("Velocity")
            .map_err(|_| mlua::Error::runtime("Step left state.Velocity not a Vector3"))?
            .0;
        if !velocity.is_finite() {
            return Err(mlua::Error::runtime("Step chose a non-finite velocity"));
        }
        Ok(Some(velocity))
    }
}
