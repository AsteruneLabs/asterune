use mlua::Value;

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::signals::Hub;

#[derive(Clone)]
pub(crate) struct LuaTween {
    pub(super) ctx: Ctx,
    pub(super) id: crate::world::tweens::TweenId,
    pub(super) target: InstanceId,
    pub(super) properties: Vec<(String, Value)>,
    pub(super) completed: Hub,
    pub(super) _lease: std::sync::Arc<TweenLease>,
}

pub(crate) struct TweenLease {
    pub(super) id: crate::world::tweens::TweenId,
    pub(super) queue: std::sync::Arc<std::sync::Mutex<Vec<crate::world::tweens::TweenId>>>,
}

impl Drop for TweenLease {
    fn drop(&mut self) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(self.id);
    }
}

#[cfg(feature = "navigation")]
pub(crate) struct LuaPath {
    pub(crate) ctx: Ctx,
    pub(crate) id: crate::world::paths::PathId,
    pub(crate) hubs: crate::scripting::services::pathfinding::PathHubs,
    pub(crate) _release: PathRelease,
}

#[cfg(feature = "navigation")]
pub(crate) struct PathRelease {
    pub(crate) queue: std::sync::Arc<std::sync::Mutex<Vec<crate::world::paths::PathHandle>>>,
    pub(crate) handle: crate::world::paths::PathHandle,
}

#[cfg(feature = "navigation")]
impl Drop for PathRelease {
    fn drop(&mut self) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(self.handle);
    }
}

#[cfg(feature = "navigation")]
pub(crate) struct LuaPathRequest {
    pub(crate) ctx: Ctx,
    pub(crate) id: crate::world::paths::PathRequestId,
    pub(crate) completed: Hub,
    pub(crate) _release: PathRelease,
}

pub(crate) struct LuaStore {
    pub(super) ctx: Ctx,
    pub(super) name: String,
    pub(super) scope: String,
}
