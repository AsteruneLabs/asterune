use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::ClassId;

use super::*;
use crate::document::ScriptProperty;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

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

struct World {
    walls: [InstanceId; 2],
    script: InstanceId,
}

fn world(project: &mut StudioProject) -> World {
    let document = project.document_mut();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .expect("a world");
    let rooms = document
        .insert_instance(ClassId::Folder, Some(world_root))
        .unwrap();
    document.rename(rooms, "Rooms").unwrap();
    let mut walls = [0; 2];
    for (index, name) in ["Kitchen", "Cellar"].into_iter().enumerate() {
        let room = document
            .insert_instance(ClassId::Folder, Some(rooms))
            .unwrap();
        document.rename(room, name).unwrap();
        let wall = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(room),
            )
            .unwrap();
        document.rename(wall, "Wall").unwrap();
        walls[index] = wall;
        if name == "Cellar" {
            let barrel = document
                .insert_instance(ClassId::Object, Some(room))
                .unwrap();
            document.rename(barrel, "Barrel").unwrap();
        }
    }
    let script = document
        .insert_instance(ClassId::ModuleScript, None)
        .expect("insert a script");
    document
        .set_script_property(
            script,
            ScriptProperty::Source(
                "local Door = {}\n\nfunction Door.open(door)\n\tprint(\"open the door\")\nend\n\nreturn Door"
                    .into(),
            ),
        )
        .unwrap();
    document.rename(script, "DoorController").unwrap();
    World { walls, script }
}

fn mount(tag: &str, capture: bool) -> (Rc<StudioHost>, ShellProbe, World) {
    let mut project = scratch_project(tag);
    let world = world(&mut project);
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe, world)
}

fn typed(probe: &mut ShellProbe, name: &str, text: &str) {
    assert!(probe.set_text(name, text, 2), "{name} is there");
    std::thread::sleep(std::time::Duration::from_millis(220));
    probe.step(8);
}

fn rows(probe: &ShellProbe) -> usize {
    probe
        .elements
        .iter()
        .filter(|(name, _)| name.starts_with("Row_"))
        .count()
}

fn count(probe: &ShellProbe) -> String {
    probe.content("ExplorerCount").unwrap_or_default()
}

fn selection(host: &StudioHost) -> Vec<InstanceId> {
    host.project.borrow().document().selection().collect()
}

fn item_text(probe: &ShellProbe, index: usize) -> String {
    probe
        .text_under(&format!("PaletteItem_{index}"))
        .join(" | ")
}

