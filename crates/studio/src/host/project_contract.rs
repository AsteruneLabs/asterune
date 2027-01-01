use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::StudioHost;
use super::document_contract::read;

/// Project details used at startup and in the title bar.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub name: String,
    pub path: Option<String>,
    pub project_id: Option<String>,
    pub dirty: bool,
    pub scene: Option<String>,
    pub scene_name: Option<String>,
    pub game: Option<String>,
    #[serde(default)]
    pub sources: bool,
}

/// A scene of the game, or of one of its packages.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Scene {
    /// Project scene key (`levels/lobby`) or package scene key (`@scope/name:Scene`).
    pub key: String,
    /// A `scene` has a Folder root and contains a world. Other roots define a `prefab` placed as a
    /// single instance.
    pub kind: String,
    /// The class of its root.
    pub class: String,
    /// The package it is from; none for the project's own.
    pub package: Option<String>,
    /// Package files are writable only for local project folders.
    pub editable: bool,
    /// Open beside the current scene: its content is in the World too (and
    /// in a playtest of it), its edits saved into its own files.
    pub beside: Option<Beside>,
    /// The image its picture shows under, once Studio has taken one.
    pub picture: Option<String>,
    pub id: Option<u64>,
    pub name: String,
    pub summary: String,
    pub tags: Vec<String>,
    /// The one the game starts in.
    pub start: bool,
    /// The one open.
    pub current: bool,
    pub pending: bool,
    /// Open in a tab: the current scene, or one parked behind it.
    pub loaded: bool,
    pub dirty: bool,
    /// The scenes it instances, and those that instance it.
    pub uses: Vec<String>,
    #[serde(rename = "usedBy")]
    pub used_by: Vec<String>,
    /// It instances itself, round other scenes: none of those can be read.
    pub cycle: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct MakeScene {
    key: String,
    id: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct SceneAbout {
    key: String,
    title: String,
    summary: String,
    tags: Vec<String>,
}

/// A scene open beside the current one.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Beside {
    /// The instance in the World that holds it.
    pub id: u64,
    /// It has edits its files do not have yet.
    pub dirty: bool,
}

/// The game the scenes belong to.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Game {
    pub name: String,
    pub project_id: Option<String>,
    pub description: String,
    pub start: String,
    pub root: String,
}

/// The game's scenes (none: the project is not a game).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Scenes {
    pub game: Game,
    pub current: Option<String>,
    /// The scene being loaded.
    pub loading: Option<String>,
    pub scenes: Vec<Scene>,
    /// The instance being edited in context, in the open scene.
    pub editing: Option<Editing>,
}

/// An instance being edited in context.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Editing {
    pub id: u64,
    pub name: String,
    /// The scene its content is written into.
    pub source: String,
}

/// Scene loading progress.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Load {
    pub key: String,
    pub name: Option<String>,
    /// `reading`, `building`, `failed`, `cancelled`, …
    pub state: String,
    pub files_done: Option<u64>,
    pub files_total: Option<u64>,
    pub bytes_done: Option<u64>,
    pub bytes_total: Option<u64>,
    pub fraction: Option<f64>,
    pub current: Option<String>,
    pub elapsed: Option<f64>,
    pub error: Option<String>,
}

/// A scene opened.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Arrival {
    pub key: Option<String>,
    pub name: Option<String>,
    /// The scene left.
    pub from: Option<String>,
    /// The project's name.
    pub title: Option<String>,
}

/// The scenes list should be read again.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct ScenesChanged {
    /// The scene whose picture was taken, or that was renamed.
    pub key: Option<String>,
    /// The key it had, when it was renamed.
    pub from: Option<String>,
}

/// Asking to open a scene: there already, or loading it now.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Opening {
    pub switched: bool,
    pub loading: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Cancelled {
    pub cancelled: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Added {
    pub key: String,
}

/// One drawn part of a scene's preview.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PreviewPart {
    pub shape: String,
    pub size: Vec<f64>,
    pub position: Vec<f64>,
    pub rotation: Vec<f64>,
    pub color: Vec<f64>,
    pub transparency: f64,
    pub material: String,
    pub asset: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Preview {
    pub path: String,
    pub objects: Vec<PreviewPart>,
    pub total: u64,
    pub limit: u64,
    /// Being drawn: a `scenePreview` event says when to ask again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
}

/// A scene's preview was drawn.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PreviewDrawn {
    pub key: String,
}

/// A save started as a background task.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Saving {
    pub task: crate::tasks::TaskRef,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Key {
    key: String,
}

/// The scene made of the selection, and the instance of it the selection is
/// now.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct MadeScene {
    pub key: String,
    pub id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct InstanceNode {
    id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct NodeProperty {
    id: u64,
    property: String,
}

/// Local overrides on an instance node.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Overrides {
    /// Added by the instance: its source has no such node.
    pub added: bool,
    /// The source scene's key.
    pub source: String,
    /// The properties that differ from the source's.
    pub properties: Vec<String>,
    pub attributes: Option<bool>,
    pub tags: Option<bool>,
}

