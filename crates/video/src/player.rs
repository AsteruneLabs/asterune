use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio::AudioDecoder;
use crate::decode::{VideoDecoder, video_decoder};
use crate::media::{AudioTrack, Media, Track, VideoTrack, read_sample};
use crate::picture::Frame;
use crate::{VideoError, VideoInfo};

const VIDEO_AHEAD: f64 = 0.35;
const FRAME_BUDGET: usize = 48 * 1024 * 1024;
const SEEK_FORWARD: f64 = 1.5;
const AUDIO_AHEAD: f64 = 0.3;
const AUDIO_DRIFT: f64 = 0.12;
const SETTLE: Duration = Duration::from_millis(250);
const MAX_AUDIO_STEPS: usize = 64;
const MAX_GAP: f64 = 1.0;
pub const MAX_FRAME_SIDE: u32 = 4096;

pub trait AudioSink: Send + Sync {
    fn push(&self, samples: &[f32]);
    fn clear(&self);
    fn queued_seconds(&self) -> f64;
    fn played_seconds(&self) -> f64;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerState {
    pub time: f64,
    pub playing: bool,
    pub speed: f64,
    pub looped: bool,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            time: 0.0,
            playing: false,
            speed: 1.0,
            looped: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Loading,
    Ready(Arc<VideoInfo>),
    Failed(String),
}

struct Control {
    state: PlayerState,
    output: Option<(u32, u32)>,
    sink: Option<Arc<dyn AudioSink>>,
    sink_generation: u64,
}

struct Shared {
    control: Mutex<Control>,
    wake: Condvar,
    frames: Mutex<VecDeque<Arc<Frame>>>,
    status: Mutex<Status>,
    stop: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct VideoPlayer {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    shown: Option<Arc<Frame>>,
}

impl VideoPlayer {
    pub fn open(source: impl Into<crate::Source>) -> Self {
        let path = source.into();
        let shared = Arc::new(Shared {
            control: Mutex::new(Control {
                state: PlayerState::default(),
                output: None,
                sink: None,
                sink_generation: 0,
            }),
            wake: Condvar::new(),
            frames: Mutex::new(VecDeque::new()),
            status: Mutex::new(Status::Loading),
            stop: AtomicBool::new(false),
        });
        let worker_shared = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("asterune-video".into())
            .spawn(move || run(&worker_shared, &path))
            .ok();
        if worker.is_none() {
            *lock(&shared.status) = Status::Failed("could not start a decoding thread".into());
        }
        Self {
            shared,
            worker,
            shown: None,
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    pub fn update(&self, state: PlayerState) {
        let mut control = lock(&self.shared.control);
        if control.state != state {
            control.state = state;
            drop(control);
            self.shared.wake.notify_one();
        }
    }

    pub fn set_output_size(&self, size: Option<(u32, u32)>) {
        lock(&self.shared.control).output = size;
    }

    pub fn set_audio_sink(&self, sink: Option<Arc<dyn AudioSink>>) {
        let mut control = lock(&self.shared.control);
        control.sink = sink;
        control.sink_generation += 1;
        drop(control);
        self.shared.wake.notify_one();
    }

    pub fn frame(&mut self, time: f64) -> Option<Arc<Frame>> {
        let mut frames = lock(&self.shared.frames);
        let epsilon = 2e-3;
        while frames.len() >= 2 && frames[1].pts <= time + epsilon {
            frames.pop_front();
        }
        if let Some(front) = frames.front()
            && front.pts <= time + epsilon
        {
            self.shown = Some(Arc::clone(front));
        }
        drop(frames);
        self.shared.wake.notify_one();
        self.shown.clone()
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn output_size(width: u32, height: u32, output: Option<(u32, u32)>) -> (u32, u32) {
    let fit = (MAX_FRAME_SIDE as f32 / width.max(height).max(1) as f32).min(1.0);
    let wanted = output.map_or(1.0, |(w, h)| {
        (w as f32 / width.max(1) as f32).max(h as f32 / height.max(1) as f32)
    });
    let scale = [0.25, 0.375, 0.5, 0.75, 1.0]
        .into_iter()
        .find(|step| *step >= wanted)
        .unwrap_or(1.0)
        .min(fit);
    (
        ((width as f32 * scale).round() as u32).max(1),
        ((height as f32 * scale).round() as u32).max(1),
    )
}

struct VideoSide {
    track: Track<VideoTrack>,
    decoder: Box<dyn VideoDecoder>,
    cursor: usize,
    lap: u64,
    decoded_until: f64,
    sent_until: f64,
    first_pts: f64,
    frame_duration: f64,
    ended: bool,
    warned: bool,
}

struct AudioSide {
    track: Track<AudioTrack>,
    decoder: AudioDecoder,
    cursor: usize,
    lap: u64,
    sink_generation: u64,
    trim_until: Option<f64>,
    written_until: f64,
    anchor: Option<(f64, f64)>,
    ended: bool,
    restarted: Instant,
    scratch: Vec<f32>,
}

fn run(shared: &Shared, path: &crate::Source) {
    match open(path) {
        Ok((info, file, video, audio)) => {
            *lock(&shared.status) = Status::Ready(Arc::new(info.clone()));
            play(shared, &info, file, video, audio);
        }
        Err(error) => *lock(&shared.status) = Status::Failed(error.to_string()),
    }
}

type Opened = (VideoInfo, Reader, Option<VideoSide>, Option<AudioSide>);
type Reader = Box<dyn crate::ReadSeek>;

fn open(path: &crate::Source) -> Result<Opened, VideoError> {
    let media = Media::open_source(path)?;
    let (file, _) = path.open()?;
    let mut warnings = Vec::new();
    let video = match media.video.clone() {
        Some(track) => {
            let decoder = video_decoder(&track.info)?;
            let frame_duration = typical_duration(&track);
            let first_pts = track
                .samples
                .iter()
                .map(|sample| sample.pts)
                .fold(f64::INFINITY, f64::min);
            Some(VideoSide {
                track,
                decoder,
                cursor: 0,
                lap: 0,
                decoded_until: f64::NEG_INFINITY,
                sent_until: f64::NEG_INFINITY,
                first_pts,
                frame_duration,
                ended: false,
                warned: false,
            })
        }
        None => None,
    };
    let audio = match media.audio.clone() {
        Some(track) => match AudioDecoder::new(&track.info) {
            Ok(decoder) => Some(AudioSide {
                track,
                decoder,
                cursor: 0,
                lap: 0,
                sink_generation: 0,
                trim_until: None,
                written_until: 0.0,
                anchor: None,
                ended: true,
                restarted: Instant::now(),
                scratch: Vec::new(),
            }),
            Err(error) if video.is_some() => {
                warnings.push(format!("plays without sound: {error}"));
                None
            }
            Err(error) => return Err(error),
        },
        None => None,
    };
    let info = VideoInfo::describe(
        &media,
        audio.as_ref().map(|audio| audio.decoder.format()),
        warnings,
    );
    Ok((info, file, video, audio))
}

fn typical_duration(track: &Track<VideoTrack>) -> f64 {
    let mut durations: Vec<f64> = track
        .samples
        .iter()
        .map(|sample| sample.duration)
        .filter(|duration| *duration > 0.0)
        .collect();
    if durations.is_empty() {
        return 1.0 / 30.0;
    }
    let middle = durations.len() / 2;
    durations.select_nth_unstable_by(middle, f64::total_cmp);
    durations[middle]
}

fn play(
    shared: &Shared,
    info: &VideoInfo,
    mut file: Reader,
    mut video: Option<VideoSide>,
    mut audio: Option<AudioSide>,
) {
    let duration = info.duration.max(1e-3);
    while !shared.stop.load(Ordering::Acquire) {
        let (state, output, sink, sink_generation) = {
            let control = lock(&shared.control);
            (
                control.state,
                control.output,
                control.sink.clone(),
                control.sink_generation,
            )
        };
        let mut busy = false;
        if let Some(audio) = &mut audio {
            for _ in 0..MAX_AUDIO_STEPS {
                if !step_audio(
                    audio,
                    &mut file,
                    state,
                    sink.clone(),
                    sink_generation,
                    duration,
                ) {
                    break;
                }
                busy = true;
            }
        }
        if let Some(video) = &mut video {
            busy |= step_video(shared, video, &mut file, state, output, duration);
        }
        if !busy {
            let control = lock(&shared.control);
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
            let wait = if control.state.playing {
                Duration::from_millis(4)
            } else {
                Duration::from_millis(50)
            };
            let _ = shared.wake.wait_timeout(control, wait);
        }
    }
}

fn split(time: f64, duration: f64, looped: bool) -> (u64, f64) {
    if !looped || time < duration {
        return (0, time.max(0.0));
    }
    let lap = (time / duration).floor().max(0.0);
    (lap as u64, (time - lap * duration).max(0.0))
}

fn step_video(
    shared: &Shared,
    video: &mut VideoSide,
    file: &mut Reader,
    state: PlayerState,
    output: Option<(u32, u32)>,
    duration: f64,
) -> bool {
    let target = state.time;
    let tolerance = video.frame_duration * 0.5;
    let (front, queued) = {
        let frames = lock(&shared.frames);
        (frames.front().map(|frame| frame.pts), frames.len())
    };
    let behind = front.map_or(video.decoded_until > target + tolerance, |pts| {
        pts > target + tolerance
    });
    let far_ahead = target > video.decoded_until.max(video.sent_until) + SEEK_FORWARD;
    if behind || far_ahead || (video.ended && target + tolerance < video.decoded_until) {
        seek_video(shared, video, target, duration, state.looped);
    }
    let frame_bytes = {
        let (w, h) = output_size(video.track.info.width, video.track.info.height, output);
        (w as usize * h as usize * 4).max(1)
    };
    let max_queued = (FRAME_BUDGET / frame_bytes).clamp(2, 12);
    if video.ended || queued >= max_queued || video.decoded_until >= target + VIDEO_AHEAD {
        return false;
    }
    let offset = video.lap as f64 * duration;
    if video.cursor >= video.track.samples.len() {
        let _ = video.decoder.drain();
        deliver(shared, video, target, output, offset);
        if state.looped && !video.track.samples.is_empty() {
            video.decoder.reset();
            video.cursor = 0;
            video.lap += 1;
        } else {
            video.ended = true;
        }
        return true;
    }
    let sample = video.track.samples[video.cursor];
    video.cursor += 1;
    video.sent_until = video.sent_until.max(sample.pts + offset);
    match read_sample(file, &sample) {
        Ok(data) => {
            if let Err(error) = video.decoder.send(&data, sample.pts, sample.keyframe)
                && !video.warned
            {
                video.warned = true;
                tracing::warn!("Video decode failed: {error}");
            }
        }
        Err(error) => {
            if !video.warned {
                video.warned = true;
                tracing::warn!("Video read failed: {error}");
            }
        }
    }
    deliver(shared, video, target, output, offset);
    true
}

fn deliver(
    shared: &Shared,
    video: &mut VideoSide,
    target: f64,
    output: Option<(u32, u32)>,
    offset: f64,
) {
    while let Some(picture) = video.decoder.receive() {
        let pts = if picture.pts <= video.first_pts + 1e-6 {
            offset.min(picture.pts + offset)
        } else {
            picture.pts + offset
        };
        video.decoded_until = video.decoded_until.max(pts);
        let late = pts + video.frame_duration <= target;
        let empty = lock(&shared.frames).is_empty();
        if late && !empty {
            continue;
        }
        let (width, height) = output_size(picture.width, picture.height, output);
        let mut frame = picture.to_rgba(width, height);
        frame.pts = pts;
        let mut frames = lock(&shared.frames);
        if frames.back().is_none_or(|last| last.pts < frame.pts) {
            frames.push_back(Arc::new(frame));
        }
    }
}

fn seek_video(shared: &Shared, video: &mut VideoSide, target: f64, duration: f64, looped: bool) {
    let (lap, time) = split(target, duration, looped);
    video.decoder.reset();
    video.cursor = video.track.keyframe_before(time);
    video.lap = lap;
    video.ended = false;
    video.decoded_until = f64::NEG_INFINITY;
    video.sent_until = video
        .track
        .samples
        .get(video.cursor)
        .map_or(f64::NEG_INFINITY, |sample| {
            sample.pts + lap as f64 * duration
        });
    lock(&shared.frames).clear();
}

fn step_audio(
    audio: &mut AudioSide,
    file: &mut Reader,
    state: PlayerState,
    sink: Option<Arc<dyn AudioSink>>,
    sink_generation: u64,
    duration: f64,
) -> bool {
    let Some(sink) = sink else {
        audio.anchor = None;
        return false;
    };
    if !state.playing || state.speed <= 0.0 {
        return false;
    }
    let speed = state.speed;
    let drifted = audio.anchor.is_none_or(|(time, played)| {
        let heard = time + (sink.played_seconds() - played) * speed;
        let settled = audio.restarted.elapsed() > SETTLE;
        // Past the end of the sound, silence while the picture goes on is
        // right; anywhere else the playhead and what is heard must agree.
        let finished = audio.ended && state.time > heard;
        settled && !finished && (heard - state.time).abs() > AUDIO_DRIFT
    });
    if audio.sink_generation != sink_generation || drifted {
        audio.restarted = Instant::now();
        audio.sink_generation = sink_generation;
        sink.clear();
        let (lap, time) = split(state.time, duration, state.looped);
        audio.decoder.reset();
        audio.cursor = audio.track.sample_before(time).saturating_sub(2);
        audio.lap = lap;
        audio.trim_until = Some(state.time);
        audio.written_until = state.time;
        audio.anchor = Some((state.time, sink.played_seconds()));
        audio.ended = false;
    }
    if audio.ended || sink.queued_seconds() >= AUDIO_AHEAD {
        return false;
    }
    let rate = f64::from(audio.decoder.sample_rate);
    let channels = usize::from(audio.decoder.channels);
    if audio.cursor >= audio.track.samples.len() {
        if state.looped {
            audio.decoder.reset();
            audio.cursor = 0;
            audio.lap += 1;
            audio.trim_until = Some(audio.lap as f64 * duration);
        } else {
            audio.ended = true;
        }
        return true;
    }
    let sample = audio.track.samples[audio.cursor];
    audio.cursor += 1;
    let Ok(data) = read_sample(file, &sample) else {
        return true;
    };
    audio.scratch.clear();
    if audio.decoder.decode(&data, &mut audio.scratch).is_err() {
        return true;
    }
    let start = sample.pts + audio.lap as f64 * duration;
    let frames = audio.scratch.len() / channels.max(1);
    let mut skip = 0usize;
    if let Some(until) = audio.trim_until {
        let lead = ((until - start) * rate).round();
        if lead >= frames as f64 {
            return true;
        }
        skip = lead.max(0.0) as usize;
        audio.trim_until = None;
        audio.written_until = until.max(audio.written_until);
    }
    let begins = start + skip as f64 / rate;
    let gap = begins - audio.written_until;
    if gap > 0.02 {
        let silence = (gap.min(MAX_GAP) * rate) as usize * channels;
        sink.push(&vec![0.0; silence]);
    }
    sink.push(&audio.scratch[skip * channels..]);
    audio.written_until = audio.written_until.max(begins) + (frames - skip) as f64 / rate;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_downscales_to_target_bounds() {
        assert_eq!(output_size(1920, 1080, None), (1920, 1080));
        assert_eq!(output_size(1920, 1080, Some((900, 500))), (960, 540));
        assert_eq!(output_size(1920, 1080, Some((100, 50))), (480, 270));
        assert_eq!(output_size(1920, 1080, Some((4000, 4000))), (1920, 1080));
        assert_eq!(output_size(8192, 4096, None), (4096, 2048));
    }

    #[test]
    fn timeline_times_split_into_laps() {
        assert_eq!(split(2.5, 2.0, true), (1, 0.5));
        assert_eq!(split(2.5, 2.0, false), (0, 2.5));
        assert_eq!(split(-1.0, 2.0, true), (0, 0.0));
    }
}
