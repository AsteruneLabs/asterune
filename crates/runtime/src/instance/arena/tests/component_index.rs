use super::*;

fn part_component(_id: InstanceId) -> InstanceComponent {
    InstanceComponent::Object(crate::instance::object::Recipe::Block.object())
}

#[test]
fn component_index_matches_full_scan() {
    let scan = |arena: &InstanceArena, class: ComponentClass| -> Vec<InstanceId> {
        arena
            .iter()
            .filter(|node| ComponentClass::of_node(node.class, &node.component) == Some(class))
            .map(|node| node.id)
            .collect()
    };
    let mut arena = InstanceArena::new();
    assert!(arena.component_ids(ComponentClass::Object).is_empty());

    let first = arena.allocate(ClassId::Object, "First", InstanceComponent::None);
    let second = arena.allocate(ClassId::Object, "Second", part_component(2));
    assert_eq!(
        *arena.component_ids(ComponentClass::Object),
        scan(&arena, ComponentClass::Object)
    );
    assert_eq!(
        *arena.component_ids(ComponentClass::Object),
        vec![first, second]
    );

    arena.get_mut(first).unwrap().component = part_component(1);
    arena.note_component_replaced(first);
    assert_eq!(
        *arena.component_ids(ComponentClass::Object),
        scan(&arena, ComponentClass::Object)
    );
    assert_eq!(arena.component_ids(ComponentClass::Object).len(), 2);

    arena.destroy(second).unwrap();
    assert_eq!(
        *arena.component_ids(ComponentClass::Object),
        scan(&arena, ComponentClass::Object)
    );
    assert_eq!(*arena.component_ids(ComponentClass::Object), vec![first]);
}

#[test]
fn gui_revision_scope() {
    let mut arena = InstanceArena::new();
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "Screen",
        InstanceComponent::GuiLayer(Default::default()),
    );
    let frame = arena.allocate(
        ClassId::Frame,
        "Frame",
        InstanceComponent::GuiObject(crate::gui::GuiObjectComponent::default()),
    );
    let part = arena.allocate(ClassId::Object, "Part", part_component(1));
    let before = arena.class_revision(ComponentClass::Gui);
    arena.add_gui_component(
        frame,
        crate::gui::GuiLayoutComponent::new(crate::gui::GuiLayoutKind::Padding),
    );
    assert!(arena.class_revision(ComponentClass::Gui) > before);

    for id in [screen, frame] {
        let before = arena.class_revision(ComponentClass::Gui);
        arena.get_mut(id).unwrap();
        assert!(
            arena.class_revision(ComponentClass::Gui) > before,
            "writing to {id} should move the interface revision"
        );
    }

    let before = arena.class_revision(ComponentClass::Gui);
    arena.get_mut(part).unwrap();
    assert_eq!(
        arena.class_revision(ComponentClass::Gui),
        before,
        "a part is not part of the interface"
    );

    let topology = arena.topology_revision();
    arena.set_parent(frame, Some(screen)).unwrap();
    assert!(arena.topology_revision() > topology);
}

#[test]
fn object_replacement_journals_added_components() {
    use crate::instance::object::{ComponentKind, ObjectComponent, Pose, RigidBody};
    let mut arena = InstanceArena::new();
    let still = ObjectComponent::block(Pose::IDENTITY, glam::Vec3::ONE, [1.0; 4]);
    let id = arena.allocate(
        ClassId::Object,
        "Striker",
        InstanceComponent::Object(still.clone()),
    );
    assert!(arena.builtin_ids(ComponentKind::RigidBody).is_empty());
    let before = arena.global_mutation_revision();

    let mut moving = still;
    moving.body = Some(Box::new(RigidBody {
        linear_velocity: glam::Vec3::Z * 12.0,
        ..RigidBody::default()
    }));
    arena.replace_object(id, moving).unwrap();

    assert_eq!(*arena.builtin_ids(ComponentKind::RigidBody), vec![id]);
    assert_eq!(
        arena
            .object(id)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .linear_velocity
            .z,
        12.0
    );
    assert!(
        arena
            .objects_written_since(before)
            .unwrap()
            .any(|written| written == id)
    );
}

#[test]
fn carried_state_keeps_new_builtin() {
    use crate::instance::object::{ObjectComponent, Pose, RigidBody};
    let old = InstanceComponent::Object(ObjectComponent::block(
        Pose::IDENTITY,
        glam::Vec3::ONE,
        [1.0; 4],
    ));
    let mut next = ObjectComponent::block(Pose::IDENTITY, glam::Vec3::ONE, [1.0; 4]);
    next.body = Some(Box::new(RigidBody::default()));
    let mut next = InstanceComponent::Object(next);
    crate::reflection::carry_runtime_state(&old, &mut next);
    let InstanceComponent::Object(next) = next else {
        unreachable!()
    };
    assert!(next.body.is_some());
}

