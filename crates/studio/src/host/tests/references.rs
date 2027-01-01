use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::reflection::Variant;

use super::*;
use crate::host::properties;
use crate::studio_assets::STUDIO_MAIN;
use crate::{library, test_support};

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Scratch")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

struct Rig {
    part: InstanceId,
    left: InstanceId,
    right: InstanceId,
    beam: InstanceId,
    decal: InstanceId,
    variant: InstanceId,
}

fn rig(project: &mut StudioProject) -> Rig {
    let document = project.document_mut();
    let part = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a part");
    let left = document
        .insert_instance(ClassId::Object, Some(part))
        .expect("an attachment");
    document.rename(left, "Left").unwrap();
    let right = document
        .insert_instance(ClassId::Object, Some(part))
        .expect("another");
    document.rename(right, "Right").unwrap();
    let beam = document
        .insert_instance(ClassId::Beam, Some(part))
        .expect("a beam");
    let decal = document
        .insert_instance(ClassId::Decal, Some(part))
        .expect("a decal");
    let service = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Materials)
        .map(|node| node.id)
        .expect("Materials");
    let variant = document
        .insert_instance(ClassId::MaterialVariant, Some(service))
        .expect("a variant");
    document.rename(variant, "Glow").unwrap();
    Rig {
        part,
        left,
        right,
        beam,
        decal,
        variant,
    }
}

fn row(document: &crate::StudioDocument, id: InstanceId, name: &str) -> Value {
    properties::groups(document, Some(id), None)
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["properties"].as_array().cloned().unwrap_or_default())
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no {name} row"))
}

fn set(
    document: &mut crate::StudioDocument,
    id: InstanceId,
    name: &str,
    value: Value,
) -> anyhow::Result<()> {
    properties::set(document, id, name, &value)
}

#[test]
fn reference_rows_show_target_and_accepted_types() {
    let mut project = scratch_project("reference-rows");
    let rig = rig(&mut project);
    let document = project.document_mut();

    let attachment = row(document, rig.beam, "Attachment0");
    assert_eq!(attachment["kind"], "ref");
    assert_eq!(attachment["value"], "");
    assert_eq!(attachment["target"], Value::Null);
    assert_eq!(attachment["accepts"]["classes"], json!(["Object"]));
    assert_eq!(
        attachment["create"]["class"], "Object",
        "a beam on an Object can make its end point"
    );

    let parent = row(document, rig.beam, "Parent");
    assert_eq!(parent["kind"], "ref");
    assert_eq!(parent["readOnly"], true);
    assert_eq!(
        parent["target"]["id"],
        json!(rig.part),
        "read-only rows still say where to go"
    );

    let texture = row(document, rig.decal, "Texture");
    assert_eq!(texture["kind"], "content");
    assert_eq!(texture["accepts"]["assets"], json!(["image"]));
    assert_eq!(texture["accepts"]["builtin"], json!(["image"]));

    let shader = row(document, rig.variant, "Shader");
    assert_eq!(shader["kind"], "ref");
    assert_eq!(shader["accepts"]["classes"], json!(["SurfaceShader"]));
    assert_eq!(shader["create"]["class"], "SurfaceShader");
    let groups = properties::groups(document, Some(rig.variant), None);
    assert!(
        !groups.to_string().contains("\"name\":\"SurfaceShader\""),
        "an empty inline shader is not shown"
    );

    let rigged = document.insert_instance(ClassId::Object, None).unwrap();
    document
        .add_builtin(
            [rigged],
            asterune_game_core::instance::object::ComponentKind::Animator,
        )
        .unwrap();
    let root = row(document, rigged, "Animator.SkeletonRoot");
    assert_eq!(root["kind"], "ref");
    assert_eq!(root["accepts"]["classes"], json!(["Object"]));

    let light = document
        .insert_instance(ClassId::PointLight, Some(rig.part))
        .unwrap();
    assert_eq!(
        row(document, light, "Texture")["accepts"]["builtin"],
        json!(["cookie"])
    );
    assert_eq!(
        row(document, light, "IesProfile")["accepts"],
        json!({ "assets": ["lightProfile"], "builtin": ["lightProfile"] }),
        "a light takes the engine's profiles and the project's .ies files"
    );
}

#[test]
fn references_are_set_by_id_or_by_name_and_checked() {
    let mut project = scratch_project("reference-set");
    let rig = rig(&mut project);
    let document = project.document_mut();

    set(
        document,
        rig.beam,
        "Attachment0",
        json!({ "id": rig.right }),
    )
    .expect("by id");
    let attachment = row(document, rig.beam, "Attachment0");
    assert_eq!(attachment["value"], "Right");
    assert_eq!(attachment["target"]["id"], json!(rig.right));
    assert_eq!(attachment["target"]["class"], "Object");
    assert!(
        attachment["target"]["path"]
            .as_str()
            .unwrap()
            .ends_with(".Right")
    );

    set(document, rig.beam, "Attachment1", json!("Left")).expect("by name, as agents do");
    assert_eq!(
        row(document, rig.beam, "Attachment1")["target"]["id"],
        json!(rig.left)
    );

    let wrong = set(
        document,
        rig.beam,
        "Attachment0",
        json!({ "id": rig.decal }),
    );
    assert!(wrong.is_err(), "a decal is not an attachment");
    assert_eq!(
        row(document, rig.beam, "Attachment0")["target"]["id"],
        json!(rig.right),
        "and nothing changed"
    );

    set(document, rig.beam, "Attachment0", json!("")).expect("cleared");
    assert_eq!(
        row(document, rig.beam, "Attachment0")["target"],
        Value::Null
    );

    set(
        document,
        rig.decal,
        "Texture",
        json!("astasset://decals/puddle"),
    )
    .unwrap();
    let texture = row(document, rig.decal, "Texture");
    assert_eq!(texture["target"]["name"], "Puddle");
    assert_eq!(texture["target"]["source"], "builtin");
    set(
        document,
        rig.decal,
        "Texture",
        json!("asset://images/Nowhere.png"),
    )
    .unwrap();
    assert_eq!(
        row(document, rig.decal, "Texture")["target"]["missing"],
        true
    );
}

