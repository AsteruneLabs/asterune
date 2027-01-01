use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use crate::constants::{
    MAX_REMOTE_ARGUMENTS, MAX_REMOTE_BUFFER_BYTES, MAX_REMOTE_STRING_BYTES,
    MAX_SHARED_STRING_BYTES, MAX_SHARED_STRING_ENTRIES,
};
use crate::{BodyMotion, InstanceId, Quat, Vec3};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SchemaEntry {
    pub id: u16,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SchemaManifest {
    pub version: u16,
    pub classes: Vec<SchemaEntry>,
    pub properties: Vec<SchemaEntry>,
    pub events: Vec<SchemaEntry>,
}

impl Default for SchemaManifest {
    fn default() -> Self {
        Self {
            version: 1,
            classes: entries(&["Object", "RemoteEvent", "RemoteFunction"]),
            properties: entries(&["Name", "Transform", "LocalTransform", "Parent"]),
            events: entries(&[
                "OnServerEvent",
                "OnClientEvent",
                "OnServerInvoke",
                "OnClientInvoke",
            ]),
        }
    }
}

fn entries(names: &[&str]) -> Vec<SchemaEntry> {
    names
        .iter()
        .enumerate()
        .map(|(id, name)| SchemaEntry {
            id: u16::try_from(id).expect("schema has at most u16 entries"),
            name: (*name).to_owned(),
        })
        .collect()
}

impl SchemaManifest {
    pub fn class_id(&self, name: &str) -> Option<u16> {
        lookup_id(&self.classes, name)
    }

    pub fn event_id(&self, name: &str) -> Option<u16> {
        lookup_id(&self.events, name)
    }

    pub fn event_name(&self, id: u16) -> Option<&str> {
        self.events
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.name.as_str())
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        for entries in [&self.classes, &self.properties, &self.events] {
            let mut ids = std::collections::HashSet::new();
            let mut names = std::collections::HashSet::new();
            if entries.iter().any(|entry| {
                entry.name.is_empty() || !ids.insert(entry.id) || !names.insert(entry.name.as_str())
            }) {
                return Err("schema entries must have unique ids and names");
            }
        }
        Ok(())
    }
}

fn lookup_id(entries: &[SchemaEntry], name: &str) -> Option<u16> {
    entries
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| entry.id)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SharedString {
    pub id: u32,
    pub value: Option<String>,
}

#[derive(Debug, Default)]
pub struct SharedStringDictionary {
    by_value: HashMap<Arc<str>, u32>,
    by_id: HashMap<u32, Arc<str>>,
    order: VecDeque<u32>,
    bytes: usize,
    next_id: u32,
}

impl SharedStringDictionary {
    pub fn encode(&mut self, value: &str) -> SharedString {
        if let Some(&id) = self.by_value.get(value) {
            return SharedString { id, value: None };
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.insert(id, value);
        SharedString {
            id,
            value: Some(value.to_owned()),
        }
    }

    pub fn decode(&mut self, encoded: SharedString) -> Result<String, &'static str> {
        if let Some(value) = encoded.value {
            match self.by_id.get(&encoded.id) {
                Some(existing) if **existing != *value => return Err("shared string id redefined"),
                Some(_) => {}
                None => self.insert(encoded.id, &value),
            }
            return Ok(value);
        }
        self.by_id
            .get(&encoded.id)
            .map(|value| value.to_string())
            .ok_or("unknown shared string id")
    }

    pub fn footprint(&self) -> (usize, usize) {
        (self.by_id.len(), self.bytes)
    }

