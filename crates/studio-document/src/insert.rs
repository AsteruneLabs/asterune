use asterune_game_core::api::{self, Containment};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};

use crate::text::{Policy, tr};

pub fn authored_service(class: ClassId) -> bool {
    api::is_authored_container(class.name())
}

pub fn allows(arena: &InstanceArena, class: ClassId, parent: InstanceId) -> bool {
    verdict(arena, class, parent).is_allowed()
}

pub fn verdict(arena: &InstanceArena, class: ClassId, parent: InstanceId) -> Containment {
    match arena.get(parent) {
        Some(node) => api::can_parent(class.name(), node.class.name()),
        None => Containment::Unknown,
    }
}

pub fn destination(
    arena: &InstanceArena,
    class: ClassId,
    selection: Option<InstanceId>,
) -> Option<InstanceId> {
    if let Some(home) = api::required_home(class.name())
        && let Some(id) = find_named(arena, home)
    {
        return Some(id);
    }
    if let Some(selected) = selection.filter(|id| allows(arena, class, *id)) {
        return Some(selected);
    }
    api::natural_home(class.name())
        .and_then(|home| find_named(arena, home))
        .filter(|id| allows(arena, class, *id))
}

pub fn destination_in_scene(
    arena: &InstanceArena,
    class: ClassId,
    selection: Option<InstanceId>,
    scene: Option<InstanceId>,
) -> Option<InstanceId> {
    let into = destination(arena, class, selection)?;
    let world = arena
        .get(into)
        .is_some_and(|node| node.class == ClassId::World);
    match scene {
        Some(scene)
            if world
                && !matches!(class, ClassId::Camera | ClassId::Terrain)
                && allows(arena, class, scene) =>
        {
            Some(scene)
        }
        _ => Some(into),
    }
}

pub fn refusal<P: Policy>(
    arena: &InstanceArena,
    class: ClassId,
    selection: Option<InstanceId>,
) -> String {
    if let Some(selected) = selection {
        let verdict = verdict(arena, class, selected);
        if !verdict.is_allowed() {
            return reason::<P>(verdict);
        }
    }
    match api::natural_home(class.name()) {
        Some(home) => tr!(P, "insert.messages.place_no_home", home = home),
        None => tr!(
            P,
            "insert.actions.select_parent_class_first",
            class = class.name()
        ),
    }
}

pub fn reason<P: Policy>(verdict: Containment) -> String {
    match verdict {
        Containment::Allowed => tr!(P, "insert.labels.allowed"),
        Containment::NotItsPlace { child, belongs } => match belongs {
            [] => tr!(P, "insert.messages.no_valid_parent_class", class = child),
            [one] => tr!(
                P,
                "insert.messages.required_parent_class_parent",
                class = child,
                parent = *one
            ),
            many => tr!(
                P,
                "insert.messages.supported_parents_class_parents",
                class = child,
                parents = P::list(many, true)
            ),
        },
        Containment::NotAccepted {
            parent,
            accepts,
            inverted,
        } => match (accepts, inverted) {
            ([], _) => tr!(
                P,
                "insert.messages.parent_accepts_no_children",
                parent = parent
            ),
            (many, false) => tr!(
                P,
                "insert.messages.parent_accepts_only_classes",
                parent = parent,
                classes = P::list(many, true)
            ),
            (many, true) => tr!(
                P,
                "insert.messages.parent_accepts_all_classes_except_classes",
                parent = parent,
                classes = P::list(many, true)
            ),
        },
        Containment::Unparentable { child } => {
            tr!(P, "insert.errors.class_not_part_tree", class = child)
        }
        Containment::RootHoldsServices => tr!(P, "insert.labels.data_model_contains_services"),
        Containment::Unknown => tr!(P, "insert.errors.unknown_engine_class"),
    }
}

pub fn parent_refusal<P: Policy>(refusal: asterune_game_core::world::ParentRefusal) -> String {
    use asterune_game_core::instance::ArenaError;
    use asterune_game_core::world::ParentRefusal;
    match refusal {
        ParentRefusal::Containment(verdict) => reason::<P>(verdict),
        ParentRefusal::Arena(ArenaError::Cycle) => {
            tr!(P, "insert.errors.cannot_make_instance_descendant_itself")
        }
        ParentRefusal::Arena(ArenaError::ParentDestroyed) => {
            tr!(P, "insert.actions.new_parent_no_longer_exists")
        }
        ParentRefusal::Arena(ArenaError::ParentLocked) => {
            tr!(P, "insert.labels.instance_parent_locked")
        }
        ParentRefusal::Arena(ArenaError::Missing) => {
            tr!(P, "insert.labels.instance_no_longer_exists")
        }
        ParentRefusal::Arena(other) => format!("{other:?}"),
    }
}

fn find_named(arena: &InstanceArena, class: &str) -> Option<InstanceId> {
    let class = ClassId::from_name(class)?;
    arena
        .iter()
        .find(|node| {
            node.class == class
                && node
                    .parent
                    .and_then(|parent| arena.get(parent))
                    .is_none_or(|parent| parent.class == ClassId::DataModel)
        })
        .map(|node| node.id)
}

#[cfg(test)]
mod tests {
    use asterune_game_core::datamodel::{DataModel, RuntimeContext};

    use super::*;

    fn arena() -> InstanceArena {
        DataModel::new(RuntimeContext::Studio).instances
    }

    #[test]
    fn material_variant_inserts_into_material_service() {
        let arena = arena();
        let world_root = find_named(&arena, "World").expect("a world");
        let service = find_named(&arena, "Materials");
        assert!(service.is_some(), "a place has a Materials");
        assert_eq!(
            destination(&arena, ClassId::MaterialVariant, Some(world_root)),
            service
        );
        assert_eq!(destination(&arena, ClassId::MaterialVariant, None), service);
    }

    #[test]
    fn insert_uses_selection() {
        let arena = arena();
        let storage = find_named(&arena, "Shared").expect("a Shared");
        assert_eq!(
            destination(&arena, ClassId::Object, Some(storage)),
            Some(storage),
            "a part goes where it was asked for, however odd the container"
        );
    }

    #[test]
    fn insert_without_selection_uses_default_parent() {
        let arena = arena();
        assert_eq!(
            destination(&arena, ClassId::Script, None),
            find_named(&arena, "Server"),
        );
        assert_eq!(
            destination(&arena, ClassId::ScreenGui, None),
            find_named(&arena, "PlayerUI"),
        );
        assert_eq!(
            destination(&arena, ClassId::Object, None),
            find_named(&arena, "World"),
        );
    }
}
