use std::cell::RefCell;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::DocumentView;
use crate::editor_view::gui_overlay::{GuiOverlay, InstanceRef};

type View = RefCell<DocumentView>;

/// The sizes, memory and owners of the world shown by the Entities panel.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub struct EntityWorld {
    pub entities: u64,
    pub archetypes: Vec<EntityArchetype>,
    pub chunks: u64,
    pub chunk_bytes: u64,
    pub spare_chunks: u64,
    pub cells: u64,
    pub cell_size: f32,
    pub components: Vec<EntityComponent>,
    pub owners: Vec<EntityOwner>,
    pub meshes: u64,
    pub phases: Vec<EntityPhase>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub struct EntityArchetype {
    pub components: Vec<String>,
    pub entities: u64,
    pub chunks: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub struct EntityComponent {
    pub name: String,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub struct EntityOwner {
    pub name: String,
    pub class: String,
    pub entities: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub struct EntityPhase {
    pub phase: String,
    pub ms: f32,
}

/// An entity as an editor shows it: where it is, the box it is drawn in,
/// its components, and the instance that owns it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct EntityInspection {
    pub index: u32,
    pub generation: u32,
    /// The instance that owns it (a Foliage, an Object with a spawner, a script's
    /// container), when it is one.
    pub owner: Option<InstanceRef>,
    /// The owner's name and class, when it is still there.
    #[serde(default)]
    pub owner_name: Option<String>,
    #[serde(default)]
    pub owner_class: Option<String>,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: f32,
    /// The box its mesh is drawn in, in the world: what an editor outlines.
    pub bounds: Option<EntityBounds>,
    pub components: Vec<InspectedComponent>,
    /// A Foliage's placement: which one, so an editor can change it.
    pub foliage: Option<FoliagePlacementRef>,
}

/// A box in the world: its centre, turn (a quaternion) and size.
#[derive(Serialize, Deserialize, AstraType)]
pub struct EntityBounds {
    pub centre: [f32; 3],
    pub rotation: [f32; 4],
    pub size: [f32; 3],
}

#[derive(Serialize, Deserialize, AstraType)]
pub struct InspectedComponent {
    pub name: String,
    /// One of the engine's (`Entity.Transform`), not a place's own.
    pub builtin: bool,
    pub fields: Vec<InspectedField>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub struct InspectedField {
    pub name: String,
    /// The value as text: `1.25, 0, -3.5` for a vector, `35°, 0°, 0°` for a
    /// turn, a variant's name, `#RRGGBB` for a colour.
    pub text: String,
    /// A colour field's colour (sRGB, 0-1), for a swatch.
    pub color: Option<[f32; 3]>,
}

/// Foliage placement associated with the entity.
#[derive(Serialize, Deserialize, AstraType)]
pub struct FoliagePlacementRef {
    pub id: InstanceRef,
    /// Storage location of the placement within a FoliageCell.
    pub cell: [i32; 2],
    pub row: u32,
    /// Foliage type index.
    pub kind: u32,
}

/// A point of the view (window pixels).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct At {
    pub x: f64,
    pub y: f64,
}

pub(crate) type Vector = Vec<f64>;

#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
pub(crate) enum Tool {
    Move,
    Rotate,
    Scale,
}

#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
pub(crate) enum Axis {
    X,
    Y,
    Z,
}

/// Gizmo movement constraint (axis, plane or screen).
#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "lowercase")]
pub(crate) enum HandleKind {
    Axis,
    Plane,
    Screen,
}

/// A screen point (the view's pixels).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}

/// A world point, as the readouts show it.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Place {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// A box on screen (the view's pixels).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewState {
    pub occupied: bool,
    /// Nothing shows yet, but it is on its way: the 3D view is being made.
    pub opening: bool,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub camera: Place,
    pub focus: Place,
    pub distance: f64,
    pub speed: f64,
    pub speed_multiplier: f64,
    pub orthographic: bool,
    pub grid: bool,
    pub markers: bool,
    pub guis: bool,
    pub colliders: bool,
    pub points: bool,
    /// Object count highlighted by the Stale results view.
    pub marked: usize,
    /// The instance a panel row points at, lit in the view.
    pub tree_hover: Option<u64>,
    /// The Show menu's other overlays.
    pub shown: Overlays,
    /// The camera preset it looks from, when it does.
    pub view: Option<String>,
    pub navigating: bool,
    pub hover: Option<u64>,
    /// Number of selected instances.
    pub selection_count: usize,
    /// Moves on whenever the selection changes: compared rather than the
    /// ids, which a whole place selected makes a hundred thousand of.
    pub selection_serial: u64,
    /// The selected camera rig's preview in the viewport's corner.
    #[serde(default)]
    pub rig_preview: Option<RigPreview>,
    /// The camera rig the view looks through (Pilot).
    #[serde(default)]
    pub pilot: Option<Piloted>,
}

/// The Show menu's overlays beyond the grid, icons, GUIs, colliders and points.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Overlays {
    pub bounds: bool,
    pub light_ranges: bool,
    pub sound_ranges: bool,
    pub nav_areas: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ShowOverlay {
    name: String,
    on: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct TagLimit {
    limit: Option<u64>,
}

/// A named Object's place on screen (the viewport's pixels).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct NameTag {
    pub id: u64,
    pub name: String,
    pub x: f64,
    pub y: f64,
}

/// A point or Bezier handle of a selected curve, on screen.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct CurveHandle {
    pub id: u64,
    pub index: u64,
    /// `point`, `in` or `out`.
    pub part: String,
    pub world: Vec<f64>,
    pub x: f64,
    pub y: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct CurvePlace {
    x: f64,
    y: f64,
    from: Vec<f64>,
    plane: Option<String>,
}

/// A Camera or camera rig the view can look through.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct LookTarget {
    pub id: u64,
    pub name: String,
    /// camera or rig.
    pub kind: String,
}

