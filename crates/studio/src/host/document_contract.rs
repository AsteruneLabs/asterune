use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::StudioHost;

/// Top-level instance in Explorer.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Node {
    pub id: u64,
    pub name: String,
    pub class: String,
    pub children: u64,
    pub shared: bool,
    pub linked: bool,
    /// Instance of a scene supplied by a package.
    pub package_link: Option<bool>,
    pub in_linked: bool,
    pub broken_link: bool,
    pub error: Option<String>,
    /// Number of owned entities. Explorer omits individual entity rows.
    pub entities: Option<u64>,
}

/// Explorer row for an instance or one of its components.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TreeRow {
    pub id: u64,
    pub name: String,
    pub class: String,
    pub depth: u64,
    pub children: u64,
    /// Expansion state for a row with children.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    pub shared: bool,
    pub linked: bool,
    /// Instance of a scene supplied by a package.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_link: Option<bool>,
    pub in_linked: bool,
    /// True for local additions to a scene instance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<bool>,
    /// Save status of an additional open scene (`saved` or `unsaved`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beside: Option<String>,
    /// Dims rows outside the instance being edited in context.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimmed: Option<bool>,
    pub broken_link: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entities: Option<u64>,
    /// Composition icon and tint family.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<String>,
    /// Secondary text displayed beside the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Component, owning instance and enabled state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<bool>,
}

/// List update containing a run of existing rows indexed from 1 or a new or modified row.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum TreeStep {
    Keep { from: u64, count: u64 },
    Row { row: TreeRow },
}

/// Full Explorer rows, changes since `known` or an unchanged result.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Tree {
    pub key: String,
    #[serde(default)]
    pub same: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Vec<TreeStep>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<TreeRow>>,
}

/// Instances that display separate component rows.
#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ComponentRows {
    All,
    Selected,
    Off,
}

#[derive(Serialize, Deserialize, AstraType)]
struct TreeOf {
    open: Vec<u64>,
    known: Option<String>,
    components: Option<ComponentRows>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ChildrenOf {
    parent: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Ids {
    ids: Vec<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Id {
    id: u64,
}

/// Inspector cards for an instance outside the current selection.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PropertiesOf {
    pub name: String,
    pub class: String,
    pub groups: Vec<Value>,
}

/// True if the local core script differs from the bundled version.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CoreStatus {
    pub id: String,
    pub changed: bool,
    pub base_is_older: bool,
    /// True when a Rust game runs a local copy of the bundled core script.
    pub ejected: Option<bool>,
}

/// Prefab instance containing the selection.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrefabLink {
    pub copy: u64,
    pub copy_name: Option<String>,
    pub source: String,
    pub name: String,
    /// True when the selected item is a descendant of the prefab instance.
    pub inside: bool,
    /// The source is missing.
    pub missing: bool,
    /// Package that supplies the source scene.
    pub package: Option<String>,
}

/// Selection details used by menus and the ribbon.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Subject {
    pub class: String,
    pub count: u64,
    pub part: bool,
    /// Static, Dynamic, Kinematic or Mixed.
    pub physics: Option<String>,
    /// Parent body for a standalone collider.
    pub body: Option<u64>,
    pub script: bool,
    pub model: bool,
    pub service: bool,
    pub locked: bool,
    pub core_default: Option<CoreStatus>,
    pub core_tree: bool,
    /// Storage mode for a single instance (`folder` or `file`).
    pub stored_as: Option<String>,
    pub linked: bool,
    pub prefab: Option<PrefabLink>,
    /// True during in-context editing, regardless of the current selection.
    pub editing_in_context: Option<bool>,
    /// Package path such as `Shared/Combat`. Available only when the entire selection consists of
    /// scripts or folders under Server, Client or Shared.
    pub code: Option<Vec<String>>,
}

/// Core script removed from this place.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct CoreDefault {
    pub id: String,
    pub name: String,
    pub path: String,
}

/// Undo and redo labels and surviving instances created or modified by the undo step.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct History {
    pub undo: Option<String>,
    pub redo: Option<String>,
    pub subjects: Vec<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct CoreDefaults {
    pub deleted: Vec<CoreDefault>,
}

/// Local core script compared with the bundled version.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CoreDiff {
    pub id: String,
    pub name: String,
    pub base: String,
    pub current_default: String,
    pub current: String,
    pub diff: String,
    /// True if the bundled script changed after the local copy was created.
    pub engine_moved: Option<String>,
}