    fn insert(&mut self, id: u32, value: &str) {
        let shared: Arc<str> = Arc::from(value);
        if let Some(previous) = self.by_id.insert(id, Arc::clone(&shared)) {
            self.bytes -= previous.len();
            self.order.retain(|old| *old != id);
        }
        self.by_value.insert(shared, id);
        self.order.push_back(id);
        self.bytes += value.len();
        while self.order.len() > MAX_SHARED_STRING_ENTRIES || self.bytes > MAX_SHARED_STRING_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(value) = self.by_id.remove(&oldest) {
                self.bytes -= value.len();
                if self.by_value.get(&value) == Some(&oldest) {
                    self.by_value.remove(&value);
                }
            }
        }
    }

    pub fn encode_value(&mut self, value: &RemoteValue) -> Result<RemoteValue, &'static str> {
        Ok(match value {
            RemoteValue::String(value) => RemoteValue::String(
                self.encode(
                    value
                        .value
                        .as_deref()
                        .ok_or("cannot encode an unresolved shared string")?,
                ),
            ),
            RemoteValue::Array(values) => RemoteValue::Array(
                values
                    .iter()
                    .map(|value| self.encode_value(value))
                    .collect::<Result<_, _>>()?,
            ),
            RemoteValue::Map(entries) => RemoteValue::Map(
                entries
                    .iter()
                    .map(|(key, value)| Ok((self.encode_value(key)?, self.encode_value(value)?)))
                    .collect::<Result<_, _>>()?,
            ),
            value => value.clone(),
        })
    }

    pub fn decode_value(&mut self, value: &RemoteValue) -> Result<RemoteValue, &'static str> {
        Ok(match value {
            RemoteValue::String(value) => {
                let id = value.id;
                RemoteValue::String(SharedString {
                    id,
                    value: Some(self.decode(value.clone())?),
                })
            }
            RemoteValue::Array(values) => RemoteValue::Array(
                values
                    .iter()
                    .map(|value| self.decode_value(value))
                    .collect::<Result<_, _>>()?,
            ),
            RemoteValue::Map(entries) => RemoteValue::Map(
                entries
                    .iter()
                    .map(|(key, value)| Ok((self.decode_value(key)?, self.decode_value(value)?)))
                    .collect::<Result<_, _>>()?,
            ),
            value => value.clone(),
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct CompactTransform {
    pub translation: Vec3,
    pub axis: [i16; 3],
    pub angle: u16,
}

impl CompactTransform {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        axis: [0, 0, 0],
        angle: 0,
    };

    pub fn from_parts(translation: Vec3, rotation: Quat) -> Self {
        let (axis, angle) = Self::encode_rotation(rotation);
        Self {
            translation,
            axis,
            angle,
        }
    }

    pub fn encode_rotation(rotation: Quat) -> ([i16; 3], u16) {
        let mut q = rotation.0;
        let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !length.is_finite() || length <= 1e-12 {
            return ([0, 0, 0], 0);
        }
        for value in &mut q {
            *value /= length;
        }
        if q[3] < 0.0 {
            for value in &mut q {
                *value = -*value;
            }
        }
        let angle = 2.0 * q[3].clamp(-1.0, 1.0).acos();
        let sin_half = (1.0 - q[3] * q[3]).max(0.0).sqrt();
        let axis = if sin_half > 1e-6 {
            [q[0] / sin_half, q[1] / sin_half, q[2] / sin_half]
        } else {
            [1.0, 0.0, 0.0]
        };
        (
            axis.map(quantize_unit),
            ((angle / std::f32::consts::PI) * f32::from(u16::MAX))
                .round()
                .clamp(0.0, f32::from(u16::MAX)) as u16,
        )
    }

    pub fn decode_rotation(axis: [i16; 3], angle: u16) -> Quat {
        if angle == 0 {
            return Quat::IDENTITY;
        }
        let mut axis = axis.map(|v| f32::from(v) / f32::from(i16::MAX));
        let length = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
        if length <= 1e-6 {
            axis = [1.0, 0.0, 0.0];
        } else {
            for value in &mut axis {
                *value /= length;
            }
        }
        let half = (f32::from(angle) / f32::from(u16::MAX)) * std::f32::consts::FRAC_PI_2;
        let sin = half.sin();
        Quat([axis[0] * sin, axis[1] * sin, axis[2] * sin, half.cos()])
    }

    pub fn parts(self) -> (Vec3, Quat) {
        (
            self.translation,
            Self::decode_rotation(self.axis, self.angle),
        )
    }
}

fn quantize_unit(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub enum RemoteValue {
    #[default]
    Nil,
    Bool(bool),
    Number(f64),
    String(SharedString),
    Vector3(Vec3),
    Instance(InstanceId),
    Array(#[serde(deserialize_with = "nested")] Vec<RemoteValue>),
    Map(#[serde(deserialize_with = "nested")] Vec<(RemoteValue, RemoteValue)>),
    Vector2([f32; 2]),
    Transform([f32; 7]),
    Color([f32; 3]),
    UDim(f32, i32),
    UDim2 {
        x_scale: f32,
        x_offset: i32,
        y_scale: f32,
        y_offset: i32,
    },
    EnumItem {
        enum_type: String,
        value: u32,
    },
    Buffer(Vec<u8>),
}

pub const MAX_REMOTE_DEPTH: usize = 32;

fn nested<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    thread_local! {
        static DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    struct Level(usize);
    impl Drop for Level {
        fn drop(&mut self) {
            DEPTH.set(self.0);
        }
    }
    let level = Level(DEPTH.get());
    if level.0 >= MAX_REMOTE_DEPTH {
        return Err(serde::de::Error::custom("remote value nested too deeply"));
    }
    DEPTH.set(level.0 + 1);
    T::deserialize(deserializer)
}

impl RemoteValue {
    pub fn text(value: impl Into<String>) -> Self {
        Self::String(SharedString {
            id: 0,
            value: Some(value.into()),
        })
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => value.value.as_deref(),
            _ => None,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[RemoteValue]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }
}

impl From<f64> for RemoteValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<bool> for RemoteValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

macro_rules! remote_number {
    ($($number:ty),*) => {
        $(
            impl From<$number> for RemoteValue {
                fn from(value: $number) -> Self {
                    Self::Number(value as f64)
                }
            }
        )*
    };
}

remote_number!(f32, i8, u8, i16, u16, i32, u32);

pub const MAX_EXACT_INTEGER: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InexactNumber;

impl std::fmt::Display for InexactNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "a remote's number holds whole numbers exactly only up to {MAX_EXACT_INTEGER}"
        )
    }
}

impl std::error::Error for InexactNumber {}

macro_rules! remote_wide_number {
    ($($number:ty),*) => {
        $(
            impl TryFrom<$number> for RemoteValue {
                type Error = InexactNumber;

                fn try_from(value: $number) -> Result<Self, InexactNumber> {
                    if (value as i128).unsigned_abs() > u128::from(MAX_EXACT_INTEGER) {
                        return Err(InexactNumber);
                    }
                    Ok(Self::Number(value as f64))
                }
            }
        )*
    };
}

remote_wide_number!(i64, u64, isize, usize);

impl<T: Into<RemoteValue>> From<Option<T>> for RemoteValue {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Nil, Into::into)
    }
}

