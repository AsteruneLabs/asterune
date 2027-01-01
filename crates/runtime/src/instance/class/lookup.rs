use crate::api;
use crate::instance::class::ids::ClassId;
pub fn superclass_of(name: &str) -> Option<&'static str> {
    api::superclass_of(name)
}

pub(super) fn class_id_by_name(name: &str) -> Option<ClassId> {
    if name == "ViewportFrame" {
        return Some(ClassId::SceneFrame);
    }
    api::class_by_name(name).and_then(|spec| spec.id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_a_walks_full_chain() {
        assert!(ClassId::Object.is_a("Object"));
        assert!(ClassId::Object.is_a("Instance"));
        assert!(!ClassId::Object.is_a("Folder"));
        assert!(ClassId::Folder.is_a("Instance"));
    }

    #[test]
    fn particle_defaults_and_clamps() {
        use crate::instance::ParticleComponent;
        assert!(ParticleComponent::for_class(ClassId::Folder).is_none());

        let mut over = ParticleComponent::for_class(ClassId::ParticleEmitter).unwrap();
        over.size = 100.0;
        over.heat = 999.0;
        assert_eq!(over.clamped_fire_size(), 7.5);
        assert_eq!(over.clamped_heat(), 7.0);
        let mut under = ParticleComponent::for_class(ClassId::ParticleEmitter).unwrap();
        under.size = 0.0;
        under.opacity = 5.0;
        under.rise_velocity = -100.0;
        assert_eq!(under.clamped_smoke_size(), 0.025);
        assert_eq!(under.clamped_opacity(), 1.0);
        assert_eq!(under.clamped_rise_velocity(), -7.0);
    }

    #[test]
    fn is_a_gui_and_value_chains() {
        assert!(ClassId::TextButton.is_a("GuiButton"));
        assert!(ClassId::TextButton.is_a("GuiObject"));
        assert!(ClassId::TextButton.is_a("GuiBase2d"));
        assert!(ClassId::TextButton.is_a("GuiBase"));
        assert!(ClassId::TextButton.is_a("Instance"));
        assert!(!ClassId::TextButton.is_a("GuiLabel"));
    }

    #[test]
    fn superclass_chain_terminates_at_instance() {
        let mut current = ClassId::TextLabel.name();
        let mut steps = 0;
        while let Some(parent) = superclass_of(current) {
            current = parent;
            steps += 1;
            assert!(steps < 32, "superclass chain did not terminate");
        }
        assert_eq!(current, "Instance");
    }
}
