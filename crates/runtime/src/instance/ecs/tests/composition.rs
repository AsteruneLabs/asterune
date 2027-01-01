use super::*;
use crate::instance::{
    ClassId, ExternalRefs, InstanceArena, InstanceComponent, InstanceEventKind, InstanceId,
};
use crate::{place, serialize};

fn define(arena: &mut InstanceArena, def: ComponentDef) -> ComponentKey {
    arena.define_component(def).unwrap().0
}

fn folder(arena: &mut InstanceArena, name: &str, parent: Option<InstanceId>) -> InstanceId {
    let id = arena.allocate(ClassId::Folder, name, InstanceComponent::None);
    if parent.is_some() {
        arena.set_parent(id, parent).unwrap();
    }
    id
}

fn model(arena: &mut InstanceArena, name: &str, parent: Option<InstanceId>) -> InstanceId {
    let id = arena.allocate(ClassId::Object, name, InstanceComponent::None);
    if parent.is_some() {
        arena.set_parent(id, parent).unwrap();
    }
    id
}

fn health() -> ComponentDef {
    ComponentDef::new("Vitality")
        .field(FieldDef::number("Current", 100.0).min(0.0))
        .field(FieldDef::number("Max", 100.0))
}

fn regen() -> ComponentDef {
    ComponentDef::new("Regen")
        .field(FieldDef::number("Rate", 5.0))
        .requires("Vitality")
}

fn target_ref(on_destroy: OnDestroy) -> ComponentDef {
    ComponentDef::new("Tracking")
        .field(FieldDef::reference("Target", None, on_destroy))
        .field(FieldDef::number("Since", 0.0))
}

fn ref_value(id: Option<InstanceId>) -> FieldValue {
    FieldValue::Ref(id)
}

#[test]
fn add_component_adds_requirements_first() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health());
    let regen = define(&mut arena, regen());
    let armor = define(
        &mut arena,
        ComponentDef::new("Armor")
            .field(FieldDef::number("Points", 10.0))
            .requires("Regen"),
    );
    arena.observe_component(health);
    arena.observe_component(regen);
    arena.observe_component(armor);
    let zombie = folder(&mut arena, "Zombie", None);
    arena.drain_events();

    assert_eq!(arena.add_component(zombie, armor, &[]), Ok(true));
    assert!(arena.has_component(zombie, health));
    assert!(arena.has_component(zombie, regen));
    let added: Vec<ComponentKey> = arena
        .drain_events()
        .into_iter()
        .filter_map(|event| match event.kind {
            InstanceEventKind::ComponentAdded(key) => Some(key),
            _ => None,
        })
        .collect();
    assert_eq!(added, vec![health, regen, armor]);

    let other = folder(&mut arena, "Other", None);
    arena
        .add_component(other, health, &[("Current", FieldValue::Float(7.0))])
        .unwrap();
    arena.add_component(other, regen, &[]).unwrap();
    assert_eq!(
        arena.component_value(other, health, 0),
        Some(FieldValue::Float(7.0))
    );
    arena.check_invariants().unwrap();
}

#[test]
fn unsatisfiable_requirement_rejects_add() {
    let mut arena = InstanceArena::new();
    define(&mut arena, health().on(["Object"]));
    let regen = define(&mut arena, regen());
    let crate_ = folder(&mut arena, "Crate", None);
    let error = arena.add_component(crate_, regen, &[]).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Regen requires Vitality (the `requires` option), which cannot be added with it: Vitality \
         cannot be added to a Folder: its definition allows only Object (the `on` option). Add \
         Folder to `on`, or put Vitality on one of those"
    );
    assert!(arena.component_keys_of(crate_).is_empty());
    arena.check_invariants().unwrap();
}

#[test]
fn required_component_removal_blocked() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health());
    let regen = define(&mut arena, regen());
    let zombie = folder(&mut arena, "Zombie", None);
    arena.add_component(zombie, regen, &[]).unwrap();
    assert_eq!(
        arena
            .remove_component(zombie, health)
            .unwrap_err()
            .to_string(),
        "Vitality cannot be removed from Zombie: Regen requires it (the `requires` option of \
         Regen's definition). Remove Regen first"
    );
    assert!(arena.has_component(zombie, health));
    assert_eq!(arena.remove_component(zombie, regen), Ok(true));
    assert_eq!(arena.remove_component(zombie, health), Ok(true));
    arena.check_invariants().unwrap();
}

