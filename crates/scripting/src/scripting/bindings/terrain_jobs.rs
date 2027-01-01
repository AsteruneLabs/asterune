use std::collections::HashMap;

use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting::context::Ctx;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::scripting::values::identity::LuaEnumItem;
use crate::world::terrain_jobs::{TerrainJob, TerrainJobHandle, TerrainJobId, TerrainJobStatus};

fn status_item(status: TerrainJobStatus) -> LuaEnumItem {
    let (name, value) = status.enum_item();
    LuaEnumItem {
        enum_type: "TerrainJobStatus",
        name,
        value,
    }
}

pub(crate) type TerrainJobSignals = HashMap<TerrainJobId, Hub>;

#[cfg_attr(not(feature = "terrain"), allow(dead_code))]
pub(crate) fn held_handle(ctx: &Ctx, held: TerrainJobHandle) -> LuaTerrainJob {
    let completed = new_hub();
    let id = held.id();
    ctx.terrain_job_signals
        .borrow_mut()
        .insert(id, completed.clone());
    LuaTerrainJob {
        ctx: ctx.clone(),
        id,
        completed,
        _release: held,
    }
}

fn dispatch(ctx: &Ctx, lua: &Lua) {
    let events: Vec<crate::world::terrain_jobs::TerrainJobEvent> = {
        let world = ctx.world.borrow();
        let log = world.terrain_job_events();
        let events = log.since(ctx.terrain_job_cursor.get()).copied().collect();
        ctx.terrain_job_cursor.set(log.end());
        events
    };
    for event in events {
        let hub = ctx.terrain_job_signals.borrow_mut().remove(&event.job);
        if let (Some(hub), Ok(item)) =
            (hub, mlua::IntoLua::into_lua(status_item(event.status), lua))
        {
            ctx.fire_from(lua, &hub, &[item]);
        }
    }
}

pub(crate) fn poll(ctx: &Ctx, lua: &Lua) {
    {
        let mut world = ctx.world.borrow_mut();
        world.step_terrain_jobs();
    }
    dispatch(ctx, lua);
}

pub(crate) fn settle(ctx: &Ctx, lua: &Lua) {
    ctx.world.borrow_mut().settle_terrain_jobs();
    dispatch(ctx, lua);
}

pub(crate) struct LuaTerrainJob {
    pub(crate) ctx: Ctx,
    pub(crate) id: TerrainJobId,
    completed: Hub,
    _release: TerrainJobHandle,
}

impl LuaTerrainJob {
    fn read<T>(&self, read: impl FnOnce(&TerrainJob) -> T) -> mlua::Result<T> {
        let world = self.ctx.world.borrow();
        let job = world
            .terrain_job(self.id)
            .ok_or_else(|| mlua::Error::runtime("the terrain job is gone"))?;
        Ok(read(job))
    }
}

impl UserData for LuaTerrainJob {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "TerrainJob");
        fields.add_field_method_get("Status", |_, this| this.read(|job| status_item(job.status)));
        fields.add_field_method_get("Progress", |_, this| this.read(TerrainJob::progress));
        fields.add_field_method_get("Completed", |_, this| {
            Ok(LuaSignal {
                hub: this.completed.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Cancel", |lua, this, ()| {
            if this.ctx.world.borrow_mut().cancel_terrain_job(this.id) {
                dispatch(&this.ctx, lua);
            }
            Ok(())
        });
        methods.add_meta_method(MetaMethod::Index, |lua, _, key: String| {
            match key.as_str() {
                "Wait" => lua.named_registry_value::<Value>("asterune_terrain_job_wait"),
                _ => Err(mlua::Error::runtime(format!(
                    "{key} is not a valid member of TerrainJob"
                ))),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            let status = this.read(|job| job.status)?;
            Ok(format!("TerrainJob ({})", status.enum_item().0))
        });
    }
}

pub(crate) fn install_terrain_job_wait(lua: &Lua) -> mlua::Result<()> {
    let wait: mlua::Function = lua
        .load(
            r#"return function(job)
                if job.Status.Name == "Running" then
                    job.Completed:Wait()
                end
                return job.Status
            end"#,
        )
        .set_name("=terrain_job_wait")
        .eval()?;
    lua.set_named_registry_value("asterune_terrain_job_wait", wait)
}

impl crate::scripting::host::setup::ScriptHost {
    pub fn finish_terrain_jobs(&self) {
        settle(&self.ctx, &self.lua);
    }
}
