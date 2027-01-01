use std::cell::RefCell;
use std::rc::Rc;

use asterune_engine::HostBridge;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::{Payload, api};
use serde_json::{Value, json};

use crate::dialog::Dialog;
use crate::i18n::tr;
use crate::{OpenScenes, SceneLoad, StudioProject};

mod animation;
mod animation_contract;
mod animgraph;
mod animgraph_contract;
mod assets;
mod assets_contract;
mod attributes;
mod bakes;
mod code;
mod code_contract;
mod collaborate;
mod collaborate_agents;
mod collaborate_branch;
mod collaborate_history;
mod collaborate_presence;
mod collaborate_social;
mod collaborate_test;
mod collaborate_text;
mod components;
mod curves;
mod debugger;
mod devices;
mod devices_contract;
mod disk_looks;
mod document;
mod document_contract;
mod entities;
mod export;
mod export_contract;
mod file_steps;
mod foliage;
mod foliage_contract;
mod fracture;
mod game_settings;
mod geometry;
pub(crate) mod headless_bake;
mod home;
mod i18n;
mod i18n_contract;
mod image_view;
mod import;
mod import_contract;
mod language;
mod language_contract;
mod lighting;
mod lightmaps;
mod lineage;
mod live;
mod live_contract;
mod mcp;
mod native_debug;
mod output_contract;
mod package_sheets;
mod packages;
mod packages_contract;
mod playtest;
mod playtest_contract;
pub(crate) mod plugin_testing;
mod plugins;
mod plugins_contract;
mod profiler;
mod project;
mod project_contract;
mod properties;
pub(crate) mod reference_check;
mod reference_pick;
mod references;
mod rendering;
mod rig;
mod rows;
mod scene_edits;
mod scene_previews;
mod scenes;
mod search;
mod session;
mod settings;
mod settings_contract;
mod splash;
mod studio_events_contract;
pub(crate) mod subject;
mod tasks;
mod texture_graph;
mod uvs;
mod workspace;

static DOMAINS: [&asterune_luau_contract::Domain<StudioHost, asterune_game_core::HostFailure>; 46] = [
    &studio_events_contract::STUDIO_EVENTS,
    &animation_contract::ANIMATION,
    &animgraph_contract::ANIM_GRAPH,
    &tasks::TASKS,
    &terrain_contract::TERRAIN,
    &foliage_contract::FOLIAGE,
    &selection::SELECTION,
    &lighting::LIGHTING,
    &geometry::GEOMETRY,
    &image_view::IMAGE_VIEW,
    &texture_graph::TEXTURE_GRAPH,
    &bakes::BAKES,
    &lineage::LINEAGE,
    &curves::CURVES,
    &uvs::UVS,
    &workspace::WORKSPACE,
    &agents::AGENTS,
    &home::PROJECT_MENU,
    &session::SESSION,
    &splash::SPLASH,
    &profiler::PROFILER,
    &debugger::DEBUGGER,
    &document_contract::DOCUMENT,
    &rig::RIG,
    &live_contract::LIVE,
    &playtest_contract::PLAYTEST,
    &output_contract::OUTPUT,
    &import_contract::IMPORT,
    &export_contract::EXPORT,
    &devices_contract::DEVICES,
    &code_contract::CODE,
    &language_contract::LANGUAGE,
    &assets_contract::ASSETS,
    &project_contract::PROJECT,
    &i18n_contract::I18N,
    &settings_contract::SETTINGS,
    &plugins_contract::PLUGINS,
    &packages_contract::PACKAGES,
    &crate::updates_contract::STUDIO_UPDATES,
    &crate::collaborate_contract::STUDIO_COLLABORATE,
    &collaborate_text::COLLABORATE_TEXT,
    &collaborate_presence::COLLABORATE_PRESENCE,
    &collaborate_social::COLLABORATE_SOCIAL,
    &collaborate_history::COLLABORATE_HISTORY,
    &collaborate_test::COLLABORATE_TEST,
    &collaborate_branch::COLLABORATE_BRANCH,
];

#[cfg(test)]
pub(crate) fn studio_events_contract() -> (&'static str, String) {
    (
        studio_events_contract::STUDIO_EVENTS.name,
        asterune_luau_contract::generate(&studio_events_contract::STUDIO_EVENTS),
    )
}

#[cfg(test)]
pub(crate) fn plugins_contract() -> (&'static str, String) {
    (
        plugins_contract::PLUGINS.name,
        asterune_luau_contract::generate(&plugins_contract::PLUGINS),
    )
}

#[cfg(test)]
pub(crate) fn packages_contract() -> (&'static str, String) {
    (
        packages_contract::PACKAGES.name,
        asterune_luau_contract::generate(&packages_contract::PACKAGES),
    )
}

#[cfg(test)]
pub(crate) fn output_contract() -> (&'static str, String) {
    (
        output_contract::OUTPUT.name,
        asterune_luau_contract::generate(&output_contract::OUTPUT),
    )
}

#[cfg(test)]
pub(crate) fn animation_contract() -> (&'static str, String) {
    (
        animation_contract::ANIMATION.name,
        asterune_luau_contract::generate(&animation_contract::ANIMATION),
    )
}

#[cfg(test)]
pub(crate) fn animgraph_contract() -> (&'static str, String) {
    (
        animgraph_contract::ANIM_GRAPH.name,
        asterune_luau_contract::generate(&animgraph_contract::ANIM_GRAPH),
    )
}

#[cfg(test)]
pub(crate) fn tasks_contract() -> (&'static str, String) {
    (
        tasks::TASKS.name,
        asterune_luau_contract::generate(&tasks::TASKS),
    )
}

#[cfg(test)]
pub(crate) fn settings_contract() -> (&'static str, String) {
    (
        settings_contract::SETTINGS.name,
        asterune_luau_contract::generate(&settings_contract::SETTINGS),
    )
}

#[cfg(test)]
pub(crate) fn collaborate_presence_contract() -> (&'static str, String) {
    (
        collaborate_presence::COLLABORATE_PRESENCE.name,
        asterune_luau_contract::generate(&collaborate_presence::COLLABORATE_PRESENCE),
    )
}

#[cfg(test)]
pub(crate) fn collaborate_history_contract() -> (&'static str, String) {
    (
        collaborate_history::COLLABORATE_HISTORY.name,
        asterune_luau_contract::generate(&collaborate_history::COLLABORATE_HISTORY),
    )
}

#[cfg(test)]
pub(crate) fn collaborate_test_contract() -> (&'static str, String) {
    (
        collaborate_test::COLLABORATE_TEST.name,
        asterune_luau_contract::generate(&collaborate_test::COLLABORATE_TEST),
    )
}

#[cfg(test)]
#[cfg(test)]
pub(crate) fn collaborate_branch_contract() -> (&'static str, String) {
    (
        collaborate_branch::COLLABORATE_BRANCH.name,
        asterune_luau_contract::generate(&collaborate_branch::COLLABORATE_BRANCH),
    )
}

#[cfg(test)]
#[cfg(test)]
pub(crate) fn collaborate_social_contract() -> (&'static str, String) {
    (
        collaborate_social::COLLABORATE_SOCIAL.name,
        asterune_luau_contract::generate(&collaborate_social::COLLABORATE_SOCIAL),
    )
}

#[cfg(test)]
pub(crate) fn collaborate_text_contract() -> (&'static str, String) {
    (
        collaborate_text::COLLABORATE_TEXT.name,
        asterune_luau_contract::generate(&collaborate_text::COLLABORATE_TEXT),
    )
}

#[cfg(test)]
pub(crate) fn i18n_contract() -> (&'static str, String) {
    (
        i18n_contract::I18N.name,
        asterune_luau_contract::generate(&i18n_contract::I18N),
    )
}

#[cfg(test)]
pub(crate) fn project_contract() -> (&'static str, String) {
    (
        project_contract::PROJECT.name,
        asterune_luau_contract::generate(&project_contract::PROJECT),
    )
}

#[cfg(test)]
pub(crate) fn assets_contract() -> (&'static str, String) {
    (
        assets_contract::ASSETS.name,
        asterune_luau_contract::generate(&assets_contract::ASSETS),
    )
}

#[cfg(test)]
pub(crate) fn language_contract() -> (&'static str, String) {
    (
        language_contract::LANGUAGE.name,
        asterune_luau_contract::generate(&language_contract::LANGUAGE),
    )
}

#[cfg(test)]
pub(crate) fn code_contract() -> (&'static str, String) {
    (
        code_contract::CODE.name,
        asterune_luau_contract::generate(&code_contract::CODE),
    )
}

#[cfg(test)]
pub(crate) fn devices_contract() -> (&'static str, String) {
    (
        devices_contract::DEVICES.name,
        asterune_luau_contract::generate(&devices_contract::DEVICES),
    )
}

#[cfg(test)]
pub(crate) fn export_contract() -> (&'static str, String) {
    (
        export_contract::EXPORT.name,
        asterune_luau_contract::generate(&export_contract::EXPORT),
    )
}

#[cfg(test)]
pub(crate) fn import_contract() -> (&'static str, String) {
    (
        import_contract::IMPORT.name,
        asterune_luau_contract::generate(&import_contract::IMPORT),
    )
}

#[cfg(test)]
pub(crate) fn playtest_contract() -> (&'static str, String) {
    (
        playtest_contract::PLAYTEST.name,
        asterune_luau_contract::generate(&playtest_contract::PLAYTEST),
    )
}

#[cfg(test)]
pub(crate) fn live_contract() -> (&'static str, String) {
    (
        live_contract::LIVE.name,
        asterune_luau_contract::generate(&live_contract::LIVE),
    )
}

#[cfg(test)]
pub(crate) fn rig_contract() -> (&'static str, String) {
    (rig::RIG.name, asterune_luau_contract::generate(&rig::RIG))
}

#[cfg(test)]
pub(crate) fn document_contract() -> (&'static str, String) {
    (
        document_contract::DOCUMENT.name,
        asterune_luau_contract::generate(&document_contract::DOCUMENT),
    )
}

