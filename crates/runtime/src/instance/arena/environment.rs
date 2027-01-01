use super::InstanceArena;
use crate::instance::object::ComponentKind;
use crate::instance::{EnvironmentComponent, EnvironmentComponents, InstanceComponent, InstanceId};

impl InstanceArena {
    pub fn environment_components(&self, id: InstanceId) -> Option<&EnvironmentComponents> {
        match &self.get(id)?.component {
            InstanceComponent::Environment(lighting) => Some(&lighting.components),
            InstanceComponent::Camera(camera) => Some(&camera.components),
            InstanceComponent::LightingScenario(scenario) => Some(&scenario.components),
            InstanceComponent::Object(object) => object.environment(),
            _ => None,
        }
    }

    pub(super) fn environment_host(&self, id: InstanceId) -> Option<crate::instance::object::Host> {
        match &self.get(id)?.component {
            InstanceComponent::Environment(_) => Some(crate::instance::object::Host::Environment),
            InstanceComponent::Camera(_) => Some(crate::instance::object::Host::Camera),
            InstanceComponent::LightingScenario(_) => {
                Some(crate::instance::object::Host::LightingScenario)
            }
            _ => None,
        }
    }

    fn environment_components_mut(&mut self, id: InstanceId) -> Option<&mut EnvironmentComponents> {
        let node = self.get_mut(id)?;
        match &mut node.component {
            InstanceComponent::Environment(lighting) => Some(&mut lighting.components),
            InstanceComponent::Camera(camera) => Some(&mut camera.components),
            InstanceComponent::LightingScenario(scenario) => Some(&mut scenario.components),
            _ => None,
        }
    }

    pub fn add_environment_component(
        &mut self,
        id: InstanceId,
        mut component: EnvironmentComponent,
    ) -> Option<u64> {
        self.environment_host(id)?;
        let stamp = self.next_builtin_stamp();
        component.stamp = stamp;
        self.environment_components_mut(id)?.insert(component);
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.builtin_topology_revision = self.builtin_topology_revision.wrapping_add(1);
        Some(stamp)
    }

    pub fn remove_environment_component(
        &mut self,
        id: InstanceId,
        kind: ComponentKind,
    ) -> Option<EnvironmentComponent> {
        if !self.environment_components(id)?.has(kind) {
            return None;
        }
        let removed = self.environment_components_mut(id)?.remove(kind);
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.builtin_topology_revision = self.builtin_topology_revision.wrapping_add(1);
        removed
    }

    pub fn edit_environment_component<R>(
        &mut self,
        id: InstanceId,
        kind: ComponentKind,
        edit: impl FnOnce(&mut EnvironmentComponent) -> R,
    ) -> Option<R> {
        self.environment_components(id)?.get(kind)?;
        if self.object(id).is_some() {
            return self.edit_builtin(id, kind, |object| {
                let component = object.extras.as_mut()?.environment.get_mut(kind)?;
                let stamp = component.stamp;
                let result = edit(component);
                component.stamp = stamp;
                Some(result)
            })?;
        }
        let component = self.environment_components_mut(id)?.get_mut(kind)?;
        let stamp = component.stamp;
        let result = edit(component);
        component.stamp = stamp;
        debug_assert_eq!(component.kind(), kind, "an edit kept its kind");
        Some(result)
    }
}
