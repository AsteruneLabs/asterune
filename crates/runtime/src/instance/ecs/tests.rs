mod composition;
mod model;

use super::*;
use crate::instance::{
    ArenaError, ClassId, ComponentClass, InstanceArena, InstanceComponent, InstanceEventKind,
    InstanceId, InstanceNode,
};
use crate::phase;
use crate::phase::PhaseGuard;
use crate::place::PLACE_FORMAT_VERSION;
use crate::world::World;
use crate::{place, serialize};

fn health_def() -> ComponentDef {
    ComponentDef::new("Vitality")
        .field(
            FieldDef::number("Current", 100.0)
                .min(0.0)
                .doc("Hit points left"),
        )
        .field(FieldDef::number("Max", 100.0).min(1.0))
        .field(FieldDef::number("Regen", 0.0).doc("Hit points per second"))
}

fn define(arena: &mut InstanceArena, def: ComponentDef) -> ComponentKey {
    arena.define_component(def).unwrap().0
}

fn folder(arena: &mut InstanceArena, name: &str) -> InstanceId {
    arena.allocate(ClassId::Folder, name, InstanceComponent::None)
}

fn number(value: f64) -> FieldValue {
    FieldValue::Float(value)
}

fn world_with_part() -> (World, InstanceId) {
    let mut world = World::new();
    let part = world.spawn(crate::world_api::Object::block());
    let world_root = world.world_root_id();
    world
        .instances_mut()
        .set_parent(part, Some(world_root))
        .unwrap();
    world.instances_mut().drain_events();
    (world, part)
}

#[cfg(target_pointer_width = "64")]
#[test]
fn instance_node_stays_within_memory_budget() {
    assert!(std::mem::size_of::<InstanceNode>() <= 600);
    assert!(
        std::mem::size_of::<InstanceNode>() + std::mem::size_of::<crate::gui::TextProperties>()
            <= 800,
        "a text label including its optional payload must also shrink"
    );
}

#[test]
fn component_add_read_write_remove() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let zombie = folder(&mut arena, "Zombie");
    assert!(!arena.has_component(zombie, health));

    assert_eq!(
        arena.add_component(zombie, health, &[("Max", number(150.0))]),
        Ok(true)
    );
    assert!(arena.has_component(zombie, health));
    assert_eq!(
        arena.component_values(zombie, health),
        Some(vec![number(100.0), number(150.0), number(0.0)])
    );
    assert_eq!(
        arena.add_component(zombie, health, &[("Current", number(40.0))]),
        Ok(false)
    );
    assert_eq!(arena.component_value(zombie, health, 0), Some(number(40.0)));
    assert_eq!(
        arena.component_value(zombie, health, 1),
        Some(number(150.0))
    );

    assert_eq!(
        arena.set_component_field_named(zombie, health, "Regen", FieldValue::Int(2)),
        Ok(true)
    );
    assert_eq!(arena.component_value(zombie, health, 2), Some(number(2.0)));
    let tick = arena.components().tick();
    assert_eq!(
        arena.set_component_field(zombie, health, 2, number(2.0)),
        Ok(false)
    );
    assert_eq!(arena.components().tick(), tick);

    assert_eq!(arena.component_keys_of(zombie), vec![health]);
    assert_eq!(arena.remove_component(zombie, health), Ok(true));
    assert_eq!(arena.remove_component(zombie, health), Ok(false));
    assert!(!arena.has_component(zombie, health));
    assert_eq!(
        arena.set_component_field(zombie, health, 0, number(1.0)),
        Err(ComponentError::NotPresent {
            component: "Vitality".into(),
            instance: "Zombie".into(),
        })
    );
    arena.check_invariants().unwrap();
}

#[test]
fn component_writes_checked_and_clamped() {
    let mut arena = InstanceArena::new();
    let def = ComponentDef::new("Brain")
        .field(FieldDef::number("Fear", 0.5).min(0.0).max(1.0))
        .field(FieldDef::integer("Kills", 0).min(0.0))
        .field(FieldDef::enumeration(
            "Mode",
            &["Idle", "Chase", "Flee"],
            None,
        ))
        .field(FieldDef::string("Note", "").max_length(4))
        .field(FieldDef::engine_enum(
            "Material",
            "Material",
            Some("Plastic"),
        ))
        .field(FieldDef::vector3("Home", [0.0; 3]));
    let brain = define(&mut arena, def);
    let npc = folder(&mut arena, "Npc");
    arena.add_component(npc, brain, &[]).unwrap();

    arena
        .set_component_field(npc, brain, 0, number(7.0))
        .unwrap();
    assert_eq!(
        arena.component_value(npc, brain, 0),
        Some(number(1.0)),
        "clamped to max"
    );
    arena
        .set_component_field(npc, brain, 0, number(-3.0))
        .unwrap();
    assert_eq!(
        arena.component_value(npc, brain, 0),
        Some(number(0.0)),
        "clamped to min"
    );
    assert!(matches!(
        arena.set_component_field(npc, brain, 0, number(f64::NAN)),
        Err(ComponentError::NotFinite { .. })
    ));

    arena
        .set_component_field(npc, brain, 1, number(3.0))
        .unwrap();
    assert_eq!(
        arena.component_value(npc, brain, 1),
        Some(FieldValue::Int(3))
    );
    assert!(matches!(
        arena.set_component_field(npc, brain, 1, number(3.5)),
        Err(ComponentError::NotInteger { .. })
    ));
    arena
        .set_component_field(npc, brain, 1, FieldValue::Int(-4))
        .unwrap();
    assert_eq!(
        arena.component_value(npc, brain, 1),
        Some(FieldValue::Int(0))
    );

    assert_eq!(
        arena.component_value(npc, brain, 2),
        Some(FieldValue::Enum("Idle".into()))
    );
    arena
        .set_component_field(npc, brain, 2, FieldValue::String("Chase".into()))
        .unwrap();
    assert_eq!(
        arena.component_value(npc, brain, 2),
        Some(FieldValue::Enum("Chase".into()))
    );
    assert!(matches!(
        arena.set_component_field(npc, brain, 2, FieldValue::String("Dance".into())),
        Err(ComponentError::NotAMember { .. })
    ));

    assert!(matches!(
        arena.set_component_field(npc, brain, 3, FieldValue::String("toolong".into())),
        Err(ComponentError::TooLong { length: 7, .. })
    ));
    assert_eq!(
        arena.component_value(npc, brain, 4),
        Some(FieldValue::Enum("Plastic".into()))
    );
    arena
        .set_component_field(npc, brain, 4, FieldValue::Enum("Glow".into()))
        .unwrap();
    assert!(matches!(
        arena.set_component_field(npc, brain, 5, number(1.0)),
        Err(ComponentError::WrongType { .. })
    ));
    let other = folder(&mut arena, "Other");
    assert!(
        arena
            .add_component(
                other,
                brain,
                &[("Fear", number(0.2)), ("Kills", number(0.5))]
            )
            .is_err()
    );
    assert!(!arena.has_component(other, brain));
    arena.check_invariants().unwrap();
}

