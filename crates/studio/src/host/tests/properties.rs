use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::enums::{KEY_CODES, MATERIALS};
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::instance::{ClassId, InstanceComponent, PostEffectComponent};

use super::*;

#[test]
fn panel_edits_proximity_prompt() {
    let mut project = scratch_project("prompt");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a block to put it on");
    project
        .document_mut()
        .add_builtin([part], ComponentKind::ProximityPrompt)
        .expect("a block takes a prompt");
    project.document_mut().set_selection([part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    for name in [
        "Property_Action",
        "Property_Object",
        "Property_Reach",
        "Property_Hold",
        "Property_Key",
    ] {
        assert!(probe.holds(name), "a prompt's panel draws {name}");
    }

    for (name, value) in [
        ("ProximityPrompt.ActionText", json!("Buy M1911")),
        ("ProximityPrompt.HoldDuration", json!(0.75)),
        ("ProximityPrompt.KeyboardKeyCode", json!("F")),
        ("ProximityPrompt.RequiresLineOfSight", json!(false)),
        ("ProximityPrompt.Exclusivity", json!("OneGlobally")),
        ("ProximityPrompt.UIOffset", json!([0.0, -24.0])),
    ] {
        host.invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "setProperty", "id": part, "name": name, "value": value },
            }),
        )
        .unwrap_or_else(|error| panic!("{name} should be writable: {error}"));
    }

    let component = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let object = arena.object(part).expect("the block is there");
        object
            .proximity_prompt()
            .expect("it has the prompt")
            .clone()
    };
    assert_eq!(component.action_text, "Buy M1911");
    assert_eq!(component.hold_duration, 0.75);
    assert!(!component.requires_line_of_sight);
    assert_eq!(component.exclusivity, 1);
    assert_eq!(component.ui_offset, [0.0, -24.0]);
    assert_eq!(
        component.keyboard_key_code,
        KEY_CODES
            .iter()
            .find(|(name, _)| *name == "F")
            .map(|(_, value)| *value)
            .expect("the engine names F"),
    );

    assert!(
        host.invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "setProperty", "id": part, "name": "ProximityPrompt.KeyboardKeyCode", "value": "Banana" },
            }),
        )
        .is_err()
    );
}

#[test]
fn properties_panel_reads_and_writes_part() {
    let mut project = scratch_project("properties");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part to select");
    project.document_mut().set_selection([part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Block"),
        "the header names it, and renames it"
    );
    for name in [
        "Property_Position",
        "Property_Size",
        "Property_Color",
        "Property_Material",
        "Property_Trigger",
    ] {
        assert!(probe.holds(name), "the panel should draw {name}");
    }

    assert!(
        !probe.holds("Property_ClassName"),
        "the class is in the header, not a row"
    );

    assert!(
        probe.holds("Swatch") && probe.holds("MaterialField"),
        "the colour and the material are pickable"
    );
    assert_eq!(
        probe.scene_items("Sphere_Plastic"),
        Some(1),
        "the material's ball holds a ball to draw"
    );
    assert!(probe.press("Swatch", 20), "the swatch opens the picker");
    assert!(probe.holds("ColorPicker"), "and it is the colour one");
    assert!(probe.press("ColorDone", 12));
    assert!(
        probe.press("MaterialField", 20),
        "the material field opens the other"
    );
    assert!(
        probe.holds("MaterialFlyout"),
        "and it is the material flyout"
    );
    assert!(probe.press("MaterialDone", 12));

    assert!(
        !probe.holds("Property_Collision group"),
        "advanced fields fold under Advanced"
    );
    assert!(
        probe.press("More_Collider", 20),
        "the Collider card has Advanced"
    );
    assert!(
        probe.press("Group_Instance", 20),
        "Instance opens (it starts closed)"
    );
    for name in [
        "Property_Collision group",
        "Property_Massless",
        "Property_Casts shadow",
        "Property_Hit by raycasts",
        "Property_Save with scene",
    ] {
        assert!(probe.holds(name), "the panel should draw {name}");
    }

    assert!(
        probe.press("Group_Renderable", 20),
        "so is every other header"
    );
    assert!(
        !probe.holds("Property_Reflectance"),
        "and closing one hides its rows"
    );
    assert!(probe.press("Group_Renderable", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "setProperty", "id": part, "name": "Position", "value": [1.0, 2.0, 3.0] },
        }),
    )
    .expect("the document takes a position");

    let position = host
        .poll()
        .into_iter()
        .rev()
        .find(|event| event["kind"] == "document")
        .and_then(|event| {
            event["properties"]
                .as_array()?
                .iter()
                .find(|group| group["name"] == "Transform")?["properties"]
                .as_array()?
                .iter()
                .find(|row| row["label"] == "Position")?["value"]
                .as_array()
                .cloned()
        })
        .expect("the panel is told the transform group");
    let axes: Vec<f64> = position.iter().filter_map(Value::as_f64).collect();
    assert_eq!(axes, vec![1.0, 2.0, 3.0], "the part moved");

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    let undone = host
        .poll()
        .into_iter()
        .rev()
        .find(|event| event["kind"] == "document")
        .and_then(|event| {
            event["properties"]
                .as_array()?
                .iter()
                .find(|group| group["name"] == "Transform")?["properties"]
                .as_array()?
                .iter()
                .find(|row| row["label"] == "Position")?["value"]
                .as_array()
                .cloned()
        })
        .expect("the panel is told again");
    assert_ne!(
        undone.iter().filter_map(Value::as_f64).collect::<Vec<_>>(),
        vec![1.0, 2.0, 3.0],
        "one edit is one history step"
    );
}

