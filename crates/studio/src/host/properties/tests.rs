use super::*;

fn part_document() -> (StudioDocument, InstanceId) {
    let mut document = StudioDocument::blank();
    let part = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part");
    (document, part)
}

fn rows(groups: &Value) -> Vec<&Value> {
    groups
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["properties"].as_array().into_iter().flatten())
        .collect()
}

fn row<'a>(groups: &'a Value, label: &str) -> &'a Value {
    rows(groups)
        .into_iter()
        .find(|row| row["label"] == label)
        .unwrap_or_else(|| panic!("no {label} row in {groups:#}"))
}

#[test]
fn part_panel_lists_all_properties() {
    let (document, part) = part_document();
    let groups = groups(&document, Some(part), None);
    let drawn: Vec<String> = rows(&groups)
        .iter()
        .filter_map(|row| row["label"].as_str().map(str::to_owned))
        .collect();
    for label in [
        "Name",
        "Position",
        "Rotation",
        "Size",
        "Color",
        "Material",
        "Project material",
        "Shape",
        "Transparency",
        "Reflectance",
        "Trigger",
        "Hit by raycasts",
        "Touch events",
        "Collision group",
        "Massless",
        "Casts shadow",
        "Custom physics",
        "Velocity",
        "Angular velocity",
        "Save with scene",
    ] {
        assert!(
            drawn.contains(&label.to_owned()),
            "no {label} row: {drawn:?}"
        );
    }
    assert_eq!(drawn.iter().filter(|label| *label == "Position").count(), 2);
    assert!(!drawn.contains(&"ClassName".to_owned()));
    assert!(
        !drawn
            .iter()
            .any(|label| label.starts_with("LocalTransform"))
    );
}

#[test]
fn material_variant_select_lists_variants() {
    use asterune_game_core::instance::ClassId;
    let (mut document, part) = part_document();
    let service = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Materials)
        .map(|node| node.id)
        .expect("a place has a Materials");
    for (name, base) in [("Gilded", "Gold"), ("Glossy", "Plastic")] {
        let variant = document
            .insert_instance(ClassId::MaterialVariant, Some(service))
            .expect("insert a variant");
        set(&mut document, variant, "Name", &json!(name)).expect("name it");
        set(&mut document, variant, "BaseMaterial", &json!(base)).expect("base it");
        set(&mut document, variant, "Clearcoat", &json!(1.0)).expect("coat it");
    }
    let groups = groups(&document, Some(part), None);
    let menu = row(&groups, "Material variant");
    assert_eq!(menu["kind"], "select");
    let ids: Vec<&str> = menu["options"]
        .as_array()
        .expect("a select has options")
        .iter()
        .filter_map(|option| option["id"].as_str())
        .collect();
    assert_eq!(ids, ["", "Glossy", "Gilded", NEW_VARIANT], "{menu:#}");
    let gilded = &menu["options"][2]["hint"];
    assert!(
        gilded
            .as_str()
            .is_some_and(|hint| hint.contains("Gold") && hint.contains("clear coat")),
        "{gilded}",
    );

    set(&mut document, part, "MaterialVariant", &json!("Glossy")).expect("pick it");
    let groups = groups_after(&document, part);
    assert_eq!(row(&groups, "Material variant")["value"], "Glossy");
    assert_eq!(row(&groups, "Project material")["kind"], "select");

    set(&mut document, part, "MaterialVariant", &json!(NEW_VARIANT)).expect("make one");
    let made = document
        .selection()
        .next()
        .expect("the new variant is selected");
    assert_eq!(
        document.arena().get(made).map(|node| node.name.as_str()),
        Some("Plastic Variant")
    );
    assert!(document.arena().is_descendant_of(made, service));
    assert_eq!(
        row(&groups_after(&document, part), "Material variant")["value"],
        "Plastic Variant"
    );
    set(&mut document, part, "MaterialVariant", &json!(NEW_VARIANT)).expect("make another");
    assert_eq!(
        document
            .selection()
            .next()
            .and_then(|id| document.arena().get(id))
            .map(|node| node.name.clone()),
        Some("Plastic Variant 2".to_owned()),
    );
    document.undo().unwrap();
    document.undo().unwrap();
    assert!(document.arena().get(made).is_none(), "undo takes it away");
    assert_eq!(
        row(&groups_after(&document, part), "Material variant")["value"],
        "Glossy"
    );
}

fn groups_after(document: &StudioDocument, part: InstanceId) -> Value {
    groups(document, Some(part), None)
}

#[test]
fn property_aliases_resolve() {
    let (mut document, part) = part_document();
    for (name, value) in [
        ("Geometry.Size", json!([3.0, 3.0, 3.0])),
        ("Geometry.Size", json!([4.0, 4.0, 4.0])),
    ] {
        set(&mut document, part, name, &value).unwrap_or_else(|error| {
            panic!("{name} should be writable: {error}");
        });
    }
    for name in ["Position", "Transform/Position"] {
        set(&mut document, part, name, &json!([1.0, 2.0, 3.0]))
            .unwrap_or_else(|error| panic!("{name} should be writable: {error}"));
    }
    let InstanceComponent::Object(value) = &document.arena().get(part).unwrap().component else {
        panic!("not a part");
    };
    assert_eq!(value.size().to_array(), [4.0, 4.0, 4.0]);
    assert_eq!(value.frame.position.to_array(), [1.0, 2.0, 3.0]);
    set(
        &mut document,
        part,
        "Renderable.Color",
        &json!([255.0, 0.0, 0.0]),
    )
    .expect("by the field's name");
}