#[test]
fn invalid_definitions_rejected() {
    let mut arena = InstanceArena::new();
    let refuse = |def: ComponentDef| InstanceArena::new().define_component(def).unwrap_err();
    assert!(matches!(
        refuse(ComponentDef::new("Marker")),
        ComponentError::NoFields { .. }
    ));
    let mut wide = ComponentDef::new("Wide");
    for index in 0..65 {
        wide = wide.field(FieldDef::boolean(&format!("F{index}"), false));
    }
    assert_eq!(
        refuse(wide),
        ComponentError::TooManyFields {
            component: "Wide".into(),
            count: 65
        }
    );
    assert!(matches!(
        refuse(ComponentDef::new("Bad Name").field(FieldDef::boolean("On", false))),
        ComponentError::InvalidName { .. }
    ));
    assert!(matches!(
        refuse(
            ComponentDef::new("Twice")
                .field(FieldDef::boolean("On", false))
                .field(FieldDef::number("On", 0.0))
        ),
        ComponentError::DuplicateField { .. }
    ));
    assert!(matches!(
        refuse(ComponentDef::new("Range").field(FieldDef::number("Hp", -1.0).min(0.0))),
        ComponentError::BadDefault { .. }
    ));
    assert!(matches!(
        refuse(
            ComponentDef::new("Where")
                .field(FieldDef::boolean("On", false))
                .on(["Nope"])
        ),
        ComponentError::UnknownClass { .. }
    ));
    let mut widest = ComponentDef::new("Widest");
    for index in 0..64 {
        widest = widest.field(FieldDef::boolean(&format!("F{index}"), false));
    }
    let key = define(&mut arena, widest);
    let instance = folder(&mut arena, "Wide");
    arena.add_component(instance, key, &[]).unwrap();
    arena
        .set_component_field(instance, key, 63, FieldValue::Bool(true))
        .unwrap();
    assert_eq!(arena.take_component_dirty(key), vec![(instance, u64::MAX)]);
    arena.check_invariants().unwrap();
}

#[test]
fn component_write_preserves_arena_revision() {
    let (mut world, part) = world_with_part();
    let arena = world.instances_mut();
    let health = define(arena, health_def());
    arena.add_component(part, health, &[]).unwrap();
    let before = (
        arena.global_mutation_revision(),
        arena.mutation_revision(part),
        arena.topology_revision(),
        arena.class_revision(ComponentClass::Object),
        arena.collision_revision(),
        arena.animation_revision(),
    );
    let log = arena.global_mutation_revision();
    for step in 0..10 {
        arena
            .set_component_field(part, health, 0, number(step as f64))
            .unwrap();
    }
    arena
        .add_component(part, health, &[("Regen", number(1.0))])
        .unwrap();
    arena.remove_component(part, health).unwrap();
    let after = (
        arena.global_mutation_revision(),
        arena.mutation_revision(part),
        arena.topology_revision(),
        arena.class_revision(ComponentClass::Object),
        arena.collision_revision(),
        arena.animation_revision(),
    );
    assert_eq!(
        before, after,
        "a health tick must not rebuild the physics mirror"
    );
    assert_eq!(arena.objects_written_since(log).unwrap().count(), 0);
    assert!(
        arena.drain_events().is_empty(),
        "and it queues no instance event"
    );
    arena.check_invariants().unwrap();
}

