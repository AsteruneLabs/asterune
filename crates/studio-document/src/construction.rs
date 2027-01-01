use asterune_game_core::World;
use asterune_game_core::datamodel::{DataModel, RuntimeContext};
use asterune_game_core::instance::ClassId;
use asterune_game_core::reflection::ReflectionRegistry;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CreatableClass {
    pub id: ClassId,
    pub name: &'static str,
}

pub fn creatable_classes() -> Vec<CreatableClass> {
    let registry = ReflectionRegistry::standard();
    let mut world = World::from_instance_arena(
        RuntimeContext::Studio,
        DataModel::new(RuntimeContext::Studio).instances,
    )
    .expect("a blank Studio world is valid");
    registry
        .classes()
        .filter(|class| class.creatable)
        .filter(|class| class.id == ClassId::Object || world.create_instance(class.id).is_some())
        .map(|class| CreatableClass {
            id: class.id,
            name: class.name,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creatable_catalogue_is_sorted_and_creatable() {
        let classes = creatable_classes();
        assert!(classes.iter().any(|class| class.id == ClassId::Object));
        assert!(classes.iter().any(|class| class.id == ClassId::TextLabel));
        assert!(classes.iter().any(|class| class.id == ClassId::Sound));
        assert!(!classes.iter().any(|class| class.id == ClassId::DataModel));
        assert!(!classes.iter().any(|class| class.id == ClassId::World));
        assert!(classes.windows(2).all(|pair| pair[0].name <= pair[1].name));
    }
}
