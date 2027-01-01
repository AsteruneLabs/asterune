use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Class, WorldError};
use crate::instance::InstanceId;
use crate::world::World;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct SceneId(u64);

impl SceneId {
    pub(crate) fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        static PROCESS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let process = *PROCESS.get_or_init(|| {
            let nanos = asterune_platform::time::SystemTime::now()
                .duration_since(asterune_platform::time::UNIX_EPOCH)
                .map_or(0, |time| time.subsec_nanos());
            u64::from(nanos ^ asterune_platform::process_id().rotate_left(16)) << 32
        });
        Self(process | (NEXT.fetch_add(1, Ordering::Relaxed) & 0xffff_ffff))
    }
}

pub struct Handle<T: Class> {
    scene: SceneId,
    id: InstanceId,
    class: PhantomData<fn() -> T>,
}

impl<T: Class> Handle<T> {
    #[doc(hidden)]
    pub fn new(scene: SceneId, id: InstanceId) -> Self {
        Self {
            scene,
            id,
            class: PhantomData,
        }
    }

    pub fn id(self) -> InstanceId {
        self.id
    }

    pub fn scene(self) -> SceneId {
        self.scene
    }

    pub fn upcast<U: Class>(self) -> Handle<U> {
        Handle::new(self.scene, self.id)
    }
}

impl<T: Class> Clone for Handle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Class> Copy for Handle<T> {}

impl<T: Class> PartialEq for Handle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.scene == other.scene && self.id == other.id
    }
}

impl<T: Class> Eq for Handle<T> {}

impl<T: Class> std::hash::Hash for Handle<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.scene.hash(state);
        self.id.hash(state);
    }
}

impl<T: Class> std::fmt::Debug for Handle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Handle<{}>({})", T::NAME, self.id)
    }
}

pub(super) fn resolve<T: Class>(
    world: &World,
    handle: Handle<T>,
) -> Result<InstanceId, WorldError> {
    if handle.scene != world.scene_id() {
        return Err(WorldError::OtherScene);
    }
    let node = world.node(handle.id).ok_or(WorldError::Gone {
        class: T::NAME,
        id: handle.id,
    })?;
    if !T::matches(node.class) {
        return Err(WorldError::WrongClass {
            expected: T::NAME,
            found: node.class.name(),
            id: handle.id,
        });
    }
    Ok(handle.id)
}

impl<T: Class> serde::Serialize for Handle<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.scene, self.id).serialize(serializer)
    }
}

impl<'de, T: Class> serde::Deserialize<'de> for Handle<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (scene, id) = <(SceneId, InstanceId)>::deserialize(deserializer)?;
        Ok(Handle::new(scene, id))
    }
}