/// Script diagnostic.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Problem {
    pub id: u64,
    pub script: String,
    pub line: u64,
    pub text: String,
    pub incomplete: bool,
}

/// Script line containing a search match.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Hit {
    pub id: u64,
    pub script: String,
    pub class: Option<String>,
    pub path: Option<String>,
    pub line: u64,
    pub column: u64,
    pub text: String,
    /// Matched ranges in `text`, stored as `{from, to}` pairs.
    pub ranges: Vec<Vec<u64>>,
    pub count: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Found {
    pub rows: Vec<Hit>,
    pub truncated: bool,
    pub total: u64,
    pub scripts: u64,
    /// Invalid search pattern.
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Find {
    query: String,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    whole_word: bool,
    #[serde(default)]
    regex: bool,
    limit: Option<u64>,
}

/// Searchable instance metadata.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct IndexRow {
    pub id: u64,
    pub name: String,
    pub class: String,
    pub depth: u64,
    pub parent: u64,
    pub tags: Option<Vec<String>>,
    pub components: Option<Vec<String>>,
    /// Additional type filter for `is:` searches.
    pub is: Option<Vec<String>>,
    pub shared: Option<bool>,
    /// Icon and tint used in the Explorer tree.
    pub icon: Option<String>,
    pub tint: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum IndexStep {
    Keep { from: u64, count: u64 },
    Row { row: IndexRow },
}

/// Search index in Explorer order. Updates may include the full index, a delta or an unchanged
/// result.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Index {
    pub stamp: String,
    #[serde(default)]
    pub same: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Vec<IndexStep>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<IndexRow>>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Since {
    since: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct FoundScript {
    pub id: u64,
    pub name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct FoundPath {
    pub id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Chunk {
    chunk: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct PathOf {
    path: String,
}

/// Source text of a script, shader or Rust file.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Script {
    pub id: u64,
    pub name: String,
    pub class: String,
    pub source: String,
    pub disabled: bool,
    /// astra, wgsl, rust, toml or text.
    pub language: Option<String>,
    /// File contents on disk used when reloading an open tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<String>,
    /// Project-relative file path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// True for files outside the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Source {
    source: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Diagnostic {
    pub line: u64,
    pub message: String,
    pub incomplete: bool,
}

/// Transform of a selected instance at the start of a gizmo drag.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Transform {
    pub id: u64,
    pub position: Vec<f64>,
    pub rotation: Vec<f64>,
    pub size: Vec<f64>,
    /// True if the object has its own Geometry or Collider.
    pub shaped: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Label {
    label: String,
}

/// Changes applied by a gizmo drag.
#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
pub(crate) enum TransformProperty {
    Position,
    Rotation,
    Size,
}

/// New property value for one instance.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct TransformEdit {
    pub id: u64,
    pub value: Vec<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct TransformOf {
    name: TransformProperty,
    edits: Vec<TransformEdit>,
}

/// Class group in the Insert menu.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Family {
    pub id: String,
    pub label: String,
}

/// Insertable class and its destination.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct InsertClass {
    pub name: String,
    pub part: bool,
    pub family: String,
    /// Required parent.
    pub home: Option<String>,
    /// Current insertion destination.
    pub into: Option<String>,
    pub allowed: bool,
    /// Compatible with the current selection.
    pub specific: bool,
    pub reason: Option<String>,
}

/// Object preset available in the Insert menu.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Recipe {
    pub key: String,
    pub label: String,
    pub summary: String,
    pub icon: String,
    pub group: String,
    pub class: String,
}

/// Available insertions and their allowed parents.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Insertable {
    pub target: Option<u64>,
    pub into: Option<String>,
    /// Target instance class.
    pub class: Option<String>,
    pub families: Vec<Family>,
    pub classes: Vec<InsertClass>,
    pub recipes: Vec<Recipe>,
    /// Components compatible with the selection.
    pub components: Value,
    /// Scenes available for instantiation.
    pub scenes: Vec<InsertScene>,
}

/// Insertable scene from the project or a package.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct InsertScene {
    pub key: String,
    pub name: String,
    /// Name of the owning package.
    pub package: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Target {
    target: Option<u64>,
}

/// Instance attribute.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Attribute {
    pub name: String,
    pub kind: String,
    pub value: Value,
    pub read_only: bool,
    /// Current target of the reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Value>,
    /// Accepted reference type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepts: Option<Value>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct MaybeId {
    id: Option<u64>,
}

