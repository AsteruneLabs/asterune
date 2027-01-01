use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use super::graph_eval::{ClipLibrary, GraphEvent, GraphRuntime};
use super::mixer::{Contribution, Layer, RigCache, compose, target_model};
use super::pose::{Pose, Transform};
use super::rig_runtime::{self, graph_clip_sequence};
use super::{Clip, ClipMarker, GraphDef, RetargetBinding, RetargetProfileDef, RigLayout, sample};
use crate::instance::{InstanceComponent, InstanceId};
use crate::world::{EventLog, World};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AnimationTarget {
    Model(InstanceId),
}

#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
pub struct TrackId(u64);

#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
pub struct GraphId(u64);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AnimationSource {
    Track(TrackId),
    Graph(GraphId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnimationEventKind {
    Played,
    KeyframeReached(String),
    MarkerReached { name: String, value: String },
    DidLoop,
    Stopped,
    Graph(GraphEvent),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationEvent {
    pub source: AnimationSource,
    pub kind: AnimationEventKind,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Track {
    pub(crate) target: AnimationTarget,
    pub(crate) animation_id: InstanceId,
    pub(crate) sequence_id: Option<InstanceId>,
    pub(crate) playing: bool,
    pub(crate) active: bool,
    pub(crate) speed: f32,
    pub(crate) time_position: f32,
    pub(crate) weight_current: f32,
    weight_start: f32,
    pub(crate) weight_target: f32,
    fade_elapsed: f32,
    fade_time: f32,
    pub(crate) priority_override: Option<u32>,
    pub(crate) looped_override: Option<bool>,
    pub(crate) watched_markers: HashSet<String>,
    pub(crate) name: String,
    unowned: bool,
}

impl Track {
    fn new(target: AnimationTarget, animation_id: InstanceId) -> Self {
        Self {
            target,
            animation_id,
            sequence_id: None,
            playing: false,
            active: false,
            speed: 1.0,
            time_position: 0.0,
            weight_current: 0.0,
            weight_start: 0.0,
            weight_target: 1.0,
            fade_elapsed: 0.0,
            fade_time: 0.0,
            priority_override: None,
            looped_override: None,
            watched_markers: HashSet::new(),
            name: "AnimationTrack".to_owned(),
            unowned: false,
        }
    }

    pub fn target(&self) -> AnimationTarget {
        self.target
    }

    pub fn animation(&self) -> InstanceId {
        self.animation_id
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    #[doc(hidden)]
    pub fn adjust_speed(&mut self, speed: f32) {
        self.speed = speed;
    }

    #[doc(hidden)]
    pub fn watch_marker(&mut self, name: String) {
        self.watched_markers.insert(name);
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn time_position(&self) -> f32 {
        self.time_position
    }

    pub fn weight(&self) -> f32 {
        self.weight_current
    }

    pub fn weight_target(&self) -> f32 {
        self.weight_target
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

pub struct GraphPlayer {
    pub(crate) target: AnimationTarget,
    pub(crate) graph: InstanceId,
    pub(crate) runtime: GraphRuntime,
    pub(crate) playing: bool,
    pub(crate) active: bool,
    pub(crate) weight: f32,
    weight_from: f32,
    pub(crate) weight_to: f32,
    fade_elapsed: f32,
    fade_time: f32,
    pub(crate) priority: u32,
    pub(crate) root_motion: Transform,
    pub(crate) root_velocity: glam::Vec3,
    unowned: bool,
    ik: Vec<super::controls::ControlState>,
}

pub(crate) const GRAPH_DEFAULT_PRIORITY: u32 = 1;

impl GraphPlayer {
    fn new(target: AnimationTarget, graph: InstanceId, def: Arc<GraphDef>) -> Self {
        Self {
            target,
            graph,
            runtime: GraphRuntime::new(def),
            playing: true,
            active: true,
            weight: 1.0,
            weight_from: 1.0,
            weight_to: 1.0,
            fade_elapsed: 0.0,
            fade_time: 0.0,
            priority: GRAPH_DEFAULT_PRIORITY,
            root_motion: Transform::IDENTITY,
            root_velocity: glam::Vec3::ZERO,
            unowned: false,
            ik: Vec::new(),
        }
    }

    pub fn target(&self) -> AnimationTarget {
        self.target
    }

    pub fn graph(&self) -> InstanceId {
        self.graph
    }

    pub fn runtime(&self) -> &GraphRuntime {
        &self.runtime
    }

    pub fn runtime_mut(&mut self) -> &mut GraphRuntime {
        &mut self.runtime
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn weight(&self) -> f32 {
        self.weight
    }

    pub fn priority(&self) -> u32 {
        self.priority
    }

    pub fn set_priority(&mut self, priority: u32) {
        self.priority = priority;
    }

    pub fn root_motion(&self) -> Transform {
        self.root_motion
    }

    pub fn fade_to(&mut self, weight: f32, time: f32) {
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if time <= f32::EPSILON {
            self.weight = weight;
            self.weight_from = weight;
            self.weight_to = weight;
            self.fade_time = 0.0;
            return;
        }
        self.weight_from = self.weight;
        self.weight_to = weight;
        self.fade_elapsed = 0.0;
        self.fade_time = time;
    }

    fn step_weight(&mut self, dt: f32) {
        if self.fade_time <= f32::EPSILON {
            self.weight = self.weight_to;
        } else {
            self.fade_elapsed = (self.fade_elapsed + dt).min(self.fade_time);
            self.weight = lerp_f32(
                self.weight_from,
                self.weight_to,
                self.fade_elapsed / self.fade_time,
            );
            if self.fade_elapsed >= self.fade_time {
                self.fade_time = 0.0;
            }
        }
        if !self.playing && self.weight <= 1.0e-4 {
            self.active = false;
        }
    }

    fn rank(&self) -> u8 {
        priority_rank(self.priority)
    }

    fn capture(&self) -> CapturedGraph {
        CapturedGraph {
            target: self.target,
            graph: self.graph,
            playing: self.playing,
            active: self.active,
            weight: self.weight_to,
            priority: self.priority,
            unowned: self.unowned,
            state: self.runtime.capture(),
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CapturedGraph {
    target: AnimationTarget,
    graph: InstanceId,
    playing: bool,
    active: bool,
    weight: f32,
    priority: u32,
    unowned: bool,
    state: super::graph_eval::GraphState,
}

struct CachedClip {
    key: (u64, u64),
    clip: Arc<Clip>,
}

type ClipCache = Mutex<HashMap<InstanceId, CachedClip>>;

fn cached(clips: &ClipCache, world: &World, sequence_id: InstanceId) -> Option<Arc<Clip>> {
    let arena = world.instances();
    let key = (arena.animation_revision(), sequence_id);
    let mut clips = clips
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(cached) = clips.get(&sequence_id)
        && cached.key == key
    {
        return Some(Arc::clone(&cached.clip));
    }
    let clip = Arc::new(Clip::from_arena(arena, sequence_id)?);
    if clips.len() > 256 {
        clips.retain(|id, _| arena.get(*id).is_some());
    }
    clips.insert(
        sequence_id,
        CachedClip {
            key,
            clip: Arc::clone(&clip),
        },
    );
    Some(clip)
}

struct GraphClips<'a> {
    world: &'a World,
    clips: &'a ClipCache,
    graph: InstanceId,
}

impl ClipLibrary for GraphClips<'_> {
    fn clip(&self, name: &str) -> Option<Arc<Clip>> {
        let sequence = graph_clip_sequence(self.world.instances(), self.graph, name)?;
        cached(self.clips, self.world, sequence)
    }

    fn revision(&self) -> u64 {
        self.world.instances().animation_revision()
    }
}

#[derive(Default)]
pub struct AnimationPlayer {
    tracks: HashMap<TrackId, Track>,
    active_tracks: Vec<TrackId>,
    graphs: HashMap<GraphId, GraphPlayer>,
    active_graphs: Vec<GraphId>,
    next_id: u64,
    clips: ClipCache,
    rigs: RigCache,
    events: EventLog<AnimationEvent>,
    released: Arc<Mutex<Vec<AnimationSource>>>,
    pub(crate) replica: super::replica::Replica,
}

impl AnimationPlayer {
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.get(&id)
    }

    pub fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.tracks.get_mut(&id)
    }

    pub fn graph(&self, id: GraphId) -> Option<&GraphPlayer> {
        self.graphs.get(&id)
    }

    pub fn graph_mut(&mut self, id: GraphId) -> Option<&mut GraphPlayer> {
        self.graphs.get_mut(&id)
    }

    pub fn graph_ids(&self) -> impl Iterator<Item = GraphId> + '_ {
        self.graphs.keys().copied()
    }

    pub fn follows(&self, target: InstanceId) -> bool {
        self.replica.follows(target)
    }

    pub fn active_tracks(&self) -> impl Iterator<Item = (TrackId, &Track)> {
        self.active_tracks
            .iter()
            .filter_map(|id| Some((*id, self.tracks.get(id)?)))
    }

    pub fn active_graphs(&self) -> impl Iterator<Item = (GraphId, &GraphPlayer)> {
        self.active_graphs
            .iter()
            .filter_map(|id| Some((*id, self.graphs.get(id)?)))
    }

    pub fn events(&self) -> &EventLog<AnimationEvent> {
        &self.events
    }

    pub fn release_queue(&self) -> Arc<Mutex<Vec<AnimationSource>>> {
        Arc::clone(&self.released)
    }

    pub fn reclaim(&mut self, source: AnimationSource) {
        match source {
            AnimationSource::Track(id) => {
                if let Some(track) = self.tracks.get_mut(&id) {
                    track.unowned = false;
                }
            }
            AnimationSource::Graph(id) => {
                if let Some(graph) = self.graphs.get_mut(&id) {
                    graph.unowned = false;
                }
            }
        }
    }

    fn next(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn activate_track(&mut self, id: TrackId) {
        if !self.active_tracks.contains(&id) {
            self.active_tracks.push(id);
        }
    }

    fn activate_graph(&mut self, id: GraphId) {
        if !self.active_graphs.contains(&id) {
            self.active_graphs.push(id);
        }
    }

    fn cached_clip(&self, world: &World, sequence_id: InstanceId) -> Option<Arc<Clip>> {
        cached(&self.clips, world, sequence_id)
    }

    fn collect(&mut self) {
        let released: Vec<AnimationSource> = std::mem::take(
            &mut *self
                .released
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for source in released {
            match source {
                AnimationSource::Track(id) => {
                    if let Some(track) = self.tracks.get_mut(&id) {
                        track.unowned = true;
                    }
                }
                AnimationSource::Graph(id) => {
                    if let Some(graph) = self.graphs.get_mut(&id) {
                        graph.unowned = true;
                    }
                }
            }
        }
        self.tracks
            .retain(|_, track| !(track.unowned && !track.active));
        self.graphs
            .retain(|_, graph| !(graph.unowned && !graph.active));
    }
}

pub(crate) fn resolve_animation_sequence(
    world: &World,
    animation_id: InstanceId,
) -> Option<InstanceId> {
    rig_runtime::animation_sequence(world.instances(), animation_id)
}

pub(crate) fn priority_rank(priority: u32) -> u8 {
    match priority {
        0 => 1,
        1 => 2,
        2 => 3,
        3 => 4,
        4 => 5,
        5 => 6,
        _ => 0,
    }
}

pub(crate) struct TimeAdvance {
    pub(crate) time: f32,
    pub(crate) loops: usize,
    pub(crate) stopped: bool,
}

const MAX_LOOPS_PER_STEP: usize = 16;

pub(crate) fn advance_track_time(
    old_time: f32,
    delta: f32,
    length: f32,
    looped: bool,
) -> TimeAdvance {
    let raw = old_time + delta;
    if length <= 0.0 {
        return TimeAdvance {
            time: raw.max(0.0),
            loops: 0,
            stopped: false,
        };
    }
    if looped {
        let loops = if raw >= length {
            (raw / length).floor() as usize
        } else if raw < 0.0 {
            (-raw / length).ceil() as usize
        } else {
            0
        };
        return TimeAdvance {
            time: raw.rem_euclid(length),
            loops: loops.min(MAX_LOOPS_PER_STEP),
            stopped: false,
        };
    }
    if delta >= 0.0 && raw >= length {
        TimeAdvance {
            time: length,
            loops: 0,
            stopped: true,
        }
    } else if delta < 0.0 && raw <= 0.0 {
        TimeAdvance {
            time: 0.0,
            loops: 0,
            stopped: true,
        }
    } else {
        TimeAdvance {
            time: raw,
            loops: 0,
            stopped: false,
        }
    }
}

pub(crate) fn crossed_markers(
    clip: &Clip,
    old_time: f32,
    advance: &TimeAdvance,
    speed: f32,
) -> Vec<String> {
    let mut crossed = Vec::new();
    if clip.markers.is_empty() || speed == 0.0 {
        return crossed;
    }
    let length = clip.length();
    let forward = speed > 0.0;
    let mut intervals: Vec<(f32, f32)> = Vec::new();
    if advance.loops == 0 {
        intervals.push((old_time, advance.time));
    } else if forward {
        intervals.push((old_time, length));
        for _ in 1..advance.loops {
            intervals.push((-f32::EPSILON, length));
        }
        intervals.push((-f32::EPSILON, advance.time));
    } else {
        intervals.push((old_time, 0.0));
        for _ in 1..advance.loops {
            intervals.push((length + f32::EPSILON, 0.0));
        }
        intervals.push((length + f32::EPSILON, advance.time));
    }
    for (from, to) in intervals {
        let markers: Box<dyn Iterator<Item = &ClipMarker>> = if forward {
            Box::new(clip.markers.iter())
        } else {
            Box::new(clip.markers.iter().rev())
        };
        for marker in markers {
            let passed = if forward {
                marker.time > from && marker.time <= to
            } else {
                marker.time < from && marker.time >= to
            };
            if passed {
                crossed.push(marker.name.clone());
            }
        }
    }
    crossed
}

pub(crate) fn lerp_f32(start: f32, end: f32, alpha: f32) -> f32 {
    start + (end - start) * alpha
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnimationError {
    Gone,
    NotAnAnimation,
    NoTarget,
}

impl std::fmt::Display for AnimationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gone => "the animation is gone",
            Self::NotAnAnimation => "expected an Animation (or an AnimationGraph for a graph)",
            Self::NoTarget => "there is no rig to animate",
        })
    }
}

impl std::error::Error for AnimationError {}

pub fn animation_target_of(world: &World, controller: InstanceId) -> Option<AnimationTarget> {
    let arena = world.instances();
    let mut cursor = Some(controller);
    while let Some(id) = cursor {
        let node = arena.get(id)?;
        if arena
            .object(id)
            .is_some_and(|object| object.animator().is_some())
        {
            return Some(AnimationTarget::Model(id));
        }
        cursor = node.parent;
    }
    arena.get(controller)?.parent.map(AnimationTarget::Model)
}

impl World {
    pub fn animations(&self) -> &AnimationPlayer {
        &self.animations
    }

    pub fn animations_mut(&mut self) -> &mut AnimationPlayer {
        &mut self.animations
    }

    pub fn load_track(
        &mut self,
        target: AnimationTarget,
        animation: InstanceId,
    ) -> Result<TrackId, AnimationError> {
        if !matches!(
            self.node(animation).map(|node| &node.component),
            Some(InstanceComponent::Animation(_))
        ) {
            return Err(AnimationError::NotAnAnimation);
        }
        let id = TrackId(self.animations.next());
        let mut track = Track::new(target, animation);
        if let Some(node) = self.node(animation) {
            track.name.clone_from(&node.name);
        }
        self.animations.tracks.insert(id, track);
        Ok(id)
    }

    pub fn play_track(
        &mut self,
        id: TrackId,
        fade: f32,
        weight: f32,
        speed: f32,
    ) -> Result<(), AnimationError> {
        let animation = self
            .animations
            .track(id)
            .ok_or(AnimationError::Gone)?
            .animation_id;
        let sequence = resolve_animation_sequence(self, animation);
        let fade = if fade.is_finite() { fade.max(0.0) } else { 0.0 };
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let target = {
            let track = self.animations.track_mut(id).ok_or(AnimationError::Gone)?;
            track.sequence_id = sequence;
            track.playing = true;
            track.active = true;
            track.speed = if speed.is_finite() { speed } else { 1.0 };
            track.time_position = 0.0;
            track.weight_start = if fade <= f32::EPSILON {
                weight
            } else {
                track.weight_current
            };
            track.weight_target = weight;
            track.weight_current = track.weight_start;
            track.fade_elapsed = 0.0;
            track.fade_time = fade;
            track.target
        };
        self.animations.activate_track(id);
        let _ = target;
        self.animations.events.push(AnimationEvent {
            source: AnimationSource::Track(id),
            kind: AnimationEventKind::Played,
        });
        Ok(())
    }

    pub fn stop_track(&mut self, id: TrackId, fade: f32) -> Result<(), AnimationError> {
        let fade = if fade.is_finite() { fade.max(0.0) } else { 0.0 };
        let target = {
            let track = self.animations.track_mut(id).ok_or(AnimationError::Gone)?;
            track.playing = false;
            track.weight_start = track.weight_current;
            track.weight_target = 0.0;
            track.fade_elapsed = 0.0;
            track.fade_time = fade;
            if fade <= f32::EPSILON {
                track.weight_current = 0.0;
                track.active = false;
            } else {
                track.active = true;
            }
            track.target
        };
        if fade <= f32::EPSILON {
            self.animations.active_tracks.retain(|active| *active != id);
            self.recompose(target);
        } else {
            self.animations.activate_track(id);
        }
        self.animations.events.push(AnimationEvent {
            source: AnimationSource::Track(id),
            kind: AnimationEventKind::Stopped,
        });
        Ok(())
    }

    pub fn adjust_track_weight(
        &mut self,
        id: TrackId,
        weight: f32,
        fade: f32,
    ) -> Result<(), AnimationError> {
        let track = self.animations.track_mut(id).ok_or(AnimationError::Gone)?;
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let fade = if fade.is_finite() { fade.max(0.0) } else { 0.0 };
        track.weight_start = track.weight_current;
        track.weight_target = weight;
        track.fade_elapsed = 0.0;
        track.fade_time = fade;
        if fade <= f32::EPSILON {
            track.weight_current = weight;
        }
        Ok(())
    }

    pub fn release_track(&mut self, id: TrackId) {
        if let Some(track) = self.animations.track_mut(id) {
            track.unowned = true;
        }
    }

    pub fn destroy_track(&mut self, id: TrackId) {
        let Some(track) = self.animations.track_mut(id) else {
            return;
        };
        track.playing = false;
        track.active = false;
        track.weight_current = 0.0;
        track.weight_target = 0.0;
        track.unowned = true;
        let target = track.target;
        self.animations.active_tracks.retain(|active| *active != id);
        self.recompose(target);
    }

    pub fn track_length(&self, track: &Track) -> f32 {
        self.track_clip(track).map_or(0.0, |clip| clip.length())
    }

    pub fn track_looped(&self, track: &Track) -> bool {
        match track.looped_override {
            Some(looped) => looped,
            None => self.track_clip(track).is_some_and(|clip| clip.looped),
        }
    }

    pub fn track_priority(&self, track: &Track) -> u32 {
        match track.priority_override {
            Some(priority) => priority,
            None => self.track_clip(track).map_or(1000, |clip| clip.priority),
        }
    }

    fn track_clip(&self, track: &Track) -> Option<Arc<Clip>> {
        let sequence = resolve_animation_sequence(self, track.animation_id)?;
        self.animations.cached_clip(self, sequence)
    }

    pub fn load_graph(
        &mut self,
        target: AnimationTarget,
        graph: InstanceId,
    ) -> Result<GraphId, AnimationError> {
        let def = match self.node(graph).map(|node| &node.component) {
            Some(InstanceComponent::AnimationGraph(component)) => Arc::clone(&component.graph),
            _ => return Err(AnimationError::NotAnAnimation),
        };
        let id = GraphId(self.animations.next());
        self.animations
            .graphs
            .insert(id, GraphPlayer::new(target, graph, def));
        self.animations.activate_graph(id);
        Ok(id)
    }

    pub fn play_graph(&mut self, id: GraphId, fade: f32) -> Result<(), AnimationError> {
        let graph = self.animations.graph_mut(id).ok_or(AnimationError::Gone)?;
        graph.playing = true;
        graph.active = true;
        let target = if graph.weight_to > 1.0e-4 {
            graph.weight_to
        } else {
            1.0
        };
        graph.fade_to(target, fade);
        self.animations.activate_graph(id);
        Ok(())
    }

    pub fn stop_graph(&mut self, id: GraphId, fade: f32) -> Result<(), AnimationError> {
        let graph = self.animations.graph_mut(id).ok_or(AnimationError::Gone)?;
        graph.playing = false;
        graph.fade_to(0.0, fade);
        self.animations.events.push(AnimationEvent {
            source: AnimationSource::Graph(id),
            kind: AnimationEventKind::Stopped,
        });
        Ok(())
    }

    pub fn destroy_graph(&mut self, id: GraphId) {
        let Some(graph) = self.animations.graph_mut(id) else {
            return;
        };
        graph.playing = false;
        graph.active = false;
        graph.fade_to(0.0, 0.0);
        graph.unowned = true;
        let target = graph.target;
        self.animations.active_graphs.retain(|active| *active != id);
        self.recompose(target);
    }

    pub(crate) fn recompose(&mut self, target: AnimationTarget) {
        let mut player = std::mem::take(&mut self.animations);
        mix(self, &mut player, vec![target], 0.0);
        self.animations = player;
    }

    pub fn step_animations(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        let mut player = std::mem::take(&mut self.animations);
        step_tracks(self, &mut player, dt);
        for id in player.active_graphs.clone() {
            let world = &*self;
            let AnimationPlayer { graphs, clips, .. } = &mut player;
            let Some(graph) = graphs.get_mut(&id) else {
                continue;
            };
            if let Some(InstanceComponent::AnimationGraph(component)) =
                world.node(graph.graph).map(|node| &node.component)
                && !Arc::ptr_eq(&component.graph, graph.runtime.def())
            {
                graph.runtime.set_def(Arc::clone(&component.graph));
            }
            graph.step_weight(dt);
            if graph.active {
                let library = GraphClips {
                    world,
                    clips,
                    graph: graph.graph,
                };
                graph.runtime.advance(dt, &library);
            }
        }
        let graph_targets: Vec<AnimationTarget> = player
            .active_graphs
            .iter()
            .filter_map(|id| player.graphs.get(id).map(|graph| graph.target))
            .collect();
        mix(self, &mut player, graph_targets, dt);
        for id in player.active_graphs.clone() {
            if let Some(graph) = player.graphs.get_mut(&id) {
                graph.root_velocity = if dt > 0.0 && graph.playing {
                    graph.root_motion.translation / dt * graph.weight
                } else {
                    glam::Vec3::ZERO
                };
                for event in graph.runtime.take_events() {
                    player.events.push(AnimationEvent {
                        source: AnimationSource::Graph(id),
                        kind: AnimationEventKind::Graph(event),
                    });
                }
            }
        }
        let AnimationPlayer {
            tracks,
            graphs,
            active_tracks,
            active_graphs,
            ..
        } = &mut player;
        active_tracks.retain(|id| tracks.get(id).is_some_and(|track| track.active));
        active_graphs.retain(|id| graphs.get(id).is_some_and(|graph| graph.active));
        player.collect();
        self.animations = player;
    }

    pub fn root_motion_velocity(&self, object: InstanceId) -> Option<glam::Vec3> {
        let mut total = None;
        for (_, graph) in self.animations.active_graphs() {
            if graph.target == AnimationTarget::Model(object) && graph.playing {
                *total.get_or_insert(glam::Vec3::ZERO) += graph.root_velocity;
            }
        }
        total
    }

    pub(crate) fn capture_tracks(&self) -> (Vec<(TrackId, Track)>, Vec<TrackId>, u64) {
        let mut tracks: Vec<(TrackId, Track)> = self
            .animations
            .tracks
            .iter()
            .map(|(id, track)| (*id, track.clone()))
            .collect();
        tracks.sort_by_key(|(id, _)| *id);
        (
            tracks,
            self.animations.active_tracks.clone(),
            self.animations.next_id,
        )
    }

    pub(crate) fn restore_tracks(
        &mut self,
        tracks: Vec<(TrackId, Track)>,
        active: Vec<TrackId>,
        next_id: u64,
    ) {
        self.animations.tracks = tracks.into_iter().collect();
        self.animations.active_tracks = active;
        self.animations.next_id = self.animations.next_id.max(next_id);
    }

    pub(crate) fn capture_graphs(&self) -> (Vec<(GraphId, CapturedGraph)>, Vec<GraphId>) {
        let mut graphs: Vec<(GraphId, CapturedGraph)> = self
            .animations
            .graphs
            .iter()
            .map(|(id, graph)| (*id, graph.capture()))
            .collect();
        graphs.sort_by_key(|(id, _)| *id);
        (graphs, self.animations.active_graphs.clone())
    }

    pub(crate) fn restore_graphs(
        &mut self,
        graphs: Vec<(GraphId, CapturedGraph)>,
        active: Vec<GraphId>,
    ) {
        for (id, captured) in graphs {
            let def = match self.node(captured.graph).map(|node| &node.component) {
                Some(InstanceComponent::AnimationGraph(component)) => Arc::clone(&component.graph),
                _ => continue,
            };
            let mut player = GraphPlayer::new(captured.target, captured.graph, def);
            player.runtime =
                GraphRuntime::restored(Arc::clone(player.runtime.def()), &captured.state);
            player.playing = captured.playing;
            player.active = captured.active;
            player.priority = captured.priority;
            player.unowned = captured.unowned;
            player.fade_to(captured.weight, 0.0);
            self.animations.graphs.insert(id, player);
            self.animations.next_id = self.animations.next_id.max(id.0);
        }
        self.animations.active_graphs = active
            .into_iter()
            .filter(|id| self.animations.graphs.contains_key(id))
            .collect();
    }

    pub(crate) fn begin_animation_frame(&mut self) {
        self.animations.events.begin_frame();
    }
}

fn step_tracks(world: &World, player: &mut AnimationPlayer, dt: f32) {
    for id in player.active_tracks.clone() {
        let Some(animation) = player.tracks.get(&id).map(|track| track.animation_id) else {
            continue;
        };
        let sequence_id = resolve_animation_sequence(world, animation);
        let clip = sequence_id.and_then(|sequence| player.cached_clip(world, sequence));
        let Some(track) = player.tracks.get_mut(&id) else {
            continue;
        };
        track.sequence_id = sequence_id;
        if !track.active {
            continue;
        }
        if track.fade_time <= f32::EPSILON {
            track.weight_current = track.weight_target;
        } else {
            track.fade_elapsed = (track.fade_elapsed + dt).min(track.fade_time);
            let alpha = (track.fade_elapsed / track.fade_time).clamp(0.0, 1.0);
            track.weight_current = lerp_f32(track.weight_start, track.weight_target, alpha);
        }
        if !track.playing {
            if track.weight_current <= 0.0001 {
                track.active = false;
            }
            continue;
        }
        let (length, looped) = clip
            .as_ref()
            .map_or((0.0, false), |clip| (clip.length(), clip.looped));
        let looped = track.looped_override.unwrap_or(looped);
        let old_time = track.time_position;
        let advance = advance_track_time(old_time, dt * track.speed, length, looped);
        let mut events = Vec::new();
        if let Some(clip) = &clip {
            for name in crossed_markers(clip, old_time, &advance, track.speed) {
                events.push(AnimationEventKind::KeyframeReached(name));
            }
            if !track.watched_markers.is_empty() {
                let reach = old_time + dt * track.speed;
                let reach = if looped {
                    reach
                } else {
                    reach.clamp(0.0, length)
                };
                for event in sample::crossed_events(clip, old_time, reach, looped) {
                    if track.watched_markers.contains(&event.name) {
                        events.push(AnimationEventKind::MarkerReached {
                            name: event.name.clone(),
                            value: event.value.clone(),
                        });
                    }
                }
            }
        }
        track.time_position = advance.time;
        for _ in 0..advance.loops {
            events.push(AnimationEventKind::DidLoop);
        }
        if advance.stopped {
            track.playing = false;
            track.weight_start = track.weight_current;
            track.weight_target = 0.0;
            track.fade_elapsed = 0.0;
            track.fade_time = 0.3;
            events.push(AnimationEventKind::Stopped);
        }
        for kind in events {
            player.events.push(AnimationEvent {
                source: AnimationSource::Track(id),
                kind,
            });
        }
    }
}

fn mix(world: &mut World, player: &mut AnimationPlayer, also: Vec<AnimationTarget>, dt: f32) {
    let mut contributions: Vec<Contribution> = Vec::new();
    for id in player.active_tracks.clone() {
        let Some(track) = player.tracks.get(&id) else {
            continue;
        };
        if !track.active || track.weight_current <= 0.0001 {
            continue;
        }
        let (Some(sequence), target, weight, time, priority) = (
            track.sequence_id,
            track.target,
            track.weight_current,
            track.time_position,
            track.priority_override,
        ) else {
            continue;
        };
        let Some(clip) = player.cached_clip(world, sequence) else {
            continue;
        };
        let priority = priority.unwrap_or(clip.priority);
        contributions.push(Contribution {
            target,
            rank: priority_rank(priority),
            weight,
            layer: Layer::Clip { clip, time },
        });
    }
    for id in player.active_graphs.clone() {
        let AnimationPlayer {
            graphs,
            clips,
            rigs,
            ..
        } = &mut *player;
        let Some(graph) = graphs.get_mut(&id) else {
            continue;
        };
        if !graph.active || graph.weight <= 0.0001 {
            continue;
        }
        let Some(model) = target_model(world, graph.target) else {
            continue;
        };
        let layout = rigs.layout(world.instances(), model);
        let retarget = rigs.retarget(world.instances(), model, &layout);
        let pose = evaluate(
            graph,
            world,
            clips,
            &layout,
            retarget
                .as_ref()
                .map(|(def, binding)| (def.as_ref(), binding)),
            dt,
        );
        contributions.push(Contribution {
            target: graph.target,
            rank: graph.rank(),
            weight: graph.weight,
            layer: Layer::Pose(pose),
        });
    }
    compose(world, &mut player.rigs, contributions, also, dt);
}

struct LazyGround<'w> {
    world: &'w World,
    model: InstanceId,
    made: Option<super::rig_runtime::WorldGround<'w>>,
}

impl super::controls::GroundProbe for LazyGround<'_> {
    fn cast(
        &mut self,
        origin: glam::Vec3,
        direction: glam::Vec3,
    ) -> Option<(glam::Vec3, glam::Vec3)> {
        let (world, model) = (self.world, self.model);
        self.made
            .get_or_insert_with(|| super::rig_runtime::WorldGround::new(world, model))
            .cast(origin, direction)
    }
}

fn evaluate(
    graph: &mut GraphPlayer,
    world: &World,
    clips: &ClipCache,
    layout: &RigLayout,
    retarget: Option<(&RetargetProfileDef, &Arc<RetargetBinding>)>,
    dt: f32,
) -> Pose {
    let library = GraphClips {
        world,
        clips,
        graph: graph.graph,
    };
    let mut pose = Pose::default();
    graph
        .runtime
        .evaluate(&library, layout, retarget, &mut pose);
    graph.root_motion = graph.runtime.root_motion();
    let def = Arc::clone(graph.runtime.def());
    if !def.ik.is_empty()
        && let Some(root) = layout.root.and_then(|root| world.world_pose(root))
    {
        let runtime = &graph.runtime;
        let mut ground = LazyGround {
            world,
            model: layout.model,
            made: None,
        };
        super::graph_ik::apply(
            &def.ik,
            &|name| runtime.get(name),
            layout,
            Transform::new(root.position, root.rotation),
            dt,
            &mut graph.ik,
            &mut ground,
            &mut pose,
        );
    }
    pose
}
