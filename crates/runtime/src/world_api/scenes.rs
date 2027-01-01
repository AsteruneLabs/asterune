use glam::{Quat, Vec3};

use super::{Handle, Instance, WorldEdit, WorldError, WorldRead};
pub use crate::scene::live::{
    LoadOptions, LoadedScene, SceneEvent, SceneEventKind, SceneHandle, SceneState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SceneRef(&'static str);

impl SceneRef {
    pub const fn new(key: &'static str) -> Self {
        Self(key)
    }

    pub const fn key(self) -> &'static str {
        self.0
    }
}

impl AsRef<str> for SceneRef {
    fn as_ref(&self) -> &str {
        self.0
    }
}

fn refused(operation: &'static str, reason: String) -> WorldError {
    WorldError::Refused { operation, reason }
}

impl WorldRead<'_> {
    pub fn loaded_scenes(&self) -> &[LoadedScene] {
        self.world.loaded_scenes()
    }

    pub fn loaded_scene(&self, handle: SceneHandle) -> Option<&LoadedScene> {
        self.world.loaded_scene(handle)
    }

    pub fn main_scene(&self) -> Option<&LoadedScene> {
        self.world.main_scene()
    }

    pub fn scene_of(&self, instance: Handle<Instance>) -> Option<SceneHandle> {
        self.world.scene_of(instance.id())
    }

    pub fn scene_events(&self) -> &crate::world::EventLog<SceneEvent> {
        self.world.scene_events()
    }
}

impl WorldEdit<'_> {
    pub fn load_scene(
        &mut self,
        scene: impl AsRef<str>,
        options: LoadOptions,
    ) -> Result<SceneHandle, WorldError> {
        self.world
            .load_scene(scene.as_ref(), options)
            .map_err(|reason| refused("load_scene", reason))
    }

    pub fn change_scene(
        &mut self,
        scene: impl AsRef<str>,
        options: LoadOptions,
    ) -> Result<SceneHandle, WorldError> {
        self.world
            .change_scene(scene.as_ref(), options)
            .map_err(|reason| refused("change_scene", reason))
    }

    pub fn unload_scene(&mut self, handle: SceneHandle) -> bool {
        self.world.unload_scene(handle)
    }

    pub fn preload_scene(&mut self, scene: impl AsRef<str>) -> Result<(), WorldError> {
        self.world
            .preload_scene(scene.as_ref())
            .map_err(|reason| refused("preload_scene", reason))
    }

    pub fn instantiate_scene(
        &mut self,
        scene: impl AsRef<str>,
        parent: Option<Handle<Instance>>,
        pose: Option<(Vec3, Quat)>,
    ) -> Result<Handle<Instance>, WorldError> {
        let id = self
            .world
            .instantiate_scene(scene.as_ref(), parent.map(|parent| parent.id()), pose)
            .map_err(|reason| refused("instantiate_scene", reason))?;
        Ok(Handle::new(self.world.scene_id(), id))
    }

    pub fn snapshot_scenes(
        &mut self,
        keys: Option<&[String]>,
    ) -> Result<crate::world::SceneSnapshot, WorldError> {
        self.world
            .snapshot_scenes(keys)
            .map_err(|reason| refused("snapshot_scenes", reason))
    }

    pub fn restore_scenes(
        &mut self,
        snapshot: &crate::world::SceneSnapshot,
    ) -> Result<Vec<SceneHandle>, WorldError> {
        self.world
            .restore_scenes(snapshot)
            .map_err(|reason| refused("restore_scenes", reason))
    }

    pub fn pool_scene(
        &mut self,
        scene: impl AsRef<str>,
        count: usize,
    ) -> Result<usize, WorldError> {
        self.world
            .pool_scene(scene.as_ref(), count)
            .map_err(|reason| refused("pool_scene", reason))
    }
}
