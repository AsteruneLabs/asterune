use super::*;

#[test]
fn explorer_virtualizes_scrolls_reveals_and_resizes_large_trees() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let mut project = scratch_project("explorer-window");
    let root = project.document().root();
    let (world_root, ids) = project
        .document_mut()
        .edit("Populate", |arena| {
            let world_root = arena
                .find_first_child_of_class(root, ClassId::World, false)
                .unwrap();
            let mut ids = Vec::new();
            for index in 0..3000 {
                let id = arena.allocate(
                    ClassId::Folder,
                    format!("Item{index}"),
                    InstanceComponent::None,
                );
                arena.set_parent(id, Some(world_root))?;
                ids.push(id);
            }
            Ok((world_root, ids))
        })
        .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 60, false).unwrap();
    assert!(probe.press(&format!("Twisty_{world_root}"), 10));
    let row_count = |probe: &ShellProbe| {
        probe
            .elements
            .iter()
            .filter(|(name, _)| name.starts_with("Row_"))
            .count()
    };
    assert!(
        row_count(&probe) < 80,
        "only the viewport and spare rows are mounted"
    );
    assert!(probe.holds(&format!("Row_{}", ids[0])));
    assert!(!probe.holds(&format!("Row_{}", ids[2999])));
    let at = centre(&probe, "TreeView");
    probe.scroll_at(at, -10000.0, 10);
    assert!(
        probe.holds(&format!("Row_{}", ids[2999])),
        "the last row is reachable"
    );
    assert!(!probe.holds(&format!("Row_{}", ids[0])));
    assert!(row_count(&probe) < 80);
    host.invoke("document.select", &json!({"ids": [ids[1500]]}))
        .unwrap();
    probe.step(10);
    let row = probe
        .rect(&format!("Row_{}", ids[1500]))
        .expect("revealed row mounted");
    let view = probe.rect("TreeView").unwrap();
    assert!(
        row[1] >= view[1] && row[1] + row[3] <= view[1] + view[3],
        "reveal brings the row into view"
    );
    assert!(probe.press(&format!("Row_{}", ids[1501]), 5));
    assert_eq!(
        host.invoke("document.selection", &Value::Null).unwrap()["ids"],
        json!([ids[1501]])
    );
    probe.resize(1200, 650, 10);
    assert!(row_count(&probe) < 80);
    assert!(probe.submit("SearchField", "Item2999", 20));
    assert!(
        probe.holds(&format!("Row_{}", ids[2999])),
        "search includes unmounted rows"
    );
    assert!(probe.submit("SearchField", "Item", 20));
    assert!(
        row_count(&probe) < 80,
        "broad search results are windowed too"
    );
    assert!(probe.submit("SearchField", "", 10));
    assert!(probe.press("ExplorerCollapseAll", 10));
    assert!(
        probe.holds(&format!("Row_{world_root}")),
        "collapse clamps the old scroll offset"
    );
    assert!(!probe.holds(&format!("Row_{}", ids[1500])));
    assert!(probe.logs.is_empty(), "{:?}", probe.logs);
}

