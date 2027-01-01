use asterune_game_core::instance::ecs::{ComponentDef, FieldDef, FieldValue};
use asterune_game_core::instance::object::{ComponentKind, Recipe};
use asterune_game_core::instance::{ClassId, InstanceBuilder, InstanceComponent, InstanceId};

use crate::document::StudioDocument;
use crate::document::composition::{ClipValue, NeededBy, PasteConflict};

fn kinds(document: &StudioDocument, id: InstanceId) -> Vec<ComponentKind> {
    document.arena().object(id).unwrap().kinds().collect()
}

fn with_health(document: &mut StudioDocument) {
    let health = ComponentDef::new("Vitality").field(FieldDef::number("Current", 100.0));
    let armour = ComponentDef::new("Armour")
        .field(FieldDef::number("Plates", 2.0))
        .requires("Vitality");
    let problems = document.define_native_components(vec![health, armour]);
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn component_add_includes_dependencies_in_single_undo() {
    let mut document = StudioDocument::blank();
    let a = document.insert_object(Recipe::Empty, None).unwrap();
    let b = document.insert_object(Recipe::Block, None).unwrap();
    let added = document.add_components(&[a, b], "FlyMode").unwrap();
    assert_eq!(added.things, 2);
    assert_eq!(added.brought, vec!["Movement".to_owned()]);
    assert!(kinds(&document, a).contains(&ComponentKind::Movement));
    document.undo().unwrap();
    assert!(!kinds(&document, a).contains(&ComponentKind::Movement));
    assert!(!kinds(&document, b).contains(&ComponentKind::FlyMode));
    assert!(document.add_components(&[b], "Geometry").is_err());
    document.add_components(&[a], "Collider").unwrap();
    assert!(
        !document
            .arena()
            .object(a)
            .unwrap()
            .collider
            .as_ref()
            .unwrap()
            .needs_geometry()
    );
}

#[test]
fn object_effects_require_volume_and_follow_removal() {
    let mut document = StudioDocument::blank();
    let block = document.insert_object(Recipe::Block, None).unwrap();
    assert!(document.add_components(&[block], "Bloom").is_err());
    let room = document.insert_object(Recipe::Volume, None).unwrap();
    document.add_components(&[room], "Bloom").unwrap();
    document.add_components(&[room], "Atmosphere").unwrap();
    assert_eq!(
        document.component_dependents(room, "Volume"),
        ["Atmosphere", "Bloom"]
    );
    assert!(
        document
            .remove_components(&[room], "Volume", false)
            .is_err()
    );
    document.remove_components(&[room], "Volume", true).unwrap();
    assert_eq!(kinds(&document, room), [ComponentKind::Geometry]);
    document.undo().unwrap();
    assert!(kinds(&document, room).contains(&ComponentKind::Bloom));
}

#[test]
fn dependency_removal_requires_removing_dependents() {
    let mut document = StudioDocument::blank();
    let block = document.insert_object(Recipe::Block, None).unwrap();
    let refusal = document
        .remove_components(&[block], "Geometry", false)
        .unwrap_err();
    let needed = refusal
        .downcast_ref::<NeededBy>()
        .expect("a NeededBy refusal");
    assert_eq!(needed.by, vec!["Collider".to_owned()]);
    assert_eq!(
        document.component_dependents(block, "Geometry"),
        vec!["Collider".to_owned()]
    );
    document
        .remove_components(&[block], "Geometry", true)
        .unwrap();
    assert!(!kinds(&document, block).contains(&ComponentKind::Geometry));
    assert!(!kinds(&document, block).contains(&ComponentKind::Collider));
    document.undo().unwrap();
    assert!(kinds(&document, block).contains(&ComponentKind::Collider));

    with_health(&mut document);
    document.add_components(&[block], "Armour").unwrap();
    assert!(
        document.has_named_component(block, "Vitality"),
        "Armour brings Vitality"
    );
    assert!(
        document
            .remove_components(&[block], "Vitality", false)
            .is_err()
    );
    assert_eq!(
        document.component_dependents(block, "Vitality"),
        vec!["Armour".to_owned()]
    );
    document
        .remove_components(&[block], "Vitality", true)
        .unwrap();
    assert!(!document.has_named_component(block, "Armour"));
}

#[test]
fn reset_keeps_component_and_restores_defaults() {
    let mut document = StudioDocument::blank();
    let block = document.insert_object(Recipe::Block, None).unwrap();
    let stamp = document
        .arena()
        .object(block)
        .unwrap()
        .stamp(ComponentKind::Renderable);
    document
        .set_reflected_property(
            block,
            "Renderable.Transparency",
            asterune_game_core::reflection::Variant::Float(0.5),
        )
        .unwrap();
    document.reset_components(&[block], "Renderable").unwrap();
    let object = document.arena().object(block).unwrap();
    assert_eq!(object.renderable.as_ref().unwrap().transparency, 0.0);
    assert_eq!(
        object.stamp(ComponentKind::Renderable),
        stamp,
        "the same component"
    );
    document.reset_components(&[block], "Collider").unwrap();
    assert!(
        document
            .arena()
            .object(block)
            .unwrap()
            .collider
            .as_ref()
            .unwrap()
            .needs_geometry()
    );
}

#[test]
fn component_values_transfer_between_objects() {
    let mut document = StudioDocument::blank();
    let red = document.insert_object(Recipe::Block, None).unwrap();
    let plain = document.insert_object(Recipe::Block, None).unwrap();
    let empty = document.insert_object(Recipe::Empty, None).unwrap();
    document
        .set_reflected_property(
            red,
            "Renderable.Transparency",
            asterune_game_core::reflection::Variant::Float(0.25),
        )
        .unwrap();

    let clip = document.copy_component(red, "Renderable").unwrap();
    assert!(matches!(clip.value, ClipValue::Builtin(_)));
    let conflict = document
        .paste_component(&[plain, empty], &clip, false)
        .unwrap_err();
    assert_eq!(
        conflict.downcast_ref::<PasteConflict>().unwrap().existing,
        vec![plain]
    );
    document
        .paste_component(&[plain, empty], &clip, true)
        .unwrap();
    for id in [plain, empty] {
        let look = document
            .arena()
            .object(id)
            .unwrap()
            .renderable
            .clone()
            .unwrap();
        assert_eq!(look.transparency, 0.25);
    }
    document.undo().unwrap();
    assert!(
        document.arena().object(empty).unwrap().renderable.is_none(),
        "one step"
    );

    document.add_components(&[red], "Trigger").unwrap();
    document
        .cut_components(&[(red, "Trigger".to_owned())])
        .unwrap();
    assert!(!kinds(&document, red).contains(&ComponentKind::Trigger));
    document.paste_components(&[empty], false).unwrap();
    assert!(kinds(&document, empty).contains(&ComponentKind::Trigger));

    document
        .transfer_component(empty, &[plain], "Trigger", true)
        .unwrap();
    assert!(kinds(&document, empty).contains(&ComponentKind::Trigger));
    assert!(kinds(&document, plain).contains(&ComponentKind::Trigger));
    document
        .transfer_component(plain, &[red], "Trigger", false)
        .unwrap();
    assert!(!kinds(&document, plain).contains(&ComponentKind::Trigger));
    assert!(kinds(&document, red).contains(&ComponentKind::Trigger));
    document.add_components(&[plain], "FlyMode").unwrap();
    let bare = document.insert_object(Recipe::Empty, None).unwrap();
    document
        .transfer_component(plain, &[bare], "FlyMode", true)
        .unwrap();
    assert!(kinds(&document, bare).contains(&ComponentKind::Movement));
}

#[test]
fn scene_component_copy_preserves_values() {
    let mut document = StudioDocument::blank();
    with_health(&mut document);
    let world = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let crate_ = document
        .edit("Insert Crate", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Crate", InstanceComponent::None)
                    .parent(world)
                    .build(arena),
            )
        })
        .unwrap();
    let other = document.insert_object(Recipe::Empty, None).unwrap();
    document.add_components(&[crate_], "Vitality").unwrap();
    document
        .set_component_field(crate_, "Vitality", "Current", FieldValue::Float(40.0))
        .unwrap();
    document
        .transfer_component(crate_, &[other], "Vitality", false)
        .unwrap();
    assert!(!document.has_named_component(crate_, "Vitality"));
    let key = document.arena().component_key("Vitality").unwrap();
    assert_eq!(
        document.arena().component_value(other, key, 0),
        Some(FieldValue::Float(40.0))
    );
}