#[cfg(test)]
pub(crate) fn debugger_contract() -> (&'static str, String) {
    (
        debugger::DEBUGGER.name,
        asterune_luau_contract::generate(&debugger::DEBUGGER),
    )
}

#[cfg(test)]
pub(crate) fn profiler_contract() -> (&'static str, String) {
    (
        profiler::PROFILER.name,
        asterune_luau_contract::generate(&profiler::PROFILER),
    )
}

#[cfg(test)]
pub(crate) fn splash_contract() -> (&'static str, String) {
    (
        splash::SPLASH.name,
        asterune_luau_contract::generate(&splash::SPLASH),
    )
}

#[cfg(test)]
pub(crate) fn viewport_contract() -> (&'static str, String) {
    asterune_engine::shell::viewport_client()
}

#[cfg(test)]
pub(crate) fn desktop_contract() -> (&'static str, String) {
    (
        asterune_engine::shell::DESKTOP.name,
        asterune_luau_contract::generate(&asterune_engine::shell::DESKTOP),
    )
}

#[cfg(test)]
pub(crate) fn window_contract() -> (&'static str, String) {
    (
        asterune_engine::shell::WINDOW.name,
        asterune_luau_contract::generate(&asterune_engine::shell::WINDOW),
    )
}

#[cfg(test)]
pub(crate) fn session_contract() -> (&'static str, String) {
    (
        session::SESSION.name,
        asterune_luau_contract::generate(&session::SESSION),
    )
}

#[cfg(test)]
pub(crate) fn project_menu_contract() -> (&'static str, String) {
    (
        home::PROJECT_MENU.name,
        asterune_luau_contract::generate(&home::PROJECT_MENU),
    )
}

#[cfg(test)]
pub(crate) fn agents_contract() -> (&'static str, String) {
    (
        agents::AGENTS.name,
        asterune_luau_contract::generate(&agents::AGENTS),
    )
}

#[cfg(test)]
pub(crate) fn workspace_contract() -> (&'static str, String) {
    (
        workspace::WORKSPACE.name,
        asterune_luau_contract::generate(&workspace::WORKSPACE),
    )
}

#[cfg(test)]
pub(crate) fn uvs_contract() -> (&'static str, String) {
    (uvs::UVS.name, asterune_luau_contract::generate(&uvs::UVS))
}

#[cfg(test)]
pub(crate) fn curves_contract() -> (&'static str, String) {
    (
        curves::CURVES.name,
        asterune_luau_contract::generate(&curves::CURVES),
    )
}

#[cfg(test)]
pub(crate) fn lineage_contract() -> (&'static str, String) {
    (
        lineage::LINEAGE.name,
        asterune_luau_contract::generate(&lineage::LINEAGE),
    )
}

#[cfg(test)]
pub(crate) fn bakes_contract() -> (&'static str, String) {
    (
        bakes::BAKES.name,
        asterune_luau_contract::generate(&bakes::BAKES),
    )
}

#[cfg(test)]
pub(crate) fn texture_graph_contract() -> (&'static str, String) {
    (
        texture_graph::TEXTURE_GRAPH.name,
        asterune_luau_contract::generate(&texture_graph::TEXTURE_GRAPH),
    )
}

#[cfg(test)]
pub(crate) fn image_view_contract() -> (&'static str, String) {
    (
        image_view::IMAGE_VIEW.name,
        asterune_luau_contract::generate(&image_view::IMAGE_VIEW),
    )
}

#[cfg(test)]
pub(crate) fn geometry_contract() -> (&'static str, String) {
    (
        geometry::GEOMETRY.name,
        asterune_luau_contract::generate(&geometry::GEOMETRY),
    )
}

#[cfg(test)]
pub(crate) fn lighting_contract() -> (&'static str, String) {
    (
        lighting::LIGHTING.name,
        asterune_luau_contract::generate(&lighting::LIGHTING),
    )
}

#[cfg(test)]
pub(crate) fn selection_contract() -> (&'static str, String) {
    (
        selection::SELECTION.name,
        asterune_luau_contract::generate(&selection::SELECTION),
    )
}
mod agents;
mod selection;
mod terrain;
mod terrain_contract;
mod terrain_features;
#[cfg(test)]
pub(crate) fn terrain_contract() -> (&'static str, String) {
    let domain = &terrain_contract::TERRAIN;
    (domain.name, asterune_luau_contract::generate(domain))
}

#[cfg(test)]
pub(crate) fn foliage_contract() -> (&'static str, String) {
    let domain = &foliage_contract::FOLIAGE;
    (domain.name, asterune_luau_contract::generate(domain))
}

mod tests_view;
pub(crate) mod used_by;
mod viewport;

use asterune_engine::shell::ShellConfig;
use asterune_engine::splash::Splash;
use asterune_engine::{player, player_settings, shell, xr};
use asterune_game_core::instance::ecs::DefinitionStatus;
use asterune_game_core::instance::{InstanceArena, InstanceNode};
use asterune_game_core::reflection::ReflectionRegistry;
use asterune_game_core::system_phase;
use asterune_game_core::system_phase::INERT_SYSTEM;
pub(crate) use export::reveal;
use properties::groups as properties_for;

use crate::devices::DeviceHub;
use crate::home::thumbnails::Thumbnails;
use crate::mcp::{BridgeConfig, clients};
use crate::playtest::PlaySupervisor;
use crate::project::{APPLICATION_FILE, application};
use crate::session::lock::ProjectLock;
use crate::studio_assets::STUDIO_MAIN;
use crate::{core_scripts, insert};

struct ExplorerMetadata {
    revision: (u64, u64, u64),
    shared: std::collections::BTreeSet<InstanceId>,
    broken: std::collections::BTreeSet<InstanceId>,
}

pub struct StudioHost {
    explorer_metadata: RefCell<Option<ExplorerMetadata>>,
    users_index: RefCell<Option<used_by::UsersIndex>>,
    explorer_tree: RefCell<Option<(String, Vec<TreeRow>)>>,
    packages_tree: RefCell<packages::TreeCache>,
    package_sheets: RefCell<package_sheets::Sheets>,
    explorer_facts: RefCell<(
        (u64, u64, usize),
        std::collections::HashMap<InstanceId, RowFacts>,
    )>,
    scene_uses: RefCell<Option<(u64, std::rc::Rc<scene_edits::SceneUses>)>>,
    scene_files: RefCell<asterune_game_core::layout::SceneDependencies>,
    disk_looks: disk_looks::DiskLooks,
    problem_scenes: RefCell<
        Option<(
            language::ProblemScenesKey,
            std::rc::Rc<language::ProblemScenes>,
        )>,
    >,
    in_context: std::cell::Cell<Option<(InstanceId, u64)>>,
    beside_saved: RefCell<std::collections::HashMap<u64, u64>>,
    beside_seen: RefCell<Option<((u64, u64), std::rc::Rc<Vec<(InstanceId, String, bool)>>)>>,
    live_tree_sent: RefCell<Option<(String, Vec<TreeRow>)>>,
    search_index: RefCell<search::SentIndex>,
    agent: mcp::AgentLink,
    script_errors: RefCell<std::collections::HashMap<u64, Option<String>>>,
    animation: animation::Session,
    animgraph: RefCell<animgraph::GraphSession>,
    rig_session: RefCell<rig::RigSession>,
    project: RefCell<StudioProject>,
    parked: RefCell<OpenScenes>,
    loading: RefCell<Option<SceneLoad>>,
    plugin_tasks: RefCell<std::collections::HashMap<u64, crate::tasks::TaskId>>,
    loading_task: std::cell::Cell<Option<crate::tasks::TaskId>>,
    loading_told: RefCell<Option<Value>>,
    events: RefCell<Vec<Value>>,
    playtest: RefCell<PlaySupervisor>,
    scene: viewport::SceneState,
    classes: RefCell<Option<Vec<crate::CreatableClass>>>,
    project_chooser: RefCell<Option<Dialog<std::path::PathBuf>>>,
    thumbnails: RefCell<Thumbnails>,
    images: image_view::ImageLibrary,
    uvs_described: uvs::Described,
    workspaces: workspace::Workspaces,
    texgraphs: texture_graph::GraphState,
    bakes: bakes::BakeState,
    lineage: lineage::LineageState,
    thumbnail_shot: RefCell<Option<home::ThumbnailShot>>,
    scene_pictures: home::ScenePictures,
    scene_previews: scene_previews::ScenePreviews,
    profiler: profiler::ProfilerState,
    icon_chooser: RefCell<Option<Dialog<std::path::PathBuf>>>,
    references: reference_pick::ReferenceState,
    language: RefCell<language::Language>,
    debug: RefCell<debugger::DebugHost>,
    devices: RefCell<DeviceHub>,
    plugins: RefCell<plugins::PluginHost>,
    session: RefCell<session::SessionState>,
    splash: RefCell<splash::SplashHold>,
    terrain: terrain::TerrainState,
    picked_entity: RefCell<Option<Value>>,
    foliage_counts: RefCell<foliage::CountCache>,
    export: export::ExportState,
    assets: assets::AssetsState,
    model_import: import::ImportState,
    lighting: lighting::LightingState,
    tasks: RefCell<crate::tasks::TaskHub<StudioHost>>,
    task_owner_override: RefCell<Option<crate::tasks::Owner>>,
    code: RefCell<crate::code::CodeState>,
    collaborate: RefCell<collaborate::CollaborateWindowState>,
}

impl Drop for StudioHost {
    fn drop(&mut self) {
        // Unsaved work the interface never asked about (a panic unwinding
        // through here, a window closed by force) is kept for next time. A
        // second panic while writing it must not abort the first one's report.
        let closing = asterune_platform::time::Instant::now();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.keep_unsaved_on_exit();
        }));
        // Normal window shutdown must not leave the final toggle queued.
        crate::settings::flush();
        player_settings::flush();
        let elapsed = closing.elapsed();
        if elapsed > asterune_platform::time::Duration::from_millis(250) {
            tracing::warn!(
                "Saving recovery state and settings on close took {:.2} s",
                elapsed.as_secs_f64()
            );
        }
    }
}

