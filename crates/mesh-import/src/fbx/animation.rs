use std::collections::HashMap;

use anyhow::Result;
use glam::DVec3;

use super::document::{Document, Object};

const SECOND: f64 = 46_186_158_000.0;

const CONSTANT: i64 = 0x2;
const LINEAR: i64 = 0x4;
const CONSTANT_NEXT: i64 = 0x100;
const TANGENT_USER: i64 = 0x400;
const TANGENT_CLAMPED: i64 = 0x1000;

struct Key {
    time: f64,
    value: f64,
    flags: i64,
    slopes: [f64; 2],
}

struct Curve(Vec<Key>);

impl Curve {
    fn read(object: &Object<'_, '_>) -> Result<Self> {
        let times = object.node.array_i64("KeyTime")?;
        let values = object.node.array_f64("KeyValueFloat")?;
        let flags = object.node.array_i64("KeyAttrFlags").unwrap_or_default();
        let data = object
            .node
            .array_f64("KeyAttrDataFloat")
            .unwrap_or_default();
        let counts = object.node.array_i64("KeyAttrRefCount").unwrap_or_default();
        let mut attributes = flags
            .iter()
            .enumerate()
            .flat_map(|(run, flags)| {
                let count = counts.get(run).copied().unwrap_or(1).max(0) as usize;
                let slope = |lane: usize| data.get(run * 4 + lane).copied().unwrap_or(0.0);
                std::iter::repeat_n((*flags, [slope(0), slope(1)]), count)
            })
            .take(times.len());
        let mut keys: Vec<Key> = times
            .iter()
            .zip(values)
            .map(|(time, value)| {
                let (flags, slopes) = attributes.next().unwrap_or((LINEAR, [0.0; 2]));
                Key {
                    time: *time as f64 / SECOND,
                    value,
                    flags,
                    slopes,
                }
            })
            .filter(|key| key.value.is_finite())
            .collect();
        keys.sort_by(|left, right| left.time.total_cmp(&right.time));
        Ok(Self(keys))
    }

    fn through(&self, at: usize) -> f64 {
        let (Some(before), Some(after)) = (
            at.checked_sub(1).and_then(|before| self.0.get(before)),
            self.0.get(at + 1),
        ) else {
            return 0.0;
        };
        let key = &self.0[at];
        let peak = (key.value - before.value) * (after.value - key.value) <= 0.0;
        let span = after.time - before.time;
        if span <= 0.0 || (peak && key.flags & TANGENT_CLAMPED != 0) {
            0.0
        } else {
            (after.value - before.value) / span
        }
    }

    fn sample(&self, time: f64) -> Option<f64> {
        let after = self.0.partition_point(|key| key.time <= time);
        let Some(from) = after.checked_sub(1) else {
            return self.0.first().map(|key| key.value);
        };
        let (key, Some(next)) = (&self.0[from], self.0.get(after)) else {
            return Some(self.0[from].value);
        };
        let span = next.time - key.time;
        let along = (time - key.time) / span;
        Some(if key.flags & CONSTANT != 0 {
            if key.flags & CONSTANT_NEXT != 0 {
                next.value
            } else {
                key.value
            }
        } else if key.flags & LINEAR != 0 {
            key.value + (next.value - key.value) * along
        } else {
            let [out, into] = if key.flags & TANGENT_USER != 0 {
                key.slopes
            } else {
                [self.through(from), self.through(after)]
            };
            let (square, cube) = (along * along, along * along * along);
            key.value * (2.0 * cube - 3.0 * square + 1.0)
                + out * span * (cube - 2.0 * square + along)
                + next.value * (3.0 * square - 2.0 * cube)
                + into * span * (cube - square)
        })
    }
}

struct Track {
    still: DVec3,
    lanes: [Option<Curve>; 3],
}

pub(super) struct Take<'d> {
    pub name: String,
    pub start: f64,
    pub length: f64,
    tracks: HashMap<i64, Vec<(&'d str, Track)>>,
}

impl<'d> Take<'d> {
    pub fn moves(&self, model: i64) -> bool {
        self.tracks.contains_key(&model)
    }