#[test]
fn component_rows_follow_tombstones() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let root = folder(&mut arena, "Root");
    let zombie = folder(&mut arena, "Zombie");
    let arm = folder(&mut arena, "Arm");
    arena.set_parent(zombie, Some(root)).unwrap();
    arena.set_parent(arm, Some(zombie)).unwrap();
    arena
        .add_component(zombie, health, &[("Current", number(12.0))])
        .unwrap();
    arena.add_component(arm, health, &[]).unwrap();
    arena.drain_events();
    let mut reader = RemovedReader::new(health);
    assert_eq!(reader.read(&arena), Ok(vec![]));
    let mut query = Query::new([health]);
    assert_eq!(query.collect(&arena), Ok(vec![zombie, arm]));

    arena.destroy(zombie).unwrap();
    assert_eq!(reader.read(&arena), Ok(vec![zombie, arm]));
    assert!(
        !arena.has_component(zombie, health),
        "a tombstone is unreadable"
    );
    assert_eq!(arena.component_value(zombie, health, 0), None);
    assert_eq!(
        query.collect(&arena),
        Ok(vec![]),
        "no query yields a tombstone"
    );
    arena.set_lifecycle_subject(Some(zombie));
    assert_eq!(arena.component_value(zombie, health, 0), Some(number(12.0)));
    assert!(arena.has_component(arm, health));
    assert_eq!(query.collect(&arena), Ok(vec![]), "not even then");
    assert_eq!(
        arena.set_component_field(zombie, health, 0, number(1.0)),
        Err(ComponentError::Missing),
        "and nothing writes to a tombstone"
    );
    assert_eq!(
        arena.remove_component(zombie, health),
        Err(ComponentError::Missing)
    );
    arena.set_lifecycle_subject(None);
    arena.check_invariants().unwrap();

    arena.drain_events();
    assert_eq!(arena.components().row_count(health), 2);
    arena.drain_events();
    assert_eq!(arena.components().row_count(health), 0);
    arena.check_invariants().unwrap();
    let fresh = folder(&mut arena, "Fresh");
    assert!(!arena.has_component(fresh, health));
    assert_eq!(
        reader.read(&arena),
        Ok(vec![]),
        "a reclaim logs nothing more"
    );
    arena.check_invariants().unwrap();
}

#[test]
fn roll_back_removes_rows() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let kept = folder(&mut arena, "Kept");
    arena.add_component(kept, health, &[]).unwrap();
    let mut reader = RemovedReader::new(health);
    reader.read(&arena).unwrap();

    let checkpoint = arena.checkpoint();
    let doomed = folder(&mut arena, "Doomed");
    arena.set_parent(doomed, Some(kept)).unwrap();
    arena.add_component(doomed, health, &[]).unwrap();
    let transient = folder(&mut arena, "Transient");
    arena.add_component(transient, health, &[]).unwrap();
    arena.destroy(transient).unwrap();
    arena.roll_back(checkpoint);

    assert_eq!(arena.components().row_count(health), 1);
    assert_eq!(reader.read(&arena), Ok(vec![]), "they never existed");
    assert_eq!(Query::new([health]).collect(&arena), Ok(vec![kept]));
    arena.check_invariants().unwrap();
}

#[test]
fn clone_copies_current_rows() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let model = folder(&mut arena, "Object");
    let kept = folder(&mut arena, "Kept");
    let skipped = folder(&mut arena, "Skipped");
    arena.set_parent(kept, Some(model)).unwrap();
    arena.set_parent(skipped, Some(model)).unwrap();
    arena.get_mut(skipped).unwrap().archivable = false;
    for id in [model, kept, skipped] {
        arena
            .add_component(id, health, &[("Current", number(7.0))])
            .unwrap();
    }
    let mut added = Query::new([health]).added(health);
    assert_eq!(added.count(&arena), Ok(3));

    let copy = arena.clone_subtree(model).unwrap();
    let copied_children = arena.children(copy);
    assert_eq!(copied_children.len(), 1, "Archivable = false is not cloned");
    assert_eq!(arena.component_value(copy, health, 0), Some(number(7.0)));
    assert_eq!(
        arena.component_value(copied_children[0], health, 0),
        Some(number(7.0))
    );
    assert_eq!(
        added.collect(&arena),
        Ok(vec![copy, copied_children[0]]),
        "the copies are new rows"
    );
    arena
        .set_component_field(copy, health, 0, number(1.0))
        .unwrap();
    assert_eq!(arena.component_value(model, health, 0), Some(number(7.0)));
    arena.check_invariants().unwrap();
}