impl<T: Into<RemoteValue>> From<Vec<T>> for RemoteValue {
    fn from(values: Vec<T>) -> Self {
        Self::Array(values.into_iter().map(Into::into).collect())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);

impl From<Bytes> for RemoteValue {
    fn from(value: Bytes) -> Self {
        Self::Buffer(value.0)
    }
}

impl From<&str> for RemoteValue {
    fn from(value: &str) -> Self {
        Self::text(value)
    }
}

impl From<String> for RemoteValue {
    fn from(value: String) -> Self {
        Self::text(value)
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteQos {
    pub mode: u8,
    pub lane: u8,
    /// Higher goes first when a tick cannot send everything. Advisory: the
    /// transport makes no promise about it, and a game must not depend on one.
    pub priority: i8,
    pub rate_limit: u16,
}

impl RemoteQos {
    pub const DEFAULT_LANE: u8 = 1;

    #[must_use]
    pub fn delivery(self) -> asterune_net::Delivery {
        let lane = asterune_net::Lane::new(if self.lane == 0 {
            Self::DEFAULT_LANE
        } else {
            self.lane
        })
        .unwrap_or(asterune_net::Lane::GAMEPLAY);
        match self.mode {
            1 => asterune_net::Delivery::UnreliableSequenced(lane),
            2 => asterune_net::Delivery::Unreliable(lane),
            _ => asterune_net::Delivery::ReliableOrdered(lane),
        }
    }

    #[must_use]
    pub fn for_function(self) -> asterune_net::Delivery {
        asterune_net::Delivery::ReliableOrdered(
            asterune_net::Lane::new(if self.lane == 0 {
                Self::DEFAULT_LANE
            } else {
                self.lane
            })
            .unwrap_or(asterune_net::Lane::GAMEPLAY),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteInvocation {
    pub instance_id: InstanceId,
    pub event_id: u16,
    pub call_id: u64,
    pub arguments: Vec<RemoteValue>,
}

impl RemoteInvocation {
    pub fn event(
        instance_id: InstanceId,
        event_id: u16,
        args: &[RemoteValue],
    ) -> Result<Self, &'static str> {
        let mut strings = SharedStringDictionary::default();
        Ok(Self {
            instance_id,
            event_id,
            call_id: 0,
            arguments: args
                .iter()
                .map(|arg| strings.encode_value(arg))
                .collect::<Result<_, _>>()?,
        })
    }

    pub fn event_arguments(&self) -> Result<Vec<RemoteValue>, &'static str> {
        let mut strings = SharedStringDictionary::default();
        self.arguments
            .iter()
            .map(|arg| strings.decode_value(arg))
            .collect()
    }
}

pub fn validate_remote_invocation(
    schema: &SchemaManifest,
    invocation: &RemoteInvocation,
    known_endpoint: impl Fn(InstanceId) -> bool,
    visible_instance: impl Fn(InstanceId) -> bool,
) -> Result<(), &'static str> {
    if schema.event_name(invocation.event_id).is_none() {
        return Err("event id is not in negotiated schema");
    }
    if !known_endpoint(invocation.instance_id) {
        return Err("remote instance is not replicated");
    }
    validate_remote_values(&invocation.arguments, visible_instance)
}

pub fn validate_remote_values(
    values: &[RemoteValue],
    visible_instance: impl Fn(InstanceId) -> bool,
) -> Result<(), &'static str> {
    if values.len() > MAX_REMOTE_ARGUMENTS {
        return Err("too many remote arguments");
    }
    let mut budget = MAX_REMOTE_ARGUMENTS * 4;
    for value in values {
        validate_remote_value(value, &mut budget, &visible_instance)?;
    }
    Ok(())
}

fn validate_remote_value(
    value: &RemoteValue,
    budget: &mut usize,
    visible_instance: &impl Fn(InstanceId) -> bool,
) -> Result<(), &'static str> {
    if *budget == 0 {
        return Err("remote value nesting limit exceeded");
    }
    *budget -= 1;
    match value {
        RemoteValue::Number(value) if !value.is_finite() => Err("non-finite remote number"),
        RemoteValue::String(value)
            if value
                .value
                .as_ref()
                .is_some_and(|text| text.len() > MAX_REMOTE_STRING_BYTES) =>
        {
            Err("remote string is too large")
        }
        RemoteValue::Vector3(value) if value.0.iter().any(|v| !v.is_finite()) => {
            Err("non-finite remote vector")
        }
        RemoteValue::Instance(id) if !visible_instance(*id) => {
            Err("remote instance argument is not replicated")
        }
        RemoteValue::Array(values) => {
            for value in values {
                validate_remote_value(value, budget, visible_instance)?;
            }
            Ok(())
        }
        RemoteValue::Map(entries) => {
            for (key, value) in entries {
                validate_remote_value(key, budget, visible_instance)?;
                validate_remote_value(value, budget, visible_instance)?;
            }
            Ok(())
        }
        RemoteValue::Vector2(value) if value.iter().any(|v| !v.is_finite()) => {
            Err("non-finite remote vector")
        }
        RemoteValue::Transform(value) if value.iter().any(|v| !v.is_finite()) => {
            Err("non-finite remote Transform")
        }
        RemoteValue::Color(value) if value.iter().any(|v| !v.is_finite()) => {
            Err("non-finite remote colour")
        }
        RemoteValue::UDim(scale, _) if !scale.is_finite() => Err("non-finite remote UDim"),
        RemoteValue::UDim2 {
            x_scale, y_scale, ..
        } if !x_scale.is_finite() || !y_scale.is_finite() => Err("non-finite remote UDim2"),
        RemoteValue::EnumItem { enum_type, .. } if enum_type.len() > 64 => {
            Err("remote enum name is too large")
        }
        RemoteValue::Buffer(bytes) if bytes.len() > MAX_REMOTE_BUFFER_BYTES => {
            Err("remote buffer is too large")
        }
        _ => Ok(()),
    }
}

#[derive(Debug, Clone)]
pub struct TimedPhysicsSample {
    pub tick: u64,
    pub snapshot: BodyMotion,
}

#[derive(Debug, Default)]
pub struct MovementHistory {
    samples: HashMap<InstanceId, VecDeque<TimedPhysicsSample>>,
    capacity: usize,
}

impl MovementHistory {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(2),
            ..Self::default()
        }
    }

    pub fn push(&mut self, tick: u64, snapshot: BodyMotion) {
        let samples = self.samples.entry(snapshot.body).or_default();
        if samples.back().is_some_and(|sample| sample.tick >= tick) {
            return;
        }
        samples.push_back(TimedPhysicsSample { tick, snapshot });
        while samples.len() > self.capacity.max(2) {
            samples.pop_front();
        }
    }

    pub fn sample(&self, id: InstanceId, tick: f64) -> Option<BodyMotion> {
        let samples = self.samples.get(&id)?;
        let after = samples
            .iter()
            .position(|sample| sample.tick as f64 >= tick)?;
        if after == 0 {
            return Some(samples[0].snapshot);
        }
        let a = &samples[after - 1];
        let b = &samples[after];
        let alpha = ((tick - a.tick as f64) / (b.tick - a.tick) as f64).clamp(0.0, 1.0) as f32;
        Some(interpolate_snapshot(a.snapshot, b.snapshot, alpha))
    }
}