#[test]
fn locked_row_shows_reason() {
    let (mut document, part) = part_document();
    let groups = groups(&document, Some(part), None);
    let parent = row(&groups, "Parent");
    assert_eq!(parent["readOnly"], true);
    assert!(
        parent["lockedBecause"]
            .as_str()
            .is_some_and(|why| !why.is_empty()),
        "a locked row says why: {parent:#}",
    );
    let error = set(&mut document, part, "Parent", &json!("World")).unwrap_err();
    assert!(format!("{error:#}").contains("Read-only"), "{error:#}");
}

#[test]
fn infinite_value_round_trips() {
    let mut document = StudioDocument::blank();
    let hinge = document
        .insert_instance(asterune_game_core::instance::ClassId::HingeConstraint, None)
        .expect("insert a hinge");
    let shown = groups(&document, Some(hinge), None);
    assert_eq!(row(&shown, "MotorMaxTorque")["value"], Value::Null);

    set(&mut document, hinge, "MotorMaxTorque", &json!(500.0)).expect("cap it");
    let shown = groups(&document, Some(hinge), None);
    assert_eq!(row(&shown, "MotorMaxTorque")["value"], json!(500.0));

    set(&mut document, hinge, "MotorMaxTorque", &json!("inf")).expect("uncap it");
    let shown = groups(&document, Some(hinge), None);
    assert_eq!(row(&shown, "MotorMaxTorque")["value"], Value::Null);
}

#[test]
fn constraint_properties_editable() {
    let mut document = StudioDocument::blank();
    let hinge = document
        .insert_instance(asterune_game_core::instance::ClassId::HingeConstraint, None)
        .expect("insert a hinge");
    let shown = groups(&document, Some(hinge), None);
    for label in [
        "UpperLimit",
        "LowerLimit",
        "ActuatorType",
        "TargetAngle",
        "Radius",
    ] {
        assert_eq!(row(&shown, label)["readOnly"], false, "{label} is editable");
    }
    assert_eq!(row(&shown, "CurrentAngle")["readOnly"], true);

    set(&mut document, hinge, "UpperLimit", &json!(120.0)).expect("a limit is writable");
    let shown = groups(&document, Some(hinge), None);
    assert_eq!(row(&shown, "UpperLimit")["value"], json!(120.0));
}

#[test]
fn reference_property_set_by_name() {
    let mut document = StudioDocument::blank();
    let hinge = document
        .insert_instance(asterune_game_core::instance::ClassId::HingeConstraint, None)
        .expect("insert a hinge");
    let attachment = document
        .insert_instance(asterune_game_core::instance::ClassId::Object, None)
        .expect("insert an attachment");
    document.rename(attachment, "Hinge Pivot").expect("name it");

    set(&mut document, hinge, "Attachment0", &json!("Hinge Pivot")).expect("by name");
    let shown = groups(&document, Some(hinge), None);
    assert_eq!(row(&shown, "Attachment0")["value"], json!("Hinge Pivot"));

    let error = set(&mut document, hinge, "Attachment0", &json!("Nothing")).unwrap_err();
    assert!(format!("{error:#}").contains("Nothing"), "{error:#}");

    set(&mut document, hinge, "Attachment0", &json!("")).expect("cleared");
    let shown = groups(&document, Some(hinge), None);
    assert_eq!(row(&shown, "Attachment0")["value"], json!(""));
}

#[test]
fn unknown_property_returns_error() {
    let (mut document, part) = part_document();
    let error = set(&mut document, part, "Squishiness", &json!(1.0)).unwrap_err();
    assert!(format!("{error:#}").contains("Squishiness"), "{error:#}");
}

#[test]
fn property_groups_ordered_and_collapsed() {
    let (document, part) = part_document();
    let groups = groups(&document, Some(part), None);
    let names: Vec<&str> = groups
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|group| group["name"].as_str())
        .collect();
    assert_eq!(names.first(), Some(&"Instance"));
    assert!(names.contains(&"Transform") && names.contains(&"RigidBody"));
    let at = |name: &str| names.iter().position(|group| *group == name).unwrap();
    assert!(at("Transform") < at("Geometry") && at("Geometry") < at("Renderable"));
    assert!(at("Renderable") < at("Collider") && at("Collider") < at("RigidBody"));
    assert!(!names.contains(&"Surface"), "a block has no surfaces");
    let body = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "RigidBody")
        .expect("the body's section");
    assert_eq!(body["collapsed"], false);
    assert!(super::starts_closed("Advanced") && !super::starts_closed("RigidBody"));
}

#[test]
fn water_card_is_ranged_and_editable() {
    let mut document = StudioDocument::blank();
    let lake = document
        .insert_object(asterune_game_core::instance::object::Recipe::Lake, None)
        .expect("a lake goes in the world");
    let shown = groups(&document, Some(lake), None);
    assert!(
        shown
            .as_array()
            .unwrap()
            .iter()
            .any(|group| group["name"] == "Water"),
        "{shown:#}"
    );
    assert_eq!(row(&shown, "Choppiness")["value"], json!(1.0));

    set(&mut document, lake, "Water.Choppiness", &json!(9.0)).expect("editable");
    set(
        &mut document,
        lake,
        "Water.WaveDirection",
        &json!([0.0, 0.0, 1.0]),
    )
    .expect("editable");
    let object = document.arena().object(lake).expect("an Object");
    let look = object.water().expect("its Water").look;
    assert_eq!(look.choppiness, 2.0, "held to its range");
    assert_eq!(look.wave_direction, [0.0, 0.0, 1.0]);
}
