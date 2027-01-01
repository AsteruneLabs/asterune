use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use kira::info::Info;
use kira::sound::{PlaybackState, Sound, SoundData};
use kira::{Decibels, Frame, PlaybackRate, StartTime, Tween};

use crate::codec::SymphoniaStreamDecoder;
use crate::routing::pan_gains;

struct Shared {
    gain: AtomicU32,
    pan: AtomicU32,
    rate: AtomicU32,
    paused: AtomicBool,
    stopped: AtomicBool,
    errors: Mutex<VecDeque<String>>,
}

#[derive(Clone)]
pub struct PulledHandle(Arc<Shared>);

impl PulledHandle {
    pub fn set_volume(&self, volume: Decibels, _tween: Tween) {
        store(&self.0.gain, volume.as_amplitude());
    }

    pub fn set_panning(&self, panning: f32, _tween: Tween) {
        store(&self.0.pan, panning * 2.0 - 1.0);
    }

    pub fn set_playback_rate(&self, rate: PlaybackRate, _tween: Tween) {
        store(&self.0.rate, rate.0 as f32);
    }

    pub fn pause(&self, _tween: Tween) {
        self.0.paused.store(true, Ordering::Relaxed);
    }

    pub fn stop(&self, _tween: Tween) {
        self.0.stopped.store(true, Ordering::Relaxed);
    }

    pub fn state(&self) -> PlaybackState {
        if self.0.stopped.load(Ordering::Relaxed) {
            PlaybackState::Stopped
        } else if self.0.paused.load(Ordering::Relaxed) {
            PlaybackState::Paused
        } else {
            PlaybackState::Playing
        }
    }

    pub fn pop_error(&self) -> Option<String> {
        self.errors().pop_front()
    }

    fn errors(&self) -> std::sync::MutexGuard<'_, VecDeque<String>> {
        self.0.errors.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn store(at: &AtomicU32, value: f32) {
    let value = if value.is_finite() { value } else { 0.0 };
    at.store(value.to_bits(), Ordering::Relaxed);
}

fn load(at: &AtomicU32) -> f32 {
    f32::from_bits(at.load(Ordering::Relaxed))
}

pub struct PulledSoundData {
    decoder: SymphoniaStreamDecoder,
    handle: PulledHandle,
    start: f64,
    delay: f64,
    looped: bool,
}

impl PulledSoundData {
    pub(crate) fn from_decoder(decoder: SymphoniaStreamDecoder) -> Self {
        Self {
            decoder,
            handle: PulledHandle(Arc::new(Shared {
                gain: AtomicU32::new(1.0f32.to_bits()),
                pan: AtomicU32::new(0.0f32.to_bits()),
                rate: AtomicU32::new(1.0f32.to_bits()),
                paused: AtomicBool::new(false),
                stopped: AtomicBool::new(false),
                errors: Mutex::default(),
            })),
            start: 0.0,
            delay: 0.0,
            looped: false,
        }
    }

    pub fn start_position(mut self, seconds: f64) -> Self {
        self.start = seconds;
        self
    }

    pub fn volume(self, volume: Decibels) -> Self {
        self.handle.set_volume(volume, Tween::default());
        self
    }

    pub fn panning(self, panning: f32) -> Self {
        self.handle.set_panning(panning, Tween::default());
        self
    }

    pub fn playback_rate(self, rate: PlaybackRate) -> Self {
        self.handle.set_playback_rate(rate, Tween::default());
        self
    }

    pub fn start_time(mut self, time: StartTime) -> Self {
        self.delay = match time {
            StartTime::Delayed(delay) => Duration::as_secs_f64(&delay),
            _ => 0.0,
        };
        self
    }

    pub fn loop_region(mut self, _all: std::ops::RangeFull) -> Self {
        self.looped = true;
        self
    }
}

impl SoundData for PulledSoundData {
    type Error = String;
    type Handle = PulledHandle;

