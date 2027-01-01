use super::*;

fn folder(arena: &mut InstanceArena, name: &str) -> InstanceId {
    arena.allocate(ClassId::Folder, name, InstanceComponent::None)
}

fn object_value(arena: &mut InstanceArena, target: Option<InstanceId>) -> InstanceId {
    arena.allocate(
        ClassId::Weld,
        "Value",
        InstanceComponent::PartLink(crate::instance::PartLinkComponent {
            kind: crate::instance::PartLinkKind::Weld,
            object0: target,
            object1: None,
            enabled: true,
            captured: None,
        }),
    )
}

fn value_target(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    match &arena.get(id)?.component {
        InstanceComponent::PartLink(link) => link.object0,
        _ => None,
    }
}

#[test]
fn tombstone_reclaimed_after_events_delivered() {
    let mut arena = InstanceArena::new();
    let root = folder(&mut arena, "Root");
    let doomed = folder(&mut arena, "Doomed");
    let child = folder(&mut arena, "Child");
    arena.set_parent(doomed, Some(root)).unwrap();
    arena.set_parent(child, Some(doomed)).unwrap();
    arena.add_tag(doomed, "Marked").unwrap();
    arena.drain_events();

    arena.destroy(doomed).unwrap();
    assert!(arena.get(doomed).is_none(), "destroyed is unreadable");
    assert!(
        arena.tagged("Marked").is_empty(),
        "and out of the tag index"
    );
    assert_eq!(arena.len(), 1);
    arena.check_invariants().unwrap();

    arena.set_lifecycle_subject(Some(doomed));
    assert_eq!(
        arena.get(doomed).map(|node| node.name.as_str()),
        Some("Doomed")
    );
    assert_eq!(arena.children(doomed), vec![child]);
    assert_eq!(
        arena.get(child).map(|node| node.name.as_str()),
        Some("Child")
    );
    assert!(arena.has_tag(doomed, "Marked"));
    assert!(arena.get(root).is_some(), "the living are unaffected");
    assert!(arena.get_mut(doomed).is_none());
    assert_eq!(
        arena.set_parent(doomed, Some(root)),
        Err(ArenaError::Missing)
    );
    assert_eq!(arena.set_name(doomed, "X".into()), Err(ArenaError::Missing));
    arena.set_lifecycle_subject(None);
    assert!(arena.get(doomed).is_none());

    let events = arena.drain_events();
    assert!(
        events
            .iter()
            .any(|event| event.target == doomed && event.kind == InstanceEventKind::Destroyed)
    );
    assert!(arena.get_including_destroyed(doomed).is_some());
    assert_eq!(arena.tombstone_count(), 2);
    arena.drain_events();
    assert!(arena.get_including_destroyed(doomed).is_none());
    assert_eq!(arena.tombstone_count(), 0);
    arena.check_invariants().unwrap();

    let fresh = folder(&mut arena, "Fresh");
    assert_ne!(fresh, doomed);
    assert!(arena.get(doomed).is_none());
    assert!(arena.get_including_destroyed(doomed).is_none());
    assert_eq!(
        arena.get(fresh).map(|node| node.name.as_str()),
        Some("Fresh")
    );
    arena.check_invariants().unwrap();
}

#[test]
fn churn_bounded_arena_capacity() {
    let mut arena = InstanceArena::new();
    let root = folder(&mut arena, "Root");
    for round in 0..1_000u64 {
        let transient = folder(&mut arena, "Transient");
        arena.set_parent(transient, Some(root)).unwrap();
        arena.add_tag(transient, "Effect").unwrap();
        arena.destroy(transient).unwrap();
        arena.drain_events();
        assert!(
            arena.capacity() <= 4,
            "round {round}: {} slots for one live instance",
            arena.capacity()
        );
        assert_eq!(arena.len(), 1);
    }
    arena.check_invariants().unwrap();
    assert!(arena.component_ids(ComponentClass::Object).is_empty());
}