#[test]
fn reference_is_validated_indexed_and_cleared() {
    let mut arena = InstanceArena::new();
    let tracking = define(
        &mut arena,
        ComponentDef::new("Tracking").field(FieldDef::reference(
            "Target",
            Some("Object"),
            OnDestroy::Clear,
        )),
    );
    let turret = folder(&mut arena, "Turret", None);
    let zombie = model(&mut arena, "Zombie", None);
    let crate_ = folder(&mut arena, "Crate", None);
    arena
        .add_component(turret, tracking, &[("Target", ref_value(Some(zombie)))])
        .unwrap();
    assert_eq!(
        arena.component_value(turret, tracking, 0),
        Some(ref_value(Some(zombie)))
    );
    assert_eq!(arena.referencing(zombie, tracking, None), vec![turret]);
    assert_eq!(arena.referencing(zombie, tracking, Some(0)), vec![turret]);
    assert!(arena.referencing(crate_, tracking, None).is_empty());

    assert_eq!(
        arena
            .set_component_field(turret, tracking, 0, ref_value(Some(crate_)))
            .unwrap_err()
            .to_string(),
        "Tracking.Target may point only at an Object, and Crate is a Folder. Point it at an Object, \
         or widen the field's class in its definition"
    );
    let other = model(&mut arena, "Other", None);
    arena
        .set_component_field(turret, tracking, 0, ref_value(Some(other)))
        .unwrap();
    assert!(arena.referencing(zombie, tracking, None).is_empty());
    assert_eq!(arena.referencing(other, tracking, None), vec![turret]);

    arena.destroy(zombie).unwrap();
    assert_eq!(
        arena
            .set_component_field(turret, tracking, 0, ref_value(Some(zombie)))
            .unwrap_err()
            .to_string(),
        "Tracking.Target cannot point at Zombie: it has been destroyed. Point it at a live \
         instance, or set it to nil"
    );
    arena.check_invariants().unwrap();
    arena.drain_events();
    arena.drain_events();
    assert!(
        arena
            .set_component_field(turret, tracking, 0, ref_value(Some(zombie)))
            .unwrap_err()
            .to_string()
            .contains("it has been destroyed")
    );
    arena.check_invariants().unwrap();
}

#[test]
fn references_round_trip_all_formats() {
    let mut arena = InstanceArena::new();
    let tracking = define(&mut arena, target_ref(OnDestroy::Clear));
    let root = folder(&mut arena, "Root", None);
    let holder = folder(&mut arena, "Holder", Some(root));
    let target = model(&mut arena, "Target", Some(root));
    arena.set_parent(holder, None).unwrap();
    arena.set_parent(holder, Some(root)).unwrap();
    arena
        .add_component(holder, tracking, &[("Target", ref_value(Some(target)))])
        .unwrap();
    for (format, mut loaded) in [
        (
            "astx",
            serialize::load_astx(&serialize::save_astx(&arena).unwrap()).unwrap(),
        ),
        (
            "json",
            place::load_place(&place::save_place(&arena).unwrap()).unwrap(),
        ),
    ] {
        let key = define(&mut loaded, target_ref(OnDestroy::Clear));
        let find = |name: &str| {
            loaded
                .iter()
                .find(|node| node.name == name)
                .map(|node| node.id)
                .unwrap()
        };
        let (holder, target) = (find("Holder"), find("Target"));
        assert_eq!(
            loaded.component_value(holder, key, 0),
            Some(ref_value(Some(target))),
            "{format}"
        );
        assert_eq!(
            loaded.referencing(target, key, None),
            vec![holder],
            "{format}"
        );
        loaded.check_invariants().unwrap();
        if format == "astx" {
            assert_eq!(
                serialize::save_astx(&loaded).unwrap(),
                serialize::save_astx(
                    &serialize::load_astx(&serialize::save_astx(&loaded).unwrap()).unwrap()
                )
                .unwrap()
            )
        }
    }
    let alone = serialize::save_astx_subtree(&arena, holder).unwrap();
    let mut loaded = serialize::load_astx(&alone).unwrap();
    let key = define(&mut loaded, target_ref(OnDestroy::Clear));
    let holder = loaded.iter().find(|node| node.name == "Holder").unwrap().id;
    assert_eq!(
        loaded.component_value(holder, key, 0),
        Some(ref_value(None))
    );
}

