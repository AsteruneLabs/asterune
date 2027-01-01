use super::StudioHost;
use asterune_engine::shell::EntityInspection;
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, shape_of};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ShellChanged {}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct DocumentChanged {
    revision: String,
    name: Option<String>,
    scene: Option<String>,
    scene_name: Option<String>,
    game: Option<String>,
    dirty: bool,
    transform_only: Option<bool>,
    /// A value only the edited Objects show changed (their frame, colour,
    /// material…): the tree, search and diagnostics stay as they were.
    properties_only: Option<bool>,
    selection_only: Option<bool>,
    code_dropped: Option<bool>,
    properties: Option<Vec<Value>>,
    card: Option<SelectionCard>,
    counts: Option<Counts>,
    insert_refused: Option<BTreeMap<String, String>>,
    can_paste: Option<bool>,
    /// True if the entire selection belongs to the game's code roots.
    shared: Option<bool>,
    linked: Option<Linked>,
}

/// Properties header and viewport information for one selected instance.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct SelectionCard {
    id: u64,
    hud: Option<SelectionHud>,
    name: String,
    class: String,
    icon: Option<String>,
    tint: Option<String>,
    summary: Option<String>,
    tags: Vec<String>,
    readouts: Vec<CardReadout>,
    warnings: Vec<CardWarning>,
    empty: bool,
    /// Empty but for what is inside it.
    group: bool,
    composes: bool,
    /// A mesh, not a primitive shape: the tools panel offers mesh tools.
    mesh: bool,
    components: Vec<String>,
    focus: Vec<String>,
}

/// Rendering, movement and collision settings for the selected object.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct SelectionHud {
    physics: HudPhysics,
    collision: HudCollision,
    visible: bool,
    colour: Option<[f64; 3]>,
    material: Option<String>,
}

#[allow(dead_code)]
#[derive(Serialize, AstraType)]
enum HudPhysics {
    Static,
    Kinematic,
    Dynamic,
}

#[allow(dead_code)]
#[derive(Serialize, AstraType)]
enum HudCollision {
    Trigger,
    Solid,
    None,
}

/// Summary value for the instance and a reference to its subject.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct CardReadout {
    key: String,
    label: String,
    text: String,
    target: Option<u64>,
}