#[test]
fn incremental_component_and_builtin_index_preserve_slot_order() {
    use crate::instance::object::ComponentKind;
    let mut arena = InstanceArena::new();
    let a = arena.allocate(ClassId::Object, "A", part_component(1));
    let b = arena.allocate(ClassId::Object, "B", part_component(2));
    let c = arena.allocate(ClassId::Object, "C", part_component(3));
    assert_eq!(*arena.component_ids(ComponentClass::Object), vec![a, b, c]);
    assert_eq!(*arena.builtin_ids(ComponentKind::Renderable), vec![a, b, c]);

    arena.destroy(b).unwrap();
    assert_eq!(*arena.component_ids(ComponentClass::Object), vec![a, c]);
    assert_eq!(*arena.builtin_ids(ComponentKind::Renderable), vec![a, c]);

    arena.drain_events();
    arena.drain_events();
    let d = arena.allocate(ClassId::Object, "D", part_component(4));
    let mut expected = vec![a, c, d];
    expected.sort_by_key(|&id| arena.slot_of(id).unwrap());
    assert_eq!(*arena.component_ids(ComponentClass::Object), expected);
    assert_eq!(*arena.builtin_ids(ComponentKind::Renderable), expected);
}

#[test]
fn scene_effect_revision_ignores_transient_lights() {
    let mut arena = InstanceArena::new();
    let base = arena.scene_effect_revision();
    let light = arena.allocate(
        ClassId::PointLight,
        "MuzzleFlash",
        InstanceComponent::Light(Default::default()),
    );
    assert_eq!(arena.scene_effect_revision(), base);
    arena.destroy(light).unwrap();
    assert_eq!(arena.scene_effect_revision(), base);

    let paint = arena.allocate(
        ClassId::MaterialVariant,
        "Paint",
        InstanceComponent::MaterialVariant(Default::default()),
    );
    let after_add = arena.scene_effect_revision();
    assert!(after_add > base);
    arena.get_mut(paint).unwrap();
    let after_edit = arena.scene_effect_revision();
    assert!(after_edit > after_add);
    arena.destroy(paint).unwrap();
    assert!(arena.scene_effect_revision() > after_edit);
}

#[test]
fn indexes_match_rebuild_after_edits() {
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    let check = |arena: &InstanceArena| {
        let ids = |keep: &dyn Fn(&InstanceNode) -> bool| -> Vec<InstanceId> {
            let kept = arena.iter().filter(|node| keep(node));
            kept.map(|node| node.id).collect()
        };
        assert_eq!(
            *arena.component_ids(ComponentClass::Object),
            ids(&|node| matches!(node.component, InstanceComponent::Object(_)))
        );
        for kind in [
            ComponentKind::Geometry,
            ComponentKind::Renderable,
            ComponentKind::Clickable,
            ComponentKind::Movement,
        ] {
            assert_eq!(
                *arena.builtin_ids(kind),
                ids(
                    &|node| matches!(&node.component, InstanceComponent::Object(object) if object.has(kind))
                ),
                "{}",
                kind.name()
            );
        }
    };
    let walker = |id| {
        let InstanceComponent::Object(mut object) = part_component(id) else {
            unreachable!()
        };
        object.insert(BuiltinComponent::Movement(Default::default()), 1);
        InstanceComponent::Object(object)
    };
    let mut arena = InstanceArena::new();
    for batch in [1, 3, 40] {
        let mut made = Vec::new();
        for index in 0..batch {
            let component = if index % 2 == 0 {
                walker(index)
            } else {
                part_component(index)
            };
            made.push(arena.allocate(ClassId::Object, "Part", component));
        }
        check(&arena);
        for id in made.into_iter().step_by(3) {
            arena.destroy(id).unwrap();
        }
        check(&arena);
        arena.drain_events();
        arena.drain_events();
    }
}

#[test]
fn component_change_query_excludes_moves() {
    use crate::instance::object::Pose;
    let mut arena = InstanceArena::new();
    let moved = arena.allocate(ClassId::Object, "Moved", part_component(1));
    let painted = arena.allocate(ClassId::Object, "Painted", part_component(2));
    let replaced = arena.allocate(ClassId::Object, "Replaced", part_component(3));
    let revision = arena.global_mutation_revision();
    let written = |arena: &InstanceArena| -> std::collections::BTreeSet<InstanceId> {
        arena.components_written_since(revision).unwrap().collect()
    };
    assert!(written(&arena).is_empty());

    assert!(arena.set_world_frame(moved, Pose::at(glam::Vec3::X)));
    assert!(written(&arena).is_empty());
    let mut frames = arena.frames_written_since(revision).unwrap();
    assert!(frames.any(|id| id == moved));
    drop(frames);

    arena.edit_builtin(painted, ComponentKind::Renderable, |object| {
        object.renderable.as_mut().unwrap().color = [1.0, 0.0, 0.0, 1.0];
    });
    arena.get_mut(replaced).unwrap();
    assert_eq!(written(&arena), [painted, replaced].into());
}

#[test]
fn index_rebuild_preserves_order_across_chunks() {
    use crate::instance::object::ComponentKind;
    let mut arena = InstanceArena::new();
    let mut objects = Vec::new();
    let mut visible = Vec::new();
    for count in [8192, 8448] {
        while objects.len() < count {
            let drawn = objects.len().is_multiple_of(3);
            let component = if drawn {
                part_component(1)
            } else {
                InstanceComponent::None
            };
            let id = arena.allocate(ClassId::Object, "Part", component);
            objects.push(id);
            if drawn {
                visible.push(id);
            }
        }
        assert_eq!(*arena.component_ids(ComponentClass::Object), objects);
        assert_eq!(*arena.builtin_ids(ComponentKind::Renderable), visible);
    }
}
