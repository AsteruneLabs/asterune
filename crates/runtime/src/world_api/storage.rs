use super::{WorldEdit, WorldError};
use crate::instance::{ClassId, InstanceId};
use crate::session::DataStoreRequestKind;
use crate::world::World;

const STORE_NAME_LIMIT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    pub name: String,
    pub scope: String,
}

impl Store {
    pub fn get(&self, scene: &mut WorldEdit<'_>, key: &str) -> u64 {
        self.request(scene, key, DataStoreRequestKind::Get)
    }

    pub fn set(&self, scene: &mut WorldEdit<'_>, key: &str, value: serde_json::Value) -> u64 {
        self.request(scene, key, DataStoreRequestKind::Set { value })
    }

    pub fn increment(&self, scene: &mut WorldEdit<'_>, key: &str, delta: i64) -> u64 {
        self.request(scene, key, DataStoreRequestKind::Increment { delta })
    }

    pub fn delete(&self, scene: &mut WorldEdit<'_>, key: &str) -> u64 {
        self.request(scene, key, DataStoreRequestKind::Delete)
    }

    fn request(&self, scene: &mut WorldEdit<'_>, key: &str, kind: DataStoreRequestKind) -> u64 {
        scene
            .world
            .request_data_store(&self.name, &self.scope, key, kind)
    }
}

#[derive(Clone, Copy)]
pub struct StorageRef<'w> {
    world: &'w World,
}

impl<'w> StorageRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == ClassId::Storage => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Storage")),
        }
    }
}

pub type StorageMut<'w> = StorageRef<'w>;

#[asterune_macros::api(class = "Storage", family = "storage_service.stores", read = StorageRef)]
impl StorageRef<'_> {
    /// The store `name` in `scope` (`global` when none). A server's alone:
    /// a client refuses.
    #[api(
        method = "Open", args = "name, scope", arg_types = "string, string?", returns = "Store",
        parallel = "SerialOnly", reflect = method("Open").server_only()
    )]
    pub fn open(
        &self,
        name: String,
        scope: Option<String>,
    ) -> Result<crate::world_api::Store, crate::world_api::WorldError> {
        if self.world.data_model.context() == crate::datamodel::RuntimeContext::Client {
            return Err(WorldError::Refused {
                operation: "Open",
                reason: "storage can't be opened from a client".into(),
            });
        }
        let scope = scope.unwrap_or_else(|| super::GLOBAL_SCOPE.to_owned());
        for (what, text) in [("scope", &scope), ("name", &name)] {
            if text.is_empty() {
                return Err(WorldError::Invalid {
                    property: "Open",
                    reason: format!("takes a store {what} that isn't empty"),
                });
            }
            if text.len() > STORE_NAME_LIMIT {
                return Err(WorldError::Invalid {
                    property: "Open",
                    reason: format!("takes a store {what} of at most {STORE_NAME_LIMIT} bytes"),
                });
            }
        }
        Ok(Store { name, scope })
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn storage(&self) -> Option<StorageRef<'w>> {
        let id = self.world.data_model.get_service(ClassId::Storage)?;
        StorageRef::of(self.world, id).ok()
    }
}
