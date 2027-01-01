use std::collections::HashMap;
use std::sync::Arc;

use glam::{Quat, Vec2, Vec3};

use super::clip::{Clip, ClipTrack};
use super::graph::{
    ConditionOp, GraphDef, LayerBlend, Motion, ParameterKind, Playback, RootMotion, TransitionEase,
};
use super::pose::{Pose, PoseMix, RigLayout, Transform};
use super::retarget::{RetargetBinding, RetargetProfileDef};
use super::sample::{ClipBinding, SampleScratch, crossed_events, local_time, sample_clip};

pub trait ClipLibrary {
    fn clip(&self, name: &str) -> Option<Arc<Clip>>;
    fn revision(&self) -> u64;
}

#[derive(Clone, Debug, Default)]
pub struct ClipSet {
    pub clips: HashMap<String, Arc<Clip>>,
    pub revision: u64,
}

impl ClipSet {
    pub fn insert(&mut self, name: impl Into<String>, clip: Clip) {
        self.clips.insert(name.into(), Arc::new(clip));
        self.revision += 1;
    }
}

impl ClipLibrary for ClipSet {
    fn clip(&self, name: &str) -> Option<Arc<Clip>> {
        self.clips.get(name).cloned()
    }

    fn revision(&self) -> u64 {
        self.revision
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GraphEvent {
    StateChanged {
        layer: String,
        from: Option<String>,
        to: String,
    },
    Marker {
        layer: String,
        state: String,
        name: String,
        value: String,
    },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GraphState {
    pub params: Vec<(String, f32)>,
    pub layers: Vec<LayerState>,
    pub speed: f32,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LayerState {
    pub name: String,
    pub state: Option<String>,
    pub progress: f32,
    pub weight: f32,
}

#[derive(Clone, Debug)]
enum CMotion {
    Empty,
    Clip(usize),
    Blend1D {
        param: Option<usize>,
        points: Vec<(f32, CMotion, f32)>,
    },
    Blend2D {
        x: Option<usize>,
        y: Option<usize>,
        mode: super::blend::Blend2DMode,
        points: Vec<(Vec2, CMotion, f32)>,
    },
    Direct {
        children: Vec<(Option<usize>, CMotion)>,
    },
}

#[derive(Clone, Debug)]
struct CTransition {
    def: usize,
    to: usize,
    conditions: Vec<(usize, ConditionOp, f32)>,
    broken: bool,
    duration: f32,
    exit_time: Option<f32>,
    offset: f32,
    interruptible: bool,
    ease: TransitionEase,
    restart: bool,
}

#[derive(Clone, Debug)]
struct CState {
    name: String,
    motion: CMotion,
    speed: f32,
    speed_param: Option<usize>,
    sync: Option<usize>,
    playback: Playback,
    transitions: Vec<CTransition>,
}

#[derive(Clone, Debug)]
struct CLayer {
    name: String,
    weight: f32,
    blend: LayerBlend,
    mask: Option<usize>,
    states: Vec<CState>,
    entry: Option<usize>,
    any: Vec<CTransition>,
}

#[derive(Clone, Debug, Default)]
struct Compiled {
    layers: Vec<CLayer>,
    params: HashMap<String, usize>,
    slots: Vec<String>,
    syncs: Vec<String>,
}

fn compile(def: &GraphDef) -> Compiled {
    let params: HashMap<String, usize> = def
        .parameters
        .iter()
        .enumerate()
        .map(|(index, param)| (param.name.clone(), index))
        .collect();
    let mut slots: Vec<String> = Vec::new();
    let mut syncs: Vec<String> = Vec::new();
    let param = |name: &str| params.get(name).copied();
    let layers = def
        .layers
        .iter()
        .map(|layer| {
            let machine = &layer.machine;
            let index_of = |name: &str| machine.states.iter().position(|state| state.name == name);
            let transition = |(def_index, transition): (usize, &super::graph::TransitionDef)| {
                let to = index_of(&transition.to)?;
                if transition.muted {
                    return None;
                }
                let mut broken = false;
                let conditions = transition
                    .conditions
                    .iter()
                    .filter_map(|condition| match param(&condition.param) {
                        Some(index) => Some((index, condition.op, condition.value)),
                        None => {
                            broken = true;
                            None
                        }
                    })
                    .collect();
                Some(CTransition {
                    def: def_index,
                    to,
                    conditions,
                    broken,
                    duration: if transition.duration.is_finite() {
                        transition.duration.max(0.0)
                    } else {
                        0.0
                    },
                    exit_time: transition.exit_time.filter(|exit| exit.is_finite()),
                    offset: if transition.offset.is_finite() {
                        transition.offset.clamp(0.0, 1.0)
                    } else {
                        0.0
                    },
                    interruptible: transition.interruptible,
                    ease: transition.ease,
                    restart: transition.restart,
                })
            };
            let states = machine
                .states
                .iter()
                .map(|state| CState {
                    name: state.name.clone(),
                    motion: compile_motion(&state.motion, &param, &mut slots),
                    speed: speed(state.speed),
                    speed_param: state.speed_param.as_deref().and_then(param),
                    sync: state
                        .sync
                        .as_ref()
                        .filter(|name| !name.is_empty())
                        .map(|name| {
                            syncs
                                .iter()
                                .position(|seen| seen == name)
                                .unwrap_or_else(|| {
                                    syncs.push(name.clone());
                                    syncs.len() - 1
                                })
                        }),
                    playback: state.playback,
                    transitions: machine
                        .transitions
                        .iter()
                        .enumerate()
                        .filter(|(_, transition)| {
                            transition.from.as_deref() == Some(state.name.as_str())
                        })
                        .filter_map(transition)
                        .collect(),
                })
                .collect();
            let any = machine
                .transitions
                .iter()
                .enumerate()
                .filter(|(_, transition)| transition.from.is_none())
                .filter_map(transition)
                .collect();
            CLayer {
                name: layer.name.clone(),
                weight: if layer.weight.is_finite() {
                    layer.weight.clamp(0.0, 1.0)
                } else {
                    1.0
                },
                blend: layer.blend,
                mask: layer.mask.as_deref().and_then(|mask| {
                    def.masks
                        .iter()
                        .position(|candidate| candidate.name == mask)
                }),
                entry: machine
                    .entry
                    .as_deref()
                    .and_then(index_of)
                    .or((!machine.states.is_empty()).then_some(0)),
                states,
                any,
            }
        })
        .collect();
    Compiled {
        layers,
        params,
        slots,
        syncs,
    }
}

fn compile_motion(
    motion: &Motion,
    param: &dyn Fn(&str) -> Option<usize>,
    slots: &mut Vec<String>,
) -> CMotion {
    match motion {
        Motion::Empty => CMotion::Empty,
        Motion::Clip { clip } => {
            if clip.is_empty() {
                return CMotion::Empty;
            }
            let slot = slots
                .iter()
                .position(|name| name == clip)
                .unwrap_or_else(|| {
                    slots.push(clip.clone());
                    slots.len() - 1
                });
            CMotion::Clip(slot)
        }
        Motion::Blend1D {
            param: axis,
            points,
        } => CMotion::Blend1D {
            param: param(axis),
            points: points
                .iter()
                .map(|point| {
                    (
                        point.at,
                        compile_motion(&point.motion, param, slots),
                        speed(point.speed),
                    )
                })
                .collect(),
        },
        Motion::Blend2D { x, y, mode, points } => CMotion::Blend2D {
            x: param(x),
            y: param(y),
            mode: *mode,
            points: points
                .iter()
                .map(|point| {
                    (
                        Vec2::from(point.at),
                        compile_motion(&point.motion, param, slots),
                        speed(point.speed),
                    )
                })
                .collect(),
        },
        Motion::Direct { children } => CMotion::Direct {
            children: children
                .iter()
                .map(|child| {
                    (
                        param(&child.param),
                        compile_motion(&child.motion, param, slots),
                    )
                })
                .collect(),
        },
    }
}

fn speed(value: f32) -> f32 {
    if value.is_finite() { value } else { 1.0 }
}

#[derive(Clone, Copy, Debug)]
struct Leaf {
    slot: usize,
    weight: f32,
    speed: f32,
}

#[derive(Clone, Debug)]
struct Slot {
    clip: Option<Arc<Clip>>,
    length: f32,
    looped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Play {
    state: usize,
    progress: f32,
    last: f32,
}

impl Play {
    fn new(state: usize, offset: f32) -> Self {
        Self {
            state,
            progress: offset,
            last: offset,
        }
    }
}

#[derive(Clone, Debug)]
enum Source {
    Live(Play),
    Frozen(Box<Pose>),
}

#[derive(Clone, Debug)]
struct Fade {
    source: Source,
    elapsed: f32,
    duration: f32,
    ease: TransitionEase,
    interruptible: bool,
    def: Option<usize>,
}

impl Fade {
    fn alpha(&self) -> f32 {
        if self.duration <= f32::EPSILON {
            1.0
        } else {
            self.ease.apply(self.elapsed / self.duration)
        }
    }
}

#[derive(Clone, Debug)]
struct Weight {
    current: f32,
    from: f32,
    to: f32,
    elapsed: f32,
    time: f32,
}

impl Weight {
    fn fixed(value: f32) -> Self {
        Self {
            current: value,
            from: value,
            to: value,
            elapsed: 0.0,
            time: 0.0,
        }
    }

    fn set(&mut self, value: f32, time: f32) {
        let value = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if time <= f32::EPSILON {
            *self = Self::fixed(value);
            return;
        }
        self.from = self.current;
        self.to = value;
        self.elapsed = 0.0;
        self.time = time;
    }

    fn step(&mut self, dt: f32) {
        if self.time <= f32::EPSILON {
            self.current = self.to;
            return;
        }
        self.elapsed = (self.elapsed + dt).min(self.time);
        let alpha = self.elapsed / self.time;
        self.current = self.from + (self.to - self.from) * alpha;
        if self.elapsed >= self.time {
            self.time = 0.0;
        }
    }
}

#[derive(Clone, Debug)]
struct LayerRun {
    current: Option<Play>,
    fade: Option<Fade>,
    weight: Weight,
    travel: Vec<usize>,
    last_pose: Option<Pose>,
}

#[derive(Clone, Debug)]
pub struct GraphRuntime {
    def: Arc<GraphDef>,
    compiled: Compiled,
    params: Vec<f32>,
    layers: Vec<LayerRun>,
    slots: Vec<Slot>,
    slot_revision: Option<u64>,
    bindings: Vec<Option<ClipBinding>>,
    references: Vec<Option<Pose>>,
    binding_key: Option<(u64, usize)>,
    masks: Vec<Option<Vec<f32>>>,
    speed: f32,
    events: Vec<GraphEvent>,
    root_motion: Transform,
    scratch: SampleScratch,
    leaf_scratch: Vec<Leaf>,
    layer_scratch: Pose,
    source_scratch: Pose,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayDebug {
    pub state: String,
    pub progress: f32,
    pub length: f32,
    pub looped: bool,
    pub leaves: Vec<(String, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerDebug {
    pub name: String,
    pub weight: f32,
    pub current: Option<PlayDebug>,
    pub source: Option<PlayDebug>,
    pub blend: f32,
    pub frozen: bool,
    pub transition: Option<usize>,
    pub travel: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphDebug {
    pub layers: Vec<LayerDebug>,
    pub params: Vec<(String, f32)>,
    pub root_motion: Transform,
}

impl GraphRuntime {
    pub fn new(def: Arc<GraphDef>) -> Self {
        let compiled = compile(&def);
        let params = def
            .parameters
            .iter()
            .map(|param| param.coerce(param.default))
            .collect();
        let layers = compiled
            .layers
            .iter()
            .map(|layer| LayerRun {
                current: layer.entry.map(|entry| Play::new(entry, 0.0)),
                fade: None,
                weight: Weight::fixed(layer.weight),
                travel: Vec::new(),
                last_pose: None,
            })
            .collect();
        Self {
            masks: vec![None; compiled.layers.len()],
            def,
            compiled,
            params,
            layers,
            slots: Vec::new(),
            slot_revision: None,
            bindings: Vec::new(),
            references: Vec::new(),
            binding_key: None,
            speed: 1.0,
            events: Vec::new(),
            root_motion: Transform::IDENTITY,
            scratch: SampleScratch::default(),
            leaf_scratch: Vec::new(),
            layer_scratch: Pose::default(),
            source_scratch: Pose::default(),
        }
    }

    pub fn def(&self) -> &Arc<GraphDef> {
        &self.def
    }

    pub fn set_def(&mut self, def: Arc<GraphDef>) {
        if Arc::ptr_eq(&def, &self.def) || *def == *self.def {
            self.def = def;
            return;
        }
        let old_params: HashMap<String, f32> = self
            .def
            .parameters
            .iter()
            .zip(&self.params)
            .map(|(param, value)| (param.name.clone(), *value))
            .collect();
        let old_states: HashMap<String, (Play, Weight)> = self
            .compiled
            .layers
            .iter()
            .zip(&self.layers)
            .filter_map(|(layer, run)| {
                let play = run.current?;
                Some((layer.name.clone(), (play, run.weight.clone())))
            })
            .map(|(layer, (play, weight))| {
                let state = self
                    .compiled
                    .layers
                    .iter()
                    .find(|candidate| candidate.name == layer)
                    .map(|candidate| candidate.states[play.state].name.clone());
                (
                    format!("{layer}\u{1f}{}", state.unwrap_or_default()),
                    (play, weight),
                )
            })
            .collect();
        let speed = self.speed;
        let mut next = Self::new(def);
        next.speed = speed;
        for (index, param) in next.def.parameters.iter().enumerate() {
            if let Some(value) = old_params.get(&param.name) {
                next.params[index] = param.coerce(*value);
            }
        }
        for (index, layer) in next.compiled.layers.iter().enumerate() {
            for (key, (play, weight)) in &old_states {
                let Some((layer_name, state_name)) = key.split_once('\u{1f}') else {
                    continue;
                };
                if layer_name != layer.name {
                    continue;
                }
                if let Some(state) = layer
                    .states
                    .iter()
                    .position(|state| state.name == state_name)
                {
                    next.layers[index].current = Some(Play { state, ..*play });
                }
                next.layers[index].weight = weight.clone();
                if (weight.to - self.layer_default_weight(layer_name)).abs() <= f32::EPSILON {
                    next.layers[index].weight = Weight::fixed(layer.weight);
                }
            }
        }
        *self = next;
    }

    fn named_params(&self) -> Vec<(String, f32)> {
        self.def
            .parameters
            .iter()
            .zip(&self.params)
            .map(|(param, value)| (param.name.clone(), *value))
            .collect()
    }

    pub fn capture(&self) -> GraphState {
        GraphState {
            params: self.named_params(),
            layers: self
                .compiled
                .layers
                .iter()
                .zip(&self.layers)
                .map(|(layer, run)| LayerState {
                    name: layer.name.clone(),
                    state: run
                        .current
                        .map(|play| layer.states[play.state].name.clone()),
                    progress: run.current.map_or(0.0, |play| play.progress),
                    weight: run.weight.to,
                })
                .collect(),
            speed: self.speed,
        }
    }

    pub fn restored(def: Arc<GraphDef>, state: &GraphState) -> Self {
        let mut runtime = Self::new(def);
        runtime.speed = state.speed;
        for (name, value) in &state.params {
            let _ = runtime.set(name, *value);
        }
        for saved in &state.layers {
            let Some(index) = runtime.layer_index(&saved.name) else {
                continue;
            };
            let layer = &runtime.compiled.layers[index];
            if let Some(play) = saved.state.as_ref().and_then(|state| {
                let at = layer
                    .states
                    .iter()
                    .position(|candidate| candidate.name == *state)?;
                Some(Play {
                    state: at,
                    progress: saved.progress,
                    last: saved.progress,
                })
            }) {
                runtime.layers[index].current = Some(play);
            }
            runtime.layers[index].weight = Weight::fixed(saved.weight);
        }
        runtime
    }

    fn layer_default_weight(&self, name: &str) -> f32 {
        self.compiled
            .layers
            .iter()
            .find(|layer| layer.name == name)
            .map_or(1.0, |layer| layer.weight)
    }

    pub fn parameter_index(&self, name: &str) -> Option<usize> {
        self.compiled.params.get(name).copied()
    }

    pub fn parameters(&self) -> impl Iterator<Item = (&str, ParameterKind, f32)> {
        self.def
            .parameters
            .iter()
            .zip(&self.params)
            .map(|(param, value)| (param.name.as_str(), param.kind, *value))
    }

    pub fn get(&self, name: &str) -> Option<f32> {
        self.parameter_index(name).map(|index| self.params[index])
    }

    pub fn kind(&self, name: &str) -> Option<ParameterKind> {
        self.def.parameter(name).map(|param| param.kind)
    }

    pub fn set(&mut self, name: &str, value: f32) -> Result<(), String> {
        let Some(index) = self.parameter_index(name) else {
            return Err(format!("the graph has no parameter called {name}"));
        };
        self.params[index] = self.def.parameters[index].coerce(value);
        Ok(())
    }

    pub fn set_at(&mut self, index: usize, value: f32) -> bool {
        match self.def.parameters.get(index) {
            Some(param) if param.kind != ParameterKind::Trigger => {
                self.params[index] = param.coerce(value);
                true
            }
            _ => false,
        }
    }

    pub fn fire(&mut self, name: &str) -> Result<(), String> {
        let Some(index) = self.parameter_index(name) else {
            return Err(format!("the graph has no parameter called {name}"));
        };
        self.params[index] = 1.0;
        Ok(())
    }

    pub fn reset_trigger(&mut self, name: &str) -> Result<(), String> {
        self.set(name, 0.0)
    }

    pub fn layer_count(&self) -> usize {
        self.compiled.layers.len()
    }

    pub fn layer_index(&self, name: &str) -> Option<usize> {
        self.compiled
            .layers
            .iter()
            .position(|layer| layer.name == name)
    }

    pub fn layer_name(&self, layer: usize) -> Option<&str> {
        self.compiled
            .layers
            .get(layer)
            .map(|layer| layer.name.as_str())
    }

    pub fn state(&self, layer: usize) -> Option<&str> {
        let run = self.layers.get(layer)?;
        let play = run.current?;
        Some(self.compiled.layers[layer].states[play.state].name.as_str())
    }

    pub fn state_at(&self, layer: usize) -> Option<usize> {
        self.layers.get(layer)?.current.map(|play| play.state)
    }

    pub fn is_fading(&self, layer: usize) -> bool {
        self.layers.get(layer).is_some_and(|run| run.fade.is_some())
    }

    pub fn progress(&self, layer: usize) -> Option<f32> {
        self.layers.get(layer)?.current.map(|play| play.progress)
    }

    pub fn layer_weight(&self, layer: usize) -> f32 {
        self.layers.get(layer).map_or(0.0, |run| run.weight.current)
    }

    pub fn set_layer_weight(&mut self, layer: usize, weight: f32, fade: f32) {
        if let Some(run) = self.layers.get_mut(layer) {
            run.weight.set(weight, fade.max(0.0));
        }
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.speed = if speed.is_finite() { speed } else { 1.0 };
    }

    fn state_index(&self, layer: usize, state: &str) -> Result<usize, String> {
        let Some(compiled) = self.compiled.layers.get(layer) else {
            return Err("that layer is not in the graph".to_owned());
        };
        compiled
            .states
            .iter()
            .position(|candidate| candidate.name == state)
            .ok_or_else(|| format!("{} has no state called {state}", compiled.name))
    }

    pub fn play(&mut self, layer: usize, state: &str, fade: f32) -> Result<(), String> {
        let to = self.state_index(layer, state)?;
        self.layers[layer].travel.clear();
        let fade = if fade.is_finite() { fade.max(0.0) } else { 0.0 };
        self.start(layer, to, fade, TransitionEase::Smooth, true, 0.0, None);
        Ok(())
    }

    pub fn follow(&mut self, layer: usize, state: Option<usize>, progress: f32, fade: f32) -> bool {
        let Some(compiled) = self.compiled.layers.get(layer) else {
            return false;
        };
        let Some(to) = state else {
            let run = &mut self.layers[layer];
            run.travel.clear();
            run.current = None;
            run.fade = None;
            return true;
        };
        if to >= compiled.states.len() {
            return false;
        }
        if self.state_at(layer) == Some(to) {
            return true;
        }
        self.layers[layer].travel.clear();
        let fade = if fade.is_finite() { fade.max(0.0) } else { 0.0 };
        let progress = if progress.is_finite() {
            progress.max(0.0)
        } else {
            0.0
        };
        self.start(
            layer,
            to,
            fade,
            TransitionEase::Smooth,
            true,
            progress,
            None,
        );
        true
    }

    pub fn travel(&mut self, layer: usize, state: &str) -> Result<(), String> {
        let to = self.state_index(layer, state)?;
        let Some(from) = self.layers[layer].current.map(|play| play.state) else {
            return self.play(layer, state, 0.2);
        };
        match self.path(layer, from, to) {
            Some(path) if !path.is_empty() => {
                self.layers[layer].travel = path;
                Ok(())
            }
            Some(_) => Ok(()),
            None => self.play(layer, state, 0.2),
        }
    }

    fn path(&self, layer: usize, from: usize, to: usize) -> Option<Vec<usize>> {
        if from == to {
            return Some(Vec::new());
        }
        let compiled = &self.compiled.layers[layer];
        let count = compiled.states.len();
        let mut previous: Vec<Option<usize>> = vec![None; count];
        let mut seen = vec![false; count];
        let mut queue = std::collections::VecDeque::new();
        seen[from] = true;
        queue.push_back(from);
        while let Some(at) = queue.pop_front() {
            let next = compiled.states[at]
                .transitions
                .iter()
                .chain(&compiled.any)
                .map(|transition| transition.to);
            for next in next {
                if seen[next] {
                    continue;
                }
                seen[next] = true;
                previous[next] = Some(at);
                if next == to {
                    let mut path = vec![to];
                    let mut back = at;
                    while back != from {
                        path.push(back);
                        back = previous[back]?;
                    }
                    path.reverse();
                    return Some(path);
                }
                queue.push_back(next);
            }
        }
        None
    }

    fn refresh_slots(&mut self, library: &dyn ClipLibrary) {
        let revision = library.revision();
        if self.slot_revision == Some(revision) && self.slots.len() == self.compiled.slots.len() {
            return;
        }

        self.slot_revision = Some(revision);
        self.slots = self
            .compiled
            .slots
            .iter()
            .map(|name| {
                let clip = library.clip(name);
                Slot {
                    length: clip.as_ref().map_or(0.0, |clip| clip.length()),
                    looped: clip.as_ref().is_some_and(|clip| clip.looped),
                    clip,
                }
            })
            .collect();
        self.binding_key = None;
    }

    fn leaves(&self, motion: &CMotion, weight: f32, speed: f32, out: &mut Vec<Leaf>) {
        if weight <= 1.0e-5 {
            return;
        }
        match motion {
            CMotion::Empty => {}
            CMotion::Clip(slot) => out.push(Leaf {
                slot: *slot,
                weight,
                speed,
            }),
            CMotion::Blend1D { param, points } => {
                let x = param.map_or(0.0, |index| self.params[index]);
                let at: Vec<f32> = points.iter().map(|point| point.0).collect();
                for (point, share) in points.iter().zip(super::blend::weights_1d(&at, x)) {
                    self.leaves(&point.1, weight * share, speed * point.2, out);
                }
            }
            CMotion::Blend2D { x, y, mode, points } => {
                let at = Vec2::new(
                    x.map_or(0.0, |index| self.params[index]),
                    y.map_or(0.0, |index| self.params[index]),
                );
                let samples: Vec<Vec2> = points.iter().map(|point| point.0).collect();
                for (point, share) in points
                    .iter()
                    .zip(super::blend::weights_2d(&samples, at, *mode))
                {
                    self.leaves(&point.1, weight * share, speed * point.2, out);
                }
            }
            CMotion::Direct { children } => {
                for (param, child) in children {
                    let share = param
                        .map_or(0.0, |index| self.params[index])
                        .clamp(0.0, 1.0);
                    self.leaves(child, weight * share, speed, out);
                }
            }
        }
    }

    fn state_leaves(&self, layer: usize, state: usize) -> Vec<Leaf> {
        let mut out = Vec::new();
        self.leaves(
            &self.compiled.layers[layer].states[state].motion,
            1.0,
            1.0,
            &mut out,
        );
        out
    }

    fn timing(&self, layer: usize, state: usize, leaves: &[Leaf]) -> (f32, bool) {
        let compiled = &self.compiled.layers[layer].states[state];
        let mut weight = 0.0;
        let mut length = 0.0;
        let mut any_loop = false;
        for leaf in leaves {
            let Some(slot) = self.slots.get(leaf.slot) else {
                continue;
            };
            if slot.clip.is_none() || slot.length <= f32::EPSILON {
                continue;
            }
            let speed = if leaf.speed.abs() > 1.0e-4 {
                leaf.speed.abs()
            } else {
                1.0e-4
            };
            weight += leaf.weight;
            length += leaf.weight * slot.length / speed;
            any_loop |= slot.looped;
        }
        let length = if weight > 1.0e-5 {
            length / weight
        } else {
            1.0
        };
        let looped = match compiled.playback {
            Playback::Loop => true,
            Playback::Once => false,
            Playback::Auto => any_loop || weight <= 1.0e-5,
        };
        (length.max(1.0e-3), looped)
    }

    fn state_speed(&self, layer: usize, state: usize) -> f32 {
        let compiled = &self.compiled.layers[layer].states[state];
        compiled.speed * compiled.speed_param.map_or(1.0, |index| self.params[index])
    }

    fn advance_play(&self, layer: usize, play: &mut Play, dt: f32) {
        let leaves = self.state_leaves(layer, play.state);
        let (length, looped) = self.timing(layer, play.state, &leaves);
        play.last = play.progress;
        let ahead: f32 = leaves
            .iter()
            .map(|leaf| leaf.weight * leaf.speed.signum())
            .sum();
        let way = if ahead < 0.0 { -1.0 } else { 1.0 };
        let step = dt * way * self.state_speed(layer, play.state) / length;
        play.progress += step;
        if !looped {
            play.progress = play.progress.clamp(0.0, 1.0);
        } else if play.progress < 0.0 {
            play.progress += 1.0 + play.progress.abs().floor();
            play.last += 1.0 + play.last.abs().floor();
        }
    }

    fn exit_reached(&self, layer: usize, play: &Play, exit: f32) -> bool {
        let leaves = self.state_leaves(layer, play.state);
        let (_, looped) = self.timing(layer, play.state, &leaves);
        if !looped {
            return play.progress >= exit.min(1.0) - 1.0e-5;
        }
        if exit <= 1.0 {
            (play.progress - exit).floor() > (play.last - exit).floor()
        } else {
            play.last < exit && play.progress >= exit
        }
    }

    fn conditions_hold(&self, transition: &CTransition) -> bool {
        !transition.broken
            && transition
                .conditions
                .iter()
                .all(|(param, op, value)| op.holds(self.params[*param], *value))
    }

    fn start(
        &mut self,
        layer: usize,
        to: usize,
        duration: f32,
        ease: TransitionEase,
        interruptible: bool,
        offset: f32,
        def: Option<usize>,
    ) {
        let compiled = &self.compiled.layers[layer];
        let to_name = compiled.states[to].name.clone();
        let layer_name = compiled.name.clone();
        let run = &mut self.layers[layer];
        let from_name = run
            .current
            .map(|play| compiled.states[play.state].name.clone());
        let next = Play::new(to, offset);
        if duration <= f32::EPSILON || run.current.is_none() {
            run.current = Some(next);
            run.fade = None;
        } else {
            let source = match (&run.fade, &run.last_pose) {
                (Some(_), Some(pose)) => Source::Frozen(Box::new(pose.clone())),
                _ => Source::Live(run.current.unwrap_or(next)),
            };
            run.current = Some(next);
            run.fade = Some(Fade {
                source,
                elapsed: 0.0,
                duration,
                ease,
                interruptible,
                def,
            });
        }
        self.events.push(GraphEvent::StateChanged {
            layer: layer_name,
            from: from_name,
            to: to_name,
        });
    }

    fn fire_transition(&mut self, layer: usize, transition: &CTransition) {
        for (param, _, _) in &transition.conditions {
            if self.def.parameters[*param].kind == ParameterKind::Trigger {
                self.params[*param] = 0.0;
            }
        }
        self.start(
            layer,
            transition.to,
            transition.duration,
            transition.ease,
            transition.interruptible,
            transition.offset,
            Some(transition.def),
        );
    }

    fn choose(&self, layer: usize) -> Option<CTransition> {
        let run = &self.layers[layer];
        let play = run.current?;
        if run.fade.as_ref().is_some_and(|fade| !fade.interruptible) {
            return None;
        }
        let compiled = &self.compiled.layers[layer];
        if let Some(next) = run.travel.first().copied() {
            let transition = compiled.states[play.state]
                .transitions
                .iter()
                .chain(&compiled.any)
                .find(|transition| transition.to == next)?;
            let ready = transition
                .exit_time
                .is_none_or(|exit| self.exit_reached(layer, &play, exit));
            return ready.then(|| transition.clone());
        }
        for transition in &compiled.any {
            if transition.to == play.state && !transition.restart {
                continue;
            }
            if self.conditions_hold(transition)
                && transition
                    .exit_time
                    .is_none_or(|exit| self.exit_reached(layer, &play, exit))
            {
                return Some(transition.clone());
            }
        }
        for transition in &compiled.states[play.state].transitions {
            if self.conditions_hold(transition)
                && transition
                    .exit_time
                    .is_none_or(|exit| self.exit_reached(layer, &play, exit))
            {
                return Some(transition.clone());
            }
        }
        None
    }

    pub fn advance(&mut self, dt: f32, library: &dyn ClipLibrary) {
        self.refresh_slots(library);
        let dt = if dt.is_finite() {
            dt.max(0.0) * self.speed
        } else {
            0.0
        };
        for layer in 0..self.layers.len() {
            self.layers[layer].weight.step(dt.abs());
            if let Some(mut play) = self.layers[layer].current {
                self.advance_play(layer, &mut play, dt);
                self.layers[layer].current = Some(play);
            }
            let mut source = match self.layers[layer].fade.as_ref().map(|fade| &fade.source) {
                Some(Source::Live(play)) => Some(*play),
                _ => None,
            };
            if let Some(play) = source.as_mut() {
                self.advance_play(layer, play, dt);
            }
            if let Some(fade) = self.layers[layer].fade.as_mut() {
                if let (Source::Live(live), Some(play)) = (&mut fade.source, source) {
                    *live = play;
                }
                fade.elapsed += dt.abs();
                if fade.elapsed >= fade.duration {
                    self.layers[layer].fade = None;
                }
            }
            while let (Some(next), Some(play)) = (
                self.layers[layer].travel.first().copied(),
                self.layers[layer].current,
            ) {
                if next != play.state {
                    break;
                }
                self.layers[layer].travel.remove(0);
            }
            if let Some(transition) = self.choose(layer) {
                self.fire_transition(layer, &transition);
            }
        }
        self.sync();
        self.collect_markers();
    }

    fn sync(&mut self) {
        if self.compiled.syncs.is_empty() {
            return;
        }
        let mut members: Vec<(usize, usize, bool, f32)> = Vec::new();
        for (layer, run) in self.layers.iter().enumerate() {
            let states = &self.compiled.layers[layer].states;
            let weight = run.weight.current.max(1.0e-4);
            let alpha = run.fade.as_ref().map_or(1.0, Fade::alpha);
            if let Some(play) = run.current
                && let Some(group) = states[play.state].sync
            {
                members.push((group, layer, false, weight * alpha.max(1.0e-4)));
            }
            if let Some(Fade {
                source: Source::Live(play),
                ..
            }) = &run.fade
                && let Some(group) = states[play.state].sync
            {
                members.push((group, layer, true, weight * (1.0 - alpha)));
            }
        }
        for group in 0..self.compiled.syncs.len() {
            let in_group: Vec<&(usize, usize, bool, f32)> =
                members.iter().filter(|member| member.0 == group).collect();
            if in_group.len() < 2 {
                continue;
            }
            let leader = in_group
                .iter()
                .max_by(|a, b| a.3.total_cmp(&b.3))
                .copied()
                .copied();
            let Some((_, leader_layer, leader_source, _)) = leader else {
                continue;
            };
            let Some(leader_play) = self.play_of(leader_layer, leader_source) else {
                continue;
            };
            let leader_clip = self.top_clip(leader_layer, leader_play.state);
            let phase = leader_play.progress.rem_euclid(1.0);
            for member in in_group {
                if member.1 == leader_layer && member.2 == leader_source {
                    continue;
                }
                let Some(mut play) = self.play_of(member.1, member.2) else {
                    continue;
                };
                let follower_clip = self.top_clip(member.1, play.state);
                let target = match (&leader_clip, &follower_clip) {
                    (Some(from), Some(to)) => marker_phase(from, phase, to).unwrap_or(phase),
                    _ => phase,
                };
                let whole = play.progress.floor();
                let mut next = whole + target;
                if next < play.last - 0.5 {
                    next += 1.0;
                }
                play.progress = next;
                self.set_play(member.1, member.2, play);
            }
        }
    }

    fn play_of(&self, layer: usize, source: bool) -> Option<Play> {
        let run = self.layers.get(layer)?;
        if source {
            match &run.fade {
                Some(Fade {
                    source: Source::Live(play),
                    ..
                }) => Some(*play),
                _ => None,
            }
        } else {
            run.current
        }
    }

    fn set_play(&mut self, layer: usize, source: bool, play: Play) {
        let Some(run) = self.layers.get_mut(layer) else {
            return;
        };
        if source {
            if let Some(Fade {
                source: Source::Live(live),
                ..
            }) = &mut run.fade
            {
                *live = play;
            }
        } else {
            run.current = Some(play);
        }
    }

    fn top_clip(&self, layer: usize, state: usize) -> Option<Arc<Clip>> {
        let leaves = self.state_leaves(layer, state);
        let top = leaves
            .iter()
            .filter(|leaf| {
                self.slots
                    .get(leaf.slot)
                    .is_some_and(|slot| slot.clip.is_some())
            })
            .max_by(|a, b| a.weight.total_cmp(&b.weight))?;
        self.slots[top.slot].clip.clone()
    }

    fn collect_markers(&mut self) {
        for layer in 0..self.layers.len() {
            let run = &self.layers[layer];
            let alpha = run.fade.as_ref().map_or(1.0, Fade::alpha);
            let play = if alpha >= 0.5 {
                run.current
            } else {
                match &run.fade {
                    Some(Fade {
                        source: Source::Live(play),
                        ..
                    }) => Some(*play),
                    _ => run.current,
                }
            };
            let Some(play) = play else {
                continue;
            };
            if (play.progress - play.last).abs() <= f32::EPSILON {
                continue;
            }
            let Some(clip) = self.top_clip(layer, play.state) else {
                continue;
            };
            if clip.events.is_empty() {
                continue;
            }
            let leaves = self.state_leaves(layer, play.state);
            let (_, looped) = self.timing(layer, play.state, &leaves);
            let length = clip.length();
            let (from, to) = (play.last * length, play.progress * length);
            let compiled = &self.compiled.layers[layer];
            let state = compiled.states[play.state].name.clone();
            let crossed: Vec<(String, String)> = crossed_events(&clip, from, to, looped)
                .into_iter()
                .map(|event| (event.name.clone(), event.value.clone()))
                .collect();
            for (name, value) in crossed {
                self.events.push(GraphEvent::Marker {
                    layer: compiled.name.clone(),
                    state: state.clone(),
                    name,
                    value,
                });
            }
        }
    }

    pub fn take_events(&mut self) -> Vec<GraphEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn root_motion(&self) -> Transform {
        self.root_motion
    }

    fn ensure_bindings(
        &mut self,
        layout: &RigLayout,
        retarget: Option<(&RetargetProfileDef, &Arc<RetargetBinding>)>,
    ) {
        let key = (
            layout.signature(),
            retarget.map_or(0, |(_, binding)| Arc::as_ptr(binding) as usize),
        );
        if self.binding_key == Some(key) && self.bindings.len() == self.slots.len() {
            return;
        }
        self.binding_key = Some(key);
        self.bindings = self
            .slots
            .iter()
            .map(|slot| {
                slot.clip
                    .as_ref()
                    .map(|clip| ClipBinding::bind(clip, layout, retarget))
            })
            .collect();
        self.references = vec![None; self.slots.len()];
        self.masks = self
            .compiled
            .layers
            .iter()
            .map(|layer| {
                layer
                    .mask
                    .and_then(|mask| self.def.masks.get(mask))
                    .map(|mask| mask.resolve(layout))
            })
            .collect();
    }

    fn sample_leaf(
        &mut self,
        leaf: Leaf,
        progress: f32,
        joints: usize,
        additive: bool,
        out: &mut Pose,
    ) -> bool {
        let Some(slot) = self.slots.get(leaf.slot) else {
            return false;
        };
        let Some(clip) = slot.clip.clone() else {
            return false;
        };
        let Some(binding) = self.bindings.get(leaf.slot).and_then(Option::as_ref) else {
            return false;
        };
        let time = local_time(progress, slot.length, slot.looped);
        sample_clip(&clip, binding, time, joints, &mut self.scratch, out);
        if additive {
            if self.references[leaf.slot].is_none() {
                let mut reference = Pose::default();
                sample_clip(
                    &clip,
                    binding,
                    0.0,
                    joints,
                    &mut self.scratch,
                    &mut reference,
                );
                self.references[leaf.slot] = Some(reference);
            }
            if let Some(reference) = &self.references[leaf.slot] {
                out.subtract(reference);
            }
        }
        true
    }

    fn eval_play(&mut self, layer: usize, play: Play, joints: usize, out: &mut Pose) {
        let additive = self.compiled.layers[layer].blend == LayerBlend::Additive;
        let mut leaves = std::mem::take(&mut self.leaf_scratch);
        leaves.clear();
        self.leaves(
            &self.compiled.layers[layer].states[play.state].motion,
            1.0,
            1.0,
            &mut leaves,
        );
        if leaves.len() == 1 {
            if !self.sample_leaf(leaves[0], play.progress, joints, additive, out) {
                out.reset(joints);
            } else if leaves[0].weight < 1.0 {
                out.cover
                    .iter_mut()
                    .for_each(|cover| *cover *= leaves[0].weight);
            }
        } else {
            let mut mix = PoseMix::new(joints);
            let mut sample = Pose::default();
            let mut total = 0.0;
            for leaf in &leaves {
                if self.sample_leaf(*leaf, play.progress, joints, additive, &mut sample) {
                    mix.add(&sample, leaf.weight);
                    total += leaf.weight;
                }
            }
            mix.finish(out);
            if total < 1.0 {
                out.cover.iter_mut().for_each(|cover| *cover *= total);
            }
        }
        self.leaf_scratch = leaves;
    }

    pub fn evaluate(
        &mut self,
        library: &dyn ClipLibrary,
        layout: &RigLayout,
        retarget: Option<(&RetargetProfileDef, &Arc<RetargetBinding>)>,
        out: &mut Pose,
    ) {
        self.refresh_slots(library);
        self.ensure_bindings(layout, retarget);
        let joints = layout.len();
        out.reset(joints);
        let mut layer_pose = std::mem::take(&mut self.layer_scratch);
        let mut source_pose = std::mem::take(&mut self.source_scratch);
        for layer in 0..self.layers.len() {
            let Some(current) = self.layers[layer].current else {
                continue;
            };
            self.eval_play(layer, current, joints, &mut layer_pose);
            let fade = self.layers[layer].fade.clone();
            if let Some(fade) = fade {
                let alpha = fade.alpha();
                match &fade.source {
                    Source::Live(play) => self.eval_play(layer, *play, joints, &mut source_pose),
                    Source::Frozen(pose) => source_pose.clone_from(pose),
                }
                let mut mix = PoseMix::new(joints);
                mix.add(&source_pose, 1.0 - alpha);
                mix.add(&layer_pose, alpha);
                let mut mixed = Pose::default();
                mix.finish(&mut mixed);
                for index in 0..joints {
                    let cover =
                        source_pose.cover[index] * (1.0 - alpha) + layer_pose.cover[index] * alpha;
                    mixed.cover[index] = cover.clamp(0.0, 1.0);
                }
                layer_pose = mixed;
            }
            let weight = self.layers[layer].weight.current;
            let mask = self.masks.get(layer).and_then(Option::as_deref);
            match self.compiled.layers[layer].blend {
                LayerBlend::Override => out.overlay(&layer_pose, weight, mask),
                LayerBlend::Additive => out.add(&layer_pose, weight, mask),
            }
            match &mut self.layers[layer].last_pose {
                Some(last) => last.clone_from(&layer_pose),
                last @ None => *last = Some(layer_pose.clone()),
            }
        }
        self.layer_scratch = layer_pose;
        self.source_scratch = source_pose;
        self.root_motion = Transform::IDENTITY;
        if self.def.root_motion == RootMotion::Extract {
            self.extract_root_motion(layout, out);
        }
    }

    fn extract_root_motion(&mut self, layout: &RigLayout, out: &mut Pose) {
        let Some(root_joint) = layout
            .joints
            .iter()
            .position(|joint| joint.up.is_none() && Some(joint.object0) == layout.root)
        else {
            return;
        };
        let joint = &layout.joints[root_joint];
        let frame = joint.c0.rotation;
        let mut travel = Vec3::ZERO;
        let mut turn = 0.0f32;
        if let Some(run) = self.layers.first() {
            let alpha = run.fade.as_ref().map_or(1.0, Fade::alpha);
            let mut plays: Vec<(Play, f32)> = Vec::new();
            if let Some(play) = run.current {
                plays.push((play, alpha));
            }
            if let Some(Fade {
                source: Source::Live(play),
                ..
            }) = &run.fade
            {
                plays.push((*play, 1.0 - alpha));
            }
            for (play, weight) in plays {
                for leaf in self.state_leaves(0, play.state) {
                    let Some(slot) = self.slots.get(leaf.slot) else {
                        continue;
                    };
                    let Some(clip) = &slot.clip else {
                        continue;
                    };
                    let Some(track) = clip
                        .track_under(super::pose::track_parent(joint), &joint.child)
                        .or_else(|| clip.track(&joint.child))
                    else {
                        continue;
                    };
                    let (moved, yaw) =
                        track_travel(track, play.last, play.progress, slot.length, slot.looped);
                    travel += moved * leaf.weight * weight;
                    turn += yaw * leaf.weight * weight;
                }
            }
        }
        let travel = frame * travel;
        self.root_motion = Transform::new(
            Vec3::new(travel.x, 0.0, travel.z),
            Quat::from_rotation_y(turn),
        );
        if let Some(local) = out.local.get_mut(root_joint) {
            let mut moved = frame * local.translation;
            moved.x = 0.0;
            moved.z = 0.0;
            local.translation = frame.inverse() * moved;
            let spun = frame * local.rotation * frame.inverse();
            let (_, twist) = swing_twist(spun, Vec3::Y);
            local.rotation = (frame.inverse() * (spun * twist.inverse()) * frame).normalize();
        }
    }

    fn play_debug(&self, layer: usize, play: &Play) -> PlayDebug {
        let leaves = self.state_leaves(layer, play.state);
        let (length, looped) = self.timing(layer, play.state, &leaves);
        PlayDebug {
            state: self.compiled.layers[layer].states[play.state].name.clone(),
            progress: play.progress,
            length,
            looped,
            leaves: leaves
                .iter()
                .map(|leaf| (self.compiled.slots[leaf.slot].clone(), leaf.weight))
                .collect(),
        }
    }

    pub fn debug(&self) -> GraphDebug {
        GraphDebug {
            layers: self
                .layers
                .iter()
                .enumerate()
                .map(|(layer, run)| LayerDebug {
                    name: self.compiled.layers[layer].name.clone(),
                    weight: run.weight.current,
                    current: run
                        .current
                        .as_ref()
                        .map(|play| self.play_debug(layer, play)),
                    source: match &run.fade {
                        Some(Fade {
                            source: Source::Live(play),
                            ..
                        }) => Some(self.play_debug(layer, play)),
                        _ => None,
                    },
                    blend: run.fade.as_ref().map_or(1.0, Fade::alpha),
                    frozen: matches!(
                        run.fade,
                        Some(Fade {
                            source: Source::Frozen(_),
                            ..
                        })
                    ),
                    transition: run.fade.as_ref().and_then(|fade| fade.def),
                    travel: run
                        .travel
                        .iter()
                        .map(|state| self.compiled.layers[layer].states[*state].name.clone())
                        .collect(),
                })
                .collect(),
            params: self.named_params(),
            root_motion: self.root_motion,
        }
    }
}

fn marker_phase(leader: &Clip, phase: f32, follower: &Clip) -> Option<f32> {
    let lead_length = leader.length();
    let follow_length = follower.length();
    if lead_length <= f32::EPSILON || follow_length <= f32::EPSILON {
        return None;
    }
    let shared: Vec<&super::clip::ClipEvent> = leader
        .events
        .iter()
        .filter(|event| follower.events.iter().any(|other| other.name == event.name))
        .collect();
    if shared.is_empty() {
        return None;
    }
    let time = phase * lead_length;
    let before = shared
        .iter()
        .rposition(|event| event.time <= time)
        .unwrap_or(shared.len() - 1);
    let after = (before + 1) % shared.len();
    let start = shared[before].time;
    let mut end = shared[after].time;
    if end <= start {
        end += lead_length;
    }
    let mut at = time;
    if at < start {
        at += lead_length;
    }
    let fraction = if end - start > f32::EPSILON {
        ((at - start) / (end - start)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let occurrence = |events: &[&super::clip::ClipEvent], index: usize| {
        events[..index]
            .iter()
            .filter(|event| event.name == events[index].name)
            .count()
    };
    let find = |name: &str, nth: usize| -> Option<f32> {
        let matching: Vec<f32> = follower
            .events
            .iter()
            .filter(|event| event.name == name)
            .map(|event| event.time)
            .collect();
        matching.get(nth % matching.len().max(1)).copied()
    };
    let from = find(&shared[before].name, occurrence(&shared, before))?;
    let mut to = find(&shared[after].name, occurrence(&shared, after))?;
    if to <= from {
        to += follow_length;
    }
    let time = from + (to - from) * fraction;
    Some((time / follow_length).rem_euclid(1.0))
}

fn track_travel(track: &ClipTrack, from: f32, to: f32, length: f32, looped: bool) -> (Vec3, f32) {
    let at = |progress: f32| -> (Vec3, Quat) {
        let time = local_time(progress, length, looped);
        track
            .sample(time)
            .map_or((Vec3::ZERO, Quat::IDENTITY), |sample| {
                (sample.position, sample.rotation)
            })
    };
    let yaw = |rotation: Quat| {
        let (_, twist) = swing_twist(rotation, Vec3::Y);
        let (axis, angle) = twist.to_axis_angle();
        if axis.y < 0.0 { -angle } else { angle }
    };
    if !looped || length <= f32::EPSILON {
        let (a, ra) = at(from);
        let (b, rb) = at(to);
        return (b - a, wrap_angle(yaw(rb) - yaw(ra)));
    }
    let cycles = to.floor() - from.floor();
    if cycles.abs() < 0.5 {
        let (a, ra) = at(from);
        let (b, rb) = at(to);
        return (b - a, wrap_angle(yaw(rb) - yaw(ra)));
    }
    let (start, rs) = at(0.0);
    let end_sample = track
        .keys
        .last()
        .map_or((Vec3::ZERO, Quat::IDENTITY), |key| {
            (key.sample.position, key.sample.rotation)
        });
    let whole = end_sample.0 - start;
    let whole_turn = wrap_angle(yaw(end_sample.1) - yaw(rs));
    let (a, ra) = at(from);
    let (b, rb) = at(to);
    let first = end_sample.0 - a;
    let last = b - start;
    let middle = (cycles - 1.0).max(0.0);
    (
        first + whole * middle + last,
        wrap_angle(yaw(end_sample.1) - yaw(ra))
            + whole_turn * middle
            + wrap_angle(yaw(rb) - yaw(rs)),
    )
}

fn wrap_angle(angle: f32) -> f32 {
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

pub fn swing_twist(rotation: Quat, axis: Vec3) -> (Quat, Quat) {
    let projection = axis * Vec3::new(rotation.x, rotation.y, rotation.z).dot(axis);
    let twist = Quat::from_xyzw(projection.x, projection.y, projection.z, rotation.w);
    let twist = if twist.length_squared() <= 1.0e-10 {
        Quat::IDENTITY
    } else {
        twist.normalize()
    };
    ((rotation * twist.inverse()).normalize(), twist)
}
