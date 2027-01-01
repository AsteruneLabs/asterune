use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use kira::Frame;
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;
use kira::sound::{Sound, SoundData};

use crate::SoundEffectSettings;

#[derive(Clone, Debug, PartialEq)]
pub struct PcmData {
    pub sample_rate: u32,
    pub channels: u8,
    pub samples: Arc<[f32]>,
}

impl PcmData {
    pub fn frames(&self) -> Vec<Frame> {
        let channels = usize::from(self.channels.clamp(1, 2));
        self.samples
            .chunks(channels)
            .map(|chunk| {
                let left = chunk[0].clamp(-1.0, 1.0);
                let right = chunk.get(1).copied().unwrap_or(left).clamp(-1.0, 1.0);
                Frame::new(left, right)
            })
            .collect()
    }

    pub fn duration(&self) -> f64 {
        let channels = usize::from(self.channels.clamp(1, 2));
        (self.samples.len() / channels) as f64 / f64::from(self.sample_rate.max(1))
    }
}

#[derive(Debug)]
pub struct StreamBuffer {
    pub sample_rate: u32,
    pub channels: u8,
    queue: Mutex<VecDeque<Frame>>,
    played: std::sync::atomic::AtomicU64,
    starved: std::sync::atomic::AtomicU64,
}

pub const STREAM_CAPACITY_SECONDS: f64 = 10.0;

