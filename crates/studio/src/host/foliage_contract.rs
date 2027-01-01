use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{StudioHost, document_contract::read, selection::InstanceRef};

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Part {
    pub shape: u8,
    #[serde(rename = "shapeName")]
    pub shape_name: String,
    pub color: [f64; 3],
    pub size: [f64; 3],
    pub offset: [f64; 3],
    pub rotation: [f64; 4],
    pub turn: [f64; 3],
    pub sways: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct TypeSettings {
    pub name: String,
    pub shapes: Vec<Part>,
    pub density: f64,
    pub scale_min: f64,
    pub scale_max: f64,
    pub align: f64,
    pub wind: f64,
    pub cull_distance: f64,
    pub shadow_distance: f64,
    pub impostor_distance: f64,
    pub trunk_radius: f64,
    pub trunk_height: f64,
    pub template: String,
    pub mesh: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct TypePatch {
    pub name: Option<String>,
    pub shapes: Option<Vec<Part>>,
    pub density: Option<f64>,
    pub scale_min: Option<f64>,
    pub scale_max: Option<f64>,
    pub align: Option<f64>,
    pub wind: Option<f64>,
    pub cull_distance: Option<f64>,
    pub shadow_distance: Option<f64>,
    pub impostor_distance: Option<f64>,
    pub trunk_radius: Option<f64>,
    pub trunk_height: Option<f64>,
    pub template: Option<String>,
    pub mesh: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct PatchType {
    pub id: Option<InstanceRef>,
    pub index: u64,
    pub patch: TypePatch,
    pub coalesce: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct TypeRow {
    pub index: u64,
    pub name: String,
    pub density: f64,
    pub count: u64,
    pub color: [f64; 3],
    pub template_found: bool,
    pub mesh_found: bool,
    pub settings: TypeSettings,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Entry {
    pub id: InstanceRef,
    pub name: String,
    pub count: u64,
    pub cells: u64,
    pub locked: bool,
    pub stream_distance: f64,
    pub types: Vec<TypeRow>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Model {
    pub id: InstanceRef,
    pub name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    pub foliages: Vec<Entry>,
    pub target: Option<InstanceRef>,
    pub shapes: Vec<String>,
    pub templates: Vec<String>,
    pub model: Option<Model>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Id {
    pub id: InstanceRef,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Begin {
    pub id: Option<InstanceRef>,
    pub label: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stroke {
    pub op: String,
    pub center: [f64; 3],
    pub radius: f64,
    pub strength: Option<f64>,
    pub seed: Option<u64>,
    pub kind: Option<i64>,
    pub from: Option<i64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stamped {
    pub added: u64,
    pub removed: u64,
    pub changed: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Ended {
    pub cells: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct TypeIndex {
    pub id: Option<InstanceRef>,
    pub index: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Index {
    pub index: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct AddType {
    pub id: Option<InstanceRef>,
    pub preset: Option<String>,
    pub model: Option<InstanceRef>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Removed {
    pub removed: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct PlacementKey {
    pub id: Option<InstanceRef>,
    pub cell: [i64; 2],
    pub row: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct PlacementEdit {
    pub id: Option<InstanceRef>,
    pub cell: [i64; 2],
    pub row: u64,
    pub op: String,
    pub value: Option<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Found {
    pub found: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Placement {
    pub kind: u64,
    pub type_name: String,
    pub position: [f64; 3],
    pub turn: f64,
    pub lean: f64,
    pub scale: f64,
    pub scale_min: f64,
    pub scale_max: f64,
}

pub(crate) static FOLIAGE: Domain<StudioHost, HostFailure> = Domain {
    name: "Foliage",
    doc: "Edits foliage types and placements. Each brush stroke can be undone.",
    source: "crates/studio/src/host/foliage_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("foliage.state" => "state", "Reads the place's foliage and its types.", () => State,
            |host: &StudioHost, _: ()| host.foliage_answer("foliage.state", &Value::Null), HostFailure::malformed),
        operation!("foliage.create" => "create", "Adds a Foliage to the Workspace.", () => Id,
            |host: &StudioHost, _: ()| host.foliage_answer("foliage.create", &Value::Null), HostFailure::malformed),
        operation!("foliage.beginStroke" => "beginStroke", "Begins an undoable foliage stroke.", Begin => Id,
            |host: &StudioHost, request: Begin| host.foliage_answer("foliage.beginStroke", &request), HostFailure::malformed),
        operation!("foliage.stroke" => "stroke", "Stamps the foliage brush.", Stroke => Stamped,
            |host: &StudioHost, request: Stroke| host.foliage_answer("foliage.stroke", &request), HostFailure::malformed),
        operation!("foliage.endStroke" => "endStroke", "Ends the foliage stroke.", () => Ended,
            |host: &StudioHost, _: ()| host.foliage_answer("foliage.endStroke", &Value::Null), HostFailure::malformed),
        operation!("foliage.patchType" => "patchType", "Changes fields of the current type.", PatchType => Nothing,
            |host: &StudioHost, request: PatchType| host.foliage_answer::<_, Value>("foliage.patchType", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("foliage.addType" => "addType", "Adds a preset or model type.", AddType => Index,
            |host: &StudioHost, request: AddType| host.foliage_answer("foliage.addType", &request), HostFailure::malformed),
        operation!("foliage.duplicateType" => "duplicateType", "Duplicates a type.", TypeIndex => Index,
            |host: &StudioHost, request: TypeIndex| host.foliage_answer("foliage.duplicateType", &request), HostFailure::malformed),
        operation!("foliage.removeType" => "removeType", "Removes a type and its placements.", TypeIndex => Removed,
            |host: &StudioHost, request: TypeIndex| host.foliage_answer("foliage.removeType", &request), HostFailure::malformed),
        operation!("foliage.placement" => "placement", "Reads one placement.", PlacementKey => Option<Placement>,
            |host: &StudioHost, request: PlacementKey| host.foliage_answer("foliage.placement", &request), HostFailure::malformed),
        operation!("foliage.editPlacement" => "editPlacement", "Edits one placement.", PlacementEdit => Found,
            |host: &StudioHost, request: PlacementEdit| host.foliage_answer("foliage.editPlacement", &request), HostFailure::malformed),
        operation!("entities.clearPick" => "clearPick", "Clears the viewport entity pick.", () => Nothing,
            |host: &StudioHost, _: ()| host.foliage_answer::<_, Value>("entities.clearPick", &Value::Null).map(|_| Nothing), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn foliage_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = if wire == "entities.clearPick" {
            self.entities_invoke(wire, &payload)
        } else {
            self.foliage_invoke(wire, &payload)
        }
        .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