/// The Environment menu's editor-only light.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Look {
    /// The editor's neutral light and sky instead of the scene's.
    pub studio: bool,
    /// Degrees clockwise from -Z seen from above.
    pub sun_azimuth: f64,
    /// Degrees above the horizon.
    pub sun_elevation: f64,
    /// An equirectangular HDR file drawn as the sky ("" for the plain sky).
    pub hdr: String,
}

/// A camera rig's preview: the rig, and where its picture is in the
/// viewport (its pixels, from its top left).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct RigPreview {
    pub id: u64,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Piloted {
    pub id: u64,
    pub name: String,
}

/// Which rig to look through (none: the editor's camera again).
#[derive(Serialize, Deserialize, AstraType)]
struct PilotOf {
    id: Option<u64>,
}

/// Document properties that apply the piloted rig pose.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PilotEdit {
    pub id: u64,
    pub writes: Vec<PilotWrite>,
}

/// One property Pilot sets: a number, or three for a vector.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PilotWrite {
    pub name: String,
    pub value: Value,
}

/// Gizmo handle type and a position on the handle.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Handle {
    pub id: String,
    pub kind: HandleKind,
    pub axis: Option<Axis>,
    pub freedom: u64,
    pub x: f64,
    pub y: f64,
}

/// The gizmo as the interface needs it: the pivot (for the readout), the
/// transform a drag starts from, and its handles.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Gizmo {
    pub origin: Point,
    pub arm: f64,
    pub position: Vector,
    pub rotation: Vector,
    pub size: Vector,
    pub handles: Vec<Handle>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct GizmoFor {
    tool: Option<Tool>,
    #[serde(default)]
    local_axes: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct GizmoShown {
    tool: Option<Tool>,
    #[serde(default)]
    local_axes: bool,
    held: Option<String>,
}

/// An icon the view draws for an instance (a light, a sound).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Marker {
    pub id: u64,
    pub icon: String,
    pub x: f64,
    pub y: f64,
    pub selected: bool,
    pub hovered: bool,
}

/// A part's transform, as a drag starts from or ends with it.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PartTransform {
    pub id: u64,
    pub position: Vector,
    pub rotation: Vector,
    pub size: Vector,
}

/// A gizmo drag from where it started to where the pointer is now.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GizmoDrag {
    tool: Tool,
    handle: String,
    #[serde(default)]
    local_axes: bool,
    snap: Option<f64>,
    #[serde(default)]
    invert_snap: bool,
    position: Vector,
    rotation: Vector,
    size: Vector,
    /// Pointer travel since the press.
    x: f64,
    y: f64,
    /// Initial pointer position in window pixels. Keeps the grabbed point under the pointer.
    start_x: Option<f64>,
    start_y: Option<f64>,
    /// A turn's last unrounded degrees, so it keeps counting past half a
    /// turn.
    previous: Option<f64>,
    /// The parts it moves, as they were.
    objects: Option<Vec<PartTransform>>,
    /// Stop at what is in the way.
    #[serde(default)]
    collide: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct DragOf {
    drag: GizmoDrag,
}