#[test]
fn geometry_collider_paste_requires_geometry() {
    let mut document = StudioDocument::blank();
    let block = document.insert_object(Recipe::Block, None).unwrap();
    let wall = document.insert_object(Recipe::InvisibleWall, None).unwrap();
    assert!(document.arena().object(wall).unwrap().geometry.is_none());
    let clip = document.copy_component(block, "Collider").unwrap();
    let refused = document.paste_component(&[wall], &clip, true).unwrap_err();
    assert!(
        refused.to_string().contains("requires Geometry"),
        "{refused}"
    );
    assert!(
        !document
            .arena()
            .object(wall)
            .unwrap()
            .collider
            .as_ref()
            .unwrap()
            .needs_geometry(),
        "the wall keeps its own shape"
    );
}

#[test]
fn component_removal_follows_transitive_dependencies() {
    let mut document = StudioDocument::blank();
    let a = ComponentDef::new("Alpha").field(FieldDef::number("X", 1.0));
    let b = ComponentDef::new("Beta")
        .field(FieldDef::number("X", 1.0))
        .requires("Alpha");
    let c = ComponentDef::new("Gamma")
        .field(FieldDef::number("X", 1.0))
        .requires("Beta");
    assert!(document.define_native_components(vec![a, b, c]).is_empty());
    let block = document.insert_object(Recipe::Block, None).unwrap();
    document.add_components(&[block], "Gamma").unwrap();
    assert!(document.has_named_component(block, "Alpha"));
    let mut named = document.component_dependents(block, "Alpha");
    named.sort();
    assert_eq!(named, vec!["Beta".to_owned(), "Gamma".to_owned()]);
    document.remove_components(&[block], "Alpha", true).unwrap();
    for name in ["Alpha", "Beta", "Gamma"] {
        assert!(!document.has_named_component(block, name), "{name} is gone");
    }
}