fn interpolate_snapshot(a: BodyMotion, b: BodyMotion, alpha: f32) -> BodyMotion {
    let (a_pos, a_rot) = a.transform.parts();
    let (b_pos, mut b_rot) = b.transform.parts();
    let mut dot = a_rot.0.iter().zip(b_rot.0).map(|(a, b)| a * b).sum::<f32>();
    if dot < 0.0 {
        b_rot.0 = b_rot.0.map(|v| -v);
        dot = -dot;
    }
    let mut rotation = std::array::from_fn(|i| a_rot.0[i] + (b_rot.0[i] - a_rot.0[i]) * alpha);
    let length = rotation.iter().map(|v| v * v).sum::<f32>().sqrt();
    if dot < 0.999_5 && length > 1e-6 {
        rotation = rotation.map(|v| v / length);
    }
    BodyMotion {
        body: a.body,
        topology: b.topology,
        epoch: b.epoch,
        network_owner: b.network_owner,
        transform: CompactTransform::from_parts(lerp_vec(a_pos, b_pos, alpha), Quat(rotation)),
        velocity: lerp_vec(a.velocity, b.velocity, alpha),
        rot_velocity: lerp_vec(a.rot_velocity, b.rot_velocity, alpha),
    }
}

fn lerp_vec(a: Vec3, b: Vec3, alpha: f32) -> Vec3 {
    Vec3(std::array::from_fn(|i| a.0[i] + (b.0[i] - a.0[i]) * alpha))
}