/// Potential problem with the instance and the label for its suggested fix.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct CardWarning {
    key: String,
    text: String,
    fix: Option<String>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Counts {
    info: u32,
    warnings: u32,
    errors: u32,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Linked {
    copy: u64,
    copy_name: Option<String>,
    source: String,
    name: String,
    inside: bool,
    missing: bool,
    /// Package that supplies the source scene.
    package: Option<String>,
}

/// A command an agent asked to run (the MCP `commands` tool).
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct RunCommand {
    request: u64,
    id: String,
    target: Value,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct FocusChanged {
    captured: bool,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct FileHover {
    over: bool,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct FilesDropped {
    paths: Vec<String>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Imported {
    ids: Vec<u64>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Key {
    key: String,
    pressed: Option<bool>,
    ctrl: Option<bool>,
    shift: Option<bool>,
    alt: Option<bool>,
    meta: Option<bool>,
    viewport: Option<bool>,
    consumed: Option<bool>,
    text: Option<String>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Pointer {
    x: f64,
    y: f64,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct PickedEntity {
    /// Details of the picked item. Omitted after release.
    entity: Option<EntityInspection>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ContextMenu {
    x: f64,
    y: f64,
    hit: bool,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ScriptsChanged {
    replace: Option<Vec<u64>>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Process {
    running: bool,
    label: Option<String>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Recovery {
    place: Option<String>,
    name: String,
    saved_at: Option<u64>,
    ago: u64,
    reason: String,
    scripts: usize,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct CodeRecovered {
    id: u64,
    text: String,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct DiskChanged {
    files: Vec<String>,
    dirty: bool,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Menu {
    id: String,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ProjectChosen {
    path: String,
    project: bool,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct AssetsLanded {
    path: String,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Toast {
    key: Option<String>,
    tone: Option<String>,
    title: Option<String>,
    text: Option<String>,
    source: Option<ToastSource>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ToastSource {
    kind: String,
    label: Option<String>,
    icon: Option<String>,
}

pub(crate) static STUDIO_EVENTS: Domain<StudioHost, HostFailure> = Domain {
    name: "StudioEvents",
    doc: "Forwards Studio events to subscribed features.",
    source: "crates/studio/src/host/studio_events_contract.rs",
    codes: &[],
    operations: &[],
    events: &[
        Event {
            wire: "document",
            client: "onDocument",
            doc: "The document or its selection changed.",
            payload: shape_of::<DocumentChanged>,
        },
        Event {
            wire: "runCommand",
            client: "onRunCommand",
            doc: "An agent asked to run one of Studio's commands.",
            payload: shape_of::<RunCommand>,
        },
        Event {
            wire: "playFocus",
            client: "onPlayFocus",
            doc: "The game in the viewport took or released keyboard focus.",
            payload: shape_of::<FocusChanged>,
        },
        Event {
            wire: "assets",
            client: "onAssets",
            doc: "The asset library changed.",
            payload: shape_of::<ShellChanged>,
        },
        Event {
            wire: "fileHover",
            client: "onFileHover",
            doc: "Files entered or left the window during a desktop drag.",
            payload: shape_of::<FileHover>,
        },
        Event {
            wire: "filesDropped",
            client: "onFilesDropped",
            doc: "Files were dropped on the window.",
            payload: shape_of::<FilesDropped>,
        },
        Event {
            wire: "imported",
            client: "onImported",
            doc: "Imported instances were placed in the document.",
            payload: shape_of::<Imported>,
        },
        Event {
            wire: "key",
            client: "onKey",
            doc: "A key was pressed or released.",
            payload: shape_of::<Key>,
        },
        Event {
            wire: "pointer",
            client: "onPointer",
            doc: "The pointer was pressed in the window.",
            payload: shape_of::<Pointer>,
        },
        Event {
            wire: "entityPicked",
            client: "onEntityPicked",
            doc: "An entity was picked in the viewport.",
            payload: shape_of::<PickedEntity>,
        },
        Event {
            wire: "referencePick",
            client: "onReferencePick",
            doc: "A reference picker changed state.",
            payload: shape_of::<super::reference_pick::PickState>,
        },
        Event {
            wire: "context",
            client: "onContextMenu",
            doc: "The viewport requested its context menu.",
            payload: shape_of::<ContextMenu>,
        },
        Event {
            wire: "scriptsChanged",
            client: "onScriptsChanged",
            doc: "Opened buffers may need to reload their text.",
            payload: shape_of::<ScriptsChanged>,
        },
        Event {
            wire: "process",
            client: "onProcess",
            doc: "A playtest process started or stopped.",
            payload: shape_of::<Process>,
        },
        Event {
            wire: "devices",
            client: "onDevices",
            doc: "Connected devices changed.",
            payload: shape_of::<ShellChanged>,
        },
        Event {
            wire: "closeRequested",
            client: "onCloseRequested",
            doc: "The platform requested that Studio close.",
            payload: shape_of::<ShellChanged>,
        },
        Event {
            wire: "recovery",
            client: "onRecovery",
            doc: "An unsaved recovery copy was found.",
            payload: shape_of::<Recovery>,
        },
        Event {
            wire: "codeRecovered",
            client: "onCodeRecovered",
            doc: "Recovery restored a Rust buffer's text.",
            payload: shape_of::<CodeRecovered>,
        },
        Event {
            wire: "diskChanged",
            client: "onDiskChanged",
            doc: "Files in the project changed on disk.",
            payload: shape_of::<DiskChanged>,
        },
        Event {
            wire: "menu",
            client: "onMenu",
            doc: "An item was chosen in the platform menu.",
            payload: shape_of::<Menu>,
        },
        Event {
            wire: "takeover",
            client: "onTakeover",
            doc: "Another Studio took over the project.",
            payload: shape_of::<ShellChanged>,
        },
        Event {
            wire: "projectChosen",
            client: "onProjectChosen",
            doc: "The project chooser returned a path.",
            payload: shape_of::<ProjectChosen>,
        },
        Event {
            wire: "tests",
            client: "onTests",
            doc: "The project test results changed.",
            payload: shape_of::<ShellChanged>,
        },
        Event {
            wire: "code",
            client: "onCode",
            doc: "The Rust workspace changed.",
            payload: shape_of::<ShellChanged>,
        },
        Event {
            wire: "assetsLanded",
            client: "onAssetsLanded",
            doc: "A background import wrote an asset.",
            payload: shape_of::<AssetsLanded>,
        },
        Event {
            wire: "toast",
            client: "onToast",
            doc: "The host raised a toast.",
            payload: shape_of::<Toast>,
        },
    ],
};