#[test]
fn clone_remaps_internal_references() {
    let mut arena = InstanceArena::new();
    let tracking = define(&mut arena, target_ref(OnDestroy::Clear));
    let squad = model(&mut arena, "Squad", None);
    let leader = model(&mut arena, "Leader", Some(squad));
    let follower = folder(&mut arena, "Follower", Some(squad));
    let outside = model(&mut arena, "Outside", None);
    let scout = folder(&mut arena, "Scout", Some(squad));
    arena
        .add_component(follower, tracking, &[("Target", ref_value(Some(leader)))])
        .unwrap();
    arena
        .add_component(scout, tracking, &[("Target", ref_value(Some(outside)))])
        .unwrap();
    let copy = arena.clone_subtree(squad).unwrap();
    let find =
        |arena: &InstanceArena, name: &str| arena.find_first_child(copy, name, false).unwrap();
    let (leader_copy, follower_copy, scout_copy) = (
        find(&arena, "Leader"),
        find(&arena, "Follower"),
        find(&arena, "Scout"),
    );
    assert_eq!(
        arena.component_value(follower_copy, tracking, 0),
        Some(ref_value(Some(leader_copy)))
    );
    assert_eq!(
        arena.component_value(scout_copy, tracking, 0),
        Some(ref_value(Some(outside)))
    );
    assert_eq!(
        arena.referencing(outside, tracking, None),
        vec![scout, scout_copy]
    );
    arena.check_invariants().unwrap();
}

#[test]
fn graft_remaps_and_settles_references() {
    let mut source = InstanceArena::new();
    define(&mut source, target_ref(OnDestroy::Clear));
    let tracking = source.component_key("Tracking").unwrap();
    let squad = model(&mut source, "Squad", None);
    let leader = model(&mut source, "Leader", Some(squad));
    let follower = folder(&mut source, "Follower", Some(squad));
    let beacon = model(&mut source, "Beacon", None);
    source.set_unique_id(beacon, Some(0xBEAC0)).unwrap();
    let scout = folder(&mut source, "Scout", Some(squad));
    source
        .add_component(follower, tracking, &[("Target", ref_value(Some(leader)))])
        .unwrap();
    source
        .add_component(scout, tracking, &[("Target", ref_value(Some(beacon)))])
        .unwrap();

    for (external, beacon_here) in [(ExternalRefs::Clear, false), (ExternalRefs::Resolve, true)] {
        let mut place = InstanceArena::new();
        let key = define(&mut place, target_ref(OnDestroy::Clear));
        let root = folder(&mut place, "World", None);
        let local_beacon = model(&mut place, "Beacon", Some(root));
        place.set_unique_id(local_beacon, Some(0xBEAC0)).unwrap();
        let copy = place
            .graft_subtree_with(&source, squad, root, false, external)
            .unwrap();
        let find = |name: &str| place.find_first_child(copy, name, false).unwrap();
        assert_eq!(
            place.component_value(find("Follower"), key, 0),
            Some(ref_value(Some(find("Leader"))))
        );
        assert_eq!(
            place.component_value(find("Scout"), key, 0),
            Some(ref_value(beacon_here.then_some(local_beacon))),
            "{external:?}"
        );
        place.check_invariants().unwrap();
    }
}

#[test]
fn on_destroy_clear_nils_reference_and_emits_event() {
    let mut arena = InstanceArena::new();
    let tracking = define(&mut arena, target_ref(OnDestroy::Clear));
    arena.observe_component(tracking);
    let turret = folder(&mut arena, "Turret", None);
    let zombie = model(&mut arena, "Zombie", None);
    arena
        .add_component(turret, tracking, &[("Target", ref_value(Some(zombie)))])
        .unwrap();
    arena.drain_events();
    arena.destroy(zombie).unwrap();
    assert_eq!(
        arena.component_value(turret, tracking, 0),
        Some(ref_value(None))
    );
    assert!(arena.referencing(zombie, tracking, None).is_empty());
    assert!(
        arena
            .drain_events()
            .iter()
            .any(|event| event.target == turret
                && event.kind == InstanceEventKind::ComponentChanged(tracking, 0))
    );
    arena.check_invariants().unwrap();
}

#[test]
fn on_destroy_remove_removes_dependents() {
    let mut arena = InstanceArena::new();
    let tracking = define(&mut arena, target_ref(OnDestroy::Remove));
    let aiming = define(
        &mut arena,
        ComponentDef::new("Aiming")
            .field(FieldDef::number("Spread", 1.0))
            .requires("Tracking"),
    );
    let health = define(&mut arena, health());
    let turret = folder(&mut arena, "Turret", None);
    let zombie = model(&mut arena, "Zombie", None);
    arena.add_component(turret, aiming, &[]).unwrap();
    arena
        .set_component_field(turret, tracking, 0, ref_value(Some(zombie)))
        .unwrap();
    arena.add_component(turret, health, &[]).unwrap();
    arena.destroy(zombie).unwrap();
    assert!(!arena.has_component(turret, tracking));
    assert!(!arena.has_component(turret, aiming));
    assert!(arena.has_component(turret, health));
    assert!(arena.live(turret).is_some());
    arena.check_invariants().unwrap();
}