#[test]
fn graft_carries_rows_by_name() {
    let mut source = InstanceArena::new();
    let poison = define(
        &mut source,
        ComponentDef::new("Poison").field(FieldDef::number("Dps", 3.0)),
    );
    let health = define(&mut source, health_def());
    let model = folder(&mut source, "Object");
    source
        .add_component(model, health, &[("Current", number(55.0))])
        .unwrap();
    source
        .add_component(model, poison, &[("Dps", number(9.0))])
        .unwrap();

    let mut destination = InstanceArena::new();
    for unrelated in ["Armor", "Shield"] {
        define(
            &mut destination,
            ComponentDef::new(unrelated).field(FieldDef::number("Value", 1.0)),
        );
    }
    let local_health = define(&mut destination, health_def());
    assert_ne!(local_health, health, "keys are per arena");
    let parent = folder(&mut destination, "Parent");
    let copy = destination.graft_subtree(&source, model, parent).unwrap();
    assert_eq!(
        destination.component_value(copy, local_health, 0),
        Some(number(55.0))
    );
    assert_eq!(
        destination.orphan_components_of(copy),
        vec!["Poison".to_owned()]
    );
    assert_eq!(
        destination.orphan_component_json(copy, destination.component_key("Poison").unwrap()),
        Some(r#"{"Dps":{"t":"Float","v":9.0}}"#)
    );
    let key = destination.component_key("Poison").unwrap();
    assert_eq!(
        destination.add_component(copy, key, &[]),
        Err(ComponentError::Undefined {
            component: "Poison".into()
        })
    );
    destination.check_invariants().unwrap();

    define(
        &mut destination,
        ComponentDef::new("Poison").field(FieldDef::number("Dps", 3.0)),
    );
    assert_eq!(destination.component_value(copy, key, 0), Some(number(9.0)));
    assert!(destination.orphan_components_of(copy).is_empty());
    destination.check_invariants().unwrap();
}

#[test]
fn class_rule_enforced_everywhere() {
    let (mut world, part) = world_with_part();
    let arena = world.instances_mut();
    let buoyant = define(
        arena,
        ComponentDef::new("Buoyant")
            .field(FieldDef::number("Density", 0.5))
            .on(["Object"]),
    );
    let folder_id = folder(arena, "Folder");
    assert_eq!(
        arena.add_component(folder_id, buoyant, &[]),
        Err(ComponentError::ClassNotAllowed {
            component: "Buoyant".into(),
            class: "Folder".into(),
            allowed: "Object".into(),
        })
    );
    assert_eq!(
        arena.add_component(part, buoyant, &[]),
        Ok(true),
        "subclasses count"
    );

    let mut source = InstanceArena::new();
    let foreign = define(
        &mut source,
        ComponentDef::new("Buoyant").field(FieldDef::number("Density", 0.5)),
    );
    let crate_ = folder(&mut source, "Crate");
    source
        .add_component(crate_, foreign, &[("Density", number(0.9))])
        .unwrap();
    let world_root = world.world_root_id();
    let arena = world.instances_mut();
    let copy = arena.graft_subtree(&source, crate_, world_root).unwrap();
    assert!(!arena.has_component(copy, buoyant));
    assert_eq!(arena.orphan_components_of(copy), vec!["Buoyant".to_owned()]);
    assert!(matches!(
        arena.add_component(copy, buoyant, &[]),
        Err(ComponentError::ClassNotAllowed { .. })
    ));
    arena.check_invariants().unwrap();
    let (_, report) = arena
        .define_component(
            ComponentDef::new("Buoyant")
                .field(FieldDef::number("Density", 0.5))
                .on(["Sound"]),
        )
        .unwrap();
    assert_eq!(report.disallowed, 2);
    assert!(!arena.has_component(part, buoyant));
    arena.check_invariants().unwrap();
}

#[test]
fn parallel_phase_rejects_component_writes() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let zombie = folder(&mut arena, "Zombie");
    arena.add_component(zombie, health, &[]).unwrap();
    let _ = phase::drain_datamodel_writes();
    {
        let _phase = PhaseGuard::parallel();
        let refused = ComponentError::ParallelPhase {
            component: "Vitality".into(),
        };
        assert_eq!(
            arena.set_component_field(zombie, health, 0, number(1.0)),
            Err(refused.clone())
        );
        assert_eq!(arena.remove_component(zombie, health), Err(refused.clone()));
        assert_eq!(
            arena.add_component(zombie, health, &[]),
            Err(refused.clone())
        );
        assert_eq!(arena.define_component(health_def()).unwrap_err(), refused);
        assert_eq!(
            arena.component_value(zombie, health, 0),
            Some(number(100.0))
        );
        assert_eq!(Query::new([health]).collect(&arena), Ok(vec![zombie]));
        let (writes, _) = phase::drain_datamodel_writes();
        assert_eq!(writes, vec!["Vitality (a component)".to_owned()]);
    }
    assert_eq!(
        arena.set_component_field(zombie, health, 0, number(1.0)),
        Ok(true)
    );
    arena.check_invariants().unwrap();
}

fn round_trips(arena: &InstanceArena) -> Vec<(&'static str, InstanceArena)> {
    let astx = serialize::save_astx(arena).unwrap();
    let json = place::save_place(arena).unwrap();
    vec![
        ("astx", serialize::load_astx(&astx).unwrap()),
        ("json", place::load_place(&json).unwrap()),
    ]
}

#[test]
fn components_round_trip_all_formats_byte_identical() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let brain = define(
        &mut arena,
        ComponentDef::new("Brain")
            .field(FieldDef::enumeration(
                "Mode",
                &["Idle", "Chase"],
                Some("Chase"),
            ))
            .field(FieldDef::integer("Kills", 3))
            .field(FieldDef::color("Eyes", [1.0, 0.0, 0.0]))
            .field(FieldDef::udim2("Bar", (0.5, 4), (0.0, 10)))
            .field(FieldDef::transform(
                "Post",
                [1.0, 2.0, 3.0],
                [0.0, 0.0, 0.0, 1.0],
            )),
    );
    let root = folder(&mut arena, "Root");
    let zombie = folder(&mut arena, "Zombie");
    let plain = folder(&mut arena, "Plain");
    arena.set_parent(zombie, Some(root)).unwrap();
    arena.set_parent(plain, Some(root)).unwrap();
    arena
        .add_component(zombie, health, &[("Current", number(33.5))])
        .unwrap();
    arena.add_component(zombie, brain, &[]).unwrap();
    arena.add_tag(zombie, "Enemy").unwrap();
    let saved_astx = serialize::save_astx(&arena).unwrap();
    let saved_json = place::save_place(&arena).unwrap();
    assert!(
        saved_json
            .contains(r#""Brain": {"Bar":{"t":"UDim2","v":{"x":[0.5,4],"y":[0.0,10]}},"Eyes""#),
        "every declared field is written, sorted by name: {saved_json}"
    );
    let original = zombie;
    let brain_values = arena.component_values(original, brain);

    for (format, mut loaded) in round_trips(&arena) {
        loaded.check_invariants().unwrap();
        let zombie = loaded
            .iter()
            .find(|node| node.name == "Zombie")
            .map(|node| node.id)
            .unwrap();
        assert_eq!(
            loaded.orphan_components_of(zombie),
            vec!["Brain".to_owned(), "Vitality".to_owned()],
            "{format}"
        );
        match format {
            "astx" => assert_eq!(serialize::save_astx(&loaded).unwrap(), saved_astx),
            _ => assert_eq!(place::save_place(&loaded).unwrap(), saved_json),
        }
        let health = define(&mut loaded, health_def());
        let brain_key = loaded.component_key("Brain").unwrap();
        define(
            &mut loaded,
            arena
                .components()
                .definition(brain)
                .unwrap()
                .as_ref()
                .clone(),
        );
        assert_eq!(
            loaded.component_value(zombie, health, 0),
            Some(number(33.5)),
            "{format}"
        );
        assert_eq!(
            loaded.component_values(zombie, brain_key),
            brain_values,
            "{format}"
        );
        let plain = loaded.iter().find(|node| node.name == "Plain").unwrap().id;
        assert!(loaded.component_keys_of(plain).is_empty());
        match format {
            "astx" => assert_eq!(serialize::save_astx(&loaded).unwrap(), saved_astx),
            _ => assert_eq!(place::save_place(&loaded).unwrap(), saved_json),
        }
        loaded.check_invariants().unwrap();
    }
}