#[test]
fn insert_menu_inserts_class() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("palette"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let world_root = children(&host, None)
        .into_iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .expect("the document has a world");
    let before_ids: Vec<Value> = children(&host, Some(world_root))
        .into_iter()
        .map(|node| node["id"].clone())
        .collect();
    let before = before_ids.len();

    assert!(!probe.holds("InsertMenu"), "no menu until one is asked for");
    assert!(probe.press("Tab_Home", 20), "the tab row has a Home tab");
    assert!(
        probe.press("Ribbon_insert", 20),
        "its Insert group offers the menu"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.holds("InsertMenu"), "the menu opened");
    assert!(
        probe.holds("InsertSearch") && probe.holds("Recipe_Block"),
        "with a search field, and the shapes when nothing is chosen"
    );
    assert!(
        probe.asked_for_focus("InsertSearchBox"),
        "the menu asks for the caret on the frame it opens"
    );
    assert!(
        probe.holds("InsertPage_objects") && probe.holds("InsertPage_lighting"),
        "and a page per kind of thing"
    );
    assert!(
        !probe.holds("Class_Folder"),
        "one page at a time: Folder is not on Shapes"
    );

    assert!(probe.set_text("InsertSearchBox", "folder", 20));
    assert!(probe.press("Class_Folder", 20), "a search finds Folder");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("InsertMenu"),
        "choosing a class closes the menu"
    );
    let after = children(&host, Some(world_root));
    assert_eq!(after.len(), before + 1, "a Folder was inserted");
    let folder = after
        .iter()
        .find(|node| node["class"] == "Folder" && !before_ids.contains(&node["id"]))
        .and_then(|node| node["id"].as_u64())
        .expect("the insert made a Folder");
    assert_eq!(
        host.invoke("document.selection", &Value::Null)
            .expect("the host reports its selection")["ids"],
        json!([folder]),
        "and selected it, because inserting something you cannot edit is half a \
         command"
    );

    assert!(
        probe.press("Ribbon_rename", 20),
        "the Arrange group offers a rename"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.holds("RenameDialog"), "the rename sheet opened");
    assert!(probe.holds("RenameField") && probe.holds("RenameConfirm"));
}