impl StudioHost {
    pub fn new(project: StudioProject) -> Rc<Self> {
        let project_root = project.root().to_path_buf();
        if let Some(workers) = crate::settings::resolved()
            .get("tasks.workers")
            .and_then(Value::as_f64)
        {
            crate::tasks::configure_workers(workers.max(0.0) as usize);
        }
        let host = Rc::new(Self {
            explorer_metadata: RefCell::new(None),
            users_index: RefCell::new(None),
            explorer_tree: RefCell::new(None),
            packages_tree: RefCell::new(packages::TreeCache::default()),
            package_sheets: RefCell::new(package_sheets::Sheets::default()),
            explorer_facts: RefCell::new(((0, 0, 0), std::collections::HashMap::new())),
            scene_uses: RefCell::new(None),
            scene_files: RefCell::default(),
            disk_looks: Default::default(),
            problem_scenes: RefCell::new(None),
            in_context: std::cell::Cell::new(None),
            beside_saved: RefCell::default(),
            beside_seen: RefCell::default(),
            live_tree_sent: RefCell::new(None),
            search_index: RefCell::default(),
            agent: Default::default(),
            animation: animation::Session::default(),
            animgraph: RefCell::new(animgraph::GraphSession::default()),
            rig_session: RefCell::new(rig::RigSession::default()),
            project: RefCell::new(project),
            parked: RefCell::new(OpenScenes::default()),
            loading: RefCell::new(None),
            loading_task: std::cell::Cell::new(None),
            plugin_tasks: RefCell::default(),
            loading_told: RefCell::new(None),
            playtest: RefCell::new(PlaySupervisor::default()),
            events: RefCell::new(Vec::new()),
            scene: Default::default(),
            script_errors: RefCell::new(std::collections::HashMap::new()),
            classes: RefCell::new(None),
            project_chooser: RefCell::new(None),
            thumbnails: RefCell::new(Thumbnails::opened(project_root.as_path())),
            images: Default::default(),
            uvs_described: Default::default(),
            workspaces: Default::default(),
            texgraphs: Default::default(),
            bakes: Default::default(),
            lineage: Default::default(),
            thumbnail_shot: RefCell::new(None),
            scene_pictures: home::ScenePictures::default(),
            scene_previews: Default::default(),
            profiler: Default::default(),
            icon_chooser: RefCell::new(None),
            references: Default::default(),
            language: RefCell::new(language::Language::default()),
            debug: RefCell::new(debugger::DebugHost::default()),
            devices: RefCell::new(DeviceHub::default()),
            plugins: RefCell::new(plugins::PluginHost::default()),
            session: RefCell::new(session::SessionState::default()),
            splash: RefCell::new(splash::SplashHold::default()),
            terrain: terrain::TerrainState::default(),
            picked_entity: RefCell::new(None),
            foliage_counts: RefCell::default(),
            export: export::ExportState::default(),
            assets: assets::AssetsState::default(),
            model_import: import::ImportState::default(),
            lighting: Default::default(),
            tasks: RefCell::default(),
            task_owner_override: RefCell::default(),
            code: RefCell::default(),
            collaborate: RefCell::default(),
        });
        host.start_session();
        host.follow_asset_root();
        let pending = {
            let project = host.project.borrow();
            project
                .is_pending()
                .then(|| project.scene_key().map(str::to_owned))
                .flatten()
        };
        if let Some(key) = pending {
            host.begin_load(&key);
        }
        host.announce_document();
        host
    }

    pub fn viewport_rect(&self) -> Option<[f32; 4]> {
        *self.scene.viewport.borrow()
    }

    fn press_target(&self, payload: &Value, drilling: bool) -> Option<InstanceId> {
        let part = payload.uint("id");
        let target = payload.uint("target").or(part);
        let project = self.project.borrow();
        let locked = |id: Option<InstanceId>| id.is_some_and(|id| project.document().is_locked(id));
        if locked(part) || locked(target) {
            return None;
        }
        let picked = if drilling { part } else { target };
        let arena = project.document().arena();
        picked.map(|id| crate::document::scene::instance_of(arena, id).unwrap_or(id))
    }

    #[cfg(test)]
    pub(crate) fn push_output(&self, text: &str) {
        self.push(json!({ "kind": "output", "text": text }));
    }

    pub(crate) fn push_output_from(&self, text: &str, severity: &str, source: &str) {
        self.push(
            json!({ "kind": "output", "text": text, "severity": severity, "source": source }),
        );
    }

    #[cfg(test)]
    pub(crate) fn force_agent_activity(&self, activity: Option<Value>) {
        *self.agent.activity_forced.borrow_mut() =
            activity.map(|value| serde_json::from_value(value).expect("an agent activity"));
    }

    #[cfg(test)]
    pub(crate) fn force_playtest_running(&self, running: bool) {
        self.playtest.borrow_mut().pretend_running(running);
    }

    #[cfg(test)]
    pub(crate) fn force_devtools(&self, label: &str, state: Value) {
        self.playtest.borrow().pretend_devtools(label, state);
    }

    #[cfg(test)]
    pub(crate) fn force_profile(&self, label: &str, frames: u64) {
        let store = self.playtest.borrow().profiles();
        crate::profiler::fixture::populate(
            &mut store.lock().expect("the profile store"),
            label,
            frames,
        );
    }

    #[cfg(test)]
    pub(crate) fn force_playtest_schedule(&self, label: &str, schedule: serde_json::Value) {
        self.playtest.borrow().pretend_schedule(label, schedule);
    }

    #[cfg(test)]
    pub(crate) fn force_playtest_http(&self, label: &str, record: serde_json::Value) {
        self.playtest.borrow().pretend_http(label, record);
    }

    fn collect_playtest_output(&self) {
        for request in self.playtest.borrow().drain_requests() {
            if let Some(open) = request.get("openScript")
                && let (Some(chunk), Some(line)) = (open.text("chunk"), open.uint("line"))
            {
                self.push(json!({ "kind": "openSource", "chunk": chunk, "line": line }));
            }
        }
        let engine_lines = crate::settings::output_engine_lines();
        for line in self.playtest.borrow().drain_output() {
            if !line.level.shown_with(&engine_lines) {
                continue;
            }
            let text = match line.source.as_str() {
                "" | "Client" => line.text.clone(),
                process => format!("[{process}] {}", line.text),
            };
            self.push(json!({
                "kind": "output",
                "text": text,
                "severity": line.level.severity(),
                "source": if line.level.is_engine() { "Engine" } else { "Play" },
            }));
        }
        let ended = {
            let mut playtest = self.playtest.borrow_mut();
            playtest.is_running();
            playtest.take_ended()
        };
        if let Some(status) = ended {
            let (text, severity) = match status.code() {
                Some(0) => (tr!("shell.labels.playtest_ended"), "info"),
                Some(code) => (
                    tr!("shell.messages.playtest_exited_code_code", code = code),
                    "error",
                ),
                None => (tr!("shell.labels.playtest_terminated_signal"), "error"),
            };
            self.push(
                json!({ "kind": "output", "text": text, "severity": severity, "source": "Play" }),
            );
        }
    }

    fn collect_log_output(&self) {
        for record in crate::logging::output_lines() {
            if !record.target.starts_with("asterune") && record.level != tracing::Level::ERROR {
                continue;
            }
            self.push(json!({
                "kind": "output",
                "text": format!("{}: {}", record.area, record.text()),
                "severity": if record.level == tracing::Level::ERROR { "error" } else { "warning" },
                "source": "Studio",
            }));
        }
    }

    fn pose_drag(&self, payload: &Value) -> Option<Value> {
        let binding = self.animation.binding();
        binding.sequence?;
        binding.rig?;
        let property = payload.text("name")?;
        let (property, edits) = match property.split_once('/') {
            Some(("Transform", half @ ("Position" | "Rotation"))) => {
                let id = payload.uint("id")?;
                let value = payload.get("value")?;
                (
                    half,
                    vec![json!({
                        "id": id,
                        "value": [value.get("x")?, value.get("y")?, value.get("z")?],
                    })],
                )
            }
            _ => (property, payload.array("edits").cloned()?),
        };
        if !matches!(property, "Position" | "Rotation") {
            return None;
        }
        let mut moves: Vec<(InstanceId, Option<glam::Vec3>, Option<glam::Quat>)> = Vec::new();
        for edit in &edits {
            let id = edit.uint("id")?;
            if !self.animation.holds(id) {
                return None;
            }
            let value = edit.get("value")?.as_array()?;
            let mut axes = [0.0f32; 3];
            for (axis, slot) in value.iter().zip(axes.iter_mut()) {
                *slot = axis.as_f64()? as f32;
            }
            moves.push(if property == "Position" {
                (id, Some(glam::Vec3::from(axes)), None)
            } else {
                (
                    id,
                    None,
                    Some(glam::Quat::from_euler(
                        glam::EulerRot::XYZ,
                        axes[0].to_radians(),
                        axes[1].to_radians(),
                        axes[2].to_radians(),
                    )),
                )
            });
        }
        if moves.is_empty() {
            return None;
        }
        let transforms = {
            let project = self.project.borrow();
            animation::adjust(project.document(), &self.animation, &moves)
        };
        if transforms.is_empty() {
            return Some(json!({ "posed": false }));
        }
        self.push_transforms(transforms);
        Some(json!({ "posed": true }))
    }

    fn push_transforms(&self, transforms: Vec<asterune_game_core::DocumentTransform>) {
        let mut pending = self.scene.transforms.borrow_mut();
        for transform in transforms {
            pending.insert(transform.id, transform);
        }
    }

    fn push(&self, event: Value) {
        if event["kind"] == "scenesChanged" {
            self.scene_previews.changed(event["key"].as_str());
        }
        if event["kind"] == "output" {
            let sequence = self.agent.log_sequence.get() + 1;
            self.agent.log_sequence.set(sequence);
            let mut entry = event.clone();
            entry["sequence"] = json!(sequence);
            if let Some(text) = event.text("text") {
                let capped: String = text.chars().take(2048).collect();
                entry["textTruncated"] = json!(capped.len() < text.len());
                entry["text"] = json!(capped);
            }
            let mut logs = self.agent.console.borrow_mut();
            if logs.len() == 256 {
                logs.pop_front();
            }
            logs.push_back(entry);
        }
        self.events.borrow_mut().push(event);
    }

