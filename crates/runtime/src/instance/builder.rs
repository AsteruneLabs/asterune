use super::{ClassId, InstanceArena, InstanceComponent, InstanceId};

pub struct InstanceBuilder {
    class: ClassId,
    name: String,
    component: InstanceComponent,
    parent: Option<InstanceId>,
    archivable: bool,
}

impl InstanceBuilder {
    pub fn new(class: ClassId, name: impl Into<String>, component: InstanceComponent) -> Self {
        Self {
            class,
            name: name.into(),
            component,
            parent: None,
            archivable: true,
        }
    }

    pub fn parent(mut self, parent: InstanceId) -> Self {
        self.parent = Some(parent);
        self
    }

    pub fn archivable(mut self, archivable: bool) -> Self {
        self.archivable = archivable;
        self
    }

    pub fn build(self, arena: &mut InstanceArena) -> InstanceId {
        let id = arena.allocate(self.class, self.name, self.component);
        if !self.archivable
            && let Some(node) = arena.get_mut(id)
        {
            node.archivable = false;
        }
        if let Some(parent) = self.parent {
            let _ = arena.set_parent(id, Some(parent));
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::InstanceComponent;

    #[test]
    fn light_temperature_warm_red_cool_blue() {
        use crate::instance::LightComponent;

        let neutral = LightComponent::temperature_gain(LightComponent::NEUTRAL_TEMPERATURE);
        for channel in neutral {
            assert!(
                (channel - 1.0).abs() < 1e-3,
                "6500 K has to leave Color untouched, got {neutral:?}"
            );
        }

        let mut previous = f32::INFINITY;
        for kelvin in [2000.0, 3000.0, 4000.0, 5000.0, 6500.0, 8000.0, 10_000.0] {
            let gain = LightComponent::temperature_gain(kelvin);
            let warmth = gain[0] / gain[2].max(1e-6);
            assert!(
                warmth < previous,
                "{kelvin} K is not cooler than the step below it: {gain:?}"
            );
            previous = warmth;
            assert!(
                gain.iter()
                    .all(|channel| channel.is_finite() && *channel >= 0.0),
                "{kelvin} K produced {gain:?}"
            );
        }

        let tungsten = LightComponent::temperature_gain(2700.0);
        assert!(
            tungsten[0] > 1.5 && tungsten[2] < 0.35,
            "2700 K should be strongly warm, got {tungsten:?}"
        );
        let cool = LightComponent::temperature_gain(10_000.0);
        assert!(
            cool[2] > 1.2 && cool[0] < 0.9,
            "10000 K should be strongly cool, got {cool:?}"
        );

        for kelvin in [0.0, 500.0, 50_000.0, f32::MAX] {
            let gain = LightComponent::temperature_gain(kelvin);
            assert!(
                gain.iter()
                    .all(|channel| channel.is_finite() && *channel >= 0.0),
                "{kelvin} K produced {gain:?}"
            );
        }
    }

    #[test]
    fn builder_sets_parent_and_archivable() {
        let mut arena = InstanceArena::new();
        let parent = InstanceBuilder::new(ClassId::Folder, "Root", InstanceComponent::None)
            .build(&mut arena);
        let child = InstanceBuilder::new(ClassId::Folder, "Child", InstanceComponent::None)
            .parent(parent)
            .archivable(false)
            .build(&mut arena);
        assert_eq!(arena.get(child).unwrap().parent, Some(parent));
        assert!(!arena.get(child).unwrap().archivable);
        assert!(arena.get(parent).unwrap().children.contains(&child));
    }
}