#[test]
fn insert_menu_filters_by_selection() {
    let mut project = scratch_project("insert-containment");
    let lighting = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::Environment)
        .map(|node| node.id)
        .expect("the scene has an Environment");
    project.document_mut().set_selection([lighting]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");

    assert!(probe.press("Tab_Home", 20));
    assert!(probe.press("Ribbon_insert", 20));
    assert!(probe.holds("InsertMenu"), "the menu opened");

    assert!(
        probe.holds("Component_Sky") && probe.holds("Component_Bloom"),
        "an Environment takes the sky and the post chain, as its components"
    );
    assert!(
        probe.holds("InsertTarget") && !probe.holds("Class_ShaderEffect"),
        "its components lead, under a card naming it"
    );
    assert!(
        probe.press("InsertPage_children", 20),
        "then what goes in it"
    );
    assert!(
        probe.holds("Class_ShaderEffect") && !probe.holds("Component_Sky"),
        "a ShaderEffect goes only in an Environment"
    );
    assert!(
        !probe.holds("Class_TextLabel"),
        "a GUI element does not go in an Environment"
    );

    let catalog = host
        .invoke("document.insertable", &json!({}))
        .expect("the host offers a catalog");
    assert_eq!(catalog["into"], json!("Environment"));
    assert_eq!(
        catalog["families"][0]["id"],
        json!("lighting"),
        "the drawer this container is for leads: {:?}",
        catalog["families"]
    );
    let by_name = |name: &str| -> Value {
        catalog["classes"]
            .as_array()
            .expect("a class list")
            .iter()
            .find(|class| class["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} is in the catalog"))
    };
    assert_eq!(by_name("ShaderEffect")["into"], json!("Environment"));
    assert_eq!(by_name("ShaderEffect")["specific"], json!(true));
    let components = catalog["components"].as_array().expect("a component list");
    assert!(
        components
            .iter()
            .any(|row| row["name"] == "Bloom" && row["allowed"] == json!(true)),
        "an Environment is offered a Bloom: {components:?}"
    );
    assert!(
        !components.iter().any(|row| row["name"] == "Geometry"),
        "and not an Object's components"
    );
    assert_eq!(by_name("Object")["allowed"], json!(true));
    assert_eq!(
        by_name("Object")["into"],
        json!("World"),
        "World, which holds the scene"
    );
    assert_eq!(by_name("Object")["specific"], json!(false));
    assert!(
        catalog["classes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|class| class["name"] != "UIListLayout"),
        "the GUI modifier classes are components now"
    );

    assert!(probe.set_text("InsertSearchBox", "object", 20));
    assert!(
        probe.holds("Recipe_Empty") && probe.holds("Recipe_Group"),
        "a search finds the Object recipes even though an Environment will not hold one"
    );
    assert!(
        !probe.holds("Component_Sky"),
        "and the query still filters: no Sky under 'object'"
    );

    assert!(probe.set_text("InsertSearchBox", "echosound", 20));
    assert!(
        probe.holds("Class_EchoSoundEffect"),
        "a class that goes nowhere at all is still reachable by name"
    );

    assert!(probe.set_text("InsertSearchBox", "", 20));
    assert!(
        probe.holds("Class_ShaderEffect") && !probe.holds("Class_EchoSoundEffect"),
        "clearing the search goes back to the page it left"
    );

    probe.key("Escape", false, false, 20);
    assert!(!probe.holds("InsertMenu"), "Escape closed the menu");
}

#[test]
fn expand_inserts_children_in_order() {
    let mut project = scratch_project("explorer-order");
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::World)
        .map(|node| node.id)
        .expect("the document has a world");
    let folder = project
        .document_mut()
        .insert_instance(
            asterune_game_core::instance::ClassId::Folder,
            Some(world_root),
        )
        .expect("insert a folder under world");
    let nested = project
        .document_mut()
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(folder),
        )
        .expect("insert a part under the folder");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let roots = children(&host, None);
    assert!(roots.iter().any(|node| node["class"] == "Materials"));
    for service in ["Tweens", "Time", "Http"] {
        assert!(
            roots.iter().all(|node| node["class"] != service),
            "{service} is a runtime service with nothing to author in Explorer"
        );
    }
    let world_index = roots
        .iter()
        .position(|node| node["class"] == "World")
        .expect("the document has a world");
    let next_service = roots
        .get(world_index + 1)
        .and_then(|node| node["id"].as_u64())
        .expect("world has a following service");
    let world_children = children(&host, Some(world_root));
    let first_child = world_children
        .first()
        .and_then(|node| node["id"].as_u64())
        .expect("world has its built-in children");

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds(&format!("Row_{first_child}")),
        "world starts collapsed"
    );

    assert!(
        probe.press(&format!("Twisty_{world_root}"), 20),
        "world has an expand control"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let world_rect = probe
        .rect(&format!("Row_{world_root}"))
        .expect("world remains visible");
    let child_rect = probe
        .rect(&format!("Row_{first_child}"))
        .expect("opening world reveals its first child");
    let next_rect = probe
        .rect(&format!("Row_{next_service}"))
        .expect("the following service remains visible");
    let below =
        |upper: [f32; 4], lower: [f32; 4]| (0.0..=2.0).contains(&(lower[1] - upper[1] - upper[3]));
    assert!(
        below(world_rect, child_rect),
        "the child row belongs directly below its expanded service: {world_rect:?} {child_rect:?}"
    );
    let folder_rect = probe
        .rect(&format!("Row_{folder}"))
        .expect("the folder is visible under world");
    let divider = probe
        .rect("TreeDivider_Game")
        .expect("the game's divider follows the scene");
    assert!(
        folder_rect[1] < divider[1] && below(divider, next_rect),
        "the next root service follows all of World's children, past the divider: {folder_rect:?} {divider:?} {next_rect:?}"
    );

    assert!(
        probe.press(&format!("Twisty_{folder}"), 20),
        "the nested folder has an expand control"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let folder_rect = probe
        .rect(&format!("Row_{folder}"))
        .expect("the folder remains visible");
    let nested_rect = probe
        .rect(&format!("Row_{nested}"))
        .expect("opening the folder reveals its child");
    let next_rect = probe
        .rect(&format!("Row_{next_service}"))
        .expect("the following service remains visible");
    assert!(
        below(folder_rect, nested_rect),
        "the nested child belongs directly below its expanded folder"
    );
    let divider = probe.rect("TreeDivider_Game").expect("the divider");
    assert!(
        below(nested_rect, divider) && below(divider, next_rect),
        "the next root service follows the recursively expanded subtree, past the divider"
    );

    assert!(probe.press(&format!("Twisty_{folder}"), 20));
    assert!(
        !probe.holds(&format!("Row_{nested}")),
        "collapsing the folder removes its subtree"
    );
    let folder_rect = probe.rect(&format!("Row_{folder}")).unwrap();
    let next_rect = probe.rect(&format!("Row_{next_service}")).unwrap();
    let divider = probe.rect("TreeDivider_Game").unwrap();
    assert!(
        below(folder_rect, divider) && below(divider, next_rect),
        "collapsing restores the sibling directly after the folder (and the divider)"
    );
}

#[test]
fn external_selection_expands_tree() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("explorer-reveal"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let service = |class: &str| -> u64 {
        children(&host, None)
            .into_iter()
            .find(|node| node["class"] == class)
            .and_then(|node| node["id"].as_u64())
            .unwrap_or_else(|| panic!("the document has a {class}"))
    };
    let scripts = service("Server");
    let world_root = service("World");
    assert!(
        !probe.holds(&format!("Twisty_{scripts}")),
        "a service with nothing in it has nothing to open"
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insert", "class": "Script" } }),
    )
    .expect("a script goes into Server, wherever the hand is");
    probe.step(20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let script = host
        .invoke("document.selection", &Value::Null)
        .expect("the host reports its selection")["ids"][0]
        .as_u64()
        .expect("the insert selected what it made");
    assert!(
        probe.holds(&format!("Row_{script}")),
        "the tree opened the service the script landed in and drew its row"
    );

    let opened = probe
        .rect(&format!("Twisty_{scripts}"))
        .expect("the service has something to open now");
    let always = probe
        .rect(&format!("Twisty_{world_root}"))
        .expect("and the world always did");
    assert_eq!(
        opened[0], always[0],
        "a service that gained a child puts its chevron where every other service has one"
    );
    let row = probe
        .rect(&format!("Row_{scripts}"))
        .expect("the service's own row");
    assert!(
        opened[0] - row[0] < row[2] / 2.0,
        "and that column is the start of the row, not its far edge"
    );

    assert!(!probe.holds("ScriptEditor"), "the place is what is open");
    assert!(
        probe.press(&format!("Row_{script}"), 2),
        "one press selects"
    );
    assert!(!probe.holds("ScriptEditor"), "and only selects");
    assert!(probe.press(&format!("Row_{script}"), 2), "two opens");
    probe.step(10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("ScriptEditor") && probe.holds("CodeSurface"),
        "a double-click on a script row opens it"
    );

    assert!(
        probe.press("ExplorerCollapseAll", 10),
        "the bar offers it while anything is open"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds(&format!("Row_{script}")),
        "every branch is shut"
    );
    assert!(
        probe.holds(&format!("Row_{scripts}")),
        "and the services themselves are where they were"
    );
    assert!(
        !probe.holds("ExplorerCollapseAll"),
        "with nothing left for it to close, it goes"
    );
}

#[test]
fn explorer_search_returns_paths() {
    let mut project = scratch_project("search");
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::World)
        .map(|node| node.id)
        .expect("a world");
    let rooms = project
        .document_mut()
        .insert_instance(
            asterune_game_core::instance::ClassId::Folder,
            Some(world_root),
        )
        .unwrap();
    project.document_mut().rename(rooms, "Rooms").unwrap();
    for name in ["Kitchen", "Cellar"] {
        let room = project
            .document_mut()
            .insert_instance(asterune_game_core::instance::ClassId::Folder, Some(rooms))
            .unwrap();
        project.document_mut().rename(room, name).unwrap();
        let wall = project
            .document_mut()
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(room),
            )
            .unwrap();
        project.document_mut().rename(wall, "Wall").unwrap();
    }
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);

    let answer = host
        .invoke("document.search", &json!({ "query": "wall" }))
        .expect("the host searches");
    let rows = answer["rows"].as_array().expect("rows").clone();
    let named: Vec<(&str, u64, bool)> = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap_or_default(),
                row["depth"].as_u64().unwrap_or_default(),
                row["match"] == json!(true),
            )
        })
        .collect();
    assert_eq!(
        named,
        vec![
            ("World", 0, false),
            ("Rooms", 1, false),
            ("Kitchen", 2, false),
            ("Wall", 3, true),
            ("Cellar", 2, false),
            ("Wall", 3, true),
        ],
        "matches in tree order, each under the path that says which one it is, and \
         no ancestor twice"
    );
    assert_eq!(answer["truncated"], json!(false));

    assert_eq!(
        host.invoke("document.search", &json!({ "query": "KITCH" }))
            .expect("it searches")["rows"]
            .as_array()
            .map(Vec::len),
        Some(3),
        "world / Rooms / Kitchen"
    );

    let capped = host
        .invoke("document.search", &json!({ "query": "wall", "limit": 1 }))
        .expect("it searches");
    assert_eq!(capped["truncated"], json!(true));
    assert_eq!(capped["rows"].as_array().map(Vec::len), Some(4));

    assert_eq!(
        host.invoke("document.search", &json!({ "query": "  " }))
            .expect("it searches"),
        json!([]),
    );

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let all = probe
        .elements
        .iter()
        .filter(|(name, _)| name.starts_with("Row_"))
        .count();
    assert!(all > 6, "the whole tree is rows: {all}");

    assert!(
        probe.submit("SearchField", "Kitchen", 20),
        "the search field is there"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let found = probe
        .elements
        .iter()
        .filter(|(name, _)| name.starts_with("Row_"))
        .count();
    assert_eq!(found, 3, "world / Rooms / Kitchen and nothing else");
}