#[test]
fn panel_edits_lights_sounds_meshes_decals() {
    let mut project = scratch_project("families");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part to hang them on");
    let light = project
        .document_mut()
        .insert_instance(ClassId::SpotLight, Some(part))
        .expect("insert a light");
    let sound = project
        .document_mut()
        .insert_instance(ClassId::Sound, Some(part))
        .expect("insert a sound");
    project.document_mut().set_selection([light]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    for name in [
        "Property_Enabled",
        "Property_Brightness",
        "Property_Range",
        "Property_Angle",
        "Property_Face",
    ] {
        assert!(probe.holds(name), "a spot light's panel draws {name}");
    }

    for (name, value) in [
        ("Brightness", json!(4.0)),
        ("Range", json!(24.0)),
        ("Angle", json!(45.0)),
    ] {
        host.invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "setProperty", "id": light, "name": name, "value": value },
            }),
        )
        .unwrap_or_else(|error| panic!("a light takes {name}: {error}"));
    }
    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "setProperty", "id": light, "name": "Face", "value": "Top" },
        }),
    )
    .expect("a light takes a face by name");
    {
        let project = host.project.borrow();
        let node = project.document().arena().get(light).expect("the light");
        match &node.component {
            InstanceComponent::Light(value) => {
                assert_eq!(value.brightness, 4.0);
                assert_eq!(value.range, 24.0);
                assert_eq!(value.angle, 45.0);
                assert_eq!(value.face, 1, "Top is NormalId 1");
            }
            other => panic!("not a light: {other:?}"),
        }
    }

    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "setProperty", "id": sound, "name": "Volume", "value": 0.25 },
        }),
    )
    .expect("a sound takes a volume");
    assert!(
        host.invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "setProperty", "id": light, "name": "Volume", "value": 0.25 },
            }),
        )
        .is_err(),
        "a light has no volume, and a panel that silently dropped the edit would be \
         the worst of the three behaviours"
    );
    let project = host.project.borrow();
    match &project
        .document()
        .arena()
        .get(sound)
        .expect("the sound")
        .component
    {
        InstanceComponent::Sound(value) => {
            assert_eq!(value.volume, 0.25)
        }
        other => panic!("not a sound: {other:?}"),
    }
}

#[test]
fn panel_edits_effects() {
    let mut project = scratch_project("effects");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part to emit from");
    let emitter = project
        .document_mut()
        .insert_instance(ClassId::ParticleEmitter, Some(part))
        .expect("insert an emitter");
    let lighting = {
        let document = project.document();
        document
            .arena()
            .iter()
            .find(|node| node.class == ClassId::Environment)
            .map(|node| node.id)
            .expect("the document has a Lighting service")
    };
    use asterune_game_core::instance::object::ComponentKind;
    for kind in [ComponentKind::Sky, ComponentKind::Blur] {
        project
            .document_mut()
            .add_builtin([lighting], kind)
            .expect("Lighting takes a sky and a blur");
    }
    project.document_mut().set_selection([emitter]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    for name in [
        "Property_Rate",
        "Property_Lifetime",
        "Property_Texture",
        "Property_EmissionDirection",
    ] {
        assert!(probe.holds(name), "an emitter's panel draws {name}");
    }

    let write = |id: u64, name: &str, value: Value| {
        host.invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "setProperty", "id": id, "name": name, "value": value },
            }),
        )
    };
    write(emitter, "Rate", json!(40.0)).expect("an emitter takes a rate");
    write(emitter, "EmissionDirection", json!("Front"))
        .expect("an emitter takes a direction by name");
    write(lighting, "Sky.SkyboxUp", json!("asset://sky-up")).expect("a sky takes a face");
    write(lighting, "Sky.StarCount", json!(1200.0)).expect("a sky takes a star count");
    write(lighting, "Blur.Size", json!(18.0)).expect("a blur takes a size");
    assert!(
        write(lighting, "Blur.Contrast", json!(0.5)).is_err(),
        "a blur has no contrast, and the document is the authority on that"
    );

    let project = host.project.borrow();
    let arena = project.document().arena();
    match &arena.get(emitter).expect("the emitter").component {
        InstanceComponent::Particle(particle) => {
            assert_eq!(particle.rate, 40.0);
            assert_eq!(particle.emission_direction, 5, "Front is NormalId 5");
        }
        other => panic!("not a particle: {other:?}"),
    }
    let components = arena.environment_components(lighting).expect("Lighting's");
    let sky = components.sky().expect("the sky");
    assert_eq!(sky.skybox_up, "asset://sky-up");
    assert_eq!(sky.star_count, 1200);
    assert!(matches!(
        components.post_effects().next(),
        Some(PostEffectComponent::Blur { size, .. }) if *size == 18.0
    ));
}

