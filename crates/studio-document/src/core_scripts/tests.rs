use asterune_core_scripts as core_scripts;
use asterune_game_core::reflection::Variant;
use asterune_game_core::serialize::{load_astx, save_astx_excluding};

use super::*;
use crate::StudioDocument;

fn source_of(arena: &InstanceArena, id: InstanceId) -> String {
    match &arena.get(id).unwrap().component {
        InstanceComponent::Script(script) => script.source.clone(),
        other => panic!("not a script: {other:?}"),
    }
}

fn path(arena: &InstanceArena, root: InstanceId, path: &str) -> Option<InstanceId> {
    let mut at = root;
    for name in path.split('/') {
        at = arena.find_first_child(at, name, false)?;
    }
    Some(at)
}

#[test]
fn fresh_document_saves_no_core_scripts() {
    let document = StudioDocument::blank();
    let arena = document.arena();
    let root = document.root();
    let topbar = path(arena, root, "EngineUI/CoreScripts/TopbarController").expect("installed");
    assert!(
        path(
            arena,
            root,
            "EngineUI/CoreScripts/TopbarController/TopbarView"
        )
        .is_some()
    );
    assert!(path(arena, root, "EngineUI/CoreScripts/GameUI/Controls").is_some());
    assert!(path(arena, root, "EngineUI/AstGui/StarterScript").is_some());
    assert!(
        !document.is_dirty(),
        "installing the defaults is not an edit"
    );
    let default = defaults()
        .into_iter()
        .find(|row| row.name == "TopbarController")
        .unwrap();
    assert_eq!(source_of(arena, topbar), default.source);

    let bytes = document.to_astx_authored().unwrap();
    let reloaded = load_astx(&bytes).unwrap();
    let reloaded_root = reloaded
        .iter()
        .find(|node| node.parent.is_none())
        .unwrap()
        .id;
    assert!(
        path(&reloaded, reloaded_root, "EngineUI").is_none(),
        "an untouched interface was written to the file"
    );
}

#[test]
fn edited_core_script_saved_and_reopened() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let topbar = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    document
        .set_script_property(
            topbar,
            crate::ScriptProperty::Source("return 'mine'".into()),
        )
        .unwrap();

    let bytes = document.to_astx_authored().unwrap();
    let stored = load_astx(&bytes).unwrap();
    let stored_root = stored.iter().find(|node| node.parent.is_none()).unwrap().id;
    for default in [
        "EngineUI/CoreScripts/GameUI",
        "EngineUI/CoreScripts/ChatController",
        "EngineUI/CoreScripts/TopbarController/TopbarView",
        "EngineUI/AstGui",
    ] {
        assert!(path(&stored, stored_root, default).is_none(), "{default}");
    }

    let mut reopened = StudioDocument::from_astx(&bytes).unwrap();
    reopened.install_core_scripts();
    let reopened_arena = reopened.arena();
    let reopened_root = reopened.root();
    let mine = path(
        reopened_arena,
        reopened_root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    assert_eq!(source_of(reopened_arena, mine), "return 'mine'");
    assert!(
        path(
            reopened_arena,
            reopened_root,
            "EngineUI/CoreScripts/ChatController"
        )
        .is_some()
    );
    assert!(
        path(
            reopened_arena,
            reopened_root,
            "EngineUI/CoreScripts/TopbarController/TopbarView"
        )
        .is_some()
    );
}

#[test]
fn changed_child_preserves_parent_and_siblings() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let view = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/GameMenuController/MenuView",
    )
    .unwrap();
    document
        .set_script_property(view, crate::ScriptProperty::Source("-- mine".into()))
        .unwrap();
    let excluded = pruned(document.arena(), root);
    let bytes = save_astx_excluding(document.arena(), &excluded).unwrap();
    let mut arena = load_astx(&bytes).unwrap();
    let reopened_root = arena.iter().find(|node| node.parent.is_none()).unwrap().id;
    assert!(
        path(
            &arena,
            reopened_root,
            "EngineUI/CoreScripts/GameMenuController/MenuCatalog"
        )
        .is_none()
    );
    install(&mut arena, reopened_root);
    let controller = path(
        &arena,
        reopened_root,
        "EngineUI/CoreScripts/GameMenuController",
    )
    .unwrap();
    let controllers = arena
        .children(path(&arena, reopened_root, "EngineUI/CoreScripts").unwrap())
        .into_iter()
        .filter(|id| arena.get(*id).unwrap().name == "GameMenuController")
        .count();
    assert_eq!(controllers, 1);
    assert!(
        arena
            .find_first_child(controller, "MenuCatalog", false)
            .is_some()
    );
    assert_eq!(
        source_of(
            &arena,
            arena
                .find_first_child(controller, "MenuView", false)
                .unwrap()
        ),
        "-- mine"
    );
}

