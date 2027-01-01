use asterune_engine::shell;
use asterune_game_core::instance::ecs::FieldValue;

use super::*;
use crate::host::properties;

fn user_components(host: &StudioHost) -> Value {
    let catalog = host.invoke("document.insertable", &json!({})).unwrap();
    Value::Array(
        catalog["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["builtin"] == json!(false))
            .cloned()
            .collect(),
    )
}

fn component_number(
    host: &StudioHost,
    id: InstanceId,
    component: &str,
    field: &str,
) -> Option<f64> {
    let project = host.project.borrow();
    let arena = project.document().arena();
    let key = arena.component_key(component)?;
    let def = arena.components().definition(key)?;
    match arena.component_value(id, key, def.field_index(field)?)? {
        FieldValue::Float(value) => Some(value),
        FieldValue::Int(value) => Some(value as f64),
        other => panic!("{field} is {other:?}"),
    }
}

#[test]
fn effects_require_volume() {
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("volume-effects");
    let document = project.document_mut();
    let block = document.insert_object(Recipe::Block, None).unwrap();
    let room = document.insert_object(Recipe::Volume, None).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let offered = |ids: &[InstanceId], name: &str| -> Option<(bool, String)> {
        host.project
            .borrow_mut()
            .document_mut()
            .set_selection(ids.iter().copied());
        let catalog = host.invoke("document.insertable", &json!({})).unwrap();
        let rows = catalog["components"].as_array().unwrap();
        let row = rows.iter().find(|row| row["name"] == json!(name))?;
        let reason = row["reason"].as_str().unwrap_or_default().to_owned();
        Some((row["allowed"] == json!(true), reason))
    };
    assert_eq!(offered(&[block], "Bloom"), None);
    assert_eq!(offered(&[room], "Bloom"), Some((true, String::new())));
    assert_eq!(offered(&[room], "Atmosphere"), Some((true, String::new())));
    assert_eq!(offered(&[room], "Sky"), None);
    let (allowed, reason) = offered(&[block, room], "Bloom").unwrap();
    assert!(
        !allowed && reason == "Bloom requires an Environment, Camera, or Volume",
        "{reason}"
    );
}

#[test]
fn component_edits_through_bridge() {
    let mut project = scratch_project("components-bridge");
    let (first, second, folder) = {
        let document = project.document_mut();
        let first = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        let second = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        let world_root = document
            .arena()
            .iter()
            .find(|node| node.class == asterune_game_core::instance::ClassId::World)
            .unwrap()
            .id;
        let folder = document
            .insert_instance(
                asterune_game_core::instance::ClassId::Folder,
                Some(world_root),
            )
            .unwrap();
        document.set_selection([first, second]);
        (first, second, folder)
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let history = |host: &StudioHost| host.project.borrow().document().history().len();

    assert_eq!(user_components(&host), json!([]));
    let before = history(&host);
    let definition = invoke("newComponent", json!({ "name": "Vitality" })).unwrap()["id"]
        .as_u64()
        .unwrap();
    assert_eq!(
        history(&host),
        before + 1,
        "definition and component, one step"
    );
    for id in [first, second] {
        assert_eq!(component_number(&host, id, "Vitality", "Value"), Some(0.0));
    }
    {
        let project = host.project.borrow();
        let arena = project.document().arena();
        assert_eq!(
            arena.full_name(definition).unwrap(),
            "Shared.Components.Vitality"
        );
    }
    let picker = user_components(&host);
    assert_eq!(picker[0]["name"], json!("Vitality"));
    assert_eq!(picker[0]["folder"], json!("Shared/Components"));
    assert_eq!(picker[0]["present"], json!(true));

    host.project
        .borrow_mut()
        .document_mut()
        .set_script_property(
            definition,
            crate::ScriptProperty::Source(
                "return Component.define({\n\
                 \tCurrent = Component.number(100, { min = 0, max = 100, doc = \"Hit points left\" }),\n\
                 \tMood = Component.enum({ \"Idle\", \"Chase\" }, \"Idle\"),\n\
                 }, { on = { \"Object\" } })"
                    .into(),
            ),
        )
        .unwrap();
    assert_eq!(
        component_number(&host, first, "Vitality", "Current"),
        Some(100.0)
    );

    let groups = {
        let project = host.project.borrow();
        properties::groups(project.document(), Some(first), None)
    };
    let health = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == json!("Vitality"))
        .expect("a Vitality group");
    assert_eq!(health["component"]["definition"], json!(definition));
    let current = &health["properties"][0];
    assert_eq!(current["name"], json!("component:Vitality.Current"));
    assert_eq!(current["kind"], json!("number"));
    assert_eq!(
        (current["min"].clone(), current["max"].clone()),
        (json!(0.0), json!(100.0))
    );
    assert_eq!(current["doc"], json!("Hit points left"));
    assert_eq!(health["properties"][1]["kind"], json!("select"));
    assert_eq!(health["properties"][1]["options"], json!(["Idle", "Chase"]));
    assert!(
        health["component"]["warning"].is_null(),
        "a part in world replicates"
    );

    let before = history(&host);
    assert_eq!(
        invoke(
            "setSelectionProperty",
            json!({ "name": "component:Vitality.Current", "value": 60 })
        )
        .unwrap(),
        json!({ "kind": "count", "count": 2 })
    );
    assert_eq!(history(&host), before + 1);
    assert_eq!(
        component_number(&host, second, "Vitality", "Current"),
        Some(60.0)
    );
    invoke(
        "setSelectionProperty",
        json!({ "name": "component:Vitality.Current", "value": 250 }),
    )
    .unwrap();
    assert_eq!(
        component_number(&host, second, "Vitality", "Current"),
        Some(100.0),
        "clamped to the definition's max"
    );
    let before = history(&host);
    invoke(
        "setProperty",
        json!({ "id": first, "name": "component:Vitality.Current", "value": 40 }),
    )
    .unwrap();
    invoke(
        "setProperty",
        json!({ "id": first, "name": "component:Vitality.Current", "value": 30 }),
    )
    .unwrap();
    assert_eq!(history(&host), before + 1, "dragging a field is one step");
    assert!(
        invoke(
            "setProperty",
            json!({ "id": first, "name": "component:Vitality.Mood", "value": "Dance" })
        )
        .is_err(),
        "a value the definition refuses is refused"
    );
    invoke("undo", json!({})).unwrap();
    assert_eq!(
        component_number(&host, first, "Vitality", "Current"),
        Some(100.0)
    );
    invoke("redo", json!({})).unwrap();
    assert_eq!(
        component_number(&host, first, "Vitality", "Current"),
        Some(30.0)
    );

    host.project
        .borrow_mut()
        .document_mut()
        .set_selection([folder]);
    let picker = user_components(&host);
    assert_eq!(picker[0]["allowed"], json!(false));
    assert_eq!(
        picker[0]["reason"],
        json!("Component Vitality unsupported on Folder. Supported classes: Object")
    );
    assert!(invoke("addComponent", json!({ "name": "Vitality" })).is_err());

    host.project
        .borrow_mut()
        .document_mut()
        .edit("Tag", |arena| {
            arena
                .add_tag(second, "Enemy")
                .map_err(|error| anyhow::anyhow!("{error:?}"))
        })
        .unwrap();
    let found = |query: &str| -> Vec<u64> {
        host.invoke("document.search", &json!({ "query": query }))
            .unwrap()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["match"] == json!(true))
            .map(|row| row["id"].as_u64().unwrap())
            .collect()
    };
    assert_eq!(found("has:Vitality"), [first, second]);
    assert_eq!(found("tag:Enemy"), [second]);

    let before = history(&host);
    invoke("rename", json!({ "id": definition, "name": "Stamina" })).unwrap();
    assert_eq!(history(&host), before + 1);
    assert_eq!(
        component_number(&host, first, "Stamina", "Current"),
        Some(30.0)
    );
    assert_eq!(component_number(&host, first, "Vitality", "Current"), None);

    host.project
        .borrow_mut()
        .document_mut()
        .set_script_property(
            definition,
            crate::ScriptProperty::Source("return Component.define({".into()),
        )
        .unwrap();
    let groups = {
        let project = host.project.borrow();
        properties::groups(project.document(), Some(first), None)
    };
    let orphan = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == json!("Stamina"))
        .expect("the orphan still shows");
    assert_eq!(orphan["component"]["orphan"], json!(true));
    assert!(
        orphan["component"]["reason"]
            .as_str()
            .unwrap()
            .starts_with("Stamina: has a syntax error"),
        "{orphan}"
    );
    let storage = host
        .project
        .borrow()
        .document()
        .arena()
        .get(definition)
        .unwrap()
        .parent
        .unwrap();
    let rows = host.children(Some(storage));
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(definition))
        .unwrap();
    assert!(
        row["error"].as_str().unwrap().contains("syntax error"),
        "{row}"
    );
    host.announce_document();
    let said: Vec<String> = std::mem::take(&mut *host.events.borrow_mut())
        .into_iter()
        .filter(|event| event["kind"] == json!("output"))
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        said.iter()
            .any(|line| line.contains("Components.Stamina: has a syntax error")),
        "{said:?}"
    );

    invoke("undo", json!({})).unwrap();
    assert_eq!(
        component_number(&host, first, "Stamina", "Current"),
        Some(30.0)
    );
    host.project
        .borrow()
        .document()
        .arena()
        .check_invariants()
        .unwrap();
}

