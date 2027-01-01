use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{StudioHost, document_contract::read, selection::InstanceRef};

/// A task id stays distinct from a terrain or foliage instance id.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(transparent)]
#[astra(id = "TaskId")]
pub(super) struct TaskRef(u64);

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Box {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct PaletteEntry {
    pub name: String,
    /// The built-in material it is.
    pub base: String,
    pub label: String,
    pub swatch: [f64; 3],
    pub color: [f64; 3],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Ground {
    pub tiles: u64,
    pub bytes: u64,
    pub extents: Option<Box>,
    pub stamp: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Clipboard {
    pub size: [f64; 3],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Image {
    pub path: String,
    pub name: Option<String>,
    pub width: u64,
    pub height: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Images {
    pub heightmap: Option<Image>,
    pub colormap: Option<Image>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    pub exists: bool,
    pub id: Option<InstanceRef>,
    pub locked: bool,
    pub palette: Vec<PaletteEntry>,
    pub ground: Option<Ground>,
    pub clipboard: Option<Clipboard>,
    pub biomes: Vec<String>,
    pub images: Images,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Armed {
    pub armed: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Begin {
    pub label: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stroke {
    pub op: String,
    pub center: [f64; 3],
    pub radius: f64,
    pub shape: Option<String>,
    pub half_height: Option<f64>,
    pub yaw: Option<f64>,
    pub strength: Option<f64>,
    pub falloff: Option<f64>,
    pub material: Option<String>,
    pub from: Option<String>,
    pub auto_material: Option<bool>,
    pub plane_point: Option<[f64; 3]>,
    pub plane_normal: Option<[f64; 3]>,
    pub flatten_mode: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Changed {
    pub changed: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Ended {
    pub tiles: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Generate {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub seed: Option<u64>,
    pub biomes: Option<Vec<String>>,
    pub biome_size: Option<f64>,
    pub amplitude: Option<f64>,
    pub caves: Option<bool>,
    pub erosion: Option<f64>,
    pub sea_level: Option<f64>,
    pub background: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Import {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub material: Option<String>,
    pub background: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct RegionEdit {
    pub action: String,
    pub min: Option<[f64; 3]>,
    pub max: Option<[f64; 3]>,
    pub corner: Option<[f64; 3]>,
    pub paste_empty: Option<bool>,
    pub material: Option<String>,
    pub from: Option<String>,
    pub turns: Option<i64>,
    pub axis: Option<String>,
    pub background: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Task {
    pub task: Option<TaskRef>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Slot {
    pub slot: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct ClearImage {
    pub clear: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct MapRequest {
    pub size: Option<u64>,
    pub since: Option<String>,
    pub background: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Surface {
    pub name: String,
    pub label: String,
    pub share: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Point {
    pub point: [f64; 3],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Sample {
    pub material: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "status", rename_all = "camelCase")]
pub(super) enum Generation {
    Queued { pending: bool, task: TaskRef },
    Edited { changed: u64, note: Option<String> },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "status", rename_all = "camelCase")]
pub(super) enum Edit {
    Queued { pending: bool, task: TaskRef },
    Edited { changed: u64 },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "status", rename_all = "camelCase")]
pub(super) enum RegionOutcome {
    Queued { pending: bool, task: TaskRef },
    Copied { size: [f64; 3] },
    Edited { changed: u64 },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum Job {
    Idle,
    Running { progress: Option<f64> },
    Complete { message: Option<String> },
    Failed { error: Option<String> },
    Cancelled,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum ImageChoice {
    Idle,
    Cleared,
    Choosing { slot: String },
    Chosen { slot: String, image: Image },
    Failed { slot: String, error: String },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "status", rename_all = "camelCase")]
pub(super) enum MapReply {
    Unchanged {
        unchanged: bool,
    },
    Empty {
        empty: bool,
        stamp: Option<String>,
        size: Option<u64>,
    },
    Picture {
        size: u64,
        stamp: String,
        image: String,
        cols: u64,
        rows: u64,
        pixel: f64,
        min: [f64; 2],
        max: [f64; 2],
        low: f64,
        high: f64,
        contour: f64,
        surface: Vec<Surface>,
    },
}

/// A river, a lake, the sea, or an Object that shapes the ground along a
/// curve.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Feature {
    pub id: InstanceRef,
    /// `River`, `Lake`, `Sea`, `Flatten`, `Carve`, `Raise`, `Paint` or
    /// `Tunnel`.
    pub kind: String,
    pub name: String,
    pub enabled: bool,
    /// Metres: how high still water stands, how wide the rest are.
    pub size: f64,
    /// A lake the land does not hold.
    pub spills: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Layer {
    pub name: String,
    /// The built-in material it is.
    pub material: String,
    pub material_label: String,
    pub variant: Option<String>,
    pub color: [f64; 3],
    /// The colour is its own.
    pub tinted: bool,
    pub ruggedness: f64,
}

/// Material coverage ranges. Omitted ranges impose no limits.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Rule {
    pub material: String,
    pub over: Vec<String>,
    pub slope: Option<[f64; 2]>,
    pub height: Option<[f64; 2]>,
    pub flow: Option<[f64; 2]>,
    pub sediment: Option<[f64; 2]>,
    pub softness: f64,
    pub breakup: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Materials {
    pub layers: Vec<Layer>,
    pub rules: Vec<Rule>,
    /// The MaterialVariants a layer can wear.
    pub variants: Vec<LayerVariant>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct LayerVariant {
    pub name: String,
    /// The built-in material it is a look of.
    pub material: String,
}

/// Lake preview at the specified position.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Hollow {
    /// Predicted shoreline. Omitted where water cannot accumulate.
    pub shore: Option<Vec<[f64; 3]>>,
    pub depth: f64,
    /// Metres from one side to the other.
    pub across: f64,
    /// It looks like a hollow, but a side of it is open.
    pub open: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct SetRules {
    pub rules: Vec<Rule>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct SetLayer {
    pub name: String,
    pub was: Option<String>,
    pub material: String,
    pub variant: Option<String>,
    pub color: Option<[f64; 3]>,
    pub ruggedness: Option<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct LayerName {
    pub name: String,
}

pub(crate) static TERRAIN: Domain<StudioHost, HostFailure> = Domain {
    name: "Terrain",
    doc: "Edits terrain, selects source images and tracks terrain jobs.",
    source: "crates/studio/src/host/terrain_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("terrain.state" => "state", "Reads the terrain and its palette.", () => State,
            |host: &StudioHost, _: ()| host.terrain_answer("terrain.state", &Value::Null), HostFailure::malformed),
        operation!("terrain.arm" => "arm", "Hands the viewport pointer to the terrain editor.", Armed => Nothing,
            |host: &StudioHost, request: Armed| host.terrain_answer::<_, Value>("terrain.arm", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("terrain.beginStroke" => "beginStroke", "Begins an undoable stroke.", Begin => Nothing,
            |host: &StudioHost, request: Begin| host.terrain_answer::<_, Value>("terrain.beginStroke", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("terrain.stroke" => "stroke", "Stamps the brush.", Stroke => Changed,
            |host: &StudioHost, request: Stroke| host.terrain_answer("terrain.stroke", &request), HostFailure::malformed),
        operation!("terrain.endStroke" => "endStroke", "Ends the stroke.", () => Ended,
            |host: &StudioHost, _: ()| host.terrain_answer("terrain.endStroke", &Value::Null), HostFailure::malformed),
        operation!("terrain.generate" => "generate", "Generates a landscape.", Generate => Generation,
            |host: &StudioHost, request: Generate| host.terrain_answer("terrain.generate", &request), HostFailure::malformed),
        operation!("terrain.importHeightmap" => "importHeightmap", "Imports chosen images as terrain.", Import => Edit,
            |host: &StudioHost, request: Import| host.terrain_answer("terrain.importHeightmap", &request), HostFailure::malformed),
        operation!("terrain.region" => "region", "Edits or copies a region.", RegionEdit => RegionOutcome,
            |host: &StudioHost, request: RegionEdit| host.terrain_answer("terrain.region", &request), HostFailure::malformed),
        operation!("terrain.job" => "job", "Reads the progress of a terrain job.", Task => Job,
            |host: &StudioHost, request: Task| host.terrain_answer("terrain.job", &request), HostFailure::malformed),
        operation!("terrain.chooseImage" => "chooseImage", "Opens the image chooser.", Slot => Nothing,
            |host: &StudioHost, request: Slot| host.terrain_answer::<_, Value>("terrain.chooseImage", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("terrain.chosenImage" => "chosenImage", "Reads or clears a chosen image.", ClearImage => ImageChoice,
            |host: &StudioHost, request: ClearImage| host.terrain_answer("terrain.chosenImage", &request), HostFailure::malformed),
        operation!("terrain.map" => "map", "Reads or starts drawing the map.", MapRequest => MapReply,
            |host: &StudioHost, request: MapRequest| host.terrain_answer("terrain.map", &request), HostFailure::malformed),
        operation!("terrain.pick" => "pick", "The ground's material at a point.", Point => Option<Sample>,
            |host: &StudioHost, request: Point| host.terrain_answer("terrain.pick", &request), HostFailure::malformed),
        operation!("terrain.hollow" => "hollow", "The lake a point would hold.", Point => Hollow,
            |host: &StudioHost, request: Point| host.terrain_answer("terrain.hollow", &request), HostFailure::malformed),
        operation!("terrain.clear" => "clear", "Clears the entire terrain.", () => Nothing,
            |host: &StudioHost, _: ()| host.terrain_answer::<_, Value>("terrain.clear", &Value::Null).map(|_| Nothing), HostFailure::malformed),
        operation!("terrain.features" => "features", "The rivers, lakes and seas on the land, and the Objects that shape it.", () => Vec<Feature>,
            |host: &StudioHost, _: ()| host.terrain_answer("terrain.features", &Value::Null), HostFailure::malformed),
        operation!("terrain.materials" => "materials", "The terrain's own layers, and the rules that lay materials by themselves.", () => Materials,
            |host: &StudioHost, _: ()| host.terrain_answer("terrain.materials", &Value::Null), HostFailure::malformed),
        operation!("terrain.setRules" => "setRules", "Sets every rule, the later over the earlier.", SetRules => Materials,
            |host: &StudioHost, request: SetRules| host.terrain_answer("terrain.setRules", &request), HostFailure::malformed),
        operation!("terrain.setLayer" => "setLayer", "Adds a layer or updates the existing layer with the same name.", SetLayer => Materials,
            |host: &StudioHost, request: SetLayer| host.terrain_answer("terrain.setLayer", &request), HostFailure::malformed),
        operation!("terrain.removeLayer" => "removeLayer", "Removes a layer; its ground goes back to the material it was.", LayerName => Materials,
            |host: &StudioHost, request: LayerName| host.terrain_answer("terrain.removeLayer", &request), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn terrain_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let mut answer = self
            .terrain_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        let status = match wire {
            "terrain.generate" | "terrain.importHeightmap" | "terrain.region" => {
                Some(if answer.get("task").is_some() {
                    "queued"
                } else if answer.get("size").is_some() {
                    "copied"
                } else {
                    "edited"
                })
            }
            "terrain.map" => Some(if answer.get("unchanged").is_some() {
                "unchanged"
            } else if answer.get("empty").is_some() {
                "empty"
            } else {
                "picture"
            }),
            _ => None,
        };
        if let Some(status) = status {
            answer["status"] = Value::from(status);
        }
        read(wire, answer)
    }
}