#[test]
fn duplicate_id_rejected() {
    let mut arena = InstanceArena::new();
    let held = folder(&mut arena, "Held");
    arena.add_tag(held, "Enemy").unwrap();
    assert_eq!(
        arena.insert_with_id(held, ClassId::Folder, "Again", InstanceComponent::None),
        Err(ArenaError::DuplicateId)
    );
    assert_eq!(arena.get(held).map(|node| node.name.as_str()), Some("Held"));
    assert_eq!(arena.tagged("Enemy"), vec![held]);
    arena.destroy(held).unwrap();
    assert_eq!(
        arena.insert_with_id(held, ClassId::Folder, "Again", InstanceComponent::None),
        Err(ArenaError::DuplicateId)
    );
    arena.drain_events();
    arena.drain_events();
    arena
        .insert_with_id(held, ClassId::Folder, "Again", InstanceComponent::None)
        .unwrap();
    assert_eq!(
        arena.get(held).map(|node| node.name.as_str()),
        Some("Again")
    );
    arena.check_invariants().unwrap();
}

#[test]
fn unique_id_index() {
    let mut arena = InstanceArena::new();
    let first = folder(&mut arena, "First");
    let second = folder(&mut arena, "Second");
    let identity = arena.ensure_unique_id(first).unwrap();
    assert_eq!(arena.ensure_unique_id(first), Some(identity));
    assert_eq!(arena.find_by_unique_id(identity), Some(first));
    arena.set_unique_id(second, Some(identity)).unwrap();
    assert_eq!(arena.find_by_unique_id(identity), Some(second));
    assert_eq!(arena.unique_id(first), None);
    arena.check_invariants().unwrap();
    arena.destroy(second).unwrap();
    assert_eq!(arena.find_by_unique_id(identity), None);
    arena.check_invariants().unwrap();
    let revision = arena.mutation_revision(first).unwrap();
    let class_revision = arena.class_revision(ComponentClass::Gui);
    arena.ensure_unique_id(first);
    assert_eq!(arena.mutation_revision(first), Some(revision));
    assert_eq!(arena.class_revision(ComponentClass::Gui), class_revision);
}

#[test]
fn failed_graft_rolls_back() {
    let mut source = InstanceArena::new();
    let root = folder(&mut source, "Model");
    let inner = folder(&mut source, "Inner");
    source.set_parent(inner, Some(root)).unwrap();
    source.add_tag(inner, "Tagged").unwrap();

    let mut destination = InstanceArena::new();
    let parent = folder(&mut destination, "Parent");
    let dead = folder(&mut destination, "Dead");
    destination.destroy(dead).unwrap();
    destination.drain_events();
    let capacity = destination.capacity();
    let next = destination.next_id;

    assert_eq!(
        destination.graft_subtree(&source, root, dead),
        Err(ArenaError::ParentDestroyed)
    );
    assert_eq!(
        destination.graft_subtree(&source, 999, parent),
        Err(ArenaError::Missing)
    );
    assert_eq!(destination.len(), 1);
    assert_eq!(destination.capacity(), capacity);
    assert_eq!(destination.next_id, next);
    assert!(destination.drain_events().is_empty());
    assert!(destination.tagged("Tagged").is_empty());
    destination.check_invariants().unwrap();

    let checkpoint = destination.checkpoint();
    let copied = destination.graft_subtree(&source, root, parent).unwrap();
    assert_eq!(destination.children(parent), vec![copied]);
    destination.roll_back(checkpoint);
    assert!(destination.children(parent).is_empty());
    assert_eq!(destination.len(), 1);
    assert!(destination.capacity() <= capacity);
    assert!(destination.tagged("Tagged").is_empty());
    assert!(destination.drain_events().is_empty());
    destination.check_invariants().unwrap();
}

