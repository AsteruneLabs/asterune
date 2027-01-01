use std::path::{Path, PathBuf};

use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::{ClassId, InstanceComponent};

use super::*;
use crate::library::{Conflict, MaterialRequest};
use crate::studio_assets::STUDIO_MAIN;
use crate::{library, settings, test_support};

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

pub(super) fn png(path: &Path, width: u32, height: u32, tint: [u8; 3]) {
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

fn wav(path: &Path) {
    let rate = 8000u32;
    let samples = 4000u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(samples * 2).to_le_bytes());
    for index in 0..samples {
        bytes.extend_from_slice(&(((index as f32 * 0.2).sin() * 6000.0) as i16).to_le_bytes());
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn ready(host: &StudioHost) -> Value {
    for _ in 0..500 {
        let state = host.invoke("assets.state", &Value::Null).expect("state");
        if state["stage"] == "ready" {
            return state;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the import never finished reading");
}

fn sources(tag: &str) -> PathBuf {
    let dir = asterune_testkit::scratch_path(&format!("sources-{tag}"));
    png(&dir.join("Exit Sign.png"), 128, 64, [220, 60, 40]);
    wav(&dir.join("door creak.wav"));
    png(&dir.join("Bricks_Color.png"), 64, 64, [150, 80, 60]);
    png(&dir.join("Bricks_NormalGL.png"), 64, 64, [128, 128, 255]);
    std::fs::write(dir.join("notes.png"), b"this is not a picture").unwrap();
    dir
}

#[test]
fn files_import_into_library() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-import"));
    let dir = sources("import");
    let opened = host
        .invoke(
            "assets.open",
            &json!({
                "purpose": "files",
                "paths": [dir.join("Exit Sign.png"), dir.join("door creak.wav"), dir.join("notes.png")],
            }),
        )
        .expect("open");
    assert!(opened["stage"] == "reading" || opened["stage"] == "ready");
    let state = ready(&host);
    let items = state["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["kind"], "image");
    assert_eq!(items[1]["kind"], "audio");
    assert_eq!(
        items[2]["ok"], false,
        "a text file named .png is refused, and says so"
    );
    assert!(
        host.invoke("assets.list", &Value::Null).unwrap()["assets"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let answer = host
        .invoke(
            "assets.commit",
            &json!({ "folder": "signs", "conflict": "keepBoth", "names": { "0": "Exit" } }),
        )
        .expect("commit");
    let imported: Vec<&str> = answer["imported"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["contentId"].as_str().unwrap())
        .collect();
    assert_eq!(
        imported,
        vec![
            "asset://Images/signs/Exit.png",
            "asset://Audio/signs/door creak.wav"
        ]
    );
    let listing = host.invoke("assets.list", &Value::Null).unwrap();
    assert_eq!(listing["assets"].as_array().unwrap().len(), 2);
    assert_eq!(
        host.invoke("assets.state", &Value::Null).unwrap()["stage"],
        "idle"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn material_import_reloads_renderer() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-material"));
    let dir = sources("material");
    host.invoke(
        "assets.open",
        &json!({ "purpose": "material", "paths": [dir.join("Bricks_Color.png"), dir.join("Bricks_NormalGL.png")] }),
    )
    .expect("open");
    let state = ready(&host);
    assert_eq!(state["maps"]["color"], 0);
    assert_eq!(state["maps"]["normal"], 1);
    assert_eq!(state["name"], "Bricks");

    let before = host.material_generation();
    let answer = host
        .invoke(
            "assets.commitMaterial",
            &json!({ "name": "Bricks", "base": "Brick", "maps": state["maps"], "folder": "walls" }),
        )
        .expect("commit");
    assert_eq!(answer["contentId"], "asset://Materials/walls/Bricks");
    assert!(
        host.material_generation() > before,
        "the renderer is told to load the new material"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn material_import_uses_read_maps() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-material-toctou"));
    let root = library::root(&host.project.borrow());
    let dir = sources("material-toctou");
    host.invoke(
        "assets.open",
        &json!({ "purpose": "material", "paths": [dir.join("Bricks_Color.png")] }),
    )
    .expect("open");
    let state = ready(&host);

    png(&dir.join("Bricks_Color.png"), 8, 8, [20, 200, 20]);

    host.invoke(
        "assets.commitMaterial",
        &json!({ "name": "Bricks", "base": "Brick", "maps": state["maps"], "folder": "walls" }),
    )
    .expect("commit");
    let written = root.join("Materials/walls/Bricks/color.png");
    assert_eq!(
        image::image_dimensions(&written).expect("the map that was written"),
        (64, 64),
        "the map that was reviewed is the map that was imported"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn invalid_folder_rejects_import() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-folder"));
    let root = library::root(&host.project.borrow());
    let dir = sources("folder");
    host.invoke(
        "assets.open",
        &json!({ "purpose": "files", "paths": [dir.join("Exit Sign.png")] }),
    )
    .expect("open");
    ready(&host);
    let answer = host
        .invoke("assets.commit", &json!({ "folder": "images/CON" }))
        .expect("commit");
    assert!(
        answer["imported"].as_array().unwrap().is_empty(),
        "nothing was imported: {answer}"
    );
    assert_eq!(answer["failed"].as_array().unwrap().len(), 1);
    assert!(
        !root.join("images/Exit Sign.png").exists(),
        "and it did not quietly land at the top of images/ instead"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn early_commit_rejected() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-early"));
    let dir = sources("early");
    let paths: Vec<PathBuf> = (0..8)
        .map(|index| {
            let path = dir.join(format!("many-{index}.png"));
            png(&path, 512, 512, [60, 90, 200]);
            path
        })
        .collect();
    use crate::host::assets::{AssetImport, Purpose};
    let (_sender, receiver) = std::sync::mpsc::channel();
    let (_release, held) = std::sync::mpsc::channel::<()>();
    host.assets.imports.borrow_mut().insert(
        String::new(),
        AssetImport {
            purpose: Purpose::Files,
            started: std::time::Instant::now(),
            total: 2,
            receiver,
            items: vec![None, None],
            task: host.tasks.borrow_mut().spawn(
                crate::tasks::Spec::new("test", "Reading").blocking(),
                move |_: &crate::tasks::TaskContext| {
                    let _ = held.recv();
                    Ok(())
                },
            ),
        },
    );
    let refused = host.invoke("assets.commit", &json!({}));
    assert!(
        refused.is_err(),
        "a commit before the files are read must refuse: {refused:?}"
    );
    assert!(
        host.assets.imports.borrow().contains_key(""),
        "and it leaves the import where it was, rather than throwing it away"
    );

    host.invoke(
        "assets.open",
        &json!({ "purpose": "files", "paths": paths }),
    )
    .expect("open");
    let state = ready(&host);
    assert_eq!(state["done"], state["total"]);
    let answer = host.invoke("assets.commit", &json!({})).expect("commit");
    let imported = answer["imported"].as_array().unwrap().len();
    let failed = answer["failed"].as_array().unwrap().len();
    assert_eq!(
        imported + failed,
        paths.len(),
        "every file picked is accounted for: {answer}"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn assets_tab_browses_and_uses_tile() {
    let mut project = scratch_project("assets-panel");
    let root = library::root(&project);
    png(&root.join("images/signs/Exit.png"), 128, 64, [220, 60, 40]);
    wav(&root.join("audio/door.wav"));
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a part to put the sign on");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(
        probe.press("Tab_Assets", 20),
        "the console has an Assets tab"
    );
    assert!(probe.holds("AssetTree"), "the tab wears the folder tree");
    assert!(probe.holds("LibraryGrid"), "and the library is drawn");
    assert!(
        probe.press("LibraryFolder_images", 20),
        "the library opens on its folders"
    );
    assert!(
        probe.press("LibraryFolder_signs", 20),
        "a folder is a way in"
    );
    assert!(
        probe.holds("LibraryAsset_Exit"),
        "with the picture inside it"
    );
    assert!(probe.holds("Picture_Exit"), "drawn as the picture itself");

    assert!(probe.press("LibraryAsset_Exit", 20));
    assert!(probe.press("LibraryAsset_Exit", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let project = host.project.borrow();
    let arena = project.document().arena();
    let decal = arena
        .children(part)
        .into_iter()
        .find(|id| {
            arena
                .get(*id)
                .is_some_and(|node| node.class == ClassId::Decal)
        })
        .expect("the part wears the picture as a decal");
    assert_eq!(arena.get(decal).unwrap().name, "Exit");
    drop(project);

    assert!(
        probe.press("AssetFolder_audio", 20),
        "the tree is a way in too"
    );
    assert!(probe.holds("LibraryAsset_door"), "to the sounds");
    assert!(
        probe.press("AssetKind_audio", 20),
        "the tree lists each kind"
    );
    assert!(
        probe.holds("LibraryAsset_door") && !probe.holds("LibraryAsset_Exit"),
        "one kind, from every folder"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn assets_panel_folders_are_free_and_styled() {
    let project = scratch_project("assets-folders");
    let root = library::root(&project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 60, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Assets", 20));
    probe.step(10);
    for folder in ["Images", "Materials", "Audio", "Videos", "Fonts"] {
        assert!(
            root.join(folder).is_dir(),
            "an empty library starts with {folder}/"
        );
        assert!(
            probe.holds(&format!("AssetFolder_{folder}")),
            "{folder} is in the tree"
        );
    }
    for folder in ["TextureGraphs", "Lighting", "Bakes", "BakedLighting"] {
        assert!(
            !root.join(folder).exists(),
            "{folder}/ waits until Studio makes one"
        );
    }

    assert!(probe.right_click("AssetFolder_Images", 20));
    assert!(probe.press("MenuEntry_style", 20), "a folder can be styled");
    assert!(probe.press("FolderColor_green", 20));
    assert!(probe.press("FolderIcon_folder/weapons", 20));
    assert!(probe.press("AssetStyleConfirm", 20));
    let listing = host.invoke("assets.list", &Value::Null).unwrap();
    assert_eq!(listing["styles"]["Images"]["color"], json!("green"));
    assert_eq!(listing["styles"]["Images"]["icon"], json!("folder/weapons"));

    assert!(probe.press("AssetFolderRoot", 20));
    assert!(probe.right_click("AssetFolderRoot", 20));
    assert!(
        !probe.holds("MenuSeparator"),
        "the root's menu has nothing to divide (no move, rename or delete), so no rule"
    );
    assert!(probe.press("MenuEntry_new-folder", 20));
    assert!(probe.set_text("AssetFolderNameBox", "Level 1", 10));
    assert!(probe.press("FolderColor_teal", 20));
    assert!(probe.press("AssetFolderConfirm", 20));
    assert!(root.join("Level 1").is_dir(), "a folder at the top");
    let listing = host.invoke("assets.list", &Value::Null).unwrap();
    assert_eq!(listing["styles"]["Level 1"]["color"], json!("teal"));

    png(&root.join("Level 1/Sign.png"), 32, 32, [200, 40, 40]);
    wav(&root.join("Level 1/wind.wav"));
    host.invoke("assets.createFolder", &json!({ "folder": "Level 1/Props" }))
        .unwrap();
    probe.step(10);
    assert!(probe.press("AssetFolder_Level 1", 20));
    assert!(
        probe.holds("LibraryAsset_Sign") && probe.holds("LibraryAsset_wind"),
        "a picture and a sound share a folder"
    );
    assert!(
        probe.holds("AssetFolder_Level 1/Props"),
        "and the tree opens on it"
    );

    let centre = |probe: &ShellProbe, name: &str| {
        let rect = probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} is on screen"));
        (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
    };
    let from = centre(&probe, "LibraryAsset_Sign");
    let to = centre(&probe, "AssetFolder_Images");
    probe.drag("LibraryAsset_Sign", from, to, 12);
    probe.step(6);
    assert!(
        root.join("Images/Sign.png").exists() && !root.join("Level 1/Sign.png").exists(),
        "dropping a tile on a folder in the tree moves it there"
    );
    let from = centre(&probe, "LibraryAsset_wind");
    let to = centre(&probe, "LibraryFolder_Props");
    probe.drag("LibraryAsset_wind", from, to, 12);
    probe.step(6);
    assert!(
        root.join("Level 1/Props/wind.wav").exists(),
        "and on a folder's tile too"
    );
    assert!(
        probe.press("CrumbMenu_Assets", 20),
        "the chevron after a folder"
    );
    assert!(
        probe.holds("MenuEntry_browse:Images"),
        "lists the folders inside it"
    );
    assert!(probe.press("MenuEntry_browse:Images", 20));
    assert!(probe.holds("LibraryAsset_Sign"), "and goes into one");
    assert!(probe.press("AssetFolder_Level 1", 20));
    assert!(probe.press("AssetMore", 20), "the open folder's own menu");
    assert!(
        probe.holds("MenuEntry_rename") && !probe.holds("MenuEntry_open"),
        "offers no way into the folder it is already in"
    );
    assert!(
        probe.holds("DetailsImport") && !probe.holds("AssetOpen"),
        "and leaves the inspector on what is in here"
    );
    probe.key("Escape", false, false, 5);
    assert!(probe.right_click("AssetsBackdrop", 20), "the open space");
    assert!(
        probe.holds("MenuEntry_space:new-folder") && probe.holds("MenuEntry_space:view"),
        "has its own menu"
    );
    let list = probe.rect("MenuList").expect("the menu is up");
    assert!(probe.hover("MenuEntry_space:view", (0.0, 0.0), 20));
    let flyout = probe
        .rect("MenuFlyout")
        .expect("resting on View opens its list");
    assert!(
        probe.holds("MenuEntry_space:new-folder"),
        "the list it came out of is still there"
    );
    assert!(
        flyout[0] >= list[0] + list[2],
        "and its list is beside that one, not on top of it: {flyout:?} against {list:?}"
    );
    assert!(probe.hover("MenuEntry_space:new-folder", (0.0, 0.0), 20));
    assert!(
        !probe.holds("MenuFlyout"),
        "moving on to another row puts it away"
    );
    assert!(probe.hover("MenuEntry_space:view", (0.0, 0.0), 20));
    assert!(probe.holds("MenuFlyout"), "up again");
    assert!(
        probe.right_click("AssetsBackdrop", 20),
        "a fresh menu on the same host"
    );
    assert!(
        !probe.holds("MenuFlyout"),
        "which starts with nothing open, whatever the last one had"
    );
    assert!(probe.press("MenuEntry_space:new-folder", 20));
    assert!(
        probe.holds("AssetFolderDialog"),
        "which makes a folder here"
    );
    assert!(probe.press("AssetFolderCancel", 20));
    assert!(probe.press("LibraryCrumb_Assets", 20));
    assert!(
        probe.holds("LibraryFolder_Level 1"),
        "the path goes up a folder"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn library_capture() {
    let Some(out) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the library captures");
        return;
    };
    let out = PathBuf::from(out);
    let project = scratch_project("assets-capture");
    let root = library::root(&project);
    for (name, tint, size) in [
        ("Exit", [220, 60, 40], (128, 64)),
        ("Logo", [60, 140, 230], (96, 96)),
        ("Banner", [240, 190, 50], (256, 64)),
        ("Portrait", [90, 200, 120], (64, 128)),
    ] {
        png(
            &root.join(format!("images/ui/{name}.png")),
            size.0,
            size.1,
            tint,
        );
    }
    png(&root.join("images/Splash.png"), 200, 120, [180, 90, 220]);
    let dir = sources("capture");
    library::import_material(
        &root,
        &MaterialRequest {
            name: "Red Brick".into(),
            folder: vec!["materials".into()],
            base: "Brick".into(),
            maps: std::collections::BTreeMap::from([
                (
                    "color".to_owned(),
                    library::prepare_map(&dir.join("Bricks_Color.png")).unwrap(),
                ),
                (
                    "normal".to_owned(),
                    library::prepare_map(&dir.join("Bricks_NormalGL.png")).unwrap(),
                ),
            ]),
            tuning: Default::default(),
        },
        Conflict::KeepBoth,
    )
    .expect("a material to draw");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (1600, 900), 60, true).expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the library captures");
        return;
    }
    std::fs::create_dir_all(&out).unwrap();
    let write = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..6 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).unwrap();
            let path = out.join(name);
            sheet.save(&path).unwrap();
            eprintln!("wrote {}", path.display());
        }
    };
    probe.press("Tab_Assets", 20);
    probe.press("AssetFolder_images", 20);
    write(&mut probe, "studio-library-images.png");
    probe.press("LibraryFolder_ui", 20);
    write(&mut probe, "studio-library-images-folder.png");
    probe.press("AssetFolder_materials", 20);
    write(&mut probe, "studio-library-materials.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

fn settle_when(probe: &mut ShellProbe, ready: impl Fn(&ShellProbe) -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !ready(probe) {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        probe.step(3);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    true
}

fn settle(probe: &mut ShellProbe, name: &str) -> bool {
    settle_when(probe, |probe| probe.holds(name))
}

fn import_closes(probe: &mut ShellProbe) -> bool {
    settle_when(probe, |probe| !probe.holds("ImportDialog"))
}

fn crate_obj(path: &Path) {
    std::fs::write(
        path,
        "o Crate\nv -0.5 -0.5 -0.5\nv 0.5 -0.5 -0.5\nv 0.5 0.5 -0.5\nv -0.5 0.5 -0.5\n\
         v -0.5 -0.5 0.5\nv 0.5 -0.5 0.5\nv 0.5 0.5 0.5\nv -0.5 0.5 0.5\n\
         f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n",
    )
    .unwrap();
}

fn library_paths(host: &StudioHost) -> Vec<String> {
    let listing = host.invoke("assets.list", &Value::Null).unwrap();
    let mut paths: Vec<String> = listing["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|asset| asset["path"].as_str().unwrap().to_owned())
        .collect();
    paths.sort();
    paths
}

fn mount(host: &Rc<StudioHost>, capture: bool) -> ShellProbe {
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(host) as _;
    shell::probe(&config(), bridge, (1600, 900), 12, capture).expect("mount the Studio interface")
}

#[test]
fn import_dialog_reports_and_writes() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-dialog"));
    let dir = sources("dialog");
    *host.model_import.next_choice.borrow_mut() =
        Some(vec![dir.join("Exit Sign.png"), dir.join("notes.png")]);
    let mut probe = mount(&host, false);
    assert!(
        probe.press("Ribbon_import", 20),
        "the Home tab offers Import"
    );
    assert!(
        !probe.holds("MenuEntry_assets") && !probe.holds("MenuEntry_model"),
        "with no menu asking what kind of file first"
    );
    assert!(
        settle(&mut probe, "AssetImportName_0"),
        "the dialog opens on the files picked"
    );
    assert!(probe.holds("ImportDialog"));
    assert!(
        !probe.holds("ImportRail"),
        "one row needs no list beside it"
    );
    assert!(probe.holds("AssetImportRow_0") && probe.holds("AssetImportRow_1"));
    assert!(
        !probe.holds("AssetImportName_1"),
        "a refused file gets no name field"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("ImportConfirm", 20), "Import takes a press");
    assert!(import_closes(&mut probe), "and closes the dialog");
    assert!(
        settle(&mut probe, "LibraryGrid"),
        "showing the library where the file landed"
    );
    assert_eq!(library_paths(&host), vec!["Images/Exit Sign.png"]);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn material_dialog_matches_roles() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-material-dialog"));
    let dir = sources("material-dialog");
    *host.model_import.next_choice.borrow_mut() = Some(vec![
        dir.join("Bricks_Color.png"),
        dir.join("Bricks_NormalGL.png"),
    ]);
    let mut probe = mount(&host, false);
    probe.key("KeyI", true, false, 20);
    assert!(
        settle(&mut probe, "Setting_map_normal"),
        "Ctrl+I opens Import, and a set of maps reads as one material, each map in its role"
    );
    assert!(probe.holds("Setting_map_color"));
    assert!(probe.holds("AssetImportMaterialNameBox") && probe.holds("AssetTune_tilingBox"));
    assert!(
        probe.holds("Switch_makeMaterial"),
        "and it can be split into images"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.press("ImportConfirm", 30), "Import takes a press");
    assert!(import_closes(&mut probe), "and the material came in");
    let listing = host.invoke("assets.list", &Value::Null).unwrap();
    assert_eq!(listing["materials"], 1);
    assert_eq!(listing["assets"][0]["path"], "Materials/Bricks");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn single_color_map_creates_material() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-lone-map"));
    let dir = sources("lone-map");
    *host.model_import.next_choice.borrow_mut() = Some(vec![dir.join("Exit Sign.png")]);
    let mut probe = mount(&host, false);
    assert!(probe.press("Ribbon_import", 20));
    assert!(
        settle(&mut probe, "Switch_makeMaterial"),
        "any images can become a material"
    );
    assert!(probe.press("Switch_makeMaterial", 10));
    assert!(
        settle(&mut probe, "Setting_map_color"),
        "and once switched on, the image is its colour map"
    );
    assert!(probe.press("ImportConfirm", 30));
    assert!(import_closes(&mut probe));
    let listing = host.invoke("assets.list", &Value::Null).unwrap();
    assert_eq!(listing["materials"], 1, "{listing}");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn mixed_selection_creates_single_import() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-mixed"));
    let dir = sources("mixed");
    crate_obj(&dir.join("crate.obj"));
    std::fs::write(dir.join("readme.txt"), "not importable").unwrap();
    *host.model_import.next_choice.borrow_mut() = Some(vec![
        dir.join("readme.txt"),
        dir.join("Exit Sign.png"),
        dir.join("crate.obj"),
        dir.join("Bricks_Color.png"),
        dir.join("door creak.wav"),
        dir.join("Bricks_NormalGL.png"),
    ]);
    let mut probe = mount(&host, false);
    assert!(probe.press("Ribbon_import", 20));
    assert!(
        settle(&mut probe, "ImportRail"),
        "several rows sit in a list"
    );
    for row in 1..=4 {
        assert!(probe.holds(&format!("ImportRow_{row}")), "row {row}");
    }
    assert!(
        !probe.holds("ImportRow_5"),
        "model, material, files, unreadable"
    );
    assert!(
        settle(&mut probe, "Setting_grouping"),
        "the first row (the model) is chosen, with its settings beside the list"
    );
    assert!(
        !probe.holds("ImportInclude_4"),
        "what nothing reads cannot be ticked"
    );

    assert!(probe.press("ImportRow_2", 10));
    assert!(
        settle(&mut probe, "Setting_map_normal"),
        "the material's maps show when its row is chosen"
    );
    assert!(probe.press("ImportRow_3", 10));
    assert!(
        settle(&mut probe, "AssetImportName_1"),
        "and the files' names"
    );
    let field = probe.rect("AssetImportName_0").expect("the name field");
    let middle = (field[0] + field[2] / 2.0, field[1] + field[3] / 2.0);
    probe.mouse_down(middle, 1);
    probe.mouse_up(2);
    assert_eq!(
        probe.focused_box().as_deref(),
        Some("AssetImportName_0"),
        "a click puts the caret in the name"
    );
    probe.press_key("KeyA", true, false, false, None, 2);
    probe.type_text("Exit", 4);
    assert!(probe.press("ImportRow_1", 10), "back to the model");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(
        probe.press("ImportConfirm", 40),
        "one Import brings everything in"
    );
    assert!(import_closes(&mut probe), "{:?}", probe.logs);
    assert_eq!(
        library_paths(&host),
        vec![
            "Audio/door creak.wav",
            "Images/Exit.png",
            "Materials/Bricks"
        ],
        "a name typed on a row that was not on screen at Import still counts"
    );
    let arena_names: Vec<String> = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .map(|node| node.name.to_ascii_lowercase())
        .collect();
    assert!(
        arena_names.iter().any(|name| name == "crate"),
        "and the model is in the place"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn dropped_files_open_import() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("assets-drop"));
    let dir = sources("drop");
    let mut probe = mount(&host, false);
    for path in [dir.join("Exit Sign.png"), dir.join("door creak.wav")] {
        host.invoke(
            "shell.fileDrop",
            &json!({ "stage": "hover", "path": path.display().to_string() }),
        )
        .unwrap();
    }
    probe.step(6);
    assert!(
        probe.holds("FileDropLayer"),
        "the window says what a drop would do"
    );
    host.invoke("shell.fileDrop", &json!({ "stage": "cancel" }))
        .unwrap();
    probe.step(6);
    assert!(
        !probe.holds("FileDropLayer"),
        "and stops once the drag leaves"
    );

    for path in [dir.join("Exit Sign.png"), dir.join("door creak.wav")] {
        host.invoke(
            "shell.fileDrop",
            &json!({ "stage": "hover", "path": path.display().to_string() }),
        )
        .unwrap();
        host.invoke(
            "shell.fileDrop",
            &json!({ "stage": "drop", "path": path.display().to_string() }),
        )
        .unwrap();
    }
    assert!(
        settle(&mut probe, "AssetImportName_1"),
        "a drop opens Import on what was dropped, as one batch"
    );
    assert!(!probe.holds("FileDropLayer"));
    assert!(probe.press("ImportConfirm", 30));
    let expected = ["Audio/door creak.wav", "Images/Exit Sign.png"];
    assert!(
        settle_when(&mut probe, |_| library_paths(&host) == expected),
        "both files landed: {:?}",
        library_paths(&host)
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn import_dialog_capture() {
    let Some(out) = asterune_env::CAPTURE.os() else {
        return;
    };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let cases: [(&str, &[&str]); 4] = [
        (
            "studio-import-files.png",
            &["Exit Sign.png", "door creak.wav", "notes.png"],
        ),
        (
            "studio-import-material.png",
            &["Bricks_Color.png", "Bricks_NormalGL.png"],
        ),
        ("studio-import-model.png", &["crate.obj"]),
        (
            "studio-import-mixed.png",
            &[
                "crate.obj",
                "Bricks_Color.png",
                "Bricks_NormalGL.png",
                "Exit Sign.png",
                "door creak.wav",
                "readme.txt",
            ],
        ),
    ];
    for (file, picked) in cases {
        let _process = asterune_engine::GpuLease::acquire();
        let host = StudioHost::new(scratch_project(&format!("capture-{file}")));
        let dir = sources(&format!("capture-{file}"));
        crate_obj(&dir.join("crate.obj"));
        std::fs::write(dir.join("readme.txt"), "not importable").unwrap();
        *host.model_import.next_choice.borrow_mut() =
            Some(picked.iter().map(|name| dir.join(name)).collect());
        let mut probe = mount(&host, true);
        if probe.rgba.is_none() {
            return;
        }
        probe.press("Ribbon_import", 20);
        settle(&mut probe, "ImportDialog");
        for _ in 0..60 {
            probe.step(3);
        }
        if file == "studio-import-mixed.png" {
            probe.press("ImportRow_2", 30);
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).unwrap();
            sheet.save(out.join(file)).unwrap();
            eprintln!("wrote {}", out.join(file).display());
        }
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
        std::fs::remove_dir_all(dir).ok();
    }

    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("capture-drop"));
    let mut probe = mount(&host, true);
    if probe.rgba.is_none() {
        return;
    }
    host.invoke(
        "shell.fileDrop",
        &json!({ "stage": "hover", "path": "/tmp/model.glb" }),
    )
    .unwrap();
    probe.step(30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).unwrap();
        sheet.save(out.join("studio-import-drop.png")).unwrap();
        eprintln!("wrote {}", out.join("studio-import-drop.png").display());
    }
}

#[test]
fn agent_imports_and_uses_assets() {
    let mut project = scratch_project("assets-mcp");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let dir = sources("mcp");
    let answer = host
        .mcp_call(
            "import_assets",
            &json!({ "paths": [dir.join("Exit Sign.png").display().to_string(), dir.join("notes.png").display().to_string()], "folder": "signs" }),
        )
        .expect("import");
    let text = answer["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("asset://Images/signs/Exit Sign.png"),
        "{text}"
    );
    assert!(
        text.contains("Expected image"),
        "and the refusal is reported: {text}"
    );

    let material = host
        .mcp_call(
            "import_material",
            &json!({ "name": "Bricks", "base": "Brick", "maps": { "color": dir.join("Bricks_Color.png").display().to_string() } }),
        )
        .expect("material");
    assert!(
        material["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("asset://Materials/Bricks")
    );

    let listed = host
        .mcp_call("list_assets", &json!({ "kind": "material" }))
        .expect("list");
    assert!(
        listed["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"base\":\"Brick\"")
    );

    host.mcp_call(
        "use_asset",
        &json!({ "path": "asset://Materials/Bricks", "ids": [part] }),
    )
    .expect("use");
    let project = host.project.borrow();
    match &project.document().arena().get(part).unwrap().component {
        InstanceComponent::Object(p) => {
            assert_eq!(
                p.renderable
                    .as_ref()
                    .and_then(|look| look.material_asset.as_deref()),
                Some("asset://Materials/Bricks")
            );
        }
        _ => panic!("still a part"),
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn material_picker_lists_project_materials() {
    let mut project = scratch_project("assets-picker");
    let root = library::root(&project);
    let dir = sources("picker");
    library::import_material(
        &root,
        &MaterialRequest {
            name: "Bricks".into(),
            folder: vec!["materials".into()],
            base: "Brick".into(),
            maps: std::collections::BTreeMap::from([(
                "color".to_owned(),
                library::prepare_map(&dir.join("Bricks_Color.png")).unwrap(),
            )]),
            tuning: Default::default(),
        },
        Conflict::KeepBoth,
    )
    .unwrap();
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
    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    probe.right_click_scene(hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.45, 20);
    assert!(probe.press("MenuEntry_appearance", 10));
    assert!(probe.press("MenuEntry_material", 20));
    assert!(probe.set_text("MaterialSearchBox", "Bricks", 10));
    assert!(
        probe.holds("Material_asset://materials/Bricks_Brick"),
        "the flyout lists the project's material"
    );
    assert!(probe.set_text("MaterialSearchBox", "", 10));
    assert!(
        probe.press("MaterialBrowse", 20),
        "the flyout opens the browser"
    );
    assert!(
        probe.press("Category_project", 20),
        "the project's materials have a group"
    );
    assert!(
        probe.holds("Material_asset://materials/Bricks_Brick"),
        "with the project's material in it"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

fn stocked_project(tag: &str) -> (StudioProject, PathBuf) {
    let mut project = scratch_project(tag);
    let root = library::root(&project);
    for (name, tint, size) in [
        ("Exit", [220, 60, 40], (128, 64)),
        ("Logo", [60, 140, 230], (96, 96)),
        ("Banner", [240, 190, 50], (256, 64)),
        ("Portrait", [90, 200, 120], (64, 128)),
    ] {
        png(
            &root.join(format!("images/ui/{name}.png")),
            size.0,
            size.1,
            tint,
        );
    }
    png(&root.join("images/Splash.png"), 200, 120, [180, 90, 220]);
    png(&root.join("images/Grass.png"), 64, 64, [70, 160, 60]);
    png(&root.join("images/icons/Coin.png"), 32, 32, [240, 200, 60]);
    wav(&root.join("audio/door.wav"));
    wav(&root.join("audio/ui/click.wav"));
    std::fs::create_dir_all(root.join("videos")).unwrap();
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../video/tests/fixtures/h264-aac.mp4"
        ),
        root.join("videos/Trailer.mp4"),
    )
    .unwrap();
    let dir = sources(tag);
    for (name, base) in [("Red Brick", "Brick"), ("Mossy Stone", "Slate")] {
        library::import_material(
            &root,
            &MaterialRequest {
                name: name.into(),
                folder: vec!["materials".into()],
                base: base.into(),
                maps: std::collections::BTreeMap::from([
                    (
                        "color".to_owned(),
                        library::prepare_map(&dir.join("Bricks_Color.png")).unwrap(),
                    ),
                    (
                        "normal".to_owned(),
                        library::prepare_map(&dir.join("Bricks_NormalGL.png")).unwrap(),
                    ),
                ]),
                tuning: Default::default(),
            },
            Conflict::KeepBoth,
        )
        .expect("a material to draw");
    }
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a part to use things on");
    project.document_mut().set_selection(Some(part));
    (project, dir)
}

#[test]
fn assets_panel_capture() {
    let Some(out) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Assets panel captures");
        return;
    };
    let out = PathBuf::from(out);
    let (project, dir) = stocked_project("assets-panel-capture");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (1600, 900), 60, true).expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Assets panel captures");
        return;
    }
    std::fs::create_dir_all(&out).unwrap();
    let write = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..6 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).unwrap();
            let path = out.join(name);
            sheet.save(&path).unwrap();
            eprintln!("wrote {}", path.display());
        }
    };
    assert!(probe.press("Tab_Assets", 20));
    write(&mut probe, "assets-00-root.png");
    assert!(probe.press("AssetFolder_videos", 20));
    assert!(probe.press("LibraryAsset_Trailer", 20));
    write(&mut probe, "assets-00-videos.png");
    assert!(probe.press("AssetFolder_images", 20));
    write(&mut probe, "assets-01-images.png");
    assert!(probe.press("LibraryAsset_Splash", 20));
    assert!(
        probe.press("LibraryAsset_Splash", 20),
        "a second press uses it"
    );
    write(&mut probe, "assets-02-chosen.png");

    let splitter = probe.rect("ConsoleSplitter").expect("the console splitter");
    let at = (
        splitter[0] + splitter[2] / 2.0,
        splitter[1] + splitter[3] / 2.0,
    );
    probe.drag("ConsoleSplitter", at, (at.0, at.1 - 180.0), 10);
    write(&mut probe, "assets-03-tall.png");
    assert!(probe.press("AssetsViewList", 20));
    write(&mut probe, "assets-04-list.png");
    assert!(probe.press("AssetsViewGrid", 20));
    assert!(probe.press("LibraryFolder_ui", 20));
    assert!(probe.press("LibraryAsset_Banner", 20));
    write(&mut probe, "assets-05-folder.png");
    assert!(probe.press("AssetFolder_audio", 20));
    assert!(probe.press("LibraryAsset_door", 20));
    write(&mut probe, "assets-06-audio.png");
    assert!(probe.press("AssetFolder_materials", 20));
    assert!(probe.press("LibraryAsset_Red Brick", 20));
    write(&mut probe, "assets-07-material.png");
    assert!(probe.press("SwatchShape_cube", 20));
    write(&mut probe, "assets-08-cube.png");
    assert!(probe.press("AssetFolder_images", 20));
    assert!(probe.press("AssetsSearchMenu", 20));
    write(&mut probe, "assets-09-filter-menu.png");
    assert!(probe.press("MenuEntry_assets-is-unused", 20));
    write(&mut probe, "assets-10-unused.png");
    assert!(probe.press("AssetsSearchClear", 20));
    assert!(probe.press("AssetKind_image", 20));
    write(&mut probe, "assets-11-all-images.png");
    assert!(probe.press("AssetFolderRoot", 20));
    assert!(probe.right_click("AssetFolder_images", 20));
    assert!(probe.press("MenuEntry_style", 20));
    assert!(probe.press("FolderColor_green", 20));
    write(&mut probe, "assets-12-style.png");
    assert!(probe.press("AssetStyleCancel", 20));
    assert!(probe.press("AssetFolder_images", 20));
    assert!(probe.press("LibraryFolder_ui", 20));
    assert!(probe.right_click("AssetsBackdrop", 20));
    write(&mut probe, "assets-14-space-menu.png");
    probe.key("Escape", false, false, 5);
    assert!(probe.press("CrumbMenu_Assets", 20));
    write(&mut probe, "assets-15-crumb-menu.png");
    probe.key("Escape", false, false, 5);
    probe.drag(
        "ConsoleSplitter",
        (at.0, at.1 - 180.0),
        (at.0, at.1 + 60.0),
        10,
    );
    assert!(probe.press("AssetFolder_images", 20));
    assert!(probe.press("LibraryAsset_Splash", 20));
    write(&mut probe, "assets-13-short.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn assets_panel_wide_capture() {
    let Some(out) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the wide Assets panel captures");
        return;
    };
    let out = PathBuf::from(out);
    let (project, dir) = stocked_project("assets-panel-wide");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    const W: u32 = 2200;
    const H: u32 = 1000;
    let mut probe =
        shell::probe(&config(), bridge, (W, H), 60, true).expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the wide Assets panel captures");
        return;
    }
    std::fs::create_dir_all(&out).unwrap();
    let write = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..6 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).unwrap();
            let path = out.join(name);
            sheet.save(&path).unwrap();
            eprintln!("wrote {}", path.display());
        }
    };
    assert!(probe.press("Tab_Assets", 20));
    assert!(probe.press("AssetFolder_images", 20));
    write(&mut probe, "wide-01-images.png");
    assert!(probe.press("LibraryAsset_Splash", 20));
    write(&mut probe, "wide-02-chosen.png");
    assert!(probe.press("AssetFolder_audio", 20));
    assert!(probe.press("LibraryAsset_door", 20));
    write(&mut probe, "wide-03-audio.png");
    assert!(probe.press("AssetFolder_images", 20));
    let centre = |probe: &ShellProbe, name: &str| {
        let rect = probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} is on screen"));
        (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
    };
    let from = centre(&probe, "LibraryAsset_Grass");
    let to = centre(&probe, "LibraryFolder_icons");
    probe.hold("LibraryAsset_Grass", from, (to.0 + 6.0, to.1 + 4.0), 10);
    write(&mut probe, "wide-04-dragging.png");
    probe.release("LibraryAsset_Grass", 10);
    assert!(probe.press("AssetsViewList", 20));
    write(&mut probe, "wide-05-list.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn assets_panel_inspects_sorts_filters_and_moves() {
    let (project, dir) = stocked_project("assets-panel-behaviour");
    let root = library::root(&project);
    let settings = asterune_testkit::scratch_path("assets-panel-settings").with_extension("json");
    settings::pin_for_test(Some(settings.clone()));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 60, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let top = |probe: &ShellProbe, name: &str| {
        probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} is on screen"))[1]
    };

    assert!(probe.press("Tab_Assets", 20));
    assert!(probe.press("AssetsDetailsToggle", 20));
    assert!(
        probe.holds("DetailsKinds") && probe.holds("InspectorPage"),
        "the Inspector counts the kinds of the folder the panel is in"
    );
    assert!(probe.press("AssetFolder_images", 20));
    assert!(
        probe.holds("AssetDetails") && probe.content("SubjectName").as_deref() == Some("images"),
        "going into a folder inspects it: {:?}",
        probe.content("SubjectName")
    );
    let splitter = probe.rect("ConsoleSplitter").expect("the console splitter");
    let at = (
        splitter[0] + splitter[2] / 2.0,
        splitter[1] + splitter[3] / 2.0,
    );
    probe.drag("ConsoleSplitter", at, (at.0, at.1 - 200.0), 10);
    assert!(
        probe.holds("AssetFolder_images/ui"),
        "the tree opens on the folder the panel is in"
    );
    assert!(probe.press("LibraryAsset_Splash", 20));
    assert!(
        probe.holds("DetailsUnused"),
        "nothing uses it yet: {:?} {:?}",
        probe.content("SubjectName"),
        probe.logs
    );
    assert!(probe.press("AssetUse", 20), "the inspector uses it");
    assert!(
        probe.holds("PropertiesSearch")
            && probe
                .content("SubjectClass")
                .is_some_and(|class| class.contains("Decal")),
        "the decal it made is chosen, and the Inspector shows it: {:?}",
        probe.content("SubjectClass")
    );
    assert!(
        probe.press("InspectorBack", 20),
        "Back goes to the picture again"
    );
    assert!(probe.holds("DetailsInUse"), "and now the place uses it");
    assert!(
        probe.holds("AssetInUse"),
        "and the tile wears the in-use mark"
    );
    let decal = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .iter()
            .find(|node| node.class == ClassId::Decal)
            .map(|node| node.id)
            .expect("a decal wears the picture")
    };
    project_select_none(&host);
    assert!(probe.press("AssetUser_Splash", 20), "the decal is listed");
    assert_eq!(
        host.project
            .borrow()
            .document()
            .selection()
            .collect::<Vec<_>>(),
        vec![decal],
        "and a press selects it"
    );

    assert!(probe.press("AssetsViewList", 20));
    assert!(probe.holds("AssetsListHeader"), "the list has columns");
    assert!(probe.press("AssetColumn_size", 20));
    assert!(
        top(&probe, "LibraryAsset_Splash") < top(&probe, "LibraryAsset_Grass"),
        "sorting by size puts the larger first"
    );
    assert!(probe.press("AssetColumn_size", 20));
    assert!(
        top(&probe, "LibraryAsset_Grass") < top(&probe, "LibraryAsset_Splash"),
        "and a second press turns it round"
    );
    assert!(
        top(&probe, "LibraryFolder_ui") < top(&probe, "LibraryAsset_Grass"),
        "folders always lead"
    );

    assert!(probe.set_text("AssetsSearchBox", "port", 10));
    assert!(
        probe.holds("LibraryAsset_Portrait"),
        "a search reaches into folders"
    );
    assert!(!probe.holds("LibraryAsset_Grass"));
    assert!(probe.set_text("AssetsSearchBox", "", 10));

    assert!(
        probe.press("AssetsSearchMenu", 20),
        "filters live in the search's menu"
    );
    assert!(probe.press("MenuEntry_assets-is-unused", 20));
    assert!(
        probe.holds("LibraryAsset_Exit") && probe.holds("LibraryAsset_Coin"),
        "the filter spans every folder"
    );
    assert!(
        !probe.holds("LibraryAsset_Splash"),
        "and leaves out what is used"
    );
    assert!(
        probe.press("AssetsSearchClear", 20),
        "the search's own clear button clears the filter"
    );
    assert!(probe.holds("LibraryFolder_ui") && probe.holds("LibraryAsset_Splash"));

    assert!(probe.press("AssetsViewGrid", 20));
    assert!(probe.press("LibraryAsset_Grass", 20));
    assert!(probe.press("AssetMore", 20), "the inspector's more menu");
    assert!(probe.press("MenuEntry_move", 20));
    assert!(probe.press("MenuEntry_move:images/icons", 20));
    assert!(
        root.join("images/icons/Grass.png").exists() && !root.join("images/Grass.png").exists(),
        "Move To puts the file in the folder"
    );
    assert!(
        probe.holds("LibraryAsset_Grass") && probe.holds("LibraryAsset_Coin"),
        "and the panel follows it there"
    );

    assert!(probe.press("AssetFolder_materials", 20));
    assert!(probe.press("LibraryAsset_Red Brick", 20));
    assert!(probe.holds("DetailsSwatch"), "a material turns on a swatch");
    assert!(probe.press("SwatchShape_plane", 20));
    assert!(
        probe.holds("Field_Tiling") && inspector_tools(&mut probe).contains(&"tune".to_owned()),
        "and can be tuned from here"
    );

    assert!(probe.press("AssetsViewList", 20));
    assert!(probe.press("AssetsDetailsToggle", 20));
    assert!(
        probe.holds("DetailsSwatch"),
        "the info button brings the chosen asset to the Inspector"
    );
    settings::flush();
    let stored: Value = serde_json::from_str(
        &std::fs::read_to_string(&settings).expect("preferences were written"),
    )
    .unwrap();
    assert_eq!(
        stored["assets.listView"],
        json!(true),
        "the view is remembered"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    settings::pin_for_test(None);
    std::fs::remove_file(settings).ok();
    std::fs::remove_dir_all(dir).ok();
}

fn project_select_none(host: &StudioHost) {
    host.project
        .borrow_mut()
        .document_mut()
        .set_selection(std::iter::empty());
}

#[test]
fn asset_usage_users_and_waveforms() {
    let (project, dir) = stocked_project("assets-usage");
    let host = StudioHost::new(project);
    let listing = host.invoke("assets.list", &Value::Null).unwrap();
    let find = |path: &str| {
        listing["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|asset| asset["path"] == path)
            .cloned()
            .unwrap_or_else(|| panic!("{path} is listed"))
    };
    let door = find("audio/door.wav");
    assert_eq!(door["channels"], json!(1));
    assert_eq!(door["sampleRate"], json!(8000));
    assert!((door["seconds"].as_f64().unwrap() - 0.5).abs() < 0.01);
    assert!(
        door["modified"].as_u64().is_some(),
        "every asset says when it changed"
    );
    let brick = find("materials/Red Brick");
    assert_eq!(brick["maps"], json!(["color", "normal"]));

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "useAsset", "path": "images/Splash.png" } }),
    )
    .expect("use the picture");
    let usage = host
        .invoke(
            "assets.usage",
            &json!({ "paths": ["images/Splash.png", "images/Grass.png"] }),
        )
        .unwrap();
    assert_eq!(usage["images/Splash.png"]["properties"], json!(1));
    assert_eq!(usage["images/Grass.png"]["properties"], json!(0));
    let users = host
        .invoke("assets.users", &json!({ "path": "images/Splash.png" }))
        .unwrap();
    assert_eq!(users["total"], json!(1));
    assert_eq!(users["users"][0]["class"], json!("Decal"));
    assert_eq!(users["users"][0]["property"], json!("Texture"));

    let peaks = host
        .invoke(
            "assets.waveform",
            &json!({ "path": "audio/door.wav", "buckets": 16 }),
        )
        .unwrap();
    let peaks = peaks["peaks"].as_array().unwrap();
    assert_eq!(peaks.len(), 16);
    assert!(
        peaks
            .iter()
            .all(|peak| (0.05..=1.0).contains(&peak.as_f64().unwrap())),
        "the sine is heard in every slice: {peaks:?}"
    );
    assert!(
        host.invoke("assets.waveform", &json!({ "path": "images/Splash.png" }))
            .is_err(),
        "a picture has no waveform"
    );
    assert!(
        host.invoke("assets.audition", &json!({ "path": "images/Splash.png" }))
            .is_err(),
        "and cannot be played"
    );
    assert_eq!(
        host.invoke("assets.audition", &json!({})).unwrap()["playing"],
        json!(false),
        "stopping with nothing playing is quiet"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn pressed_tile_keeps_grid_scroll() {
    let project = scratch_project("assets-press-scroll");
    let root = library::root(&project);
    for index in 0..240 {
        png(
            &root.join(format!("many/Tile{index:03}.png")),
            8,
            8,
            [40, 120, 200],
        );
    }
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = mount(&host, false);
    assert!(probe.press("Tab_Assets", 20));
    assert!(probe.press("AssetFolder_many", 20));
    let grid = probe.rect("LibraryGrid").expect("the grid is drawn");
    let middle = (grid[0] + grid[2] / 2.0, grid[1] + grid[3] / 2.0);
    let top = |probe: &ShellProbe| probe.canvas_position("LibraryGrid").unwrap()[1];
    let first = probe.rect("LibraryAsset_Tile000").unwrap();

    while probe
        .rect("LibraryAsset_Tile000")
        .is_some_and(|rect| rect[1] + rect[3] > grid[1])
    {
        probe.scroll_at(middle, -1.0, 2);
    }
    assert!(probe.holds("LibraryAsset_Tile000"));
    let scrolled = top(&probe);
    let pressed = (0..240)
        .map(|index| format!("LibraryAsset_Tile{index:03}"))
        .find(|name| {
            probe.rect(name).is_some_and(|rect| {
                let y = rect[1] + rect[3] / 2.0;
                y > grid[1] && y < grid[1] + grid[3]
            })
        })
        .expect("a tile in view");
    let rect = probe.rect(&pressed).unwrap();
    probe.mouse_down((rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0), 2);
    probe.mouse_up(10);
    assert_eq!(
        top(&probe),
        scrolled,
        "a press leaves the grid where it was"
    );

    for _ in 0..6 {
        probe.scroll_at(middle, -1.0, 2);
    }
    let mut at = top(&probe);
    let notch = at - scrolled;
    assert!(notch > first[3], "six notches pass a row: {notch}");
    for _ in 0..6 {
        probe.scroll_at(middle, 1.0, 4);
        let now = top(&probe);
        assert!(
            (at - now - notch / 6.0).abs() < 1.0,
            "a notch up moved {} px, not {}",
            at - now,
            notch / 6.0
        );
        at = now;
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn try_on_without_target_skips_notification() {
    let (project, dir) = stocked_project("assets-try-on");
    let host = StudioHost::new(project);
    let try_on = |host: &StudioHost| {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "tryOn", "path": "images/Splash.png" } }),
        )
    };
    project_select_none(&host);
    host.poll();
    assert_eq!(
        try_on(&host).expect("a hover is never refused"),
        json!({ "kind": "changed", "changed": false })
    );
    let events = host.poll();
    assert!(
        !events.iter().any(|event| event["kind"] == "output"),
        "nothing reached the console: {events:?}"
    );
    assert!(host.project.borrow().document().preview().is_none());

    let part = host
        .project
        .borrow_mut()
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .set_selection(Some(part));
    let tried = try_on(&host).expect("the part takes the picture");
    assert_eq!(tried["kind"], json!("created"), "{tried}");
    assert!(host.project.borrow().document().preview().is_some());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn background_asset_imports_record_successes_and_report_failures() {
    let host = StudioHost::new(scratch_project("assets-background-partial"));
    let dir = sources("background-partial");
    let owner = crate::tasks::Owner::Agent("Batch importer".into());
    host.task_owner_override.replace(Some(owner.clone()));
    host.invoke(
        "assets.open",
        &json!({ "paths": [dir.join("Exit Sign.png"), dir.join("notes.png")] }),
    )
    .unwrap();
    host.task_owner_override.replace(None);
    assert!(
        host.tasks.borrow().describe()["live"]
            .as_array()
            .unwrap()
            .iter()
            .any(|task| task["owner"]["name"] == "Batch importer")
    );
    ready(&host);
    let pending = host
        .invoke("assets.commit", &json!({ "background": true }))
        .unwrap();
    let id = pending["task"].as_u64().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while host.tasks.borrow().is_live(id) {
        assert!(std::time::Instant::now() < until);
        host.pump_tasks();
        std::thread::yield_now();
    }
    let record = host.tasks.borrow().record(id).unwrap();
    assert_eq!(record.state, crate::tasks::State::Failed);
    assert!(record.error_detail.unwrap().contains("notes.png"));
    let assets = host.invoke("assets.list", &Value::Null).unwrap();
    assert_eq!(
        assets["assets"].as_array().unwrap().len(),
        1,
        "the successful file was recorded: {assets}"
    );
}

#[test]
fn new_listing_starts_at_top() {
    let project = scratch_project("assets-scroll-reset");
    let root = library::root(&project);
    for index in 0..240 {
        png(
            &root.join(format!("many/Tile{index:03}.png")),
            8,
            8,
            [40, 120, 200],
        );
    }
    png(&root.join("few/Only.png"), 8, 8, [200, 60, 40]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = mount(&host, false);
    assert!(probe.press("Tab_Assets", 20));
    assert!(probe.press("AssetFolder_many", 20));
    assert!(probe.holds("LibraryAsset_Tile000"));
    let grid = probe.rect("LibraryGrid").expect("the grid is drawn");
    let at = (grid[0] + grid[2] / 2.0, grid[1] + grid[3] / 2.0);
    for _ in 0..30 {
        probe.scroll_at(at, -10.0, 2);
    }
    assert!(
        !probe.holds("LibraryAsset_Tile000"),
        "scrolled well past the first row"
    );
    assert!(probe.press("AssetFolder_few", 20));
    assert!(
        probe.holds("LibraryAsset_Only"),
        "the smaller folder's tile is drawn without scrolling back up"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn agent_imports_model() {
    let project = scratch_project("model-mcp");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let dir = sources("model-mcp");
    let obj = dir.join("crate.obj");
    crate_obj(&obj);
    let answer = host
        .mcp_call(
            "import_model",
            &json!({ "path": obj.display().to_string(), "position": [10, 2, -4] }),
        )
        .expect("import");
    let text = answer["content"][0]["text"].as_str().unwrap();
    let reply: Value = serde_json::from_str(text).unwrap();
    let id = reply["id"].as_u64().expect("the new root's id");
    let project = host.project.borrow();
    let arena = project.document().arena();
    let world = arena
        .child_ids(project.document().root())
        .iter()
        .copied()
        .find(|id| {
            arena
                .get(*id)
                .is_some_and(|node| node.class == ClassId::World)
        })
        .unwrap();
    assert!(
        arena.descendants(world).contains(&id),
        "imported into World"
    );
    let (centre, size) = arena
        .object_bounds(id)
        .expect("an Object with something in it");
    let bottom = centre - glam::Vec3::Y * size.y * 0.5;
    assert!(
        (bottom - glam::Vec3::new(10.0, 2.0, -4.0)).length() < 1e-3,
        "the bounds' bottom centre sits at position: {bottom}"
    );
}

#[test]
fn agent_edit_reports_size_increase() {
    let host = StudioHost::new(scratch_project("size-mcp"));
    let edit = |size: [f32; 3]| {
        let answer = host
            .mcp_call(
                "edit_scene",
                &json!({ "label": "Add a pin", "operations": [{ "op": "create", "class": "Object",
                    "recipe": "Block", "properties": { "Geometry.Size": size } }] }),
            )
            .expect("a pin");
        serde_json::from_str::<Value>(answer["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    assert_eq!(edit([0.002, 0.005, 1.0])["warnings"], json!([]));
    let reply = edit([0.0004, 0.005, 1.0]);
    let warning = reply["warnings"][0].as_str().unwrap();
    assert!(
        warning.contains("Geometry.Size") && warning.contains("0.0004"),
        "{warning}"
    );
}

#[test]
fn agent_import_is_placed_from_parent() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("model-mcp-parent"));
    host.mcp_call(
        "edit_scene",
        &json!({ "label": "Add a bench", "operations": [{ "op": "create", "class": "Object",
            "recipe": "Block", "properties": { "Name": "Bench", "Position": [5, 1, 0], "Rotation": [0, 90, 0] } }] }),
    )
    .expect("a bench");
    let bench = {
        let project = host.project.borrow();
        let mut nodes = project.document().arena().iter();
        nodes.find(|node| node.name == "Bench").unwrap().id
    };
    let obj = sources("model-mcp-parent").join("crate.obj");
    crate_obj(&obj);
    let answer = host
        .mcp_call(
            "import_model",
            &json!({ "path": obj.display().to_string(), "parent": bench, "position": [0, 0, 3] }),
        )
        .expect("import");
    let reply: Value =
        serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap();
    let project = host.project.borrow();
    let arena = project.document().arena();
    let (centre, size) = arena
        .object_bounds(reply["id"].as_u64().unwrap())
        .expect("bounds");
    let bottom = centre - glam::Vec3::Y * size.y * 0.5;
    assert!(
        (bottom - glam::Vec3::new(8.0, 1.0, 0.0)).length() < 1e-3,
        "{bottom}"
    );
}

#[test]
fn viewport_material_drop_updates_target() {
    let mut project = scratch_project("assets-drop-view");
    let root = library::root(&project);
    let dir = sources("drop-view");
    library::import_material(
        &root,
        &MaterialRequest {
            name: "Bricks".into(),
            folder: vec!["materials".into()],
            base: "Brick".into(),
            maps: std::collections::BTreeMap::from([(
                "color".to_owned(),
                library::prepare_map(&dir.join("Bricks_Color.png")).unwrap(),
            )]),
            tuning: Default::default(),
        },
        Conflict::KeepBoth,
    )
    .unwrap();
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    let other = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Ball, None)
        .unwrap();
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::World)
        .unwrap()
        .id;
    let scene_root = project
        .document()
        .scene_root()
        .expect("where the ball went");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = mount(&host, true);
    assert!(probe.press("Tab_Assets", 20));
    assert!(probe.press("AssetFolder_materials", 20));
    let tile = probe
        .elements
        .iter()
        .find(|(name, _)| name.starts_with("LibraryAsset_Bricks"))
        .map(|(name, rect)| (name.clone(), *rect))
        .expect("the material's tile");
    let focus = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .world_pose(part)
            .expect("placed")
            .position
    };
    probe
        .viewport("lookAt", json!({ "eye": (focus + glam::Vec3::new(4.0, 3.0, 4.0)).to_array(), "focus": focus.to_array(), "now": true }))
        .unwrap();
    probe.step(4);
    let hole = probe.rect("EngineViewport").expect("the view");
    let from = (tile.1[0] + tile.1[2] / 2.0, tile.1[1] + tile.1[3] / 2.0);
    let to = (hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.5);
    assert_eq!(
        probe
            .viewport("pickAt", json!({ "x": to.0, "y": to.1 }))
            .ok(),
        Some(json!(part)),
        "the block is under the drop"
    );
    assert!(probe.hold(&tile.0, from, to, 8));
    assert!(
        probe.holds("DragGhost"),
        "the material is carried while held: {:?}",
        probe.logs
    );
    assert!(probe.release(&tile.0, 8));
    probe.step(6);
    let set = host
        .project
        .borrow()
        .document()
        .arena()
        .object(part)
        .and_then(|object| object.renderable.as_ref()?.material_asset.clone());
    assert_eq!(
        set.as_deref(),
        Some("asset://materials/Bricks"),
        "the block under the drop wears the material"
    );
    if !probe.holds(&format!("Row_{other}")) {
        assert!(
            probe.press(&format!("Twisty_{world_root}"), 10),
            "the World opens"
        );
    }
    if !probe.holds(&format!("Row_{other}")) {
        assert!(
            probe.press(&format!("Twisty_{scene_root}"), 10),
            "and the scene's root"
        );
    }
    let row = probe.rect(&format!("Row_{other}")).expect("the ball's row");
    let tile = probe
        .elements
        .iter()
        .find(|(name, _)| name.starts_with("LibraryAsset_Bricks"))
        .map(|(name, rect)| (name.clone(), *rect))
        .expect("the material's tile");
    let from = (tile.1[0] + tile.1[2] / 2.0, tile.1[1] + tile.1[3] / 2.0);
    assert!(probe.drag(
        &tile.0,
        from,
        (row[0] + row[2] / 2.0, row[1] + row[3] / 2.0),
        8
    ));
    probe.step(6);
    let set = host
        .project
        .borrow()
        .document()
        .arena()
        .object(other)
        .and_then(|object| object.renderable.as_ref()?.material_asset.clone());
    assert_eq!(
        set.as_deref(),
        Some("asset://materials/Bricks"),
        "the ball dropped on in the Explorer wears it"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn asset_commit_feature_applies_destination_and_choices() {
    super::tasks::run_feature_spec(
        include_str!("asset_commit_feature.astra"),
        "asset_commit_feature",
    );
}

#[test]
fn assets_library_feature_navigates_and_reports_refused_renames() {
    super::tasks::run_feature_spec(
        include_str!("assets_library_feature.astra"),
        "assets_library_feature",
    );
}

#[test]
fn material_asset_tunes_in_inspector() {
    let project = scratch_project("assets-material-inspector");
    let root = library::root(&project);
    let dir = sources("material-inspector");
    library::import_material(
        &root,
        &MaterialRequest {
            name: "Red Brick".into(),
            folder: vec!["Materials".into()],
            base: "Brick".into(),
            maps: std::collections::BTreeMap::from([(
                "color".to_owned(),
                library::prepare_map(&dir.join("Bricks_Color.png")).unwrap(),
            )]),
            tuning: Default::default(),
        },
        Conflict::KeepBoth,
    )
    .expect("a material");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 60, false)
        .expect("mount the Studio interface");
    probe.step(10);
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "inspector.follow", "target": "asset://Materials/Red Brick" }),
    )
    .unwrap();
    probe.step(8);
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Red Brick"));
    assert!(
        probe.holds("DetailsStage") && probe.holds("SwatchShapes"),
        "it leads with its preview on a shape"
    );
    assert_eq!(
        inspector_tools(&mut probe),
        ["use", "tune"],
        "its Tools use it on the selection or open Tune"
    );
    let said = probe.text_under("PropertiesPanel");
    let beside = |label: &str| -> Vec<String> {
        let at = said
            .iter()
            .position(|text| text == label)
            .unwrap_or_else(|| panic!("{label} in {said:?}"));
        said[at.saturating_sub(1)..=at + 1].to_vec()
    };
    assert!(beside("Color").contains(&"Assigned".to_owned()), "{said:?}");
    assert!(
        beside("Roughness").iter().any(|text| text == "None"),
        "{said:?}"
    );

    let tiling = |host: &StudioHost| -> Value {
        let listing = host.invoke("assets.list", &Value::Null).unwrap();
        listing["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|asset| asset["path"] == "Materials/Red Brick")
            .map(|asset| asset["tuning"]["tiling"].clone())
            .unwrap_or(Value::Null)
    };
    assert!(
        probe.submit("Field_Tiling", "2*0.25", 10),
        "the tiling row takes a value"
    );
    assert!(
        probe.step_until(5.0, |_| tiling(&host) == json!(0.5)),
        "the material's tiling is written: {}",
        tiling(&host)
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
#[ignore = "writes screenshots of the folder icons when ASTERUNE_CAPTURE is set"]
fn assets_folders_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let preferences = dir.join("assets-capture-settings.json");
    let _ = std::fs::remove_file(&preferences);
    crate::settings::pin_for_test(Some(preferences));
    let project = scratch_project("assets-folders-capture");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).unwrap();
    assert!(probe.press("Tab_Assets", 20));
    probe.step(20);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..3 {
            probe.step(2);
            probe.capture();
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .unwrap()
                .save(dir.join(name))
                .unwrap();
        }
    };
    shoot(&mut probe, "assets-00-folders.png");
    assert!(probe.right_click("AssetFolder_Images", 20));
    assert!(probe.press("MenuEntry_style", 20));
    shoot(&mut probe, "assets-01-style.png");
    probe.key("Escape", false, false, 12);
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_appearance", 20));
    assert!(probe.press("Theme_paper", 20));
    assert!(probe.press("SettingsClose", 12));
    shoot(&mut probe, "assets-02-paper.png");
    assert!(probe.right_click("AssetFolder_Images", 20));
    assert!(probe.press("MenuEntry_style", 20));
    shoot(&mut probe, "assets-03-paper-style.png");
    crate::settings::pin_for_test(None);
}

#[test]
fn new_folders_match_seeded_folder_style() {
    super::tasks::run_feature_spec(
        include_str!("asset_looks_feature.astra"),
        "asset_looks_feature",
    );
}
