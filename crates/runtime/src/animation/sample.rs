use std::sync::Arc;

use super::clip::{Clip, ClipEvent};
use super::pose::{Pose, RigLayout, Transform, track_parent};
use super::retarget::RetargetBinding;

#[derive(Clone, Debug)]
pub enum ClipBinding {
    Native {
        tracks: Vec<Option<usize>>,
    },
    Retargeted {
        tracks: Vec<Option<usize>>,
        retarget: Arc<RetargetBinding>,
    },
}

impl ClipBinding {
    pub fn native(clip: &Clip, layout: &RigLayout) -> Self {
        let tracks = layout
            .joints
            .iter()
            .map(|joint| {
                clip.tracks
                    .iter()
                    .position(|track| {
                        track.name == joint.child && track.parent == track_parent(joint)
                    })
                    .or_else(|| {
                        layout.index_of(&joint.child)?;
                        let mut named = clip
                            .tracks
                            .iter()
                            .enumerate()
                            .filter(|(_, track)| track.name == joint.child);
                        let first = named.next()?.0;
                        named.next().is_none().then_some(first)
                    })
            })
            .collect();
        Self::Native { tracks }
    }

    pub fn retargeted(clip: &Clip, retarget: Arc<RetargetBinding>) -> Self {
        let tracks = retarget
            .source_tracks()
            .iter()
            .map(|(parent, name)| {
                clip.tracks
                    .iter()
                    .position(|track| &track.name == name && &track.parent == parent)
                    .or_else(|| clip.tracks.iter().position(|track| &track.name == name))
            })
            .collect();
        Self::Retargeted { tracks, retarget }
    }

    pub fn bind(
        clip: &Clip,
        layout: &RigLayout,
        retarget: Option<(&super::retarget::RetargetProfileDef, &Arc<RetargetBinding>)>,
    ) -> Self {
        if let Some((profile, binding)) = retarget {
            let names: Vec<&str> = clip
                .tracks
                .iter()
                .map(|track| track.name.as_str())
                .collect();
            if profile.applies_to(&names, layout) {
                return Self::retargeted(clip, Arc::clone(binding));
            }
        }
        Self::native(clip, layout)
    }

    pub fn reach(&self) -> usize {
        match self {
            Self::Native { tracks } => tracks.iter().flatten().count(),
            Self::Retargeted { tracks, .. } => tracks.iter().flatten().count(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SampleScratch {
    source: Pose,
}

pub fn sample_clip(
    clip: &Clip,
    binding: &ClipBinding,
    time: f32,
    joints: usize,
    scratch: &mut SampleScratch,
    out: &mut Pose,
) {
    match binding {
        ClipBinding::Native { tracks } => {
            out.reset(joints);
            for (index, track) in tracks.iter().enumerate().take(joints) {
                let Some(track) = track.and_then(|at| clip.tracks.get(at)) else {
                    continue;
                };
                let Some(sample) = track.sample(time) else {
                    continue;
                };
                out.local[index] = Transform::new(sample.position, sample.rotation);
                out.scale[index] = sample.scale;
                out.cover[index] = (sample.weight * (1.0 - sample.mask_weight)).clamp(0.0, 1.0);
            }
        }
        ClipBinding::Retargeted { tracks, retarget } => {
            let source = &mut scratch.source;
            source.reset(retarget.source_len());
            for (index, track) in tracks.iter().enumerate() {
                let Some(track) = track.and_then(|at| clip.tracks.get(at)) else {
                    continue;
                };
                let Some(sample) = track.sample(time) else {
                    continue;
                };
                source.local[index] = Transform::new(sample.position, sample.rotation);
                source.scale[index] = sample.scale;
                source.cover[index] = (sample.weight * (1.0 - sample.mask_weight)).clamp(0.0, 1.0);
            }
            retarget.apply(source, out);
            if out.len() != joints {
                out.local.resize(joints, Transform::IDENTITY);
                out.cover.resize(joints, 0.0);
                out.scale.resize(joints, glam::Vec3::ONE);
            }
        }
    }
}

pub fn crossed_events(clip: &Clip, from: f32, to: f32, looped: bool) -> Vec<&ClipEvent> {
    let mut out = Vec::new();
    if clip.events.is_empty() || to == from {
        return out;
    }
    let length = clip.length();
    let forward = to > from;
    if !looped || length <= f32::EPSILON {
        let (low, high) = if forward { (from, to) } else { (to, from) };
        let mut hits: Vec<&ClipEvent> = clip
            .events
            .iter()
            .filter(|event| {
                if forward {
                    event.time > low && event.time <= high
                } else {
                    event.time >= low && event.time < high
                }
            })
            .collect();
        if !forward {
            hits.reverse();
        }
        return hits;
    }
    let cycle = |t: f32| (t / length).floor();
    let (start, end) = (cycle(from), cycle(to));
    let span = (end - start).abs().min(8.0) as i32;
    for step in 0..=span {
        let base = if forward {
            start + step as f32
        } else {
            start - step as f32
        } * length;
        let events: Box<dyn Iterator<Item = &ClipEvent>> = if forward {
            Box::new(clip.events.iter())
        } else {
            Box::new(clip.events.iter().rev())
        };
        for event in events {
            let at = base + event.time;
            let passed = if forward {
                at > from && at <= to
            } else {
                at < from && at >= to
            };
            if passed {
                out.push(event);
            }
        }
    }
    out
}

pub fn local_time(progress: f32, length: f32, looped: bool) -> f32 {
    if length <= f32::EPSILON {
        return 0.0;
    }
    if looped {
        progress.rem_euclid(1.0) * length
    } else {
        progress.clamp(0.0, 1.0) * length
    }
}