#[test]
fn reference_target_creation_is_single_undo_step() {
    let mut project = scratch_project("reference-create");
    let rig = rig(&mut project);
    let document = project.document_mut();

    let shader = document
        .create_reference(rig.variant, "Shader", ClassId::SurfaceShader)
        .expect("a SurfaceShader is made for the variant");
    let arena = document.arena();
    let node = arena.get(shader).unwrap();
    assert_eq!(node.class, ClassId::SurfaceShader);
    assert_eq!(node.name, "Glow", "named after its variant");
    let folder = arena.get(node.parent.unwrap()).unwrap();
    assert_eq!(
        (folder.class, folder.name.as_str()),
        (ClassId::Folder, "Shaders")
    );
    assert_eq!(
        arena.get(folder.parent.unwrap()).unwrap().class,
        ClassId::Materials
    );
    assert_eq!(
        row(document, rig.variant, "Shader")["target"]["id"],
        json!(shader)
    );

    let attachment = document
        .create_reference(rig.beam, "Attachment0", ClassId::Object)
        .expect("an attachment is made on the beam's part");
    assert_eq!(
        document.arena().get(attachment).unwrap().parent,
        Some(rig.part)
    );
    assert_eq!(
        document.arena().get(attachment).unwrap().name,
        "Attachment0"
    );

    assert!(document.undo().unwrap());
    assert!(
        document.arena().get(attachment).is_none(),
        "undo takes the attachment away"
    );
    assert_eq!(
        row(document, rig.beam, "Attachment0")["target"],
        Value::Null,
        "and the link"
    );
    assert!(document.arena().get(shader).is_some());
}

#[test]
fn inline_shader_moves_into_shader_instance() {
    let mut project = scratch_project("reference-extract");
    let rig = rig(&mut project);
    let document = project.document_mut();
    let source = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    return base;\n}\n";
    set(document, rig.variant, "SurfaceShader", json!(source)).unwrap();
    let inline = row(document, rig.variant, "SurfaceShader");
    assert_eq!(inline["readOnly"], true);
    assert_eq!(inline["action"]["id"], "extractShader");
    assert_eq!(inline["deprecated"], true);

    let made = document.extract_shader(rig.variant).expect("moved");
    let InstanceComponent::ShaderSource(shader) = &document.arena().get(made).unwrap().component
    else {
        panic!("a shader instance");
    };
    assert_eq!(shader.source, source);
    let InstanceComponent::MaterialVariant(variant) =
        &document.arena().get(rig.variant).unwrap().component
    else {
        panic!("the variant");
    };
    assert_eq!(variant.shader, Some(made));
    assert!(variant.surface_shader.is_empty(), "the inline copy is gone");
    assert!(
        document.extract_shader(rig.variant).is_err(),
        "nothing left to move"
    );
}

#[test]
fn shaders_open_as_wgsl_and_built_in_content_is_listed() {
    let mut project = scratch_project("reference-shader-source");
    let rig = rig(&mut project);
    let shader = project
        .document_mut()
        .create_reference(rig.variant, "Shader", ClassId::SurfaceShader)
        .unwrap();
    let host = StudioHost::new(project);
    let source = host
        .invoke("document.source", &json!({ "id": shader }))
        .unwrap();
    assert_eq!(source["language"], "wgsl");
    assert!(source["source"].as_str().unwrap().contains("fn surface"));
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setProperty", "id": shader, "name": "Source", "value": "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput { return base; }" } }),
    )
    .expect("the editor saves a shader like a script");
    let source = host
        .invoke("document.source", &json!({ "id": shader }))
        .unwrap();
    assert!(source["source"].as_str().unwrap().contains("return base;"));

    let builtins = host.invoke("assets.builtins", &json!({})).unwrap();
    let all = builtins.as_array().unwrap();
    for kind in ["image", "particle", "cookie", "lightProfile", "colorGrade"] {
        assert!(
            all.iter().any(|item| item["kind"] == kind),
            "no built-in {kind}"
        );
    }
    assert!(
        all.iter()
            .all(|item| item["id"].as_str().unwrap().starts_with("astasset://"))
    );
}

