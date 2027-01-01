use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::StudioHost;
use super::document_contract::read;

/// A file format Studio reads.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Format {
    pub label: String,
    pub extensions: Vec<String>,
    /// It can be read now (a bridged format needs Blender).
    pub available: bool,
    pub needs_blender: bool,
}

/// Blender, as Studio found it (it reads .blend, .fbx, .dae and .usd).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Blender {
    pub found: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    /// Instructions for making the tool discoverable.
    pub hint: Option<String>,
}

/// Model import settings.
#[derive(Clone, Default, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Options {
    pub scale: Option<f64>,
    /// Target length of the longest side.
    pub fit: Option<f64>,
    /// `file`, `material`, `object` or `single`.
    pub grouping: Option<String>,
    /// Rebuilds polygons into fewer, larger faces.
    pub rebuild: Option<bool>,
    /// `y`, `z` or `file`.
    pub up: Option<String>,
    pub materials: Option<bool>,
    pub anchored: Option<bool>,
    /// Enables collision for imported content.
    pub colliders: Option<bool>,
    pub skeleton: Option<bool>,
    pub animations: Option<bool>,
    /// Merge threshold in source file units. Defaults to a value based on model size.
    pub weld: Option<f64>,
    pub lights: Option<bool>,
    pub cameras: Option<bool>,
    pub emissive_lights: Option<bool>,
    pub emissive_light_scale: Option<f64>,
    pub max_surface_lights: Option<u64>,
    pub environment: Option<bool>,
}

/// Supported file types and default model import settings.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Capabilities {
    pub formats: Vec<Format>,
    /// Every extension the chooser offers.
    pub extensions: Vec<String>,
    pub defaults: Options,
    pub blender: Blender,
}

/// File picker status.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "stage", rename_all = "camelCase")]
#[allow(clippy::enum_variant_names)]
pub(crate) enum Chosen {
    Idle,
    Choosing,
    Chosen { paths: Vec<String> },
    Cancelled,
}

/// A file of an Import dialog row.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct RoutedFile {
    pub path: String,
    pub name: String,
    pub extension: String,
    pub bytes: f64,
    /// Library file type.
    pub kind: Option<String>,
}

/// One row of the Import dialog: `model`, `instances` (an .astx),
/// `material` (a set of maps), `assets` (the rest of the library files),
/// `plugin` or `unsupported`. Ids come from what the row holds.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Group {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub files: Vec<RoutedFile>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Routed {
    pub groups: Vec<Group>,
}

/// A model being read, as an Import dialog row shows it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub(crate) enum Job {
    Idle,
    Reading {
        path: String,
        name: String,
        bytes: f64,
        format: Option<String>,
        seconds: Option<f64>,
    },
    #[serde(rename_all = "camelCase")]
    Ready {
        path: String,
        name: String,
        bytes: f64,
        format: String,
        summary: String,
        objects: u64,
        faces: u64,
        triangles: u64,
        vertices: u64,
        materials: u64,
        textures: u64,
        texture_bytes: u64,
        bones: u64,
        rigged: bool,
        clips: u64,
        clips_in_file: u64,
        size: Vec<f64>,
        centre: Vec<f64>,
        rebuilt_from: u64,
        rebuilt_to: u64,
        lights: u64,
        lights_in_file: u64,
        surface_lights: u64,
        emissive_materials: u64,
        cameras: u64,
        cameras_in_file: u64,
        sun: bool,
        sun_in_file: bool,
        environment_map: Option<String>,
        environment_in_file: Option<String>,
        warnings: Vec<String>,
    },
    Failed {
        path: Option<String>,
        name: String,
        bytes: Option<f64>,
        error: String,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct Filter {
    label: String,
    extensions: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Choose {
    filters: Option<Vec<Filter>>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Route {
    paths: Vec<String>,
    claims: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Open {
    path: String,
    options: Option<Options>,
    key: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct StateOf {
    options: Option<Options>,
    key: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Key {
    key: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Path {
    path: String,
}

/// Contents imported from an Asterune file.
#[derive(Serialize, Deserialize, AstraType)]
struct Inserted {
    /// The file's name.
    name: String,
    /// The instances made at its top level.
    roots: Vec<u64>,
    /// Number of imported instances including descendants.
    instances: u64,
    /// The names of where they went.
    into: Vec<String>,
}

fn flat(options: Option<&Options>, rest: Value) -> Value {
    let mut payload =
        serde_json::to_value(options.cloned().unwrap_or_default()).unwrap_or(Value::Null);
    if let (Some(payload), Value::Object(rest)) = (payload.as_object_mut(), rest) {
        payload.retain(|_, value| !value.is_null());
        payload.extend(rest);
    }
    payload
}

pub(crate) static IMPORT: Domain<StudioHost, HostFailure> = Domain {
    name: "Import",
    doc: "Classifies selected files and tracks each model import until it is ready to insert.",
    source: "crates/studio/src/host/import_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("import.formats" => "formats", "Returns supported import formats and default settings.", () => Capabilities,
            |host: &StudioHost, (): ()| host.import_answer("import.formats", &Value::Null), HostFailure::malformed),
        operation!("import.choose" => "choose", "Opens the Import picker for multiple files supported by Studio or installed plugins.", Choose => Chosen,
            |host: &StudioHost, request: Choose| host.import_answer("import.choose", &request), HostFailure::malformed),
        operation!("import.chosen" => "chosen", "File picker status.", () => Chosen,
            |host: &StudioHost, (): ()| host.import_answer("import.chosen", &Value::Null), HostFailure::malformed),
        operation!("import.route" => "route", "Sorts files into the Import dialog's rows.", Route => Routed,
            |host: &StudioHost, request: Route| host.import_answer("import.route", &request), HostFailure::malformed),
        operation!("import.open" => "open", "Starts reading the model at `path` as the row `key`.", Open => Job,
            |host: &StudioHost, request: Open| {
                let payload = flat(request.options.as_ref(), serde_json::json!({ "path": request.path, "key": request.key }));
                let answer = host.import_invoke("import.open", &payload).map_err(|problem| HostFailure::new("failed", problem))?;
                read("import.open", answer)
            }, HostFailure::malformed),
        operation!("import.state" => "state", "Returns import progress for the model at row `key` with the specified `options`.", StateOf => Job,
            |host: &StudioHost, request: StateOf| {
                let payload = flat(request.options.as_ref(), serde_json::json!({ "key": request.key }));
                let answer = host.import_invoke("import.state", &payload).map_err(|problem| HostFailure::new("failed", problem))?;
                read("import.state", answer)
            }, HostFailure::malformed),
        operation!("import.close" => "close", "Releases one imported model or all imported models.", Key => Nothing,
            |host: &StudioHost, request: Key| host.import_answer::<_, Value>("import.close", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("import.insertFile" => "insertFile", "Inserts what an Asterune file holds: what came in.", Path => Inserted,
            |host: &StudioHost, request: Path| host.import_answer("import.insertFile", &request), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn import_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .import_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
