use super::{Class, Handle, Instance, WorldEdit, WorldError, WorldRead};
use crate::instance::InstanceArena;
pub use crate::instance::ecs::{ComponentDef, FieldDef, FieldValue};
use crate::instance::ecs::{ComponentError, ComponentKey};

fn refused(operation: &'static str) -> impl Fn(ComponentError) -> WorldError {
    move |error| WorldError::Refused {
        operation,
        reason: error.to_string(),
    }
}

fn key(arena: &InstanceArena, component: &str) -> Result<ComponentKey, WorldError> {
    arena
        .component_key(component)
        .filter(|key| arena.components().definition(*key).is_some())
        .ok_or_else(|| WorldError::Refused {
            operation: "component",
            reason: format!("no component is defined as {component:?}"),
        })
}

impl WorldRead<'_> {
    pub fn has_component<T: Class>(&self, instance: Handle<T>, component: &str) -> bool {
        let arena = self.world.instances();
        super::handle::resolve(self.world, instance)
            .ok()
            .zip(arena.component_key(component))
            .is_some_and(|(id, key)| arena.has_component(id, key))
    }

    pub fn component_field<T: Class>(
        &self,
        instance: Handle<T>,
        component: &str,
        field: &str,
    ) -> Result<FieldValue, WorldError> {
        let id = super::handle::resolve(self.world, instance)?;
        let arena = self.world.instances();
        let key = key(arena, component)?;
        let index = arena
            .components()
            .definition(key)
            .and_then(|def| def.field_index(field))
            .ok_or_else(|| WorldError::Invalid {
                property: "component field",
                reason: format!("{component} has no field {field:?}"),
            })?;
        arena
            .component_value(id, key, index)
            .ok_or_else(|| WorldError::Refused {
                operation: "component",
                reason: format!("the instance carries no {component}"),
            })
    }

    pub fn component_fields<T: Class>(
        &self,
        instance: Handle<T>,
        component: &str,
    ) -> Result<Vec<(String, FieldValue)>, WorldError> {
        let id = super::handle::resolve(self.world, instance)?;
        let arena = self.world.instances();
        let key = key(arena, component)?;
        let def = arena.components().definition(key).expect("defined");
        let values = arena
            .component_values(id, key)
            .ok_or_else(|| WorldError::Refused {
                operation: "component",
                reason: format!("the instance carries no {component}"),
            })?;
        Ok(def
            .fields
            .iter()
            .map(|field| field.name.clone())
            .zip(values)
            .collect())
    }

    pub fn components_of<T: Class>(&self, instance: Handle<T>) -> Vec<String> {
        let Ok(id) = super::handle::resolve(self.world, instance) else {
            return Vec::new();
        };
        let arena = self.world.instances();
        arena
            .component_keys_of(id)
            .into_iter()
            .map(|key| arena.components().name(key).to_owned())
            .collect()
    }

    pub fn with_component(&self, component: &str) -> Vec<Handle<Instance>> {
        let arena = self.world.instances();
        let Some(key) = arena.component_key(component) else {
            return Vec::new();
        };
        arena
            .component_instances(key)
            .into_iter()
            .map(|id| Handle::new(self.id(), id))
            .collect()
    }
}

impl WorldEdit<'_> {
    pub fn add_component<T: Class>(
        &mut self,
        instance: Handle<T>,
        component: &str,
        init: &[(&str, FieldValue)],
    ) -> Result<bool, WorldError> {
        let id = super::handle::resolve(self.world, instance)?;
        let arena = self.world.instances_mut();
        let key = key(arena, component)?;
        arena
            .add_component(id, key, init)
            .map_err(refused("AddComponent"))
    }

    pub fn remove_component<T: Class>(
        &mut self,
        instance: Handle<T>,
        component: &str,
    ) -> Result<bool, WorldError> {
        let id = super::handle::resolve(self.world, instance)?;
        let arena = self.world.instances_mut();
        let key = key(arena, component)?;
        arena
            .remove_component(id, key)
            .map_err(refused("RemoveComponent"))
    }

    pub fn set_component_field<T: Class>(
        &mut self,
        instance: Handle<T>,
        component: &str,
        field: &str,
        value: FieldValue,
    ) -> Result<bool, WorldError> {
        let id = super::handle::resolve(self.world, instance)?;
        let arena = self.world.instances_mut();
        let key = key(arena, component)?;
        arena
            .set_component_field_named(id, key, field, value)
            .map_err(refused("component field"))
    }
}
