use mlua::{Function, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::enums::PATH_WAYPOINT_ACTIONS;
use crate::scripting::ScriptHost;
use crate::scripting::context::Ctx;
use crate::scripting::services::pathfinding;
use crate::scripting::services::pathfinding::path_status_item;
use crate::scripting::services::types::{LuaPath, LuaPathRequest, PathRelease};
use crate::scripting::signals::{LuaSignal, new_hub};
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::misc::LuaPathWaypoint;
use crate::scripting::values::spatial::LuaVec3;
use crate::world::navigation;
use crate::world::navigation::NavAction;
use crate::world::paths::{PathHandle, PathRequestId, PathRequestStatus};

fn finite(name: &str, value: LuaVec3) -> mlua::Result<glam::Vec3> {
    if !value.0.is_finite() {
        return Err(mlua::Error::runtime(format!(
            "{name} must be a finite Vector3"
        )));
    }
    Ok(value.0)
}

fn action_item(action: NavAction) -> LuaEnumItem {
    let value = action as u32;
    let name = PATH_WAYPOINT_ACTIONS
        .iter()
        .find(|(_, candidate)| *candidate == value)
        .map_or("Walk", |(name, _)| name);
    LuaEnumItem {
        enum_type: "PathWaypointAction",
        name,
        value,
    }
}

fn request_handle(ctx: &Ctx, lua: &Lua, id: PathRequestId) -> LuaPathRequest {
    pathfinding::dispatch(ctx, lua);
    let completed = new_hub();
    ctx.path_signals
        .borrow_mut()
        .requests
        .insert(id, completed.clone());
    LuaPathRequest {
        ctx: ctx.clone(),
        id,
        completed,
        _release: PathRelease {
            queue: ctx.world.borrow().path_release_queue(),
            handle: PathHandle::Request(id),
        },
    }
}

fn compute(
    lua: &Lua,
    path: mlua::AnyUserData,
    start: LuaVec3,
    finish: LuaVec3,
) -> mlua::Result<(Ctx, LuaPathRequest)> {
    let (ctx, id) = {
        let path = path.borrow::<LuaPath>()?;
        (path.ctx.clone(), path.id)
    };
    let start = finite("start", start)?;
    let finish = finite("finish", finish)?;
    let request = ctx
        .world
        .borrow_mut()
        .compute_path(id, start, finish)
        .ok_or_else(|| mlua::Error::runtime("the path is gone"))?;
    let request = request_handle(&ctx, lua, request);
    Ok((ctx, request))
}

pub(crate) fn install_path_functions(lua: &Lua) -> mlua::Result<()> {
    let compute_async = lua.create_function(
        |lua, (path, start, finish): (mlua::AnyUserData, LuaVec3, LuaVec3)| {
            let (ctx, request) = compute(lua, path, start, finish)?;
            pathfinding::wait_briefly(&ctx, lua, request.id);
            Ok(request)
        },
    )?;
    lua.set_named_registry_value(
        "asterune_path_compute",
        lua.create_function(
            |lua, (path, start, finish): (mlua::AnyUserData, LuaVec3, LuaVec3)| {
                compute(lua, path, start, finish).map(|(_, request)| request)
            },
        )?,
    )?;
    let replan =
        lua.create_function(|lua, (path, from): (mlua::AnyUserData, Option<LuaVec3>)| {
            let (ctx, id) = {
                let path = path.borrow::<LuaPath>()?;
                (path.ctx.clone(), path.id)
            };
            let from = from.map(|from| finite("from", from)).transpose()?;
            let request = ctx.world.borrow_mut().replan_path(id, from);
            Ok(request.map(|request| request_handle(&ctx, lua, request)))
        })?;
    lua.set_named_registry_value("asterune_path_replan", replan)?;
    let template = r#"
        local compute = ...
        local function wait(request)
            if request.Status.Name == "Pending" then
                request.Completed:Wait()
            end
            return request.Result
        end
        return function(path, start, finish)
            wait(compute(path, start, finish))
        end, wait
    "#;
    let (compute_async, wait): (Function, Function) = lua
        .load(template)
        .set_name("=path_compute")
        .into_function()?
        .call(compute_async)?;
    lua.set_named_registry_value("asterune_path_compute_async", compute_async)?;
    lua.set_named_registry_value("asterune_path_request_wait", wait)?;
    Ok(())
}

impl LuaPath {
    fn read<T>(&self, read: impl FnOnce(&crate::world::paths::Path) -> T) -> mlua::Result<T> {
        let world = self.ctx.world.borrow();
        let path = world
            .path(self.id)
            .ok_or_else(|| mlua::Error::runtime("the path is gone"))?;
        Ok(read(path))
    }
}

impl UserData for LuaPath {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Path");
        fields.add_field_method_get("Status", |lua, this| {
            let status = this.read(|path| path.status)?;
            path_status_item(lua, Some(status))
        });
        fields.add_field_method_get("AutoReplan", |_, this| this.read(|path| path.auto_replan));
        fields.add_field_method_set("AutoReplan", |_, this, on: bool| {
            this.ctx
                .world
                .borrow_mut()
                .set_path_auto_replan(this.id, on);
            Ok(())
        });
        fields.add_field_method_get("Progress", |_, this| this.read(|path| path.progress as i64));
        fields.add_field_method_set("Progress", |_, this, index: i64| {
            let progress = usize::try_from(index.max(1)).unwrap_or(usize::MAX);
            this.ctx
                .world
                .borrow_mut()
                .set_path_progress(this.id, progress);
            Ok(())
        });
        fields.add_field_method_get("Blocked", |_, this| {
            this.ctx.world.borrow_mut().watch_path_blocking(this.id);
            Ok(LuaSignal {
                hub: this.hubs.blocked.clone(),
            })
        });
        fields.add_field_method_get("Unblocked", |_, this| {
            this.ctx.world.borrow_mut().watch_path_blocking(this.id);
            Ok(LuaSignal {
                hub: this.hubs.unblocked.clone(),
            })
        });
        fields.add_field_method_get("Replanned", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.replanned.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("GetWaypoints", |lua, this, ()| {
            let result = lua.create_table()?;
            let waypoints = this.read(|path| path.waypoints.clone())?;
            for waypoint in waypoints {
                result.push(LuaPathWaypoint {
                    position: waypoint.position,
                    action: action_item(waypoint.action),
                    label: waypoint.label,
                })?;
            }
            Ok(result)
        });
        methods.add_method("GetCurvePoints", |lua, this, ()| {
            let waypoints = this.read(|path| path.waypoints.clone())?;
            let mut points: Vec<asterune_geometry::CurvePoint> =
                Vec::with_capacity(waypoints.len());
            for waypoint in waypoints {
                if points
                    .last()
                    .is_none_or(|last| last.position.distance(waypoint.position) > 1e-3)
                {
                    points.push(asterune_geometry::CurvePoint::at(waypoint.position));
                }
            }
            let list = lua.create_table_with_capacity(points.len(), 0)?;
            for point in points {
                let entry = lua.create_table()?;
                entry.raw_set("Position", LuaVec3(point.position))?;
                entry.raw_set("HandleIn", LuaVec3(point.handle_in))?;
                entry.raw_set("HandleOut", LuaVec3(point.handle_out))?;
                entry.raw_set("Roll", point.roll)?;
                entry.raw_set("Scale", point.scale)?;
                entry.raw_set("Data", point.data)?;
                list.push(entry)?;
            }
            Ok(list)
        });
        methods.add_method("CheckOcclusionAsync", |_, this, start: i64| {
            let world = this.ctx.world.borrow();
            let snapshot = world.navigation_snapshot(false);
            let path = world
                .path(this.id)
                .ok_or_else(|| mlua::Error::runtime("the path is gone"))?;
            let from = (start.max(1) - 1) as usize;
            Ok(
                navigation::first_blocked(&snapshot, &path.agent, &path.waypoints, from)
                    .map_or(-1, |index| index as i64),
            )
        });
        methods.add_meta_method(MetaMethod::Index, |lua, _, key: String| {
            match key.as_str() {
                "Compute" => lua.named_registry_value::<Value>("asterune_path_compute"),
                "Replan" => lua.named_registry_value::<Value>("asterune_path_replan"),
                "ComputeAsync" => lua.named_registry_value::<Value>("asterune_path_compute_async"),
                _ => Err(mlua::Error::runtime(format!(
                    "{key} is not a valid member of Path"
                ))),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("Path"));
    }
}

impl LuaPathRequest {
    fn status(
        &self,
    ) -> (
        PathRequestStatus,
        Option<crate::world::navigation::NavStatus>,
    ) {
        let world = self.ctx.world.borrow();
        world
            .path_request(self.id)
            .map_or((PathRequestStatus::Cancelled, None), |request| {
                (request.status, request.result)
            })
    }
}

impl UserData for LuaPathRequest {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "PathRequest");
        fields.add_field_method_get("Status", |_, this| {
            let status = this.status().0;
            Ok(LuaEnumItem {
                enum_type: "PathRequestStatus",
                name: status.name(),
                value: status as u32,
            })
        });
        fields.add_field_method_get("Result", |lua, this| path_status_item(lua, this.status().1));
        fields.add_field_method_get("Completed", |_, this| {
            Ok(LuaSignal {
                hub: this.completed.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Cancel", |lua, this, ()| {
            if this.ctx.world.borrow_mut().cancel_path_request(this.id) {
                pathfinding::dispatch(&this.ctx, lua);
            }
            Ok(())
        });
        methods.add_meta_method(MetaMethod::Index, |lua, _, key: String| {
            match key.as_str() {
                "Wait" => lua.named_registry_value::<Value>("asterune_path_request_wait"),
                _ => Err(mlua::Error::runtime(format!(
                    "{key} is not a valid member of PathRequest"
                ))),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("PathRequest ({})", this.status().0.name()))
        });
    }
}

impl ScriptHost {
    pub fn finish_navigation(&self) {
        pathfinding::settle(&self.ctx, &self.lua);
    }

    pub fn navigation_requests_running(&self) -> usize {
        pathfinding::running(&self.ctx)
    }
}