#[test]
fn unused_definition_save_unchanged() {
    let mut arena = InstanceArena::new();
    let root = folder(&mut arena, "Root");
    let child = folder(&mut arena, "Child");
    arena.set_parent(child, Some(root)).unwrap();
    let before = (
        serialize::save_astx(&arena).unwrap(),
        place::save_place(&arena).unwrap(),
    );
    let health = define(&mut arena, health_def());
    arena.add_component(child, health, &[]).unwrap();
    arena.remove_component(child, health).unwrap();
    let after = (
        serialize::save_astx(&arena).unwrap(),
        place::save_place(&arena).unwrap(),
    );
    assert!(before == after, "no rows, no column");
    arena.check_invariants().unwrap();
}

#[test]
fn orphan_rows_resave_unchanged() {
    let place = r#"{
  "version": PLACE_VERSION,
  "instances": [
    {
      "id": 1,
      "class": "Folder",
      "name": "Crate",
      "archivable": true,
      "parent": null,
      "component": { "kind": "None" },
      "components": {"Loot":{ "Gold" : {"t":"Int","v":1e0},"Future":{"t":"List","v":[7]}}}
    }
  ]
}"#
    .replace("PLACE_VERSION", &PLACE_FORMAT_VERSION.to_string());
    let mut arena = place::load_place(&place).unwrap();
    let raw = r#"{ "Gold" : {"t":"Int","v":1e0},"Future":{"t":"List","v":[7]}}"#;
    let key = arena.component_key("Loot").unwrap();
    assert_eq!(arena.orphan_component_json(1, key), Some(raw));
    let resaved = place::save_place(&arena).unwrap();
    assert!(resaved.contains(raw), "{resaved}");
    let astx = serialize::load_astx(&serialize::save_astx(&arena).unwrap()).unwrap();
    assert_eq!(
        astx.orphan_component_json(1, astx.component_key("Loot").unwrap()),
        Some(raw)
    );
    let (_, report) = arena
        .define_component(ComponentDef::new("Loot").field(FieldDef::integer("Gold", 0)))
        .unwrap();
    assert_eq!(report.unreadable, 1);
    assert_eq!(arena.orphan_component_json(1, key), Some(raw));
    arena.check_invariants().unwrap();
}

#[test]
fn changed_definition_migrates_rows() {
    let mut arena = InstanceArena::new();
    let v1 = ComponentDef::new("Stats")
        .field(FieldDef::integer("Level", 3))
        .field(FieldDef::number("Speed", 16.0))
        .field(FieldDef::string("Mood", "Chase"))
        .field(FieldDef::number("Hp", 80.0))
        .field(FieldDef::boolean("Old", true));
    let stats = define(&mut arena, v1);
    let npc = folder(&mut arena, "Npc");
    arena
        .add_component(npc, stats, &[("Speed", number(20.0))])
        .unwrap();
    let (added, _) = arena.component_ticks(npc, stats).unwrap();

    let v2 = ComponentDef::new("Stats")
        .field(FieldDef::number("Level", 1.0))
        .field(FieldDef::boolean("Speed", false))
        .field(FieldDef::enumeration("Mood", &["Idle", "Chase"], None))
        .field(FieldDef::number("Vitality", 100.0).renamed_from("Hp"))
        .field(FieldDef::number("Armor", 5.0));
    let (key, report) = arena.define_component(v2).unwrap();
    assert_eq!(key, stats, "a redefinition keeps the key");
    assert_eq!(report.rows, 1);
    assert_eq!(report.reset_fields, 1);
    assert_eq!(report.dropped_fields, 1);
    assert_eq!(
        arena.component_values(npc, stats),
        Some(vec![
            number(3.0),
            FieldValue::Bool(false),
            FieldValue::Enum("Chase".into()),
            number(80.0),
            number(5.0),
        ])
    );
    let (still_added, changed) = arena.component_ticks(npc, stats).unwrap();
    assert_eq!(still_added, added, "a migration does not re-add");
    assert!(changed > added);

    let mut saved = InstanceArena::new();
    let hp = define(
        &mut saved,
        ComponentDef::new("HP").field(FieldDef::number("Value", 10.0)),
    );
    let unit = folder(&mut saved, "Unit");
    saved
        .add_component(unit, hp, &[("Value", number(4.0))])
        .unwrap();
    let mut loaded = place::load_place(&place::save_place(&saved).unwrap()).unwrap();
    let (health, report) = loaded
        .define_component(
            ComponentDef::new("Vitality")
                .field(FieldDef::number("Current", 100.0).renamed_from("Value"))
                .renamed_from("HP"),
        )
        .unwrap();
    assert_eq!(report.rows, 1);
    assert_eq!(loaded.component_value(unit, health, 0), Some(number(4.0)));
    assert!(loaded.orphan_components_of(unit).is_empty());
    loaded.check_invariants().unwrap();
}

