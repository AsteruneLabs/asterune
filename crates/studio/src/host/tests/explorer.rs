use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::*;

#[test]
#[ignore = "manual imported-place editor benchmark; set ASTERUNE_STUDIO_BENCH_PROJECT"]
fn studio_editor_benchmark() {
    use std::time::Instant;
    fn record(name: &str, mut samples: Vec<f64>) {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "EDITOR_BENCH {name} samples={} p50_ms={:.3} p95_ms={:.3} max_ms={:.3}",
            samples.len(),
            samples[samples.len() / 2],
            samples[samples.len() * 95 / 100],
            samples.last().unwrap()
        );
    }
    let path = asterune_env::STUDIO_BENCH_PROJECT
        .string()
        .expect("benchmark project");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(path).unwrap());
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 120, true).unwrap();
    assert!(probe.rgba.is_some(), "benchmark requires a native GPU");
    let mut parent = None;
    for _ in 0..8 {
        let nodes = children(&host, parent);
        let Some(node) = (if parent.is_none() {
            nodes.iter().find(|row| row["class"] == "World")
        } else {
            nodes
                .iter()
                .max_by_key(|row| row["children"].as_u64().unwrap_or(0))
        }) else {
            break;
        };
        if node["children"].as_u64().unwrap_or(0) == 0 {
            break;
        }
        let id = node["id"].as_u64().unwrap();
        let start = Instant::now();
        assert!(probe.press(&format!("Twisty_{id}"), 4));
        eprintln!(
            "EDITOR_OPEN id={id} name={} children={} elapsed_ms={:.3}",
            node["name"],
            node["children"],
            start.elapsed().as_secs_f64() * 1000.0
        );
        parent = Some(id);
        if node["children"].as_u64().unwrap_or(0) >= 1000 {
            break;
        }
    }
    probe
        .viewport(
            "lookAt",
            json!({"eye": [780,1444,370], "focus": [780,1444,220], "now": true}),
        )
        .unwrap();
    let settle = Instant::now();
    while settle.elapsed() < std::time::Duration::from_secs(5) {
        probe.step(1);
        probe.submit_frame().unwrap();
    }
    eprintln!(
        "EDITOR_UI rows={} elements={}",
        probe
            .elements
            .iter()
            .filter(|(name, _)| name.starts_with("Row_"))
            .count(),
        probe.elements.len()
    );
    if let Some(path) = asterune_env::STUDIO_BENCH_CAPTURE.string() {
        probe.capture();
        let path = std::path::Path::new(&path).with_extension("expanded.png");
        image::save_buffer(
            path,
            probe.rgba.as_ref().unwrap(),
            1600,
            900,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    for scenario in ["idle", "orbit", "scroll"] {
        let mut samples = Vec::new();
        for frame in 0..60 {
            let start = Instant::now();
            match scenario {
                "scroll" => {
                    let at = centre(&probe, "TreeView");
                    probe.scroll_at(at, if frame < 30 { -3.0 } else { 3.0 }, 1);
                }
                "orbit" => {
                    probe
                        .viewport("orbit", json!({"x": 1.0, "y": 0.1}))
                        .unwrap();
                    probe.step(1);
                }
                _ => probe.step(1),
            }
            probe.submit_frame().unwrap();
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        record(scenario, samples);
    }
    let nodes: Vec<Value> = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .filter(|node| matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_some()))
        .take(20)
        .map(|node| json!({"id": node.id, "class": node.class.name()}))
        .collect();
    let mut samples = Vec::new();
    for node in &nodes {
        let start = Instant::now();
        host.invoke("document.select", &json!({"ids": [node["id"]]}))
            .unwrap();
        probe.step(2);
        probe.submit_frame().unwrap();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    if !samples.is_empty() {
        record("selection", samples);
    }
    host.invoke("document.select", &json!({"ids": [parent.unwrap()]}))
        .unwrap();
    probe.step(10);
    let mut samples = Vec::new();
    for _ in 0..60 {
        let start = Instant::now();
        probe.step(1);
        probe.submit_frame().unwrap();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    record("model_selected", samples);
    host.invoke("document.select", &json!({"ids": []})).unwrap();
    for (name, eye, focus) in [
        ("trucks", [665, 1445, 280], [800, 1445, 280]),
        ("rooftops", [824, 1535, 250], [824, 1435, 330]),
    ] {
        probe
            .viewport("lookAt", json!({"eye": eye, "focus": focus, "now": true}))
            .unwrap();
        let mut samples = Vec::new();
        for frame in 0..80 {
            let start = Instant::now();
            probe
                .viewport("orbit", json!({"x": 1.0, "y": 0.1}))
                .unwrap();
            probe.step(1);
            probe.submit_frame().unwrap();
            if frame >= 20 {
                samples.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        record(name, samples);
        if let Some(path) = asterune_env::STUDIO_BENCH_CAPTURE.string() {
            probe.capture();
            let path = std::path::Path::new(&path).with_extension(format!("{name}.png"));
            image::save_buffer(
                path,
                probe.rgba.as_ref().unwrap(),
                1600,
                900,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    let start = Instant::now();
    assert!(probe.submit("SearchField", "mesh", 12));
    eprintln!(
        "EDITOR_SEARCH elapsed_ms={:.3}",
        start.elapsed().as_secs_f64() * 1000.0
    );
    if let Some(path) = asterune_env::STUDIO_BENCH_CAPTURE.string() {
        probe.capture();
        image::save_buffer(
            path,
            probe.rgba.as_ref().unwrap(),
            1600,
            900,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    assert!(probe.logs.is_empty(), "{:?}", probe.logs);
}

#[test]
#[ignore = "manual repeatable Explorer CPU benchmark"]
fn studio_explorer_benchmark() {
    use std::hint::black_box;
    use std::time::Instant;

    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let mut project = scratch_project("explorer-bench");
    let root = project.document().root();
    let folders = project
        .document_mut()
        .edit("Populate", |arena| {
            let world_root = arena
                .find_first_child_of_class(root, ClassId::World, false)
                .unwrap();
            let mut folders = Vec::new();
            for row in 0..64 {
                let folder = arena.allocate(
                    ClassId::Folder,
                    format!("Group{row}"),
                    InstanceComponent::None,
                );
                arena.set_parent(folder, Some(world_root))?;
                folders.push(folder);
                for child in 0..128 {
                    let id = arena.allocate(
                        ClassId::Folder,
                        format!("Item{child}"),
                        InstanceComponent::None,
                    );
                    arena.set_parent(id, Some(folder))?;
                }
            }
            Ok(folders)
        })
        .unwrap();
    let host = StudioHost::new(project);
    let mut samples = Vec::new();
    for repeat in 0..25 {
        let start = Instant::now();
        for &folder in &folders {
            let children = black_box(host.children(Some(folder)));
            assert_eq!(children.as_array().unwrap().len(), 128);
        }
        if repeat >= 5 {
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    samples.sort_by(f64::total_cmp);
    eprintln!(
        "EXPLORER_BENCH groups=64 children=8192 median_ms={:.3} p95_ms={:.3}",
        samples[samples.len() / 2],
        samples[samples.len() * 95 / 100]
    );
    let root = host.project.borrow().root().to_owned();
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn explorer_metadata_refreshes_after_document_edits() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    use asterune_game_core::scene::SceneLink;
    let mut project = scratch_project("explorer-cache");
    let root = project.document().root();
    let world_root = project
        .document()
        .arena()
        .find_first_child_of_class(root, ClassId::World, false)
        .unwrap();
    let copy = project
        .document_mut()
        .edit("Copy", |arena| {
            let id = arena.allocate(
                ClassId::Object,
                "Linked",
                InstanceComponent::Object(Default::default()),
            );
            arena.set_parent(id, Some(world_root))?;
            Ok(id)
        })
        .unwrap();
    let host = StudioHost::new(project);
    let broken = |rows: Value| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == copy)
            .unwrap()["brokenLink"]
            .as_bool()
            .unwrap()
    };
    assert!(!broken(host.children(Some(world_root))));
    let revision = host.project.borrow().document().revision();
    host.project
        .borrow_mut()
        .document_mut()
        .edit("Link", |arena| {
            arena.get_mut(copy).unwrap().scene = Some(Box::new(SceneLink {
                unresolved: Some("{}".into()),
                ..SceneLink::new("props/Missing")
            }));
            Ok(())
        })
        .unwrap();
    assert!(host.project.borrow().document().revision() > revision);
    assert!(broken(host.children(Some(world_root))));
    host.project
        .borrow_mut()
        .document_mut()
        .edit("Unlink", |arena| {
            arena.get_mut(copy).unwrap().scene = None;
            Ok(())
        })
        .unwrap();
    assert!(!broken(host.children(Some(world_root))));
    let root = host.project.borrow().root().to_owned();
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn explorer_context_menu_reports_refusal() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("context"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let world_root = children(&host, None)
        .into_iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .expect("the document has a world");
    let row = format!("Row_{world_root}");
    assert!(probe.holds(&row), "the Explorer drew the world");

    assert!(probe.right_click(&row, 20), "the row takes a right-click");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("MenuEntry_insert") && probe.holds("MenuEntry_focus"),
        "the row's menu opened"
    );
    assert!(
        probe.holds("MenuEntry_import"),
        "a row offers what can be brought into it from a file"
    );
    assert!(
        !probe.holds("MenuEntry_importFile"),
        "and asks which kind on a second surface rather than in a second row"
    );
    for absent in [
        "MenuEntry_duplicate",
        "MenuEntry_cut",
        "MenuEntry_delete",
        "MenuEntry_rename",
    ] {
        assert!(
            !probe.holds(absent),
            "{absent} is about an instance a service is not: {:?}",
            probe
                .elements
                .iter()
                .map(|(name, _)| name.as_str())
                .filter(|name| name.starts_with("MenuEntry"))
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(
        host.invoke("document.selection", &Value::Null)
            .expect("the host reports its selection")["ids"],
        json!([world_root]),
        "right-clicking a row selects it, so the menu acts on what is on screen"
    );

    assert!(
        probe.press("MenuEntry_insert", 20),
        "the menu offers an insert"
    );
    assert!(probe.holds("InsertMenu"), "and it opened the insert menu");
    assert!(
        probe.holds("InsertTarget"),
        "naming the World as where things go"
    );
    assert!(probe.press("InsertPage_shapes", 20));
    assert!(probe.holds("Recipe_Block"), "the world takes shapes");
    assert!(probe.set_text("InsertSearchBox", "sky", 20));
    assert!(
        !probe.holds("Component_Sky"),
        "and not the sky, which is the Environment's"
    );
    assert!(probe.press("EngineViewport", 20));

    let picked = asterune_testkit::scratch_path("context-import").join("tri.obj");
    std::fs::create_dir_all(picked.parent().unwrap()).unwrap();
    std::fs::write(&picked, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    *host.model_import.next_choice.borrow_mut() = Some(vec![picked]);
    assert!(
        probe.right_click(&row, 20),
        "the row takes a second right-click"
    );
    assert!(
        probe.hover("MenuEntry_import", (0.0, 0.0), 20),
        "the row takes a hover"
    );
    assert!(
        !probe.holds("MenuFlyout"),
        "Import is one command, with no list of kinds behind it"
    );
    assert!(probe.press("MenuEntry_import", 20), "a press runs it");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("MenuList") && !probe.holds("MenuEntry_insert"),
        "and the menu is gone with it"
    );
    let mut frames = 0;
    while !probe.holds("ImportDialog") && frames < 300 {
        probe.step(3);
        frames += 3;
    }
    assert!(
        probe.holds("ImportDialog"),
        "having opened Import on the file picked"
    );
    assert!(probe.press("ImportCancel", 12), "closed again");
    assert!(probe.press("EngineViewport", 20));

    assert!(probe.press("Ribbon_duplicate", 20), "the ribbon offers it");
    assert!(
        probe.logs.is_empty(),
        "a refused command must not raise: {:?}",
        probe.logs
    );
    assert!(
        !probe.content("OutputText").unwrap_or_default().is_empty(),
        "the console has a line, which is where a refusal is visible"
    );
}

#[test]
fn context_menu_filters_commands() {
    let mut project = scratch_project("menu-subject");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a wall to right-click");
    let script = project
        .document_mut()
        .insert_instance(asterune_game_core::instance::ClassId::Script, None)
        .expect("and a script to right-click");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let entries = |probe: &ShellProbe| -> Vec<String> {
        probe
            .elements
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| name.starts_with("MenuEntry_"))
            .map(str::to_string)
            .collect()
    };

    let service = |class: &str| -> u64 {
        children(&host, None)
            .into_iter()
            .find(|node| node["class"] == class)
            .and_then(|node| node["id"].as_u64())
            .unwrap_or_else(|| panic!("the document has a {class}"))
    };
    assert!(probe.press(&format!("Twisty_{}", service("World")), 20));
    assert!(probe.press(&format!("Twisty_{}", service("Server")), 20));

    assert!(probe.right_click(&format!("Row_{part}"), 20));
    let about_part = entries(&probe);
    assert!(
        about_part.iter().any(|name| name == "MenuEntry_appearance")
            && about_part.iter().any(|name| name == "MenuEntry_physics"),
        "a part's menu has what a surface is made of: {about_part:?}"
    );
    assert!(
        !about_part.iter().any(|name| name == "MenuEntry_edit"),
        "and not Edit Script, which is what a part has never had: {about_part:?}"
    );
    assert!(
        !about_part.iter().any(|name| name == "MenuEntry_ungroup"),
        "nor Ungroup, which would be an offer to take a wall apart: {about_part:?}"
    );

    assert!(probe.right_click(&format!("Row_{script}"), 20));
    let about_script = entries(&probe);
    assert!(
        about_script.iter().any(|name| name == "MenuEntry_edit"),
        "a script's menu opens it: {about_script:?}"
    );
    for absent in [
        "MenuEntry_appearance",
        "MenuEntry_transform",
        "MenuEntry_physics",
    ] {
        assert!(
            !about_script.iter().any(|name| name == absent),
            "{absent} is about a surface, and a script is not one: {about_script:?}"
        );
    }
    assert!(
        about_script.iter().any(|name| name == "MenuEntry_copy")
            && about_part.iter().any(|name| name == "MenuEntry_copy"),
        "copying a script and copying a wall are the same gesture"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn insert_menu_capture() {
    use asterune_game_core::instance::ClassId;
    use asterune_game_core::instance::object::Recipe;
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the insert menu captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    const W: u32 = 1600;
    const H: u32 = 900;
    let _process = asterune_engine::GpuLease::acquire();
    for (tag, select) in [
        ("none", None),
        ("block", Some(ClassId::Object)),
        ("environment", Some(ClassId::Environment)),
    ] {
        let mut project = scratch_project("insert-capture");
        let selected = {
            let document = project.document_mut();
            let block = document.insert_object(Recipe::Block, None).unwrap();
            let selected = match select {
                Some(ClassId::Object) => Some(block),
                Some(class) => document
                    .arena()
                    .iter()
                    .find(|node| node.class == class)
                    .map(|node| node.id),
                None => None,
            };
            document.set_selection(selected);
            selected
        };
        let host = StudioHost::new(project);
        host.announce_selection();
        let mut probe =
            shell::probe(&config(), host, (W, H), 120, true).expect("mount the Studio interface");
        if probe.rgba.is_none() {
            eprintln!("no GPU adapter; skipping the insert menu captures");
            return;
        }
        probe.step(10);
        let shot = |probe: &mut ShellProbe, name: &str| {
            probe.step(4);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
                let path = dir.join(format!("insert-{tag}-{name}.png"));
                sheet.save(&path).expect("save the capture");
                eprintln!("wrote {}", path.display());
            }
        };
        assert!(probe.press("Ribbon_insert", 20), "the ribbon opens Insert");
        shot(&mut probe, "open");
        assert!(probe.set_text("InsertSearchBox", "light", 20));
        shot(&mut probe, "search");
        probe.key("Escape", false, false, 6);
        if let Some(id) = selected {
            probe.press("EngineViewport", 20);
            probe.right_click(&format!("Row_{id}"), 20);
            probe.press("MenuEntry_insert", 20);
            shot(&mut probe, "from-row");
        }
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    }
}

#[test]
fn pressed_row_keeps_tree_scroll() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let mut project = scratch_project("explorer-press-scroll");
    let root = project.document().root();
    let world_root = project
        .document()
        .arena()
        .find_first_child_of_class(root, ClassId::World, false)
        .unwrap();
    let ids: Vec<InstanceId> = project
        .document_mut()
        .edit("Many", |arena| {
            (0..200)
                .map(|index| {
                    let id = arena.allocate(
                        ClassId::Folder,
                        format!("Item{index:03}"),
                        InstanceComponent::None,
                    );
                    arena.set_parent(id, Some(world_root)).map(|()| id)
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(Into::into)
        })
        .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let first = format!("Row_{}", ids[0]);
    if !probe.holds(&first) {
        assert!(probe.press(&format!("Twisty_{world_root}"), 10));
    }
    let tree = probe.rect("TreeView").expect("the Explorer's tree");
    let middle = (tree[0] + tree[2] / 2.0, tree[1] + tree[3] / 2.0);
    let top = |probe: &ShellProbe| probe.canvas_position("TreeView").unwrap()[1];

    let world_row = format!("Row_{world_root}");
    while probe
        .rect(&world_row)
        .is_some_and(|rect| rect[1] + rect[3] > tree[1])
    {
        probe.scroll_at(middle, -1.0, 2);
    }
    assert!(probe.holds(&world_row), "the World row is still drawn");
    let scrolled = top(&probe);
    let pressed = ids
        .iter()
        .map(|id| format!("Row_{id}"))
        .find(|name| {
            probe.rect(name).is_some_and(|rect| {
                let y = rect[1] + rect[3] / 2.0;
                y > tree[1] + 20.0 && y < tree[1] + tree[3] - 20.0
            })
        })
        .expect("a row in view");
    let rect = probe.rect(&pressed).unwrap();
    probe.mouse_down((rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0), 2);
    probe.mouse_up(10);
    assert_eq!(
        top(&probe),
        scrolled,
        "a press leaves the tree where it was"
    );

    for _ in 0..6 {
        probe.scroll_at(middle, -1.0, 2);
    }
    let mut at = top(&probe);
    let notch = (at - scrolled) / 6.0;
    assert!(notch > 0.0, "the wheel scrolls the tree");
    for _ in 0..6 {
        probe.scroll_at(middle, 1.0, 4);
        let now = top(&probe);
        assert!(
            (at - now - notch).abs() < 1.0,
            "a notch moves the tree a notch: {at} to {now}"
        );
        at = now;
    }
}