    pub fn values(&self, model: i64, at: f64) -> HashMap<&'d str, DVec3> {
        self.tracks
            .get(&model)
            .into_iter()
            .flatten()
            .map(|(property, track)| {
                let mut value = track.still;
                for (lane, curve) in track.lanes.iter().enumerate() {
                    if let Some(sampled) = curve
                        .as_ref()
                        .and_then(|curve| curve.sample(self.start + at))
                    {
                        value[lane] = sampled;
                    }
                }
                (*property, value)
            })
            .collect()
    }
}

pub(super) struct Takes<'d> {
    pub takes: Vec<Take<'d>>,
    pub layered: bool,
}

pub(super) fn takes<'d>(document: &Document<'d, '_>) -> Result<Takes<'d>> {
    let mut takes = Vec::new();
    let mut layered = false;
    let stacks = document
        .order
        .iter()
        .filter_map(|id| document.object(*id))
        .filter(|object| object.class == "AnimationStack");
    for stack in stacks {
        let mut tracks: HashMap<i64, Vec<(&'d str, Track)>> = HashMap::new();
        for (_, layer) in document.children_of(stack.id) {
            if layer.class != "AnimationLayer" {
                continue;
            }
            for (_, node) in document.children_of(layer.id) {
                if node.class != "AnimationCurveNode" {
                    continue;
                }
                for (link, model) in document.parents_of(node.id) {
                    let Some(property @ ("Lcl Translation" | "Lcl Rotation" | "Lcl Scaling")) =
                        link.property
                    else {
                        continue;
                    };
                    if model.class != "Model" {
                        continue;
                    }
                    let held = tracks.entry(model.id).or_default();
                    if held.iter().any(|(name, _)| *name == property) {
                        layered = true;
                        continue;
                    }
                    held.push((property, track(document, model, node, property)?));
                }
            }
        }
        let keys = || {
            tracks
                .values()
                .flatten()
                .flat_map(|(_, track)| track.lanes.iter().flatten())
                .flat_map(|curve| [curve.0.first(), curve.0.last()])
                .flatten()
                .map(|key| key.time)
        };
        if keys().next().is_none() {
            continue;
        }
        let props = document.properties(stack);
        let named = |name: &str| props.int(name).map(|time| time as f64 / SECOND);
        let (start, stop) = match (named("LocalStart").unwrap_or(0.0), named("LocalStop")) {
            (start, Some(stop)) if stop > start => (start, stop),
            _ => (
                keys().fold(f64::INFINITY, f64::min),
                keys().fold(f64::NEG_INFINITY, f64::max),
            ),
        };
        let name = stack.name.rsplit('|').next().unwrap_or_default().trim();
        takes.push(Take {
            name: if name.is_empty() {
                format!("Animation{}", takes.len() + 1)
            } else {
                name.to_owned()
            },
            start,
            length: stop - start,
            tracks,
        });
    }
    Ok(Takes { takes, layered })
}

pub(super) fn moves_shapes(document: &Document<'_, '_>) -> Result<bool> {
    for curve in document
        .objects
        .values()
        .filter(|object| object.class == "AnimationCurve")
    {
        let drives = document.parents_of(curve.id).any(|(_, node)| {
            document
                .parents_of(node.id)
                .any(|(link, _)| link.property == Some("DeformPercent"))
        });
        if drives {
            let values = curve.node.array_f64("KeyValueFloat")?;
            if values
                .iter()
                .any(|value| (value - values[0]).abs() > 1.0e-3)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn track(
    document: &Document<'_, '_>,
    model: &Object<'_, '_>,
    node: &Object<'_, '_>,
    property: &str,
) -> Result<Track> {
    let default = if property == "Lcl Scaling" {
        DVec3::ONE
    } else {
        DVec3::ZERO
    };
    let default = document.properties(model).vec3_or(property, default);
    let props = document.properties(node);
    let mut track = Track {
        still: DVec3::new(
            props.f64_or("d|X", default.x),
            props.f64_or("d|Y", default.y),
            props.f64_or("d|Z", default.z),
        ),
        lanes: [None, None, None],
    };
    for (link, curve) in document.children_of(node.id) {
        let lane = match link.property {
            Some("d|X") => 0,
            Some("d|Y") => 1,
            Some("d|Z") => 2,
            _ => continue,
        };
        if curve.class == "AnimationCurve" {
            track.lanes[lane] = Some(Curve::read(curve)?);
        }
    }
    Ok(track)
}
