use std::collections::VecDeque;

use serde_json::{Value, json};

use super::Shot;
use crate::instance::{ClassId, InstanceComponent, InstanceId, object::ComponentKind};
use crate::world::World;

const SAMPLE_EVERY: f64 = 0.1;
const SAMPLES: usize = 100;

#[derive(Debug, Default)]
pub(crate) struct CameraWatch {
    samples: VecDeque<Sample>,
    next: f64,
    scrubbed: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    time: f64,
    live: Option<InstanceId>,
    blend: Option<(Option<InstanceId>, f32)>,
    shake: f32,
    shot: Option<Shot>,
}

impl World {
    pub fn solo_camera_rig(&mut self, rig: Option<InstanceId>) {
        let rig = rig.filter(|&rig| {
            self.object(rig)
                .and_then(|object| object.camera_rig())
                .is_some()
        });
        self.camera_brain.solo = rig;
    }

    pub fn soloed_camera_rig(&self) -> Option<InstanceId> {
        self.camera_brain.solo
    }

    pub fn watch_camera(&mut self, id: Option<InstanceId>) {
        let watched = id.is_some_and(|id| {
            self.node(id)
                .is_some_and(|node| node.class == ClassId::Camera)
                || self
                    .object(id)
                    .is_some_and(|object| object.camera_rig().is_some())
        });
        match (watched, self.camera_brain.watch.is_some()) {
            (true, false) => {
                self.camera_brain.watch = Some(Box::new(CameraWatch {
                    samples: VecDeque::with_capacity(SAMPLES),
                    ..CameraWatch::default()
                }))
            }
            (false, true) => self.camera_brain.watch = None,
            _ => {}
        }
    }

    pub fn watching_camera(&self) -> bool {
        self.camera_brain.watch.is_some()
    }

    fn shake(&self) -> f32 {
        self.camera_brain
            .impulses
            .iter()
            .map(|impulse| {
                let fade = if impulse.duration > 0.0 {
                    1.0 - impulse.age / impulse.duration
                } else {
                    0.0
                };
                impulse.strength * fade.max(0.0)
            })
            .sum()
    }

    pub(super) fn record_camera_sample(&mut self) {
        let time = self.camera_brain.time;
        if self
            .camera_brain
            .watch
            .as_ref()
            .is_none_or(|watch| time < watch.next)
        {
            return;
        }
        let view = self
            .current_camera()
            .and_then(|camera| self.view_of(camera));
        let sample = Sample {
            time,
            live: view.and_then(|view| view.live),
            blend: view.and_then(|view| view.blend).map(|blend| {
                let t = if blend.duration > 0.0 {
                    blend.elapsed / blend.duration
                } else {
                    1.0
                };
                (blend.from_rig, t.clamp(0.0, 1.0))
            }),
            shake: self.shake(),
            shot: view.and_then(|view| view.live.and(view.output)),
        };
        if let Some(watch) = self.camera_brain.watch.as_mut() {
            if watch.samples.len() >= SAMPLES {
                watch.samples.pop_front();
            }
            watch.samples.push_back(sample);
            watch.next = time + SAMPLE_EVERY;
            watch.scrubbed = None;
        }
    }

    pub fn scrub_camera(&mut self, time: Option<f64>) -> bool {
        let Some(camera) = self.current_camera() else {
            return false;
        };
        let shot = match time {
            Some(time) => {
                let Some(watch) = self.camera_brain.watch.as_ref() else {
                    return false;
                };
                let nearest = watch
                    .samples
                    .iter()
                    .min_by(|a, b| (a.time - time).abs().total_cmp(&(b.time - time).abs()))
                    .copied();
                let Some(sample) = nearest else {
                    return false;
                };
                if let Some(watch) = self.camera_brain.watch.as_mut() {
                    watch.scrubbed = Some(sample.time);
                }
                sample.shot
            }
            None => {
                if let Some(watch) = self.camera_brain.watch.as_mut() {
                    watch.scrubbed = None;
                }
                self.camera_brain_shot()
            }
        };
        let Some(shot) = shot else {
            return false;
        };
        if let Some(node) = self.instances_mut().get_mut(camera)
            && let InstanceComponent::Camera(camera) = &mut node.component
        {
            camera.position = shot.position;
            camera.rotation = shot.rotation;
            camera.field_of_view = shot.field_of_view.clamp(1.0, 120.0);
        }
        true
    }

    fn debug_name(&self, id: InstanceId) -> Value {
        self.node(id).map_or(Value::Null, |node| json!(node.name))
    }

    pub fn camera_debug_json(&self) -> Value {
        let Some(watch) = self.camera_brain.watch.as_deref() else {
            return Value::Null;
        };
        let Some(camera) = self.current_camera() else {
            return Value::Null;
        };
        let view = self.view_of(camera);
        let live = view.and_then(|view| view.live);
        let mask = match self.node(camera).map(|node| &node.component) {
            Some(InstanceComponent::Camera(camera)) => camera.channel_mask,
            _ => 0,
        };
        let mut rigs: Vec<(i64, InstanceId, Value)> = self
            .instances()
            .builtin_ids(ComponentKind::CameraRig)
            .iter()
            .filter_map(|&id| {
                let rig = self.world_object(id)?.camera_rig()?;
                let row = json!({
                    "id": id,
                    "name": self.debug_name(id),
                    "priority": rig.priority,
                    "enabled": rig.enabled,
                    "onChannel": (rig.channels as u32) & mask != 0,
                    "live": Some(id) == live,
                });
                Some((i64::from(rig.priority), id, row))
            })
            .collect();
        rigs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let blend = view.and_then(|view| view.blend).map(|blend| {
            json!({
                "from": blend.from_rig,
                "fromName": blend.from_rig.map_or(Value::Null, |rig| self.debug_name(rig)),
                "elapsed": blend.elapsed,
                "duration": blend.duration,
                "style": blend.style,
            })
        });
        let impulses: Vec<Value> = self
            .camera_brain
            .impulses
            .iter()
            .map(|impulse| {
                json!({
                    "source": impulse.source,
                    "name": self.debug_name(impulse.source),
                    "strength": impulse.strength,
                    "age": impulse.age,
                    "duration": impulse.duration,
                })
            })
            .collect();
        let history: Vec<Value> = watch
            .samples
            .iter()
            .map(|sample| {
                let (from, weight) = match sample.blend {
                    Some((from, weight)) => (from, Some(weight)),
                    None => (None, None),
                };
                json!({
                    "time": sample.time,
                    "live": sample.live,
                    "from": from,
                    "weight": weight,
                    "shake": sample.shake,
                    "position": sample.shot.map(|shot| [shot.position.x, shot.position.y, shot.position.z]),
                    "fieldOfView": sample.shot.map(|shot| shot.field_of_view),
                })
            })
            .collect();
        json!({
            "camera": camera,
            "live": live,
            "liveName": live.map_or(Value::Null, |rig| self.debug_name(rig)),
            "solo": self.camera_brain.solo,
            "blend": blend,
            "rigs": rigs.into_iter().map(|(_, _, row)| row).collect::<Vec<_>>(),
            "impulses": impulses,
            "shake": self.shake(),
            "time": self.camera_brain.time,
            "history": history,
            "scrubbed": watch.scrubbed,
        })
    }
}