    fn announce_selection(&self) {
        let dirty = self.scene.dirty.get();
        self.announce_document_state();
        self.scene.dirty.set(dirty);
        if let Some(event) = self
            .events
            .borrow_mut()
            .iter_mut()
            .rev()
            .find(|event| event["kind"] == "document")
        {
            event["selectionOnly"] = json!(true);
        }
    }

    fn report_definitions(&self) {
        let messages = self
            .project
            .borrow_mut()
            .document_mut()
            .take_definition_messages();
        for message in messages {
            self.push(json!({
                "kind": "output",
                "text": message.text,
                "severity": if message.error { "error" } else { "warning" },
            }));
        }
    }

    fn row_error(&self, arena: &InstanceArena, node: &InstanceNode) -> Option<String> {
        use asterune_game_core::instance::{ClassId, InstanceComponent};
        if node.class == ClassId::ComponentDefinition {
            return match arena.definition_status(node.id) {
                Some(DefinitionStatus::Error(text)) => Some(text.clone()),
                _ => None,
            };
        }
        if node.class == ClassId::System && system_phase::system_place(arena, node.id).is_none() {
            return Some(INERT_SYSTEM.to_owned());
        }
        let InstanceComponent::Script(script) = &node.component else {
            return None;
        };
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            script.source.hash(&mut hasher);
            hasher.finish()
        };
        let mut cache = self.script_errors.borrow_mut();
        if let Some(found) = cache.get(&hash) {
            return found.clone();
        }
        if cache.len() >= 4096 {
            cache.clear();
        }
        let error = asterune_game_core::analyze_script_source(&script.source)
            .into_iter()
            .next()
            .map(|diagnostic| format!("line {}: {}", diagnostic.line + 1, diagnostic.message));
        cache.insert(hash, error.clone());
        error
    }

    fn refuse(&self, message: &str) -> String {
        self.push(json!({
            "kind": "output",
            "text": message,
            "severity": "error",
        }));
        message.to_owned()
    }

    pub(super) fn announce_document(&self) {
        self.explorer_metadata.borrow_mut().take();
        self.announce_document_state();
    }

    fn announce_document_state(&self) {
        self.synchronize_animation_sessions();
        self.report_definitions();
        {
            let project = self.project.borrow();
            if self.scene.sent.get() != Some(document_key(project.document())) {
                self.scene.dirty.set(true);
            }
        }
        let refusals = self.insert_refusals();
        let project = self.project.borrow();
        let document = project.document();
        let selection: Vec<u64> = document.selection().collect();
        if !selection.is_empty() {
            self.scene.code_selected.set(None);
        }
        let mut properties = properties_for(
            project.document(),
            selection.first().copied(),
            selection.first().and_then(|id| self.animation.staged(*id)),
        );
        self.add_bake_rows(
            project.document(),
            selection.first().copied(),
            &mut properties,
        );
        if let Some(overridden) = selection
            .first()
            .and_then(|id| scene_edits::overridden_properties(&project, *id))
        {
            scene_edits::mark_overrides(&mut properties, &overridden);
        }
        self.push_selection_of(document);
        self.push(json!({
            "kind": "document",
            "revision": format!("{}:{}", document.load_token(), document.revision()),
            "name": project.manifest().name,
            "scene": project.scene_key(),
            "sceneName": project.scene().map(|place| place.title.clone()),
            "game": project.game().map(|game| game.name.clone()),
            "dirty": document.is_dirty(),
            "session": document.preview().map(|open| json!({
                "session": open.serial,
                "owner": open.owner,
                "label": open.label,
            })),
            "sessionEnded": document.preview_end().map(|end| json!({
                "session": end.serial,
                "owner": end.owner,
                "reason": end.reason,
            })),
            "codeDropped": self.scene.code_dropped.take(),
            "canPaste": document.can_paste(),
            "insertRefused": refusals,
            "properties": properties,
            "card": properties::card(project.document(), selection.first().copied()),
            "linked": linked_subject(document, selection.first().copied()),
            "shared": !selection.is_empty() && {
                let shared = project.shared_ids();
                selection.iter().all(|id| shared.contains(id))
            },
        }));
    }

    fn creatable(&self) -> Vec<crate::CreatableClass> {
        if let Some(classes) = self.classes.borrow().as_ref() {
            return classes.clone();
        }
        let mut classes = crate::creatable_classes();
        classes.sort_by_key(|class| class.name);
        *self.classes.borrow_mut() = Some(classes.clone());
        classes
    }

    fn insertable(&self, target: Option<InstanceId>) -> Value {
        let classes = self.creatable();
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let target = target
            .filter(|id| arena.get(*id).is_some())
            .or_else(|| document.selection().next());
        let target_name = target
            .and_then(|id| arena.get(id))
            .map(|node| node.name.clone());
        let named = target
            .and_then(|id| arena.get(id))
            .map(|node| api::child_rule(node.class.name()).named())
            .unwrap_or_default();
        let target_class = target
            .and_then(|id| arena.get(id))
            .map(|node| node.class.name());
        let specific = |class: &str| {
            named.iter().any(|allowed| api::is_a(class, allowed))
                || target_class.is_some_and(|parent| api::attaches_to(class, parent))
        };

        let mut spoken_for: std::collections::BTreeSet<api::Family> = Default::default();
        let entries: Vec<Value> = classes
            .iter()
            .map(|class| {
                let into = document.insert_destination(class.id, target);
                let family = api::family(class.name);
                let specific = specific(class.name);
                if specific {
                    spoken_for.insert(family);
                }
                json!({
                    "name": class.name,
                    "part": class.id == asterune_game_core::instance::ClassId::Object,
                    "family": family.id(),
                    "home": api::required_home(class.name),
                    "into": into.map(|id| insert::describe(arena, Some(id))),
                    "allowed": into.is_some(),
                    "specific": specific,
                    "reason": into
                        .is_none()
                        .then(|| insert::refusal(arena, class.id, target)),
                })
            })
            .collect();
        let mut families: Vec<api::Family> = api::Family::ALL.to_vec();
        families.sort_by_key(|family| !spoken_for.contains(family));
        let families: Vec<Value> = families
            .iter()
            .map(|family| json!({ "id": family.id(), "label": insert::family_label(*family) }))
            .collect();
        let recipes: Vec<Value> = asterune_game_core::instance::object::RECIPES
            .iter()
            .map(|recipe| {
                json!({
                    "key": recipe.key,
                    "label": recipe.label,
                    "summary": recipe.summary,
                    "icon": recipe.icon,
                    "group": format!("{:?}", recipe.group),
                    "class": recipe.recipe.class().name(),
                })
            })
            .collect();
        let selection: Vec<InstanceId> = document.selection().collect();
        let components = insert_components(document, &selection);
        let place = project.scene_key();
        let mut scenes: Vec<Value> = project
            .game()
            .map(|game| {
                game.scenes
                    .iter()
                    .filter(|scene| Some(scene.key.as_str()) != place)
                    .map(|scene| json!({ "key": scene.key, "name": scene.title }))
                    .collect()
            })
            .unwrap_or_default();
        for package in self.packages_tree().packages {
            for scene in &package.scenes {
                let key = format!("{}:{}", package.name, scene.key);
                if Some(key.as_str()) != place {
                    scenes.push(json!({ "key": key, "name": scene.name, "package": package.name }));
                }
            }
        }
        json!({
            "target": target,
            "into": target_name,
            "class": target_class,
            "families": families,
            "classes": entries,
            "recipes": recipes,
            "components": components,
            "scenes": scenes,
        })
    }

    fn insert_refusals(&self) -> Value {
        const SPAWN_POINT: &str = "SpawnPoint";
        let classes = self.creatable();
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let target = document.selection().next();
        let mut refused = serde_json::Map::new();
        for class in classes {
            if insert::destination(arena, class.id, target).is_none() {
                refused.insert(
                    class.name.to_owned(),
                    json!(insert::refusal(arena, class.id, target)),
                );
            }
        }
        if !arena
            .component_key(SPAWN_POINT)
            .is_some_and(|key| arena.components().definition(key).is_some())
        {
            refused.insert(
                SPAWN_POINT.to_owned(),
                json!(tr!("insert.messages.spawn_point_needs_package")),
            );
        }
        let prompt = asterune_game_core::instance::object::ComponentKind::ProximityPrompt;
        if !document
            .selection()
            .any(|id| arena.fresh_builtin(id, prompt).is_some())
        {
            refused.insert(
                prompt.name().to_owned(),
                json!(tr!(
                    "insert.messages.component_only_on_objects",
                    component = prompt.name()
                )),
            );
        }
        Value::Object(refused)
    }

    fn insertion_parent(&self) -> Option<InstanceId> {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        document
            .selection()
            .next()
            .filter(|id| arena.get(*id).is_some())
    }

    fn paste_parent(&self) -> Option<InstanceId> {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let selected = document
            .selection()
            .next()
            .filter(|id| arena.get(*id).is_some())?;
        let node = arena.get(selected)?;
        if arena
            .object(selected)
            .is_some_and(|object| object.geometry.is_some())
        {
            return node.parent;
        }
        Some(selected)
    }

    fn search(&self, query: &str, limit: usize) -> Value {
        let query = query.trim();
        let filter = if let Some(component) = query.strip_prefix("has:") {
            SearchFilter::Has(component.trim().to_owned())
        } else if let Some(tag) = query.strip_prefix("tag:") {
            SearchFilter::Tag(tag.trim().to_owned())
        } else {
            SearchFilter::Name
        };
        let query = query.to_lowercase();
        if query.is_empty() {
            return Value::Array(Vec::new());
        }
        let project = self.project.borrow();
        let metadata = self.explorer_metadata(&project);
        let shared = &metadata.shared;
        let document = project.document();
        let arena = document.arena();

        let mut rows = Vec::new();
        let mut truncated = false;
        let mut stack: Vec<(InstanceId, usize)> = arena
            .child_ids(document.root())
            .iter()
            .copied()
            .rev()
            .map(|id| (id, 0))
            .collect();
        let mut path: Vec<(InstanceId, usize, bool)> = Vec::new();
        while let Some((id, depth)) = stack.pop() {
            let Some(node) = arena.get(id) else {
                continue;
            };
            path.truncate(depth);
            if depth == 1 && packages::is_copies_folder(arena, document.root(), id) {
                continue;
            }
            let matched = match &filter {
                SearchFilter::Name => node.name.to_lowercase().contains(&query),
                SearchFilter::Has(component) => arena.component_key(component).is_some_and(|key| {
                    arena.has_component(id, key) || arena.orphan_component_json(id, key).is_some()
                }),
                SearchFilter::Tag(tag) => node.tags.contains(tag.as_str()),
            };
            path.push((id, depth, matched));
            if matched {
                if rows.len() >= limit {
                    truncated = true;
                    break;
                }
                for (ancestor, ancestor_depth, emitted) in path.iter_mut() {
                    if *emitted && *ancestor != id {
                        continue;
                    }
                    let Some(node) = arena.get(*ancestor) else {
                        continue;
                    };
                    rows.push(json!({
                        "id": *ancestor,
                        "name": node.name,
                        "class": node.class.name(),
                        "depth": *ancestor_depth,
                        "match": *ancestor == id,
                        "shared": shared.contains(ancestor),
                    }));
                    *emitted = true;
                }
            }
            for child in arena.child_ids(id).iter().rev().copied() {
                stack.push((child, depth + 1));
            }
        }
        json!({ "rows": rows, "truncated": truncated })
    }

    fn children(&self, parent: Option<InstanceId>) -> Value {
        let project = self.project.borrow();
        let arena = project.document().arena();
        let root = project.document().root();
        let top = parent.is_none();
        let parent = parent.unwrap_or(root);
        let metadata = self.explorer_metadata(&project);
        let inside_copy = crate::document::scene::instance_of(arena, parent).is_some();
        let mut nodes = Vec::new();
        for &id in arena.child_ids(parent) {
            let Some(node) = arena.get(id) else {
                continue;
            };
            if packages::is_copies_folder(arena, root, id) {
                continue;
            }
            let count = packages::shown_children(arena, root, id);
            if top && !insert::authored_service(node.class) && count == 0 {
                continue;
            }
            nodes.push(json!({
                "id": id,
                "name": node.name,
                "class": node.class.name(),
                "children": count,
                "shared": metadata.shared.contains(&id),
                "linked": node.scene.is_some() && !inside_copy,
                "packageLink": is_package_link(node),
                "inLinked": inside_copy,
                "brokenLink": metadata.broken.contains(&id),
                "error": self.row_error(arena, node),
                "entities": asterune_game_core::entities::authored_count(arena, node.id),
            }));
        }
        Value::Array(nodes)
    }

    fn tree(
        &self,
        open: &std::collections::HashSet<InstanceId>,
        known: Option<&str>,
        components: ComponentRows,
    ) -> Value {
        serde_json::to_value(self.tree_answer(open, known, components)).unwrap_or(Value::Null)
    }

    pub(crate) fn tree_answer(
        &self,
        open: &std::collections::HashSet<InstanceId>,
        known: Option<&str>,
        components: ComponentRows,
    ) -> document_contract::Tree {
        use asterune_game_core::instance::composition;
        use asterune_game_core::instance::object::ComponentKind;

        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let root = document.root();
        let metadata = self.explorer_metadata(&project);
        let selected: std::collections::HashSet<InstanceId> = match components {
            ComponentRows::Selected => document.selection().collect(),
            _ => Default::default(),
        };
        let shows = |id: InstanceId| match components {
            ComponentRows::All => true,
            ComponentRows::Selected => selected.contains(&id),
            ComponentRows::Off => false,
        };
        let mut user: std::collections::HashMap<InstanceId, Vec<String>> = Default::default();
        if components != ComponentRows::Off {
            let store = arena.components();
            for key in store.keys() {
                if store.definition(key).is_none() {
                    continue;
                }
                for id in arena.component_instances(key) {
                    user.entry(id).or_default().push(store.name(key).to_owned());
                }
            }
            for names in user.values_mut() {
                names.sort();
            }
        }
        let mut facts = self.explorer_facts.borrow_mut();
        let content = document_key(document);
        if facts.0 != content {
            *facts = (content, std::collections::HashMap::new());
        }
        let mut rows: Vec<TreeRow> = Vec::new();
        let scene_title = project.scene().map(|scene| scene.title.clone());
        let beside = self.beside_rows(&project);
        let context = self
            .in_context
            .get()
            .filter(|(id, uid)| arena.unique_id(*id) == Some(*uid))
            .map(|(id, _)| id);
        let mut stack: Vec<(InstanceId, usize, usize, bool)> = vec![(root, 0, 0, false)];
        while let Some((parent, depth, next, inside_copy)) = stack.pop() {
            let children = arena.child_ids(parent);
            let Some(&id) = children.get(next) else {
                continue;
            };
            stack.push((parent, depth, next + 1, inside_copy));
            let Some(node) = arena.get(id) else {
                continue;
            };
            if depth == 1 && packages::is_copies_folder(arena, root, id) {
                continue;
            }
            let count = packages::shown_children(arena, root, id);
            if parent == root && !insert::authored_service(node.class) && count == 0 {
                continue;
            }
            let fact = facts.1.entry(id).or_insert_with(|| {
                let look = composition::icon(arena, id);
                RowFacts {
                    icon: look.map(|(icon, _)| icon),
                    tint: look.map(|(_, tint)| tint),
                    detail: arena.object(id).map(|_| composition::summary(arena, id)),
                    error: self.row_error(arena, node),
                    entities: asterune_game_core::entities::authored_count(arena, node.id),
                    builtins: arena.builtin_kinds(id).len(),
                }
            });
            let facets = if shows(id) {
                fact.builtins + user.get(&id).map_or(0, Vec::len)
            } else {
                0
            };
            let expanded = (count + facets > 0).then(|| open.contains(&id));
            rows.push(TreeRow {
                id,
                name: node.name.clone(),
                class: node.class.name(),
                depth,
                children: count + facets,
                expanded,
                shared: !metadata.shared.is_empty() && metadata.shared.contains(&id),
                linked: node.scene.is_some() && !inside_copy,
                package_link: is_package_link(node),
                in_linked: inside_copy,
                added: inside_copy && scene_edits::added_by_instance(&project, id),
                dimmed: context
                    .is_some_and(|edited| id != edited && !arena.is_descendant_of(id, edited)),
                beside: beside
                    .iter()
                    .find(|(at, _, _)| *at == id)
                    .map(|(_, _, dirty)| if *dirty { "unsaved" } else { "saved" }),
                broken: !metadata.broken.is_empty() && metadata.broken.contains(&id),
                error: fact.error.clone(),
                entities: fact.entities,
                icon: fact.icon,
                tint: fact.tint,
                detail: if depth == 0 && node.class == asterune_game_core::instance::ClassId::World
                {
                    scene_title.clone()
                } else if beside.iter().any(|(at, _, _)| *at == id) {
                    Some(tr!("shell.labels.beside"))
                } else {
                    fact.detail.clone()
                },
                facet: None,
            });
            if expanded == Some(true) {
                if facets > 0 {
                    for kind in arena.builtin_kinds(id) {
                        let info = kind.info();
                        rows.push(TreeRow::facet(
                            id,
                            depth + 1,
                            Facet {
                                owner: id,
                                name: kind.name().to_owned(),
                                slot: kind.index(),
                                value: composition::row_value(arena, id, kind),
                                enabled: composition::enabled(arena, id, kind),
                                user: false,
                            },
                            info.icon,
                            info.tint,
                            inside_copy || node.scene.is_some(),
                        ));
                    }
                }
                if facets > 0
                    && let Some(names) = user.get(&id)
                {
                    for (index, name) in names.iter().enumerate() {
                        rows.push(TreeRow::facet(
                            id,
                            depth + 1,
                            Facet {
                                owner: id,
                                name: name.clone(),
                                slot: ComponentKind::COUNT + index,
                                value: String::new(),
                                enabled: None,
                                user: true,
                            },
                            USER_COMPONENT_ICON,
                            "value",
                            inside_copy || node.scene.is_some(),
                        ));
                    }
                }
                let copy = inside_copy || node.scene.is_some();
                stack.push((id, depth + 1, 0, copy));
            }
        }
        drop(facts);
        drop(metadata);
        drop(project);
        let key = rows::key(&rows);
        let mut sent = self.explorer_tree.borrow_mut();
        let previous = sent
            .as_ref()
            .filter(|(sent_key, _)| known == Some(sent_key.as_str()))
            .map(|(_, rows)| rows.as_slice());
        use document_contract::{Tree, TreeStep};
        let answer = match previous {
            Some(_) if known == Some(key.as_str()) => Tree {
                key: key.clone(),
                same: true,
                plan: None,
                rows: None,
            },
            Some(previous) => Tree {
                key: key.clone(),
                same: false,
                plan: Some(rows::plan_steps(
                    previous,
                    &rows,
                    |row| row.id,
                    |from, count| TreeStep::Keep {
                        from: from as u64,
                        count: count as u64,
                    },
                    |row| TreeStep::Row {
                        row: row.contract(),
                    },
                )),
                rows: None,
            },
            None => Tree {
                key: key.clone(),
                same: false,
                plan: None,
                rows: Some(rows.iter().map(TreeRow::contract).collect()),
            },
        };
        *sent = Some((key, rows));
        answer
    }

    fn explorer_metadata(&self, project: &StudioProject) -> std::cell::Ref<'_, ExplorerMetadata> {
        let document = project.document();
        let revision = (
            document.load_token(),
            document.revision(),
            document.content_revision(),
        );
        if self
            .explorer_metadata
            .borrow()
            .as_ref()
            .map(|cache| cache.revision)
            != Some(revision)
        {
            *self.explorer_metadata.borrow_mut() = Some(ExplorerMetadata {
                revision,
                shared: project.shared_ids(),
                broken: project
                    .document()
                    .arena()
                    .ids_where(|node| {
                        node.scene
                            .as_deref()
                            .is_some_and(asterune_game_core::scene::SceneLink::is_broken)
                    })
                    .into_iter()
                    .collect(),
            });
        }
        std::cell::Ref::map(self.explorer_metadata.borrow(), |cache| {
            cache.as_ref().expect("Explorer metadata was populated")
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ComponentRows {
    #[default]
    All,
    Selected,
    Off,
}

impl ComponentRows {
    pub(crate) fn parse(text: Option<&str>) -> Self {
        match text {
            Some("selected") => Self::Selected,
            Some("off") => Self::Off,
            _ => Self::All,
        }
    }
}

#[derive(Clone, Hash, PartialEq)]
struct Facet {
    owner: InstanceId,
    name: String,
    slot: usize,
    value: String,
    enabled: Option<bool>,
    user: bool,
}

pub(crate) const USER_COMPONENT_ICON: &str = "class/lego";

const FACET_ROW: u64 = 1 << 52;
const FACET_SLOTS: u64 = 1 << 10;

struct RowFacts {
    icon: Option<&'static str>,
    tint: Option<&'static str>,
    detail: Option<String>,
    error: Option<String>,
    entities: Option<usize>,
    builtins: usize,
}

#[derive(Clone, Hash, PartialEq)]
struct TreeRow {
    id: InstanceId,
    name: String,
    class: &'static str,
    depth: usize,
    children: usize,
    expanded: Option<bool>,
    shared: bool,
    linked: bool,
    package_link: bool,
    in_linked: bool,
    added: bool,
    dimmed: bool,
    beside: Option<&'static str>,
    broken: bool,
    error: Option<String>,
    entities: Option<usize>,
    icon: Option<&'static str>,
    tint: Option<&'static str>,
    detail: Option<String>,
    facet: Option<Facet>,
}

impl TreeRow {
    fn facet(
        owner: InstanceId,
        depth: usize,
        facet: Facet,
        icon: &'static str,
        tint: &'static str,
        in_linked: bool,
    ) -> Self {
        Self {
            id: FACET_ROW + owner * FACET_SLOTS + facet.slot as u64,
            name: facet.name.clone(),
            class: "",
            depth,
            children: 0,
            expanded: None,
            shared: false,
            linked: false,
            package_link: false,
            in_linked,
            added: false,
            dimmed: false,
            beside: None,
            broken: false,
            error: None,
            entities: None,
            icon: Some(icon),
            tint: Some(tint),
            detail: (!facet.value.is_empty()).then(|| facet.value.clone()),
            facet: Some(facet),
        }
    }

    fn contract(&self) -> document_contract::TreeRow {
        let facet = self.facet.as_ref();
        document_contract::TreeRow {
            id: self.id,
            name: self.name.clone(),
            class: self.class.to_owned(),
            depth: self.depth as u64,
            children: self.children as u64,
            expanded: self.expanded,
            shared: self.shared,
            linked: self.linked,
            package_link: Some(self.package_link),
            in_linked: self.in_linked,
            added: Some(self.added),
            dimmed: Some(self.dimmed),
            beside: self.beside.map(str::to_owned),
            broken_link: self.broken,
            error: self.error.clone(),
            entities: self.entities.map(|count| count as u64),
            icon: self.icon.map(str::to_owned),
            tint: self.tint.map(str::to_owned),
            detail: self.detail.clone(),
            component: facet.map(|facet| facet.name.clone()),
            owner: facet.map(|facet| facet.owner),
            enabled: facet.and_then(|facet| facet.enabled),
            user: facet.map(|facet| facet.user),
        }
    }

    fn json(&self) -> Value {
        let mut row = json!({
            "id": self.id,
            "name": self.name,
            "class": self.class,
            "depth": self.depth,
            "children": self.children,
            "expanded": self.expanded,
            "shared": self.shared,
            "linked": self.linked,
            "packageLink": self.package_link,
            "inLinked": self.in_linked,
            "added": self.added,
            "dimmed": self.dimmed,
            "beside": self.beside,
            "brokenLink": self.broken,
            "error": self.error,
            "entities": self.entities,
            "icon": self.icon,
            "tint": self.tint,
            "detail": self.detail,
        });
        if let Some(facet) = &self.facet {
            row["component"] = json!(facet.name);
            row["owner"] = json!(facet.owner);
            row["enabled"] = json!(facet.enabled);
            row["user"] = json!(facet.user);
        }
        row
    }
}

fn subject(document: &crate::StudioDocument, selection: &[u64]) -> Value {
    use asterune_game_core::instance::InstanceComponent;

    let arena = document.arena();
    let registry = ReflectionRegistry::standard();
    let root = document.root();

    let mut class = String::new();
    let mut part = !selection.is_empty();
    let mut script = !selection.is_empty();
    let mut model = !selection.is_empty();
    let mut service = false;
    let mut locked = false;
    for (index, id) in selection.iter().copied().enumerate() {
        let Some(node) = arena.get(id) else {
            continue;
        };
        if index == 0 {
            class = node.class.name().to_string();
        }
        part &= matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_some() || object.collider.is_some());
        script &= matches!(node.component, InstanceComponent::Script(_));
        model &= matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_none())
            || node.class.name() == "Folder";
        service |= id == root
            || registry
                .class(node.class.name())
                .is_some_and(|entry| entry.service);
        locked |= document.is_locked(id);
    }
    let core_default = match selection {
        [only] => document.core_default_status(*only).map(|status| {
            json!({ "id": status.id, "changed": status.changed, "baseIsOlder": status.base_is_older })
        }),
        _ => None,
    };
    let physics = part
        .then(|| {
            let mut modes = selection
                .iter()
                .filter_map(|id| arena.object(*id))
                .map(
                    |object| match object.body.as_deref().map(|body| body.mode) {
                        None => "Static",
                        Some(asterune_game_core::instance::object::BodyMode::Kinematic) => {
                            "Kinematic"
                        }
                        Some(_) => "Dynamic",
                    },
                );
            let first = modes.next()?;
            Some(if modes.all(|mode| mode == first) {
                first
            } else {
                "Mixed"
            })
        })
        .flatten();
    let body = match selection {
        [only]
            if arena
                .object(*only)
                .is_some_and(|object| object.collider.is_some()) =>
        {
            arena.owning_body(*only).filter(|body| body != only)
        }
        _ => None,
    };
    json!({
        "class": class,
        "count": selection.len(),
        "part": part,
        "physics": physics,
        "body": body,
        "script": script,
        "model": model,
        "service": service,
        "locked": locked,
        "coreDefault": core_default,
        "coreTree": !selection.is_empty()
            && selection
                .iter()
                .all(|id| core_scripts::in_core_tree(arena, root, *id)),
    })
}