#[test]
fn properties_panel_component_lifecycle() {
    let mut project = scratch_project("components-panel");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("Ribbon_insert", 20), "Insert opens");
    assert!(probe.holds("InsertMenu"));
    assert!(
        probe.holds("Component_Collider"),
        "built-in components are offered"
    );
    assert!(probe.press("Insert_NewComponent", 20));
    assert!(probe.holds("RenameDialog"), "which asks for a name");
    assert!(probe.set_text("RenameBox", "Vitality", 1));
    assert!(probe.press("RenameConfirm", 30));
    assert!(!probe.holds("RenameDialog"), "logs={:?}", probe.logs);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        component_number(&host, part, "Vitality", "Value"),
        Some(0.0)
    );
    assert!(
        probe.holds("Tab_script-")
            || probe
                .elements
                .iter()
                .any(|(name, _)| name.starts_with("Tab_script-")),
        "the definition opened in the script editor"
    );

    assert!(
        probe.holds("Component_Vitality"),
        "the group is in the Properties tab"
    );
    assert!(probe.holds("Property_Value"), "with its field");
    assert!(probe.submit("Field_Value", "7", 20));
    assert_eq!(
        component_number(&host, part, "Vitality", "Value"),
        Some(7.0)
    );

    assert!(
        probe.press("ComponentMenu_Vitality", 20),
        "the group's menu opens"
    );
    assert!(probe.press("MenuEntry_component-remove", 20));
    assert_eq!(component_number(&host, part, "Vitality", "Value"), None);
    probe.step(10);
    assert!(
        !probe.holds("Component_Vitality"),
        "and the group went with it"
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo",  } }),
    )
    .unwrap();
    probe.step(20);
    assert_eq!(
        component_number(&host, part, "Vitality", "Value"),
        Some(7.0)
    );
    assert!(
        probe.holds("Component_Vitality"),
        "undo brings the group back"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore]