/// Destination transform of a dragged part.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PartEdit {
    pub id: u64,
    pub position: Option<Vector>,
    pub rotation: Option<Vector>,
    pub size: Option<Vector>,
}

/// Accumulated change during the current drag.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct GizmoEdit {
    /// Pivot property affected by the drag (position, rotation or size).
    pub position: Option<Vector>,
    pub rotation: Option<Vector>,
    pub size: Option<Vector>,
    pub amount: f64,
    /// Along the second direction, for a plane drag.
    pub secondary: Option<f64>,
    /// A turn's unrounded degrees.
    pub raw: Option<f64>,
    pub edits: Vec<PartEdit>,
}

/// A GUI box gizmo handle under the pointer, and the cursor it shows.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct GuiHandle {
    pub name: String,
    pub cursor: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct GuiStart {
    handle: String,
    x: f64,
    y: f64,
    hit: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct GuiTo {
    x: f64,
    y: f64,
    snap: bool,
    even: bool,
}

/// One property a GUI drag writes.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct GuiEdit {
    pub id: u64,
    pub name: String,
    /// `{xScale, xOffset, yScale, yOffset}`.
    pub udim2: Option<Vector>,
    /// `{scale, offset}`.
    pub udim: Option<Vector>,
    pub int: Option<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct GuiDrag {
    pub edits: Vec<GuiEdit>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct DropAt {
    x: Option<f64>,
    y: Option<f64>,
}

/// Destination parent and insertion data for the dropped UI element.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Dropped {
    pub parent: u64,
    pub drop: Value,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Since {
    since: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Points {
    points: Vec<Vector>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Raycast {
    origin: Vector,
    direction: Vector,
    #[serde(default)]
    ignore: Vec<u64>,
    terrain: Option<bool>,
}

/// The first surface along a ray.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct RayHit {
    pub id: Option<u64>,
    pub point: Vector,
    pub normal: Vector,
    pub distance: f64,
    pub terrain: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct LookAt {
    eye: Vector,
    focus: Vector,
    #[serde(default)]
    now: bool,
}

/// The camera as a plugin reads it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Camera {
    pub eye: Vector,
    pub focus: Vector,
    pub right: Vector,
    pub up: Vector,
    pub forward: Vector,
    pub field_of_view: f64,
    pub orthographic: bool,
    pub distance: f64,
    pub size: Vector,
}

/// Camera position and viewing direction through a pixel.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Ray {
    pub origin: Vector,
    pub direction: Vector,
}

/// Terrain under a point of the view.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct TerrainHit {
    pub point: Vector,
    pub normal: Vector,
    pub material: String,
    pub distance: f64,
    /// There is no terrain there: this is the plane at height 0.
    pub ground: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
pub(crate) enum BrushShape {
    Sphere,
    Cube,
    Cylinder,
}

/// The terrain brush the view draws (none hides it).
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Brush {
    center: Option<Vector>,
    radius: Option<f64>,
    half_height: Option<f64>,
    shape: Option<BrushShape>,
    falloff: Option<f64>,
    strength: Option<f64>,
    color: Option<Vector>,
    yaw: Option<f64>,
    #[serde(default)]
    grid: bool,
    #[serde(default)]
    ground: bool,
}

/// The terrain region the view draws (none hides it).
#[derive(Serialize, Deserialize, AstraType)]
struct Region {
    min: Option<Vector>,
    max: Option<Vector>,
    color: Option<Vector>,
    opacity: Option<f64>,
    level: Option<f64>,
}

/// A river being drawn (no points hides it).
#[derive(Serialize, Deserialize, AstraType)]
struct Course {
    points: Option<Vec<Vector>>,
    width: Option<f64>,
    color: Option<Vector>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Corners {
    min: Vector,
    max: Vector,
    left: Option<f32>,
    right: Option<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Spot {
    x: f32,
    z: f32,
}

/// A mesh's cost to draw (`render::MeshFigures`).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct MeshFigures {
    pub triangles: u64,
    pub vertices: u64,
    /// Vertex and index buffers.
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct LodStats {
    /// The most levels any selected mesh has (1: drawn whole everywhere).
    pub levels: u64,
    /// The level drawn now, when every selected mesh draws the same one.
    pub level: Option<u64>,
    /// The level forced on every mesh.
    pub forced: Option<u64>,
    /// True if the LOD group disables levels.
    pub disabled: bool,
}

/// The selection's mesh stats.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MeshStats {
    pub objects: u64,
    /// At full detail.
    pub full: MeshFigures,
    /// As drawn now.
    pub drawn: MeshFigures,
    pub materials: u64,
    pub texture_bytes: u64,
    /// One Object: its size; more: the box around them all (metres).
    pub size: Vec<f64>,
    /// None while levels are still being made.
    pub lod: Option<LodStats>,
    /// Each kind of collider among them ("Exact", "Hull", "Box", "Primitive", "None").
    pub colliders: Vec<String>,
    /// The lightmap's texels, when there is one.
    pub lightmap: Option<Vec<u64>>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ForcedLod {
    level: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct TerrainInfo {
    pub chunks: u64,
    pub triangles: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct DragTo {
    x: f64,
    y: f64,
    snap: f64,
}

/// Placement of the selection on the target surface.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct SurfaceDrag {
    pub position: Vector,
    pub normal: Vector,
    pub edits: Vec<PartEdit>,
    pub amount: f64,
}

/// Insertion point on the surface under the pointer.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Placement {
    pub point: Vector,
    pub normal: Vector,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Scope {
    groups: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ElementAt {
    id: u64,
    x: f64,
    y: f64,
}

/// A mesh's face, vertex and edge under a point.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct MeshHit {
    pub face: u64,
    pub vertex: u64,
    pub edge: Vec<u64>,
    pub point: Vector,
}

#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
pub(crate) enum MeshMode {
    Vertex,
    Edge,
    Face,
}

/// What of a mesh is selected (none: nothing).
#[derive(Serialize, Deserialize, AstraType)]
struct MeshSelection {
    id: Option<u64>,
    mode: Option<MeshMode>,
    #[serde(default)]
    faces: Vec<u64>,
    #[serde(default)]
    edges: Vec<Vec<u64>>,
    #[serde(default)]
    vertices: Vec<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Entity {
    index: u64,
    generation: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Mark {
    bounds: Option<EntityBounds>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Marquee {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Preset {
    view: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Projection {
    orthographic: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct RenderView {
    view: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Shown {
    visible: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct PersonPointer {
    point: Vec<f32>,
    normal: Vec<f32>,
}

/// An Object another person is dragging, where it is now (a 3×4 column
/// matrix).
#[derive(Serialize, Deserialize, AstraType)]
struct PersonDrag {
    id: u64,
    transform: Vec<f32>,
}

/// Another person in a Collaborate project, as the view draws them.
#[derive(Serialize, Deserialize, AstraType)]
struct PersonMark {
    /// 0–255 each.
    colour: Vec<u8>,
    selection: Vec<u64>,
    pointer: Option<PersonPointer>,
    /// The Object under their pointer.
    hovered: Option<u64>,
    dragging: Vec<PersonDrag>,
    /// Their camera, drawn as their avatar.
    camera: Option<PersonCamera>,
    /// Avatar opacity from 0 to 1. Defaults to 1.
    opacity: Option<f32>,
    /// The avatar picked out: the pointer is on it.
    lit: Option<bool>,
    /// Avatar shape index. Wraps at the end and defaults to 0.
    shape: Option<u8>,
}

/// Remote camera position and orientation. Quaternion order is x, y, z, w and forward is −Z.
#[derive(Serialize, Deserialize, AstraType)]
struct PersonCamera {
    position: Vec<f32>,
    rotation: Vec<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct People {
    people: Vec<PersonMark>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Marked {
    stale: Vec<u64>,
    derived: Vec<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct On {
    on: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct TreeHover {
    id: Option<u64>,
    component: Option<String>,
}

/// A component row chosen in the Explorer.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct ComponentRow {
    pub id: u64,
    pub name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ComponentFocus {
    rows: Vec<ComponentRow>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct GuiGrid {
    step: f64,
}

/// Camera navigation settings.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Feel {
    pub turn_rate: f64,
    pub invert_y: bool,
    pub boost: f64,
    pub crawl: f64,
    pub zoom_to_pointer: bool,
    pub field_of_view: f64,
    /// The near clip plane, metres.
    pub near: f64,
    /// Editor draw distance in meters. Set to 0 to use the default.
    pub far: f64,
}

/// What to change of the feel (the rest stays).
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct FeelChange {
    turn_rate: Option<f64>,
    invert_y: Option<bool>,
    boost: Option<f64>,
    crawl: Option<f64>,
    zoom_to_pointer: Option<bool>,
    field_of_view: Option<f64>,
    near: Option<f64>,
    far: Option<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Speed {
    speed: Option<f64>,
    notches: Option<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Zoom {
    lines: f64,
}

fn ask<R: Serialize, T: DeserializeOwned>(
    view: &View,
    op: &str,
    request: &R,
) -> Result<T, HostFailure> {
    let payload = serde_json::to_value(request).unwrap_or(Value::Null);
    let answer = view
        .borrow_mut()
        .invoke(op, &payload)
        .map_err(|problem| HostFailure::new("failed", problem))?;
    serde_json::from_value(answer).map_err(|problem| {
        HostFailure::new(
            "unreadable",
            format!("viewport.{op} answered something unexpected: {problem}"),
        )
    })
}

fn done<R: Serialize>(view: &View, op: &str, request: &R) -> Result<Nothing, HostFailure> {
    let payload = serde_json::to_value(request).unwrap_or(Value::Null);
    view.borrow_mut()
        .invoke(op, &payload)
        .map_err(|problem| HostFailure::new("failed", problem))?;
    Ok(Nothing)
}

fn dropped(view: &View, request: DropAt) -> Result<Option<Dropped>, HostFailure> {
    let payload = serde_json::to_value(&request).unwrap_or(Value::Null);
    let answer = view
        .borrow_mut()
        .invoke("guiDrop", &payload)
        .map_err(|problem| HostFailure::new("failed", problem))?;
    let Some(parent) = answer.get("parent").and_then(Value::as_u64) else {
        return Ok(None);
    };
    Ok(Some(Dropped {
        parent,
        drop: answer,
    }))
}

pub(crate) static VIEWPORT: Domain<View, HostFailure> = Domain {
    name: "Viewport",
    doc: "Controls the document camera, picking, transform handles, terrain brushes and rendering.",
    source: "crates/engine/src/shell/document_view/contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("viewport.state" => "state", "The view as the interface reads it.", () => ViewState,
            |view: &View, (): ()| ask(view, "state", &()), HostFailure::malformed),
        operation!("viewport.gizmo" => "gizmo", "A tool's gizmo over the selection.", GizmoFor => Option<Gizmo>,
            |view: &View, request: GizmoFor| ask(view, "gizmo", &request), HostFailure::malformed),
        operation!("viewport.showGizmo" => "showGizmo", "Shows a tool's gizmo (none hides it), with the handle a drag holds.", GizmoShown => Option<Gizmo>,
            |view: &View, request: GizmoShown| ask(view, "showGizmo", &request), HostFailure::malformed),
        operation!("viewport.gizmoPick" => "gizmoPick", "The handle of the gizmo under a point.", At => Option<String>,
            |view: &View, request: At| ask(view, "gizmoPick", &request), HostFailure::malformed),
        operation!("viewport.markers" => "markers", "The icons the view draws.", () => Vec<Marker>,
            |view: &View, (): ()| ask(view, "markers", &()), HostFailure::malformed),
        operation!("viewport.markersKey" => "markersKey", "Hash of marker positions, visibility and highlights. Refresh markers only when the hash changes.", () => String,
            |view: &View, (): ()| ask(view, "markersKey", &()), HostFailure::malformed),
        operation!("viewport.gizmoDrag" => "gizmoDrag", "Current gizmo drag state.", DragOf => Option<GizmoEdit>,
            |view: &View, request: DragOf| ask(view, "gizmoDrag", &request.drag), HostFailure::malformed),
        operation!("viewport.guiHandleAt" => "guiHandleAt", "The GUI handle under a point.", At => Option<GuiHandle>,
            |view: &View, request: At| ask(view, "guiHandleAt", &request), HostFailure::malformed),
        operation!("viewport.guiBegin" => "guiBegin", "Starts a drag of a GUI handle: whether it did.", GuiStart => bool,
            |view: &View, request: GuiStart| ask(view, "guiBegin", &request), HostFailure::malformed),
        operation!("viewport.guiDrag" => "guiDrag", "The writes a GUI drag makes with the pointer here.", GuiTo => Option<GuiDrag>,
            |view: &View, request: GuiTo| ask(view, "guiDrag", &request), HostFailure::malformed),
        operation!("viewport.guiDrop" => "guiDrop", "Drop target for a UI element at this position.", DropAt => Option<Dropped>,
            |view: &View, request: DropAt| dropped(view, request), HostFailure::malformed),
        operation!("viewport.guiEnd" => "guiEnd", "Ends a GUI drag.", () => Nothing,
            |view: &View, (): ()| done(view, "guiEnd", &()), HostFailure::malformed),
        operation!("viewport.guiOverlay" => "guiOverlay", "GUI box gizmo geometry. Returns `same` if unchanged since `since` or `none` if hidden.", Since => Option<GuiOverlay>,
            |view: &View, request: Since| ask(view, "guiOverlay", &request), HostFailure::malformed),
        operation!("viewport.selectionRect" => "selectionRect", "The selection's box on screen.", () => Option<Rect>,
            |view: &View, (): ()| ask(view, "selectionRect", &()), HostFailure::malformed),
        operation!("viewport.project" => "project", "World points on screen (none behind the camera).", Points => Vec<Option<Vector>>,
            |view: &View, request: Points| ask(view, "project", &request), HostFailure::malformed),
        operation!("viewport.raycast" => "raycast", "The first surface along a world ray.", Raycast => Option<RayHit>,
            |view: &View, request: Raycast| ask(view, "raycast", &request), HostFailure::malformed),
        operation!("viewport.lookAt" => "lookAt", "Looks from an eye at a focus.", LookAt => Nothing,
            |view: &View, request: LookAt| done(view, "lookAt", &request), HostFailure::malformed),
        operation!("viewport.camera" => "camera", "The camera as a plugin reads it.", () => Camera,
            |view: &View, (): ()| ask(view, "camera", &()), HostFailure::malformed),
        operation!("viewport.ray" => "ray", "The ray under a point.", At => Option<Ray>,
            |view: &View, request: At| ask(view, "ray", &request), HostFailure::malformed),
        operation!("viewport.terrainHit" => "terrainHit", "Terrain under a point.", At => Option<TerrainHit>,
            |view: &View, request: At| ask(view, "terrainHit", &request), HostFailure::malformed),
        operation!("viewport.terrainRay" => "terrainRay", "The ray under a point, for terrain tools.", At => Option<Ray>,
            |view: &View, request: At| ask(view, "terrainRay", &request), HostFailure::malformed),
        operation!("viewport.terrainBrush" => "terrainBrush", "The terrain brush drawn (none hides it).", Brush => Nothing,
            |view: &View, request: Brush| done(view, "terrainBrush", &request), HostFailure::malformed),
        operation!("viewport.terrainRegion" => "terrainRegion", "The terrain region drawn (none hides it).", Region => Nothing,
            |view: &View, request: Region| done(view, "terrainRegion", &request), HostFailure::malformed),
        operation!("viewport.course" => "course", "A river being drawn: its places so far (none hides it).", Course => Nothing,
            |view: &View, request: Course| done(view, "course", &request), HostFailure::malformed),
        operation!("viewport.terrainFrame" => "terrainFrame", "Frames a box of terrain.", Corners => Nothing,
            |view: &View, request: Corners| done(view, "terrainFrame", &request), HostFailure::malformed),
        operation!("viewport.terrainSpot" => "terrainSpot", "Looks down at one spot of the land.", Spot => Nothing,
            |view: &View, request: Spot| done(view, "terrainSpot", &request), HostFailure::malformed),
        operation!("viewport.meshStats" => "meshStats", "Rendering cost of the selection. Omitted when nothing is selected.", () => Option<MeshStats>,
            |view: &View, (): ()| ask(view, "meshStats", &()), HostFailure::malformed),
        operation!("viewport.setForcedLod" => "setForcedLod", "Draws every mesh at one level of detail (none: as the game would).", ForcedLod => Nothing,
            |view: &View, request: ForcedLod| ask(view, "setForcedLod", &request), HostFailure::malformed),
        operation!("viewport.terrainInfo" => "terrainInfo", "Amount of terrain rendered.", () => TerrainInfo,
            |view: &View, (): ()| ask(view, "terrainInfo", &()), HostFailure::malformed),
        operation!("viewport.beginDrag" => "beginDrag", "Starts dragging the selection over surfaces: whether it did.", At => bool,
            |view: &View, request: At| ask(view, "beginDrag", &request), HostFailure::malformed),
        operation!("viewport.dragTo" => "dragTo", "Current placement of the dragged selection.", DragTo => Option<SurfaceDrag>,
            |view: &View, request: DragTo| ask(view, "dragTo", &request), HostFailure::malformed),
        operation!("viewport.endDrag" => "endDrag", "Ends a surface drag.", () => Nothing,
            |view: &View, (): ()| done(view, "endDrag", &()), HostFailure::malformed),
        operation!("viewport.placement" => "placement", "Returns the insertion point.", () => Option<Placement>,
            |view: &View, (): ()| ask(view, "placement", &()), HostFailure::malformed),
        operation!("viewport.setSelectionScope" => "setSelectionScope", "Whether clicks pick groups: what they do now.", Scope => bool,
            |view: &View, request: Scope| ask(view, "setSelectionScope", &request), HostFailure::malformed),
        operation!("viewport.pickElement" => "pickElement", "A mesh's face, vertex and edge under a point.", ElementAt => Option<MeshHit>,
            |view: &View, request: ElementAt| ask(view, "pickElement", &request), HostFailure::malformed),
        operation!("viewport.meshSelection" => "setMeshSelection", "Returns the selected mesh elements.", MeshSelection => Nothing,
            |view: &View, request: MeshSelection| done(view, "meshSelection", &request), HostFailure::malformed),
        operation!("viewport.frameSelection" => "frameSelection", "Frames the selection: whether there was one.", () => bool,
            |view: &View, (): ()| ask(view, "frameSelection", &()), HostFailure::malformed),
        operation!("viewport.frameAll" => "frameAll", "Frames everything: whether there was anything.", () => bool,
            |view: &View, (): ()| ask(view, "frameAll", &()), HostFailure::malformed),
        operation!("viewport.pickEntity" => "pickEntity", "The entity under a point, inspected.", At => Option<EntityInspection>,
            |view: &View, request: At| ask(view, "pickEntity", &request), HostFailure::malformed),
        operation!("viewport.inspectEntity" => "inspectEntity", "Current entity state in the edit view.", Entity => Option<EntityInspection>,
            |view: &View, request: Entity| ask(view, "inspectEntity", &request), HostFailure::malformed),
        operation!("viewport.entityReport" => "entityReport", "The edit view's entity world.", () => Option<EntityWorld>,
            |view: &View, (): ()| ask(view, "entityReport", &()), HostFailure::malformed),
        operation!("viewport.markEntity" => "markEntity", "Outlines an entity's box (none: no outline).", Mark => Nothing,
            |view: &View, request: Mark| done(view, "markEntity", &request), HostFailure::malformed),
        operation!("viewport.pickAt" => "pickAt", "Performs a point hit test.", At => Option<u64>,
            |view: &View, request: At| ask(view, "pickAt", &request), HostFailure::malformed),
        operation!("viewport.marquee" => "marquee", "Returns items inside the selection rectangle.", Marquee => Vec<u64>,
            |view: &View, request: Marquee| ask(view, "marquee", &request), HostFailure::malformed),
        operation!("viewport.setView" => "setView", "Looks from a preset (again: from the opposite side): which.", Preset => String,
            |view: &View, request: Preset| ask(view, "setView", &request), HostFailure::malformed),
        operation!("viewport.setProjection" => "setProjection", "Orthographic or perspective.", Projection => Nothing,
            |view: &View, request: Projection| done(view, "setProjection", &request), HostFailure::malformed),
        operation!("viewport.setRenderView" => "setRenderView", "One of the renderer's debug views: which.", RenderView => u64,
            |view: &View, request: RenderView| ask(view, "setRenderView", &request), HostFailure::malformed),
        operation!("viewport.setGrid" => "setGrid", "Shows the grid.", Shown => Nothing,
            |view: &View, request: Shown| done(view, "setGrid", &request), HostFailure::malformed),
        operation!("viewport.setMarkers" => "setMarkers", "Shows the icons.", Shown => Nothing,
            |view: &View, request: Shown| done(view, "setMarkers", &request), HostFailure::malformed),
        operation!("viewport.pilot" => "pilot", "Looks through a camera rig (none: the editor's camera again): whether it does.", PilotOf => bool,
            |view: &View, request: PilotOf| ask(view, "pilot", &request), HostFailure::malformed),
        operation!("viewport.pilotEdit" => "pilotEdit", "Returns rig changes needed to match camera movement since the previous query.", () => Option<PilotEdit>,
            |view: &View, (): ()| ask(view, "pilotEdit", &()), HostFailure::malformed),
        operation!("viewport.setPlayerView" => "setPlayerView", "Draws the view as the player sees it: whether it does.", On => bool,
            |view: &View, request: On| ask(view, "setPlayerView", &request), HostFailure::malformed),
        operation!("viewport.setShow" => "setShow", "Turns one of the Show menu's overlays on or off: all of them after.", ShowOverlay => Overlays,
            |view: &View, request: ShowOverlay| ask(view, "setShow", &request), HostFailure::malformed),
        operation!("viewport.curveHandles" => "curveHandles", "The selected curves' points and Bezier handles on screen.", () => Vec<CurveHandle>,
            |view: &View, (): ()| ask(view, "curveHandles", &()), HostFailure::malformed),
        operation!("viewport.curvePlace" => "curvePlace", "Returns the world position of a curve handle dragged from `from` to the specified window point.", CurvePlace => Option<Vec<f64>>,
            |view: &View, request: CurvePlace| ask(view, "curvePlace", &request), HostFailure::malformed),
        operation!("viewport.nameTags" => "nameTags", "Returns screen positions for nearby object labels, nearest first.", TagLimit => Vec<NameTag>,
            |view: &View, request: TagLimit| ask(view, "nameTags", &request), HostFailure::malformed),
        operation!("viewport.lookTargets" => "lookTargets", "The scene's Cameras and camera rigs, which the view can look through.", () => Vec<LookTarget>,
            |view: &View, (): ()| ask(view, "lookTargets", &()), HostFailure::malformed),
        operation!("viewport.look" => "look", "The Environment menu's editor-only light.", () => Look,
            |view: &View, (): ()| ask(view, "look", &()), HostFailure::malformed),
        operation!("viewport.setLook" => "setLook", "Sets the editor-only light (the scene's Environment is untouched): it after.", Look => Look,
            |view: &View, request: Look| ask(view, "setLook", &request), HostFailure::malformed),
        operation!("viewport.setColliders" => "setColliders", "Shows what collides.", Shown => Nothing,
            |view: &View, request: Shown| done(view, "setColliders", &request), HostFailure::malformed),
        operation!("viewport.setTreeHover" => "setTreeHover", "Lights the Explorer row under the pointer.", TreeHover => Nothing,
            |view: &View, request: TreeHover| done(view, "setTreeHover", &request), HostFailure::malformed),
        operation!("viewport.setPeople" => "setPeople", "Draws others in a Collaborate project: their selections and drags outlined, their cameras and pointers, each in their colour (empty: none).", People => Nothing,
            |view: &View, request: People| done(view, "setPeople", &request), HostFailure::malformed),
        operation!("viewport.setMarked" => "setMarked", "Outlines stale Objects amber and derived ones muted (both empty: none).", Marked => Nothing,
            |view: &View, request: Marked| done(view, "setMarked", &request), HostFailure::malformed),
        operation!("viewport.setPoints" => "setPoints", "Shows empty Objects as glyphs.", Shown => Nothing,
            |view: &View, request: Shown| done(view, "setPoints", &request), HostFailure::malformed),
        operation!("viewport.setComponentFocus" => "setComponentFocus", "The component rows chosen in the Explorer.", ComponentFocus => Nothing,
            |view: &View, request: ComponentFocus| done(view, "setComponentFocus", &request), HostFailure::malformed),
        operation!("viewport.setGuiGrid" => "setGuiGrid", "The grid GUI drags fall on.", GuiGrid => Nothing,
            |view: &View, request: GuiGrid| done(view, "setGuiGrid", &request), HostFailure::malformed),
        operation!("viewport.setGuis" => "setGuis", "Shows the document's GUIs.", Shown => Nothing,
            |view: &View, request: Shown| done(view, "setGuis", &request), HostFailure::malformed),
        operation!("viewport.setFeel" => "setFeel", "Updates camera navigation settings and returns the new values.", FeelChange => Feel,
            |view: &View, request: FeelChange| ask(view, "setFeel", &request), HostFailure::malformed),
        operation!("viewport.feel" => "feel", "Camera navigation settings.", () => Feel,
            |view: &View, (): ()| ask(view, "feel", &()), HostFailure::malformed),
        operation!("viewport.setSpeed" => "setSpeed", "Sets or adjusts camera fly speed and returns the resulting speed.", Speed => f64,
            |view: &View, request: Speed| ask(view, "setSpeed", &request), HostFailure::malformed),
        operation!("viewport.zoom" => "zoom", "Zooms by wheel lines.", Zoom => Nothing,
            |view: &View, request: Zoom| done(view, "zoom", &request), HostFailure::malformed),
        operation!("viewport.orbit" => "orbit", "Orbits by pointer travel.", At => Nothing,
            |view: &View, request: At| done(view, "orbit", &request), HostFailure::malformed),
        operation!("viewport.pan" => "pan", "Pans by pointer travel.", At => Nothing,
            |view: &View, request: At| done(view, "pan", &request), HostFailure::malformed),
    ],
    events: &[],
};
