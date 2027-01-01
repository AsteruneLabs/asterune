use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::instance::GeometryComponent;

use super::*;
use crate::document::geometry;

#[test]
#[ignore]
fn modeling_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Modeling captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let open = |picked: usize| -> Option<ShellProbe> {
        let mut project = scratch_project("modeling-capture");
        let mut parts = Vec::new();
        for _ in 0..2 {
            parts.push(
                project
                    .document_mut()
                    .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
                    .expect("something to model"),
            );
        }
        project
            .document_mut()
            .set_selection(parts.iter().copied().take(picked));
        let host = StudioHost::new(project);
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let probe =
            shell::probe(&config(), bridge, (W, H), 120, true).expect("mount the Studio interface");
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
        if probe.rgba.is_none() {
            eprintln!("no GPU adapter; skipping the Modeling captures");
            return None;
        }
        Some(probe)
    };
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };

    let Some(mut probe) = open(0) else {
        return;
    };
    shot(&mut probe, "modeling-none.png");
    drop(probe);

    let mut probe = open(2).expect("a probe");
    shot(&mut probe, "modeling-two-parts.png");
    drop(probe);

    let mut probe = open(1).expect("a probe");
    shot(&mut probe, "modeling-part.png");
    assert!(probe.press("Mode_mesh", 20), "the mesh edit mode");
    shot(&mut probe, "modeling-mesh.png");
    assert!(probe.press("SelectAll", 20));
    shot(&mut probe, "modeling-faces.png");
    probe.press("MeshTool_Delete", 20);
    shot(&mut probe, "modeling-delete.png");
    assert!(probe.press("SelectEdge", 20));
    shot(&mut probe, "modeling-edges.png");
    assert!(probe.press("SelectVertex", 20));
    probe.press("SelectAll", 20);
    shot(&mut probe, "modeling-vertices.png");
    probe.press("MeshTool_Scale", 20);
    probe.hover("MeshTool_Merge", (0.5, 0.5), 20);
    shot(&mut probe, "modeling-hint.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn mesh_mode_applies_mesh_tools() {
    let mut project = scratch_project("modeling");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to model");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let geometry = |host: &StudioHost| -> GeometryComponent {
        let project = host.project.borrow();
        let document = project.document();
        let id = document.selection().next().expect("something is selected");
        geometry::geometry_of(document.arena(), id)
            .expect("the selection is a part with a mesh")
            .clone()
    };

    assert!(
        !probe.holds("ExtrudeFaces"),
        "no mesh tools before the mesh edit mode"
    );
    assert!(
        probe.press("Mode_mesh", 20),
        "the viewport offers the mesh edit mode: {:?}",
        probe
            .elements
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("InspectorBlock_mode") && probe.holds("ModeShelf"),
        "the mode's tools lead the Inspector and line the view's edge"
    );

    let block = geometry(&host);
    assert_eq!(block.mesh().face_count(), 6, "initial block face count");
    assert_eq!(block.triangle_count(), 12, "initial block triangle count");

    assert!(probe.holds("SelectFace"), "default mode is Face");
    assert!(probe.press("SelectAll", 20), "select all faces");
    probe.submit("extrudeBox", "2", 20);
    assert!(
        probe.press("ExtrudeFaces", 20),
        "extrude selected faces by two metres"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let extruded = geometry(&host);
    assert_eq!(
        extruded.mesh().face_count(),
        6,
        "extrusion preserves six faces"
    );
    let growth = 4.0 / 3.0f32.sqrt();
    assert!(
        ((extruded.extent() - block.extent()) - glam::Vec3::splat(growth)).length() < 1.0e-2,
        "{} then {}",
        block.extent(),
        extruded.extent()
    );
    {
        let project = host.project.borrow();
        let document = project.document();
        let id = document.selection().next().expect("still selected");
        let part = geometry::object_of(document.arena(), id).expect("a part");
        assert!((part.size() - extruded.extent()).length() < 1.0e-3);
    }

    assert!(probe.press("SelectVertex", 20), "activate vertex mode");
    assert!(probe.press("SelectAll", 20), "select all vertices");
    probe.submit("MoveYBox", "2", 20);
    assert!(probe.press("MoveSelection", 20), "move selected vertices");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        geometry(&host).mesh().face_count(),
        6,
        "moving all vertices preserves face count"
    );

    let span = |host: &StudioHost| {
        let geometry = geometry(host);
        let mesh = geometry.mesh();
        let (mut low, mut high) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
        for vertex in mesh.used_vertices() {
            let at = mesh.positions[vertex as usize];
            low = low.min(at);
            high = high.max(at);
        }
        high - low
    };
    let before = span(&host);
    assert!(probe.press("MeshTool_Scale", 20), "Scale tool activation");
    probe.submit("scaleBox", "2", 20);
    assert!(probe.press("ScaleSelection", 20), "scale selected vertices");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        (span(&host) - before * 2.0).length() < 1.0e-3,
        "expected doubled span from {}, found {}",
        before,
        span(&host)
    );
    assert!(probe.press("SelectInvert", 20), "invert vertex selection");
    assert_eq!(
        probe.content("PickedText").as_deref(),
        Some("Select a vertex · Ctrl to add"),
        "inverting full selection clears vertices"
    );

    assert!(probe.press("SelectEdge", 20), "activate edge mode");
    assert!(probe.holds("BevelEdges"), "default edge tool is Bevel");
    assert!(
        press_in_bar(&mut probe, "SelectionBar", "SelectSharp", "SelectSharp"),
        "select sharp edges"
    );
    let before = geometry(&host).mesh().face_count();
    assert!(probe.press("MeshTool_Split", 20), "Split tool activation");
    assert!(
        probe.press("SplitEdge", 20),
        "Split action available in edge mode"
    );
    assert!(
        probe.logs.is_empty(),
        "Split rejection produced script errors: {:?}",
        probe.logs
    );
    assert_eq!(
        geometry(&host).mesh().face_count(),
        before,
        "Split requires exactly one selected edge"
    );

    assert!(probe.press("SelectFace", 20), "switch to face mode");
    assert!(probe.holds("ExtrudeFaces"), "Face tool selection retained");
    assert!(probe.press("SelectAll", 20), "select all faces");
    assert!(probe.press("MeshTool_Inset", 20), "Inset tool activation");
    assert!(probe.press("InsetFaces", 20), "inset selected faces");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(geometry(&host).mesh().face_count(), 30, "inset face count");

    assert!(probe.press("SelectAll", 20), "select all faces");
    assert!(probe.press("MeshTool_Delete", 20), "Delete tool activation");
    assert!(probe.press("DeleteFaces", 20), "delete selected faces");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        geometry(&host).mesh().face_count(),
        30,
        "delete all faces preserves mesh"
    );

    assert!(probe.press("SelectNone", 20), "clear face selection");
    let before = geometry(&host).mesh().volume();
    assert!(probe.press("MeshTool_Flip", 20), "Flip tool activation");
    assert!(
        probe.press("FlipFaces", 20),
        "Flip applies to entire mesh without face selection"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        (geometry(&host).mesh().volume() + before).abs() < 1.0e-3,
        "Flip reverses mesh volume sign"
    );
    assert!(probe.press("FlipFaces", 20), "restore face orientation");

    assert!(
        probe.press("SelectEdge", 20),
        "activate edge mode for bevel"
    );
    assert!(!probe.holds("BevelEdges"), "Edge tool selection retained");
    assert!(probe.press("MeshTool_Bevel", 20), "Bevel tool activation");
    probe.submit("bevelBox", "0.05", 20);
    let before = geometry(&host);
    assert!(probe.press("BevelEdges", 20), "bevel sharp edges");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let bevelled = geometry(&host);
    assert!(
        bevelled.mesh().face_count() > before.mesh().face_count(),
        "bevel increases face count"
    );
    assert!(
        bevelled.mesh().volume() < before.mesh().volume(),
        "bevel reduces mesh volume"
    );

    assert!(probe.press("ShadeFlat", 20));
    assert!(probe.press("CleanMesh", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(geometry(&host).mesh().face_count() > 6);
}

#[test]
fn mesh_shortcuts_select_elements_without_changing_part_selection() {
    let mut project = scratch_project("modeling-keys");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to model");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), Rc::clone(&bridge), (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let alt = |probe: &mut ShellProbe, key: &str| {
        for pressed in [true, false] {
            let payload = serde_json::json!({
                "key": key,
                "pressed": pressed,
                "ctrl": false,
                "shift": false,
                "alt": true,
            });
            bridge
                .invoke("shell.key", &payload)
                .expect("the host takes the key");
        }
        probe.step(20);
    };

    for _ in 0..16 {
        probe.press_key("F6", false, false, false, None, 4);
        if probe.keyboard_focus().as_deref() == Some("EngineViewport") {
            break;
        }
    }
    assert_eq!(probe.keyboard_focus().as_deref(), Some("EngineViewport"));
    probe.press_key("Tab", false, false, false, None, 20);
    assert!(
        probe.holds("ModeElement_Vertex"),
        "Tab enters the mesh edit mode, its elements in the toolbar"
    );
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("EngineViewport"),
        "the view keeps the keyboard"
    );

    probe.key("KeyA", true, false, 20);
    assert_eq!(
        probe.content("PickedText").as_deref(),
        Some("6 faces selected"),
        "Ctrl+A selects mesh faces"
    );
    assert_eq!(
        host.project.borrow().document().selection().count(),
        1,
        "Ctrl+A preserves part selection"
    );

    alt(&mut probe, "Digit1");
    assert_eq!(
        probe.content("PickedText").as_deref(),
        Some("Select a vertex · Ctrl to add"),
        "Alt+1 activates vertex mode"
    );
    assert!(probe.holds("MoveSelection"), "vertex mode activates Move");
    alt(&mut probe, "Digit2");
    assert!(probe.holds("BevelEdges"), "Alt+2 activates edge mode");
    alt(&mut probe, "Digit3");
    assert!(probe.holds("ExtrudeFaces"), "Alt+3 activates face mode");
    probe.press_key("Tab", false, false, false, None, 20);
    assert!(
        !probe.holds("ExtrudeFaces") && !probe.holds("ModeElement_Vertex"),
        "Tab again leaves the mode and its tools"
    );
    probe.press_key("Tab", false, false, false, None, 20);
    assert!(probe.holds("ModeElement_Vertex"), "and enters it again");
    probe.key("Escape", false, false, 20);
    assert!(
        !probe.holds("ExtrudeFaces") && !probe.holds("ModeElement_Vertex"),
        "Esc leaves the mode and its tools"
    );
    assert_eq!(
        host.project.borrow().document().selection().count(),
        1,
        "leaving the mode keeps the Object chosen"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn mesh_editor_supports_select_all_invert_and_click() {
    super::tasks::run_feature_spec(include_str!("modelling_feature.astra"), "modelling_feature");
}