#[test]
fn reference_fields_pick_drop_and_make_targets() {
    let mut project = scratch_project("reference-panel");
    let rig = rig(&mut project);
    project.document_mut().set_selection([rig.beam]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let attachment = |host: &StudioHost, name: &str| {
        let project = host.project.borrow();
        row(project.document(), rig.beam, name)["target"]["id"].clone()
    };

    assert!(
        probe.holds("Reference_Attachment0"),
        "a reference draws as a field"
    );
    assert!(
        probe.press("Reference_Attachment0", 20),
        "which opens the picker"
    );
    assert!(probe.holds("ReferencePicker"));
    assert!(
        probe.holds("Pick_Left") && probe.holds("Pick_Right"),
        "listing the attachments"
    );
    assert!(!probe.holds("Pick_Beam"), "and not what it does not take");
    let unset = attachment(&host, "Attachment0");
    let preview = |host: &StudioHost| {
        host.project
            .borrow()
            .document()
            .preview()
            .map(|open| open.label.clone())
    };
    let [x, y, w, h] = probe.rect("Pick_Left").expect("the row");
    probe.hover("Pick_Left", (x + w * 0.5, y + h * 0.5), 6);
    assert_eq!(
        attachment(&host, "Attachment0"),
        json!(rig.left),
        "hovered, it is tried on"
    );
    assert_eq!(preview(&host).as_deref(), Some("Set Attachment0 on Beam"));
    probe.unhover("Pick_Left", 6);
    assert_eq!(attachment(&host, "Attachment0"), unset, "and taken back");
    assert_eq!(preview(&host), None);
    assert!(probe.press("Pick_Right", 20));
    assert!(!probe.holds("ReferencePicker"), "a pick closes it");
    assert_eq!(attachment(&host, "Attachment0"), json!(rig.right));
    assert_eq!(
        host.project.borrow().document().undo_label(),
        Some("Set Attachment0 on Beam"),
        "a pick is one step naming what it set"
    );
    assert!(probe.holds("ReferenceGoTo_Attachment0") && probe.holds("ReferenceClear_Attachment0"));

    let field = probe
        .rect("Reference_Attachment1")
        .expect("the other field");
    let centre = (field[0] + field[2] / 2.0, field[1] + field[3] / 2.0);
    let row_name = format!("Row_{}", rig.left);
    let from = probe
        .rect(&row_name)
        .expect("the attachment's Explorer row");
    assert!(probe.drag(&row_name, (from[0] + 20.0, from[1] + 6.0), centre, 12));
    assert_eq!(
        attachment(&host, "Attachment1"),
        json!(rig.left),
        "an Explorer row dropped on the field sets it"
    );
    let decal_row = format!("Row_{}", rig.decal);
    let from = probe.rect(&decal_row).expect("the decal's row");
    probe.drag(&decal_row, (from[0] + 20.0, from[1] + 6.0), centre, 12);
    assert_eq!(
        attachment(&host, "Attachment1"),
        json!(rig.left),
        "a decal dropped on an attachment field does nothing"
    );

    assert!(
        probe.press("ReferenceGoTo_Attachment0", 20),
        "go to selects the target"
    );
    assert_eq!(
        host.project
            .borrow()
            .document()
            .selection()
            .collect::<Vec<_>>(),
        vec![rig.right]
    );

    host.invoke("document.select", &json!({ "ids": [rig.variant] }))
        .expect("select the variant");
    probe.step(20);
    assert!(
        probe.holds("Reference_Shader"),
        "the variant's shader is a field"
    );
    assert!(probe.press("Reference_Shader", 20));
    assert!(probe.press("Pick_Create", 30), "New SurfaceShader");
    let shader = {
        let project = host.project.borrow();
        let found = row(project.document(), rig.variant, "Shader")["target"]["id"].as_u64();
        found.expect("the variant points at the new shader")
    };
    probe.step(10);
    assert!(
        probe.holds(&format!("Tab_script-{shader}")) || probe.holds("CodeView"),
        "and the new shader opens in the code editor"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn armed_reference_accepts_compatible_click() {
    let mut project = scratch_project("reference-pick");
    let rig = rig(&mut project);
    let (model, held) = {
        let document = project.document_mut();
        let model = document
            .insert_instance(ClassId::Object, None)
            .expect("a model");
        let held = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(model),
            )
            .expect("a part in it");
        (model, held)
    };
    let host = StudioHost::new(project);
    let target = |host: &StudioHost, owner: InstanceId, name: &str| {
        let project = host.project.borrow();
        row(project.document(), owner, name)["target"]["id"].clone()
    };
    let pick = |id: InstanceId| {
        host.invoke("viewport.pick", &json!({ "id": id, "x": 10, "y": 20 }))
            .expect("the click is taken");
        host.poll()
            .into_iter()
            .rfind(|event| event["kind"] == "referencePick")
            .unwrap_or(Value::Null)
    };

    assert!(
        host.invoke(
            "references.beginPick",
            &json!({ "id": rig.beam, "name": "Color" })
        )
        .is_err(),
        "only a property that points at an instance is picked"
    );
    let armed = host
        .invoke(
            "references.beginPick",
            &json!({ "id": rig.beam, "name": "Attachment0" }),
        )
        .expect("arm Attachment0");
    assert_eq!(armed["class"], "Object");

    let told = pick(rig.part);
    assert_eq!(told["state"], "choose", "the block holds two points");
    let offered: Vec<u64> = told["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|candidate| candidate["id"].as_u64())
        .collect();
    assert_eq!(
        offered,
        vec![rig.part, rig.left, rig.right],
        "it or its points"
    );
    assert_eq!(told["x"].as_f64(), Some(10.0));
    assert_eq!(
        host.project.borrow().document().selection().count(),
        0,
        "a pick never changes the selection"
    );
    let answer = host
        .invoke(
            "references.pick",
            &json!({ "id": rig.right, "exact": true }),
        )
        .unwrap();
    assert_eq!(answer["state"], "done");
    assert_eq!(target(&host, rig.beam, "Attachment0"), json!(rig.right));
    assert_eq!(
        host.invoke("references.pickState", &Value::Null).unwrap(),
        Value::Null,
        "a pick that is set is put down"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    assert_eq!(
        target(&host, rig.beam, "Attachment0"),
        Value::Null,
        "one undo step"
    );

    host.invoke(
        "references.beginPick",
        &json!({ "id": rig.beam, "name": "Attachment1" }),
    )
    .unwrap();
    assert_eq!(pick(rig.variant)["state"], "miss", "a variant is no Object");
    assert!(
        host.invoke("references.pickState", &Value::Null)
            .unwrap()
            .is_object(),
        "a miss stays armed"
    );
    assert_eq!(pick(rig.left)["state"], "done");
    assert_eq!(target(&host, rig.beam, "Attachment1"), json!(rig.left));

    host.invoke(
        "references.beginPick",
        &json!({ "id": rig.beam, "name": "Attachment1" }),
    )
    .unwrap();
    assert_eq!(pick(held)["state"], "done");
    assert_eq!(target(&host, rig.beam, "Attachment1"), json!(held));
    let _ = model;

    host.invoke(
        "references.beginPick",
        &json!({ "id": rig.beam, "name": "Attachment0" }),
    )
    .unwrap();
    assert_eq!(
        host.invoke("references.cancelPick", &Value::Null).unwrap(),
        json!(true)
    );
    host.invoke("viewport.pick", &json!({ "id": rig.part }))
        .unwrap();
    assert_eq!(
        host.project
            .borrow()
            .document()
            .selection()
            .collect::<Vec<_>>(),
        vec![rig.part],
        "with the pick down, a click selects again"
    );
}

#[test]
fn viewport_pick_completes_panel_reference_selection() {
    let mut project = scratch_project("reference-pick-panel");
    let rig = rig(&mut project);
    project.document_mut().set_selection([rig.beam]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let target = |host: &StudioHost, name: &str| {
        let project = host.project.borrow();
        row(project.document(), rig.beam, name)["target"]["id"].clone()
    };

    assert!(
        probe.press("ReferencePick_Attachment0", 20),
        "the field has a pick button"
    );
    assert!(
        probe.holds("PickBanner"),
        "the viewport says what a click sets"
    );
    probe.key("Escape", false, false, 20);
    assert!(!probe.holds("PickBanner"), "Esc puts the pick down");

    assert!(probe.press("ReferencePick_Attachment0", 20));
    host.invoke(
        "viewport.pick",
        &json!({ "id": rig.part, "x": 700, "y": 400 }),
    )
    .unwrap();
    probe.step(20);
    assert!(
        probe.holds(&format!("MenuEntry_pick-{}", rig.left)),
        "a block holding points asks which"
    );
    assert!(probe.press(&format!("MenuEntry_pick-{}", rig.left), 20));
    assert_eq!(target(&host, "Attachment0"), json!(rig.left));
    assert!(!probe.holds("PickBanner"));

    assert!(probe.press("ReferencePick_Attachment1", 20));
    let row_name = format!("Row_{}", rig.right);
    assert!(probe.press(&row_name, 20), "an Explorer row is clicked");
    assert_eq!(
        target(&host, "Attachment1"),
        json!(rig.right),
        "which sets the reference instead of selecting"
    );
    assert_eq!(
        host.project
            .borrow()
            .document()
            .selection()
            .collect::<Vec<_>>(),
        vec![rig.beam]
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn png(path: &std::path::Path, width: u32, height: u32, tint: [u8; 3]) {
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        let checker = ((x / 8) + (y / 8)) % 2 == 0;
        let shade = if checker { 255 } else { 170 };
        image::Rgba([
            (u32::from(tint[0]) * shade / 255) as u8,
            (u32::from(tint[1]) * shade / 255) as u8,
            (u32::from(tint[2]) * shade / 255) as u8,
            255,
        ])
    });
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image.save(path).unwrap();
}

#[test]
fn references_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the reference captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    std::fs::create_dir_all(&dir).expect("capture dir");
    let mut project = scratch_project("reference-capture");
    let root = library::root(&project);
    png(&root.join("images/signs/Exit.png"), 128, 64, [220, 60, 40]);
    png(&root.join("images/Bricks.png"), 64, 64, [150, 80, 60]);
    png(&root.join("images/ui/Logo.png"), 64, 64, [60, 120, 220]);
    std::fs::create_dir_all(root.join("lighting")).unwrap();
    std::fs::write(
        root.join("lighting/Downlight.ies"),
        include_bytes!("../../../../../engine/assets/textures/lighting/ies/downlight.ies"),
    )
    .unwrap();
    std::fs::write(
        root.join("lighting/Flat.cube"),
        "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
    )
    .unwrap();
    let rig = rig(&mut project);
    project.document_mut().set_selection([rig.beam]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (W, H), 120, true).expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the reference captures");
        return;
    }
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setProperty", "id": rig.beam, "name": "Attachment0", "value": { "id": rig.left } } }),
    )
    .unwrap();
    probe.step(20);
    shot(&mut probe, "references-beam.png");
    assert!(probe.press("Reference_Attachment1", 20));
    shot(&mut probe, "references-picker.png");
    probe.key("Escape", false, false, 10);
    if probe.holds("ReferencePicker") {
        let _ = probe.press("PickerHead", 5);
    }

    let field = probe.rect("Reference_Attachment1").expect("the field");
    let centre = (field[0] + field[2] / 2.0, field[1] + field[3] / 2.0);
    let row_name = format!("Row_{}", rig.right);
    let from = probe.rect(&row_name).expect("the attachment's row");
    probe.hold(&row_name, (from[0] + 20.0, from[1] + 6.0), centre, 12);
    shot(&mut probe, "references-drag.png");
    probe.release(&row_name, 12);

    host.invoke("document.select", &json!({ "ids": [rig.decal] }))
        .unwrap();
    probe.step(20);
    assert!(probe.press("Reference_Texture", 20));
    probe.capture();
    probe.rgba = None;
    probe.step(30);
    probe.capture();
    probe.rgba = None;
    probe.step(10);
    shot(&mut probe, "references-content.png");
    assert!(probe.press("Pick_Exit.png", 20));
    shot(&mut probe, "references-decal.png");
    assert!(probe.press("Reference_Texture", 60));
    shot(&mut probe, "references-content-again.png");
    probe.key("Escape", false, false, 10);

    host.invoke("document.select", &json!({ "ids": [rig.variant] }))
        .unwrap();
    probe.step(20);
    assert!(probe.press("Reference_Shader", 20));
    assert!(probe.press("Pick_Create", 40));
    host.invoke("document.select", &json!({ "ids": [rig.variant] }))
        .unwrap();
    probe.step(30);
    shot(&mut probe, "references-shader.png");

    host.invoke("document.select", &json!({ "ids": [rig.beam] }))
        .unwrap();
    probe.step(20);
    assert!(probe.press("ReferencePick_Attachment1", 20));
    shot(&mut probe, "references-pick-banner.png");
    host.invoke(
        "viewport.pick",
        &json!({ "id": rig.part, "x": 700, "y": 420 }),
    )
    .unwrap();
    probe.step(20);
    shot(&mut probe, "references-pick-choose.png");
    probe.key("Escape", false, false, 10);
    probe.key("Escape", false, false, 10);
    host.invoke("document.select", &json!({ "ids": [rig.left] }))
        .unwrap();
    probe.step(20);
    if probe.press("SubjectUsedBy", 20) {
        shot(&mut probe, "references-used-by.png");
        probe.key("Escape", false, false, 10);
    }
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setProperty", "id": rig.decal, "name": "Texture", "value": "asset://images/Gone.png" } }),
    )
    .unwrap();
    host.invoke("shell.reveal", &json!({ "panel": "Problems" }))
        .ok();
    probe.step(20);
    let _ = probe.press("Tab_Problems", 20);
    probe.step(40);
    shot(&mut probe, "references-problems.png");
    let _ = probe.press("Tab_Assets", 20);
    probe.step(40);
    shot(&mut probe, "references-lighting-assets.png");
    if probe.press("AssetFolder_lighting", 20) {
        probe.step(30);
        shot(&mut probe, "references-lighting-folder.png");
    }
}

#[test]
fn broken_references_are_problems_until_fixed() {
    let mut project = scratch_project("reference-check");
    let rig = rig(&mut project);
    let library = library::root(&project);
    std::fs::create_dir_all(library.join("images")).unwrap();
    png(&library.join("images/Logo.png"), 8, 8, [200, 40, 40]);
    std::fs::create_dir_all(library.join("BakedLighting/Place")).unwrap();
    std::fs::write(
        library.join("BakedLighting/Place/0123456789abcdef.astbake"),
        b"bake",
    )
    .unwrap();
    let (value, secret, sound) = {
        let document = project.document_mut();
        let storage = document
            .arena()
            .iter()
            .find(|node| node.class == ClassId::Server)
            .map(|node| node.id)
            .expect("Server");
        let secret = document
            .insert_instance(ClassId::SoundGroup, Some(storage))
            .unwrap();
        document.rename(secret, "Secret").unwrap();
        let value = document
            .insert_instance(ClassId::Sound, Some(rig.part))
            .unwrap();
        set(document, value, "SoundGroup", json!({ "id": secret })).unwrap();
        let sound = document
            .insert_instance(ClassId::Sound, Some(rig.part))
            .unwrap();
        set(document, sound, "Asset", json!("asset://images/Logo.png")).unwrap();
        let volume = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::LightProbeVolume,
                Some(rig.part),
            )
            .unwrap();
        set(
            document,
            volume,
            "LightProbeVolume.BakedLighting",
            json!("asset://BakedLighting/Place/0123456789abcdef.astbake"),
        )
        .unwrap();
        set(
            document,
            rig.decal,
            "Texture",
            json!("/home/someone/Pictures/sign.png"),
        )
        .unwrap();
        set(
            document,
            rig.beam,
            "Texture",
            json!("asset://images/Gone.png"),
        )
        .unwrap();
        set(document, rig.beam, "Attachment0", json!({ "id": rig.left })).unwrap();
        document
            .edit("Leave a dangling reference", |arena| {
                if let Some(node) = arena.get_mut(rig.beam)
                    && let InstanceComponent::Beam(beam) = &mut node.component
                {
                    beam.attachment1 = Some(987_654_321);
                }
                Ok(())
            })
            .unwrap();
        (value, secret, sound)
    };
    let found = |project: &StudioProject| {
        let document = project.document();
        reference_check::check(
            document.arena(),
            document.root(),
            &library::root(project),
            &mut library::SlotCache::default(),
        )
        .into_iter()
        .map(|problem| (problem.owner, problem.property, problem.code))
        .collect::<Vec<_>>()
    };
    let problems = found(&project);
    for expected in [
        (value, "SoundGroup".to_owned(), "server-only-target"),
        (sound, "Asset".to_owned(), "wrong-asset-kind"),
        (rig.decal, "Texture".to_owned(), "local-file"),
        (rig.beam, "Texture".to_owned(), "missing-asset"),
        (rig.beam, "Attachment1".to_owned(), "missing-target"),
    ] {
        assert!(problems.contains(&expected), "{expected:?} in {problems:?}");
    }
    assert!(
        !problems
            .iter()
            .any(|(owner, property, _)| *owner == rig.beam && property == "Attachment0"),
        "a good reference is no problem"
    );
    assert_eq!(problems.len(), 5, "{problems:?}");
    let _ = secret;

    let host = StudioHost::new(project);
    let listed = host
        .invoke("lang.problems", &Value::Null)
        .expect("problems");
    let group = listed["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["id"] == json!(rig.beam))
        .expect("the beam is listed")
        .clone();
    assert_eq!(group["kind"], "instance");
    assert_eq!(group["warnings"], 2);
    assert_eq!(group["problems"][0]["line"], 0);
    assert!(listed["warnings"].as_u64().unwrap() >= 5, "{listed}");

    {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        set(document, sound, "Asset", json!("")).unwrap();
        set(
            document,
            rig.beam,
            "Attachment1",
            json!({ "id": rig.right }),
        )
        .unwrap();
    }
    let listed = host
        .invoke("lang.problems", &Value::Null)
        .expect("problems");
    let beam = listed["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["id"] == json!(rig.beam))
        .expect("the beam still has its missing texture");
    assert_eq!(beam["warnings"], 1, "a fixed reference leaves the list");
    assert!(
        !listed["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|group| group["id"] == json!(sound)),
        "and so does a cleared one"
    );
}

#[test]
fn reference_index_follows_edits() {
    use asterune_studio_services::reference_check::ReferenceIndex;
    let mut project = scratch_project("reference-index");
    let rig = rig(&mut project);
    let library = library::root(&project);
    std::fs::create_dir_all(library.join("images")).unwrap();
    png(&library.join("images/Logo.png"), 8, 8, [200, 40, 40]);
    let full = |project: &StudioProject| {
        let document = project.document();
        let mut found: Vec<_> = reference_check::check(
            document.arena(),
            document.root(),
            &library,
            &mut library::SlotCache::default(),
        )
        .into_iter()
        .map(|problem| (problem.owner, problem.property, problem.code))
        .collect();
        found.sort();
        found
    };
    let paths = vec!["images/Logo.png".to_owned()];
    let mut index = ReferenceIndex::default();
    let mut indexed = |project: &StudioProject| {
        let document = project.document();
        let mut found: Vec<_> = index
            .check(document.arena(), document.root(), &library)
            .into_iter()
            .map(|problem| (problem.owner, problem.property, problem.code))
            .collect();
        found.sort();
        let tally = index.tally(document.arena(), &paths);
        let users = index.users(document.arena(), &paths[0]);
        assert_eq!(users, library::users_of(document.arena(), &paths[0]));
        (found, (tally, users))
    };
    let (found, (tally, users)) = indexed(&project);
    assert_eq!(found, full(&project));
    assert_eq!(tally[0].properties, 0);
    assert!(users.0.is_empty());

    let sound = {
        let document = project.document_mut();
        set(document, rig.decal, "Texture", json!("/tmp/sign.png")).unwrap();
        set(document, rig.beam, "Attachment0", json!({ "id": rig.left })).unwrap();
        let sound = document
            .insert_instance(ClassId::Sound, Some(rig.part))
            .unwrap();
        set(document, sound, "Asset", json!("asset://images/Logo.png")).unwrap();
        sound
    };
    let (found, (tally, users)) = indexed(&project);
    assert_eq!(found, full(&project));
    assert!(found.contains(&(rig.decal, "Texture".to_owned(), "local-file")));
    assert!(found.contains(&(sound, "Asset".to_owned(), "wrong-asset-kind")));
    assert_eq!(tally[0].properties, 1);
    assert_eq!(users.0, vec![(sound, "Asset".to_owned())]);

    let group = {
        let document = project.document_mut();
        let group = document
            .insert_instance(ClassId::SoundGroup, Some(rig.part))
            .unwrap();
        set(document, sound, "SoundGroup", json!({ "id": group })).unwrap();
        group
    };
    assert_eq!(indexed(&project).0, full(&project));
    let server = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Server)
        .map(|node| node.id)
        .unwrap();
    project
        .document_mut()
        .reparent(group, Some(server))
        .unwrap();
    let (found, _) = indexed(&project);
    assert_eq!(found, full(&project));
    assert!(found.contains(&(sound, "SoundGroup".to_owned(), "server-only-target")));

    project.document_mut().delete(vec![sound]).unwrap();
    let (found, (tally, users)) = indexed(&project);
    assert_eq!(found, full(&project));
    assert!(!found.iter().any(|(owner, ..)| *owner == sound));
    assert_eq!(tally[0].properties, 0);
    assert!(users.0.is_empty());
}

#[test]
fn reference_index_survives_large_delete_and_undo() {
    use asterune_studio_services::reference_check::ReferenceIndex;
    let mut project = scratch_project("reference-index-undo");
    let library = library::root(&project);
    std::fs::create_dir_all(library.join("images")).unwrap();
    png(&library.join("images/Logo.png"), 8, 8, [200, 40, 40]);
    let paths = vec!["images/Logo.png".to_owned()];
    let rust = asterune_build::Runtime::rust(asterune_build::Preset::Basic3d, "game");
    let full = |project: &StudioProject| {
        let document = project.document();
        let arena = document.arena();
        let mut found: Vec<_> = reference_check::check(
            arena,
            document.root(),
            &library,
            &mut library::SlotCache::default(),
        )
        .into_iter()
        .map(|problem| (problem.owner, problem.property, problem.code))
        .collect();
        found.sort();
        let users = library::users_of(arena, &paths[0]);
        let modules = crate::host::reference_check::module_problems(arena, &rust);
        (found, users.0.len(), modules)
    };
    let mut index = ReferenceIndex::default();
    let mut indexed = |project: &StudioProject| {
        let document = project.document();
        let arena = document.arena();
        let mut found: Vec<_> = index
            .check(arena, document.root(), &library)
            .into_iter()
            .map(|problem| (problem.owner, problem.property, problem.code))
            .collect();
        found.sort();
        let tally = index.tally(arena, &paths);
        assert_eq!(tally[0].properties, index.users(arena, &paths[0]).0.len());
        (
            found,
            tally[0].properties,
            index.module_problems(arena, &rust),
        )
    };
    let (folder, sounds) = {
        let document = project.document_mut();
        let server = document
            .arena()
            .iter()
            .find(|node| node.class == ClassId::Server)
            .unwrap()
            .id;
        let folder = document
            .insert_instance(ClassId::Folder, Some(server))
            .unwrap();
        let sounds: Vec<InstanceId> = (0..300)
            .map(|_| {
                let sound = document
                    .insert_instance(ClassId::Sound, Some(folder))
                    .unwrap();
                set(document, sound, "Asset", json!("asset://images/Logo.png")).unwrap();
                sound
            })
            .collect();
        (folder, sounds)
    };
    let before = indexed(&project);
    assert_eq!(before, full(&project));
    assert_eq!(before.1, 300);

    project.document_mut().delete(vec![folder]).unwrap();
    let gone = indexed(&project);
    assert_eq!(gone, full(&project));
    assert_eq!(gone.1, 0);

    project.document_mut().undo().unwrap();
    assert_eq!(indexed(&project), before);

    project.document_mut().delete(vec![folder]).unwrap();
    indexed(&project);
    project.document_mut().undo().unwrap();
    set(
        project.document_mut(),
        sounds[7],
        "Asset",
        json!("/tmp/hit.ogg"),
    )
    .unwrap();
    let changed = indexed(&project);
    assert_eq!(changed, full(&project));
    assert_eq!(changed.1, 299);
    assert!(
        changed
            .0
            .contains(&(sounds[7], "Asset".to_owned(), "local-file"))
    );
}

#[test]
fn asset_counts_follow_open_scene() {
    let root = scratch_game("reference-places");
    let host = StudioHost::new(StudioProject::open(&root).unwrap());
    let open = |key: &str| {
        host.invoke("project.openScene", &json!({ "key": key }))
            .unwrap();
        let started = std::time::Instant::now();
        while host.loading.borrow().is_some() {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(30),
                "{key} loads"
            );
            host.pump_load();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(host.project.borrow().scene_key(), Some(key));
    };
    let count = || {
        host.invoke("assets.references", &json!({ "path": "images/Logo.png" }))
            .unwrap()["count"]
            .as_u64()
            .unwrap()
    };
    let sound = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let speaker = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        let sound = document
            .insert_instance(ClassId::Sound, Some(speaker))
            .unwrap();
        set(document, sound, "Asset", json!("asset://images/Logo.png")).unwrap();
        sound
    };
    assert_eq!(count(), 1, "the lobby uses it");
    open("vault");
    assert_eq!(count(), 0, "the vault does not");
    open("lobby");
    assert_eq!(count(), 1, "back in the lobby");
    host.project
        .borrow_mut()
        .document_mut()
        .delete(vec![sound])
        .unwrap();
    assert_eq!(count(), 0);
    open("vault");
    open("lobby");
    assert_eq!(count(), 0, "the delete stays seen");
}

#[test]
fn reference_panel_lists_usages_and_warns_before_delete() {
    let mut project = scratch_project("used-by");
    let rig = rig(&mut project);
    {
        let document = project.document_mut();
        set(document, rig.beam, "Attachment0", json!({ "id": rig.left })).unwrap();
        let value = document
            .insert_instance(ClassId::Weld, Some(rig.part))
            .unwrap();
        document.rename(value, "Pointer").unwrap();
        set(document, value, "Object0", json!({ "id": rig.left })).unwrap();
        document.set_selection([rig.left]);
    }
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let users = host
        .invoke("document.usedBy", &json!({ "id": rig.left }))
        .unwrap();
    let mut via: Vec<String> = users
        .as_array()
        .unwrap()
        .iter()
        .map(|user| {
            format!(
                "{}.{}",
                user["name"].as_str().unwrap(),
                user["via"].as_str().unwrap()
            )
        })
        .collect();
    via.sort();
    assert_eq!(via, vec!["Beam.Attachment0", "Pointer.Object0"]);
    assert_eq!(
        host.invoke("document.usedBy", &json!({ "id": rig.right }))
            .unwrap(),
        json!([]),
        "nothing points at the other attachment"
    );

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(
        probe.holds("SubjectUsedBy"),
        "the identity row says it is used"
    );
    assert!(probe.press("SubjectUsedBy", 20));
    assert!(
        probe.holds("MenuEntry_used-by-1") && probe.holds("MenuEntry_used-by-2"),
        "listing both users"
    );
    let chosen = {
        let project = host.project.borrow();
        let first = &host
            .invoke("document.usedBy", &json!({ "id": rig.left }))
            .unwrap()[0];
        let _ = project;
        first["id"].as_u64().unwrap()
    };
    assert!(probe.press("MenuEntry_used-by-1", 20));
    assert_eq!(
        host.project
            .borrow()
            .document()
            .selection()
            .collect::<Vec<_>>(),
        vec![chosen],
        "choosing a user selects it"
    );

    host.invoke("document.select", &json!({ "ids": [rig.left] }))
        .unwrap();
    host.poll();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "delete" } }),
    )
    .unwrap();
    let warned = host.poll().into_iter().any(|event| {
        event["kind"] == "output"
            && event["severity"] == "warning"
            && event["text"].as_str().is_some_and(|text| {
                text.contains("Beam.Attachment0") && text.contains("2 properties")
            })
    });
    assert!(warned, "deleting a used instance says what pointed at it");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn attribute_and_property_references_share_index() {
    let mut project = scratch_project("attribute-reference");
    let rig = rig(&mut project);
    project.document_mut().set_selection([rig.part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let command =
        |name: &str, payload: Value| host.invoke("document.command", &super::edit(name, payload));
    let attribute = |host: &StudioHost| {
        host.project
            .borrow()
            .document()
            .arena()
            .attribute(rig.part, "Spawn")
            .cloned()
    };

    command(
        "addAttribute",
        json!({ "name": "Spawn", "value": { "clear": true } }),
    )
    .expect("an instance attribute is added pointing at nothing");
    assert_eq!(attribute(&host), Some(Variant::Instance(None)));
    assert!(
        command(
            "setAttribute",
            json!({ "name": "Spawn", "value": { "id": 987_654_321 } })
        )
        .is_err(),
        "it cannot point at what is not there"
    );
    command(
        "setAttribute",
        json!({ "name": "Spawn", "value": { "id": rig.left } }),
    )
    .unwrap();
    assert_eq!(attribute(&host), Some(Variant::Instance(Some(rig.left))));
    let rows = host
        .invoke("document.attributes", &json!({ "id": rig.part }))
        .unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Spawn")
        .unwrap()
        .clone();
    assert_eq!(row["kind"], "ref");
    assert_eq!(row["target"]["id"], json!(rig.left));
    assert_eq!(row["value"], "Left");

    let users = host
        .invoke("document.usedBy", &json!({ "id": rig.left }))
        .unwrap();
    assert!(
        users
            .as_array()
            .unwrap()
            .iter()
            .any(|user| user["id"] == json!(rig.part) && user["via"] == "@Spawn"),
        "used by lists the attribute: {users}"
    );

    host.invoke(
        "references.beginPick",
        &json!({ "id": rig.part, "name": "@Spawn" }),
    )
    .expect("an instance attribute can be picked in the scene");
    host.invoke("viewport.pick", &json!({ "id": rig.right }))
        .unwrap();
    assert_eq!(attribute(&host), Some(Variant::Instance(Some(rig.right))));

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(
        probe.holds("Reference_Spawn"),
        "the attribute draws as a reference field"
    );
    assert!(probe.holds("ReferencePick_Spawn"), "with a pick button");
    assert!(probe.press("ReferenceClear_Spawn", 20));
    assert_eq!(
        attribute(&host),
        Some(Variant::Instance(None)),
        "clearing keeps it an instance attribute"
    );
    assert!(probe.press("Reference_Spawn", 20), "which opens the picker");
    assert!(probe.press("Pick_Left", 20));
    assert_eq!(attribute(&host), Some(Variant::Instance(Some(rig.left))));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn build_diagnostics_identify_affected_instance() {
    let mut project = scratch_project("module-problems");
    let document = project.document_mut();
    let server = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Server)
        .unwrap()
        .id;
    let script = document
        .insert_instance(ClassId::Script, Some(server))
        .unwrap();
    let part = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    let emitter = document
        .insert_instance(ClassId::ParticleEmitter, Some(part))
        .unwrap();
    let mut index = asterune_studio_services::reference_check::ReferenceIndex::default();
    let rust = asterune_build::Runtime::rust(asterune_build::Preset::Basic3d, "game");
    assert_eq!(
        index.module_problems(project.document().arena(), &rust),
        crate::host::reference_check::module_problems(project.document().arena(), &rust)
    );
    let arena = project.document().arena();
    let found = index.module_problems(arena, &rust);
    let of = |id| found.iter().find(|problem| problem.owner == id).unwrap();
    assert!(of(script).error, "{found:?}");
    assert!(
        of(script).text.contains("astra module"),
        "{}",
        of(script).text
    );
    assert!(!of(emitter).error);
    assert!(
        of(emitter).text.contains("particles module"),
        "{}",
        of(emitter).text
    );
    assert!(
        found.iter().all(|problem| {
            !arena
                .full_name(problem.owner)
                .is_some_and(|path| path.starts_with("EngineUI"))
        }),
        "the engine's own interface is left alone"
    );
    let astra = asterune_build::Runtime::astra(asterune_build::Preset::Full);
    assert!(index.module_problems(arena, &astra).is_empty());
    project
        .document_mut()
        .delete(vec![script, emitter])
        .unwrap();
    let arena = project.document().arena();
    let left = index.module_problems(arena, &rust);
    assert_eq!(
        left,
        crate::host::reference_check::module_problems(arena, &rust)
    );
    assert!(
        !left
            .iter()
            .any(|problem| problem.owner == script || problem.owner == emitter),
        "{left:?}"
    );
}

#[test]
fn reference_picker_feature_search_and_choice() {
    super::tasks::run_feature_spec(
        include_str!("reference_picker_feature.astra"),
        "reference_picker_feature",
    );
}
