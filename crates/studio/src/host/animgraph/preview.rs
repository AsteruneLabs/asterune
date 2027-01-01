use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use anyhow::{Result, anyhow};

use asterune_game_core::animation::graph_eval::{GraphDebug, GraphEvent};
use asterune_game_core::animation::rig_runtime::{control_spec, controls_in};
use asterune_game_core::animation::{
    ControlState, GraphRuntime, NoGround, Pose, RetargetBinding, RetargetProfileDef, RigLayout,
    Transform, apply_control, rig_runtime,
};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};

use serde_json::Value;

use super::request::{PreviewCommand, PreviewControl};
use super::{
    is_class,
    session::{DocumentClips, GraphSession},
};

use crate::document::StudioDocument;
use crate::host::{StudioHost, animation};
use crate::i18n::tr;

const EVENT_LOG: usize = 48;

pub(super) struct Preview {
    pub(super) graph: InstanceId,
    pub(super) rig: InstanceId,
    runtime: GraphRuntime,
    pub(super) playing: bool,
    events: VecDeque<PreviewEvent>,
    pub(super) elapsed: f32,
    pub(super) serial: u64,
    pub(super) controls: bool,
    states: HashMap<InstanceId, ControlState>,
    rig_stamp: Option<(u64, u64)>,
    retarget: Option<(Arc<RetargetProfileDef>, Arc<RetargetBinding>)>,
    pose: Pose,
}

pub(in crate::host) fn placed(
    arena: &InstanceArena,
    layout: &RigLayout,
    pose: &[Transform],
) -> Vec<asterune_game_core::DocumentTransform> {
    let root = layout.root_transform(arena);
    let world = layout.world(pose, root);
    layout
        .joints
        .iter()
        .zip(world)
        .filter_map(|(joint, at)| {
            let size = arena.object(joint.object1)?.size();
            Some(asterune_game_core::DocumentTransform {
                id: joint.object1,
                position: at.translation,
                rotation: at.rotation,
                size,
                component: None,
            })
        })
        .collect()
}

pub(in crate::host) fn with_controls(
    arena: &InstanceArena,
    layout: &RigLayout,
    rig: InstanceId,
    pose: &mut Pose,
    dt: f32,
    states: &mut HashMap<InstanceId, ControlState>,
) {
    let root = layout.root_transform(arena);
    for (id, control) in controls_in(arena, rig) {
        let Some(spec) = control_spec(arena, layout, &control) else {
            continue;
        };
        let state = states.entry(id).or_default();
        apply_control(
            layout,
            root,
            pose,
            &spec,
            control.weight,
            control.smooth_time,
            dt,
            state,
            &mut NoGround,
        );
    }
}

impl StudioHost {
    pub(super) fn preview_rest(&self) {
        let rig = self
            .animgraph
            .borrow()
            .preview
            .as_ref()
            .map(|preview| preview.rig);
        if let Some(rig) = rig {
            let project = self.project.borrow();
            let arena = project.document().arena();
            let layout = RigLayout::from_arena(arena, rig);
            let transforms = placed(arena, &layout, &Pose::rest(layout.len()).local);
            drop(project);
            self.push_transforms(transforms);
        }
    }

    pub(super) fn preview_step(&self, dt: f32) -> Value {
        let frame = {
            let project = self.project.borrow();
            self.animgraph
                .borrow_mut()
                .step(project.document(), &self.animation, dt)
        };
        let Some(frame) = frame else {
            return Value::Null;
        };
        let debug = super::queries::preview_debug(&frame);
        self.push_transforms(frame.transforms);
        debug
    }

    pub(super) fn start_preview(&self, rig: Option<InstanceId>) -> Result<Value> {
        let (graph, def, rig) = {
            let project = self.project.borrow();
            let document = project.document();
            let arena = document.arena();
            let graph = self
                .animgraph
                .borrow()
                .open
                .filter(|id| is_class(arena, *id, ClassId::AnimationGraph))
                .ok_or_else(|| anyhow!("{}", tr!("animgraph.actions.open_graph_preview")))?;
            let rig = rig
                .filter(|id| !RigLayout::from_arena(arena, *id).is_empty())
                .or_else(|| self.default_rig(arena))
                .ok_or_else(|| {
                    anyhow!(
                        "{}",
                        tr!("animgraph.messages.no_preview_rig_place_build_rig_animate")
                    )
                })?;
            (graph, document.graph(graph).unwrap_or_default(), rig)
        };
        if self.animation.posed() {
            let project = self.project.borrow();
            let rest = animation::rest(project.document(), &self.animation);
            drop(project);
            self.push_transforms(rest);
            self.animation.set_posed(false);
        }
        self.preview_rest();
        let mut session = self.animgraph.borrow_mut();
        let controls = session
            .preview
            .as_ref()
            .is_none_or(|preview| preview.controls);
        session.preview = Some(Preview {
            graph,
            rig,
            runtime: GraphRuntime::new(def),
            playing: true,
            events: VecDeque::new(),
            elapsed: 0.0,
            serial: 0,
            controls,
            states: HashMap::new(),
            rig_stamp: None,
            retarget: None,
            pose: Pose::default(),
        });
        drop(session);
        Ok(self.preview_step(0.0))
    }