/// Incoming instance references and the properties that hold them.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct User {
    pub id: u64,
    pub name: String,
    pub class: String,
    pub path: String,
    /// Property, component field or attribute (`@Name`) holding the reference.
    pub via: String,
}

/// Property being assigned and its accepted reference type.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PickArmed {
    pub id: u64,
    pub name: String,
    pub class: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct PickFor {
    id: u64,
    name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Pick {
    id: u64,
    #[serde(default)]
    exact: bool,
}

/// Identifies a component and its owning instance.
#[derive(Serialize, Deserialize, AstraType)]
struct ComponentRow {
    id: u64,
    name: String,
}

/// Drop position and surface normal.
#[derive(Serialize, Deserialize, AstraType)]
struct SurfaceAt {
    point: [f32; 3],
    normal: Option<[f32; 3]>,
}

/// Size or position during a drag. Values use `udim2` (`[xs, xo, ys, yo]`), `udim` (`[s, o]`) or
/// `int`.
#[derive(Serialize, Deserialize, AstraType)]
struct GuiEdit {
    id: u64,
    name: String,
    udim2: Option<Vec<f64>>,
    udim: Option<Vec<f64>>,
    int: Option<i64>,
}

#[derive(Serialize, Deserialize, AstraType)]
enum PhysicsName {
    Static,
    Dynamic,
    Kinematic,
}

#[derive(Serialize, Deserialize, AstraType)]
enum BooleanName {
    Union,
    Subtract,
    Intersect,
}

/// Supported document commands and their arguments. Commands use the supplied `id` or `ids` and
/// otherwise target the selection.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "command", rename_all = "camelCase")]
enum Command {
    Undo,
    Redo,
    Delete {
        #[serde(rename = "withDependents")]
        with_dependents: Option<bool>,
    },
    #[serde(rename_all = "camelCase")]
    RemoveComponentRows {
        rows: Vec<ComponentRow>,
        with_dependents: Option<bool>,
    },
    ComponentDependents {
        id: u64,
        name: String,
    },
    Copy,
    Cut,
    Paste {
        clipboard: Option<u64>,
        overwrite: Option<bool>,
    },
    Duplicate,
    CopyComponents {
        rows: Vec<ComponentRow>,
    },
    CutComponents {
        rows: Vec<ComponentRow>,
    },
    PasteComponents {
        id: Option<u64>,
        ids: Option<Vec<u64>>,
        clipboard: Option<u64>,
        overwrite: Option<bool>,
    },
    SetComponentEnabled {
        id: u64,
        name: String,
        on: Option<bool>,
    },
    InsertScene {
        key: String,
        parent: Option<u64>,
        surface: Option<SurfaceAt>,
        snap: Option<f64>,
    },
    Unlink,
    Group,
    Ungroup,
    Lock {
        value: Option<bool>,
    },
    Physics {
        mode: Option<PhysicsName>,
    },
    Transform {
        name: TransformProperty,
        edits: Vec<TransformEdit>,
    },
    SetProperty {
        id: u64,
        name: String,
        value: Value,
    },
    SetSelectionProperty {
        name: String,
        value: Value,
    },
    Rename {
        id: u64,
        name: String,
    },
    Reparent {
        id: u64,
        parent: u64,
    },
    #[serde(rename_all = "camelCase")]
    Insert {
        class: String,
        parent: Option<u64>,
        surface: Option<SurfaceAt>,
        snap: Option<f64>,
        gui_drop: Option<Value>,
    },
    #[serde(rename_all = "camelCase")]
    InsertObject {
        recipe: Option<String>,
        shape: Option<String>,
        with: Option<Vec<String>>,
        name: Option<String>,
        size: Option<[f64; 3]>,
        physics: Option<PhysicsName>,
        parent: Option<u64>,
        surface: Option<SurfaceAt>,
        snap: Option<f64>,
        gui_drop: Option<Value>,
    },
    ImportModel {
        key: String,
        background: Option<bool>,
        surface: Option<SurfaceAt>,
        snap: Option<f64>,
        options: Option<super::import_contract::Options>,
    },
    ImportFile {
        path: String,
    },
    UseAsset {
        path: String,
        ids: Option<Vec<u64>>,
    },
    TryOn {
        path: String,
        ids: Option<Vec<u64>>,
    },
    TryProperties {
        sets: Vec<PropertySet>,
    },
    TryOff {
        keep: bool,
    },
    AddComponent {
        name: Option<String>,
        names: Option<Vec<String>>,
        id: Option<u64>,
        ids: Option<Vec<u64>>,
    },
    #[serde(rename_all = "camelCase")]
    RemoveComponent {
        name: String,
        id: Option<u64>,
        ids: Option<Vec<u64>>,
        with_dependents: Option<bool>,
    },
    ResetComponent {
        name: String,
        id: Option<u64>,
        ids: Option<Vec<u64>>,
    },
    TransferComponent {
        from: u64,
        name: String,
        to: Vec<u64>,
        copy: Option<bool>,
    },
    NewComponent {
        name: String,
    },
    AddAttribute {
        name: String,
        value: Value,
        colour: Option<bool>,
        id: Option<u64>,
        ids: Option<Vec<u64>>,
    },
    SetAttribute {
        name: String,
        value: Value,
        colour: Option<bool>,
        id: Option<u64>,
        ids: Option<Vec<u64>>,
    },
    RemoveAttribute {
        name: String,
        id: Option<u64>,
        ids: Option<Vec<u64>>,
    },
    CreateReference {
        id: u64,
        name: String,
        class: String,
    },
    ExtractShader {
        id: u64,
    },
    DropToFloor,
    GuiTransform {
        edits: Vec<GuiEdit>,
    },
    ApplyFix {
        id: u64,
        key: String,
    },
    #[serde(rename = "core.reset")]
    CoreReset {
        id: Option<u64>,
    },
    #[serde(rename = "core.restore")]
    CoreRestore {
        id: String,
    },
    #[serde(rename = "curve.addPoint")]
    CurveAddPoint {
        id: Option<u64>,
        after: Option<u64>,
    },
    #[serde(rename = "curve.removePoint")]
    CurveRemovePoint {
        id: Option<u64>,
        index: u64,
    },
    #[serde(rename = "curve.movePoint")]
    CurveMovePoint {
        id: Option<u64>,
        index: u64,
        part: Option<String>,
        position: Vec<f64>,
        world: Option<bool>,
        broken: Option<bool>,
    },
    #[serde(rename = "curve.setPoint")]
    CurveSetPoint {
        id: Option<u64>,
        index: u64,
        roll: Option<f64>,
        scale: Option<f64>,
        data: Option<f64>,
    },
    #[serde(rename = "curve.setClosed")]
    CurveSetClosed {
        id: Option<u64>,
        closed: bool,
    },
    #[serde(rename = "curve.setType")]
    CurveSetType {
        id: Option<u64>,
        r#type: String,
    },
    #[serde(rename = "curve.smooth")]
    CurveSmooth {
        id: Option<u64>,
    },
    #[serde(rename = "curve.sweep")]
    CurveSweep {
        id: Option<u64>,
        profile: String,
    },
    #[serde(rename = "curve.scatter")]
    CurveScatter {
        id: Option<u64>,
        template: u64,
        spacing: Option<f64>,
    },
    #[serde(rename = "curve.water")]
    CurveWater {
        id: Option<u64>,
        width: Option<f64>,
        depth: Option<f64>,
    },
    #[serde(rename = "curve.terrain")]
    CurveTerrain {
        id: Option<u64>,
        mode: String,
        width: Option<f64>,
        depth: Option<f64>,
        material: Option<String>,
    },
    #[serde(rename = "water.river")]
    WaterRiver {
        points: Vec<Vec<f64>>,
        width: Option<f64>,
    },
    #[serde(rename = "water.lake")]
    WaterLake {
        point: Vec<f64>,
    },
    #[serde(rename = "water.sea")]
    WaterSea {
        level: Option<f64>,
    },
    #[serde(rename = "terrain.stamp")]
    TerrainStamp {
        shape: String,
        point: Vec<f64>,
        size: Vec<f64>,
        seed: Option<u64>,
        image: Option<String>,
    },
    #[serde(rename = "water.lay")]
    #[serde(rename_all = "camelCase")]
    WaterLay {
        min: Option<Vec<f64>>,
        max: Option<Vec<f64>>,
        sea_level: Option<f64>,
        rivers: Option<u64>,
        least_land: Option<f64>,
        join: Option<bool>,
    },
    #[serde(rename = "geometry.combine")]
    GeometryCombine {
        operation: BooleanName,
        background: Option<bool>,
    },
    #[serde(rename = "geometry.separate")]
    GeometrySeparate {
        id: Option<u64>,
    },
    #[serde(rename = "geometry.makeEditable")]
    GeometryMakeEditable,
    #[serde(rename = "geometry.extrude")]
    GeometryExtrude {
        id: Option<u64>,
        faces: Option<Vec<u64>>,
        distance: Option<f64>,
    },
    #[serde(rename = "geometry.inset")]
    GeometryInset {
        id: Option<u64>,
        faces: Option<Vec<u64>>,
        amount: Option<f64>,
    },
    #[serde(rename = "geometry.bevel")]
    GeometryBevel {
        id: Option<u64>,
        edges: Option<Vec<[u64; 2]>>,
        width: Option<f64>,
        segments: Option<f64>,
        angle: Option<f64>,
    },
    #[serde(rename = "geometry.merge")]
    GeometryMerge {
        id: Option<u64>,
        vertices: Option<Vec<u64>>,
    },
    #[serde(rename = "geometry.mergeByDistance")]
    GeometryMergeByDistance {
        id: Option<u64>,
        distance: Option<f64>,
    },
    #[serde(rename = "geometry.move")]
    GeometryMove {
        id: Option<u64>,
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
    },
    #[serde(rename = "geometry.scale")]
    GeometryScale {
        id: Option<u64>,
        factor: Option<f64>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
    },
    #[serde(rename = "geometry.cut")]
    GeometryCut {
        id: Option<u64>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
        along: Option<f64>,
    },
    #[serde(rename = "geometry.flipFaces")]
    GeometryFlipFaces {
        id: Option<u64>,
        faces: Option<Vec<u64>>,
    },
    #[serde(rename = "geometry.deleteFaces")]
    GeometryDeleteFaces {
        id: Option<u64>,
        faces: Option<Vec<u64>>,
    },
    #[serde(rename = "geometry.fillHoles")]
    GeometryFillHoles {
        id: Option<u64>,
    },
    #[serde(rename = "geometry.setSmooth")]
    GeometrySetSmooth {
        id: Option<u64>,
        smooth: Option<bool>,
        faces: Option<Vec<u64>>,
    },
    #[serde(rename = "geometry.setSmoothingAngle")]
    GeometrySetSmoothingAngle {
        id: Option<u64>,
        angle: Option<f64>,
    },
    #[serde(rename = "geometry.projectUVs")]
    GeometryProjectUvs {
        id: Option<u64>,
        scale: Option<f64>,
    },
    #[serde(rename = "geometry.compact")]
    GeometryCompact {
        id: Option<u64>,
    },
    #[serde(rename = "uv.markSeams")]
    UvMarkSeams {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
        seam: Option<bool>,
    },
    #[serde(rename = "uv.unwrap")]
    UvUnwrap {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
        margin: Option<f64>,
    },
    #[serde(rename = "uv.pack")]
    UvPack {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
        margin: Option<f64>,
        rotate: Option<bool>,
    },
    #[serde(rename = "uv.transform")]
    UvTransform {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
        offset: Option<[f64; 2]>,
        angle: Option<f64>,
        scale: Option<[f64; 2]>,
        pivot: Option<[f64; 2]>,
    },
    #[serde(rename = "uv.align")]
    UvAlign {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
        axis: String,
        to: Option<String>,
    },
    #[serde(rename = "uv.straighten")]
    UvStraighten {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
    },
    #[serde(rename = "uv.stitch")]
    UvStitch {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
    },
    #[serde(rename = "uv.setDensity")]
    UvSetDensity {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
        density: Option<f64>,
        texture: Option<u32>,
        ids: Option<Vec<u64>>,
    },
    #[serde(rename = "uv.copyChannel")]
    UvCopyChannel {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
    },
    #[serde(rename = "uv.clearLightmap")]
    UvClearLightmap {
        id: Option<u64>,
        channel: Option<String>,
        faces: Option<Vec<u64>>,
        edges: Option<Vec<[u64; 2]>>,
        vertices: Option<Vec<u64>>,
    },
    #[serde(rename = "fracture.apply")]
    FractureApply {
        id: Option<u64>,
        pattern: Option<String>,
        pieces: Option<f64>,
        seed: Option<f64>,
        background: Option<bool>,
    },
    #[serde(rename = "fracture.preview")]
    FracturePreview {
        id: Option<u64>,
        position: Option<[f64; 3]>,
        amount: Option<f64>,
        seconds: Option<f64>,
    },
    #[serde(rename = "fracture.remove")]
    FractureRemove {
        id: Option<u64>,
    },
    #[serde(rename = "fracture.addPoint")]
    FractureAddPoint {
        id: Option<u64>,
        position: Option<[f64; 3]>,
        select: Option<bool>,
        within: Option<u64>,
    },
}

/// Result of the edit.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Outcome {
    Done,
    Changed {
        changed: bool,
    },
    Count {
        count: u64,
    },
    Made {
        id: u64,
    },
    Many {
        ids: Vec<u64>,
    },
    Created {
        created: Vec<u64>,
        #[serde(default)]
        changed: Vec<u64>,
    },
    Components {
        added: u64,
        brought: Vec<String>,
    },
    Physics {
        mode: PhysicsName,
    },
    Dependents {
        names: Vec<String>,
    },
    Imported {
        id: u64,
        objects: u64,
        name: String,
        summary: String,
    },
    ImportedFile {
        name: String,
        roots: Vec<u64>,
        instances: u64,
        into: Vec<String>,
    },
    Pending {
        task: u64,
    },
    #[serde(rename_all = "camelCase")]
    NeedsComponents {
        message: String,
        needed_by: Vec<String>,
        retry: Command,
    },
    Conflict {
        message: String,
        component: String,
        existing: Vec<u64>,
        retry: Command,
    },
}