#[test]
fn service_properties_editable() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("services"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let lighting = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::Environment)
        .map(|node| node.id)
        .expect("a new scene has an Environment");
    host.invoke("document.select", &json!({ "ids": [lighting] }))
        .expect("the host selects it");
    probe.step(10);

    for group in [
        "Group_Sun",
        "Group_Exposure",
        "Group_Ambient and Fog",
        "Group_Renderer",
    ] {
        assert!(probe.holds(group), "the panel drew {group}");
    }
    assert!(
        probe.holds("Property_ClockTime") && probe.holds("Property_FogEnd"),
        "with the rows in them"
    );

    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "setProperty", "id": lighting, "name": "ClockTime", "value": 6.5 },
        }),
    )
    .expect("the panel's own write");
    let clock = host
        .project
        .borrow()
        .document()
        .arena()
        .get(lighting)
        .and_then(|node| match &node.component {
            InstanceComponent::Environment(service) => Some(service.record.clock_time),
            _ => None,
        });
    assert_eq!(clock, Some(6.5), "the clock moved");

    let world_root = children(&host, None)
        .into_iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .expect("and a world");
    host.invoke("document.select", &json!({ "ids": [world_root] }))
        .expect("the host selects it");
    probe.step(10);
    assert!(
        probe.holds("Property_Gravity"),
        "the world shows its gravity"
    );
    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "setProperty", "id": world_root, "name": "Gravity", "value": 120.0 },
        }),
    )
    .expect("gravity is writable");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn material_picker_lists_categories_and_applies() {
    let mut project = scratch_project("material-additive");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to paint");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");

    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    probe.right_click_scene(hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.45, 20);
    assert!(probe.press("MenuEntry_appearance", 10), "the group opens");
    assert!(probe.press("MenuEntry_material", 20), "the entry is live");
    assert!(probe.holds("MaterialFlyout"), "the flyout opened");
    assert!(
        probe.press("MaterialBrowse", 20),
        "and opens the full browser"
    );
    assert!(probe.holds("MaterialPicker"), "the browser opened");

    assert!(
        probe.holds("Category_basic") && probe.holds("Category_all"),
        "the rail offers each category and every one at once"
    );
    assert!(
        probe.holds("Material_Plastic") && !probe.holds("Material_Brick"),
        "it opens on the part's own category"
    );
    assert!(probe.press("Category_building", 30));
    assert!(
        probe.holds("Material_Brick"),
        "with a tile per built-in name"
    );

    let hero = probe.rect("HeroSphere").expect("the hero is mounted");
    let tile = probe.rect("Sphere_Brick").expect("a tile is mounted");
    assert!(
        tile[2] >= 80.0,
        "a tile is big enough to tell two grey stones apart: {}px",
        tile[2],
    );
    assert!(
        hero[2] > tile[2] * 1.5,
        "the hero is the prominent one: {}px against {}px",
        hero[2],
        tile[2],
    );

    let material_of = |probe: &ShellProbe| {
        let _ = probe;
        host.project
            .borrow()
            .document()
            .arena()
            .get(part)
            .and_then(|node| match &node.component {
                InstanceComponent::Object(p) => p.renderable.as_ref().map(|look| {
                    (
                        look.material,
                        look.material_asset.as_deref().unwrap_or("").to_owned(),
                    )
                }),
                _ => None,
            })
            .expect("the part is still there")
    };

    let brick = MATERIALS
        .iter()
        .position(|(name, _)| *name == "Brick")
        .expect("Brick is a material") as u8;

    assert!(probe.press("Material_Brick", 20), "a tile takes a press");
    assert_eq!(material_of(&probe), (brick, String::new()));

    assert!(
        probe.press("Category_metal", 30),
        "the rail picks a category"
    );
    assert!(
        probe.holds("Material_Copper") && !probe.holds("Material_Brick"),
        "and the grid shows that category alone"
    );
    assert!(probe.press("Category_all", 30));
    assert!(
        probe.holds("CategoryHeader_basic") && probe.holds("CategoryHeader_metal"),
        "every category at once is headed by category"
    );
    assert!(probe.set_text("MaterialSearchBox", "nothing like this", 20));
    assert!(probe.holds("NoMaterials"), "a search with no match says so");

    assert!(probe.press("MaterialDone", 12));
    assert!(!probe.holds("MaterialPicker"), "Done closes it");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn material_hover_previews_selection() {
    let mut project = scratch_project("material-try-on");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to paint");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let material = || {
        host.project
            .borrow()
            .document()
            .arena()
            .get(part)
            .and_then(|node| match &node.component {
                InstanceComponent::Object(p) => p.renderable.as_ref().map(|look| look.material),
                _ => None,
            })
            .expect("the part is still there")
    };
    let index = |name: &str| {
        MATERIALS
            .iter()
            .position(|(each, _)| *each == name)
            .expect("a material") as u8
    };
    let state = || {
        let project = host.project.borrow();
        let document = project.document();
        (
            document.preview().map(|open| open.label.clone()),
            document.undo_label().map(str::to_owned),
        )
    };
    let open_flyout = |probe: &mut ShellProbe| {
        let hole = probe.rect("EngineViewport").expect("the hole is mounted");
        probe.right_click_scene(hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.45, 20);
        assert!(probe.press("MenuEntry_appearance", 10), "the group opens");
        assert!(probe.press("MenuEntry_material", 20), "the entry is live");
        assert!(probe.holds("MaterialFlyout"), "the flyout opened");
    };
    let centre = |probe: &ShellProbe, name: &str| {
        let [x, y, w, h] = probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} is drawn"));
        (x + w * 0.5, y + h * 0.5)
    };
    let plain = material();
    let (_, history) = state();
    let block = host
        .project
        .borrow()
        .document()
        .arena()
        .get(part)
        .map(|node| node.name.clone())
        .unwrap();
    let label = format!("Set Material on {block}");

    open_flyout(&mut probe);
    let wood = centre(&probe, "Material_Wood");
    probe.hover("Material_Wood", wood, 6);
    assert_eq!(material(), index("Wood"), "hovered, it is on the part");
    assert_eq!(
        state(),
        (Some(label.clone()), history.clone()),
        "out of history"
    );
    probe.unhover("Material_Wood", 6);
    assert_eq!(material(), plain, "leaving takes it back");
    assert_eq!(state(), (None, history.clone()));

    probe.hover("Material_Wood", wood, 6);
    assert!(probe.press("Material_Wood", 20), "a tile takes a press");
    assert_eq!(material(), index("Wood"));
    assert_eq!(
        state(),
        (None, Some(label.clone())),
        "kept as one step naming the part"
    );
    if probe.holds("MaterialFlyout") {
        assert!(probe.press("MaterialDone", 10));
    }

    open_flyout(&mut probe);
    let parquet = centre(&probe, "Material_Parquet");
    probe.hover("Material_Parquet", parquet, 6);
    assert_eq!(material(), index("Parquet"));
    assert!(probe.press("MaterialDone", 10));
    assert!(!probe.holds("MaterialFlyout"), "Done closes it");
    assert_eq!(
        material(),
        index("Wood"),
        "and takes back what was only tried"
    );
    assert_eq!(state(), (None, Some(label)));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn attributes_section_reads_and_writes() {
    let mut project = scratch_project("attributes");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to carry an attribute");
    project
        .document_mut()
        .set_attribute(
            part,
            "Score",
            asterune_game_core::reflection::Variant::Float(60.0),
        )
        .expect("the document takes an attribute");
    let other = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    project
        .document_mut()
        .set_attribute(
            other,
            "Speed",
            asterune_game_core::reflection::Variant::Float(30.0),
        )
        .unwrap();
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(
        probe.holds("Property_Score"),
        "the attribute is in the Properties list, in its own group: {:?}",
        probe
            .elements
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| name.starts_with("Property_"))
            .collect::<Vec<_>>()
    );

    host.invoke("document.select", &json!({"ids": [other]}))
        .unwrap();
    probe.step(10);
    assert!(probe.holds("Property_Speed") && !probe.holds("Property_Score"));
    host.invoke("document.select", &json!({"ids": [part]}))
        .unwrap();
    probe.step(10);
    assert!(probe.holds("Property_Score") && !probe.holds("Property_Speed"));

    let attribute = |host: &StudioHost| -> Option<asterune_game_core::reflection::Variant> {
        host.project
            .borrow()
            .document()
            .arena()
            .attribute(part, "Score")
            .cloned()
    };
    probe.submit("Field_Score", "90", 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        attribute(&host),
        Some(asterune_game_core::reflection::Variant::Float(90.0)),
        "typing into the row reaches the arena"
    );

    assert!(probe.press("Remove_Score", 20), "the row removes itself");
    assert_eq!(attribute(&host), None, "and it is gone from the arena");
    assert!(
        !probe.holds("Property_Score"),
        "and from the panel, which reads it again"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("AttributeAdd", 20), "the add dialog opens");
    assert!(probe.submit("AttributeName", "has space", 20));
    assert!(probe.holds("AttributeDialog"));
    assert!(
        probe.holds("AttributeProblem"),
        "problem missing; elements={:?}; logs={:?}",
        probe
            .elements
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| name.starts_with("Attribute"))
            .collect::<Vec<_>>(),
        probe.logs
    );
    assert!(probe.set_text("AttributeName", "Direction", 1));
    assert!(probe.press("AttributeKind", 5));
    assert!(probe.press("Option_Vector2", 5));
    assert!(
        probe.press("AttributeConfirm", 20),
        "the type choice preserves the name before Add is pressed"
    );
    assert!(
        !probe.holds("AttributeDialog"),
        "a successful add closes the dialog; problem={}; logs={:?}",
        probe.holds("AttributeProblem"),
        probe.logs
    );
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .attribute(part, "Direction"),
        Some(&asterune_game_core::reflection::Variant::Vector2([
            0.0, 0.0
        ]))
    );
    assert!(probe.holds("Property_Direction"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn attribute_commands_atomic_across_selection() {
    use asterune_game_core::reflection::Variant;

    let mut project = scratch_project("attribute-selection");
    let first = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    let second = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    project
        .document_mut()
        .set_attribute(first, "Score", Variant::Float(10.0))
        .unwrap();
    project.document_mut().set_selection([first, second]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let before = host.project.borrow().document().history().len();

    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));

    assert!(
        invoke(
            "addAttribute",
            json!({ "ids": [first, second], "name": "Score", "value": 99 })
        )
        .is_err()
    );
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .attribute(second, "Score"),
        None
    );
    assert_eq!(host.project.borrow().document().history().len(), before);

    assert_eq!(
        invoke(
            "setAttribute",
            json!({ "ids": [first, second], "name": "Score", "value": 60 })
        )
        .unwrap(),
        json!({ "kind": "count", "count": 2 })
    );
    assert_eq!(host.project.borrow().document().history().len(), before + 1);
    for id in [first, second] {
        assert_eq!(
            host.project
                .borrow()
                .document()
                .arena()
                .attribute(id, "Score"),
            Some(&Variant::Float(60.0))
        );
    }

    invoke("undo", json!({})).unwrap();
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .attribute(first, "Score"),
        Some(&Variant::Float(10.0))
    );
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .attribute(second, "Score"),
        None,
        "one undo restores the entire heterogeneous selection"
    );

    invoke("redo", json!({})).unwrap();
    assert_eq!(
        invoke(
            "addAttribute",
            json!({ "ids": [first, second], "name": "Direction", "value": [1, 2] })
        )
        .unwrap(),
        json!({ "kind": "count", "count": 2 })
    );
    for id in [first, second] {
        assert_eq!(
            host.project
                .borrow()
                .document()
                .arena()
                .attribute(id, "Direction"),
            Some(&Variant::Vector2([1.0, 2.0]))
        );
    }
    assert_eq!(host.project.borrow().document().history().len(), before + 2);

    assert_eq!(
        invoke(
            "removeAttribute",
            json!({ "ids": [first, second], "name": "Direction" })
        )
        .unwrap(),
        json!({ "kind": "count", "count": 2 })
    );
    assert_eq!(host.project.borrow().document().history().len(), before + 3);
    invoke("undo", json!({})).unwrap();
    for id in [first, second] {
        assert_eq!(
            host.project
                .borrow()
                .document()
                .arena()
                .attribute(id, "Direction"),
            Some(&Variant::Vector2([1.0, 2.0]))
        );
    }
}

