use anyhow::{Result, anyhow};

use asterune_game_core::Payload;
use asterune_game_core::animation::{
    Blend2DMode, ConditionOp, LayerBlend, MaskPreset, Motion, ParameterKind, Playback, RootMotion,
    TransitionEase,
};

use serde_json::Value;

use crate::i18n::tr;

pub(crate) enum Patch<T> {
    Keep,
    Clear,
    Set(T),
}

impl<T> Patch<T> {
    pub(super) fn is_present(&self) -> bool {
        !matches!(self, Self::Keep)
    }
    pub(super) fn is_set(&self) -> bool {
        matches!(self, Self::Set(_))
    }
    pub(super) fn apply(self, target: &mut Option<T>) {
        match self {
            Self::Keep => {}
            Self::Clear => *target = None,
            Self::Set(value) => *target = Some(value),
        }
    }
}

pub(crate) struct MotionPath {
    pub layer: String,
    pub state: String,
    pub steps: Vec<usize>,
}

impl MotionPath {
    pub(super) fn parse(payload: &Value) -> Result<Self> {
        Ok(Self {
            layer: text(payload, "layer")?,
            state: text(payload, "state")?,
            steps: indices(payload, "path")?,
        })
    }
}

pub(crate) enum MotionKind {
    Empty,
    Clip,
    Blend1D,
    Blend2D,
    Direct,
}
pub(crate) enum MotionField {
    Clip(String),
    Param(String),
    X(String),
    Y(String),
    Mode(Blend2DMode),
}
pub(crate) enum Coordinate {
    Scalar(f32),
    Plane([f32; 2]),
}

pub(crate) struct ParameterPatch {
    pub kind: Option<ParameterKind>,
    pub default: Patch<f32>,
    pub min: Patch<f32>,
    pub max: Patch<f32>,
}
pub(crate) struct LayerPatch {
    pub weight: Option<f32>,
    pub blend: Option<LayerBlend>,
    pub mask: Patch<String>,
}
pub(crate) struct StatePatch {
    pub speed: Option<f32>,
    pub speed_param: Patch<String>,
    pub sync: Patch<String>,
    pub playback: Option<Playback>,
    pub color: Patch<String>,
    pub note: Patch<String>,
}
pub(crate) struct PointPatch {
    pub at: Option<Coordinate>,
    pub clip: Option<String>,
    pub speed: Option<f32>,
    pub param: Option<String>,
}
pub(crate) struct TransitionPatch {
    pub duration: Option<f32>,
    pub exit_time: Patch<f32>,
    pub offset: Option<f32>,
    pub interruptible: Option<bool>,
    pub restart: Option<bool>,
    pub muted: Option<bool>,
    pub ease: Option<TransitionEase>,
}
pub(crate) struct ConditionPatch {
    pub param: Option<String>,
    pub op: Option<ConditionOp>,
    pub value: Option<f32>,
}

pub(crate) enum Edit {
    AddParameter {
        kind: ParameterKind,
        name: String,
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
        patch: ParameterPatch,
    },
    MoveParameter {
        name: String,
        to: usize,
    },
    AddLayer {
        name: String,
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
        patch: LayerPatch,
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
        motion: Motion,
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
        moves: Vec<(String, [f32; 2])>,
        entry_at: Option<[f32; 2]>,
        any_at: Option<[f32; 2]>,
    },
    AutoLayout {
        layer: String,
    },
    SetState {
        layer: String,
        name: String,
        patch: StatePatch,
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
        clip: String,
        param: String,
        at: Option<Coordinate>,
    },
    SetPoint {
        path: MotionPath,
        index: usize,
        patch: PointPatch,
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
        patch: TransitionPatch,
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
        patch: ConditionPatch,
    },
    RemoveCondition {
        layer: String,
        index: usize,
        condition: usize,
    },
    AddMask {
        name: String,
        preset: Option<MaskPreset>,
        layer: Option<String>,
    },
    RemoveMask {
        name: String,
    },
    RenameMask {
        name: String,
        to: String,
    },
    ApplyMaskPreset {
        name: String,
        preset: MaskPreset,
    },
    SetMaskJoint {
        mask: String,
        joint: String,
        remove: bool,
        weight: Patch<f32>,
        below: Option<bool>,
    },
    ClearMask {
        name: String,
    },
}

