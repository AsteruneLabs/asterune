use serde::{Deserialize, Serialize};

use super::blend::Blend2DMode;
use super::mask::MaskDef;

pub const GRAPH_VERSION: u32 = 1;

fn version() -> u32 {
    GRAPH_VERSION
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

fn fade() -> f32 {
    0.2
}

fn is_one(value: &f32) -> bool {
    (*value - 1.0).abs() <= f32::EPSILON
}

fn is_zero(value: &f32) -> bool {
    value.abs() <= f32::EPSILON
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphDef {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<ParameterDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<MaskDef>,
    #[serde(default)]
    pub layers: Vec<LayerDef>,
    #[serde(default, skip_serializing_if = "RootMotion::is_off")]
    pub root_motion: RootMotion,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ik: Vec<super::graph_ik::IkDef>,
}

impl Default for GraphDef {
    fn default() -> Self {
        Self {
            version: GRAPH_VERSION,
            parameters: Vec::new(),
            masks: Vec::new(),
            layers: vec![LayerDef::new("Base")],
            root_motion: RootMotion::Off,
            ik: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RootMotion {
    #[default]
    Off,
    Extract,
}

impl RootMotion {
    fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParameterKind {
    #[default]
    Float,
    Int,
    Bool,
    Trigger,
}

impl ParameterKind {
    pub const ALL: &'static [ParameterKind] = &[Self::Float, Self::Int, Self::Bool, Self::Trigger];

    pub fn name(self) -> &'static str {
        match self {
            Self::Float => "Float",
            Self::Int => "Int",
            Self::Bool => "Bool",
            Self::Trigger => "Trigger",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.name().eq_ignore_ascii_case(name))
    }

    pub fn is_numeric(self) -> bool {
        matches!(self, Self::Float | Self::Int)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParameterDef {
    pub name: String,
    #[serde(default)]
    pub kind: ParameterKind,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub default: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
}

impl ParameterDef {
    pub fn new(name: impl Into<String>, kind: ParameterKind) -> Self {
        Self {
            name: name.into(),
            kind,
            default: 0.0,
            min: None,
            max: None,
        }
    }

    pub fn coerce(&self, value: f32) -> f32 {
        let value = if value.is_finite() {
            value
        } else {
            self.default
        };
        match self.kind {
            ParameterKind::Bool | ParameterKind::Trigger => f32::from(value != 0.0),
            ParameterKind::Int => self.clamp(value.round()),
            ParameterKind::Float => self.clamp(value),
        }
    }

    fn clamp(&self, value: f32) -> f32 {
        let value = self.min.map_or(value, |min| value.max(min));
        self.max.map_or(value, |max| value.min(max))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayerBlend {
    #[default]
    Override,
    Additive,
}

impl LayerBlend {
    fn is_override(&self) -> bool {
        *self == Self::Override
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Override => "Override",
            Self::Additive => "Additive",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerDef {
    pub name: String,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: f32,
    #[serde(default, skip_serializing_if = "LayerBlend::is_override")]
    pub blend: LayerBlend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<String>,
    #[serde(default)]
    pub machine: MachineDef,
}

impl LayerDef {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            weight: 1.0,
            blend: LayerBlend::Override,
            mask: None,
            machine: MachineDef::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineDef {
    #[serde(default)]
    pub states: Vec<StateDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<TransitionDef>,
    /// Where the layer starts. `None` means the first state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Where Studio draws the Entry node.
    #[serde(default = "entry_at")]
    pub entry_at: [f32; 2],
    /// Where Studio draws the Any State node.
    #[serde(default = "any_at")]
    pub any_at: [f32; 2],
}

fn entry_at() -> [f32; 2] {
    [-260.0, 0.0]
}

fn any_at() -> [f32; 2] {
    [-260.0, 120.0]
}

impl Default for MachineDef {
    fn default() -> Self {
        Self {
            states: Vec::new(),
            transitions: Vec::new(),
            entry: None,
            entry_at: entry_at(),
            any_at: any_at(),
        }
    }
}

impl MachineDef {
    pub fn state(&self, name: &str) -> Option<&StateDef> {
        self.states.iter().find(|state| state.name == name)
    }

    pub fn state_mut(&mut self, name: &str) -> Option<&mut StateDef> {
        self.states.iter_mut().find(|state| state.name == name)
    }

    pub fn entry_state(&self) -> Option<&StateDef> {
        self.entry
            .as_deref()
            .and_then(|name| self.state(name))
            .or_else(|| self.states.first())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Playback {
    #[default]
    Auto,
    Loop,
    Once,
}

impl Playback {
    fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Loop => "Loop",
            Self::Once => "Once",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateDef {
    pub name: String,
    #[serde(default)]
    pub motion: Motion,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub speed: f32,
    /// A number parameter the speed is multiplied by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_param: Option<String>,
    /// States (in any layer) that share a sync group keep their phase
    /// together: the heaviest leads, the rest follow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<String>,
    #[serde(default, skip_serializing_if = "Playback::is_auto")]
    pub playback: Playback,
    #[serde(default)]
    pub at: [f32; 2],
    /// A Studio tint name ("blue", "green", …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl StateDef {
    pub fn new(name: impl Into<String>, motion: Motion) -> Self {
        Self {
            name: name.into(),
            motion,
            speed: 1.0,
            speed_param: None,
            sync: None,
            playback: Playback::Auto,
            at: [0.0, 0.0],
            color: None,
            note: None,
        }
    }

    pub fn at(mut self, x: f32, y: f32) -> Self {
        self.at = [x, y];
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Motion {
    #[default]
    Empty,
    Clip {
        clip: String,
    },
    #[serde(rename = "blend1d")]
    Blend1D {
        param: String,
        #[serde(default)]
        points: Vec<Point1D>,
    },
    #[serde(rename = "blend2d")]
    Blend2D {
        x: String,
        y: String,
        #[serde(default)]
        mode: Blend2DMode,
        #[serde(default)]
        points: Vec<Point2D>,
    },
    Direct {
        #[serde(default)]
        children: Vec<DirectChild>,
    },
}

impl Motion {
    pub fn clip(name: impl Into<String>) -> Self {
        Self::Clip { clip: name.into() }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Clip { .. } => "clip",
            Self::Blend1D { .. } => "blend1d",
            Self::Blend2D { .. } => "blend2d",
            Self::Direct { .. } => "direct",
        }
    }

    pub fn clips(&self, out: &mut Vec<String>) {
        match self {
            Self::Empty => {}
            Self::Clip { clip } => {
                if !clip.is_empty() && !out.contains(clip) {
                    out.push(clip.clone());
                }
            }
            Self::Blend1D { points, .. } => points.iter().for_each(|point| point.motion.clips(out)),
            Self::Blend2D { points, .. } => points.iter().for_each(|point| point.motion.clips(out)),
            Self::Direct { children } => children.iter().for_each(|child| child.motion.clips(out)),
        }
    }

    pub fn params(&self, out: &mut Vec<String>) {
        let mut push = |name: &String| {
            if !name.is_empty() && !out.contains(name) {
                out.push(name.clone());
            }
        };
        match self {
            Self::Empty | Self::Clip { .. } => {}
            Self::Blend1D { param, points } => {
                push(param);
                for point in points {
                    point.motion.params(out);
                }
            }
            Self::Blend2D { x, y, points, .. } => {
                push(x);
                push(y);
                for point in points {
                    point.motion.params(out);
                }
            }
            Self::Direct { children } => {
                for child in children {
                    push(&child.param);
                }
                for child in children {
                    child.motion.params(out);
                }
            }
        }
    }

    fn rename_param(&mut self, from: &str, to: &str) {
        let swap = |name: &mut String| {
            if name == from {
                *name = to.to_owned();
            }
        };
        match self {
            Self::Empty | Self::Clip { .. } => {}
            Self::Blend1D { param, points } => {
                swap(param);
                points
                    .iter_mut()
                    .for_each(|point| point.motion.rename_param(from, to));
            }
            Self::Blend2D { x, y, points, .. } => {
                swap(x);
                swap(y);
                points
                    .iter_mut()
                    .for_each(|point| point.motion.rename_param(from, to));
            }
            Self::Direct { children } => {
                for child in children {
                    swap(&mut child.param);
                    child.motion.rename_param(from, to);
                }
            }
        }
    }

    pub fn rename_clip(&mut self, from: &str, to: &str) -> usize {
        match self {
            Self::Empty => 0,
            Self::Clip { clip } => {
                if clip == from {
                    *clip = to.to_owned();
                    1
                } else {
                    0
                }
            }
            Self::Blend1D { points, .. } => points
                .iter_mut()
                .map(|point| point.motion.rename_clip(from, to))
                .sum(),
            Self::Blend2D { points, .. } => points
                .iter_mut()
                .map(|point| point.motion.rename_clip(from, to))
                .sum(),
            Self::Direct { children } => children
                .iter_mut()
                .map(|child| child.motion.rename_clip(from, to))
                .sum(),
        }
    }

    pub fn at_path(&self, path: &[usize]) -> Option<&Motion> {
        let Some((first, rest)) = path.split_first() else {
            return Some(self);
        };
        let child = match self {
            Self::Blend1D { points, .. } => &points.get(*first)?.motion,
            Self::Blend2D { points, .. } => &points.get(*first)?.motion,
            Self::Direct { children } => &children.get(*first)?.motion,
            _ => return None,
        };
        child.at_path(rest)
    }

    pub fn at_path_mut(&mut self, path: &[usize]) -> Option<&mut Motion> {
        let Some((first, rest)) = path.split_first() else {
            return Some(self);
        };
        let child = match self {
            Self::Blend1D { points, .. } => &mut points.get_mut(*first)?.motion,
            Self::Blend2D { points, .. } => &mut points.get_mut(*first)?.motion,
            Self::Direct { children } => &mut children.get_mut(*first)?.motion,
            _ => return None,
        };
        child.at_path_mut(rest)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point1D {
    pub at: f32,
    #[serde(default)]
    pub motion: Motion,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub speed: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point2D {
    pub at: [f32; 2],
    #[serde(default)]
    pub motion: Motion,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub speed: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectChild {
    pub param: String,
    #[serde(default)]
    pub motion: Motion,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransitionEase {
    Linear,
    #[default]
    Smooth,
}

impl TransitionEase {
    fn is_smooth(&self) -> bool {
        *self == Self::Smooth
    }

    pub fn apply(self, alpha: f32) -> f32 {
        let alpha = alpha.clamp(0.0, 1.0);
        match self {
            Self::Linear => alpha,
            Self::Smooth => alpha * alpha * (3.0 - 2.0 * alpha),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionDef {
    /// The state it leaves. `None` is Any State: it can fire from wherever
    /// the layer is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
    /// Cross-fade length in seconds.
    #[serde(default = "fade")]
    pub duration: f32,
    /// When set, the transition waits until the state has played this far
    /// (normalised: 1 is one full play; more waits for later loops).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_time: Option<f32>,
    /// Where the next state starts, normalised.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: f32,
    /// Whether another transition may cut this one short.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub interruptible: bool,
    #[serde(default, skip_serializing_if = "TransitionEase::is_smooth")]
    pub ease: TransitionEase,
    /// Any State only: whether it may restart the state it goes to.
    #[serde(default, skip_serializing_if = "is_false")]
    pub restart: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
}

impl TransitionDef {
    pub fn new(from: Option<&str>, to: impl Into<String>) -> Self {
        Self {
            from: from.map(str::to_owned),
            to: to.into(),
            conditions: Vec::new(),
            duration: fade(),
            exit_time: None,
            offset: 0.0,
            interruptible: true,
            ease: TransitionEase::Smooth,
            restart: false,
            muted: false,
        }
    }

    pub fn when(mut self, param: impl Into<String>, op: ConditionOp, value: f32) -> Self {
        self.conditions.push(Condition {
            param: param.into(),
            op,
            value,
        });
        self
    }

    pub fn after(mut self, exit_time: f32) -> Self {
        self.exit_time = Some(exit_time);
        self
    }

    pub fn over(mut self, duration: f32) -> Self {
        self.duration = duration;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConditionOp {
    #[default]
    IsTrue,
    IsFalse,
    Greater,
    Less,
    Equal,
    NotEqual,
}

impl ConditionOp {
    pub const ALL: &'static [ConditionOp] = &[
        Self::IsTrue,
        Self::IsFalse,
        Self::Greater,
        Self::Less,
        Self::Equal,
        Self::NotEqual,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::IsTrue => "isTrue",
            Self::IsFalse => "isFalse",
            Self::Greater => "greater",
            Self::Less => "less",
            Self::Equal => "equal",
            Self::NotEqual => "notEqual",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::IsTrue => "is true",
            Self::IsFalse => "is false",
            Self::Greater => ">",
            Self::Less => "<",
            Self::Equal => "=",
            Self::NotEqual => "≠",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|op| op.key() == key)
    }

    pub fn for_kind(kind: ParameterKind) -> &'static [ConditionOp] {
        match kind {
            ParameterKind::Trigger => &[Self::IsTrue],
            ParameterKind::Bool => &[Self::IsTrue, Self::IsFalse],
            ParameterKind::Int => &[Self::Greater, Self::Less, Self::Equal, Self::NotEqual],
            ParameterKind::Float => &[Self::Greater, Self::Less],
        }
    }

    pub fn holds(self, value: f32, against: f32) -> bool {
        match self {
            Self::IsTrue => value != 0.0,
            Self::IsFalse => value == 0.0,
            Self::Greater => value > against,
            Self::Less => value < against,
            Self::Equal => (value - against).abs() <= 1.0e-4,
            Self::NotEqual => (value - against).abs() > 1.0e-4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    pub param: String,
    #[serde(default)]
    pub op: ConditionOp,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphIssue {
    pub error: bool,
    pub layer: Option<String>,
    pub state: Option<String>,
    pub transition: Option<usize>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphEditError(pub String);

impl std::fmt::Display for GraphEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GraphEditError {}

type EditResult<T = ()> = Result<T, GraphEditError>;

fn refuse<T>(message: impl Into<String>) -> EditResult<T> {
    Err(GraphEditError(message.into()))
}

fn clean_name(name: &str, what: &str) -> EditResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return refuse(format!("a {what} needs a name"));
    }
    if name.chars().count() > 64 {
        return refuse(format!("a {what} name is at most 64 characters"));
    }
    Ok(name.to_owned())
}

pub fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = base.trim();
    let base = if base.is_empty() { "New" } else { base };
    if !taken(base) {
        return base.to_owned();
    }
    let stem = base
        .rsplit_once(' ')
        .filter(|(_, tail)| tail.parse::<u32>().is_ok())
        .map_or(base, |(stem, _)| stem);
    (2..)
        .map(|n| format!("{stem} {n}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| base.to_owned())
}

impl GraphDef {
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut graph: Self = serde_json::from_str(text)?;
        graph.version = GRAPH_VERSION;
        Ok(graph)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn parameter(&self, name: &str) -> Option<&ParameterDef> {
        self.parameters.iter().find(|param| param.name == name)
    }

    pub fn layer(&self, name: &str) -> Option<&LayerDef> {
        self.layers.iter().find(|layer| layer.name == name)
    }

    pub fn layer_index(&self, name: &str) -> Option<usize> {
        self.layers.iter().position(|layer| layer.name == name)
    }

    pub fn layer_mut(&mut self, name: &str) -> EditResult<&mut LayerDef> {
        match self.layers.iter_mut().find(|layer| layer.name == name) {
            Some(layer) => Ok(layer),
            None => refuse(format!("there is no layer called {name}")),
        }
    }

    pub fn mask(&self, name: &str) -> Option<&MaskDef> {
        self.masks.iter().find(|mask| mask.name == name)
    }

    pub fn clips(&self) -> Vec<String> {
        let mut out = Vec::new();
        for layer in &self.layers {
            for state in &layer.machine.states {
                state.motion.clips(&mut out);
            }
        }
        out
    }

    pub fn add_parameter(&mut self, name: &str, kind: ParameterKind) -> EditResult<String> {
        let name = clean_name(name, "parameter")?;
        let name = unique_name(&name, |candidate| self.parameter(candidate).is_some());
        self.parameters.push(ParameterDef::new(name.clone(), kind));
        Ok(name)
    }

    pub fn rename_parameter(&mut self, from: &str, to: &str) -> EditResult<String> {
        let to = clean_name(to, "parameter")?;
        if from == to {
            return Ok(to);
        }
        if self.parameter(&to).is_some() {
            return refuse(format!("there is already a parameter called {to}"));
        }
        let Some(param) = self.parameters.iter_mut().find(|param| param.name == from) else {
            return refuse(format!("there is no parameter called {from}"));
        };
        param.name = to.clone();
        for layer in &mut self.layers {
            for state in &mut layer.machine.states {
                state.motion.rename_param(from, &to);
                if state.speed_param.as_deref() == Some(from) {
                    state.speed_param = Some(to.clone());
                }
            }
            for transition in &mut layer.machine.transitions {
                for condition in &mut transition.conditions {
                    if condition.param == from {
                        condition.param = to.clone();
                    }
                }
            }
        }
        for node in &mut self.ik {
            node.rename_param(from, &to);
        }
        Ok(to)
    }

    pub fn remove_parameter(&mut self, name: &str) -> EditResult {
        let before = self.parameters.len();
        self.parameters.retain(|param| param.name != name);
        if self.parameters.len() == before {
            return refuse(format!("there is no parameter called {name}"));
        }
        for layer in &mut self.layers {
            for transition in &mut layer.machine.transitions {
                transition
                    .conditions
                    .retain(|condition| condition.param != name);
            }
            for state in &mut layer.machine.states {
                if state.speed_param.as_deref() == Some(name) {
                    state.speed_param = None;
                }
            }
        }
        Ok(())
    }

    pub fn set_parameter_kind(&mut self, name: &str, kind: ParameterKind) -> EditResult {
        let Some(param) = self.parameters.iter_mut().find(|param| param.name == name) else {
            return refuse(format!("there is no parameter called {name}"));
        };
        param.kind = kind;
        param.default = param.coerce(param.default);
        let allowed = ConditionOp::for_kind(kind);
        for layer in &mut self.layers {
            for transition in &mut layer.machine.transitions {
                for condition in &mut transition.conditions {
                    if condition.param == name && !allowed.contains(&condition.op) {
                        condition.op = allowed[0];
                    }
                }
            }
        }
        Ok(())
    }

    pub fn move_parameter(&mut self, name: &str, to: usize) -> EditResult {
        let Some(from) = self.parameters.iter().position(|param| param.name == name) else {
            return refuse(format!("there is no parameter called {name}"));
        };
        let param = self.parameters.remove(from);
        let to = to.min(self.parameters.len());
        self.parameters.insert(to, param);
        Ok(())
    }

    pub fn add_layer(&mut self, name: &str) -> EditResult<String> {
        let name = clean_name(name, "layer")?;
        let name = unique_name(&name, |candidate| self.layer(candidate).is_some());
        self.layers.push(LayerDef::new(name.clone()));
        Ok(name)
    }

    pub fn remove_layer(&mut self, name: &str) -> EditResult {
        if self.layers.len() <= 1 {
            return refuse("a graph keeps at least one layer");
        }
        let before = self.layers.len();
        self.layers.retain(|layer| layer.name != name);
        if self.layers.len() == before {
            return refuse(format!("there is no layer called {name}"));
        }
        Ok(())
    }

    pub fn rename_layer(&mut self, from: &str, to: &str) -> EditResult<String> {
        let to = clean_name(to, "layer")?;
        if from == to {
            return Ok(to);
        }
        if self.layer(&to).is_some() {
            return refuse(format!("there is already a layer called {to}"));
        }
        self.layer_mut(from)?.name = to.clone();
        Ok(to)
    }

    pub fn move_layer(&mut self, name: &str, to: usize) -> EditResult {
        let Some(from) = self.layer_index(name) else {
            return refuse(format!("there is no layer called {name}"));
        };
        let layer = self.layers.remove(from);
        let to = to.min(self.layers.len());
        self.layers.insert(to, layer);
        Ok(())
    }

    pub fn add_mask(&mut self, mask: MaskDef) -> EditResult<String> {
        let name = clean_name(&mask.name, "mask")?;
        let name = unique_name(&name, |candidate| self.mask(candidate).is_some());
        self.masks.push(MaskDef {
            name: name.clone(),

            ..mask
        });
        Ok(name)
    }

    pub fn remove_mask(&mut self, name: &str) -> EditResult {
        let before = self.masks.len();
        self.masks.retain(|mask| mask.name != name);
        if self.masks.len() == before {
            return refuse(format!("there is no mask called {name}"));
        }
        for layer in &mut self.layers {
            if layer.mask.as_deref() == Some(name) {
                layer.mask = None;
            }
        }
        Ok(())
    }

    pub fn rename_mask(&mut self, from: &str, to: &str) -> EditResult<String> {
        let to = clean_name(to, "mask")?;
        if from == to {
            return Ok(to);
        }
        if self.mask(&to).is_some() {
            return refuse(format!("there is already a mask called {to}"));
        }
        let Some(mask) = self.masks.iter_mut().find(|mask| mask.name == from) else {
            return refuse(format!("there is no mask called {from}"));
        };
        mask.name = to.clone();
        for layer in &mut self.layers {
            if layer.mask.as_deref() == Some(from) {
                layer.mask = Some(to.clone());
            }
        }
        Ok(to)
    }

    pub fn mask_mut(&mut self, name: &str) -> EditResult<&mut MaskDef> {
        match self.masks.iter_mut().find(|mask| mask.name == name) {
            Some(mask) => Ok(mask),
            None => refuse(format!("there is no mask called {name}")),
        }
    }

    pub fn add_state(&mut self, layer: &str, state: StateDef) -> EditResult<String> {
        let machine = &mut self.layer_mut(layer)?.machine;
        let name = clean_name(&state.name, "state")?;
        let name = unique_name(&name, |candidate| machine.state(candidate).is_some());
        machine.states.push(StateDef {
            name: name.clone(),
            ..state
        });
        if machine.entry.is_none() && machine.states.len() == 1 {
            machine.entry = Some(name.clone());
        }
        Ok(name)
    }

    pub fn remove_state(&mut self, layer: &str, name: &str) -> EditResult {
        let machine = &mut self.layer_mut(layer)?.machine;
        let before = machine.states.len();
        machine.states.retain(|state| state.name != name);
        if machine.states.len() == before {
            return refuse(format!("there is no state called {name}"));
        }
        machine
            .transitions
            .retain(|transition| transition.to != name && transition.from.as_deref() != Some(name));
        if machine.entry.as_deref() == Some(name) {
            machine.entry = machine.states.first().map(|state| state.name.clone());
        }
        Ok(())
    }

    pub fn rename_state(&mut self, layer: &str, from: &str, to: &str) -> EditResult<String> {
        let machine = &mut self.layer_mut(layer)?.machine;
        let to = clean_name(to, "state")?;
        if from == to {
            return Ok(to);
        }
        if machine.state(&to).is_some() {
            return refuse(format!("there is already a state called {to}"));
        }
        let Some(state) = machine.state_mut(from) else {
            return refuse(format!("there is no state called {from}"));
        };
        state.name = to.clone();
        for transition in &mut machine.transitions {
            if transition.to == from {
                transition.to = to.clone();
            }
            if transition.from.as_deref() == Some(from) {
                transition.from = Some(to.clone());
            }
        }
        if machine.entry.as_deref() == Some(from) {
            machine.entry = Some(to.clone());
        }
        Ok(to)
    }

    pub fn set_entry(&mut self, layer: &str, state: &str) -> EditResult {
        let machine = &mut self.layer_mut(layer)?.machine;
        if machine.state(state).is_none() {
            return refuse(format!("there is no state called {state}"));
        }
        machine.entry = Some(state.to_owned());
        Ok(())
    }

    pub fn state_mut(&mut self, layer: &str, name: &str) -> EditResult<&mut StateDef> {
        let machine = &mut self.layer_mut(layer)?.machine;
        match machine.state_mut(name) {
            Some(state) => Ok(state),
            None => refuse(format!("there is no state called {name}")),
        }
    }

    pub fn add_transition(
        &mut self,

        layer: &str,
        from: Option<&str>,
        to: &str,
    ) -> EditResult<usize> {
        let machine = &mut self.layer_mut(layer)?.machine;
        if machine.state(to).is_none() {
            return refuse(format!("there is no state called {to}"));
        }
        if let Some(from) = from
            && machine.state(from).is_none()
        {
            return refuse(format!("there is no state called {from}"));
        }
        let mut transition = TransitionDef::new(from, to);
        if from.is_some() {
            transition.exit_time = Some(1.0);
        }
        machine.transitions.push(transition);
        Ok(machine.transitions.len() - 1)
    }

    pub fn transition_mut(&mut self, layer: &str, index: usize) -> EditResult<&mut TransitionDef> {
        let machine = &mut self.layer_mut(layer)?.machine;
        match machine.transitions.get_mut(index) {
            Some(transition) => Ok(transition),
            None => refuse("that transition is gone"),
        }
    }

    pub fn remove_transition(&mut self, layer: &str, index: usize) -> EditResult {
        let machine = &mut self.layer_mut(layer)?.machine;
        if index >= machine.transitions.len() {
            return refuse("that transition is gone");
        }
        machine.transitions.remove(index);
        Ok(())
    }

    pub fn move_transition(&mut self, layer: &str, index: usize, to: usize) -> EditResult {
        let machine = &mut self.layer_mut(layer)?.machine;
        if index >= machine.transitions.len() {
            return refuse("that transition is gone");
        }
        let transition = machine.transitions.remove(index);
        let to = to.min(machine.transitions.len());
        machine.transitions.insert(to, transition);
        Ok(())
    }

    pub fn rename_clip(&mut self, from: &str, to: &str) -> usize {
        let mut changed = 0;
        for layer in &mut self.layers {
            for state in &mut layer.machine.states {
                changed += state.motion.rename_clip(from, to);
            }
        }
        changed
    }

    pub fn validate(&self, clip_exists: &dyn Fn(&str) -> bool) -> Vec<GraphIssue> {
        let mut issues = Vec::new();
        let issue = |error: bool,
                     layer: Option<&str>,
                     state: Option<&str>,

                     transition: Option<usize>,
                     message: String| GraphIssue {
            error,
            layer: layer.map(str::to_owned),
            state: state.map(str::to_owned),
            transition,
            message,
        };
        if self.layers.is_empty() {
            issues.push(issue(
                true,
                None,
                None,
                None,
                "the graph has no layers".to_owned(),
            ));
        }
        let mut names = std::collections::BTreeSet::new();
        for param in &self.parameters {
            if !names.insert(param.name.as_str()) {
                issues.push(issue(
                    true,
                    None,
                    None,
                    None,
                    format!("two parameters are called {}", param.name),
                ));
            }
        }
        let numeric = |name: &str| {
            self.parameter(name)
                .is_some_and(|param| param.kind.is_numeric())
        };
        for node in &self.ik {
            for param in node.parameters() {
                if !numeric(param) {
                    issues.push(issue(
                        true,
                        None,
                        None,
                        None,
                        format!(
                            "IK {} reads {param}, which is not a number parameter",
                            node.name()
                        ),
                    ));
                }
            }
        }
        for layer in &self.layers {
            let name = Some(layer.name.as_str());
            if let Some(mask) = &layer.mask
                && self.mask(mask).is_none()
            {
                issues.push(issue(
                    true,
                    name,
                    None,
                    None,
                    format!("the mask {mask} is gone"),
                ));
            }
            let machine = &layer.machine;
            if machine.states.is_empty() {
                issues.push(issue(
                    false,
                    name,
                    None,
                    None,
                    "the layer has no states".to_owned(),
                ));
                continue;
            }
            if let Some(entry) = &machine.entry
                && machine.state(entry).is_none()
            {
                issues.push(issue(
                    true,
                    name,
                    None,
                    None,
                    format!("the entry state {entry} is gone"),
                ));
            }
            let mut seen = std::collections::BTreeSet::new();
            for state in &machine.states {
                let at = Some(state.name.as_str());
                if !seen.insert(state.name.as_str()) {
                    issues.push(issue(
                        true,
                        name,
                        at,
                        None,
                        format!("two states are called {}", state.name),
                    ));
                }
                if let Some(param) = &state.speed_param
                    && !numeric(param)
                {
                    issues.push(issue(
                        true,
                        name,
                        at,
                        None,
                        format!("speed reads {param}, which is not a number parameter"),
                    ));
                }
                let mut clips = Vec::new();
                state.motion.clips(&mut clips);
                for clip in clips {
                    if !clip_exists(&clip) {
                        issues.push(issue(
                            true,
                            name,
                            at,
                            None,
                            format!("no clip called {clip}"),
                        ));
                    }
                }
                check_motion(&state.motion, &numeric, &mut |message| {
                    issues.push(issue(true, name, at, None, message));
                });
                if matches!(state.motion, Motion::Empty)
                    && layer.blend == LayerBlend::Override
                    && self
                        .layers
                        .first()
                        .is_some_and(|first| first.name == layer.name)
                {
                    issues.push(issue(
                        false,
                        name,
                        at,
                        None,
                        "plays nothing, so the rig rests".to_owned(),
                    ));
                }
            }
            for (index, transition) in machine.transitions.iter().enumerate() {
                let from = transition.from.as_deref();
                if machine.state(&transition.to).is_none() {
                    issues.push(issue(
                        true,
                        name,
                        from,
                        Some(index),
                        format!("goes to {}, which is gone", transition.to),
                    ));
                }
                if let Some(from) = from
                    && machine.state(from).is_none()
                {
                    issues.push(issue(
                        true,
                        name,
                        None,
                        Some(index),
                        format!("leaves {from}, which is gone"),
                    ));
                }
                for condition in &transition.conditions {
                    match self.parameter(&condition.param) {
                        None => issues.push(issue(
                            true,
                            name,
                            from,
                            Some(index),
                            format!("tests {}, which is not a parameter", condition.param),
                        )),
                        Some(param)
                            if !ConditionOp::for_kind(param.kind).contains(&condition.op) =>
                        {
                            issues.push(issue(
                                true,
                                name,
                                from,
                                Some(index),
                                format!(
                                    "{} cannot be tested with {}",
                                    param.kind.name(),
                                    condition.op.symbol()
                                ),
                            ))
                        }
                        _ => {}
                    }
                }
                if transition.conditions.is_empty()
                    && transition.exit_time.is_none()
                    && !transition.muted
                {
                    issues.push(issue(
                        false,
                        name,
                        from,
                        Some(index),
                        if from.is_none() {
                            format!(
                                "fires every frame: Any State → {} has no conditions",
                                transition.to
                            )
                        } else {
                            format!(
                                "fires at once: {} → {} has no conditions or exit time",
                                from.unwrap_or(""),
                                transition.to
                            )
                        },
                    ));
                }
                if !(transition.duration.is_finite() && transition.duration >= 0.0) {
                    issues.push(issue(
                        true,
                        name,
                        from,
                        Some(index),
                        "the fade length is not a number".to_owned(),
                    ));
                }
            }
            if let Some(entry) = machine.entry_state() {
                let mut reached: std::collections::BTreeSet<&str> =
                    std::collections::BTreeSet::new();
                reached.insert(entry.name.as_str());
                for transition in &machine.transitions {
                    if transition.from.is_none() {
                        reached.insert(transition.to.as_str());
                    }
                }
                loop {
                    let before = reached.len();
                    for transition in &machine.transitions {
                        if let Some(from) = &transition.from
                            && reached.contains(from.as_str())
                        {
                            reached.insert(transition.to.as_str());
                        }
                    }
                    if reached.len() == before {
                        break;
                    }
                }
                for state in &machine.states {
                    if !reached.contains(state.name.as_str()) {
                        issues.push(issue(
                            false,
                            name,
                            Some(&state.name),
                            None,
                            "nothing leads here from the entry".to_owned(),
                        ));
                    }
                }
            }
        }
        issues
    }
}

fn check_motion(motion: &Motion, numeric: &dyn Fn(&str) -> bool, report: &mut dyn FnMut(String)) {
    match motion {
        Motion::Empty => {}
        Motion::Clip { clip } => {
            if clip.trim().is_empty() {
                report("picks no clip".to_owned());
            }
        }
        Motion::Blend1D { param, points } => {
            if !numeric(param) {
                report(format!(
                    "blends by {}, which is not a number parameter",
                    display(param)
                ));
            }
            if points.is_empty() {
                report("the blend has no motions".to_owned());
            }
            points
                .iter()
                .for_each(|point| check_motion(&point.motion, numeric, report));
        }
        Motion::Blend2D { x, y, points, .. } => {
            for axis in [x, y] {
                if !numeric(axis) {
                    report(format!(
                        "blends by {}, which is not a number parameter",
                        display(axis)
                    ));
                }
            }
            if points.is_empty() {
                report("the blend space has no motions".to_owned());
            }
            points
                .iter()
                .for_each(|point| check_motion(&point.motion, numeric, report));
        }
        Motion::Direct { children } => {
            for child in children {
                if !numeric(&child.param) {
                    report(format!(
                        "weights a motion by {}, which is not a number parameter",
                        display(&child.param)
                    ));
                }
                check_motion(&child.motion, numeric, report);
            }
        }
    }
}

fn display(name: &str) -> &str {
    if name.is_empty() { "nothing" } else { name }
}