#[test]
fn destroy_cascades_through_references() {
    let mut arena = InstanceArena::new();
    let tracking = define(&mut arena, target_ref(OnDestroy::Destroy));
    let world = folder(&mut arena, "World", None);
    let ship = model(&mut arena, "Ship", Some(world));
    let missile = folder(&mut arena, "Missile", Some(world));
    let flare = folder(&mut arena, "Flare", Some(world));
    let bystander = folder(&mut arena, "Bystander", Some(world));
    arena
        .add_component(missile, tracking, &[("Target", ref_value(Some(ship)))])
        .unwrap();
    arena
        .add_component(flare, tracking, &[("Target", ref_value(Some(missile)))])
        .unwrap();
    arena.add_component(bystander, tracking, &[]).unwrap();
    arena.destroy(ship).unwrap();
    assert!(arena.live(missile).is_none());
    assert!(arena.live(flare).is_none());
    assert!(arena.live(bystander).is_some());
    arena.check_invariants().unwrap();
    arena.drain_events();
    arena.drain_events();
    assert!(arena.components().referrers(ship).is_empty());
    assert!(arena.components().referrers(missile).is_empty());
    arena.check_invariants().unwrap();
}

#[test]
fn cascade_across_graft_and_undo() {
    let definitions = |arena: &mut InstanceArena| {
        define(arena, target_ref(OnDestroy::Destroy));
        define(
            arena,
            ComponentDef::new("Shielded").field(FieldDef::reference("By", None, OnDestroy::Remove)),
        );
        define(
            arena,
            ComponentDef::new("Watching").field(FieldDef::reference(
                "Subject",
                None,
                OnDestroy::Clear,
            )),
        );
    };
    let mut clipboard = InstanceArena::new();
    definitions(&mut clipboard);
    let (tracking, shielded, watching) = (
        clipboard.component_key("Tracking").unwrap(),
        clipboard.component_key("Shielded").unwrap(),
        clipboard.component_key("Watching").unwrap(),
    );
    let scene = model(&mut clipboard, "Scene", None);
    let ship = model(&mut clipboard, "Ship", Some(scene));
    let missile = folder(&mut clipboard, "Missile", Some(scene));
    let tower = folder(&mut clipboard, "Tower", Some(scene));
    let camera = folder(&mut clipboard, "Camera", Some(scene));
    clipboard
        .add_component(missile, tracking, &[("Target", ref_value(Some(ship)))])
        .unwrap();
    clipboard
        .add_component(tower, shielded, &[("By", ref_value(Some(missile)))])
        .unwrap();
    clipboard
        .add_component(camera, watching, &[("Subject", ref_value(Some(missile)))])
        .unwrap();

    let check = |place: &mut InstanceArena, scene: InstanceId| {
        let (tracking, shielded, watching) = (
            place.component_key("Tracking").unwrap(),
            place.component_key("Shielded").unwrap(),
            place.component_key("Watching").unwrap(),
        );
        let find =
            |place: &InstanceArena, name: &str| place.find_first_child(scene, name, false).unwrap();
        let (ship, missile, tower, camera) = (
            find(place, "Ship"),
            find(place, "Missile"),
            find(place, "Tower"),
            find(place, "Camera"),
        );
        assert_eq!(
            place.component_value(missile, tracking, 0),
            Some(ref_value(Some(ship)))
        );
        place.destroy(ship).unwrap();
        assert!(place.live(missile).is_none());
        assert!(!place.has_component(tower, shielded));
        assert_eq!(
            place.component_value(camera, watching, 0),
            Some(ref_value(None))
        );
        place.check_invariants().unwrap();
    };

    let mut place = InstanceArena::new();
    definitions(&mut place);
    let root = folder(&mut place, "World", None);
    let pasted = place.graft_subtree(&clipboard, scene, root).unwrap();
    let snapshot = serialize::save_astx(&place).unwrap();
    check(&mut place, pasted);

    let mut restored = serialize::load_astx(&snapshot).unwrap();
    definitions(&mut restored);
    let scene = restored
        .iter()
        .find(|node| node.name == "Scene")
        .unwrap()
        .id;
    check(&mut restored, scene);
}

