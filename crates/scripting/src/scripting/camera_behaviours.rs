use std::sync::Arc;

use mlua::{Function, Lua, Table, Value};

use crate::instance::InstanceId;
use crate::scripting::components::api::LuaComponentDef;
use crate::scripting::context::ScriptIdentity;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::script_identity::current_identity;
use crate::scripting::values::transform::LuaTransform;
use crate::world::{CameraShot, CameraStage};

#[derive(Clone)]
struct AstraBehaviour {
    name: Arc<str>,
    stage: CameraStage,
    update: Function,
    identity: Option<ScriptIdentity>,
}

#[derive(Default)]
struct AstraBehaviours(Vec<AstraBehaviour>);

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(AstraBehaviours::default());
    let behaviours = lua.create_table()?;
    behaviours.set(
        "Define",
        lua.create_function(|lua, (definition, behaviour): (Value, Table)| {
            let name: Arc<str> = match &definition {
                Value::UserData(data) => data
                    .borrow::<LuaComponentDef>()
                    .map_err(|_| mlua::Error::runtime("CameraBehaviours.Define: the behaviour is a component definition"))?
                    .name
                    .clone(),
                _ => return Err(mlua::Error::runtime("CameraBehaviours.Define: the behaviour is a component definition")),
            };
            for pair in behaviour.pairs::<Value, Value>() {
                let (key, _) = pair?;
                let known = matches!(&key, Value::String(k) if matches!(&k.as_bytes()[..], b"Stage" | b"Update"));
                if !known {
                    return Err(mlua::Error::runtime(format!(
                        "CameraBehaviours.Define: unknown field {key:?}; the fields are Stage and Update"
                    )));
                }
            }
            let stage = behaviour
                .get::<Option<String>>("Stage")?
                .as_deref()
                .and_then(CameraStage::from_name)
                .ok_or_else(|| {
                    mlua::Error::runtime("CameraBehaviours.Define: Stage is \"Position\", \"Aim\" or \"Extension\"")
                })?;
            let update = behaviour
                .get::<Function>("Update")
                .map_err(|_| mlua::Error::runtime("CameraBehaviours.Define: Update is a function"))?;
            let mut behaviours = lua
                .app_data_mut::<AstraBehaviours>()
                .ok_or_else(|| mlua::Error::runtime("CameraBehaviours is not installed"))?;
            behaviours.0.retain(|known| known.name != name);
            behaviours.0.push(AstraBehaviour {
                name,
                stage,
                update,
                identity: current_identity(lua),
            });
            Ok(())
        })?,
    )?;
    lua.globals().set("CameraBehaviours", behaviours)
}

impl ScriptHost {
    pub fn step_camera_behaviours(&self, dt: f32) {
        let behaviours: Vec<AstraBehaviour> = match self.lua.app_data_ref::<AstraBehaviours>() {
            Some(behaviours) if !behaviours.0.is_empty() => behaviours.0.clone(),
            _ => return,
        };
        for behaviour in behaviours {
            let rigs: Vec<(InstanceId, CameraShot)> = {
                let world = self.ctx.world.borrow();
                let Some(key) = world.instances().component_key(&behaviour.name) else {
                    continue;
                };
                world
                    .instances()
                    .component_instances(key)
                    .into_iter()
                    .filter(|&id| {
                        world
                            .object(id)
                            .and_then(|object| object.camera_rig())
                            .is_some_and(|rig| rig.enabled)
                    })
                    .filter_map(|id| Some((id, world.camera_rig_stage_shot(id, behaviour.stage)?)))
                    .collect()
            };
            for (rig, from) in rigs {
                match self.call_behaviour(&behaviour, rig, from, dt) {
                    Ok(shot) => self.ctx.world.borrow_mut().hand_camera_shot(
                        rig,
                        behaviour.stage,
                        from,
                        shot,
                    ),
                    Err(error) => self.push_error_log(format!(
                        "camera behaviour {} failed: {error}",
                        behaviour.name
                    )),
                }
            }
        }
    }

    fn call_behaviour(
        &self,
        behaviour: &AstraBehaviour,
        rig: InstanceId,
        from: CameraShot,
        dt: f32,
    ) -> mlua::Result<CameraShot> {
        let lua = &self.lua;
        let shot = lua.create_table()?;
        shot.raw_set(
            "Transform",
            LuaTransform {
                position: from.position,
                rotation: from.rotation,
                ..LuaTransform::IDENTITY
            },
        )?;
        shot.raw_set("FieldOfView", from.field_of_view)?;
        let object = instance_value(lua, &self.ctx, rig)?;
        self.ctx
            .with_identity(behaviour.identity.or(Some(self.identity)), || {
                behaviour.update.call::<()>((object, shot.clone(), dt))
            })?;
        let frame = shot
            .raw_get::<LuaTransform>("Transform")
            .map_err(|_| mlua::Error::runtime("Update left shot.Transform not a Transform"))?;
        let field_of_view = shot
            .raw_get::<f32>("FieldOfView")
            .map_err(|_| mlua::Error::runtime("Update left shot.FieldOfView not a number"))?;
        let shot = CameraShot {
            position: frame.position,
            rotation: frame.rotation,
            field_of_view,
        };
        if !(shot.position.is_finite()
            && shot.rotation.is_finite()
            && shot.field_of_view.is_finite())
        {
            return Err(mlua::Error::runtime("Update chose a non-finite shot"));
        }
        Ok(shot)
    }
}