#[test]
fn undefine_preserves_values() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let zombie = folder(&mut arena, "Zombie");
    arena
        .add_component(zombie, health, &[("Current", number(9.0))])
        .unwrap();
    let saved = place::save_place(&arena).unwrap();
    let mut reader = RemovedReader::new(health);
    reader.read(&arena).unwrap();

    arena.undefine_component(health).unwrap();
    assert!(!arena.has_component(zombie, health));
    assert_eq!(
        arena.orphan_components_of(zombie),
        vec!["Vitality".to_owned()]
    );
    assert_eq!(
        reader.read(&arena),
        Ok(vec![zombie]),
        "observers hear it go"
    );
    assert_eq!(place::save_place(&arena).unwrap(), saved);
    define(&mut arena, health_def());
    assert_eq!(arena.component_value(zombie, health, 0), Some(number(9.0)));
    arena.check_invariants().unwrap();
}

#[test]
fn queries_filter_order_and_track_changes() {
    let (mut world, part) = world_with_part();
    let arena = world.instances_mut();
    let health = define(arena, health_def());
    let regen = define(
        arena,
        ComponentDef::new("Regen").field(FieldDef::number("Rate", 1.0)),
    );
    let poisoned = define(
        arena,
        ComponentDef::new("Poisoned").field(FieldDef::number("Dps", 1.0)),
    );
    let mut ids = Vec::new();
    for index in 0..6 {
        let id = folder(arena, &format!("Npc{index}"));
        arena.add_component(id, health, &[]).unwrap();
        ids.push(id);
    }
    arena.add_component(part, health, &[]).unwrap();
    arena.add_component(part, regen, &[]).unwrap();
    for &id in &ids[..3] {
        arena.add_component(id, regen, &[]).unwrap();
    }
    arena.add_component(ids[1], poisoned, &[]).unwrap();
    arena.add_tag(ids[0], "Enemy").unwrap();
    arena.add_tag(ids[2], "Enemy").unwrap();
    arena.add_tag(ids[2], "Dead").unwrap();
    arena.add_tag(part, "Enemy").unwrap();

    assert!(part < ids[0]);
    let mut both = Query::new([health, regen]);
    assert_eq!(both.collect(arena), Ok(vec![part, ids[0], ids[1], ids[2]]));
    let mut filtered = Query::new([health, regen])
        .with_tag("Enemy")
        .without_tag("Dead")
        .without(poisoned);
    assert_eq!(filtered.collect(arena), Ok(vec![part, ids[0]]));
    let mut folders = Query::new([health]).is_a("Folder");
    assert_eq!(folders.collect(arena).unwrap(), ids);
    let mut by_tag = Query::default().with_tag("Enemy").is_a("Object");
    assert_eq!(
        by_tag.collect(arena),
        Ok(vec![part]),
        "a tag drives on its own"
    );
    assert_eq!(
        Query::default().is_a("Object").collect(arena),
        Err(QueryError::NoDriver)
    );
    let mut rows = Query::new([regen, health]);
    for row in rows.iter(arena).unwrap() {
        assert_eq!(row.number(0, 0), Some(1.0));
        assert_eq!(row.get(1, 0), number(100.0));
    }

    let mut changed = Query::new([health]).changed(health);
    let mut added = Query::new([health]).added(health);
    assert_eq!(
        changed.count(arena),
        Ok(7),
        "everything is new to a new query"
    );
    assert_eq!(added.count(arena), Ok(7));
    assert_eq!(changed.count(arena), Ok(0));
    assert_eq!(added.count(arena), Ok(0));
    arena
        .set_component_field(ids[4], health, 0, number(5.0))
        .unwrap();
    let late = folder(arena, "Late");
    arena.add_component(late, health, &[]).unwrap();
    assert_eq!(changed.collect(arena), Ok(vec![ids[4], late]));
    assert_eq!(added.collect(arena), Ok(vec![late]));
    let mark = arena.components().tick();
    arena
        .set_component_field(ids[5], health, 0, number(5.0))
        .unwrap();
    let seen: Vec<InstanceId> = changed
        .iter_since(arena, mark)
        .unwrap()
        .map(|row| row.id)
        .collect();
    assert_eq!(seen, vec![ids[5]]);
    assert_eq!(
        changed.collect(arena),
        Ok(vec![ids[5]]),
        "iter_since leaves the mark"
    );

    arena.add_component(ids[3], regen, &[]).unwrap();
    assert_eq!(
        both.collect(arena),
        Ok(vec![part, ids[0], ids[1], ids[2], ids[3]])
    );
    arena.remove_component(ids[0], regen).unwrap();
    arena.remove_tag(ids[2], "Dead").unwrap();
    assert_eq!(filtered.collect(arena), Ok(vec![part, ids[2]]));
    arena.remove_component(ids[1], poisoned).unwrap();
    arena.add_tag(ids[1], "Enemy").unwrap();
    assert_eq!(filtered.collect(arena), Ok(vec![part, ids[1], ids[2]]));
    arena.destroy(ids[1]).unwrap();
    assert_eq!(filtered.collect(arena), Ok(vec![part, ids[2]]));
    assert_eq!(Query::new([poisoned]).collect(arena), Ok(vec![]));
    arena.check_invariants().unwrap();
}

