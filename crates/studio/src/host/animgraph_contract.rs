use asterune_game_core::HostFailure;
use asterune_luau_contract::{
    AstraType, Clearable, Domain, Operation, Params, operation, shape_of,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::animgraph::request;
use super::{StudioHost, document_contract::read};
use crate::i18n::tr;

use super::animgraph::{Joint, RigSummary};

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Open {
    id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Create {
    template: Option<String>,
    name: Option<String>,
    parent: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct AddClip {
    name: Option<String>,
    sequence: Option<u64>,
    stock: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct AddedClip {
    sequence: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct FieldRequest {
    layer: String,
    state: String,
    path: Vec<usize>,
    cells: Option<usize>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Summary {
    id: u64,
    name: String,
    path: Option<String>,
    layers: usize,
    states: usize,
    parameters: usize,
    errors: usize,
    warnings: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Issue {
    error: bool,
    layer: Option<String>,
    state: Option<String>,
    transition: Option<usize>,
    message: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ClipEvent {
    name: String,
    value: String,
    time: f32,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Clip {
    name: String,
    sequence: u64,
    length: f32,
    looped: bool,
    tracks: usize,
    events: Vec<ClipEvent>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Template {
    key: String,
    name: String,
    detail: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Preset {
    key: String,
    name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Op {
    key: String,
    symbol: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Preview {
    rig: u64,
    rig_name: Option<String>,
    graph: u64,
    playing: bool,
    controls: bool,
    elapsed: f32,
    serial: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Model {
    open: Option<u64>,
    name: Option<String>,
    path: Option<String>,
    graph: Option<GraphDef>,
    issues: Option<Vec<Issue>>,
    clips: Option<Vec<Clip>>,
    graphs: Vec<Summary>,
    rigs: Vec<RigSummary>,
    rig: Option<u64>,
    joints: Option<Vec<Joint>>,
    templates: Vec<Template>,
    stock: Vec<String>,
    presets: Vec<Preset>,
    preview: Option<Preview>,
    ops: Option<Vec<Op>>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Leaf {
    clip: String,
    weight: f32,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct PlayDebug {
    state: String,
    progress: f32,
    length: f32,
    looped: bool,
    leaves: Vec<Leaf>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct LayerDebug {
    name: String,
    weight: f32,
    current: Option<PlayDebug>,
    source: Option<PlayDebug>,
    blend: f32,
    frozen: bool,
    transition: Option<usize>,
    travel: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ParamValue {
    name: String,
    value: f32,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct RootMotionDebug {
    position: [f32; 3],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Debug {
    layers: Vec<LayerDebug>,
    params: Vec<ParamValue>,
    root_motion: RootMotionDebug,
    events: Vec<PreviewEvent>,
    playing: bool,
    elapsed: f32,
    serial: u64,
}
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct GraphDef {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    parameters: Option<Vec<ParameterDef>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    masks: Option<Vec<MaskDef>>,
    layers: Vec<LayerDef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_motion: Option<RootMotion>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum RootMotion {
    Off,
    Extract,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum ParameterKind {
    Float,
    Int,
    Bool,
    Trigger,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ParameterDef {
    name: String,
    kind: ParameterKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum LayerBlend {
    Override,
    Additive,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct LayerDef {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    weight: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    blend: Option<LayerBlend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mask: Option<String>,
    machine: MachineDef,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct MachineDef {
    states: Vec<StateDef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transitions: Option<Vec<TransitionDef>>,
    /// Initial state of the layer. Defaults to the first state.
    #[serde(skip_serializing_if = "Option::is_none")]
    entry: Option<String>,
    /// Position of the Entry node in the graph editor.
    entry_at: [f32; 2],
    /// Position of the Any State node in the graph editor.
    any_at: [f32; 2],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum Playback {
    Auto,
    Loop,
    Once,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct StateDef {
    name: String,
    motion: Motion,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<f32>,
    /// A number parameter the speed is multiplied by.
    #[serde(skip_serializing_if = "Option::is_none")]
    speed_param: Option<String>,
    /// States (in any layer) that share a sync group keep their phase
    /// together: the heaviest leads, the rest follow.
    #[serde(skip_serializing_if = "Option::is_none")]
    sync: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    playback: Option<Playback>,
    at: [f32; 2],
    /// A Studio tint name ("blue", "green", …).
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Motion {
    Empty,
    Clip {
        clip: String,
    },
    #[serde(rename = "blend1d")]
    Blend1D {
        param: String,
        points: Vec<Point1D>,
    },
    #[serde(rename = "blend2d")]
    Blend2D {
        x: String,
        y: String,
        mode: Blend2DMode,
        points: Vec<Point2D>,
    },
    Direct {
        children: Vec<DirectChild>,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Point1D {
    at: f32,
    motion: Motion,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Point2D {
    at: [f32; 2],
    motion: Motion,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct DirectChild {
    param: String,
    motion: Motion,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum TransitionEase {
    Linear,
    Smooth,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct TransitionDef {
    /// The state it leaves. `None` is Any State: it can fire from wherever
    /// the layer is.
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    conditions: Option<Vec<Condition>>,
    /// Cross-fade length in seconds.
    duration: f32,
    /// Minimum normalized playback time before the transition can start. A value of 1 waits for one
    /// full loop.
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_time: Option<f32>,
    /// Normalized playback offset in the destination state.
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<f32>,
    /// Allows another transition to interrupt this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    interruptible: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ease: Option<TransitionEase>,
    /// Any State only: whether it may restart the state it goes to.
    #[serde(skip_serializing_if = "Option::is_none")]
    restart: Option<bool>,
    /// Kept but never taken.
    #[serde(skip_serializing_if = "Option::is_none")]
    muted: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum ConditionOp {
    IsTrue,
    IsFalse,
    Greater,
    Less,
    Equal,
    NotEqual,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Condition {
    param: String,
    op: ConditionOp,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct MaskDef {
    name: String,
    joints: Vec<MaskJoint>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct MaskJoint {
    joint: String,
    weight: f32,
    below: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum Blend2DMode {
    Cartesian,
    Directional,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum PreviewEvent {
    State {
        layer: String,
        from: Option<String>,
        to: String,
        at: f32,
        serial: u64,
    },
    Marker {
        layer: String,
        state: String,
        name: String,
        value: String,
        at: f32,
        serial: u64,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind")]
enum BlendField {
    #[serde(rename = "blend1d")]
    Blend1D {
        cells: usize,
        low: f32,
        high: f32,
        lanes: Vec<Vec<f32>>,
    },
    #[serde(rename = "blend2d")]
    Blend2D {
        cells: usize,
        low: [f32; 2],
        high: [f32; 2],
        grid: Vec<[f32; 2]>,
    },
    #[serde(rename = "clip")]
    Clip,
    #[serde(rename = "empty")]
    Empty,
    #[serde(rename = "direct")]
    Direct,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum EditOutcome {
    Done,
    Named { name: String },
    Names { names: Vec<String> },
    Index { index: usize },
}

/// Path from a layer state to a nested motion. Each index selects a blend child starting at zero.
/// An empty path selects the state motion.
#[derive(Deserialize, AstraType)]
struct MotionPath {
    layer: String,
    state: String,
    steps: Vec<usize>,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum MotionKind {
    Empty,
    Clip,
    #[serde(rename = "blend1d")]
    Blend1D,
    #[serde(rename = "blend2d")]
    Blend2D,
    Direct,
}

/// One field of a motion, named with its value.
#[derive(Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum MotionField {
    Clip { value: String },
    Param { value: String },
    X { value: String },
    Y { value: String },
    Mode { value: Blend2DMode },
}

/// Destination for the moved state.
#[derive(Deserialize, AstraType)]
struct StateMove {
    name: String,
    at: [f32; 2],
}

/// One edit to the open graph: one undo step. Indices count from zero. A
/// clearable field is left alone when absent and cleared by `false`.
#[derive(Deserialize, AstraType)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Edit {
    AddParameter {
        kind: Option<ParameterKind>,
        name: Option<String>,
    },
    RemoveParameter {
        name: String,
    },
    RenameParameter {
        name: String,
        to: String,
    },
    SetParameter {
        name: String,
        kind: Option<ParameterKind>,
        #[serde(default)]
        default: Clearable<f32>,
        #[serde(default)]
        min: Clearable<f32>,
        #[serde(default)]
        max: Clearable<f32>,
    },
    MoveParameter {
        name: String,
        to: usize,
    },
    AddLayer {
        name: Option<String>,
    },
    RemoveLayer {
        layer: String,
    },
    RenameLayer {
        layer: String,
        to: String,
    },
    SetLayer {
        layer: String,
        weight: Option<f32>,
        blend: Option<LayerBlend>,
        #[serde(default)]
        mask: Clearable<String>,
    },
    MoveLayer {
        layer: String,
        to: usize,
    },
    SetRootMotion {
        mode: RootMotion,
    },
    AddState {
        layer: String,
        name: Option<String>,
        motion: Option<Motion>,
        at: Option<[f32; 2]>,
    },
    DuplicateStates {
        layer: String,
        names: Vec<String>,
    },
    RemoveStates {
        layer: String,
        names: Vec<String>,
    },
    RenameState {
        layer: String,
        name: String,
        to: String,
    },
    MoveStates {
        layer: String,
        moves: Vec<StateMove>,
        #[serde(rename = "entryAt")]
        entry_at: Option<[f32; 2]>,
        #[serde(rename = "anyAt")]
        any_at: Option<[f32; 2]>,
    },
    AutoLayout {
        layer: String,
    },
    SetState {
        layer: String,
        name: String,
        speed: Option<f32>,
        #[serde(default, rename = "speedParam")]
        speed_param: Clearable<String>,
        #[serde(default)]
        sync: Clearable<String>,
        playback: Option<Playback>,
        #[serde(default)]
        color: Clearable<String>,
        #[serde(default)]
        note: Clearable<String>,
    },
    SetEntry {
        layer: String,
        name: String,
    },
    SetMotionKind {
        path: MotionPath,
        kind: MotionKind,
    },
    SetMotion {
        path: MotionPath,
        motion: Motion,
    },
    SetMotionField {
        path: MotionPath,
        field: MotionField,
    },
    AddPoint {
        path: MotionPath,
        clip: Option<String>,
        param: Option<String>,
        at: Option<Vec<f32>>,
    },
    SetPoint {
        path: MotionPath,
        index: usize,
        at: Option<Vec<f32>>,
        clip: Option<String>,
        speed: Option<f32>,
        param: Option<String>,
    },
    RemovePoint {
        path: MotionPath,
        index: usize,
    },
    AddTransition {
        layer: String,
        from: Option<String>,
        to: String,
    },
    SetTransition {
        layer: String,
        index: usize,
        duration: Option<f32>,
        #[serde(default, rename = "exitTime")]
        exit_time: Clearable<f32>,
        offset: Option<f32>,
        interruptible: Option<bool>,
        restart: Option<bool>,
        muted: Option<bool>,
        ease: Option<TransitionEase>,
    },
    RemoveTransitions {
        layer: String,
        indices: Vec<usize>,
    },
    MoveTransition {
        layer: String,
        index: usize,
        to: usize,
    },
    AddCondition {
        layer: String,
        index: usize,
        param: Option<String>,
    },
    SetCondition {
        layer: String,
        index: usize,
        condition: usize,
        param: Option<String>,
        test: Option<ConditionOp>,
        value: Option<f32>,
    },
    RemoveCondition {
        layer: String,
        index: usize,
        condition: usize,
    },
    AddMask {
        name: Option<String>,
        preset: Option<String>,
        layer: Option<String>,
    },
    RemoveMask {
        mask: String,
    },
    RenameMask {
        mask: String,
        to: String,
    },
    ApplyMaskPreset {
        mask: String,
        preset: String,
    },
    SetMaskJoint {
        mask: String,
        joint: String,
        remove: Option<bool>,
        #[serde(default)]
        weight: Clearable<f32>,
        below: Option<bool>,
    },
    ClearMask {
        mask: String,
    },
}

#[derive(Deserialize, AstraType)]
struct EditRequest {
    edit: Edit,
}

fn engine<W: Serialize, E: DeserializeOwned>(wire: &W) -> Result<E, String> {
    serde_json::to_value(wire)
        .and_then(serde_json::from_value)
        .map_err(|error| error.to_string())
}

fn patch<T>(field: Clearable<T>) -> request::Patch<T> {
    match field {
        Clearable::Keep => request::Patch::Keep,
        Clearable::Clear => request::Patch::Clear,
        Clearable::Set(value) => request::Patch::Set(value),
    }
}

fn text_patch(field: Clearable<String>, trim: bool) -> request::Patch<String> {
    match field {
        Clearable::Set(text) => {
            let text = if trim { text.trim().to_owned() } else { text };
            if text.is_empty() {
                request::Patch::Clear
            } else {
                request::Patch::Set(text)
            }
        }
        other => patch(other),
    }
}

fn coordinate(at: Option<Vec<f32>>) -> Result<Option<request::Coordinate>, String> {
    match at.as_deref() {
        None => Ok(None),
        Some(&[x]) => Ok(Some(request::Coordinate::Scalar(x))),
        Some(&[x, y]) => Ok(Some(request::Coordinate::Plane([x, y]))),
        Some(_) => Err("`at` holds one number or two".to_owned()),
    }
}

fn motion_path(path: MotionPath) -> request::MotionPath {
    request::MotionPath {
        layer: path.layer,
        state: path.state,
        steps: path.steps,
    }
}

fn preset(key: &str) -> Result<asterune_game_core::animation::MaskPreset, String> {
    asterune_game_core::animation::MaskPreset::from_name(key)
        .ok_or_else(|| tr!("animgraph.labels.not_mask_preset").to_string())
}

fn engine_edit(edit: Edit) -> Result<request::Edit, String> {
    use asterune_game_core::animation::ParameterKind as Kind;
    use request::Edit as E;
    Ok(match edit {
        Edit::AddParameter { kind, name } => {
            let kind: Kind = match kind {
                Some(kind) => engine(&kind)?,
                None => Kind::Float,
            };
            E::AddParameter {
                name: name.unwrap_or_else(|| kind.name().to_owned()),
                kind,
            }
        }
        Edit::RemoveParameter { name } => E::RemoveParameter { name },
        Edit::RenameParameter { name, to } => E::RenameParameter { name, to },
        Edit::SetParameter {
            name,
            kind,
            default,
            min,
            max,
        } => E::SetParameter {
            name,
            patch: request::ParameterPatch {
                kind: kind.as_ref().map(engine).transpose()?,
                default: patch(default),
                min: patch(min),
                max: patch(max),
            },
        },
        Edit::MoveParameter { name, to } => E::MoveParameter { name, to },
        Edit::AddLayer { name } => E::AddLayer {
            name: name.unwrap_or_else(|| "Layer".to_owned()),
        },
        Edit::RemoveLayer { layer } => E::RemoveLayer { layer },
        Edit::RenameLayer { layer, to } => E::RenameLayer { layer, to },
        Edit::SetLayer {
            layer,
            weight,
            blend,
            mask,
        } => E::SetLayer {
            layer,
            patch: request::LayerPatch {
                weight,
                blend: blend.as_ref().map(engine).transpose()?,
                mask: text_patch(mask, false),
            },
        },
        Edit::MoveLayer { layer, to } => E::MoveLayer { layer, to },
        Edit::SetRootMotion { mode } => E::SetRootMotion {
            mode: engine(&mode)?,
        },
        Edit::AddState {
            layer,
            name,
            motion,
            at,
        } => E::AddState {
            layer,
            name,
            motion: match motion {
                Some(motion) => engine(&motion)?,
                None => asterune_game_core::animation::Motion::Empty,
            },
            at,
        },
        Edit::DuplicateStates { layer, names } => E::DuplicateStates { layer, names },
        Edit::RemoveStates { layer, names } => E::RemoveStates { layer, names },
        Edit::RenameState { layer, name, to } => E::RenameState { layer, name, to },
        Edit::MoveStates {
            layer,
            moves,
            entry_at,
            any_at,
        } => E::MoveStates {
            layer,
            moves: moves.into_iter().map(|step| (step.name, step.at)).collect(),
            entry_at,
            any_at,
        },
        Edit::AutoLayout { layer } => E::AutoLayout { layer },
        Edit::SetState {
            layer,
            name,
            speed,
            speed_param,
            sync,
            playback,
            color,
            note,
        } => E::SetState {
            layer,
            name,
            patch: request::StatePatch {
                speed,
                speed_param: text_patch(speed_param, false),
                sync: text_patch(sync, true),
                playback: playback.as_ref().map(engine).transpose()?,
                color: text_patch(color, false),
                note: text_patch(note, true),
            },
        },
        Edit::SetEntry { layer, name } => E::SetEntry { layer, name },
        Edit::SetMotionKind { path, kind } => E::SetMotionKind {
            path: motion_path(path),
            kind: match kind {
                MotionKind::Empty => request::MotionKind::Empty,
                MotionKind::Clip => request::MotionKind::Clip,
                MotionKind::Blend1D => request::MotionKind::Blend1D,
                MotionKind::Blend2D => request::MotionKind::Blend2D,
                MotionKind::Direct => request::MotionKind::Direct,
            },
        },
        Edit::SetMotion { path, motion } => E::SetMotion {
            path: motion_path(path),
            motion: engine(&motion)?,
        },
        Edit::SetMotionField { path, field } => E::SetMotionField {
            path: motion_path(path),
            field: match field {
                MotionField::Clip { value } => request::MotionField::Clip(value),
                MotionField::Param { value } => request::MotionField::Param(value),
                MotionField::X { value } => request::MotionField::X(value),
                MotionField::Y { value } => request::MotionField::Y(value),
                MotionField::Mode { value } => request::MotionField::Mode(engine(&value)?),
            },
        },
        Edit::AddPoint {
            path,
            clip,
            param,
            at,
        } => E::AddPoint {
            path: motion_path(path),
            clip: clip.unwrap_or_default(),
            param: param.unwrap_or_default(),
            at: coordinate(at)?,
        },
        Edit::SetPoint {
            path,
            index,
            at,
            clip,
            speed,
            param,
        } => E::SetPoint {
            path: motion_path(path),
            index,
            patch: request::PointPatch {
                at: coordinate(at)?,
                clip,
                speed,
                param,
            },
        },
        Edit::RemovePoint { path, index } => E::RemovePoint {
            path: motion_path(path),
            index,
        },
        Edit::AddTransition { layer, from, to } => E::AddTransition { layer, from, to },
        Edit::SetTransition {
            layer,
            index,
            duration,
            exit_time,
            offset,
            interruptible,
            restart,
            muted,
            ease,
        } => E::SetTransition {
            layer,
            index,
            patch: request::TransitionPatch {
                duration,
                exit_time: patch(exit_time),
                offset,
                interruptible,
                restart,
                muted,
                ease: ease.as_ref().map(engine).transpose()?,
            },
        },
        Edit::RemoveTransitions { layer, indices } => E::RemoveTransitions { layer, indices },
        Edit::MoveTransition { layer, index, to } => E::MoveTransition { layer, index, to },
        Edit::AddCondition {
            layer,
            index,
            param,
        } => E::AddCondition {
            layer,
            index,
            param,
        },
        Edit::SetCondition {
            layer,
            index,
            condition,
            param,
            test,
            value,
        } => E::SetCondition {
            layer,
            index,
            condition,
            patch: request::ConditionPatch {
                param,
                op: test.as_ref().map(engine).transpose()?,
                value,
            },
        },
        Edit::RemoveCondition {
            layer,
            index,
            condition,
        } => E::RemoveCondition {
            layer,
            index,
            condition,
        },
        Edit::AddMask {
            name,
            preset: key,
            layer,
        } => E::AddMask {
            name: name.unwrap_or_else(|| "Mask".to_owned()),
            preset: key.as_deref().map(preset).transpose()?,
            layer,
        },
        Edit::RemoveMask { mask } => E::RemoveMask { name: mask },
        Edit::RenameMask { mask, to } => E::RenameMask { name: mask, to },
        Edit::ApplyMaskPreset { mask, preset: key } => E::ApplyMaskPreset {
            name: mask,
            preset: preset(&key)?,
        },
        Edit::SetMaskJoint {
            mask,
            joint,
            remove,
            weight,
            below,
        } => E::SetMaskJoint {
            mask,
            joint,
            remove: remove.unwrap_or(false),
            weight: patch(weight),
            below,
        },
        Edit::ClearMask { mask } => E::ClearMask { name: mask },
    })
}

fn within_f32(value: &Value) -> bool {
    match value {
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|number| (number as f32).is_finite()),
        Value::Array(items) => items.iter().all(within_f32),
        Value::Object(fields) => fields.values().all(within_f32),
        _ => true,
    }
}

fn edit(host: &StudioHost, payload: &Value) -> Result<Value, HostFailure> {
    let wire = "animgraph.edit";
    if !within_f32(payload) {
        return Err(HostFailure::malformed(
            wire,
            "Animation graph value exceeds the 32-bit float range".to_owned(),
        ));
    }
    let request: EditRequest = asterune_luau_contract::decode_request(payload)
        .map_err(|problem| HostFailure::malformed(wire, problem))?;
    let edit =
        engine_edit(request.edit).map_err(|problem| HostFailure::malformed(wire, problem))?;
    let mut answer = host
        .animgraph_edit(edit)
        .map_err(|problem| HostFailure::new("failed", problem))?;
    if answer.is_null() {
        answer = json!({});
    }
    answer["kind"] = json!(if answer.get("name").is_some() {
        "named"
    } else if answer.get("names").is_some() {
        "names"
    } else if answer.get("index").is_some() {
        "index"
    } else {
        "done"
    });
    let outcome: EditOutcome = read(wire, answer)?;
    Ok(asterune_luau_contract::encode_reply(&outcome))
}

#[derive(Serialize, Deserialize, AstraType)]
struct PreviewRequest {
    request: PreviewAction,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "action", rename_all = "camelCase")]
enum PreviewAction {
    Start {
        rig: Option<u64>,
    },
    Stop,
    Step {
        dt: f32,
    },
    Set {
        name: String,
        value: f32,
    },
    Fire {
        name: String,
    },
    CrossFade {
        layer: Option<String>,
        state: String,
        fade: Option<f32>,
    },
    Travel {
        layer: Option<String>,
        state: String,
    },
    LayerWeight {
        layer: Option<String>,
        weight: f32,
    },
    Pause {
        paused: Option<bool>,
    },
    Controls {
        on: Option<bool>,
    },
    Restart,
    Speed {
        speed: f32,
    },
}

fn preview(host: &StudioHost, payload: &Value) -> Result<Value, HostFailure> {
    let outcome: Option<Debug> = answer(
        host,
        "animgraph.preview",
        payload.get("request").unwrap_or(payload),
    )?;
    Ok(asterune_luau_contract::encode_reply(&outcome))
}

fn answer<T: DeserializeOwned>(
    host: &StudioHost,
    wire: &str,
    payload: &Value,
) -> Result<T, HostFailure> {
    read(
        wire,
        host.animgraph_invoke(wire, payload)
            .map_err(|problem| HostFailure::new("failed", problem))?,
    )
}

pub(crate) static ANIM_GRAPH: Domain<StudioHost, HostFailure> = Domain {
    name: "AnimGraph",
    doc: "Edits animation graphs and controls the live preview.",
    source: "crates/studio/src/host/animgraph_contract.rs",
    codes: &["malformed"],
    operations: &[
        operation!("animgraph.state" => "state", "Reads the graph editor.", () => Model,
            |host, ()| answer(host, "animgraph.state", &Value::Null), HostFailure::malformed),
        operation!("animgraph.open" => "open", "Opens a graph. Zero closes it.", Open => Model,
            |host, req: Open| answer(host, "animgraph.open", &json!(req)), HostFailure::malformed),
        operation!("animgraph.create" => "create", "Creates a graph from a template.", Create => Model,
            |host, req: Create| answer(host, "animgraph.create", &json!(req)), HostFailure::malformed),
        operation!("animgraph.addClip" => "addClip", "Adds a clip to the graph.", AddClip => AddedClip,
            |host, req: AddClip| answer(host, "animgraph.addClip", &json!(req)), HostFailure::malformed),
        operation!("animgraph.blendField" => "blendField", "Samples the weights of a blend.", FieldRequest => BlendField,
            |host, req: FieldRequest| answer(host, "animgraph.blendField", &json!(req)), HostFailure::malformed),
        Operation {
            wire: "animgraph.edit",
            client: "edit",
            doc: "Applies one graph edit.",
            params: EditRequest::params,
            reply: shape_of::<EditOutcome>,
            call: edit,
        },
        Operation {
            wire: "animgraph.preview",
            client: "preview",
            doc: "Drives a preview and reads its debug frame while it is running.",
            params: PreviewRequest::params,
            reply: shape_of::<Option<Debug>>,
            call: preview,
        },
    ],
    events: &[],
};