const MAKES: &[&str] = &[
    "insertScene",
    "group",
    "insert",
    "insertObject",
    "newComponent",
    "core.restore",
    "curve.sweep",
    "curve.scatter",
    "curve.water",
    "curve.terrain",
    "water.river",
    "water.lake",
    "water.sea",
    "terrain.stamp",
];

fn outcome(name: &str, answer: Value) -> Result<Outcome, String> {
    let read = |value: Value| {
        serde_json::from_value::<Outcome>(value)
            .map_err(|problem| format!("{name} answered {problem}"))
    };
    let tagged = |kind: &str, mut fields: serde_json::Map<String, Value>| {
        fields.insert("kind".to_owned(), json!(kind));
        read(Value::Object(fields))
    };
    match answer {
        Value::Null => Ok(Outcome::Done),
        Value::Bool(changed) => Ok(Outcome::Changed { changed }),
        Value::Number(number) => {
            let value = number
                .as_u64()
                .ok_or_else(|| format!("{name} answered {number}"))?;
            Ok(if MAKES.contains(&name) {
                Outcome::Made { id: value }
            } else {
                Outcome::Count { count: value }
            })
        }
        Value::String(mode) => read(json!({ "kind": "physics", "mode": mode })),
        Value::Array(items) if items.iter().all(Value::is_string) => {
            read(json!({ "kind": "dependents", "names": items }))
        }
        Value::Array(items) => read(json!({ "kind": "many", "ids": items })),
        Value::Object(mut fields) => {
            if let Some(retry) = fields.remove("retry") {
                let mut command = retry
                    .get("payload")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                command.insert(
                    "command".to_owned(),
                    retry.get("command").cloned().unwrap_or(Value::Null),
                );
                fields.insert("retry".to_owned(), Value::Object(command));
                if let Some(existing) = fields.remove("conflict") {
                    fields.insert("existing".to_owned(), existing);
                    return tagged("conflict", fields);
                }
                return tagged("needsComponents", fields);
            }
            if let Some(Value::Bool(posed)) = fields.get("posed") {
                return Ok(Outcome::Changed { changed: *posed });
            }
            let kind = if fields.contains_key("pending") {
                fields.remove("pending");
                fields.remove("name");
                "pending"
            } else if fields.contains_key("created") {
                "created"
            } else if fields.contains_key("added") {
                "components"
            } else if let Some(count) = fields
                .get("removed")
                .or_else(|| fields.get("pasted"))
                .cloned()
            {
                return read(json!({ "kind": "count", "count": count }));
            } else if fields.contains_key("roots") {
                "importedFile"
            } else if fields.contains_key("objects") {
                "imported"
            } else if fields.contains_key("ids") {
                "many"
            } else if fields.contains_key("id") {
                "made"
            } else {
                return Err(format!("{name} answered {}", Value::Object(fields)));
            };
            tagged(kind, fields)
        }
    }
}

