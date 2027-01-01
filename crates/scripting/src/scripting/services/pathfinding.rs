use std::collections::HashMap;

use mlua::{Lua, Value};

use crate::enums::PATH_STATUSES;
use crate::scripting::context::Ctx;
use crate::scripting::signals::{Hub, new_hub};
use crate::scripting::values::identity::LuaEnumItem;
use crate::world::navigation::{NavAgent, NavStatus};
use crate::world::paths::{PathEventKind, PathId, PathRequestId};

impl crate::scripting::values::AstraIn for Option<NavAgent> {
    type AstraIn = Option<mlua::Table>;

    fn from_astra_in(table: Option<mlua::Table>, _: &Ctx) -> mlua::Result<Self> {
        let Some(table) = table else {
            return Ok(None);
        };
        let mut agent = NavAgent::default();
        for (name, slot) in [
            ("AgentRadius", &mut agent.radius),
            ("AgentHeight", &mut agent.height),
            ("AgentStepHeight", &mut agent.step_height),
            ("AgentJumpHeight", &mut agent.jump_height),
            ("AgentMaxDropHeight", &mut agent.drop_height),
            ("AgentMaxSlope", &mut agent.max_slope),
        ] {
            if let Some(value) = table.get::<Option<f32>>(name)? {
                *slot = value;
            }
        }
        if let Some(can_jump) = table.get::<Option<bool>>("AgentCanJump")? {
            agent.can_jump = can_jump;
        }
        if let Some(can_climb) = table.get::<Option<bool>>("AgentCanClimb")? {
            agent.can_climb = can_climb;
        }
        agent.spacing = table.get::<Option<f32>>("WaypointSpacing")?;
        if let Some(costs) = table.get::<Option<mlua::Table>>("Costs")? {
            for pair in costs.pairs::<String, f32>() {
                let (label, cost) = pair?;
                agent.costs.insert(label, cost);
            }
        }
        Ok(Some(agent))
    }
}

impl crate::scripting::values::AstraOut for crate::world::paths::PathId {
    type Out = crate::scripting::services::types::LuaPath;

    fn to_astra_out(self, _: &mlua::Lua, ctx: &Ctx) -> mlua::Result<Self::Out> {
        let queue = ctx.world.borrow().path_release_queue();
        let hubs = PathHubs::new();
        ctx.path_signals
            .borrow_mut()
            .paths
            .insert(self, hubs.clone());
        Ok(crate::scripting::services::types::LuaPath {
            ctx: ctx.clone(),
            id: self,
            hubs,
            _release: crate::scripting::services::types::PathRelease {
                queue,
                handle: crate::world::paths::PathHandle::Path(self),
            },
        })
    }
}

#[derive(Clone)]
pub(crate) struct PathHubs {
    pub(crate) blocked: Hub,
    pub(crate) unblocked: Hub,
    pub(crate) replanned: Hub,
}

impl PathHubs {
    pub(crate) fn new() -> Self {
        Self {
            blocked: new_hub(),
            unblocked: new_hub(),
            replanned: new_hub(),
        }
    }
}

#[derive(Default)]
pub(crate) struct PathSignals {
    pub(crate) paths: HashMap<PathId, PathHubs>,
    pub(crate) requests: HashMap<PathRequestId, Hub>,
}

pub(crate) fn path_status_item(lua: &Lua, status: Option<NavStatus>) -> mlua::Result<Value> {
    let name = status.map_or("NoPath", NavStatus::name);
    let value = PATH_STATUSES
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map_or(5, |(_, value)| *value);
    mlua::IntoLua::into_lua(
        LuaEnumItem {
            enum_type: "PathStatus",
            name,
            value,
        },
        lua,
    )
}

pub(crate) fn poll(ctx: &Ctx, lua: &Lua, dt: f32) {
    {
        let mut world = ctx.world.borrow_mut();
        if world.path_count() == 0 && world.running_path_searches() == 0 {
            return;
        }
        world.step_paths(dt);
    }
    dispatch(ctx, lua);
}

pub(crate) fn dispatch(ctx: &Ctx, lua: &Lua) {
    let events: Vec<crate::world::paths::PathEvent> = {
        let world = ctx.world.borrow();
        let log = world.path_events();
        let events = log.since(ctx.path_cursor.get()).copied().collect();
        ctx.path_cursor.set(log.end());
        events
    };
    for event in events {
        match event.kind {
            PathEventKind::Completed {
                request,
                status,
                replanned,
            } => {
                let Ok(item) = path_status_item(lua, Some(status)) else {
                    continue;
                };
                let hub = ctx.path_signals.borrow_mut().requests.remove(&request);
                if let Some(hub) = hub {
                    ctx.fire_from(lua, &hub, std::slice::from_ref(&item));
                }
                if let Some(replanned) = replanned {
                    let hub = path_hubs(ctx, event.path).map(|hubs| hubs.replanned);
                    if let Some(hub) = hub {
                        ctx.fire_from(lua, &hub, &[item, Value::Boolean(replanned)]);
                    }
                }
            }
            PathEventKind::Cancelled { request } => {
                let hub = ctx.path_signals.borrow_mut().requests.remove(&request);
                if let (Some(hub), Ok(item)) = (hub, path_status_item(lua, None)) {
                    ctx.fire_from(lua, &hub, &[item]);
                }
            }
            PathEventKind::Blocked(index) => {
                if let Some(hubs) = path_hubs(ctx, event.path) {
                    ctx.fire_from(lua, &hubs.blocked, &[Value::Integer(index as i32)]);
                }
            }
            PathEventKind::Unblocked(index) => {
                if let Some(hubs) = path_hubs(ctx, event.path) {
                    ctx.fire_from(lua, &hubs.unblocked, &[Value::Integer(index as i32)]);
                }
            }
        }
    }
    let world = ctx.world.borrow();
    let mut signals = ctx.path_signals.borrow_mut();
    if !signals.paths.is_empty() {
        signals.paths.retain(|id, _| world.path(*id).is_some());
    }
}

fn path_hubs(ctx: &Ctx, path: PathId) -> Option<PathHubs> {
    ctx.path_signals.borrow().paths.get(&path).cloned()
}

pub(crate) fn wait_briefly(ctx: &Ctx, lua: &Lua, request: PathRequestId) {
    let arrived = ctx.world.borrow_mut().wait_for_path_request(request);
    if arrived {
        poll(ctx, lua, 0.0);
    }
}

pub(crate) fn settle(ctx: &Ctx, lua: &Lua) {
    for _ in 0..64 {
        if !ctx.world.borrow_mut().settle_paths() {
            return;
        }
        dispatch(ctx, lua);
    }
}

pub(crate) fn running(ctx: &Ctx) -> usize {
    ctx.world.borrow().running_path_searches()
}