#[test]
fn collider_geometry_paste_is_order_independent() {
    for order in [["Geometry", "Collider"], ["Collider", "Geometry"]] {
        let mut document = StudioDocument::blank();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        document
            .remove_components(&[block], "RigidBody", false)
            .unwrap();
        let rows: Vec<(InstanceId, String)> = order
            .iter()
            .map(|name| (block, (*name).to_owned()))
            .collect();
        document
            .cut_components(&rows)
            .unwrap_or_else(|error| panic!("{order:?}: {error}"));
        assert!(!kinds(&document, block).contains(&ComponentKind::Collider));
        assert!(!kinds(&document, block).contains(&ComponentKind::Geometry));
        let empty = document.insert_object(Recipe::Empty, None).unwrap();
        document
            .paste_components(&[empty], false)
            .unwrap_or_else(|error| panic!("{order:?}: {error}"));
        assert!(kinds(&document, empty).contains(&ComponentKind::Collider));
        assert!(kinds(&document, empty).contains(&ComponentKind::Geometry));
    }
}

#[test]
fn rejected_cut_preserves_clipboard() {
    let mut document = StudioDocument::blank();
    let block = document.insert_object(Recipe::Block, None).unwrap();
    document
        .copy_components(&[(block, "Renderable".to_owned())])
        .unwrap();
    let revision = document.component_clipboard_revision();
    assert!(
        document
            .cut_components(&[(block, "Geometry".to_owned())])
            .is_err()
    );
    assert_eq!(document.component_clipboard_revision(), revision);
    assert_eq!(document.component_clipboard()[0].name, "Renderable");
}