#[derive(Debug, Default)]
pub struct ErrorCompensator {
    position: HashMap<InstanceId, [f32; 3]>,
}

impl ErrorCompensator {
    pub fn compensate(
        &mut self,
        id: InstanceId,
        current: Vec3,
        target: Vec3,
        gain: f32,
        max_step: f32,
    ) -> Vec3 {
        let accumulated = self.position.entry(id).or_insert([0.0; 3]);
        let correction = std::array::from_fn(|i| {
            accumulated[i] += (target.0[i] - current.0[i]) * gain.clamp(0.0, 1.0);
            let step = accumulated[i].clamp(-max_step.abs(), max_step.abs());
            accumulated[i] -= step;
            current.0[i] + step
        });
        Vec3(correction)
    }

    pub fn remove(&mut self, id: InstanceId) {
        self.position.remove(&id);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MotionDelta {
    pub motion: BodyMotion,
    unchanged: u8,
}

impl MotionDelta {
    pub fn next(previous: Option<&Self>, motion: BodyMotion) -> Self {
        let unchanged = previous
            .filter(|last| last.motion == motion)
            .map_or(0, |last| last.unchanged.saturating_add(1));
        Self { motion, unchanged }
    }

    pub fn due(&self, round: u64, rate: u64) -> bool {
        self.unchanged <= 2
            || round
                .wrapping_add(self.motion.body)
                .is_multiple_of(rate.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn physics(id: u64, x: f32) -> BodyMotion {
        BodyMotion {
            body: id,
            topology: 0,
            epoch: 0,
            network_owner: None,
            transform: CompactTransform::from_parts(Vec3([x, 0.0, 0.0]), Quat::IDENTITY),
            velocity: Vec3([x, 0.0, 0.0]),
            rot_velocity: Vec3::ZERO,
        }
    }

    #[test]
    fn motion_repeats_stops_then_refreshes() {
        let mut sample = MotionDelta::next(None, physics(3, 1.0));
        let mut sent = Vec::new();
        for round in 1..=28 {
            sample = MotionDelta::next(Some(&sample), physics(3, 0.0));
            if sample.due(round, 30) {
                sent.push(round);
            }
        }
        assert_eq!(sent, [1, 2, 3, 27]);
        let mut handoff = sample.motion;
        handoff.epoch += 1;
        handoff.network_owner = Some(42);
        assert!(MotionDelta::next(Some(&sample), handoff).due(29, 30));
    }

    #[test]
    fn compact_transform_round_trips_with_quantization() {
        let angle = 1.25_f32;
        let rotation = Quat([0.0, (angle * 0.5).sin(), 0.0, (angle * 0.5).cos()]);
        let compact = CompactTransform::from_parts(Vec3([1.0, 2.0, 3.0]), rotation);
        let (position, decoded) = compact.parts();
        assert_eq!(position, Vec3([1.0, 2.0, 3.0]));
        let dot = decoded
            .0
            .iter()
            .zip(rotation.0)
            .map(|(a, b)| a * b)
            .sum::<f32>();
        assert!(dot.abs() > 0.999_9);
        assert!(bincode::serialized_size(&compact).unwrap() < 28);
    }

    #[test]
    fn shared_strings_sent_once() {
        let mut sender = SharedStringDictionary::default();
        let first = sender.encode("hello");
        let second = sender.encode("hello");
        assert_eq!(first.id, second.id);
        assert!(first.value.is_some());
        assert!(second.value.is_none());
        let mut receiver = SharedStringDictionary::default();
        assert_eq!(receiver.decode(first).unwrap(), "hello");
        assert_eq!(receiver.decode(second).unwrap(), "hello");
        let mut second_connection = SharedStringDictionary::default();
        assert!(second_connection.encode("hello").value.is_some());
        let value = RemoteValue::String(SharedString {
            id: 99,
            value: Some("nested".into()),
        });
        let first = sender.encode_value(&value).unwrap();
        let repeated = sender.encode_value(&value).unwrap();
        assert!(matches!(
            first,
            RemoteValue::String(SharedString { value: Some(_), .. })
        ));
        assert!(matches!(
            repeated,
            RemoteValue::String(SharedString { value: None, .. })
        ));
    }

    #[test]
    fn movement_history_replays_between_samples() {
        let mut history = MovementHistory::with_capacity(4);
        history.push(10, physics(7, 0.0));
        history.push(20, physics(7, 10.0));
        let sample = history.sample(7, 15.0).unwrap();
        assert!((sample.transform.translation.0[0] - 5.0).abs() < 0.001);
    }

    #[test]
    fn remote_filter_rejects_invalid() {
        let schema = SchemaManifest::default();
        let mut invocation = RemoteInvocation {
            instance_id: 4,
            event_id: schema.event_id("OnServerEvent").unwrap(),
            call_id: 0,
            arguments: vec![RemoteValue::Number(1.0)],
        };
        assert!(validate_remote_invocation(&schema, &invocation, |id| id == 4, |_| false).is_ok());
        invocation.arguments[0] = RemoteValue::Number(f64::NAN);
        assert!(validate_remote_invocation(&schema, &invocation, |_| true, |_| true).is_err());
        invocation.event_id = u16::MAX;
        assert!(validate_remote_invocation(&schema, &invocation, |_| true, |_| true).is_err());
    }

    #[test]
    fn nested_instance_values_checked() {
        let visible = |id: InstanceId| id < 100;
        let hidden = RemoteValue::Instance(7_000);
        let ok = RemoteValue::Instance(7);
        assert!(validate_remote_values(std::slice::from_ref(&ok), visible).is_ok());
        assert_eq!(
            validate_remote_values(std::slice::from_ref(&hidden), visible),
            Err("remote instance argument is not replicated")
        );
        assert!(
            validate_remote_values(
                &[RemoteValue::Array(vec![ok.clone(), hidden.clone()])],
                visible
            )
            .is_err()
        );
        assert!(
            validate_remote_values(
                &[RemoteValue::Map(vec![(
                    RemoteValue::Number(1.0),
                    RemoteValue::Array(vec![hidden.clone()])
                )])],
                visible
            )
            .is_err()
        );
        assert!(
            validate_remote_values(&[RemoteValue::Map(vec![(hidden, ok.clone())])], visible)
                .is_err()
        );
        assert!(
            validate_remote_values(
                &[RemoteValue::Map(vec![(RemoteValue::Number(1.0), ok)])],
                visible
            )
            .is_ok()
        );
        let too_many: Vec<_> = (0..=MAX_REMOTE_ARGUMENTS)
            .map(|_| RemoteValue::Nil)
            .collect();
        assert_eq!(
            validate_remote_values(&too_many, visible),
            Err("too many remote arguments")
        );
        assert!(validate_remote_values(&[RemoteValue::Number(f64::INFINITY)], visible).is_err());
    }

    #[test]
    fn shared_string_table_bounded() {
        let mut sender = SharedStringDictionary::default();
        let mut receiver = SharedStringDictionary::default();
        let text = |i: usize| format!("string-{i:05}");
        for i in 0..(MAX_SHARED_STRING_ENTRIES * 3) {
            let encoded = sender.encode(&text(i));
            assert_eq!(receiver.decode(encoded).unwrap(), text(i));
            assert!(sender.footprint().0 <= MAX_SHARED_STRING_ENTRIES);
            assert_eq!(
                sender.footprint(),
                receiver.footprint(),
                "both ends hold the same table"
            );
        }
        let oldest = sender.encode(&text(0));
        assert!(
            oldest.value.is_some(),
            "a forgotten string goes in full again, under a new id"
        );
        assert_eq!(receiver.decode(oldest).unwrap(), text(0));
        let newest = sender.encode(&text(MAX_SHARED_STRING_ENTRIES * 3 - 1));
        assert!(newest.value.is_none());
        assert_eq!(
            receiver.decode(newest).unwrap(),
            text(MAX_SHARED_STRING_ENTRIES * 3 - 1)
        );

        let mut receiver = SharedStringDictionary::default();
        let big = "x".repeat(MAX_REMOTE_STRING_BYTES);
        for id in 0..(MAX_SHARED_STRING_BYTES / MAX_REMOTE_STRING_BYTES * 4) as u32 {
            receiver
                .decode(SharedString {
                    id,
                    value: Some(big.clone()),
                })
                .unwrap();
            assert!(receiver.footprint().1 <= MAX_SHARED_STRING_BYTES);
        }

        let mut sender = SharedStringDictionary::default();
        let mut receiver = SharedStringDictionary::default();
        let inline = |s: &str| {
            RemoteValue::String(SharedString {
                id: 0,
                value: Some(s.into()),
            })
        };
        let value = RemoteValue::Map(vec![(
            inline("key"),
            RemoteValue::Array(vec![inline("val")]),
        )]);
        let first = sender.encode_value(&value).unwrap();
        let again = sender.encode_value(&value).unwrap();
        let RemoteValue::Map(entries) = &again else {
            panic!()
        };
        assert!(matches!(
            &entries[0].0,
            RemoteValue::String(SharedString { value: None, .. })
        ));
        assert_eq!(
            receiver.decode_value(&first).unwrap(),
            receiver.decode_value(&again).unwrap()
        );
        let RemoteValue::Map(entries) = receiver.decode_value(&again).unwrap() else {
            panic!()
        };
        assert!(
            matches!(&entries[0].0, RemoteValue::String(SharedString { value: Some(v), .. }) if v == "key")
        );
    }

    #[test]
    fn schema_ids_stable_duplicates_rejected() {
        let mut schema = SchemaManifest::default();
        assert_eq!(schema.class_id("Object"), Some(0));
        assert_eq!(
            schema.event_name(schema.event_id("OnServerEvent").unwrap()),
            Some("OnServerEvent")
        );
        assert!(schema.validate().is_ok());
        schema.events[1].id = schema.events[0].id;
        assert!(schema.validate().is_err());
    }

    #[test]
    fn error_compensation_carries_clamped_remainder() {
        let mut compensator = ErrorCompensator::default();
        let first = compensator.compensate(1, Vec3::ZERO, Vec3([10.0, 0.0, 0.0]), 1.0, 2.0);
        let second = compensator.compensate(1, first, Vec3([10.0, 0.0, 0.0]), 0.0, 2.0);
        assert_eq!(first, Vec3([2.0, 0.0, 0.0]));
        assert_eq!(second, Vec3([4.0, 0.0, 0.0]));
    }
}