fn component_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the component captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let mut project = scratch_project("component-capture");
    let (part, folder) = {
        let document = project.document_mut();
        let part = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        let world_root = document
            .arena()
            .iter()
            .find(|node| node.class == asterune_game_core::instance::ClassId::World)
            .unwrap()
            .id;
        let folder = document
            .insert_instance(
                asterune_game_core::instance::ClassId::Folder,
                Some(world_root),
            )
            .unwrap();
        document.set_selection(Some(part));
        (part, folder)
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let health = invoke("newComponent", json!({ "name": "Vitality" })).unwrap()["id"]
        .as_u64()
        .unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .set_script_property(
            health,
            crate::ScriptProperty::Source(
                "return Component.define({\n\
                 \tCurrent = Component.number(100, { min = 0, max = 100, doc = \"Hit points left\" }),\n\
                 \tMax = Component.number(100, { min = 1 }),\n\
                 \tRegen = Component.number(0, { doc = \"Hit points per second\" }),\n\
                 \tMood = Component.enum({ \"Idle\", \"Chase\", \"Flee\" }, \"Idle\"),\n\
                 \tTint = Component.color(Color.fromRGB(200, 40, 40)),\n\
                 }, { doc = \"How much a zombie can take\" })"
                    .into(),
            ),
        )
        .unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .set_selection([folder]);
    invoke("addComponent", json!({ "name": "Vitality" })).unwrap();
    invoke("newComponent", json!({ "name": "Loot" })).unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .set_selection([part]);
    host.announce_selection();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };
    probe.step(20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-component-group.png", rgba);
    }
    assert!(probe.press("Ribbon_insert", 20));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-component-insert.png", rgba);
    }
    probe.key("Escape", false, false, 10);
    host.project
        .borrow_mut()
        .document_mut()
        .set_selection([folder]);
    host.announce_selection();
    probe.step(20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-component-warning.png", rgba);
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn relevance_warning_matches_replication() {
    use asterune_game_core::instance::ClassId;
    let mut project = scratch_project("component-relevance");
    let ids = {
        let document = project.document_mut();
        let find = |document: &crate::StudioDocument, class: ClassId| {
            document
                .arena()
                .iter()
                .find(|node| node.class == class)
                .unwrap()
                .id
        };
        let world_root = find(document, ClassId::World);
        let storage = find(document, ClassId::Server);
        let folder = document
            .insert_instance(ClassId::Folder, Some(world_root))
            .unwrap();
        let model = document
            .insert_instance(ClassId::Object, Some(folder))
            .unwrap();
        let value = document
            .insert_instance(ClassId::Script, Some(world_root))
            .unwrap();
        let hidden = document
            .insert_instance(ClassId::Folder, Some(storage))
            .unwrap();
        let inside = document
            .insert_instance(ClassId::Folder, Some(value))
            .unwrap();
        document.set_selection([folder, model, value, hidden, inside]);
        [folder, model, value, hidden, inside]
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "newComponent", "name": "Loot" } }),
    )
    .unwrap();
    let warning = |id: InstanceId| -> Option<String> {
        let project = host.project.borrow();
        let groups = properties::groups(project.document(), Some(id), None);
        groups
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == json!("Loot"))
            .expect("a Loot group")["component"]["warning"]
            .as_str()
            .map(str::to_owned)
    };
    let [folder, model, value, hidden, inside] = ids;
    assert_eq!(warning(folder), None, "a Folder in world reaches clients");
    assert_eq!(warning(model), None, "so does a Model in it");
    assert_eq!(
        warning(value).as_deref(),
        Some(
            "Clients cannot receive Loot on a Script here. Move the component to an Object, Model, or Folder in World, or to Shared."
        )
    );
    assert!(warning(hidden).is_some(), "Server never reaches clients");
    assert!(
        warning(inside).is_some(),
        "nor does a Folder under a value object"
    );
}

#[test]
fn composition_edits_through_bridge() {
    let mut project = scratch_project("composition-bridge");
    let (turret, zombie) = {
        let document = project.document_mut();
        let turret = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        let zombie = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        document.set_selection([]);
        (turret, zombie)
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let history = |host: &StudioHost| host.project.borrow().document().history().len();
    invoke("rename", json!({ "id": turret, "name": "Turret" })).unwrap();
    invoke("rename", json!({ "id": zombie, "name": "Zombie" })).unwrap();
    for (name, source) in [
        (
            "Vitality",
            "return Component.define({ Current = Component.number(100) })",
        ),
        (
            "Regen",
            "return Component.define({ Rate = Component.number(5) }, { requires = { \"Vitality\" } })",
        ),
        (
            "Tracking",
            "return Component.define({ Target = Component.ref(\"Object\") })",
        ),
    ] {
        let definition = invoke("newComponent", json!({ "name": name })).unwrap()["id"]
            .as_u64()
            .unwrap();
        host.project
            .borrow_mut()
            .document_mut()
            .set_script_property(definition, crate::ScriptProperty::Source(source.into()))
            .unwrap();
    }
    host.project
        .borrow_mut()
        .document_mut()
        .set_selection([turret]);

    let picker = user_components(&host);
    let regen = picker
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == json!("Regen"))
        .unwrap();
    assert_eq!(regen["brings"], json!(["Vitality"]), "{regen}");

    let before = history(&host);
    invoke("addComponent", json!({ "name": "Regen" })).unwrap();
    assert_eq!(history(&host), before + 1, "Regen and Vitality, one step");
    assert_eq!(
        component_number(&host, turret, "Vitality", "Current"),
        Some(100.0)
    );
    let refused = invoke("removeComponent", json!({ "name": "Vitality" })).unwrap();
    assert_eq!(refused["neededBy"], json!(["Regen"]), "{refused}");

    invoke("addComponent", json!({ "name": "Tracking" })).unwrap();
    let target_row = |host: &StudioHost| {
        let project = host.project.borrow();
        let groups = properties::groups(project.document(), Some(turret), None);
        groups
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == json!("Tracking"))
            .unwrap()["properties"][0]
            .clone()
    };
    let row = target_row(&host);
    assert_eq!(
        row["kind"],
        json!("ref"),
        "a Ref field is picked like any reference"
    );
    assert_eq!(row["value"], json!(""));
    assert!(
        row["accepts"]["classes"]
            .as_array()
            .unwrap()
            .contains(&json!("Object")),
        "and takes what its class says: {row}"
    );
    assert!(
        row["doc"]
            .as_str()
            .unwrap()
            .contains("Object instance reference"),
        "{row}"
    );

    invoke(
        "setProperty",
        json!({ "id": turret, "name": "component:Tracking.Target", "value": "Zombie" }),
    )
    .unwrap();
    assert_eq!(target_row(&host)["value"], json!("Zombie"));
    let missing = invoke(
        "setProperty",
        json!({ "id": turret, "name": "component:Tracking.Target", "value": "Nobody" }),
    )
    .unwrap_err();
    assert!(
        missing.message.contains("not found in this scene"),
        "{missing}"
    );

    host.project
        .borrow_mut()
        .document_mut()
        .set_selection([zombie]);
    invoke("delete", json!({})).unwrap();
    assert_eq!(target_row(&host)["value"], json!(""));
    invoke("undo", json!({})).unwrap();
    assert_eq!(target_row(&host)["value"], json!("Zombie"));
    host.project
        .borrow()
        .document()
        .arena()
        .check_invariants()
        .unwrap();
}