fn indices(payload: &Value, key: &str) -> Result<Vec<usize>> {
    let values: &[Value] = match payload.get(key) {
        None => &[],
        Some(Value::Array(values)) => values,
        _ => return Err(anyhow!("`{key}` must be a list")),
    };
    values
        .iter()
        .map(|value| {
            value
                .as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| anyhow!("`{key}` must contain whole numbers"))
        })
        .collect()
}
fn text(payload: &Value, key: &str) -> Result<String> {
    Ok(payload.require().text(key)?.to_owned())
}

fn optional_number(payload: &Value, key: &str) -> Result<Option<f32>> {
    Ok(match number_patch(payload, key)? {
        Patch::Set(value) => Some(value),
        Patch::Keep | Patch::Clear => None,
    })
}
fn number_patch(payload: &Value, key: &str) -> Result<Patch<f32>> {
    match payload.get(key) {
        None => Ok(Patch::Keep),
        Some(Value::Null) | Some(Value::Bool(false)) => Ok(Patch::Clear),
        Some(_) => Ok(Patch::Set(payload.require().float(key)?)),
    }
}

pub(super) enum PreviewCommand {
    Start {
        rig: Option<asterune_game_core::instance::InstanceId>,
    },
    Stop,
    Step {
        dt: f32,
    },
    Control(PreviewControl),
}

pub(super) enum PreviewControl {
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
        fade: f32,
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

impl PreviewCommand {
    pub(super) fn parse(payload: &Value) -> Result<Self> {
        let layer = || payload.text("layer").map(str::to_owned);
        Ok(match payload.text("action").unwrap_or("step") {
            "start" => Self::Start {
                rig: payload.uint("rig"),
            },
            "stop" => Self::Stop,
            "step" => Self::Step {
                dt: payload.float("dt").unwrap_or(0.0),
            },
            "set" => Self::Control(PreviewControl::Set {
                name: text(payload, "name")?,
                value: match payload.get("value") {
                    Some(Value::Bool(value)) => f32::from(u8::from(*value)),
                    _ => payload.require().float("value")?,
                },
            }),
            "fire" => Self::Control(PreviewControl::Fire {
                name: text(payload, "name")?,
            }),
            "crossFade" => Self::Control(PreviewControl::CrossFade {
                layer: layer(),
                state: text(payload, "state")?,
                fade: optional_number(payload, "fade")?.unwrap_or(0.2),
            }),
            "travel" => Self::Control(PreviewControl::Travel {
                layer: layer(),
                state: text(payload, "state")?,
            }),
            "layerWeight" => Self::Control(PreviewControl::LayerWeight {
                layer: layer(),
                weight: payload.require().float("weight")?,
            }),
            "pause" => Self::Control(PreviewControl::Pause {
                paused: payload.boolean("paused"),
            }),
            "controls" => Self::Control(PreviewControl::Controls {
                on: payload.boolean("on"),
            }),
            "restart" => Self::Control(PreviewControl::Restart),
            "speed" => Self::Control(PreviewControl::Speed {
                speed: payload.require().float("speed")?,
            }),
            other => {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        "animgraph.errors.unknown_preview_action_other",
                        other = other
                    )
                ));
            }
        })
    }
}

pub(super) struct NewGraph {
    pub template: asterune_game_core::animation::GraphTemplate,
    pub parent: Option<asterune_game_core::instance::InstanceId>,
    pub name: String,
}

impl NewGraph {
    pub(super) fn parse(payload: &Value) -> Self {
        use asterune_game_core::animation::GraphTemplate;
        let template = payload
            .text("template")
            .and_then(GraphTemplate::from_key)
            .unwrap_or(GraphTemplate::Blank);
        Self {
            template,
            parent: payload.uint("parent"),
            name: payload.text("name").map(str::to_owned).unwrap_or_else(|| {
                if template == GraphTemplate::Blank {
                    "AnimationGraph".to_owned()
                } else {
                    template.name().to_owned()
                }
            }),
        }
    }
}

pub(super) enum AddClip {
    Stock {
        stock: String,
        name: String,
    },
    Sequence {
        sequence: asterune_game_core::instance::InstanceId,
    },
}

impl AddClip {
    pub(super) fn parse(payload: &Value) -> Result<Self> {
        if let Some(stock) = payload.text("stock") {
            return Ok(Self::Stock {
                stock: stock.to_owned(),
                name: payload.text("name").unwrap_or(stock).to_owned(),
            });
        }
        Ok(Self::Sequence {
            sequence: payload
                .uint("sequence")
                .ok_or_else(|| anyhow!("expected a sequence or a stock clip"))?,
        })
    }
}
