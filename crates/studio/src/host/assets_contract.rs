use std::collections::BTreeMap;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::StudioHost;
use super::document_contract::read;

/// Metadata for a single library asset.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asset {
    /// `image`, `audio` or `material`.
    pub kind: String,
    pub path: String,
    pub content_id: String,
    pub name: String,
    pub stem: String,
    pub folder: String,
    pub bytes: u64,
    pub id: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Number of slices in a 3D texture.
    pub depth: Option<u32>,
    pub base: Option<String>,
    pub tuning: Option<Value>,
    pub problem: Option<String>,
    /// Nonfatal issue with a usable asset.
    pub warning: Option<String>,
    /// Material maps in shading order.
    #[serde(default)]
    pub maps: Vec<String>,
    pub seconds: Option<f64>,
    pub channels: Option<u16>,
    pub sample_rate: Option<u32>,
    /// Last modification time in Unix seconds.
    pub modified: Option<u64>,
}

/// Optional icon and color for a folder.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct FolderStyle {
    pub icon: Option<String>,
    pub color: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct IndexProblem {
    pub reason: String,
}

/// Asset inventory and folder metadata.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Listing {
    pub root: String,
    pub assets: Vec<Asset>,
    pub folders: Vec<String>,
    /// Folder icons and colors keyed by path.
    #[serde(default)]
    pub styles: BTreeMap<String, FolderStyle>,
    /// Skipped files as `[path, reason]` pairs.
    pub skipped: Vec<Vec<String>>,
    pub truncated: bool,
    #[serde(default)]
    pub partial: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<Vec<String>>,
    pub materials: u64,
    pub max_materials: u64,
    pub bases: Vec<String>,
    pub index_problem: Option<IndexProblem>,
    #[serde(default)]
    pub entry_problems: Vec<Vec<String>>,
}

/// Progress and results for a batch of files being imported.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub(crate) enum Batch {
    Idle,
    Reading {
        purpose: String,
        done: u64,
        total: u64,
        seconds: f64,
        items: Vec<Value>,
    },
    Ready {
        purpose: String,
        done: u64,
        total: u64,
        seconds: f64,
        items: Vec<Value>,
        maps: Option<BTreeMap<String, u64>>,
        base: Option<String>,
        name: Option<String>,
    },
}

/// Imported files or the task ID for a background import.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Imported {
    #[serde(default)]
    pub pending: bool,
    pub task: Option<crate::tasks::TaskRef>,
    pub imported: Vec<Value>,
    pub failed: Vec<Value>,
}

/// Material created from a set of texture maps.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Material {
    pub path: String,
    pub content_id: String,
    pub notes: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Folder {
    pub folder: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Folders {
    pub folders: Vec<String>,
}

/// Destination path and number of updated references.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Moved {
    pub references: u64,
    pub to: String,
}

/// References to an asset.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct References {
    pub count: u64,
    pub scripts: u64,
    pub other_scenes: bool,
}

/// Property and script reference counts per asset.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Uses {
    pub properties: u64,
    pub scripts: u64,
}

/// Source of an asset reference.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct User {
    pub id: u64,
    pub name: String,
    pub class: String,
    pub property: Option<String>,
    pub script: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Users {
    pub path: String,
    pub users: Vec<User>,
    pub total: u64,
}

/// Current audio preview.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Audition {
    pub path: Option<String>,
    pub playing: bool,
    pub elapsed: Option<f64>,
    pub seconds: Option<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Waveform {
    pub peaks: Vec<f64>,
}