#[test]
fn tree_sends_only_changed_rows() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let mut project = scratch_project("explorer-tree-diff");
    let root = project.document().root();
    let (world_root, ids) = project
        .document_mut()
        .edit("Populate", |arena| {
            let world_root = arena
                .find_first_child_of_class(root, ClassId::World, false)
                .unwrap();
            let mut ids = Vec::new();
            for index in 0..50 {
                let id = arena.allocate(
                    ClassId::Folder,
                    format!("Item{index}"),
                    InstanceComponent::None,
                );
                arena.set_parent(id, Some(world_root))?;
                ids.push(id);
            }
            Ok((world_root, ids))
        })
        .unwrap();
    let host = StudioHost::new(project);
    let tree = |known: &Value| {
        host.invoke(
            "document.tree",
            &json!({ "open": [world_root], "known": known }),
        )
        .unwrap()
    };
    let new_rows = |answer: &Value| -> Vec<Value> {
        answer["plan"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|step| step["kind"] == "row")
            .map(|step| step["row"].clone())
            .collect()
    };
    let kept = |answer: &Value| -> u64 {
        answer["plan"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|step| step["kind"] == "keep")
            .map(|step| step["count"].as_u64().unwrap())
            .sum()
    };
    let first = tree(&Value::Null);
    let rows = first["rows"].as_array().unwrap();
    let at = rows
        .iter()
        .position(|row| row["id"] == json!(ids[10]))
        .expect("an open folder lists its children");
    assert_eq!(rows[at]["depth"], json!(1));
    let world_row = rows
        .iter()
        .find(|row| row["id"] == json!(world_root))
        .unwrap();
    assert_eq!(world_row["expanded"], json!(true));
    assert!(
        first.get("plan").is_none(),
        "nothing was held: every row comes"
    );

    let again = tree(&first["key"]);
    assert_eq!(again["key"], first["key"], "unchanged rows keep their key");
    assert_eq!(again["same"], json!(true));

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setProperty", "id": ids[10], "name": "Name", "value": "Renamed" } }),
    )
    .unwrap();
    let renamed = tree(&first["key"]);
    let changed = new_rows(&renamed);
    assert_eq!(changed.len(), 1, "one row changed: {renamed}");
    assert_eq!(changed[0]["name"], json!("Renamed"));
    assert_eq!(kept(&renamed) + 1, rows.len() as u64);

    host.invoke("document.select", &json!({ "ids": [] }))
        .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insert", "class": "Object" } }),
    )
    .unwrap();
    let inserted = tree(&renamed["key"]);
    let changed = new_rows(&inserted);
    assert_eq!(
        changed.len(),
        2,
        "the new part and its parent's row (its child count): {inserted}"
    );
    assert_eq!(kept(&inserted) + 2, rows.len() as u64 + 1);

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    let undone = tree(&inserted["key"]);
    assert_eq!(undone["key"], renamed["key"], "undo brings the rows back");
    assert_eq!(new_rows(&undone).len(), 1, "the parent row again");

    let stale = tree(&json!("0000000000000000"));
    assert!(stale.get("plan").is_none());
    assert_eq!(stale["rows"].as_array().unwrap().len(), rows.len());
}