#[test]
fn graft_clears_external_references() {
    let mut source = InstanceArena::new();
    let elsewhere = folder(&mut source, "Elsewhere");
    let known = folder(&mut source, "Known");
    let identity = source.ensure_unique_id(known).unwrap();
    let root = folder(&mut source, "Model");
    let to_stranger = object_value(&mut source, Some(elsewhere));
    let to_known = object_value(&mut source, Some(known));
    let to_inner = object_value(&mut source, None);
    let inner = folder(&mut source, "Inner");
    for child in [to_stranger, to_known, to_inner, inner] {
        source.set_parent(child, Some(root)).unwrap();
    }
    if let Some(node) = source.get_mut(to_inner)
        && let InstanceComponent::PartLink(link) = &mut node.component
    {
        link.object0 = Some(inner);
    }

    let mut destination = InstanceArena::new();
    let stranger = folder(&mut destination, "Stranger");
    assert_eq!(stranger, elsewhere, "the collision the test is about");
    let same_script = folder(&mut destination, "SameScript");
    destination
        .set_unique_id(same_script, Some(identity))
        .unwrap();
    let parent = folder(&mut destination, "Parent");

    let pasted = destination.graft_subtree(&source, root, parent).unwrap();
    let [a, b, c, copied_inner] = destination.children(pasted)[..] else {
        panic!("four children");
    };
    assert_eq!(
        value_target(&destination, a),
        None,
        "a paste clears outside references"
    );
    assert_eq!(
        value_target(&destination, b),
        None,
        "even ones that could be resolved"
    );
    assert_eq!(
        value_target(&destination, c),
        Some(copied_inner),
        "inside ones follow the copy"
    );

    let read = destination
        .graft_subtree_keeping_identity(&source, root, parent)
        .unwrap();
    let [a, b, c, copied_inner] = destination.children(read)[..] else {
        panic!("four children");
    };
    assert_eq!(value_target(&destination, a), None, "no identity: cleared");
    assert_eq!(
        value_target(&destination, b),
        Some(same_script),
        "resolved by identity"
    );
    assert_eq!(value_target(&destination, c), Some(copied_inner));
    destination.check_invariants().unwrap();
}

#[test]
fn repeated_graft_unique_identity() {
    let mut source = InstanceArena::new();
    let script = folder(&mut source, "Script");
    let identity = source.ensure_unique_id(script).unwrap();
    let mut destination = InstanceArena::new();
    let parent = folder(&mut destination, "Parent");
    let first = destination
        .graft_subtree_keeping_identity(&source, script, parent)
        .unwrap();
    let second = destination
        .graft_subtree_keeping_identity(&source, script, parent)
        .unwrap();
    assert_eq!(destination.unique_id(first), Some(identity));
    assert_eq!(destination.unique_id(second), None);
    assert_eq!(destination.find_by_unique_id(identity), Some(first));
    let pasted = destination.graft_subtree(&source, script, parent).unwrap();
    assert_eq!(destination.unique_id(pasted), None);
    destination.check_invariants().unwrap();
}

#[test]
fn arena_refusals_named_and_noop_rename_ignored() {
    let mut arena = InstanceArena::new();
    let kept = folder(&mut arena, "Kept");
    arena.get_mut(kept).unwrap().archivable = false;
    assert_eq!(arena.clone_subtree(kept), Err(ArenaError::NotArchivable));
    assert_eq!(arena.len(), 1, "no partial allocation");

    let named = folder(&mut arena, "Named");
    arena.drain_events();
    let revision = arena.mutation_revision(named).unwrap();
    arena.set_name(named, "Named".into()).unwrap();
    assert_eq!(arena.mutation_revision(named), Some(revision));
    assert_eq!(arena.event_count(), 0);
    arena.set_name(named, "Renamed".into()).unwrap();
    assert!(arena.changed_since(0, named, "Name"));

    let unsupported = Variant::Enum(crate::reflection::EnumValue {
        enum_name: "Material",
        value: 1,
    });
    assert_eq!(
        arena.set_attribute(named, "Kind", unsupported),
        Err(ArenaError::InvalidAttributeValue)
    );
    assert!(arena.attribute(named, "Kind").is_none());
    arena
        .set_attribute(named, "Ref", Variant::Instance(Some(kept)))
        .expect("an attribute holds an instance");
    arena
        .set_attribute(named, "Score", Variant::Int(3))
        .unwrap();
    arena.set_attribute(named, "Score", Variant::Nil).unwrap();
}