#[test]
fn history_shares_core_script_sources() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let whole = document.to_astx().unwrap().len();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let folder = document
        .insert_instance(ClassId::Folder, Some(world_root))
        .unwrap();
    let history = document.history_bytes();
    assert!(
        history * 8 < whole,
        "{history} bytes of history for a {whole}-byte document"
    );
    let topbar = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    let default = defaults()
        .into_iter()
        .find(|row| row.name == "TopbarController")
        .unwrap()
        .source;
    assert_eq!(source_of(document.arena(), topbar), default);
    document.rename(folder, "Renamed").unwrap();
    document.undo().unwrap();
    assert_eq!(document.arena().get(folder).unwrap().name, "Folder");
    assert_eq!(source_of(document.arena(), topbar), default);
    assert!(!source_of(document.arena(), topbar).starts_with("--!asterune"));
    document
        .set_script_property(topbar, crate::ScriptProperty::Source(String::new()))
        .unwrap();
    document.rename(folder, "Again").unwrap();
    document.undo().unwrap();
    assert_eq!(source_of(document.arena(), topbar), "");
}

#[test]
fn deleted_default_persists_across_reopen() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let chat = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/ChatController",
    )
    .unwrap();
    document.delete([chat]).unwrap();

    let recorded = overlay(document.arena(), root);
    assert_eq!(
        recorded.deleted,
        vec!["@asterune/core/CoreScripts/ChatController".to_owned()]
    );
    assert_eq!(recorded.baseline, core_scripts::baseline());
    assert_eq!(
        document
            .deleted_core_defaults()
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec!["EngineUI/CoreScripts/ChatController".to_owned()]
    );

    let excluded = pruned(document.arena(), root);
    let bytes = save_astx_excluding(document.arena(), &excluded).unwrap();
    let mut arena = load_astx(&bytes).unwrap();
    let reopened = arena.iter().find(|node| node.parent.is_none()).unwrap().id;
    assert!(
        path(&arena, reopened, "EngineUI")
            .is_some_and(|engine_ui| arena.attribute(engine_ui, OVERLAY_ATTRIBUTE).is_some())
    );
    install(&mut arena, reopened);
    assert!(
        path(&arena, reopened, "EngineUI/CoreScripts/ChatController").is_none(),
        "a deleted default came back on reopen"
    );
    assert!(path(&arena, reopened, "EngineUI/CoreScripts/TopbarController").is_some());

    let deleted = overlay(&arena, reopened).deleted_set();
    assert!(
        !defaults_except(&deleted)
            .iter()
            .any(|row| row.id == "@asterune/core/CoreScripts/ChatController")
    );

    let mut document = StudioDocument::from_astx(&bytes).unwrap();
    document.install_core_scripts();
    let root = document.root();
    assert_eq!(document.deleted_core_defaults().len(), 1);
    let restored = document
        .restore_core_default("@asterune/core/CoreScripts/ChatController")
        .unwrap();
    let row = defaults()
        .into_iter()
        .find(|row| row.id == "@asterune/core/CoreScripts/ChatController")
        .unwrap();
    assert_eq!(source_of(document.arena(), restored), row.source);
    assert!(document.deleted_core_defaults().is_empty());
    assert!(overlay(document.arena(), root).is_empty());
    assert!(
        engine_ui(document.arena(), root)
            .and_then(|engine_ui| document.arena().attribute(engine_ui, OVERLAY_ATTRIBUTE))
            .is_none()
    );
    assert_eq!(
        pruned(document.arena(), root).len(),
        1,
        "the whole service is default again"
    );
}

#[test]
fn nested_module_with_default_name_not_adopted() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let under = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/ChatController",
    )
    .unwrap();
    let mine = document
        .insert_instance(ClassId::ModuleScript, Some(under))
        .unwrap();
    document.rename(mine, "TopbarController").unwrap();
    document
        .set_script_property(mine, crate::ScriptProperty::Source("-- mine".into()))
        .unwrap();

    let placement = place(document.arena(), root).unwrap();
    let real = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    assert_eq!(
        placement
            .found
            .get("@asterune/core/CoreScripts/TopbarController")
            .copied(),
        Some(real)
    );
    assert!(
        placement.row_of(mine).is_none(),
        "somebody else's module stands for a default"
    );
    assert!(document.core_default_status(mine).is_none());
    let excluded = pruned(document.arena(), root);
    assert!(!excluded.contains(&mine));
    let bytes = save_astx_excluding(document.arena(), &excluded).unwrap();
    let mut arena = load_astx(&bytes).unwrap();
    let reopened = arena.iter().find(|node| node.parent.is_none()).unwrap().id;
    install(&mut arena, reopened);
    let kept = path(
        &arena,
        reopened,
        "EngineUI/CoreScripts/ChatController/TopbarController",
    )
    .unwrap();
    assert_eq!(source_of(&arena, kept), "-- mine");
    assert_eq!(
        source_of(
            &arena,
            path(&arena, reopened, "EngineUI/CoreScripts/TopbarController").unwrap()
        ),
        defaults()
            .into_iter()
            .find(|row| row.name == "TopbarController")
            .unwrap()
            .source
    );
    assert!(overlay(&arena, reopened).is_empty());
}