/// Built-in Studio asset.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Builtin {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Open {
    paths: Vec<String>,
    purpose: Option<String>,
    batch: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct BatchOf {
    batch: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct MakeFolder {
    folder: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Style {
    folder: String,
    icon: Option<String>,
    color: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Move {
    from: String,
    to: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Path {
    path: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct MaybePath {
    path: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Tune {
    path: String,
    base: Option<String>,
    #[serde(default, deserialize_with = "asterune_luau_contract::optional_map")]
    tuning: Option<BTreeMap<String, f64>>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Paths {
    paths: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Peaks {
    path: String,
    buckets: u64,
}

/// Library files to bring in, as the import dialog decided.
#[derive(Serialize, Deserialize, AstraType)]
struct CommitFiles {
    batch: Option<String>,
    at: Option<String>,
    folder: Option<String>,
    conflict: Option<String>,
    #[serde(default, deserialize_with = "asterune_luau_contract::optional_map")]
    names: Option<BTreeMap<String, String>>,
    skip: Option<Vec<u64>>,
    background: Option<bool>,
}

/// A material to make of a batch's maps.
#[derive(Serialize, Deserialize, AstraType)]
struct CommitMaterial {
    batch: Option<String>,
    at: Option<String>,
    folder: Option<String>,
    conflict: Option<String>,
    name: Option<String>,
    base: Option<String>,
    #[serde(default, deserialize_with = "asterune_luau_contract::optional_map")]
    maps: Option<BTreeMap<String, u64>>,
    #[serde(default, deserialize_with = "asterune_luau_contract::optional_map")]
    tuning: Option<BTreeMap<String, f64>>,
}

pub(crate) static ASSETS: Domain<StudioHost, HostFailure> = Domain {
    name: "Assets",
    doc: "Imports, organizes and previews assets. Tracks references when assets move.",
    source: "crates/studio/src/host/assets_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("assets.list" => "list", "Asset inventory and folder metadata.", () => Listing,
            |host: &StudioHost, (): ()| host.assets_answer("assets.list", &Value::Null), HostFailure::malformed),
        operation!("assets.open" => "open", "Starts reading a batch of files for import.", Open => Batch,
            |host: &StudioHost, request: Open| host.assets_answer("assets.open", &request), HostFailure::malformed),
        operation!("assets.state" => "state", "Returns the current import progress.", BatchOf => Batch,
            |host: &StudioHost, request: BatchOf| host.assets_answer("assets.state", &request), HostFailure::malformed),
        operation!("assets.close" => "close", "Releases one import batch or all batches if the ID is omitted.", BatchOf => Nothing,
            |host: &StudioHost, request: BatchOf| host.assets_answer::<_, Value>("assets.close", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("assets.commit" => "commit", "Imports the files in a prepared batch.", CommitFiles => Imported,
            |host: &StudioHost, request: CommitFiles| host.assets_answer("assets.commit", &request), HostFailure::malformed),
        operation!("assets.commitMaterial" => "commitMaterial", "Creates a material from the batch's texture maps.", CommitMaterial => Material,
            |host: &StudioHost, request: CommitMaterial| host.assets_answer("assets.commitMaterial", &request), HostFailure::malformed),
        operation!("assets.createFolder" => "createFolder", "Creates a folder and returns its path.", MakeFolder => Folder,
            |host: &StudioHost, request: MakeFolder| host.assets_answer("assets.createFolder", &request), HostFailure::malformed),
        operation!("assets.styleFolder" => "styleFolder", "Sets a folder's icon and color.", Style => Nothing,
            |host: &StudioHost, request: Style| host.assets_answer::<_, Value>("assets.styleFolder", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("assets.seedFolders" => "seedFolders", "Creates the default library folders.", () => Folders,
            |host: &StudioHost, (): ()| host.assets_answer("assets.seedFolders", &Value::Null), HostFailure::malformed),
        operation!("assets.builtins" => "builtins", "Lists built-in Studio assets.", () => Vec<Builtin>,
            |host: &StudioHost, (): ()| host.assets_answer("assets.builtins", &Value::Null), HostFailure::malformed),
        operation!("assets.references" => "references", "References to an asset.", Path => References,
            |host: &StudioHost, request: Path| host.assets_answer("assets.references", &request), HostFailure::malformed),
        operation!("assets.move" => "move", "Moves an asset and updates references to it.", Move => Moved,
            |host: &StudioHost, request: Move| host.assets_answer("assets.move", &request), HostFailure::malformed),
        operation!("assets.delete" => "delete", "Deletes an asset.", Path => Nothing,
            |host: &StudioHost, request: Path| host.assets_answer::<_, Value>("assets.delete", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("assets.tune" => "tune", "Updates the base material and its overrides.", Tune => Nothing,
            |host: &StudioHost, request: Tune| host.assets_answer::<_, Value>("assets.tune", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("assets.usage" => "usage", "Returns reference counts for each asset.", Paths => BTreeMap<String, Uses>,
            |host: &StudioHost, request: Paths| host.assets_answer("assets.usage", &request), HostFailure::malformed),
        operation!("assets.users" => "users", "Lists the sources that reference an asset.", Path => Users,
            |host: &StudioHost, request: Path| host.assets_answer("assets.users", &request), HostFailure::malformed),
        operation!("assets.reveal" => "reveal", "Opens the asset in the file manager. Defaults to the library folder.", MaybePath => Nothing,
            |host: &StudioHost, request: MaybePath| host.assets_answer::<_, Value>("assets.reveal", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("assets.audition" => "audition", "Previews an audio asset. Omit the path to stop playback.", MaybePath => Audition,
            |host: &StudioHost, request: MaybePath| host.assets_answer("assets.audition", &request), HostFailure::malformed),
        operation!("assets.waveform" => "waveform", "Returns peak amplitudes in `buckets` intervals.", Peaks => Waveform,
            |host: &StudioHost, request: Peaks| host.assets_answer("assets.waveform", &request), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn assets_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .assets_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