#[test]
fn query_rescans_after_reload() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let zombie = folder(&mut arena, "Zombie");
    arena.add_component(zombie, health, &[]).unwrap();
    let mut changed = Query::new([health]).changed(health);
    let mut reader = RemovedReader::new(health);
    assert_eq!(changed.count(&arena), Ok(1));
    reader.read(&arena).unwrap();

    let mut reloaded = place::load_place(&place::save_place(&arena).unwrap()).unwrap();
    let key = define(&mut reloaded, health_def());
    assert_eq!(key, health);
    assert_eq!(
        changed.count(&reloaded),
        Ok(1),
        "not trusted: everything counts"
    );
    assert_eq!(changed.count(&reloaded), Ok(0));
    assert!(
        reader.read(&reloaded).is_err(),
        "and removals are reported missed"
    );
    assert_eq!(reader.read(&reloaded), Ok(vec![]));
    reloaded.check_invariants().unwrap();
}

#[test]
fn removal_log_reports_missed_removals() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let zombie = folder(&mut arena, "Zombie");
    let mut behind = RemovedReader::new(health);
    behind.read(&arena).unwrap();
    let mut current = RemovedReader::new(health);
    for round in 0..(REMOVAL_LOG_LIMIT + 10) {
        arena.add_component(zombie, health, &[]).unwrap();
        arena.remove_component(zombie, health).unwrap();
        if round % 1000 == 0 {
            assert_eq!(current.read(&arena), Ok(vec![zombie]));
        }
    }
    assert!(matches!(behind.read(&arena), Err(MissedRemovals { .. })));
    assert_eq!(
        current.read(&arena),
        Ok(vec![zombie]),
        "a reader that kept up is fine"
    );
    arena.check_invariants().unwrap();
}

#[test]
fn dirty_masks_accumulate_until_taken() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let a = folder(&mut arena, "A");
    let b = folder(&mut arena, "B");
    arena.add_component(a, health, &[]).unwrap();
    arena.add_component(b, health, &[]).unwrap();
    assert_eq!(
        arena.take_component_dirty(health),
        vec![(a, 0b111), (b, 0b111)]
    );
    assert!(arena.take_component_dirty(health).is_empty());
    arena
        .set_component_field(b, health, 2, number(3.0))
        .unwrap();
    arena
        .set_component_field(b, health, 0, number(3.0))
        .unwrap();
    arena
        .set_component_field(a, health, 1, number(100.0))
        .unwrap();
    assert_eq!(arena.take_component_dirty(health), vec![(b, 0b101)]);
    arena.check_invariants().unwrap();
}

#[test]
fn unknown_names_and_ids_rejected() {
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let gone = folder(&mut arena, "Gone");
    arena.destroy(gone).unwrap();
    assert_eq!(
        arena.add_component(gone, health, &[]),
        Err(ComponentError::Missing)
    );
    assert_eq!(
        arena.add_component(9999, health, &[]),
        Err(ComponentError::Missing)
    );
    let zombie = folder(&mut arena, "Zombie");
    assert!(matches!(
        arena.add_component(zombie, health, &[("Hp", number(1.0))]),
        Err(ComponentError::UnknownField { .. })
    ));
    assert!(arena.component_key("Nope").is_none());
    assert_eq!(arena.component_value(zombie, health, 99), None);
    assert_eq!(arena.set_parent(gone, None), Err(ArenaError::Missing));
    arena.check_invariants().unwrap();
    assert!(
        !arena
            .drain_events()
            .iter()
            .any(|event| matches!(event.kind, InstanceEventKind::Changed(_)))
    );
}

