use std::collections::{BTreeMap, HashSet};

use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::reflection::Variant;

use super::*;

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch_path(&format!("studio-project-{name}"))
}

fn files_under(root: &Path, dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    for entry in asterune_fs::tree::Walk::new(root.join(dir)).flatten() {
        if entry.kind() == asterune_fs::tree::Kind::File {
            out.push(
                entry
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    out.sort();
    out
}

fn named(project: &StudioProject, name: &str) -> Option<InstanceId> {
    project
        .document()
        .arena()
        .iter()
        .find(|node| node.name == name)
        .map(|node| node.id)
}

#[test]
fn project_round_trips_offline() {
    let root = scratch("round-trip");
    let mut project = StudioProject::create(&root, "Obby").unwrap();
    for made in [
        ".gitignore",
        ".gitattributes",
        "asterune.json",
        "scenes/main/scene.json",
    ] {
        assert!(root.join(made).is_file(), "{made} is made with the project");
    }
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let part = project
        .document_mut()
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(world_root),
        )
        .unwrap();
    project.document_mut().rename(part, "Checkpoint").unwrap();
    let project_id = project.project_id().to_owned();
    assert!(
        !project_id.is_empty(),
        "a new project is given an identity of its own"
    );
    assert!(
        project.application().unwrap().settings.id.is_some(),
        "and an application id, made now"
    );
    project.save().unwrap();
    assert_eq!(
        project
            .last_written()
            .iter()
            .filter(|path| path.ends_with("Checkpoint.json"))
            .count(),
        1
    );

    let loaded = StudioProject::open(&root).unwrap();
    assert_eq!(
        loaded.manifest().name,
        "Obby",
        "a one-place game is called by its name"
    );
    assert_eq!(
        loaded.project_id(),
        project_id,
        "and keeps it across a reopen"
    );
    assert!(named(&loaded, "Checkpoint").is_some());
    assert!(!loaded.is_dirty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_writes_only_file_that_changed() {
    let root = scratch("one-file");
    let mut project = StudioProject::create(&root, "One").unwrap();
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::World)
        .unwrap()
        .id;
    for name in ["A", "B", "C"] {
        let id = project
            .document_mut()
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(world_root),
            )
            .unwrap();
        project.document_mut().rename(id, name).unwrap();
    }
    project.save().unwrap();
    let b = named(&project, "B").unwrap();
    project
        .document_mut()
        .set_reflected_property(b, "Renderable.Transparency", Variant::Float(0.5))
        .unwrap();
    project.save().unwrap();
    assert_eq!(
        project.last_written().len(),
        1,
        "{:?}",
        project.last_written()
    );
    assert!(project.last_written()[0].ends_with("scenes/main/B.json"));
    project.save().unwrap();
    assert!(project.last_written().is_empty());
    project.document_mut().rename(b, "Bee").unwrap();
    project.save().unwrap();
    assert!(root.join("scenes/main/Bee.json").is_file());
    assert!(!root.join("scenes/main/B.json").exists());
    let versions = crate::session::history::list(&root);
    assert!(!versions.is_empty());
    let restored = crate::session::history::restore(&root, &versions[0].id).unwrap();
    assert!(restored.iter().any(|path| path.ends_with("B.json")));
    assert!(
        !root.join("scenes/main/Bee.json").exists(),
        "a restore takes back the files a save made"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn partial_save_preserves_and_reports_completed_files() {
    let root = scratch("stopped-save");
    let mut project = StudioProject::create(&root, "Stopped").unwrap();
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::World)
        .unwrap()
        .id;
    for name in ["A", "B", "C"] {
        let id = project
            .document_mut()
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(world_root),
            )
            .unwrap();
        project.document_mut().rename(id, name).unwrap();
    }
    project.save().unwrap();
    let scene = root.join("scenes/main");
    let before: Vec<String> = ["A", "C"]
        .iter()
        .map(|name| fs::read_to_string(scene.join(format!("{name}.json"))).unwrap())
        .collect();
    for name in ["A", "B", "C"] {
        let id = named(&project, name).unwrap();
        project
            .document_mut()
            .set_reflected_property(id, "Renderable.Transparency", Variant::Float(0.5))
            .unwrap();
    }
    fs::remove_file(scene.join("B.json")).unwrap();
    fs::create_dir_all(scene.join("B.json/held")).unwrap();
    assert!(project.save().is_err());

    let mut written: Vec<String> = project
        .last_written()
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(written, ["A.json", "C.json"]);
    let versions = crate::session::history::list(&root);
    let kept = &versions[0];
    assert!(
        kept.files.iter().any(|file| file.ends_with("A.json")),
        "{kept:?}"
    );
    assert!(
        kept.files.iter().any(|file| file.ends_with("C.json")),
        "{kept:?}"
    );
    crate::session::history::restore(&root, &kept.id).unwrap();
    for (name, text) in ["A", "C"].iter().zip(&before) {
        assert_eq!(
            &fs::read_to_string(scene.join(format!("{name}.json"))).unwrap(),
            text
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn new_project_defaults_to_realistic_sky_without_core_files() {
    let root = scratch("new-place-look");
    let project = StudioProject::create(&root, "Sky").unwrap();
    assert!(
        resolve_path(
            project.document().arena(),
            project.document().root(),
            "EngineUI/CoreScripts/TopbarController"
        )
        .is_some()
    );
    let arena = project.document().arena();
    let lighting = arena
        .iter()
        .find(|node| node.class == ClassId::Environment)
        .expect("Lighting");
    let InstanceComponent::Environment(service) = &lighting.component else {
        panic!("Lighting has its record");
    };
    let record = &service.record;
    assert_eq!(
        record.style,
        asterune_core_types::enums::LIGHTING_STYLE_REALISTIC
    );
    assert!(record.global_shadows);
    let in_lighting: Vec<ClassId> = arena
        .iter()
        .filter(|node| node.parent == Some(lighting.id))
        .map(|node| node.class)
        .collect();
    let kinds = arena.builtin_kinds(lighting.id);
    assert!(
        kinds.contains(&asterune_game_core::instance::object::ComponentKind::Atmosphere)
            && kinds.contains(&asterune_game_core::instance::object::ComponentKind::Clouds),
        "{kinds:?} ({in_lighting:?} under it)"
    );
    let written = files_under(&root, "places");
    assert!(
        !written.iter().any(|path| path.contains("EngineUI")),
        "{written:?}"
    );
    assert!(!project.is_dirty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_writes_only_edited_core_scripts() {
    let root = scratch("core-edit");
    let mut project = StudioProject::create(&root, "Edited").unwrap();
    let topbar = resolve_path(
        project.document().arena(),
        project.document().root(),
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    project
        .document_mut()
        .set_script_property(
            topbar,
            crate::ScriptProperty::Source("return 'mine'".into()),
        )
        .unwrap();
    project.save().unwrap();
    let written = files_under(&root, "EngineUI");
    assert!(
        written.iter().any(|path| path.contains("TopbarController")),
        "{written:?}"
    );
    assert!(
        !written.iter().any(|path| path.contains("ChatController")),
        "{written:?}"
    );
    let reopened = StudioProject::open(&root).unwrap();
    let mine = resolve_path(
        reopened.document().arena(),
        reopened.document().root(),
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    match &reopened.document().arena().get(mine).unwrap().component {
        InstanceComponent::Script(script) => assert_eq!(script.source, "return 'mine'"),
        other => panic!("not a script: {other:?}"),
    }
    assert!(
        resolve_path(
            reopened.document().arena(),
            reopened.document().root(),
            "EngineUI/CoreScripts/ChatController"
        )
        .is_some()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn environment_settings_survive_save() {
    let root = scratch("place-lighting");
    let mut project = StudioProject::create(&root, "Lit").unwrap();
    let lighting = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::Environment)
        .unwrap()
        .id;
    project
        .document_mut()
        .set_reflected_property(lighting, "ClockTime", Variant::Float(18.5))
        .unwrap();
    project.save().unwrap();
    let environment: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("scenes/main/Environment.json")).unwrap())
            .unwrap();
    assert!(
        environment["properties"]["ClockTime"].is_number(),
        "{environment}"
    );
    let reopened = StudioProject::open(&root).unwrap();
    let record = reopened
        .document()
        .arena()
        .iter()
        .find_map(|n| match &n.component {
            InstanceComponent::Environment(service) => Some(service.record),
            _ => None,
        })
        .unwrap();
    assert_eq!(record.clock_time, 18.5);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn background_save_preserves_newer_dirty_edits() {
    let root = scratch("save-snapshot");
    let mut project = StudioProject::create(&root, "Snapshots").unwrap();
    let id = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    project.document_mut().rename(id, "Saved").unwrap();
    let pending = project.begin_save().unwrap();
    project.document_mut().rename(id, "Still unsaved").unwrap();
    let saved = pending.write(&|_, _| {});
    project.finish_save(saved).unwrap();
    assert!(project.is_dirty());
    let reopened = StudioProject::open(&root).unwrap();
    assert!(named(&reopened, "Saved").is_some());
    assert!(named(&reopened, "Still unsaved").is_none());
    project.save().unwrap();
    assert!(!project.is_dirty());
    let reopened = StudioProject::open(&root).unwrap();
    assert!(named(&reopened, "Still unsaved").is_some());
    assert!(
        named(&reopened, "Saved").is_none(),
        "the rename moved the file"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_receipt_cannot_mark_reloaded_document_saved() {
    let root = scratch("save-reloaded");
    let mut project = StudioProject::create(&root, "Reload").unwrap();
    let pending = project.begin_save().unwrap();
    let saved = pending.write(&|_, _| {});
    project.reload_from_disk().unwrap();
    project.document_mut().mark_unsaved();
    assert!(project.finish_save(saved).is_err());
    assert!(project.is_dirty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn reload_reads_external_edits() {
    let root = scratch("reload");
    let project = StudioProject::create(&root, "External").unwrap();
    drop(project);
    fs::create_dir_all(root.join("Server")).unwrap();
    fs::write(
        root.join("scenes/main/Main.server.astra"),
        "print('from git')",
    )
    .unwrap();
    let mut project = StudioProject::open(&root).unwrap();
    let main = named(&project, "Main").unwrap();
    fs::write(
        root.join("scenes/main/Main.server.astra"),
        "print('pulled')",
    )
    .unwrap();
    project.reload().unwrap();
    let main = named(&project, "Main").unwrap_or(main);
    match &project.document().arena().get(main).unwrap().component {
        InstanceComponent::Script(script) => assert_eq!(script.source, "print('pulled')"),
        other => panic!("{other:?}"),
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn recovery_restores_only_modified_content() {
    let root = scratch("recovery");
    let mut project = StudioProject::create(&root, "Recover").unwrap();
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::World)
        .unwrap()
        .id;
    let id = project
        .document_mut()
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(world_root),
        )
        .unwrap();
    project.document_mut().rename(id, "Unsaved Part").unwrap();
    let overlay = project.recovery_overlay().unwrap();
    assert_eq!(overlay.len(), 1, "{:?}", overlay.keys().collect::<Vec<_>>());
    assert!(
        overlay
            .keys()
            .next()
            .unwrap()
            .ends_with("Unsaved Part.json")
    );
    assert!(
        !root.join("scenes/main/Unsaved Part.json").exists(),
        "nothing is written to the place"
    );

    let mut reopened = StudioProject::open(&root).unwrap();
    assert!(named(&reopened, "Unsaved Part").is_none());
    reopened.restore_document(&overlay).unwrap();
    assert!(named(&reopened, "Unsaved Part").is_some());
    assert!(reopened.is_dirty());
    reopened.save().unwrap();
    assert!(root.join("scenes/main/Unsaved Part.json").is_file());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn pending_scene_has_metadata_but_cannot_save() {
    let root = scratch("pending");
    StudioProject::create(&root, "Pending").unwrap();
    let mut pending = StudioProject::pending(&root, Some("main")).unwrap();
    assert!(pending.is_pending());
    assert_eq!(pending.scene_key(), Some("main"));
    assert!(pending.save().is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_updates_persisted_document_ids() {
    let root = scratch("adopt-ids");
    let mut project = StudioProject::create(&root, "Ids").unwrap();
    let server = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::Server)
        .unwrap()
        .id;
    let script = project
        .document_mut()
        .insert_instance(ClassId::Script, Some(server))
        .unwrap();
    project.save().unwrap();
    assert!(project.document().arena().unique_id(script).is_some());
    fs::remove_dir_all(root).unwrap();
}

fn linked_project(tag: &str) -> (PathBuf, StudioProject) {
    let root = scratch(tag);
    drop(StudioProject::create(&root, "Linked").unwrap());
    fs::create_dir_all(root.join("scenes/props")).unwrap();
    write_crate(&root, "#ff0000");
    fs::write(
        root.join("scenes/main/Crate.json"),
        "{ \"class\": \"Object\", \"id\": \"aaaaaaaaaaaaa\", \"scene\": { \"source\": \"props/Crate\" } }\n",
    )
    .unwrap();
    let project = StudioProject::open(&root).unwrap();
    (root, project)
}

fn write_crate(root: &Path, colour: &str) {
    fs::write(
        root.join("scenes/props/Crate.json"),
        format!(
            "{{ \"class\": \"Object\", \"id\": \"bbbbbbbbbbbbb\", \"name\": \"Crate\", \"children\": [\n\
             {{ \"class\": \"Object\", \"id\": \"ccccccccccccc\", \"name\": \"Lid\", \"components\": {{\n\
             \"@Renderable\": {{ \"Color\": \"{colour}\" }} }} }} ] }}\n"
        ),
    )
    .unwrap();
}

fn lid_colour(project: &StudioProject) -> [f32; 3] {
    let lid = named(project, "Lid").unwrap();
    let object = project.document().arena().object(lid).unwrap();
    let [red, green, blue, _] = object.renderable.as_ref().unwrap().color;
    [red, green, blue]
}

#[test]
fn source_file_edits_propagate_to_open_copies() {
    let (root, mut project) = linked_project("pull-linked");
    let (copy, lid) = (named(&project, "Crate"), named(&project, "Lid"));
    assert_eq!(lid_colour(&project), [1.0, 0.0, 0.0]);
    project
        .document_mut()
        .rename(copy.unwrap(), "Mine")
        .unwrap();
    write_crate(&root, "#0000ff");
    let pulled = project.pull_changes(&Default::default()).unwrap();
    assert_eq!(pulled.applied, ["scenes/props/Crate.json"]);
    assert_eq!(lid_colour(&project), [0.0, 0.0, 1.0]);
    assert_eq!(
        (named(&project, "Mine"), named(&project, "Lid")),
        (copy, lid)
    );
    project.save().unwrap();
    let text = fs::read_dir(root.join("scenes/main"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .find(|text| text.contains("props/Crate"))
        .expect("the copy is saved");
    assert!(!text.contains("overrides"), "nothing of the lid's: {text}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn concurrent_source_and_copy_edits_require_resolution() {
    let (root, mut project) = linked_project("pull-linked-conflict");
    let lid = named(&project, "Lid").unwrap();
    project
        .document_mut()
        .edit("Colour", |arena| {
            let object = arena.object_mut(lid).unwrap();
            object.renderable.as_mut().unwrap().color = [0.0, 1.0, 0.0, 1.0];
            Ok(())
        })
        .unwrap();
    write_crate(&root, "#0000ff");
    let source = "scenes/props/Crate.json".to_owned();
    let pulled = project.pull_changes(&Default::default()).unwrap();
    assert_eq!(pulled.conflicts, std::slice::from_ref(&source));
    assert_eq!(lid_colour(&project), [0.0, 1.0, 0.0]);
    let mine = BTreeMap::from([(source.clone(), Choice::Mine)]);
    assert!(project.pull_changes(&mine).unwrap().conflicts.is_empty());
    let on_disk = fs::read_to_string(root.join(&source)).unwrap();
    project.save().unwrap();
    assert_eq!(fs::read_to_string(root.join(&source)).unwrap(), on_disk);
    let copy = fs::read_to_string(root.join("scenes/main/Crate.json")).unwrap();
    assert!(copy.contains("overrides"), "the lid's colour here: {copy}");
    fs::remove_dir_all(root).unwrap();
}

fn source_of(project: &StudioProject, name: &str) -> String {
    match &project
        .document()
        .arena()
        .get(named(project, name).unwrap())
        .unwrap()
        .component
    {
        InstanceComponent::Script(script) => script.source.clone(),
        other => panic!("{other:?}"),
    }
}

fn pulled_project(tag: &str) -> (PathBuf, StudioProject) {
    let root = scratch(tag);
    drop(StudioProject::create(&root, "Pulled").unwrap());
    fs::create_dir_all(root.join("Server")).unwrap();
    fs::write(root.join("scenes/main/Main.server.astra"), "print('one')").unwrap();
    fs::write(
        root.join("scenes/main/Other.server.astra"),
        "print('other')",
    )
    .unwrap();
    fs::write(
        root.join("scenes/main/Gone.json"),
        "{\n\t\"class\": \"Object\"\n}\n",
    )
    .unwrap();
    let project = StudioProject::open(&root).unwrap();
    (root, project)
}

#[test]
fn background_pull_checks_current_buffers() {
    let (root, mut project) = pulled_project("pull-late-buffer");
    let main = named(&project, "Main").unwrap();
    let path = "scenes/main/Main.server.astra".to_owned();
    fs::write(root.join(&path), "print('disk')").unwrap();
    let read = project.begin_pull(vec![path.clone()]).unwrap();
    let pulled = project
        .finish_pull(read, &HashSet::from([main]))
        .unwrap()
        .unwrap();
    assert_eq!(pulled.conflicts, [path]);
    assert_eq!(source_of(&project, "Main"), "print('one')");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn background_pull_rejects_pre_save_read() {
    let (root, mut project) = pulled_project("pull-stale");
    let main = named(&project, "Main").unwrap();
    fs::write(root.join("scenes/main/Main.server.astra"), "print('disk')").unwrap();
    let read = project.begin_pull(Vec::new()).unwrap();
    while !read.finished() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    project.document_mut().rename(main, "Renamed").unwrap();
    project.save().unwrap();
    assert!(
        project
            .finish_pull(read, &HashSet::new())
            .unwrap()
            .is_none()
    );
    assert_eq!(named(&project, "Renamed"), Some(main));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn disk_changes_form_single_undo_step() {
    let (root, mut project) = pulled_project("pull");
    let other = named(&project, "Other").unwrap();
    let history = project.document().history().len();
    fs::write(root.join("scenes/main/Main.server.astra"), "print('two')").unwrap();
    fs::write(
        root.join("scenes/main/New.json"),
        "{\n\t\"class\": \"Object\"\n}\n",
    )
    .unwrap();
    fs::remove_file(root.join("scenes/main/Gone.json")).unwrap();
    let pulled = project.pull_changes(&Default::default()).unwrap();
    assert!(pulled.conflicts.is_empty(), "{pulled:?}");
    assert_eq!(pulled.applied.len(), 3, "{pulled:?}");
    assert_eq!(source_of(&project, "Main"), "print('two')");
    assert!(named(&project, "New").is_some());
    assert!(named(&project, "Gone").is_none());
    assert_eq!(
        named(&project, "Other"),
        Some(other),
        "what did not change keeps its instance"
    );
    assert_eq!(project.document().history().len(), history + 1);
    assert!(!project.is_dirty(), "the document is what the files hold");
    project.save().unwrap();
    assert_eq!(
        project.last_written().len(),
        1,
        "{:?}",
        project.last_written()
    );
    assert!(project.last_written()[0].ends_with("New.json"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlapping_disk_and_local_edits_prompt_for_resolution() {
    let (root, mut project) = pulled_project("pull-conflict");
    let main = named(&project, "Main").unwrap();
    project
        .document_mut()
        .set_script_property(main, crate::ScriptProperty::Source("print('mine')".into()))
        .unwrap();
    fs::write(
        root.join("scenes/main/Main.server.astra"),
        "print('theirs')",
    )
    .unwrap();
    fs::write(
        root.join("scenes/main/Other.server.astra"),
        "print('other two')",
    )
    .unwrap();
    let file = "scenes/main/Main.server.astra".to_owned();
    let pulled = project.pull_changes(&Default::default()).unwrap();
    assert_eq!(pulled.conflicts, vec![file.clone()]);
    assert!(
        pulled.applied.is_empty(),
        "nothing changes until it is answered"
    );
    assert_eq!(source_of(&project, "Main"), "print('mine')");

    let mut choices = std::collections::BTreeMap::new();
    choices.insert(file.clone(), Choice::Mine);
    let pulled = project.pull_changes(&choices).unwrap();
    assert!(pulled.conflicts.is_empty());
    assert_eq!(source_of(&project, "Main"), "print('mine')");
    assert_eq!(
        source_of(&project, "Other"),
        "print('other two')",
        "the rest came in"
    );
    project.save().unwrap();
    assert_eq!(
        fs::read_to_string(root.join(&file)).unwrap(),
        "print('mine')",
        "kept, and saved over theirs"
    );

    fs::write(root.join(&file), "print('theirs again')").unwrap();
    let main = named(&project, "Main").unwrap();
    project
        .document_mut()
        .set_script_property(
            main,
            crate::ScriptProperty::Source("print('mine again')".into()),
        )
        .unwrap();
    choices.insert(file.clone(), Choice::Theirs);
    project.pull_changes(&choices).unwrap();
    assert_eq!(source_of(&project, "Main"), "print('theirs again')");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_storage_converts_between_file_and_folder() {
    let root = scratch("store-as");
    let mut project = StudioProject::create(&root, "Store").unwrap();
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::World)
        .unwrap()
        .id;
    let model = project
        .document_mut()
        .insert_instance(ClassId::Object, Some(world_root))
        .unwrap();
    project.document_mut().rename(model, "Machine").unwrap();
    for name in ["Body", "Face"] {
        let part = project
            .document_mut()
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(model),
            )
            .unwrap();
        project.document_mut().rename(part, name).unwrap();
    }
    project.save().unwrap();
    let world = root.join("scenes/main");
    assert!(world.join("Machine.json").is_file());
    assert_eq!(project.stored_as_folder(model), Some(false));

    project.store_as_folder(model, true).unwrap();
    assert!(project.is_dirty());
    project.save().unwrap();
    assert!(!world.join("Machine.json").exists());
    assert!(world.join("Machine/init.json").is_file());
    assert!(world.join("Machine/Body.json").is_file() && world.join("Machine/Face.json").is_file());
    let reopened = StudioProject::open(&root).unwrap();
    let again = named(&reopened, "Machine").unwrap();
    assert_eq!(
        reopened.stored_as_folder(again),
        Some(true),
        "it stays a folder"
    );
    drop(reopened);

    project.store_as_folder(model, false).unwrap();
    project.save().unwrap();
    assert!(world.join("Machine.json").is_file());
    assert!(!world.join("Machine").exists());
    let reopened = StudioProject::open(&root).unwrap();
    let machine = named(&reopened, "Machine").unwrap();
    assert_eq!(reopened.document().arena().children(machine).len(), 2);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn large_import_splits_pieces_into_files() {
    let root = scratch("import-layout");
    let mut project = StudioProject::create(&root, "Import").unwrap();
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::World)
        .unwrap()
        .id;
    let model = project
        .document_mut()
        .insert_instance(ClassId::Object, Some(world_root))
        .unwrap();
    project.document_mut().rename(model, "City").unwrap();
    let small = project
        .document_mut()
        .insert_instance(ClassId::Object, Some(model))
        .unwrap();
    project.document_mut().rename(small, "Bench").unwrap();
    project
        .document_mut()
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(small),
        )
        .unwrap();
    project.document_mut().batched("Parts", |document| {
        for _ in 0..super::save::BIG_MODEL {
            document
                .insert_object(
                    asterune_game_core::instance::object::Recipe::Block,
                    Some(model),
                )
                .unwrap();
        }
    });
    let mesh_part = project
        .document_mut()
        .insert_object(
            asterune_game_core::instance::object::Recipe::Mesh,
            Some(small),
        )
        .unwrap();
    project
        .document_mut()
        .edit("Mesh", |arena| {
            let mesh = asterune_geometry::part_mesh(
                asterune_geometry::Shape::Ball,
                glam::Vec3::splat(2.0),
            );
            arena.edit_builtin(
                mesh_part,
                asterune_game_core::instance::object::ComponentKind::Geometry,
                |object| {
                    if let Some(geometry) = object.geometry.as_mut() {
                        geometry.source =
                            asterune_game_core::instance::object::GeometrySource::Mesh(Box::new(
                                asterune_game_core::instance::GeometryComponent::from_mesh(mesh),
                            ));
                    }
                },
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(project.lay_out_import(model), 1, "the city, not the bench");
    asterune_game_core::blobs::flush_background();
    assert_eq!(
        files_under(&root, "blobs").len(),
        1,
        "the mesh is in blobs/ before any save"
    );
    project.save().unwrap();
    assert!(
        !project
            .last_written()
            .iter()
            .any(|path| path.to_string_lossy().contains("/blobs/")),
        "a save writes no blob: {:?}",
        project.last_written()
    );
    let city = root.join("scenes/main/City");
    assert!(city.join("init.json").is_file());
    assert!(
        city.join("Bench.json").is_file(),
        "a small model stays one file"
    );
    assert!(city.join("Block.json").is_file());
    fs::remove_dir_all(root).unwrap();
}

fn scene_project(tag: &str, scenes: &[(&str, &str)]) -> (PathBuf, StudioProject) {
    let root = scratch(tag);
    drop(StudioProject::create(&root, "Pulled").unwrap());
    for (path, text) in scenes {
        let path = match path.strip_prefix("World/") {
            Some(rest) => root.join("scenes/main").join(rest),
            None => root.join(path),
        };
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let project = StudioProject::open(&root).unwrap();
    (root, project)
}

fn object_value(project: &StudioProject, name: &str) -> Option<InstanceId> {
    match &project
        .document()
        .arena()
        .get(named(project, name).unwrap())
        .unwrap()
        .component
    {
        InstanceComponent::PartLink(link) => link.object0,
        other => panic!("{other:?}"),
    }
}

const TARGET: &str = "{\n\t\"class\": \"Object\",\n\t\"id\": \"aaaaaaaaaaaaa\"\n}\n";
const POINTER: &str = "{\n\t\"class\": \"Weld\",\n\t\"id\": \"bbbbbbbbbbbbb\",\n\t\"properties\": {\n\t\t\"Object0\": \"aaaaaaaaaaaaa\"\n\t}\n}\n";

#[test]
fn file_read_alone_keeps_references_to_other_files() {
    let (root, mut project) = scene_project(
        "pull-refs-out",
        &[
            ("World/Target.json", TARGET),
            ("World/Pointer.json", POINTER),
        ],
    );
    let target = named(&project, "Target").unwrap();
    assert_eq!(object_value(&project, "Pointer"), Some(target));
    let tagged = POINTER.replace("\n}\n", ",\n\t\"tags\": [\"Seen\"]\n}\n");
    fs::write(root.join("scenes/main/Pointer.json"), tagged).unwrap();
    let pulled = project
        .pull_changed(
            &["scenes/main/Pointer.json".to_owned()],
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    assert_eq!(pulled.applied.len(), 1, "{pulled:?}");
    let pointer = named(&project, "Pointer").unwrap();
    assert!(
        project
            .document()
            .arena()
            .get(pointer)
            .unwrap()
            .tags
            .contains("Seen")
    );
    assert_eq!(
        object_value(&project, "Pointer"),
        Some(target),
        "still names the part in the other file"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn disk_reload_preserves_instance_id_and_references() {
    let (root, mut project) = scene_project(
        "pull-refs-in",
        &[
            ("World/Target.json", TARGET),
            ("World/Pointer.json", POINTER),
        ],
    );
    let target = named(&project, "Target").unwrap();
    let tagged = TARGET.replace("\n}\n", ",\n\t\"tags\": [\"Seen\"]\n}\n");
    fs::write(root.join("scenes/main/Target.json"), tagged).unwrap();
    project
        .pull_changed(
            &["scenes/main/Target.json".to_owned()],
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    assert_eq!(named(&project, "Target"), Some(target), "the same instance");
    assert!(
        project
            .document()
            .arena()
            .get(target)
            .unwrap()
            .tags
            .contains("Seen")
    );
    assert_eq!(object_value(&project, "Pointer"), Some(target));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn disjoint_instance_edits_merge_within_file() {
    let model = "{\n\t\"class\": \"Object\",\n\t\"id\": \"ccccccccccccc\",\n\t\"children\": [\n\t\t{\n\t\t\t\"class\": \"Object\",\n\t\t\t\"id\": \"ddddddddddddd\",\n\t\t\t\"name\": \"A\"\n\t\t},\n\t\t{\n\t\t\t\"class\": \"Object\",\n\t\t\t\"id\": \"eeeeeeeeeeeee\",\n\t\t\t\"name\": \"B\"\n\t\t}\n\t]\n}\n";
    let (root, mut project) = scene_project("pull-merge", &[("World/House.json", model)]);
    let a = named(&project, "A").unwrap();
    project.document_mut().rename(a, "A2").unwrap();
    let theirs = model.replace(
        "\"name\": \"B\"",
        "\"name\": \"B\",\n\t\t\t\"tags\": [\"Theirs\"]",
    );
    fs::write(root.join("scenes/main/House.json"), theirs).unwrap();
    let pulled = project
        .pull_changed(
            &["scenes/main/House.json".to_owned()],
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    assert!(pulled.conflicts.is_empty(), "{pulled:?}");
    assert_eq!(named(&project, "A2"), Some(a), "the edit here stays");
    let b = named(&project, "B").unwrap();
    assert!(
        project
            .document()
            .arena()
            .get(b)
            .unwrap()
            .tags
            .contains("Theirs")
    );
    let b_renamed = named(&project, "B").unwrap();
    project.document_mut().rename(b_renamed, "Mine").unwrap();
    project.document_mut().rename(a, "A3").unwrap();
    let both = fs::read_to_string(root.join("scenes/main/House.json"))
        .unwrap()
        .replace("\"name\": \"B\"", "\"name\": \"Theirs\"");
    fs::write(root.join("scenes/main/House.json"), both).unwrap();
    let file = "scenes/main/House.json".to_owned();
    let pulled = project
        .pull_changed(
            std::slice::from_ref(&file),
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    assert_eq!(pulled.conflicts, vec![file.clone()]);
    let mut choices = BTreeMap::new();
    choices.insert(file.clone(), Choice::Theirs);
    project
        .pull_changed(&[file], &choices, &Default::default())
        .unwrap();
    assert!(named(&project, "Theirs").is_some());
    assert_eq!(named(&project, "A3"), Some(a), "the unrelated edit stays");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn unsaved_script_conflicts_with_disk_edit() {
    let (root, mut project) = pulled_project("pull-buffer");
    let main = named(&project, "Main").unwrap();
    let file = "scenes/main/Main.server.astra".to_owned();
    fs::write(root.join(&file), "print('two')").unwrap();
    project.pull_changes(&Default::default()).unwrap();
    assert_eq!(named(&project, "Main"), Some(main), "taken in place");
    assert_eq!(source_of(&project, "Main"), "print('two')");

    fs::write(root.join(&file), "print('theirs')").unwrap();
    let unsaved: HashSet<InstanceId> = [main].into_iter().collect();
    let pulled = project
        .pull_changed(&[], &Default::default(), &unsaved)
        .unwrap();
    assert_eq!(pulled.conflicts, vec![file.clone()]);
    let mut choices = BTreeMap::new();
    choices.insert(file.clone(), Choice::Theirs);
    let pulled = project.pull_changed(&[], &choices, &unsaved).unwrap();
    assert_eq!(
        pulled.replaced_buffers,
        vec![main],
        "its tab shows the file's text"
    );
    assert_eq!(source_of(&project, "Main"), "print('theirs')");
    assert_eq!(named(&project, "Main"), Some(main));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn recovered_folder_layout_survives_save() {
    let root = scratch("recover-store-as");
    let mut project = StudioProject::create(&root, "Recover").unwrap();
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|n| n.class == ClassId::World)
        .unwrap()
        .id;
    let model = project
        .document_mut()
        .insert_instance(ClassId::Object, Some(world_root))
        .unwrap();
    project.document_mut().rename(model, "Machine").unwrap();
    let part = project
        .document_mut()
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(model),
        )
        .unwrap();
    project.document_mut().rename(part, "Body").unwrap();
    project.save().unwrap();
    project.store_as_folder(model, true).unwrap();
    let overlay = project.recovery_overlay().unwrap();
    drop(project);
    let mut reopened = StudioProject::open(&root).unwrap();
    reopened.restore_document(&overlay).unwrap();
    reopened.save().unwrap();
    let world = root.join("scenes/main");
    assert!(
        world.join("Machine/init.json").is_file(),
        "{:?}",
        files_under(&root, "places")
    );
    assert!(world.join("Machine/Body.json").is_file());
    assert!(!world.join("Machine.json").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn script_reload_preserves_instance_and_skips_other_files() {
    let (root, mut project) = pulled_project("pull-script-alone");
    let main = named(&project, "Main").unwrap();
    let file = "scenes/main/Main.server.astra".to_owned();
    fs::write(root.join(&file), "print('alone')").unwrap();
    let pulled = project
        .pull_changed(
            std::slice::from_ref(&file),
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    assert_eq!(pulled.applied, vec![file]);
    assert_eq!(named(&project, "Main"), Some(main));
    assert_eq!(source_of(&project, "Main"), "print('alone')");
    assert!(!project.is_dirty());
    project.save().unwrap();
    assert!(
        !project
            .last_written()
            .iter()
            .any(|path| path.ends_with("Main.server.astra")),
        "what came from disk is not written back: {:?}",
        project.last_written()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn astra_project_open_creates_editor_workspace() {
    let (root, project) = pulled_project("astra-workspace");
    drop(project);
    asterune_game_core::blobs::flush_background();
    let map = fs::read_to_string(root.join("sourcemap.json")).unwrap();
    assert!(map.contains("scenes/main/Main.server.astra"), "{map}");
    assert!(root.join(".vscode/extensions.json").is_file());
    let runtime = root.join(".asterune/astra/packages/@asterune/runtime");
    let manifest = asterune_astra_project::manifest::read(&runtime)
        .unwrap()
        .expect("a package");
    assert_eq!(manifest.name, "@asterune/runtime");
    let package = asterune_astra_project::package::scan(manifest);
    assert!(
        package.files().any(|file| file.ends_with("init.astra")),
        "the runtime's module is there"
    );
    fs::remove_dir_all(root).unwrap();
}