    fn into_sound(self) -> Result<(Box<dyn Sound>, Self::Handle), Self::Error> {
        let mut frames = Frames {
            rate: f64::from(self.decoder.sample_rate()),
            total: self.decoder.num_frames(),
            decoder: self.decoder,
            chunk: Vec::new().into_iter(),
            index: 0,
            looped: self.looped,
        };
        let start = (self.start.max(0.0) * frames.rate) as usize;
        if start > 0 {
            frames.seek(match self.looped {
                true => start % frames.total,
                false => start.min(frames.total),
            })?;
        }
        let current = frames.next()?.unwrap_or(Frame::ZERO);
        let mix = Mix::of(&self.handle.0);
        let mut sound = PulledSound {
            handle: self.handle.clone(),
            frames,
            delay: self.delay,
            phase: 0.0,
            current,
            next: current,
            over: false,
            mix,
        };
        sound.read_next();
        Ok((Box::new(sound), self.handle))
    }
}

struct Frames {
    decoder: SymphoniaStreamDecoder,
    chunk: std::vec::IntoIter<Frame>,
    index: usize,
    total: usize,
    rate: f64,
    looped: bool,
}

impl Frames {
    fn next(&mut self) -> Result<Option<Frame>, String> {
        if self.index >= self.total {
            if !self.looped {
                return Ok(None);
            }
            self.seek(0)?;
        }
        loop {
            if let Some(frame) = self.chunk.next() {
                self.index += 1;
                return Ok(Some(frame));
            }
            self.chunk = self.decoder.decode()?.into_iter();
        }
    }

    fn seek(&mut self, index: usize) -> Result<(), String> {
        self.chunk = Vec::new().into_iter();
        self.index = self.decoder.seek(index)?;
        while self.index < index.min(self.total) {
            self.next()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Mix {
    left: f32,
    right: f32,
}

impl Mix {
    fn of(shared: &Shared) -> Self {
        let gain = load(&shared.gain);
        let (left, right) = pan_gains(load(&shared.pan));
        Self {
            left: gain * left,
            right: gain * right,
        }
    }
}

struct PulledSound {
    handle: PulledHandle,
    frames: Frames,
    delay: f64,
    phase: f64,
    current: Frame,
    next: Frame,
    over: bool,
    mix: Mix,
}

impl PulledSound {
    fn advance(&mut self) {
        self.current = self.next;
        if self.over {
            self.next = Frame::ZERO;
            self.handle.stop(Tween::default());
            return;
        }
        self.read_next();
    }

    fn read_next(&mut self) {
        match self.frames.next() {
            Ok(Some(frame)) => self.next = frame,
            Ok(None) => {
                self.next = Frame::ZERO;
                self.over = true;
            }
            Err(error) => {
                self.handle.errors().push_back(error);
                self.next = Frame::ZERO;
                self.over = true;
            }
        }
    }
}

impl Sound for PulledSound {
    fn process(&mut self, out: &mut [Frame], dt: f64, _info: &Info) {
        let shared = Arc::clone(&self.handle.0);
        let step = dt * self.frames.rate * f64::from(load(&shared.rate)).max(0.0);
        let (from, to) = (self.mix, Mix::of(&shared));
        self.mix = to;
        let count = out.len() as f32;
        for (index, frame) in out.iter_mut().enumerate() {
            if self.delay > 0.0 || self.handle.state() != PlaybackState::Playing {
                self.delay = (self.delay - dt).max(0.0);
                *frame = Frame::ZERO;
                continue;
            }
            let blend = (index + 1) as f32 / count;
            let t = self.phase as f32;
            let mixed = self.current * (1.0 - t) + self.next * t;
            *frame = Frame::new(
                mixed.left * (from.left + (to.left - from.left) * blend),
                mixed.right * (from.right + (to.right - from.right) * blend),
            );
            self.phase += step;
            while self.phase >= 1.0 {
                self.phase -= 1.0;
                self.advance();
            }
        }
    }

    fn finished(&self) -> bool {
        self.handle.state() == PlaybackState::Stopped
    }
}

#[cfg(test)]
mod tests;