#[test]
fn graft_with_ids_reports_single_atomic_change() {
    let mut source = InstanceArena::new();
    let outside = folder(&mut source, "Outside");
    let root = folder(&mut source, "Crate");
    let lid = folder(&mut source, "Lid");
    let hinge = object_value(&mut source, None);
    let away = object_value(&mut source, Some(outside));
    source.set_parent(lid, Some(root)).unwrap();
    source.set_parent(hinge, Some(lid)).unwrap();
    source.set_parent(away, Some(root)).unwrap();
    if let Some(node) = source.get_mut(hinge)
        && let InstanceComponent::PartLink(link) = &mut node.component
    {
        link.object0 = Some(root);
    }
    source.add_tag(hinge, "Hinge").unwrap();

    let mut destination = InstanceArena::new();
    let world = folder(&mut destination, "World");
    let above = folder(&mut destination, "Above");
    destination.set_parent(world, Some(above)).unwrap();
    destination.drain_events();
    let copy = destination
        .graft_with_ids(&source, root, world, &|from| 1000 + from)
        .unwrap();

    let [copied_lid, copied_away] = destination.children(copy)[..] else {
        panic!("two children");
    };
    let [copied_hinge] = destination.children(copied_lid)[..] else {
        panic!("one child");
    };
    for (made, from) in [
        (copy, root),
        (copied_lid, lid),
        (copied_hinge, hinge),
        (copied_away, away),
    ] {
        assert_eq!(
            destination.unique_id(made),
            Some(1000 + from),
            "each node takes its given id as it is made"
        );
        assert_eq!(destination.find_by_unique_id(1000 + from), Some(made));
    }
    assert_eq!(
        value_target(&destination, copied_hinge),
        Some(copy),
        "inside references follow the copy"
    );
    assert_eq!(
        value_target(&destination, copied_away),
        None,
        "outside ones are cleared"
    );
    assert_eq!(destination.tagged("Hinge"), vec![copied_hinge]);

    let events = destination.drain_events();
    let whole: Vec<InstanceId> = vec![copy, copied_lid, copied_hinge, copied_away];
    let added: Vec<(InstanceId, Vec<InstanceId>)> = events
        .iter()
        .filter_map(|event| match &event.kind {
            InstanceEventKind::DescendantsAdded(moved) => Some((event.target, moved.to_vec())),
            _ => None,
        })
        .collect();
    assert_eq!(added, vec![(world, whole.clone()), (above, whole)]);
    let children_added: Vec<InstanceId> = events
        .iter()
        .filter(|event| matches!(event.kind, InstanceEventKind::ChildAdded(_)))
        .map(|event| event.target)
        .collect();
    assert_eq!(children_added, vec![world]);
    destination.check_invariants().unwrap();
}

#[test]
fn clone_remaps_effect_shader() {
    use crate::gui::{
        GuiLayerComponent, GuiLayoutComponent, GuiLayoutKind, GuiObjectComponent, GuiObjectKind,
    };
    let mut arena = InstanceArena::new();
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "Screen",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    let frame = arena.allocate(
        ClassId::Frame,
        "Frame",
        InstanceComponent::GuiObject(GuiObjectComponent::new(GuiObjectKind::Frame)),
    );
    let shader = arena.allocate(ClassId::GuiShader, "Shader", InstanceComponent::None);
    arena.set_parent(frame, Some(screen)).unwrap();
    arena.set_parent(shader, Some(screen)).unwrap();
    for on in [screen, frame] {
        let mut effect = GuiLayoutComponent::new(GuiLayoutKind::Effect);
        effect.effect.shader = Some(shader);
        arena.add_gui_component(on, effect).unwrap();
    }
    let copy = arena.clone_subtree(screen).unwrap();
    let copied_frame = arena.find_first_child(copy, "Frame", false).unwrap();
    let copied_shader = arena.find_first_child(copy, "Shader", false).unwrap();
    assert_ne!(copied_shader, shader);
    let effect_shader = |arena: &InstanceArena, id| {
        arena
            .gui_components(id)
            .unwrap()
            .get(GuiLayoutKind::Effect)
            .unwrap()
            .effect
            .shader
    };
    assert_eq!(effect_shader(&arena, copy), Some(copied_shader));
    assert_eq!(effect_shader(&arena, copied_frame), Some(copied_shader));
    assert_eq!(effect_shader(&arena, frame), Some(shader));
}