/// A command as `document.command` is asked it.
#[derive(Serialize, Deserialize, AstraType)]
struct CommandRequest {
    command: Command,
}

pub(super) fn read<T: DeserializeOwned>(wire: &str, answer: Value) -> Result<T, HostFailure> {
    serde_json::from_value(answer).map_err(|problem| {
        HostFailure::new(
            "unreadable",
            format!("{wire} returned an invalid response: {problem}"),
        )
    })
}

impl StudioHost {
    fn document_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = if wire.starts_with("references.") {
            self.references_invoke(wire, &payload)
        } else {
            self.document_invoke(wire, &payload)
        }
        .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }

    fn document_command(&self, request: Command) -> Result<Outcome, HostFailure> {
        let Ok(Value::Object(mut payload)) = serde_json::to_value(&request) else {
            return Err(HostFailure::new(
                "malformed",
                "Expected a command object".to_owned(),
            ));
        };
        let name = match payload.remove("command") {
            Some(Value::String(name)) => name,
            _ => {
                return Err(HostFailure::new(
                    "malformed",
                    "Missing or invalid command name".to_owned(),
                ));
            }
        };
        if let Some(Value::Object(options)) = payload.remove("options") {
            payload.extend(options);
        }
        payload.retain(|_, value| !value.is_null());
        let answer = self.command(&name, &Value::Object(payload));
        let answer = match (name.as_str(), answer) {
            ("insertScene", Err(error)) => Err(HostFailure::new("failed", self.refuse(&error))),
            (_, answer) => answer.map_err(|problem| HostFailure::new("failed", problem)),
        }?;
        outcome(&name, answer).map_err(|problem| HostFailure::new("unreadable", problem))
    }
}

