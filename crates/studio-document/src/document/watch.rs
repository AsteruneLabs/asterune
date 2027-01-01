use asterune_game_core::instance::{ComponentClass, InstanceArena, InstanceNode};

pub(super) struct Watch {
    seen: InstanceArena,
    definitions_changed: bool,
}

fn is_definition(node: &InstanceNode) -> bool {
    ComponentClass::of_node(node.class, &node.component) == Some(ComponentClass::Definition)
}

impl Watch {
    pub(super) fn new(arena: &InstanceArena) -> Self {
        Self {
            seen: arena.share(),
            definitions_changed: true,
        }
    }

    fn refresh(&mut self, arena: &InstanceArena) {
        let differences = arena.differences(&self.seen);
        if differences.written.is_empty()
            && differences.only_here.is_empty()
            && differences.only_there.is_empty()
        {
            return;
        }
        for id in differences.written.iter().chain(&differences.only_here) {
            if let Some(node) = arena.get(*id).filter(|node| !node.destroyed) {
                self.definitions_changed |= is_definition(node);
            }
            self.definitions_changed |= self.seen.get(*id).is_some_and(is_definition);
        }
        for id in &differences.only_there {
            self.definitions_changed |= self.seen.get(*id).is_some_and(is_definition);
        }
        self.seen = arena.share();
    }

    pub(super) fn take_definitions_changed(&mut self, arena: &InstanceArena) -> bool {
        self.refresh(arena);
        std::mem::take(&mut self.definitions_changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_core::instance::{ClassId, InstanceComponent};

    #[test]
    fn follows_definitions_through_edits() {
        let mut arena = InstanceArena::new();
        let root = arena.allocate(ClassId::Folder, "Root", InstanceComponent::None);
        let plain = arena.allocate(ClassId::Object, "Plain", InstanceComponent::None);
        arena.set_parent(plain, Some(root)).unwrap();
        let mut watch = Watch::new(&arena);
        assert!(watch.take_definitions_changed(&arena), "first look syncs");
        assert!(!watch.take_definitions_changed(&arena));

        let other = arena.allocate(ClassId::Object, "Other", InstanceComponent::None);
        arena.set_parent(other, Some(root)).unwrap();
        assert!(
            !watch.take_definitions_changed(&arena),
            "no definition moved"
        );

        let definition = arena.allocate(
            ClassId::ComponentDefinition,
            "Health",
            InstanceComponent::None,
        );
        arena.set_parent(definition, Some(root)).unwrap();
        assert!(watch.take_definitions_changed(&arena));
        arena.destroy(definition).unwrap();
        assert!(
            watch.take_definitions_changed(&arena),
            "a removal counts too"
        );
    }
}