#[test]
fn root_property_prevents_pruning() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let engine_ui = engine_ui(document.arena(), root).unwrap();
    let core_scripts = path(document.arena(), root, "EngineUI/CoreScripts").unwrap();
    assert_eq!(
        pruned(document.arena(), root),
        vec![engine_ui],
        "an untouched tree is one exclusion"
    );

    document.set_archivable(engine_ui, false).unwrap();
    let excluded = pruned(document.arena(), root);
    assert!(
        !excluded.contains(&engine_ui),
        "Archivable on EngineUI was pruned away"
    );
    document.set_archivable(engine_ui, true).unwrap();

    document
        .add_attribute(engine_ui, "Mine", Variant::Bool(true))
        .unwrap();
    let excluded = pruned(document.arena(), root);
    assert!(!excluded.contains(&engine_ui));
    let bytes = save_astx_excluding(document.arena(), &excluded).unwrap();
    let arena = load_astx(&bytes).unwrap();
    let reopened = arena.iter().find(|node| node.parent.is_none()).unwrap().id;
    let kept = path(&arena, reopened, "EngineUI").expect("EngineUI left the file");
    assert!(arena.attribute(kept, "Mine").is_some());
    document.remove_attribute(engine_ui, "Mine").unwrap();

    document.set_archivable(core_scripts, false).unwrap();
    let excluded = pruned(document.arena(), root);
    assert!(!excluded.contains(&core_scripts) && !excluded.contains(&engine_ui));
    document.set_archivable(core_scripts, true).unwrap();
    assert_eq!(
        pruned(document.arena(), root),
        vec![engine_ui],
        "put back, it is default again"
    );
}

#[test]
fn changed_default_tracks_base_and_resets() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let topbar = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    let row = defaults()
        .into_iter()
        .find(|row| row.name == "TopbarController")
        .unwrap();
    document
        .set_script_property(
            topbar,
            crate::ScriptProperty::Source("return 'mine'".into()),
        )
        .unwrap();

    let record = overlay(document.arena(), root)
        .overrides
        .get(row.id)
        .cloned()
        .expect("recorded");
    assert_eq!(record.base_source, row.source);
    assert_eq!(record.base_hash, core_scripts::source_hash(row.source));
    let status = document.core_default_status(topbar).unwrap();
    assert!(status.changed);
    assert!(
        !status.base_is_older,
        "the fork is this engine's own default"
    );

    let diff = document.core_default_diff(topbar).unwrap();
    assert_eq!(diff.base, row.source);
    assert_eq!(diff.current_default, row.source);
    assert_eq!(diff.current, "return 'mine'");

    let excluded = pruned(document.arena(), root);
    let bytes = save_astx_excluding(document.arena(), &excluded).unwrap();
    let mut document = StudioDocument::from_astx(&bytes).unwrap();
    document.install_core_scripts();
    let root = document.root();
    let topbar = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    assert_eq!(source_of(document.arena(), topbar), "return 'mine'");
    assert_eq!(
        overlay(document.arena(), root)
            .overrides
            .get(row.id)
            .unwrap()
            .base_source,
        row.source
    );

    let older = {
        let mut overlay = overlay(document.arena(), root);
        overlay.overrides.insert(
            row.id.to_owned(),
            CoreOverride {
                base_hash: "sha256:old".into(),
                base_source: "-- older\n".into(),
            },
        );
        overlay
    };
    write_overlay(&mut document, &older);
    assert!(document.core_default_status(topbar).unwrap().base_is_older);
    assert_eq!(
        document.core_default_diff(topbar).unwrap().base,
        "-- older\n"
    );

    document.reset_core_default(topbar).unwrap();
    assert_eq!(source_of(document.arena(), topbar), row.source);
    assert!(
        overlay(document.arena(), root).is_empty(),
        "{:?}",
        overlay(document.arena(), root)
    );
    assert_eq!(
        pruned(document.arena(), root).len(),
        1,
        "the whole service is default again"
    );
}