impl StreamBuffer {
    pub fn new(sample_rate: u32, channels: u8) -> Arc<Self> {
        Arc::new(Self {
            sample_rate: sample_rate.clamp(8_000, 192_000),
            channels: channels.clamp(1, 2),
            queue: Mutex::new(VecDeque::new()),
            played: Default::default(),
            starved: Default::default(),
        })
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, VecDeque<Frame>> {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn push(&self, samples: &[f32]) -> f64 {
        let channels = usize::from(self.channels);
        let capacity = (STREAM_CAPACITY_SECONDS * f64::from(self.sample_rate)) as usize;
        let mut queue = self.queue();
        for chunk in samples.chunks(channels) {
            let left = finite(chunk[0]).clamp(-1.0, 1.0);
            let right = chunk
                .get(1)
                .copied()
                .map_or(left, |right| finite(right).clamp(-1.0, 1.0));
            queue.push_back(Frame::new(left, right));
        }
        while queue.len() > capacity {
            queue.pop_front();
        }
        queue.len() as f64 / f64::from(self.sample_rate)
    }

    pub fn queued_seconds(&self) -> f64 {
        self.queue().len() as f64 / f64::from(self.sample_rate)
    }

    pub fn clear(&self) {
        self.queue().clear();
    }

    pub fn played_seconds(&self) -> f64 {
        self.played.load(Ordering::Relaxed) as f64 / f64::from(self.sample_rate)
    }

    pub fn starved_seconds(&self) -> f64 {
        self.starved.load(Ordering::Relaxed) as f64 / f64::from(self.sample_rate)
    }

    fn next(&self, queue: &mut VecDeque<Frame>) -> Frame {
        match queue.pop_front() {
            Some(frame) => {
                self.played.fetch_add(1, Ordering::Relaxed);
                frame
            }
            None => {
                self.starved.fetch_add(1, Ordering::Relaxed);
                Frame::ZERO
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct StreamControl {
    gain: Arc<AtomicU32>,
    pan: Arc<AtomicU32>,
    stopped: Arc<AtomicBool>,
}

impl StreamControl {
    pub fn set(&self, gain: f32, pan: f32) {
        self.gain
            .store(finite(gain).max(0.0).to_bits(), Ordering::Relaxed);
        self.pan
            .store(finite(pan).clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }
}

pub struct StreamSound {
    buffer: Arc<StreamBuffer>,
    control: StreamControl,
    start_delay: f64,
    phase: f64,
    previous: Frame,
    next: Frame,
}

pub struct StreamSoundData {
    pub buffer: Arc<StreamBuffer>,
    pub control: StreamControl,
    pub start_delay: f64,
}

impl SoundData for StreamSoundData {
    type Error = ();
    type Handle = StreamControl;

    fn into_sound(self) -> Result<(Box<dyn Sound>, Self::Handle), Self::Error> {
        let handle = self.control.clone();
        Ok((
            Box::new(StreamSound {
                buffer: self.buffer,
                control: self.control,
                start_delay: self.start_delay,
                phase: 0.0,
                previous: Frame::ZERO,
                next: Frame::ZERO,
            }),
            handle,
        ))
    }
}

impl Sound for StreamSound {
    fn process(&mut self, out: &mut [Frame], dt: f64, _info: &Info) {
        let step = dt * f64::from(self.buffer.sample_rate);
        let gain = f32::from_bits(self.control.gain.load(Ordering::Relaxed));
        let pan = f32::from_bits(self.control.pan.load(Ordering::Relaxed));
        let (left_gain, right_gain) = pan_gains(pan);
        let mut queue = self.buffer.queue();
        for frame in out.iter_mut() {
            if self.start_delay > 0.0 {
                self.start_delay = (self.start_delay - dt).max(0.0);
                *frame = Frame::ZERO;
                continue;
            }
            self.phase += step;
            while self.phase >= 1.0 {
                self.phase -= 1.0;
                self.previous = self.next;
                self.next = self.buffer.next(&mut queue);
            }
            let t = self.phase as f32;
            let mixed = self.previous * (1.0 - t) + self.next * t;
            *frame = Frame::new(
                mixed.left * gain * left_gain,
                mixed.right * gain * right_gain,
            );
        }
    }

    fn finished(&self) -> bool {
        self.control.is_stopped()
    }
}

pub(crate) fn pan_gains(pan: f32) -> (f32, f32) {
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    (
        angle.cos() * std::f32::consts::SQRT_2,
        angle.sin() * std::f32::consts::SQRT_2,
    )
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupSettings {
    pub id: u64,
    pub parent: Option<u64>,
    pub volume: f32,
    pub send: Option<(u64, f32)>,
    pub duck: Option<DuckSettings>,
    pub effects: Vec<SoundEffectSettings>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuckSettings {
    pub source: u64,
    pub amount: f32,
    pub attack: f32,
    pub release: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Level(Arc<AtomicU32>);

impl Level {
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

pub struct MeterEffect {
    level: Level,
    envelope: f32,
}

pub struct MeterBuilder(pub Level);

impl EffectBuilder for MeterBuilder {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, Self::Handle) {
        (
            Box::new(MeterEffect {
                level: self.0,
                envelope: 0.0,
            }),
            (),
        )
    }
}

impl MeterEffect {
    pub fn measure(&mut self, input: &[Frame], dt: f64) {
        let release = (-(dt as f32) / 0.25).exp();
        for frame in input {
            let peak = frame.left.abs().max(frame.right.abs());
            self.envelope = if peak > self.envelope {
                peak
            } else {
                self.envelope * release
            };
        }
        self.level.set(self.envelope);
    }
}

impl Effect for MeterEffect {
    fn process(&mut self, input: &mut [Frame], dt: f64, _info: &Info) {
        self.measure(input, dt);
    }
}

pub struct DuckEffect {
    source: Level,
    amount: f32,
    attack: f32,
    release: f32,
    gain: f32,
}

pub struct DuckBuilder {
    pub source: Level,
    pub settings: DuckSettings,
}

impl EffectBuilder for DuckBuilder {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, Self::Handle) {
        (Box::new(DuckEffect::new(self.source, self.settings)), ())
    }
}

impl DuckEffect {
    pub fn new(source: Level, settings: DuckSettings) -> Self {
        Self {
            source,
            amount: finite(settings.amount).clamp(0.0, 1.0),
            attack: finite(settings.attack).max(0.001),
            release: finite(settings.release).max(0.001),
            gain: 1.0,
        }
    }

    pub fn duck(&mut self, input: &mut [Frame], dt: f64) {
        let level = self.source.get().clamp(0.0, 1.0);
        let target = 1.0 - self.amount * (level * 4.0).min(1.0);
        let dt = dt as f32;
        let attack = 1.0 - (-dt / self.attack).exp();
        let release = 1.0 - (-dt / self.release).exp();
        for frame in input.iter_mut() {
            let rate = if target < self.gain { attack } else { release };
            self.gain += (target - self.gain) * rate;
            *frame *= self.gain;
        }
    }
}

impl Effect for DuckEffect {
    fn process(&mut self, input: &mut [Frame], dt: f64, _info: &Info) {
        self.duck(input, dt);
    }
}

pub fn structure_of(groups: &[GroupSettings]) -> Vec<GroupSettings> {
    let mut structure: Vec<_> = groups
        .iter()
        .map(|group| {
            let mut settings = group.clone();
            settings.volume = 1.0;
            settings
        })
        .collect();
    structure.sort_by_key(|group| group.id);
    structure
}

pub fn parents_first(groups: &[GroupSettings]) -> Vec<GroupSettings> {
    let mut placed: Vec<GroupSettings> = Vec::with_capacity(groups.len());
    let mut remaining: Vec<GroupSettings> = groups.to_vec();
    while !remaining.is_empty() {
        let before = remaining.len();
        remaining.retain(|group| {
            let ready = match group.parent {
                None => true,
                Some(parent) => {
                    placed.iter().any(|known| known.id == parent)
                        || !groups.iter().any(|known| known.id == parent)
                }
            };
            if ready {
                placed.push(group.clone());
            }
            !ready
        });
        if remaining.len() == before {
            for mut group in remaining.drain(..) {
                group.parent = None;
                placed.push(group);
            }
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_config_excludes_volume() {
        let group = GroupSettings {
            id: 1,
            parent: None,
            volume: 0.5,
            send: Some((2, 0.25)),
            duck: Some(DuckSettings {
                source: 3,
                amount: 0.5,
                attack: 0.1,
                release: 0.2,
            }),
            effects: Vec::new(),
        };
        let original = structure_of(std::slice::from_ref(&group));
        let mut changed = group.clone();
        changed.volume = 0.75;
        assert_eq!(original, structure_of(std::slice::from_ref(&changed)));
        changed.send = Some((2, 0.75));
        assert_ne!(original, structure_of(std::slice::from_ref(&changed)));
        changed = group;
        changed.duck.as_mut().unwrap().amount = 0.75;
        assert_ne!(original, structure_of(&[changed]));
    }

    #[test]
    fn stream_counts_missing_samples_on_underrun() {
        let buffer = StreamBuffer::new(8_000, 1);
        assert!((buffer.push(&[0.5; 8_000]) - 1.0).abs() < 1e-9);
        let control = StreamControl::default();
        control.set(1.0, 0.0);
        let (mut sound, _) = StreamSoundData {
            buffer: Arc::clone(&buffer),
            control: control.clone(),
            start_delay: 0.0,
        }
        .into_sound()
        .unwrap();
        let info = kira::info::MockInfoBuilder::new().build();
        let mut out = vec![Frame::ZERO; 4_000];
        sound.process(&mut out, 1.0 / 8_000.0, &info);
        assert!((out[3_000].left - 0.5).abs() < 1e-3, "{:?}", out[3_000]);
        assert!((buffer.played_seconds() - 0.5).abs() < 0.01);
        let mut more = vec![Frame::ZERO; 8_000];
        sound.process(&mut more, 1.0 / 8_000.0, &info);
        assert!(buffer.starved_seconds() > 0.4, "the script fell behind");
        assert!(more[7_999].left.abs() < 1e-6, "and the stream is silent");
        assert!(!sound.finished());
        control.stop();
        assert!(sound.finished());
    }

    #[test]
    fn scheduled_stream_buffers_until_start() {
        let buffer = StreamBuffer::new(8_000, 1);
        buffer.push(&[0.5; 4_000]);
        let control = StreamControl::default();
        control.set(1.0, 0.0);
        let (mut sound, _) = StreamSoundData {
            buffer: Arc::clone(&buffer),
            control,
            start_delay: 0.75,
        }
        .into_sound()
        .unwrap();
        let info = kira::info::MockInfoBuilder::new().build();
        let mut out = vec![Frame::new(1.0, 1.0); 4_000];
        sound.process(&mut out, 1.0 / 8_000.0, &info);
        assert!(out.iter().all(|frame| *frame == Frame::ZERO));
        assert_eq!(buffer.queued_seconds(), 0.5);
        assert_eq!(buffer.played_seconds(), 0.0);
        assert_eq!(buffer.starved_seconds(), 0.0);

        sound.process(&mut out, 1.0 / 8_000.0, &info);
        assert!(out[..1_900].iter().all(|frame| *frame == Frame::ZERO));
        assert!((out[3_000].left - 0.5).abs() < 1e-3);
        assert!((buffer.played_seconds() - 0.25).abs() < 0.001);
        assert_eq!(buffer.starved_seconds(), 0.0);
    }

    #[test]
    fn bus_ducks_while_sidechain_is_loud() {
        let level = Level::default();
        let mut meter = MeterEffect {
            level: level.clone(),
            envelope: 0.0,
        };
        let mut duck = DuckEffect::new(
            level.clone(),
            DuckSettings {
                source: 1,
                amount: 0.75,
                attack: 0.01,
                release: 0.2,
            },
        );
        let dt = 1.0 / 48_000.0;
        let mut quiet = vec![Frame::from_mono(0.0); 4_800];
        meter.measure(&quiet, dt);
        let mut music = vec![Frame::from_mono(0.8); 4_800];
        duck.duck(&mut music, dt);
        assert!(
            (music[4_799].left - 0.8).abs() < 1e-3,
            "nothing to duck under"
        );
        let voice = vec![Frame::from_mono(0.9); 4_800];
        meter.measure(&voice, dt);
        let mut music = vec![Frame::from_mono(0.8); 4_800];
        duck.duck(&mut music, dt);
        assert!((music[4_799].left - 0.2).abs() < 0.01, "{:?}", music[4_799]);
        meter.measure(&quiet, 2.0);
        quiet.fill(Frame::from_mono(0.8));
        duck.duck(&mut quiet, 2.0 / 4_800.0);
        assert!(
            quiet[4_799].left > 0.6,
            "and comes back up after: {:?}",
            quiet[4_799]
        );
    }

    #[test]
    fn group_order_breaks_cycles_and_prioritizes_parents() {
        let group = |id: u64, parent: Option<u64>| GroupSettings {
            id,
            parent,
            volume: 1.0,
            send: None,
            duck: None,
            effects: Vec::new(),
        };
        let ordered = parents_first(&[group(3, Some(2)), group(2, Some(1)), group(1, None)]);
        assert_eq!(ordered.iter().map(|g| g.id).collect::<Vec<_>>(), [1, 2, 3]);
        let looped = parents_first(&[group(1, Some(2)), group(2, Some(1))]);
        assert!(looped.iter().all(|g| g.parent.is_none()));
        let pcm = PcmData {
            sample_rate: 10,
            channels: 2,
            samples: vec![0.1, 0.2, 0.3, 0.4].into(),
        };
        assert_eq!(
            pcm.frames(),
            vec![Frame::new(0.1, 0.2), Frame::new(0.3, 0.4)]
        );
        assert!((pcm.duration() - 0.2).abs() < 1e-9);
    }
}