fn is_package_link(node: &asterune_game_core::instance::InstanceNode) -> bool {
    node.scene
        .as_deref()
        .is_some_and(|link| asterune_game_core::scene::split_package_key(&link.source).is_some())
}

fn linked_subject(document: &crate::StudioDocument, id: Option<InstanceId>) -> Value {
    let arena = document.arena();
    let Some((id, copy)) =
        id.and_then(|id| Some((id, crate::document::scene::instance_of(arena, id)?)))
    else {
        return Value::Null;
    };
    let Some(link) = arena.get(copy).and_then(|node| node.scene.as_deref()) else {
        return Value::Null;
    };
    let missing = link.is_broken();
    let (package, key) = match asterune_game_core::scene::split_package_key(&link.source) {
        Some((package, key)) => (Some(package), key),
        None => (None, link.source.as_str()),
    };
    json!({
        "copy": copy,
        "copyName": arena.get(copy).map(|node| node.name.clone()),
        "source": link.source,
        "name": key.rsplit('/').next().unwrap_or(key),
        "package": package,
        "inside": copy != id,
        "missing": missing,
    })
}

fn attribute_name(payload: &Value) -> Result<String, String> {
    let name = payload
        .text("name")
        .ok_or_else(|| "the command expects an attribute name".to_owned())?
        .to_owned();
    if !InstanceArena::is_valid_attribute_name(&name) {
        return Err(tr!(
            "shell.errors.invalid_attribute_name_name_use_up_100",
            name = name
        ));
    }
    Ok(name)
}