#[test]
#[ignore]
fn picker_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the picker captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    let mut project = scratch_project("picker-capture");
    let mut parts = Vec::new();
    for _ in 0..2 {
        parts.push(
            project
                .document_mut()
                .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
                .expect("something to paint"),
        );
    }
    project.document_mut().set_selection(parts.first().copied());
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (W, H), 120, true).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the picker captures");
        return;
    }
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };

    assert!(probe.press("Swatch", 20), "the swatch opens the picker");
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-colour-picker.png", rgba);
    }
    probe.press("Swatch_H10S4", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-colour-picker-recent.png", rgba);
    }
    probe.press("ColorDone", 12);

    if probe.press("Mode_mesh", 20) {
        probe.press("SelectAll", 20);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-model-panel-mesh.png", rgba);
        }
        probe.key("Escape", false, false, 20);
    }

    probe.press("Tab_Properties", 20);
    if probe.press("MaterialBall", 20) {
        let shot = |probe: &mut ShellProbe, name: &str| {
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                write(name, rgba);
            }
        };
        shot(&mut probe, "studio-material-picker.png");
        if let Some(tile) = probe.rect("Material_Brick") {
            let at = (tile[0] + tile[2] * 0.5, tile[1] + tile[3] * 0.5);
            probe.hover("Material_Brick", at, 20);
            shot(&mut probe, "studio-material-picker-hover.png");
            probe.unhover("Material_Brick", 4);
        }
        probe.press("Category_all", 20);
        shot(&mut probe, "studio-material-picker-all.png");
        probe.press("Category_metal", 20);
        shot(&mut probe, "studio-material-picker-category.png");
        probe.set_text("MaterialSearchBox", "plastic", 20);
        shot(&mut probe, "studio-material-picker-empty.png");
        probe.press("Category_all", 20);
        probe.set_text("MaterialSearchBox", "wood", 20);
        shot(&mut probe, "studio-material-picker-search.png");
        probe.press("MaterialDone", 12);
    }
}