#[test]
fn collapsing_back_to_fit_hides_top_fade() {
    let mut project = scratch_project("explorer-fade");
    let root = project.document().root();
    let world_root = project
        .document()
        .arena()
        .find_first_child_of_class(root, asterune_game_core::instance::ClassId::World, false)
        .unwrap();
    for index in 0..40 {
        let part = project
            .document_mut()
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(world_root),
            )
            .expect("a part");
        project
            .document_mut()
            .rename(part, format!("Part {index}"))
            .unwrap();
    }
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(!probe.shown("TreeViewFadeTop"), "at the top, no fade");

    assert!(probe.press(&format!("Twisty_{world_root}"), 20));
    let tree = probe.rect("TreeView").expect("the tree");
    probe.scroll_at((tree[0] + 40.0, tree[1] + 60.0), -1.0, 20);
    assert!(
        probe.canvas_position("TreeView").expect("a scroller")[1] > 0.0,
        "it scrolled"
    );
    assert!(probe.shown("TreeViewFadeTop"), "scrolled, the top fades");

    assert!(probe.press("ExplorerCollapseAll", 20));
    assert!(
        !probe.shown("TreeViewFadeTop"),
        "collapsed to fit, nothing is above: {:?}",
        probe.canvas_position("TreeView")
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn entity_owner_displays_count_without_children() {
    use asterune_game_core::instance::object::{EntitySpawner, Geometry};
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let mut project = scratch_project("explorer-entities");
    let root = project.document().root();
    let (world_root, spawner, off) = project
        .document_mut()
        .edit("Spawners", |arena| {
            let world_root = arena
                .find_first_child_of_class(root, ClassId::World, false)
                .unwrap();
            let mut add = |name: &str, settings: EntitySpawner| {
                let id = arena.allocate(
                    ClassId::Object,
                    name,
                    InstanceComponent::Object(Default::default()),
                );
                arena.set_parent(id, Some(world_root))?;
                arena.add_builtin(id, Geometry::default().into()).unwrap();
                arena.add_builtin(id, settings.into()).unwrap();
                anyhow::Ok(id)
            };
            let spawner = add(
                "Cubes",
                EntitySpawner {
                    count: 412_880,
                    ..Default::default()
                },
            )?;
            let off = add(
                "Off",
                EntitySpawner {
                    enabled: false,
                    ..Default::default()
                },
            )?;
            Ok((world_root, spawner, off))
        })
        .unwrap();
    let host = StudioHost::new(project);
    let tree = host
        .invoke(
            "document.tree",
            &json!({ "open": [world_root], "known": null }),
        )
        .unwrap();
    let rows = tree["rows"].as_array().unwrap();
    let row = |id: u64| rows.iter().find(|row| row["id"] == json!(id)).unwrap();
    assert_eq!(row(spawner)["entities"], json!(412_880));
    let components = json!(2);
    assert_eq!(row(spawner)["children"], components, "no entity is a child");
    assert_eq!(
        row(off)["entities"],
        json!(0),
        "a disabled spawner makes none"
    );
    assert_eq!(row(world_root)["entities"], Value::Null);
    let listed = children(&host, Some(world_root));
    let cubes = listed
        .iter()
        .find(|row| row["id"] == json!(spawner))
        .unwrap();
    assert_eq!(cubes["entities"], json!(412_880));
}

#[test]
fn component_rows_nest_under_owner() {
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("explorer-components");
    let root = project.document().root();
    let world_root = project
        .document()
        .arena()
        .find_first_child_of_class(root, asterune_game_core::instance::ClassId::World, false)
        .unwrap();
    let block = project
        .document_mut()
        .insert_object(Recipe::Block, Some(world_root))
        .unwrap();
    let child = project
        .document_mut()
        .insert_object(Recipe::Empty, Some(block))
        .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 60, false).unwrap();
    assert!(probe.press(&format!("Twisty_{world_root}"), 10));
    assert!(probe.holds(&format!("Row_{block}")));
    assert!(
        probe.press(&format!("Twisty_{block}"), 10),
        "a Block opens to its components"
    );
    for kind in ["Geometry", "Renderable", "Collider", "RigidBody"] {
        assert!(
            probe.holds(&format!("Component_{block}_{kind}")),
            "{kind} row: {:?}",
            probe.logs
        );
    }
    let at = |probe: &ShellProbe, name: &str| probe.rect(name).map(|rect| rect[1]).unwrap();
    assert!(
        at(&probe, &format!("Component_{block}_RigidBody")) < at(&probe, &format!("Row_{child}"))
    );

    let facets = |host: &StudioHost, mode: &str| -> Vec<Value> {
        let tree = host
            .invoke(
                "document.tree",
                &json!({ "open": [world_root, block], "components": mode }),
            )
            .unwrap();
        tree["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["component"].is_string())
            .cloned()
            .collect()
    };
    let component_rows = |mode: &str| -> Vec<String> {
        facets(&host, mode)
            .iter()
            .map(|row| row["component"].as_str().unwrap().to_owned())
            .collect()
    };
    let enabled = |host: &StudioHost, kind: &str| {
        facets(host, "all")
            .into_iter()
            .find(|row| row["component"] == kind)
            .map(|row| row["enabled"].clone())
    };

    assert!(probe.press(&format!("Component_{block}_Collider"), 6));
    assert_eq!(
        host.invoke("document.selection", &Value::Null).unwrap()["ids"],
        json!([block])
    );
    assert_eq!(enabled(&host, "Collider"), Some(json!(true)));
    assert!(probe.press_within(&format!("Component_{block}_Collider"), "FacetEnabled", 6));
    assert_eq!(
        enabled(&host, "Collider"),
        Some(json!(false)),
        "{:?}",
        probe.logs
    );
    assert!(probe.press(&format!("Component_{block}_RigidBody"), 6));
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "delete" } }),
    )
    .unwrap();
    probe.step(6);
    assert_eq!(enabled(&host, "RigidBody"), None, "RigidBody removed");
    assert!(
        enabled(&host, "Geometry").is_some(),
        "the Block is still there"
    );
    assert!(!probe.holds(&format!("Component_{block}_RigidBody")));

    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert_eq!(
        component_rows("all"),
        ["Geometry", "Renderable", "Collider"]
    );
    host.invoke("document.select", &json!({ "ids": [] }))
        .unwrap();
    assert!(component_rows("selected").is_empty());
    host.invoke("document.select", &json!({ "ids": [block] }))
        .unwrap();
    assert_eq!(component_rows("selected").len(), 3);
    assert!(component_rows("off").is_empty());
}