fn insert_components(document: &crate::StudioDocument, ids: &[InstanceId]) -> Vec<Value> {
    use asterune_game_core::instance::object::ComponentKind;

    let arena = document.arena();
    let mut rows = Vec::new();
    if ids.is_empty() {
        return rows;
    }
    for kind in ComponentKind::ALL {
        let info = kind.info();
        let carriers = ids.iter().filter(|id| arena.can_carry(**id, kind)).count();
        if carriers == 0 {
            continue;
        }
        let all_carry = carriers == ids.len();
        let present = all_carry && ids.iter().all(|id| arena.has_builtin(*id, kind));
        let conflict = ids
            .iter()
            .flat_map(|id| {
                info.conflicts
                    .iter()
                    .filter(move |other| arena.has_builtin(*id, **other))
            })
            .next();
        let brings: Vec<&str> = info
            .needs
            .iter()
            .filter(|need| ids.iter().any(|id| !arena.has_builtin(*id, **need)))
            .map(|need| need.name())
            .collect();
        let reason = if !all_carry {
            use asterune_game_core::instance::object::Host;
            Some(match info.on {
                [Host::Object] => {
                    tr!(
                        "insert.messages.component_only_on_objects",
                        component = kind.name()
                    )
                }
                [Host::Environment] | [Host::Environment, Host::LightingScenario, ..] => {
                    tr!(
                        "insert.messages.component_only_on_lighting",
                        component = kind.name()
                    )
                }
                [Host::Environment, Host::Camera, Host::Volume] => {
                    tr!(
                        "insert.messages.component_only_on_view",
                        component = kind.name()
                    )
                }
                _ => tr!(
                    "insert.messages.component_only_on_gui",
                    component = kind.name()
                ),
            })
        } else if present {
            Some(tr!("shell.labels.already_assigned_selection"))
        } else {
            conflict.map(|other| {
                tr!(
                    "insert.messages.component_conflicts",
                    component = kind.name(),
                    other = other.name()
                )
            })
        };
        rows.push(json!({
            "name": kind.name(),
            "label": info.label,
            "summary": info.summary,
            "icon": info.icon,
            "tint": info.tint,
            "category": info.category.name(),
            "builtin": true,
            "present": present,
            "allowed": reason.is_none(),
            "reason": reason,
            "brings": brings,
        }));
    }
    let user = components::picker(document, ids);
    for row in user.as_array().into_iter().flatten() {
        rows.push(json!({
            "name": row["name"],
            "label": row["name"],
            "summary": row["doc"],
            "icon": USER_COMPONENT_ICON,
            "tint": "value",
            "builtin": false,
            "present": row["present"],
            "allowed": row["allowed"],
            "reason": row["reason"],
            "brings": row["adds"],
            "folder": row["folder"],
        }));
    }
    rows
}