#[test]
fn number_fields_scrub_when_dragged_and_type_when_clicked() {
    let mut project = scratch_project("properties-scrub");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let look = |host: &StudioHost| {
        let project = host.project.borrow();
        let object = project.document().arena().object(part).expect("the block");
        let size = object.geometry.as_ref().expect("its shape").size;
        (
            object.renderable.as_ref().expect("drawn").transparency,
            size,
        )
    };
    let history = |host: &StudioHost| host.project.borrow().document().history().len();

    let row = probe
        .rect("Property_Transparency")
        .expect("the Transparency row");
    let within = |probe: &ShellProbe, name: &str, row: [f32; 4]| {
        probe
            .elements
            .iter()
            .filter(|(candidate, rect)| {
                candidate.as_str() == name && rect[1] >= row[1] && rect[1] < row[1] + row[3]
            })
            .map(|(_, rect)| *rect)
            .min_by(|a, b| a[0].total_cmp(&b[0]))
    };
    let name = within(&probe, "Name", row).expect("the row's name");
    let at = (name[0] + 12.0, name[1] + name[3] / 2.0);
    let before = history(&host);
    probe.mouse_down(at, 1);
    probe.mouse_move((at.0 + 40.0, at.1), 1);
    probe.mouse_up(4);
    assert_eq!(history(&host), before, "the name is not a dragger");
    let field = within(&probe, "NumberScrub", row).expect("the value's field scrubs");
    let at = (field[0] + 12.0, field[1] + field[3] / 2.0);
    probe.mouse_down(at, 1);
    probe.mouse_move((at.0 + 20.0, at.1), 1);
    probe.mouse_move((at.0 + 40.0, at.1), 1);
    probe.mouse_up(4);
    let (transparency, _) = look(&host);
    assert!(
        (transparency - 0.4).abs() < 0.011,
        "40 px is 0.4: {transparency}"
    );
    assert_eq!(history(&host), before + 1, "a drag is one undo step");
    probe.mouse_down(at, 1);
    probe.mouse_move((at.0 + 300.0, at.1), 2);
    probe.mouse_up(4);
    assert_eq!(look(&host).0, 1.0, "Transparency stops at 1");
    probe.mouse_down(at, 1);
    probe.mouse_up(4);
    probe.step(2);
    assert!(
        probe.asked_for_focus("Field_Transparency"),
        "a click types in it"
    );
    probe.type_text("0", 2);
    assert_eq!(
        probe.content("Field_Transparency").as_deref(),
        Some("0"),
        "typing replaces the whole number"
    );
    let away = probe.rect("PropertiesFilter").expect("the filter row");
    probe.mouse_down((away[0] + away[2] - 4.0, away[1] + 2.0), 1);
    probe.mouse_up(4);
    assert_eq!(look(&host).0, 0.0, "clicking away keeps it");
    probe.mouse_down(at, 1);
    probe.mouse_up(4);
    probe.type_text("1", 2);
    probe.press_key("Escape", false, false, false, None, 4);
    assert_eq!(look(&host).0, 0.0, "Escape lets it go");
    assert_eq!(
        probe.content("Field_Transparency").as_deref(),
        Some("0"),
        "and the field shows the value again"
    );

    let size = probe.rect("Property_Size").expect("the Size row");
    let letter = probe
        .elements
        .iter()
        .filter(|(name, rect)| {
            name.as_str() == "AxisLetter" && rect[1] >= size[1] && rect[1] < size[1] + size[3]
        })
        .map(|(_, rect)| *rect)
        .min_by(|a, b| a[0].total_cmp(&b[0]))
        .expect("the X letter");
    let at = (letter[0] + letter[2] / 2.0, letter[1] + letter[3] / 2.0);
    probe.mouse_down(at, 1);
    probe.mouse_move((at.0 + 50.0, at.1), 2);
    probe.mouse_up(4);
    let (_, size) = look(&host);
    assert!(
        (size.x - 1.5).abs() < 0.011 && size.y == 1.0 && size.z == 1.0,
        "X grew by 0.5: {size:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn category_menu_overlays_material_flyout() {
    let mut project = scratch_project("material-category-menu");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to paint");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(10);
    assert!(
        probe.press("MaterialField", 10),
        "the Material row opens its flyout"
    );
    assert!(probe.holds("MaterialFlyout"), "the flyout is up");
    assert!(
        probe.holds("MaterialCategory"),
        "the flyout offers its categories: {:?}",
        probe.logs
    );
    {
        assert!(
            probe.press("MaterialCategory", 10),
            "the category menu opens"
        );
        assert!(
            probe.holds("MaterialFlyout"),
            "over the flyout, which stays"
        );
        let option = probe
            .text_under("SelectList")
            .into_iter()
            .find(|name| name != "All materials")
            .map(|name| format!("Option_{name}"))
            .expect("a category to choose");
        assert!(probe.press(&option, 10), "a category is chosen");
        assert!(probe.holds("MaterialFlyout"), "the flyout is still up");
        assert!(!probe.holds(&option), "and the menu closed");
    }
    assert!(probe.press("MaterialDone", 10));
    assert!(!probe.holds("MaterialFlyout"), "Done closes it");
    assert!(
        probe.press("MaterialField", 10),
        "the Material row opens it again"
    );
    assert!(probe.holds("MaterialFlyout"), "the flyout is up again");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn divider_drag_resizes_name_column() {
    let mut project = scratch_project("properties-seam");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(4);
    let name_in = |probe: &ShellProbe, row: &str| {
        let row = probe.rect(row).expect("the row");
        probe
            .elements
            .iter()
            .filter(|(name, rect)| {
                name.as_str() == "Name" && rect[1] >= row[1] && rect[1] < row[1] + row[3]
            })
            .map(|(_, rect)| *rect)
            .next()
            .expect("its name")
    };
    let before = name_in(&probe, "Property_Transparency");
    let position = probe.rect("Property_Position").expect("the Position row");
    let stacked = name_in(&probe, "Property_Position");
    assert!(
        stacked[2] > position[2] * 0.8,
        "three numbers in a narrow panel go under a name of their own: {stacked:?} in {position:?}"
    );
    let seam = probe
        .elements
        .iter()
        .find(|(name, rect)| {
            name.as_str() == "ColumnSeam" && rect[1] >= before[1] && rect[1] < before[1] + before[3]
        })
        .map(|(_, rect)| *rect)
        .expect("the row's seam");
    let at = (seam[0] + seam[2] / 2.0, seam[1] + seam[3] / 2.0);
    probe.mouse_down(at, 1);
    probe.mouse_move((at.0 + 30.0, at.1), 1);
    probe.mouse_move((at.0 + 40.0, at.1), 1);
    probe.mouse_up(4);
    let after = name_in(&probe, "Property_Transparency");
    assert!(
        (after[2] - before[2] - 40.0).abs() < 3.0,
        "the column follows the seam: {} → {}",
        before[2],
        after[2]
    );
    let other = name_in(&probe, "Property_Color");
    assert!(
        (other[2] - after[2]).abs() < 1.0,
        "every row's column moved"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn properties_feature_passes_isolated_spec() {
    super::tasks::run_feature_spec(
        include_str!("properties_feature.astra"),
        "properties_feature",
    );
}

#[test]
fn number_fields_read_expressions_units_and_changes() {
    super::tasks::run_feature_spec(include_str!("numbers_feature.astra"), "numbers_feature");
}

#[test]
fn number_rows_accept_expressions_and_relative_changes() {
    let mut project = scratch_project("number-expressions");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to edit");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let transparency = || {
        host.project
            .borrow()
            .document()
            .arena()
            .object(part)
            .and_then(|object| object.renderable.as_ref().map(|look| look.transparency))
            .expect("the part is drawn")
    };
    assert!(
        probe.submit("Field_Transparency", "2*0.25", 10),
        "the row is shown"
    );
    assert!(
        (transparency() - 0.5).abs() < 1e-6,
        "arithmetic: {}",
        transparency()
    );
    assert!(probe.submit("Field_Transparency", "+=0.1", 10));
    assert!(
        (transparency() - 0.6).abs() < 1e-6,
        "a change to what it held: {}",
        transparency()
    );
    assert!(probe.submit("Field_Transparency", "nonsense", 10));
    assert!(
        (transparency() - 0.6).abs() < 1e-6,
        "what is not a number leaves it"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn empty_feature_panels_display_guidance() {
    let project = scratch_project("empty-panels");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    for (panel, state, title) in [
        ("Bakes", "BakeEmpty", "No bakes"),
        ("TextureGraph", "TexGraphEmpty", "No texture graph open"),
        ("Image", "ImageEmpty", "No image open"),
    ] {
        super::show_panel(&host, &mut probe, panel);
        let said = probe.text_under(state);
        assert!(
            said.iter().any(|text| text == title) && said.len() >= 2,
            "{panel} says it is empty and what to do: {said:?}"
        );
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn undo_labels_step_and_highlights_changes() {
    let mut project = scratch_project("undo-step");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to edit");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.submit("Field_Transparency", "0.5", 10));
    let history = host
        .invoke("document.history", &json!({}))
        .expect("the history");
    assert_eq!(history["undo"], json!("Set Transparency on Block"));
    assert_eq!(
        history["subjects"],
        json!([part]),
        "the step names what it changed"
    );

    let lit = |probe: &mut ShellProbe| {
        probe
            .viewport("viewport.state", json!({}))
            .expect("view state")["treeHover"]
            .clone()
    };
    let [x, y, w, h] = probe.rect("Ribbon_undo").expect("the ribbon's Undo");
    probe.hover("Ribbon_undo", (x + w * 0.5, y + h * 0.5), 6);
    assert_eq!(
        lit(&mut probe),
        json!(part),
        "hovering Undo lights what it would take back"
    );
    probe.step(60);
    let said = probe.text_under("RibbonHint").join(" ");
    assert!(
        said.contains("Undo Set Transparency on Block"),
        "its hint names the step: {said:?}"
    );
    probe.unhover("Ribbon_undo", 6);
    assert_eq!(lit(&mut probe), Value::Null);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn selection_edit_groups_accepted_changes_for_undo() {
    let mut project = scratch_project("many");
    let document = project.document_mut();
    let blocks: Vec<_> = (0..3)
        .map(|_| {
            document
                .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
                .unwrap()
        })
        .collect();
    let folder = document.insert_instance(ClassId::Folder, None).unwrap();
    document.set_selection(blocks.iter().copied().chain([folder]));
    let host = StudioHost::new(project);
    let invoke =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let history = || host.project.borrow().document().history().len();
    let transparency = |id| {
        let project = host.project.borrow();
        asterune_game_core::reflection::read(
            project.document().arena(),
            id,
            "Renderable.Transparency",
        )
        .unwrap()
    };

    let before = history();
    let reply = invoke(
        "setSelectionProperty",
        json!({ "name": "Renderable.Transparency", "value": 0.5 }),
    )
    .unwrap();
    assert_eq!(
        reply,
        json!({ "kind": "count", "count": 3 }),
        "the folder has none"
    );
    assert_eq!(history(), before + 1);
    for &id in &blocks {
        assert_eq!(
            transparency(id),
            asterune_game_core::reflection::Variant::Float(0.5)
        );
    }

    let refused = invoke(
        "setSelectionProperty",
        json!({ "name": "Geometry.Size", "value": [-1.0, 1.0, 1.0] }),
    );
    assert!(refused.is_err(), "a negative size lands nowhere");
    assert_eq!(history(), before + 1);

    invoke("undo", json!({})).unwrap();
    for &id in &blocks {
        assert_eq!(
            transparency(id),
            asterune_game_core::reflection::Variant::Float(0.0)
        );
    }
}

#[test]
fn material_picker_categories_match_enum() {
    use asterune_game_core::enums::{MaterialCategory, material_category};
    let source =
        include_str!("../../../../../engine/assets/studio/features/pickers/MaterialCatalog.astra");
    let table = &source[source.find("local CATEGORIES").expect("the table")..];
    let table = &table[..table.find("\n}\n").expect("its end")];
    let mut listed = Vec::new();
    for block in table.split("{ id = \"").skip(1) {
        let id = &block[..block.find('"').unwrap()];
        let materials = &block[block.find("materials = {").expect("its materials")..];
        for name in materials.split('"').skip(1).step_by(2) {
            listed.push((id.to_owned(), name.to_owned()));
        }
    }
    let mut expected: Vec<(String, String)> = MATERIALS
        .iter()
        .enumerate()
        .map(|(id, (name, _))| {
            let category: MaterialCategory = material_category(id as u8);
            (category.name().to_lowercase(), (*name).to_owned())
        })
        .collect();
    listed.sort();
    expected.sort();
    assert_eq!(listed, expected);
}