pub(crate) static DOCUMENT: Domain<StudioHost, HostFailure> = Domain {
    name: "Document",
    doc: "Queries and edits the open place, including its instance tree, scripts and references.",
    source: "crates/studio/src/host/document_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("document.children" => "children", "Lists children of the specified instance. Omit the instance to list top-level entries.", ChildrenOf => Vec<Node>,
            |host: &StudioHost, request: ChildrenOf| host.document_answer("document.children", &request), HostFailure::malformed),
        operation!("document.tree" => "tree", "Returns Explorer rows in depth-first order with the rows in `open` expanded.", TreeOf => Tree,
            |host: &StudioHost, request: TreeOf| {
                let components = request.components.and_then(|rows| serde_json::to_value(rows).ok());
                Ok::<_, HostFailure>(host.tree_answer(
                    &request.open.into_iter().collect(),
                    request.known.as_deref(),
                    crate::host::ComponentRows::parse(components.as_ref().and_then(Value::as_str)),
                ))
            }, HostFailure::malformed),
        operation!("document.ancestors" => "ancestors", "Ancestors to expand to reveal `ids`.", Ids => Vec<u64>,
            |host: &StudioHost, request: Ids| host.document_answer("document.ancestors", &request), HostFailure::malformed),
        operation!("document.subject" => "subject", "Returns the current selection.", () => Subject,
            |host: &StudioHost, (): ()| host.document_answer("document.subject", &json!({})), HostFailure::malformed),
        operation!("document.coreDefaults" => "coreDefaults", "Lists core scripts deleted from the place.", () => CoreDefaults,
            |host: &StudioHost, (): ()| host.document_answer("document.coreDefaults", &json!({})), HostFailure::malformed),
        operation!("document.coreDiff" => "coreDiff", "Local core script compared with the bundled version.", Id => Option<CoreDiff>,
            |host: &StudioHost, request: Id| host.document_answer("document.coreDiff", &request), HostFailure::malformed),
        operation!("document.history" => "history", "Returns undo and redo labels and the instances affected by undo.", () => History,
            |host: &StudioHost, (): ()| host.document_answer("document.history", &json!({})), HostFailure::malformed),
        operation!("document.selectable" => "selectable", "Returns the targets of Select All.", () => Vec<u64>,
            |host: &StudioHost, (): ()| host.document_answer("document.selectable", &json!({})), HostFailure::malformed),
        operation!("document.findInScripts" => "findInScripts", "Searches all scripts for lines containing `query`.", Find => Found,
            |host: &StudioHost, request: Find| host.document_answer("document.findInScripts", &request), HostFailure::malformed),
        operation!("document.index" => "index", "Returns the full index in Explorer order, changes since the requested revision or an unchanged result.", Since => Index,
            |host: &StudioHost, request: Since| host.document_answer("document.index", &request), HostFailure::malformed),
        operation!("document.problems" => "problems", "Lists diagnostics for all scripts.", () => Vec<Problem>,
            |host: &StudioHost, (): ()| host.document_answer("document.problems", &json!({})), HostFailure::malformed),
        operation!("document.findScript" => "findScript", "Resolves a stack trace entry to its script.", Chunk => Option<FoundScript>,
            |host: &StudioHost, request: Chunk| host.document_answer("document.findScript", &request), HostFailure::malformed),
        operation!("document.findPath" => "findPath", "Resolves an instance path.", PathOf => Option<FoundPath>,
            |host: &StudioHost, request: PathOf| host.document_answer("document.findPath", &request), HostFailure::malformed),
        operation!("document.path" => "path", "Returns the full instance path, such as `World.Model.Script`.", Id => Option<String>,
            |host: &StudioHost, request: Id| host.document_answer("document.path", &request), HostFailure::malformed),
        operation!("document.source" => "source", "Returns the script source.", Id => Option<Script>,
            |host: &StudioHost, request: Id| host.document_answer("document.source", &request), HostFailure::malformed),
        operation!("document.analyze" => "analyze", "Checks source text for Astra diagnostics.", Source => Vec<Diagnostic>,
            |host: &StudioHost, request: Source| host.document_answer("document.analyze", &request), HostFailure::malformed),
        operation!("document.transforms" => "transforms", "Returns the initial transforms for a selection drag.", () => Vec<Transform>,
            |host: &StudioHost, (): ()| host.document_answer("document.transforms", &json!({})), HostFailure::malformed),
        operation!("document.beginTransform" => "beginTransform", "Groups subsequent drag changes into one undo step.", Label => Nothing,
            |host: &StudioHost, request: Label| host.document_answer::<_, Value>("document.beginTransform", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("document.endTransform" => "endTransform", "Closes the undo step for the drag.", () => Nothing,
            |host: &StudioHost, (): ()| host.document_answer::<_, Value>("document.endTransform", &json!({})).map(|_| Nothing), HostFailure::malformed),
        operation!("document.transform" => "transform", "Applies the current drag transforms.", TransformOf => Nothing,
            |host: &StudioHost, request: TransformOf| {
                let payload = serde_json::to_value(&request).unwrap_or(Value::Null);
                host.command("transform", &payload).map(|_| Nothing).map_err(|problem| HostFailure::new("failed", problem))
            }, HostFailure::malformed),
        operation!("document.insertable" => "insertable", "Available insertions and their allowed parents.", Target => Insertable,
            |host: &StudioHost, request: Target| host.document_answer("document.insertable", &request), HostFailure::malformed),
        operation!("document.attributes" => "attributes", "Returns the instance attributes.", MaybeId => Vec<Attribute>,
            |host: &StudioHost, request: MaybeId| host.document_answer("document.attributes", &request), HostFailure::malformed),
        operation!("document.propertiesOf" => "propertiesOf", "Returns the name, class and Inspector cards for any instance, including unselected ones.", Id => Option<PropertiesOf>,
            |host: &StudioHost, request: Id| host.document_answer("document.propertiesOf", &request), HostFailure::malformed),
        operation!("document.usedBy" => "usedBy", "Lists references to the instance.", Id => Vec<User>,
            |host: &StudioHost, request: Id| host.document_answer("document.usedBy", &request), HostFailure::malformed),
        operation!("references.beginPick" => "beginReferencePick", "Starts picking a target for a reference property and returns the accepted type.", PickFor => PickArmed,
            |host: &StudioHost, request: PickFor| host.document_answer("references.beginPick", &request), HostFailure::malformed),
        operation!("references.cancelPick" => "cancelReferencePick", "Cancels reference picking and returns true if a picker was active.", () => bool,
            |host: &StudioHost, (): ()| host.document_answer("references.cancelPick", &json!({})), HostFailure::malformed),
        operation!("references.pick" => "pickReference", "Submits an instance to the active reference picker and returns the result.", Pick => super::reference_pick::PickState,
            |host: &StudioHost, request: Pick| host.document_answer("references.pick", &request), HostFailure::malformed),
        operation!("document.command" => "command", "Executes a document edit and returns its result.", CommandRequest => Outcome,
            |host: &StudioHost, request: CommandRequest| host.document_command(request.command), HostFailure::malformed),
    ],
    events: &[],
};

/// Property name and preview value.
#[derive(Debug, Deserialize, Serialize, AstraType)]
pub(crate) struct PropertySet {
    pub(crate) name: String,
    pub(crate) value: Value,
}
