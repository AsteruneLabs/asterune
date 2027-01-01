use super::WorldError;
use crate::instance::{ClassId, InstanceId};
use crate::world::World;

pub use crate::instance::ecs::ComponentDef as ComponentSchema;

#[derive(Clone, Copy)]
pub struct ComponentsRef<'w> {
    world: &'w World,
}

impl<'w> ComponentsRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == ClassId::Components => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Components")),
        }
    }
}

pub type ComponentsMut<'w> = ComponentsRef<'w>;

#[asterune_macros::api(class = "Components", family = "component_service.definitions", read = ComponentsRef)]
impl ComponentsRef<'_> {
    /// The component `name`'s schema, when one is defined.
    #[api(
        method = "GetDefinition",
        args = "name",
        returns = "Component?",
        parallel = "ReadParallel"
    )]
    pub fn definition(
        &self,
        name: String,
    ) -> Result<
        Option<std::sync::Arc<crate::world_api::ComponentSchema>>,
        crate::world_api::WorldError,
    > {
        let arena = self.world.instances();
        Ok(arena
            .component_key(&name)
            .and_then(|key| arena.components().definition(key).cloned()))
    }

    /// Every defined component's schema.
    #[api(
        method = "GetDefinitions",
        returns = "table",
        parallel = "ReadParallel"
    )]
    pub fn definitions(
        &self,
    ) -> Result<Vec<std::sync::Arc<crate::world_api::ComponentSchema>>, crate::world_api::WorldError>
    {
        let store = self.world.instances().components();
        Ok(store
            .defined()
            .into_iter()
            .filter_map(|key| store.definition(key).cloned())
            .collect())
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn components(&self) -> Option<ComponentsRef<'w>> {
        let id = self.world.data_model.get_service(ClassId::Components)?;
        ComponentsRef::of(self.world, id).ok()
    }
}