#[test]
#[ignore]
fn tree_cost_with_component_rows() {
    use asterune_game_core::instance::object::Recipe;
    let mut project = scratch_project("explorer-tree-cost");
    let root = project.document().root();
    let world_root = project
        .document()
        .arena()
        .find_first_child_of_class(root, asterune_game_core::instance::ClassId::World, false)
        .unwrap();
    let group = project
        .document_mut()
        .insert_object(Recipe::Group, Some(world_root))
        .unwrap();
    let mut blocks = Vec::new();
    for _ in 0..22_000 {
        blocks.push(
            project
                .document_mut()
                .insert_object(Recipe::Block, Some(group))
                .unwrap(),
        );
    }
    let host = StudioHost::new(project);
    let time = |open: &[u64], mode: &str| {
        let mut best = f64::MAX;
        let mut rows = 0;
        for _ in 0..5 {
            let started = std::time::Instant::now();
            let tree = host
                .invoke(
                    "document.tree",
                    &json!({ "open": open, "components": mode }),
                )
                .unwrap();
            best = best.min(started.elapsed().as_secs_f64() * 1000.0);
            rows = tree["rows"].as_array().map_or(0, Vec::len);
        }
        println!(
            "{mode:>8} open {:>6}: {rows:>7} rows, best {best:.2} ms",
            open.len()
        );
    };
    let closed = [world_root, group];
    let mut all = closed.to_vec();
    all.extend(&blocks);
    for mode in ["off", "all"] {
        time(&closed, mode);
        time(&all, mode);
    }
}