fn attribute_targets(
    document: &crate::StudioDocument,
    payload: &Value,
) -> Result<Vec<InstanceId>, String> {
    let mut ids = if let Some(values) = payload.get("ids") {
        let values = values
            .as_array()
            .ok_or_else(|| "the command expects ids to be an array".to_owned())?;
        let mut ids = Vec::with_capacity(values.len());
        for value in values {
            ids.push(
                value
                    .as_u64()
                    .ok_or_else(|| tr!("shell.labels.attribute_target_ids_required"))?,
            );
        }
        ids
    } else if let Some(id) = payload.uint("id") {
        vec![id]
    } else {
        document.selection().collect()
    };
    let mut seen = std::collections::BTreeSet::new();
    ids.retain(|id| seen.insert(*id));
    if ids.is_empty() {
        return Err(tr!("common.labels.no_selection_label"));
    }
    if ids.iter().any(|id| document.arena().get(*id).is_none()) {
        return Err(tr!("shell.labels.attribute_target_no_longer_exists"));
    }
    Ok(ids)
}

impl StudioHost {
    fn settings_state(&self) -> Value {
        let project = self.project.borrow();
        json!({
            "studio": crate::settings::resolved(),
            "client": player_settings::resolved(),
            "project": {
                "name": project.manifest().name,
                "projectId": project.manifest().project_id,
                "scene": project.scene_key(),
                "path": project.root().to_string_lossy(),
                "writable": project.manifest_is_writable(),
                "sources": project.sources().iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
                "instances": project.document().arena().iter().count(),
                "dirty": project.document().is_dirty(),
            },
            "multiplayer": Self::multiplayer_state(&project),
            "vr": Self::vr_state(&project),
            "application": Self::application_state(&project),
            "runtime": application::runtime_state(project.root()),
            "rendering": rendering::rendering_state(project.root()),
            "gameSettings": game_settings::game_settings_state(project.root()),
            "stats": Self::scene_stats(&project),
            "studioDefaults": crate::settings::defaults(),
            "clientDefaults": player_settings::defaults(),
            "about": {
                "studio": crate::VERSION,
                "engine": asterune_engine::VERSION,
                "executable": clients::executable().ok().map(|path| path.display().to_string()),
                "preferences": crate::settings::location().map(|path| path.display().to_string()),
                "project": project.manifest().name,
                "projectPath": project.root().to_string_lossy(),
                "scene": project.scene_key(),
            },
        })
    }

    fn application_state(project: &StudioProject) -> Value {
        let (application, problem) = match application::read(project.root()) {
            Ok(manifest) => {
                let problems = manifest.problems();
                (
                    manifest.settings,
                    (!problems.is_empty()).then(|| problems.join("; ")),
                )
            }
            Err(error) => (Default::default(), Some(format!("{error:#}"))),
        };
        json!({
            "file": APPLICATION_FILE,
            "written": asterune_platform::fs::is_file(project.root().join(APPLICATION_FILE)),
            "problem": problem,
            "id": application.id,
            "suggestedId": player::derived_application_id(&project.manifest().name),
            "displayName": application.display_name,
            "version": application.version,
            "vendor": application.vendor,
            "icon": application.icon,
            "localProfile": application.local_profile,
            "localStorage": application.local_storage,
            "verboseLog": application.verbose_log,
            "rememberWindow": application.remember_window,
            "trusted": crate::code::trust::trusted(project.root()),
            "capabilities": asterune_game_core::capabilities::Capability::ALL.map(|capability| json!({
                "key": capability.key(),
                "name": capability.name(),
                "summary": capability.summary(),
                "tier": match capability.tier() {
                    asterune_game_core::capabilities::Tier::Game => "game",
                    asterune_game_core::capabilities::Tier::Shipped => "shipped",
                },
                "on": application.capabilities.allows(capability),
            })),
            "allowedHosts": application.capabilities.allowed_hosts,
            "fileQuota": application.capabilities.file_quota >> 20,
            "savesFolder": asterune_studio_services::project::application::saves_folder(project.root())
                .map(|folder| folder.display().to_string()),
        })
    }

    fn scene_stats(project: &StudioProject) -> Value {
        let (mut scripts, mut parts, mut models, mut lights, mut sounds, mut guis) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        for node in project.document().arena().iter() {
            let class = node.class;
            if class.is_a("BaseScript") || class.is_a("ModuleScript") {
                scripts += 1;
            } else if let asterune_game_core::instance::InstanceComponent::Object(object) =
                &node.component
            {
                if object.geometry.is_some() || object.collider.is_some() {
                    parts += 1;
                } else if !node.children.is_empty() {
                    models += 1;
                }
            } else if class.is_a("Light") {
                lights += 1;
            } else if class.is_a("Sound") {
                sounds += 1;
            } else if class.is_a("GuiObject") {
                guis += 1;
            }
        }
        json!({
            "scripts": scripts,
            "shapes": parts,
            "groups": models,
            "lights": lights,
            "sounds": sounds,
            "guis": guis,
            "places": project.game().map_or(1, |game| game.scenes.len()),
            "game": project.game().map(|game| game.name.clone()),
        })
    }

    fn vr_state(project: &StudioProject) -> Value {
        let vr = application::read(project.root())
            .map(|application| application.settings.vr)
            .unwrap_or_default();
        let runtime = xr::runtime_status();
        json!({
            "mode": vr.key(),
            "file": APPLICATION_FILE,
            "runtime": {
                "found": runtime.found(),
                "name": runtime.name,
                "manifest": runtime.manifest.map(|path| path.display().to_string()),
            },
        })
    }