#[test]
fn error_messages_pinned() {
    let s = |c: &str| c.to_owned();
    let cases: Vec<(ComponentError, &str)> = vec![
        (
            ComponentError::InvalidName {
                name: s("Bad Name"),
            },
            "\"Bad Name\" is not a valid component name: a component is named like an attribute \
             (letters, digits and _, at most 100 characters, not starting with AST). \
             Rename the ComponentDefinition",
        ),
        (
            ComponentError::InvalidFieldName {
                component: s("Vitality"),
                field: s("Hit Points"),
            },
            "Vitality declares a field named \"Hit Points\", which is not a valid field name: use \
             letters, digits and _ (at most 100 characters)",
        ),
        (
            ComponentError::NoFields {
                component: s("Dead"),
            },
            "Dead declares no fields. A component with no fields is a tag: use \
             instance:AddTag(\"Dead\") and query it with :with(\"Dead\") instead",
        ),
        (
            ComponentError::TooManyFields {
                component: s("Wide"),
                count: 65,
            },
            "Wide declares 65 fields, and a component holds at most 64. Split it into two \
             components",
        ),
        (
            ComponentError::DuplicateField {
                component: s("Vitality"),
                field: s("Max"),
            },
            "Vitality declares the field Max twice. Remove one of them",
        ),
        (
            ComponentError::ReservedField {
                component: s("Vitality"),
                field: s("Instance"),
            },
            "Vitality declares a field named Instance, which a component handle already answers to \
             (handle:Get(), handle:Set(t) and handle.Instance). Rename the field",
        ),
        (
            ComponentError::BadDefault {
                component: s("Vitality"),
                field: s("Current"),
                reason: s("-1 is outside the field's range (it would read as 0)"),
            },
            "the default of Vitality.Current does not fit the field: -1 is outside the field's \
             range (it would read as 0). Change the default or the field's type",
        ),
        (
            ComponentError::UnknownClass {
                component: s("Vitality"),
                class: s("Zombie"),
            },
            "Vitality lists \"Zombie\" in `on`, and there is no class of that name. Use a class \
             name such as \"Object\" or \"Folder\"",
        ),
        (
            ComponentError::Unknown {
                name: s("Vitality"),
            },
            "there is no component named Vitality in this place. Define it with a \
             ComponentDefinition named Vitality",
        ),
        (
            ComponentError::Undefined {
                component: s("Vitality"),
            },
            "Vitality has no definition in this place: its saved values are kept, but nothing can \
             read or write them until a ComponentDefinition named Vitality defines it again",
        ),
        (
            ComponentError::OrphanRow {
                component: s("Buoyant"),
                instance: s("Crate"),
            },
            "Crate carries saved Buoyant values its class may not have (the definition's `on` \
             option). They are kept as they were saved; remove them, or add the class to `on`",
        ),
        (
            ComponentError::ClassNotAllowed {
                component: s("Vitality"),
                class: s("Folder"),
                allowed: s("Object, Folder"),
            },
            "Vitality cannot be added to a Folder: its definition allows only Object, Folder (the \
             `on` option). Add Folder to `on`, or put Vitality on one of those",
        ),
        (
            ComponentError::NotPresent {
                component: s("Vitality"),
                instance: s("Zombie"),
            },
            "Vitality was removed from Zombie",
        ),
        (
            ComponentError::UnknownField {
                component: s("Vitality"),
                field: s("Hp"),
                fields: s("Current, Max, Regen"),
            },
            "Vitality has no field Hp. Its fields are Current, Max, Regen",
        ),
        (
            ComponentError::WrongType {
                component: s("Vitality"),
                field: s("Current"),
                expected: "a number",
                got: s("string (\"full\")"),
            },
            "Vitality.Current expects a number, got a string (\"full\")",
        ),
        (
            ComponentError::NotFinite {
                component: s("Vitality"),
                field: s("Current"),
            },
            "Vitality.Current must be a finite number: NaN and infinity cannot be saved",
        ),
        (
            ComponentError::NotInteger {
                component: s("Stats"),
                field: s("Level"),
                value: 2.5,
            },
            "Stats.Level is an integer field, and 2.5 is not a whole number. Round it first \
             (math.floor, math.round)",
        ),
        (
            ComponentError::NotAMember {
                component: s("Brain"),
                field: s("Mode"),
                value: s("Dance"),
                members: s("Idle, Chase, Flee"),
            },
            "Brain.Mode is an enum, and \"Dance\" is not one of its members (Idle, Chase, Flee)",
        ),
        (
            ComponentError::TooLong {
                component: s("Sign"),
                field: s("Text"),
                max_length: 4,
                length: 7,
            },
            "Sign.Text holds at most 4 characters, and the value has 7. Shorten it, or raise the \
             field's maxLength",
        ),
        (ComponentError::Missing, "the instance no longer exists"),
        (
            ComponentError::ParallelPhase {
                component: s("Vitality"),
            },
            "Vitality cannot be changed in the parallel phase: component writes are serial. Call \
             task.synchronize() before writing",
        ),
    ];
    for (error, text) in cases {
        assert_eq!(error.to_string(), text);
    }
    assert_eq!(
        QueryError::NoDriver.to_string(),
        "a query needs at least one component or tag to find instances by: a class filter \
         (isA) only narrows what they find. To visit every instance of a class, use \
         world:GetDescendants()"
    );
    let mut arena = InstanceArena::new();
    let health = define(&mut arena, health_def());
    let zombie = folder(&mut arena, "Zombie");
    arena.add_component(zombie, health, &[]).unwrap();
    assert_eq!(
        arena
            .set_component_field(zombie, health, 0, FieldValue::String("full".into()))
            .unwrap_err()
            .to_string(),
        "Vitality.Current expects a number, got a string (\"full\")"
    );
    arena.check_invariants().unwrap();
}

#[test]
fn native_definition_uses_registered_code() {
    let mut arena = InstanceArena::new();
    define(&mut arena, health_def());
    let mut definition = |name: &str| {
        arena.allocate(
            ClassId::ComponentDefinition,
            name,
            InstanceComponent::Script(crate::instance::ScriptComponent {
                source: "return Component.define({})".to_owned(),
                ..Default::default()
            }),
        )
    };
    let (known, unknown) = (definition("Vitality"), definition("Armour"));
    arena.sync_component_definitions();
    assert_eq!(
        arena.definition_status(known),
        Some(&DefinitionStatus::Defined)
    );
    assert!(matches!(
        arena.definition_status(unknown),
        Some(DefinitionStatus::Error(_))
    ));
    assert_eq!(
        arena
            .component_key("Vitality")
            .map(|key| arena.components().definition(key).is_some()),
        Some(true)
    );
}