fn write_overlay(document: &mut StudioDocument, overlay: impl OverlayJson) {
    let root = document.root();
    let json = overlay.json();
    let engine_ui = engine_ui(document.arena(), root).unwrap();
    document
        .set_attribute(engine_ui, OVERLAY_ATTRIBUTE, Variant::String(json))
        .unwrap();
}

trait OverlayJson {
    fn json(self) -> String;
}
impl OverlayJson for &CoreOverlay {
    fn json(self) -> String {
        self.to_json()
    }
}
impl OverlayJson for String {
    fn json(self) -> String {
        self
    }
}

#[test]
fn reset_default_restores_state() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let topbar = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    let row = defaults()
        .into_iter()
        .find(|row| row.name == "TopbarController")
        .unwrap();

    document
        .set_script_property(
            topbar,
            crate::ScriptProperty::Source("return 'mine'".into()),
        )
        .unwrap();
    document
        .edit("hang things on it", |arena| {
            arena.set_attribute(topbar, "Mine", Variant::Bool(true))?;
            arena.add_tag(topbar, "mine")?;
            arena.get_mut(topbar).unwrap().archivable = false;
            Ok(())
        })
        .unwrap();
    assert!(!matches_default(document.arena(), topbar, &row));

    document.reset_core_default(topbar).unwrap();
    let arena = document.arena();
    assert_eq!(source_of(arena, topbar), row.source);
    assert!(
        arena.get(topbar).unwrap().attributes.is_empty(),
        "an attribute survived the reset"
    );
    assert!(
        arena.get(topbar).unwrap().tags.is_empty(),
        "a tag survived the reset"
    );
    assert!(
        arena.get(topbar).unwrap().archivable,
        "Archivable survived the reset"
    );
    assert!(
        matches_default(arena, topbar, &row),
        "the reset left it an override"
    );
    assert!(overlay(arena, root).is_empty());
    assert_eq!(
        pruned(arena, root).len(),
        1,
        "the whole service is default again"
    );
    assert!(arena.tagged("mine").is_empty());
}

#[test]
fn newer_overlay_preserved() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let topbar = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/TopbarController",
    )
    .unwrap();
    document.delete([topbar]).unwrap();
    let recorded = overlay(document.arena(), root);
    assert!(
        recorded
            .deleted
            .contains(&"@asterune/core/CoreScripts/TopbarController".to_owned())
    );
    let future = recorded
        .to_json()
        .replace("\"schemaVersion\":1", "\"schemaVersion\":97");
    write_overlay(&mut document, future.clone());

    let excluded = pruned(document.arena(), root);
    let bytes = save_astx_excluding(document.arena(), &excluded).unwrap();
    let mut document = StudioDocument::from_astx(&bytes).unwrap();
    document.install_core_scripts();
    let root = document.root();

    assert!(
        path(
            document.arena(),
            root,
            "EngineUI/CoreScripts/TopbarController"
        )
        .is_none(),
        "a default this Studio could not read the record for came back"
    );
    let value = |document: &StudioDocument| -> String {
        let engine_ui = engine_ui(document.arena(), root).unwrap();
        match document.arena().attribute(engine_ui, OVERLAY_ATTRIBUTE) {
            Some(Variant::String(json)) => json.clone(),
            other => panic!("not a string attribute: {other:?}"),
        }
    };
    assert_eq!(value(&document), future);
    let world_root = document.arena().children(root).into_iter().next().unwrap();
    let _ = document.insert_instance(ClassId::Folder, Some(world_root));
    assert_eq!(
        value(&document),
        future,
        "an older Studio rewrote a record it cannot read"
    );

    let chat = path(
        document.arena(),
        root,
        "EngineUI/CoreScripts/ChatController",
    );
    if let Some(chat) = chat {
        let error = document.reset_core_default(chat).unwrap_err().to_string();
        assert!(error.contains("newer Asterune Studio"), "{error}");
    }
    let error = document
        .restore_core_default("@asterune/core/CoreScripts/TopbarController")
        .unwrap_err()
        .to_string();
    assert!(error.contains("newer Asterune Studio"), "{error}");
}

#[test]
fn user_module_preserves_core_scripts_folder() {
    let mut document = StudioDocument::blank();
    let root = document.root();
    let folder = path(document.arena(), root, "EngineUI/CoreScripts").unwrap();
    let mine = document
        .insert_instance(ClassId::ModuleScript, Some(folder))
        .unwrap();
    let excluded = pruned(document.arena(), root);
    assert!(!excluded.contains(&folder));
    assert!(!excluded.contains(&mine));
    assert!(tracked(document.arena(), root).contains(&mine));
}