/// The instance being edited in context.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct InContext {
    pub id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Finish {
    apply: bool,
}

/// True if the content was saved to the source.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Finished {
    pub applied: bool,
    pub scene: Option<String>,
}

/// A property applied to its source: the scene, and the files written.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Applied {
    pub scene: String,
    pub written: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SceneUse {
    pub key: String,
    /// The scenes it instances.
    pub uses: Vec<String>,
    /// The scenes that instance it.
    pub used_by: Vec<String>,
    /// Sources it names that the game does not have.
    pub missing: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Dependencies {
    pub scenes: Vec<SceneUse>,
    /// Scenes that instance one another round: none of them can be read.
    pub cycles: Vec<Vec<String>>,
}

/// One place that names a scene or an asset.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Reference {
    /// The file, from the project's root.
    pub file: String,
    /// Line number starting at 1.
    pub line: u32,
    /// `instance`, `start`, `module` (the generated `Assets` name) or `text`.
    pub how: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct References {
    pub key: String,
    pub references: Vec<Reference>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Rename {
    from: String,
    to: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Moved {
    pub from: String,
    pub to: String,
}

/// Result of renaming a scene.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct RenamedScene {
    pub from: String,
    pub to: String,
    pub moved: Vec<Moved>,
    /// Files whose instances, `start` or `Assets` names were rewritten.
    pub rewritten: Vec<String>,
    /// Strings containing the old key that require manual review.
    pub strings: Vec<Reference>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Renames {
    moves: Vec<Rename>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct NewScene {
    name: String,
    key: Option<String>,
    summary: Option<String>,
    tags: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct StoreAs {
    #[serde(rename = "as")]
    store: String,
}

pub(crate) static PROJECT: Domain<StudioHost, HostFailure> = Domain {
    name: "Project",
    doc: "Saves projects, manages scenes and configures how instances are stored on disk.",
    source: "crates/studio/src/host/project_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("project.manifest" => "manifest", "Returns current project details.", () => Manifest,
            |host: &StudioHost, (): ()| host.project_answer("project.manifest", &Value::Null), HostFailure::malformed),
        operation!("project.save" => "save", "Saves the scene now.", () => Nothing,
            |host: &StudioHost, (): ()| host.project_answer::<_, Value>("project.save", &Value::Null).map(|_| Nothing), HostFailure::malformed),
        operation!("project.saveInBackground" => "saveInBackground", "Saves as a background task (edits made meanwhile stay unsaved): its task.", () => Saving,
            |host: &StudioHost, (): ()| host.project_answer("project.save", &serde_json::json!({ "background": true })), HostFailure::malformed),
        operation!("project.scenes" => "scenes", "The game's scenes.", () => Option<Scenes>,
            |host: &StudioHost, (): ()| host.project_answer("project.scenes", &Value::Null), HostFailure::malformed),
        operation!("project.scenesDigest" => "scenesDigest", "A hash of what `scenes` answers, which moves when it does.", () => String,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.scenes_digest()), HostFailure::malformed),
        operation!("project.openScene" => "openScene", "Opens a scene: there already, or loading.", Key => Opening,
            |host: &StudioHost, request: Key| host.project_answer("project.openScene", &request), HostFailure::malformed),
        operation!("project.closeScene" => "closeScene", "Puts away a scene open behind the current one; its unsaved edits go with it.", Key => Nothing,
            |host: &StudioHost, request: Key| host.project_answer::<_, Value>("project.closeScene", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("project.cancelLoad" => "cancelLoad", "Stops loading a scene.", () => Cancelled,
            |host: &StudioHost, (): ()| host.project_answer("project.cancelLoad", &Value::Null), HostFailure::malformed),
        operation!("project.loading" => "loading", "Returns scene loading progress.", () => Option<Load>,
            |host: &StudioHost, (): ()| host.project_answer("project.loading", &Value::Null), HostFailure::malformed),
        operation!("project.addScene" => "addScene", "Adds a scene to the game and opens it: its key.", NewScene => Added,
            |host: &StudioHost, request: NewScene| host.project_answer("project.addScene", &request), HostFailure::malformed),
        operation!("project.setStartScene" => "setStartScene", "The scene the game starts in.", Key => Nothing,
            |host: &StudioHost, request: Key| host.project_answer::<_, Value>("project.setStartScene", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("project.reload" => "reload", "Reads the scene again from its files.", () => Nothing,
            |host: &StudioHost, (): ()| host.project_answer::<_, Value>("project.reload", &Value::Null).map(|_| Nothing), HostFailure::malformed),
        operation!("project.scenePreview" => "scenePreview", "A scene as its preview draws it: its shapes, largest first, centred.", Key => Preview,
            |host: &StudioHost, request: Key| host.project_answer("project.scenePreview", &request), HostFailure::malformed),
        operation!("project.makeScene" => "makeScene", "Creates a scene from an instance and replaces it with a scene instance. Defaults to the selection.", MakeScene => MadeScene,
            |host: &StudioHost, request: MakeScene| host.project_answer("project.makeScene", &request), HostFailure::malformed),
        operation!("project.sceneOverrides" => "sceneOverrides", "Local overrides on an instance node.", InstanceNode => Overrides,
            |host: &StudioHost, request: InstanceNode| host.project_answer("project.sceneOverrides", &request), HostFailure::malformed),
        operation!("project.revertOverride" => "revertOverride", "Sets a property of an instance's node back to its source's (one undo step).", NodeProperty => Nothing,
            |host: &StudioHost, request: NodeProperty| host.project_answer::<_, Value>("project.revertOverride", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("project.applyOverride" => "applyOverride", "Writes a property of an instance's node into its source scene's file.", NodeProperty => Applied,
            |host: &StudioHost, request: NodeProperty| host.project_answer("project.applyOverride", &request), HostFailure::malformed),
        operation!("project.sceneDependencies" => "sceneDependencies", "Returns scene dependencies and cycles.", () => Dependencies,
            |host: &StudioHost, (): ()| host.project_answer("project.sceneDependencies", &Value::Null), HostFailure::malformed),
        operation!("project.findReferences" => "findReferences", "Every scene, script and setting that names a scene (its key) or an asset (its asset:// reference).", Key => References,
            |host: &StudioHost, request: Key| host.project_answer("project.findReferences", &request), HostFailure::malformed),
        operation!("project.renameScene" => "renameScene", "Renames a scene: its files move, and its instances, the start scene and the Assets names in code follow.", Rename => RenamedScene,
            |host: &StudioHost, request: Rename| host.project_answer("project.renameScene", &request), HostFailure::malformed),
        operation!("project.renameScenes" => "renameScenes", "Renames several scenes at once (a folder's, when it moves), reading the project again once; if one cannot be renamed, those renamed before it go back.", Renames => Vec<RenamedScene>,
            |host: &StudioHost, request: Renames| host.project_answer("project.renameScenes", &request), HostFailure::malformed),
        operation!("project.editInContext" => "editInContext", "Edits a scene instance in context. Studio dims its surroundings and writes changes to the source on Done.", InstanceNode => InContext,
            |host: &StudioHost, request: InstanceNode| host.project_answer("project.editInContext", &request), HostFailure::malformed),
        operation!("project.finishInContext" => "finishInContext", "Ends editing in context; apply writes the instance's content into its source scene's file.", Finish => Finished,
            |host: &StudioHost, request: Finish| host.project_answer("project.finishInContext", &request), HostFailure::malformed),
        operation!("project.setSceneAbout" => "setSceneAbout", "Sets what a scene says about itself: its title, summary and tags (written to its file at once).", SceneAbout => Nothing,
            |host: &StudioHost, request: SceneAbout| host.project_answer::<_, Value>("project.setSceneAbout", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("project.deleteScene" => "deleteScene", "Deletes a scene's files from disk (not undoable): refused while it is open, or anything places it, starts in it or names it in code.", Key => Nothing,
            |host: &StudioHost, request: Key| host.project_answer::<_, Value>("project.deleteScene", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("project.openBeside" => "openBeside", "Opens a scene beside the current one: its content in the World, editable, saved into its own files and played beside it.", Key => InContext,
            |host: &StudioHost, request: Key| host.project_answer("project.openBeside", &request), HostFailure::malformed),
        operation!("project.closeBeside" => "closeBeside", "Unloads an additional scene. Save it first to keep changes.", Key => Nothing,
            |host: &StudioHost, request: Key| host.project_answer::<_, Value>("project.closeBeside", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("project.storeAs" => "storeAs", "Stores the selection as a folder or a file.", StoreAs => Nothing,
            |host: &StudioHost, request: StoreAs| host.project_answer::<_, Value>("project.storeAs", &request).map(|_| Nothing), HostFailure::malformed),
    ],
    events: &[
        Event {
            wire: "loading",
            client: "onLoading",
            doc: "A scene being loaded got on.",
            payload: shape_of::<Load>,
        },
        Event {
            wire: "scenesChanged",
            client: "onScenesChanged",
            doc: "Reports a new scene thumbnail captured outside an edit.",
            payload: shape_of::<ScenesChanged>,
        },
        Event {
            wire: "scenePreview",
            client: "onScenePreview",
            doc: "A scene's preview was drawn: asking for it again answers it.",
            payload: shape_of::<PreviewDrawn>,
        },
        Event {
            wire: "scene",
            client: "onSceneOpened",
            doc: "A scene opened.",
            payload: shape_of::<Arrival>,
        },
    ],
};

impl StudioHost {
    fn project_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .project_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