#[test]
fn within_matches_descendants_and_tracks_moves() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health());
    let arena_folder = folder(&mut arena, "Arena", None);
    let lobby = folder(&mut arena, "Lobby", None);
    let a = model(&mut arena, "A", Some(arena_folder));
    let b = model(&mut arena, "B", Some(a));
    let c = model(&mut arena, "C", Some(lobby));
    for id in [arena_folder, a, b, c] {
        arena.add_component(id, health, &[]).unwrap();
    }
    let mut query = Query::new([health]).within(arena_folder);
    assert_eq!(query.collect(&arena).unwrap(), vec![a, b]);
    arena.set_parent(c, Some(a)).unwrap();
    assert_eq!(query.collect(&arena).unwrap(), vec![a, b, c]);
    arena.set_parent(a, Some(lobby)).unwrap();
    assert!(query.collect(&arena).unwrap().is_empty());
    arena.check_invariants().unwrap();
}

#[test]
fn up_yields_nearest_ancestor_row() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health());
    let weapon = define(
        &mut arena,
        ComponentDef::new("Weapon").field(FieldDef::number("Damage", 10.0)),
    );
    let squad = model(&mut arena, "Squad", None);
    let soldier = model(&mut arena, "Soldier", Some(squad));
    let hand = folder(&mut arena, "Hand", Some(soldier));
    let sword = folder(&mut arena, "Sword", Some(hand));
    let dropped = folder(&mut arena, "Dropped", None);
    arena
        .add_component(squad, health, &[("Current", FieldValue::Float(1.0))])
        .unwrap();
    arena
        .add_component(soldier, health, &[("Current", FieldValue::Float(60.0))])
        .unwrap();
    arena.add_component(sword, weapon, &[]).unwrap();
    arena.add_component(dropped, weapon, &[]).unwrap();

    let mut query = Query::new([weapon]).up(health);
    let rows: Vec<(InstanceId, InstanceId, FieldValue)> = query
        .iter(&arena)
        .unwrap()
        .map(|row| (row.id, row.up(0).0, row.up_get(0, 0)))
        .collect();
    assert_eq!(rows, vec![(sword, soldier, FieldValue::Float(60.0))]);

    arena.remove_component(soldier, health).unwrap();
    let holders: Vec<InstanceId> = query.iter(&arena).unwrap().map(|row| row.up(0).0).collect();
    assert_eq!(holders, vec![squad]);
    arena.set_parent(sword, Some(dropped)).unwrap();
    assert_eq!(query.count(&arena).unwrap(), 0);
    arena.check_invariants().unwrap();
}

#[test]
fn composition_messages_pinned() {
    let s = |c: &str| c.to_owned();
    let cases: Vec<(ComponentError, &str)> = vec![
        (
            ComponentError::Requirement {
                component: s("Regen"),
                required: s("Vitality"),
                cause: Box::new(ComponentError::Undefined {
                    component: s("Vitality"),
                }),
            },
            "Regen requires Vitality (the `requires` option), which cannot be added with it: \
             Vitality has no definition in this place: its saved values are kept, but nothing can \
             read or write them until a ComponentDefinition named Vitality defines it again",
        ),
        (
            ComponentError::RequiredBy {
                component: s("Vitality"),
                instance: s("Zombie"),
                by: s("Regen"),
            },
            "Vitality cannot be removed from Zombie: Regen requires it (the `requires` option of \
             Regen's definition). Remove Regen first",
        ),
        (
            ComponentError::UnknownRefClass {
                component: s("Tracking"),
                field: s("Target"),
                class: s("Zombie"),
            },
            "Tracking.Target may point only at a \"Zombie\", and there is no class of that name. \
             Use a class name such as \"Object\" or \"Folder\", or leave it out to allow any \
             instance",
        ),
        (
            ComponentError::RefClass {
                component: s("Tracking"),
                field: s("Target"),
                class: s("Object"),
                target: s("Crate"),
                target_class: s("Folder"),
            },
            "Tracking.Target may point only at an Object, and Crate is a Folder. Point it at an \
             Object, or widen the field's class in its definition",
        ),
        (
            ComponentError::RefDestroyed {
                component: s("Tracking"),
                field: s("Target"),
                target: s("Zombie"),
            },
            "Tracking.Target cannot point at Zombie: it has been destroyed. Point it at a live \
             instance, or set it to nil",
        ),
    ];
    for (error, text) in cases {
        assert_eq!(error.to_string(), text);
    }
}