#[test]
fn builtin_components_compose_through_bridge() {
    use asterune_game_core::instance::object::{ComponentKind, Recipe};
    let mut project = scratch_project("composition-bridge");
    let (block, empty) = {
        let document = project.document_mut();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        let empty = document.insert_object(Recipe::Empty, None).unwrap();
        document.set_selection([block, empty]);
        (block, empty)
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let history = |host: &StudioHost| host.project.borrow().document().history().len();
    let has = |host: &StudioHost, id: InstanceId, kind: ComponentKind| {
        host.project
            .borrow()
            .document()
            .arena()
            .object(id)
            .unwrap()
            .has(kind)
    };

    let before = history(&host);
    let added = invoke("addComponent", json!({ "name": "FlyMode" })).unwrap();
    assert_eq!(
        added,
        json!({ "kind": "components", "added": 2, "brought": ["Movement"] })
    );
    assert_eq!(history(&host), before + 1);
    assert!(has(&host, empty, ComponentKind::Movement));

    let refused = invoke(
        "removeComponent",
        json!({ "ids": [block], "name": "Movement" }),
    )
    .unwrap();
    assert_eq!(refused["neededBy"], json!(["FlyMode"]), "{refused}");
    assert!(
        has(&host, block, ComponentKind::Movement),
        "nothing changed"
    );
    assert_eq!(
        invoke(
            "componentDependents",
            json!({ "id": block, "name": "Movement" })
        )
        .unwrap(),
        json!({ "kind": "dependents", "names": ["FlyMode"] })
    );
    let retry =
        |answer: &Value| host.invoke("document.command", &json!({ "command": answer["retry"] }));
    host.invoke(
        "document.focusComponents",
        &json!({ "rows": [{ "id": block, "name": "Movement" }] }),
    )
    .unwrap();
    let refused_row = invoke("delete", json!({})).unwrap();
    assert_eq!(refused_row["neededBy"], json!(["FlyMode"]), "{refused_row}");
    host.invoke("document.select", &json!({ "ids": [empty] }))
        .unwrap();
    retry(&refused_row).unwrap();
    assert!(
        !has(&host, block, ComponentKind::FlyMode) && !has(&host, block, ComponentKind::Movement)
    );
    assert!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(empty)
            .is_some(),
        "the selected Object stays"
    );
    invoke("undo", json!({})).unwrap();
    assert!(has(&host, block, ComponentKind::FlyMode));
    retry(&refused).unwrap();
    assert!(!has(&host, block, ComponentKind::FlyMode));

    assert_eq!(
        invoke(
            "resetComponent",
            json!({ "ids": [block], "name": "Renderable" })
        )
        .unwrap(),
        json!({ "kind": "count", "count": 1 })
    );

    invoke(
        "copyComponents",
        json!({ "rows": [{ "id": block, "name": "Renderable" }] }),
    )
    .unwrap();
    let conflict = invoke("pasteComponents", json!({ "ids": [block, empty] })).unwrap();
    assert_eq!(conflict["existing"], json!([block]), "{conflict}");
    assert!(
        !has(&host, empty, ComponentKind::Renderable),
        "nothing pasted yet"
    );
    invoke(
        "copyComponents",
        json!({ "rows": [{ "id": block, "name": "Collider" }] }),
    )
    .unwrap();
    assert!(retry(&conflict).is_err(), "the clipboard changed");
    assert!(!has(&host, empty, ComponentKind::Renderable));
    invoke(
        "copyComponents",
        json!({ "rows": [{ "id": block, "name": "Renderable" }] }),
    )
    .unwrap();
    let conflict = invoke("pasteComponents", json!({ "ids": [block, empty] })).unwrap();
    host.invoke("document.select", &json!({ "ids": [block] }))
        .unwrap();
    retry(&conflict).unwrap();
    assert!(
        has(&host, empty, ComponentKind::Renderable),
        "pasted onto the things it asked about"
    );

    invoke(
        "cutComponents",
        json!({ "rows": [{ "id": empty, "name": "FlyMode" }] }),
    )
    .unwrap();
    assert!(!has(&host, empty, ComponentKind::FlyMode));
    invoke(
        "transferComponent",
        json!({ "from": empty, "to": [block], "name": "Movement", "copy": true }),
    )
    .unwrap();
    assert!(
        has(&host, block, ComponentKind::Movement) && has(&host, empty, ComponentKind::Movement)
    );
    invoke(
        "transferComponent",
        json!({ "from": empty, "to": [block], "name": "Renderable" }),
    )
    .unwrap();
    assert!(!has(&host, empty, ComponentKind::Renderable));

    invoke("undo", json!({})).unwrap();
    assert!(has(&host, empty, ComponentKind::Renderable));
}