#[test]
fn scene_index_reports_unchanged_state() {
    let mut project = scratch_project("search-index");
    let world = world(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let index = host
        .invoke("document.index", &json!({}))
        .expect("the host indexes");
    let rows = index["rows"].as_array().expect("rows");
    let wall = rows
        .iter()
        .find(|row| row["id"] == json!(world.walls[0]))
        .expect("the kitchen wall is indexed");
    assert_eq!(wall["class"], json!("Object"));
    assert_eq!(wall["depth"], json!(3), "world / Rooms / Kitchen / Wall");
    let parent = wall["parent"].as_u64().expect("a parent");
    assert!(
        rows.iter()
            .any(|row| row["id"] == json!(parent) && row["name"] == json!("Kitchen")),
        "and the parent is the kitchen"
    );
    let again = host
        .invoke("document.index", &json!({ "since": index["stamp"] }))
        .expect("it indexes");
    assert_eq!(
        again["same"],
        json!(true),
        "an unchanged place is not sent again"
    );
    assert!(again.get("rows").is_none());

    let found = host
        .invoke(
            "document.findInScripts",
            &json!({ "query": "door", "wholeWord": true, "caseSensitive": true }),
        )
        .expect("it finds");
    let mine: u64 = found["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| row["script"] == json!("DoorController"))
        .map(|row| row["count"].as_u64().unwrap_or(0))
        .sum();
    assert_eq!(mine, 2, "`door` twice, not `Door`: {found}");
    let cased = host
        .invoke(
            "document.findInScripts",
            &json!({ "query": "Door", "caseSensitive": true }),
        )
        .expect("it finds");
    let row = cased["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["script"] == json!("DoorController"))
        .expect("the controller has it");
    assert_eq!(
        row["ranges"],
        json!([[7, 10]]),
        "`local Door = {{}}`: where it is, one-based"
    );
    let broken = host
        .invoke(
            "document.findInScripts",
            &json!({ "query": "(", "regex": true }),
        )
        .expect("it answers");
    assert_eq!(broken["error"], "Unclosed group");
    let _ = world.script;
}

#[test]
fn explorer_filters_update_while_typing() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe, world) = mount("search-explorer", false);
    let all = rows(&probe);

    typed(&mut probe, "SearchField", "wall");
    assert_eq!(
        rows(&probe),
        6,
        "world / Rooms / Kitchen / Wall / Cellar / Wall"
    );
    assert_eq!(count(&probe), "2 matches");
    assert!(
        probe
            .text_under(&format!("Row_{}", world.walls[0]))
            .iter()
            .any(|text| text.contains("<b>Wall</b>")),
        "the matched letters are lit: {:?}",
        probe.text_under(&format!("Row_{}", world.walls[0]))
    );

    typed(&mut probe, "SearchField", "ktchn");
    assert_eq!(count(&probe), "1 match", "letters in order find it");

    typed(&mut probe, "SearchField", "wall in:kitchen");
    assert_eq!(count(&probe), "1 match", "in: narrows");

    typed(&mut probe, "SearchField", "is:folder in:world");
    assert_eq!(count(&probe), "3 matches", "is:folder");

    typed(&mut probe, "SearchField", "is:folder in:world -kitchen");
    assert_eq!(count(&probe), "2 matches", "-word leaves out");

    typed(&mut probe, "SearchField", "is:empty");
    assert_eq!(
        count(&probe),
        "1 match",
        "a bare Object with nothing in it is a point"
    );
    typed(&mut probe, "SearchField", "is:shape");
    assert_eq!(count(&probe), "2 matches", "the walls have shapes");

    typed(&mut probe, "SearchField", "has:geometry");
    assert!(
        probe.press("ExplorerSelectMatches", 10),
        "every match can be selected"
    );
    let mut picked = selection(&host);
    picked.sort_unstable();
    let mut walls = world.walls.to_vec();
    walls.sort_unstable();
    assert_eq!(picked, walls, "both walls, nothing else");

    assert!(
        probe.press("ExplorerSearchMenu", 10),
        "the filter menu opens"
    );
    assert!(
        probe.press("MenuEntry_explorer-is-script", 10),
        "and adds a kind"
    );
    std::thread::sleep(std::time::Duration::from_millis(120));
    probe.step(5);
    assert_eq!(count(&probe), "0 matches");
    assert!(probe.holds("SearchEmpty"), "no part is also a script");

    assert!(
        probe.press("ExplorerSearchClear", 10),
        "the field clears itself"
    );
    probe.step(5);
    assert_eq!(rows(&probe), all, "and the whole tree is back");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn command_bar_reaches_objects_commands_settings_and_insert() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe, world) = mount("search-bar", false);

    probe.key("KeyK", true, false, 10);
    assert!(probe.holds("CommandPalette"), "Ctrl+K opens the bar");
    assert!(
        probe.holds("PaletteSection_scopes"),
        "empty, it lists where it can look"
    );
    assert!(probe.holds("PaletteSection_suggested"));

    assert!(probe.set_text("PaletteBox", "@wall", 10));
    assert!(probe.holds("PaletteSection_objects"), "@ looks at objects");
    assert!(
        item_text(&probe, 1).contains("Wall"),
        "{}",
        item_text(&probe, 1)
    );
    assert!(
        item_text(&probe, 1).contains("Object"),
        "the class is a badge"
    );
    assert!(
        probe.holds("PaletteSection_objects-actions"),
        "and offers to act on every match"
    );
    probe.key("ArrowDown", false, false, 5);
    let _ = probe.type_key("Enter", false, false, 20);
    assert!(
        !probe.holds("CommandPalette"),
        "Enter ran it and closed the bar"
    );
    let picked = selection(&host);
    assert_eq!(picked.len(), 1);
    assert!(
        world.walls.contains(&picked[0]),
        "one wall is selected: {picked:?}"
    );

    probe.key("KeyK", true, false, 10);
    assert!(probe.set_text("PaletteBox", ">save", 10));
    assert!(
        probe.holds("PaletteSection_commands"),
        "> looks at commands"
    );
    assert!(
        item_text(&probe, 1).contains("<b>Save</b>"),
        "{}",
        item_text(&probe, 1)
    );

    assert!(probe.set_text("PaletteBox", "wall", 10));
    assert!(
        probe.holds("PaletteSection_objects"),
        "All finds objects too"
    );
    assert!(
        probe.holds("PaletteSection_elsewhere"),
        "and offers to look further"
    );
    assert!(probe.press("PaletteScope_commands", 10));
    assert!(!probe.holds("PaletteSection_objects"), "a scope narrows it");
    probe.key("Tab", false, false, 5);
    assert!(
        probe.holds("PaletteSection_objects"),
        "Tab moves to the next scope (objects)"
    );

    probe.key("Escape", false, false, 5);
    assert!(!probe.holds("CommandPalette"), "Escape closes it");

    probe.key("KeyK", true, false, 10);
    assert!(probe.set_text("PaletteBox", "+pointlight", 10));
    assert!(
        item_text(&probe, 1).contains("PointLight"),
        "{}",
        item_text(&probe, 1)
    );

    assert!(probe.set_text("PaletteBox", "", 5));
    assert!(probe.press("PaletteScope_settings", 10));
    assert!(probe.set_text("PaletteBox", "grid", 10));
    probe.key("ControlLeft", false, false, 1);
    assert!(
        item_text(&probe, 1).contains("On"),
        "a switch shows where it stands: {}",
        item_text(&probe, 1)
    );
    let _ = probe.type_key("Enter", false, false, 10);
    assert!(
        probe.holds("CommandPalette"),
        "flipping a switch keeps the bar open"
    );
    assert!(
        item_text(&probe, 1).contains("Off"),
        "and it flipped: {}",
        item_text(&probe, 1)
    );

    assert!(probe.set_text("PaletteBox", ":12", 10));
    assert!(
        probe.holds("PaletteEmpty"),
        "no script is open to go to a line of"
    );

    assert!(probe.press("PaletteScrim", 10), "a click outside closes it");
    assert!(!probe.holds("CommandPalette"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore]
fn search_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the search captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, _world) = mount("search-capture", true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the search captures");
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
    shot(&mut probe, "search-title.png");
    assert!(probe.press("ProjectSearch", 20));
    shot(&mut probe, "search-home.png");
    for (text, name) in [
        ("wall", "search-all.png"),
        ("@is:part", "search-objects.png"),
        (">grid", "search-commands.png"),
        ("#door", "search-text.png"),
        ("+light", "search-insert.png"),
        ("nothing like this at all", "search-none.png"),
    ] {
        assert!(probe.set_text("PaletteBox", text, 20));
        probe.focus(Some("PaletteBox"));
        shot(&mut probe, name);
    }
    probe.key("Escape", false, false, 10);
    typed(&mut probe, "SearchField", "wall");
    shot(&mut probe, "search-explorer.png");
    probe.key("KeyF", true, false, 10);
    assert!(probe.set_text("PaletteBox", "door", 10));
    probe.key("ControlLeft", true, false, 1);
    let _ = probe.type_key("Enter", true, false, 30);
    shot(&mut probe, "search-find.png");
}

#[test]
fn search_feature_runs_commands_and_reports_stale_results() {
    super::tasks::run_feature_spec(include_str!("search_feature.astra"), "search_feature");
}

#[test]
fn search_finds_curves_nodes_and_fields_as_subjects() {
    let _process = asterune_engine::GpuLease::acquire();
    let mut project = scratch_project("search-subjects");
    let world = world(&mut project);
    let curve = {
        let document = project.document_mut();
        let curve = document
            .insert_object(asterune_game_core::instance::object::Recipe::Curve, None)
            .unwrap();
        document.rename(curve, "Riverbank").unwrap();
        curve
    };
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(6);
    let search = |probe: &mut ShellProbe, text: &str| {
        if !probe.holds("CommandPalette") {
            probe.key("KeyK", true, false, 10);
        }
        assert!(probe.set_text("PaletteBox", text, 10));
    };

    search(&mut probe, "%riverbank");
    assert!(
        probe.holds("PaletteSection_subjects"),
        "% looks at subjects"
    );
    let first = item_text(&probe, 1);
    assert!(
        first.contains("Riverbank") && first.contains("Curve"),
        "{first}"
    );
    let _ = probe.type_key("Enter", false, false, 10);
    assert_eq!(selection(&host), vec![curve], "Enter selects the curve");

    host.mcp_call("select_instances", &json!({ "ids": [world.walls[0]] }))
        .unwrap();
    probe.step(4);
    assert!(probe.holds("Property_Size"));
    search(&mut probe, "%Renderable.Color");
    let field = item_text(&probe, 1);
    assert!(
        field.contains("Color") && field.contains("Field"),
        "{field}"
    );
    let _ = probe.type_key("Enter", false, false, 10);
    assert!(probe.holds("Property_Color"), "the field is shown");
    assert!(!probe.holds("Property_Size"), "the rest are filtered away");

    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "texgraph.new", "target": "Material" }),
    )
    .unwrap();
    probe.step(16);
    search(&mut probe, "%noise");
    let node = item_text(&probe, 1);
    assert!(node.contains("Node"), "{node}");
    let _ = probe.type_key("Enter", false, false, 10);
    let class = probe.content("SubjectClass").unwrap_or_default();
    assert!(class.contains("node"), "the node's page: {class}");

    host.mcp_call("select_instances", &json!({ "ids": [world.walls[0]] }))
        .unwrap();
    probe.step(4);
    assert_ne!(
        probe.content("SubjectClass").as_deref(),
        Some("Texture graph · 1024 × 1024")
    );
    search(&mut probe, "%open texture graph");
    let opener = item_text(&probe, 1);
    assert!(
        opener.contains("Open") && opener.contains(".texgraph"),
        "{opener}"
    );
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "search.choose", "target": { "index": 1, "how": "alt" } }),
    )
    .unwrap();
    probe.step(6);
    assert_eq!(
        selection(&host),
        vec![world.walls[0]],
        "the Objects stay selected"
    );
    assert_eq!(
        probe.content("SubjectClass").as_deref(),
        Some("Texture graph · 1024 × 1024"),
        "the asset is focused"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