    fn multiplayer_state(project: &StudioProject) -> Value {
        use asterune_server_core::profiles;
        let is_game = project.game().is_some();
        let (settings, problem) = match profiles::read(project.root()) {
            Ok(settings) => (settings, None),
            Err(error) => (
                profiles::ServerSettings::default(),
                Some(format!("{error:#}")),
            ),
        };
        let places: Vec<&str> = project
            .game()
            .map(|game| game.scenes.iter().map(|place| place.key.as_str()).collect())
            .unwrap_or_default();
        json!({
            "game": is_game,
            "file": profiles::PROFILES_FILE,
            "written": settings.written,
            "problem": problem,
            "places": places,
            "profiles": settings
                .profiles
                .iter()
                .map(|profile| json!({
                    "id": profile.id,
                    "label": profile.label,
                    "places": profile.places,
                    "placeTags": profile.place_tags,
                    "maxPlayers": profile.max_players,
                    "lifecycle": profile.lifecycle.key(),
                    "joinPolicy": profile.join_policy.key(),
                    "idleShutdownSeconds": profile.idle_shutdown_seconds,
                    "http": profile.http,
                    "httpPrivateNetworks": profile.http_private_networks,
                    "httpHosts": profile.http_hosts,
                    "builtin": profile.builtin,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

impl StudioHost {
    fn import_formats(&self) -> Rc<asterune_mesh_import::Capabilities> {
        let mut cached = self.model_import.formats.borrow_mut();
        Rc::clone(cached.get_or_insert_with(|| Rc::new(asterune_mesh_import::capabilities())))
    }

    fn begin_import(&self, path: &std::path::Path, payload: &Value) -> Result<Value, String> {
        let resolved = asterune_mesh_import::resolve_source(path).map_err(|e| format!("{e:#}"))?;
        let source = path;
        let path = resolved.as_path();
        if !asterune_platform::fs::is_file(path) {
            return Err(tr!(
                "shell.errors.path_not_file",
                path = path.display().to_string()
            ));
        }
        if !self.import_formats().accepts(path) {
            return Err(match asterune_mesh_import::detect(path) {
                Some(format) if format.needs_blender() => format!(
                    "Blender is required to import {}. Install Blender or export the model as glTF (.glb).",
                    format.label()
                ),
                _ => tr!(
                    "shell.messages.unsupported_model_file_path",
                    path = path.file_name().unwrap_or_default().to_string_lossy()
                ),
            });
        }
        if let Some(directory) = path.parent() {
            *self.model_import.directory.borrow_mut() = Some(directory.to_path_buf());
        }
        let mut job = import::ImportJob::start(
            &self.tasks,
            source,
            import::options_from(payload),
            self.task_owner(),
        );
        let state = job.state(&self.tasks);
        self.model_import.jobs.borrow_mut().insert(
            payload.text("key").unwrap_or("").to_owned(),
            import::Import::Reading(job),
        );
        Ok(state)
    }

    fn import_state(&self, payload: &Value) -> Value {
        let mut jobs = self.model_import.jobs.borrow_mut();
        match jobs.get_mut(payload.text("key").unwrap_or("")) {
            Some(import::Import::Reading(job)) => {
                if payload.get("scale").is_some() || payload.get("grouping").is_some() {
                    let options = import::options_from(payload);
                    if !import::same_options(job.options(), &options) {
                        job.set_options(options);
                    }
                }
                job.state(&self.tasks)
            }
            Some(import::Import::Refused { name, error }) => {
                json!({ "stage": "failed", "name": name, "error": error })
            }
            None => json!({ "stage": "idle" }),
        }
    }

    fn insert_instance_file(&self, picked: &std::path::Path) -> Result<Value, String> {
        if let Some(directory) = picked.parent() {
            *self.model_import.directory.borrow_mut() = Some(directory.to_path_buf());
        }
        let name = picked
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| picked.display().to_string());
        let answer = self.command("importFile", &json!({ "path": picked.to_string_lossy() }))?;
        let instances = answer.uint("instances").unwrap_or_default();
        let into = answer["into"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<&str>>()
                    .join(", ")
            })
            .unwrap_or_default();
        self.push(json!({
            "kind": "output",
            "text": tr!(
                "shell.messages.imported_name_count",
                name = name.as_str(),
                count = instances,
                into = into
            ),
        }));
        self.push(json!({ "kind": "imported", "ids": answer["roots"] }));
        Ok(answer)
    }

    fn pump_dropped_files(&self) {
        let dropped = std::mem::take(&mut *self.model_import.dropped.borrow_mut());
        if dropped.is_empty() {
            return;
        }
        self.push(json!({
            "kind": "filesDropped",
            "paths": dropped
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>(),
        }));
    }
}

impl StudioHost {
    #[cfg(target_family = "wasm")]
    fn pump_refused_saves(&self) {
        thread_local! {
            static SAID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        if let Some(problem) = SAID.with(asterune_engine::web::newly_refused) {
            self.toast(
                "error",
                (&tr!("common.actions.save"), "save"),
                &tr!("project.errors.browser_storage_refused"),
                &tr!(
                    "project.errors.browser_storage_refused_detail",
                    problem = problem
                ),
            );
        }
    }

    fn poll_all(&self) -> Vec<Value> {
        #[cfg(target_family = "wasm")]
        self.pump_refused_saves();
        self.follow_asset_root();
        self.pump_opened_links();
        self.pump_mcp();
        self.pump_load();
        self.pump_dropped_files();
        self.pump_export_chooser();
        self.pump_project_chooser();
        self.pump_thumbnail();
        self.pump_scene_previews();
        self.pump_image_capture();
        self.pump_texture_graphs();
        self.pump_export_job();
        self.pump_profile_chooser();
        self.pump_devices();
        self.pump_plugins();
        self.pump_session();
        self.pump_lighting();
        self.pump_code();
        self.pump_tests();
        self.pump_tasks();
        self.pump_playtest();
        self.pump_collaborate();
        self.collect_playtest_output();
        self.collect_log_output();
        std::mem::take(&mut self.events.borrow_mut())
    }

    fn declared(
        &self,
        method: &str,
        payload: &Value,
    ) -> Option<Result<Value, asterune_game_core::HostFailure>> {
        let domain = DOMAINS.iter().find(|domain| {
            domain
                .operations
                .iter()
                .any(|operation| operation.wire == method)
        })?;
        self.synchronize_animation_sessions();
        domain.dispatch(self, method, payload)
    }

    pub(crate) fn dispatch(&self, method: &str, payload: &Value) -> Result<Value, String> {
        if matches!(
            method,
            "assets.commitMaterial" | "assets.move" | "assets.delete" | "assets.tune"
        ) || (method == "assets.commit" && !payload.flag("background"))
        {
            self.require_task_resource("assets")?;
        }
        self.synchronize_animation_sessions();
        let namespace = method
            .split_once('.')
            .map_or(method, |(namespace, _)| namespace);
        match namespace {
            "project" => self.project_invoke(method, payload),
            "document" => self.document_invoke(method, payload),
            "viewport" => self.viewport_invoke(method, payload),
            "references" => self.references_invoke(method, payload),
            "import" => self.import_invoke(method, payload),
            "animation" => self.animation_invoke(method, payload),
            "animgraph" => self.animgraph_invoke(method, payload),
            "settings" => self.settings_invoke(method, payload),
            "i18n" => self.i18n_invoke(method, payload),
            "shell" => self.shell_invoke(method, payload),
            "process" => self.process_invoke(method, payload),
            "assets" => self.assets_invoke(method, payload),
            "export" => self.export_invoke(method, payload),
            "terrain" => self.terrain_invoke(method, payload),
            "foliage" => self.foliage_invoke(method, payload),
            "entities" => self.entities_invoke(method, payload),
            "lang" => self.lang_invoke(method, payload),
            "code" => self.code_invoke(method, payload),
            "devices" => self.devices_invoke(method, payload),
            "plugins" => self.plugins_invoke(method, payload),
            "tests" => self.tests_invoke(method, payload),
            "live" => self.live_invoke(method, payload),
            _ => Err(unknown_method(method)),
        }
    }
}

impl HostBridge for StudioHost {
    fn invoke(
        &self,
        method: &str,
        payload: &Value,
    ) -> Result<Value, asterune_game_core::HostFailure> {
        let began = asterune_platform::time::Instant::now();
        self.disk_looks.note_call(method);
        let answer = self
            .declared(method, payload)
            .unwrap_or_else(|| self.dispatch(method, payload).map_err(Into::into));
        self.tasks.borrow_mut().note_call(method, began.elapsed());
        answer
    }

    fn poll(&self) -> Vec<Value> {
        let began = asterune_platform::time::Instant::now();
        let events = self.poll_all();
        self.tasks.borrow_mut().note_call("poll", began.elapsed());
        events
    }

    fn document_scene(&self) -> Option<asterune_game_core::DocumentScene> {
        self.pump_mcp();
        if !self.scene.dirty.replace(false) {
            return None;
        }
        self.scene.transforms.borrow_mut().clear();
        let arena = {
            let project = self.project.borrow();
            self.scene.sent.set(Some(document_key(project.document())));
            project.document().arena().share()
        };
        self.terrain_sent_whole();
        Some(asterune_game_core::DocumentScene {
            arena,
            frame: self.scene.frame.take(),
        })
    }

    fn material_generation(&self) -> u64 {
        self.assets.material_generation.get() + asterune_game_core::materials::library::generation()
    }

    fn document_selection(&self) -> Vec<InstanceId> {
        self.project.borrow().document().selection().collect()
    }

    fn document_transforms(&self) -> Vec<asterune_game_core::DocumentTransform> {
        self.play_fracture_preview();
        std::mem::take(&mut *self.scene.transforms.borrow_mut())
            .into_values()
            .collect()
    }

    fn document_ghosts(&self) -> Option<Vec<asterune_game_core::DocumentGhost>> {
        self.animation.ghosts_if_changed()
    }

    fn document_paths(&self) -> Option<Vec<asterune_game_core::DocumentPath>> {
        if let Ok(project) = self.project.try_borrow() {
            let document = project.document();
            let selection: Vec<InstanceId> = document.selection().collect();
            if let Some(time) = self.animation.paths_stale(&selection) {
                animation::refresh_paths(document, &self.animation, time);
            }
        }
        self.animation.paths_if_changed()
    }

    fn document_terrain(&self) -> Option<asterune_game_core::DocumentTerrain> {
        self.terrain_delta()
    }

    fn take_lighting_bake(&self) -> Option<asterune_game_core::LightingBakeTicket> {
        self.take_lighting_ticket()
    }

    fn report_lighting(&self, statuses: Vec<asterune_game_core::LightingStatus>) {
        self.note_lighting(statuses);
    }

    fn play_view(&self) -> Option<asterune_game_core::PlayView> {
        let playtest = self.playtest.try_borrow().ok()?;
        playtest.play_view().map(|(_, view)| view)
    }

    fn play_input(&self, events: Vec<asterune_game_core::embed::EmbedInput>) {
        if let Ok(mut playtest) = self.playtest.try_borrow_mut() {
            playtest.send_play_input(&events);
        }
    }

    fn play_pace(&self, every: Option<asterune_platform::time::Duration>) {
        if let Ok(mut playtest) = self.playtest.try_borrow_mut() {
            playtest.set_view_pace(every);
        }
    }
}

fn unknown_method(method: &str) -> String {
    format!("{method} is not something Studio's host knows how to do")
}

pub fn run(project: StudioProject) -> anyhow::Result<()> {
    run_with_mcp(project, None)
}

pub fn run_with_mcp(project: StudioProject, mcp: Option<BridgeConfig>) -> anyhow::Result<()> {
    run_window(project, mcp, None, None)
}

pub fn run_window(
    project: StudioProject,
    mcp: Option<BridgeConfig>,
    lock: Option<ProjectLock>,
    splash: Option<Splash>,
) -> anyhow::Result<()> {
    let behind_splash = splash.is_some();
    let shell::NextWindow { config, bridge } = window(project, mcp, lock, splash);
    if behind_splash {
        shell::run_hidden(config, bridge)
    } else {
        shell::run(config, bridge)
    }
}

pub fn window(
    project: StudioProject,
    mcp: Option<BridgeConfig>,
    lock: Option<ProjectLock>,
    splash: Option<Splash>,
) -> shell::NextWindow {
    let title = format!("{} — Asterune Studio", project.manifest().name);
    let host = StudioHost::new(project);
    asterune_log::startup::mark("host made");
    if let Some(lock) = lock {
        host.hold_lock(lock);
    }
    host.hold_splash(splash);
    if let Some(config) = mcp.filter(|_| !cfg!(target_family = "wasm")) {
        match host.enable_mcp(config) {
            Ok(port) => tracing::info!("Agent access (MCP) listening on 127.0.0.1:{port}"),
            Err(error) => tracing::warn!("Agent access (MCP) disabled: {error:#}"),
        }
    }
    shell::NextWindow {
        config: shell_config(title),
        bridge: host,
    }
}

pub fn shell_config(title: impl Into<String>) -> ShellConfig {
    ShellConfig {
        title: title.into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

#[cfg(test)]
mod tests;

enum SearchFilter {
    Name,
    Has(String),
    Tag(String),
}

pub(crate) fn document_key(document: &crate::StudioDocument) -> (u64, u64, usize) {
    let arena = document.arena();
    (arena.identity(), document.content_revision(), arena.len())
}