#[test]
fn gui_recipes_insert_into_selected_screen() {
    use asterune_game_core::instance::{ClassId, object::ComponentKind};
    let mut project = scratch_project("gui-recipes");
    let screen = {
        let document = project.document_mut();
        let screen = document.insert_instance(ClassId::ScreenGui, None).unwrap();
        document.set_selection([screen]);
        screen
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let insert = |recipe: &str| {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "insertObject", "recipe": recipe } }),
        )
        .unwrap()["id"]
            .as_u64()
            .unwrap()
    };
    let card = insert("Card");
    {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let node = arena.get(card).unwrap();
        assert_eq!(
            (node.class, node.name.as_str(), node.parent),
            (ClassId::Frame, "Card", Some(screen))
        );
        assert_eq!(
            arena.builtin_kinds(card),
            vec![
                ComponentKind::Padding,
                ComponentKind::Corner,
                ComponentKind::Stroke
            ]
        );
    }
    let button = insert("Button");
    let project = host.project.borrow();
    let arena = project.document().arena();
    assert_eq!(arena.get(button).unwrap().class, ClassId::TextButton);
    assert_eq!(arena.get(button).unwrap().parent, Some(card));
}

#[test]
fn effect_recipes_insert_emitter_on_selection() {
    use asterune_game_core::instance::{ClassId, InstanceComponent, object::Recipe};
    let mut project = scratch_project("effect-recipes");
    let block = {
        let document = project.document_mut();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        document.set_selection([block]);
        block
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let fire = host
        .invoke(
            "document.command",
            &json!({ "command": { "command": "insertObject", "recipe": "Fire" } }),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let project = host.project.borrow();
    let node = project.document().arena().get(fire).unwrap();
    assert_eq!(
        (node.class, node.name.as_str(), node.parent),
        (ClassId::ParticleEmitter, "Fire", Some(block))
    );
    assert!(matches!(&node.component, InstanceComponent::Particle(emitter) if emitter.preset == 1));
}

#[test]
#[ignore]
fn composition_capture() {
    use asterune_game_core::instance::object::Recipe;
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the composition captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let mut project = scratch_project("composition-capture");
    let (world_root, cart, bumper, empty) = {
        let document = project.document_mut();
        let world_root = document
            .arena()
            .iter()
            .find(|node| node.class == asterune_game_core::instance::ClassId::World)
            .unwrap()
            .id;
        let cart = document
            .insert_object(Recipe::Block, Some(world_root))
            .unwrap();
        document
            .set_reflected_property(
                cart,
                "Name",
                asterune_game_core::reflection::Variant::String("Cart".into()),
            )
            .unwrap();
        let bumper = document
            .insert_object(Recipe::TriggerZone, Some(cart))
            .unwrap();
        document
            .insert_instance(
                asterune_game_core::instance::ClassId::PointLight,
                Some(cart),
            )
            .unwrap();
        let empty = document
            .insert_object(Recipe::Empty, Some(world_root))
            .unwrap();
        document
            .insert_object(Recipe::Ladder, Some(world_root))
            .unwrap();
        document.set_selection([cart]);
        (world_root, cart, bumper, empty)
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    host.announce_selection();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let shot = |probe: &mut shell::ShellProbe, name: &str| {
        probe.step(6);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    probe.step(20);
    if !probe.holds(&format!("Row_{cart}")) {
        assert!(
            probe.press(&format!("Twisty_{world_root}"), 10),
            "the World opens"
        );
    }
    if !probe.holds(&format!("Component_{cart}_Geometry")) {
        assert!(probe.press(&format!("Twisty_{cart}"), 10), "the Cart opens");
    }
    assert!(
        probe.press(&format!("Twisty_{bumper}"), 10),
        "its trigger opens"
    );
    shot(&mut probe, "composition-explorer.png");
    assert!(probe.press(&format!("Component_{cart}_Collider"), 10));
    shot(&mut probe, "composition-component-row.png");
    host.invoke("document.select", &json!({ "ids": [cart] }))
        .unwrap();
    probe.step(6);
    assert!(probe.press("Ribbon_insert", 20));
    shot(&mut probe, "composition-insert.png");
    probe.key("Escape", false, false, 10);
    host.invoke("document.select", &json!({ "ids": [cart] }))
        .unwrap();
    shot(&mut probe, "composition-properties.png");
    assert!(
        probe.holds("SelectionHud"),
        "one Object selected has the HUD: {:?}",
        probe.logs
    );
    if probe.press("More_Renderable", 6) {
        shot(&mut probe, "composition-properties-more.png");
    }
    assert!(
        probe.press("MaterialField", 10),
        "the Material row opens its flyout"
    );
    probe.step(30);
    shot(&mut probe, "composition-material-flyout.png");
    assert!(probe.holds("MaterialFlyout"), "the flyout is up");
    assert!(
        probe.press("MaterialBrowse", 10),
        "the flyout opens the browser"
    );
    probe.step(30);
    assert_eq!(
        probe.scene_items("HeroSphere"),
        Some(1),
        "the preview draws its ball"
    );
    shot(&mut probe, "composition-material-browser.png");
    assert!(probe.press("MaterialDone", 10));
    assert!(
        probe.press("HudPhysics", 10),
        "the HUD's physics opens its menu"
    );
    shot(&mut probe, "composition-hud-physics.png");
    probe.key("Escape", false, false, 10);
    assert!(probe.set_text("PropertiesSearchBox", "mass", 10));
    shot(&mut probe, "composition-filter.png");
    assert!(probe.set_text("PropertiesSearchBox", "", 10));
    host.invoke("document.select", &json!({ "ids": [empty] }))
        .unwrap();
    shot(&mut probe, "composition-empty.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn properties_cards_through_bridge() {
    use asterune_game_core::instance::object::{ComponentKind, Recipe};
    let mut project = scratch_project("composition-cards");
    let (block, empty) = {
        let document = project.document_mut();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        let empty = document.insert_object(Recipe::Empty, None).unwrap();
        document.set_selection([block]);
        (block, empty)
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let history = |host: &StudioHost| host.project.borrow().document().history().len();
    let has = |host: &StudioHost, id: InstanceId, kind: ComponentKind| {
        host.project
            .borrow()
            .document()
            .arena()
            .object(id)
            .unwrap()
            .has(kind)
    };
    let card = |host: &StudioHost, id: InstanceId| {
        let project = host.project.borrow();
        properties::card(project.document(), Some(id))
    };
    let groups = |host: &StudioHost, id: InstanceId| {
        let project = host.project.borrow();
        properties::groups(project.document(), Some(id), None)
    };

    let summary = card(&host, block);
    assert_eq!(summary["class"], json!("Object"));
    assert!(
        summary["summary"].as_str().unwrap().starts_with("Block"),
        "{summary}"
    );
    assert_eq!(summary["empty"], json!(false));
    let shown = groups(&host, block);
    let collider = shown
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "Collider")
        .expect("a Collider card");
    assert_eq!(collider["component"]["builtin"], json!(true));
    assert_eq!(collider["component"]["enabled"], json!(true));
    assert!(
        collider["component"]["readouts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|readout| readout["key"] == "solid")
    );
    assert!(
        !collider["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "Collider.Enabled"),
        "the switch is the enabled field"
    );

    invoke(
        "removeComponent",
        json!({ "ids": [block], "name": "Renderable" }),
    )
    .unwrap();
    invoke(
        "removeComponent",
        json!({ "ids": [block], "name": "RigidBody" }),
    )
    .unwrap();
    invoke(
        "removeComponent",
        json!({ "ids": [block], "name": "Collider" }),
    )
    .unwrap();
    let warned = card(&host, block);
    let warning = warned["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .chain(
            groups(&host, block)
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|group| {
                    group["component"]["warnings"]
                        .as_array()
                        .into_iter()
                        .flatten()
                }),
        )
        .find(|warning| warning["key"] == "invisible")
        .cloned()
        .expect("an invisible shape is warned about");
    assert_eq!(warning["fix"], json!("Add Renderable"));
    invoke("applyFix", json!({ "id": block, "key": "invisible" })).unwrap();
    assert!(has(&host, block, ComponentKind::Renderable));

    host.invoke(
        "document.focusComponents",
        &json!({ "rows": [{ "id": block, "name": "Renderable" }] }),
    )
    .unwrap();
    assert_eq!(card(&host, block)["focus"], json!(["Renderable"]));
    assert!(
        groups(&host, block)
            .as_array()
            .unwrap()
            .iter()
            .any(|group| group["name"] == "Transform")
    );

    host.invoke("document.select", &json!({ "ids": [empty] }))
        .unwrap();
    assert_eq!(card(&host, empty)["empty"], json!(true));
    let before = history(&host);
    invoke(
        "addComponent",
        json!({ "names": ["Geometry", "Renderable", "Collider"] }),
    )
    .unwrap();
    assert_eq!(history(&host), before + 1);
    for kind in [
        ComponentKind::Geometry,
        ComponentKind::Renderable,
        ComponentKind::Collider,
    ] {
        assert!(has(&host, empty, kind), "{kind:?}");
    }
}

#[test]
fn focused_component_row_narrows_panel_not_ribbon() {
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("component-focus");
    let block = project
        .document_mut()
        .insert_object(Recipe::Block, None)
        .unwrap();
    project.document_mut().set_selection([block]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(10);
    assert!(probe.holds("Card_Renderable") && probe.holds("Card_Collider"));
    host.invoke(
        "document.focusComponents",
        &json!({ "rows": [{ "id": block, "name": "Collider" }] }),
    )
    .unwrap();
    probe.step(10);
    assert!(probe.holds("Card_Collider"), "the chosen card is shown");
    assert!(
        !probe.holds("Card_Renderable") && !probe.holds("Card_Transform"),
        "and no other"
    );
    assert!(
        probe.press("Ribbon_material", 20),
        "the ribbon's Material opens"
    );
    assert!(
        probe.holds("MaterialFlyout"),
        "its flyout, while the Collider is shown"
    );
    probe.key("Escape", false, false, 10);
    assert!(probe.press("SubjectShowAll", 10), "Show all");
    assert!(probe.holds("Card_Renderable"), "brings every card back");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn emitter_ranges_and_curves_edit_in_own_controls() {
    use asterune_game_core::instance::ClassId;
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("emitter-curves");
    let emitter = {
        let document = project.document_mut();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        let emitter = document
            .insert_instance(ClassId::ParticleEmitter, Some(block))
            .unwrap();
        document.set_selection([emitter]);
        emitter
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(10);
    let stored = |host: &StudioHost, name: &str| {
        let project = host.project.borrow();
        asterune_game_core::reflection::slots(project.document().arena(), emitter)
            .into_iter()
            .find(|slot| slot.name == name)
            .map(|slot| slot.value)
    };
    let text = |variant: Option<asterune_game_core::reflection::Variant>| match variant {
        Some(asterune_game_core::reflection::Variant::String(text)) => text,
        other => panic!("{other:?}"),
    };
    assert!(
        probe.submit("Field_Lifetime_Max", "12", 10),
        "Lifetime has a Max field"
    );
    assert_eq!(
        text(stored(&host, "Lifetime")).split_whitespace().nth(1),
        Some("12")
    );
    let rows = probe
        .elements
        .iter()
        .filter(|(name, _)| name.starts_with("Curve_"))
        .count();
    assert!(
        rows >= 3,
        "Color, Size and Transparency draw as curves ({rows})"
    );
    let sizes = text(stored(&host, "Size"));
    assert!(
        probe.set_text("PropertiesSearchBox", "size", 10),
        "narrowed to it"
    );
    assert!(probe.press("Curve_Size", 10));
    assert!(probe.holds("CurveEditor"), "the keyframe flyout opens");
    assert!(
        probe.submit("KeyValue_1", "2.5", 10),
        "its first key's value is a field"
    );
    let edited = text(stored(&host, "Size"));
    assert_ne!(edited, sizes);
    let keys_before = edited.split_whitespace().count();
    assert!(probe.press("CurveAddKey", 10), "a key can be added");
    assert_eq!(
        text(stored(&host, "Size")).split_whitespace().count(),
        keys_before + 3,
        "the added key is stored"
    );
    assert!(probe.holds("KeyValue_3"), "and listed");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn camera_layers_toggle_by_cell() {
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("camera-layers");
    let block = project
        .document_mut()
        .insert_object(Recipe::Block, None)
        .unwrap();
    project.document_mut().set_selection([block]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(10);
    assert!(probe.set_text("PropertiesSearchBox", "layers", 10));
    assert!(
        probe.press("Layer_2", 10),
        "the mask draws a cell per layer"
    );
    let mask = {
        let project = host.project.borrow();
        asterune_game_core::reflection::slots(project.document().arena(), block)
            .into_iter()
            .find(|slot| slot.name == "Renderable.VisibilityMask")
            .map(|slot| slot.value)
    };
    assert_eq!(mask, Some(asterune_game_core::reflection::Variant::Int(3)));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn size_gizmo_targets_focused_collider() {
    use asterune_game_core::instance::object::{ColliderSource, Recipe};
    let mut project = scratch_project("collider-gizmo");
    let block = {
        let document = project.document_mut();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        document.set_selection([block]);
        block
    };
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let transforms = || host.invoke("document.transforms", &json!({})).unwrap();
    assert_eq!(transforms()[0]["size"], json!([1.0, 1.0, 1.0]));
    host.invoke(
        "document.focusComponents",
        &json!({ "rows": [{ "id": block, "name": "Collider" }] }),
    )
    .unwrap();
    let before = host.project.borrow().document().history().len();
    host.invoke("document.beginTransform", &json!({ "label": "scale" }))
        .unwrap();
    for size in [[2.0, 1.0, 1.0], [3.0, 1.0, 1.0]] {
        invoke(
            "transform",
            json!({ "name": "Size", "edits": [{ "id": block, "value": size }] }),
        )
        .unwrap();
    }
    host.invoke("document.endTransform", &json!({})).unwrap();
    {
        let project = host.project.borrow();
        let document = project.document();
        let object = document.arena().object(block).unwrap();
        assert_eq!(
            object.geometry.as_ref().unwrap().size,
            glam::Vec3::ONE,
            "the shape kept its size"
        );
        assert!(
            matches!(object.collider.as_ref().unwrap().source, ColliderSource::Primitive { size, .. } if size == glam::Vec3::new(3.0, 1.0, 1.0)),
            "{:?}",
            object.collider.as_ref().unwrap().source
        );
        assert_eq!(document.history().len(), before + 1, "one drag, one step");
    }
    assert_eq!(
        transforms()[0]["size"],
        json!([3.0, 1.0, 1.0]),
        "the gizmo reads the collider"
    );
}

#[test]
fn insert_menu_lists_target_pages_first_and_drags_onto_rows() {
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("insert-drag");
    let (world_root, cart, target) = {
        let document = project.document_mut();
        let world_root = document
            .arena()
            .iter()
            .find(|node| node.class == asterune_game_core::instance::ClassId::World)
            .unwrap()
            .id;
        let cart = document
            .insert_object(Recipe::Block, Some(world_root))
            .unwrap();
        let target = document
            .insert_object(Recipe::Empty, Some(world_root))
            .unwrap();
        document.set_selection([cart]);
        (world_root, cart, target)
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    host.announce_selection();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(20);
    if !probe.holds(&format!("Row_{target}")) {
        assert!(
            probe.press(&format!("Twisty_{world_root}"), 10),
            "the World opens"
        );
    }
    assert!(probe.press("Ribbon_insert", 20));
    let top = |name: &str| probe.rect(name).unwrap_or_else(|| panic!("{name}"))[1];
    let (components, children, shapes) = (
        top("InsertPage_components"),
        top("InsertPage_children"),
        top("InsertPage_shapes"),
    );
    assert!(
        components < children && children < shapes,
        "the target's own pages lead the rail: {components} {children} {shapes}"
    );
    assert!(probe.press("InsertPage_shapes", 20));
    let ball = probe.rect("Recipe_Ball").expect("the Ball recipe");
    let row = probe
        .rect(&format!("Row_{target}"))
        .expect("the target's row");
    let centre = |rect: [f32; 4]| (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
    assert!(probe.drag("Recipe_Ball", centre(ball), centre(row), 6));
    let made: Vec<String> = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .children(target)
            .into_iter()
            .filter_map(|id| arena.get(id).map(|node| node.name.clone()))
            .collect()
    };
    assert_eq!(
        made,
        ["Ball"],
        "the Ball was made inside the row it was dropped on"
    );
    assert!(
        !probe.holds("InsertMenu"),
        "the catalog closed after the drag"
    );
    let _ = cart;
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "manual: writes captures to look at"]
fn properties_subjects_capture() {
    use asterune_game_core::instance::ClassId;
    use asterune_game_core::instance::object::Recipe;
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let mut project = scratch_project("properties-subjects");
    let curve_subject;
    let subjects_ball;
    let subjects = {
        let document = project.document_mut();
        let find = |document: &crate::document::StudioDocument, class: ClassId| {
            document
                .arena()
                .iter()
                .find(|node| node.class == class)
                .map(|node| node.id)
                .unwrap()
        };
        let ui = document
            .arena()
            .iter()
            .find(|node| node.class == ClassId::World)
            .map(|node| node.id)
            .unwrap();
        let screen = document
            .insert_instance(ClassId::ScreenGui, Some(ui))
            .unwrap();
        let frame = document
            .insert_instance(ClassId::Frame, Some(screen))
            .unwrap();
        document.add_components(&[frame], "Corner").unwrap();
        document.add_components(&[frame], "Stroke").unwrap();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        let light = document
            .insert_instance(ClassId::PointLight, Some(block))
            .unwrap();
        let server = find(document, ClassId::Server);
        let script = document
            .insert_instance(ClassId::Script, Some(server))
            .unwrap();
        let ball = document.insert_object(Recipe::Ball, None).unwrap();
        subjects_ball = ball;
        let lighting = find(document, ClassId::Environment);
        let camera = find(document, ClassId::Camera);
        let button = document
            .insert_instance(ClassId::TextButton, Some(screen))
            .unwrap();
        let spot = document
            .insert_instance(ClassId::SpotLight, Some(block))
            .unwrap();
        let sound = document
            .insert_instance(ClassId::Sound, Some(block))
            .unwrap();
        let emitter = document
            .insert_instance(ClassId::ParticleEmitter, Some(block))
            .unwrap();
        curve_subject = Some(emitter);
        let invisible = document.insert_object(Recipe::Block, None).unwrap();
        document
            .remove_components(&[invisible], "Renderable", false)
            .unwrap();
        document
            .remove_components(&[invisible], "Collider", false)
            .unwrap();
        let body = document.insert_object(Recipe::Ball, None).unwrap();
        let empty = document.insert_object(Recipe::Empty, None).unwrap();
        vec![
            ("invisible", vec![invisible]),
            ("body", vec![body]),
            ("empty", vec![empty]),
            ("text-button", vec![button]),
            ("spot-light", vec![spot]),
            ("sound", vec![sound]),
            ("emitter", vec![emitter]),
            ("gui-frame", vec![frame]),
            ("lighting", vec![lighting]),
            ("point-light", vec![light]),
            ("script", vec![script]),
            ("camera", vec![camera]),
            ("several", vec![block, ball]),
        ]
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(20);
    for (name, ids) in subjects {
        host.invoke("document.select", &json!({ "ids": ids }))
            .unwrap();
        probe.step(8);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let crop = image::imageops::crop_imm(&sheet, 1288, 128, 312, 772).to_image();
            let path = dir.join(format!("properties-{name}.png"));
            crop.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    }
    host.invoke("document.select", &json!({ "ids": [subjects_ball] }))
        .unwrap();
    probe.step(6);
    let header = probe
        .rect("Group_Renderable")
        .expect("the Renderable header");
    assert!(probe.hover("Group_Renderable", (header[0] + 40.0, header[1] + 10.0), 8));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let crop = image::imageops::crop_imm(&sheet, 1000, 128, 600, 500).to_image();
        let path = dir.join("properties-header-hint.png");
        crop.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    }
    probe.unhover("Group_Renderable", 4);
    host.invoke(
        "document.select",
        &json!({ "ids": [curve_subject.unwrap()] }),
    )
    .unwrap();
    probe.step(8);
    assert!(probe.press("Curve_Color", 10));
    probe.step(8);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let crop = image::imageops::crop_imm(&sheet, 900, 128, 700, 772).to_image();
        let path = dir.join("properties-emitter-curve.png");
        crop.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn transform_sends_viewport_bodies_and_whole_objects() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::instance::object::{ColliderSource, Recipe};
    let mut project = scratch_project("transform-bridge");
    let (group, body) = {
        let document = project.document_mut();
        let group = document.insert_object(Recipe::Empty, None).unwrap();
        let body = document.insert_object(Recipe::Block, Some(group)).unwrap();
        assert!(
            document.arena().object(body).unwrap().body.is_some(),
            "a Block is a body"
        );
        (group, body)
    };
    let host = StudioHost::new(project);
    host.document_transforms();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "transform", "name": "Position", "edits": [{ "id": group, "value": [5.0, 0.0, 0.0] }] } }),
    )
    .unwrap();
    let sent = host.document_transforms();
    let moved = sent
        .iter()
        .find(|each| each.id == body)
        .expect("the body under the group is sent");
    assert!(
        (moved.position.x - 5.0).abs() < 0.5,
        "at {}",
        moved.position
    );

    host.invoke(
        "document.focusComponents",
        &json!({ "rows": [{ "id": body, "name": "Collider" }] }),
    )
    .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "transform", "name": "Size", "edits": [{ "id": body, "value": [3.0, 1.0, 1.0] }] } }),
    )
    .unwrap();
    let sent = host.document_transforms();
    let whole = sent
        .iter()
        .find(|each| each.id == body)
        .and_then(|each| each.component.as_ref());
    let Some(InstanceComponent::Object(object)) = whole else {
        panic!("the Object goes whole: {whole:?}");
    };
    assert!(matches!(
        object.collider.as_ref().unwrap().source,
        ColliderSource::Primitive { size, .. } if size == glam::Vec3::new(3.0, 1.0, 1.0)
    ));
}

#[test]
fn mixed_resize_drag_is_one_undo_step() {
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("mixed-resize");
    let (walled, plain) = {
        let document = project.document_mut();
        let walled = document.insert_object(Recipe::Block, None).unwrap();
        let plain = document.insert_object(Recipe::Block, None).unwrap();
        document.set_selection([walled, plain]);
        (walled, plain)
    };
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    host.invoke(
        "document.focusComponents",
        &json!({ "rows": [{ "id": walled, "name": "Collider" }] }),
    )
    .unwrap();
    let before = host.project.borrow().document().history().len();
    host.invoke("document.beginTransform", &json!({ "label": "scale" }))
        .unwrap();
    for x in [2.0, 3.0, 4.0] {
        invoke(
            "transform",
            json!({ "name": "Size", "edits": [
                { "id": walled, "value": [x, 1.0, 1.0] },
                { "id": plain, "value": [x, 1.0, 1.0] },
            ] }),
        )
        .unwrap();
    }
    host.invoke("document.endTransform", &json!({})).unwrap();
    let project = host.project.borrow();
    let document = project.document();
    assert_eq!(document.history().len(), before + 1, "one drag, one step");
    assert_eq!(document.arena().object(plain).unwrap().size().x, 4.0);
}