    pub(super) fn stop_preview(&self) {
        self.preview_rest();
        self.animgraph.borrow_mut().preview = None;
    }

    pub(in crate::host) fn graph_previewing(&self) -> bool {
        self.animgraph.borrow().previewing().is_some()
    }

    pub(super) fn preview(&self, command: PreviewCommand) -> Result<Value> {
        match command {
            PreviewCommand::Start { rig } => self.start_preview(rig),
            PreviewCommand::Stop => {
                self.stop_preview();
                Ok(Value::Null)
            }
            PreviewCommand::Step { dt } => Ok(self.preview_step(dt)),
            PreviewCommand::Control(command) => {
                self.animgraph
                    .borrow_mut()
                    .preview
                    .as_mut()
                    .ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.preview_not_running")))?
                    .control(command)?;
                Ok(self.preview_step(0.0))
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct PreviewEvent {
    pub event: GraphEvent,
    pub at: f32,
    pub serial: u64,
}

pub(super) struct PreviewFrame {
    pub transforms: Vec<asterune_game_core::DocumentTransform>,
    pub debug: GraphDebug,
    pub events: Vec<PreviewEvent>,
    pub playing: bool,
    pub elapsed: f32,
    pub serial: u64,
}

impl Preview {
    fn control(&mut self, command: PreviewControl) -> Result<()> {
        let layer = |name: Option<String>| {
            name.and_then(|name| self.runtime.layer_index(&name))
                .unwrap_or(0)
        };
        match command {
            PreviewControl::Set { name, value } => {
                self.runtime.set(&name, value).map_err(anyhow::Error::msg)
            }
            PreviewControl::Fire { name } => self.runtime.fire(&name).map_err(anyhow::Error::msg),
            PreviewControl::CrossFade {
                layer: name,
                state,
                fade,
            } => self
                .runtime
                .play(layer(name), &state, fade)
                .map_err(anyhow::Error::msg),
            PreviewControl::Travel { layer: name, state } => self
                .runtime
                .travel(layer(name), &state)
                .map_err(anyhow::Error::msg),
            PreviewControl::LayerWeight {
                layer: name,
                weight,
            } => {
                self.runtime.set_layer_weight(layer(name), weight, 0.0);
                Ok(())
            }
            PreviewControl::Pause { paused } => {
                self.playing = !paused.unwrap_or(self.playing);
                Ok(())
            }
            PreviewControl::Controls { on } => {
                self.controls = on.unwrap_or(!self.controls);
                self.states.clear();
                Ok(())
            }
            PreviewControl::Restart => {
                self.runtime = GraphRuntime::new(Arc::clone(self.runtime.def()));
                self.events.clear();
                self.elapsed = 0.0;
                Ok(())
            }
            PreviewControl::Speed { speed } => {
                self.runtime.set_speed(speed);
                Ok(())
            }
        }
    }
}

impl GraphSession {
    fn step(
        &mut self,
        document: &StudioDocument,
        animation: &animation::Session,
        dt: f32,
    ) -> Option<PreviewFrame> {
        self.sync_document(document);
        let arena = document.arena();
        let preview = self.preview.as_mut()?;
        if arena.get(preview.rig).is_none() || arena.get(preview.graph).is_none() {
            self.preview = None;
            return None;
        }
        if let Some(def) = document.graph(preview.graph) {
            preview.runtime.set_def(def);
        }
        let library = DocumentClips {
            arena,
            graph: preview.graph,
            revision: document.revision(),
            cache: &self.clips,
        };
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        if preview.playing {
            preview.runtime.advance(dt, &library);
            preview.elapsed += dt;
        } else {
            preview.runtime.advance(0.0, &library);
        }
        let layout = animation.layout(document, preview.rig);
        let stamp = (document.load_token(), document.revision());
        if preview.rig_stamp != Some(stamp) {
            preview.retarget = rig_runtime::retarget_profile(arena, preview.rig).map(|(_, def)| {
                let binding = Arc::new(RetargetBinding::new(&def, &layout));
                (def, binding)
            });
            preview.rig_stamp = Some(stamp);
        }
        let pose = &mut preview.pose;
        preview.runtime.evaluate(
            &library,
            &layout,
            preview
                .retarget
                .as_ref()
                .map(|(def, binding)| (def.as_ref(), binding)),
            pose,
        );
        if preview.controls {
            with_controls(
                arena,
                &layout,
                preview.rig,
                pose,
                if preview.playing { dt } else { 0.0 },
                &mut preview.states,
            );
        }
        for event in preview.runtime.take_events() {
            preview.serial += 1;
            preview.events.push_back(PreviewEvent {
                event,
                at: preview.elapsed,
                serial: preview.serial,
            });
            if preview.events.len() > EVENT_LOG {
                preview.events.pop_front();
            }
        }
        Some(PreviewFrame {
            transforms: placed(arena, &layout, &pose.local),
            debug: preview.runtime.debug(),
            events: preview.events.iter().cloned().collect(),
            playing: preview.playing,
            elapsed: preview.elapsed,
            serial: preview.serial,
        })
    }
}
