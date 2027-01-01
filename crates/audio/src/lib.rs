mod codec;
#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod pulled;
pub mod routing;

#[cfg(not(target_family = "wasm"))]
use asterune_platform::thread::JoinHandle;
use asterune_platform::time::{Duration, Instant};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::sync::mpsc::{self, Sender};

pub use codec::{
    LoadPolicy, Origin, PlanarPcm, PreparedSound, STREAMING_THRESHOLD_BYTES, SoundMetadata,
    decode_planar, duration_of_bytes, load_policy, peaks_of_file, prepare_bytes, prepare_file,
    probe_bytes, probe_file,
};
use kira::backend::Backend;
use kira::effect::reverb::{ReverbBuilder, ReverbHandle};
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle, StaticSoundSettings};
use kira::track::{MainTrackBuilder, SendTrackBuilder, SendTrackHandle, TrackBuilder, TrackHandle};
use kira::{
    AudioManager, AudioManagerSettings, Decibels, DefaultBackend, Frame, Mix, PlaybackRate,
    StartTime, Tween,
};
use routing::{GroupSettings, Level, PcmData, StreamBuffer, StreamControl, StreamSoundData};

pub type SoundLibraryEntry = (&'static str, &'static [u8]);

pub const WATER_SPLASH_SOUND: &str = "impact/water";

#[cfg(test)]
pub(crate) const SPLASH_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../engine/assets/sounds/impact/water.ogg"
);

const SAMPLE_RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundServiceSettings {
    pub doppler_scale: f32,
    pub distance_factor: f32,
    pub rolloff_scale: f32,
    pub ambient_reverb: u8,
    pub master_volume: f32,
}

impl Default for SoundServiceSettings {
    fn default() -> Self {
        Self {
            doppler_scale: 1.0,
            distance_factor: 1.0,
            rolloff_scale: 1.0,
            ambient_reverb: 0,
            master_volume: 1.0,
        }
    }
}

enum AudioCommand {
    SetListener {
        position: [f32; 3],
        right: [f32; 3],
        underwater: bool,
    },
    SetService(SoundServiceSettings),
    SetOutputVolume(f32),
    RegisterLibrary(&'static [SoundLibraryEntry]),
    OneShot {
        name: &'static str,
        position: [f32; 3],
        gain: f32,
        pitch: f32,
    },
    SoundPlay(SoundPlayback),
    SoundPause(u64),
    SoundStop(u64),
    SoundUpdate(SoundUpdate),
    SetGroups(Vec<GroupSettings>),
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    Shutdown,
}

#[derive(Clone, Debug)]
pub struct SoundPlayback {
    pub id: u64,
    pub source: SoundSource,
    pub volume: f32,
    pub pitch: f32,
    pub looped: bool,
    pub time_position: f32,
    pub emitter_position: Option<[f32; 3]>,
    pub emitter_velocity: [f32; 3],
    pub min_distance: f32,
    pub max_distance: f32,
    pub rolloff_mode: u8,
    pub group_volume: f32,
    pub effects: Vec<SoundEffectSettings>,
    pub group: Option<u64>,
    pub start_at: Option<f64>,
}

#[derive(Clone, Debug)]
pub enum SoundSource {
    Path(PathBuf),
    Bytes(Vec<u8>),
    Builtin(&'static str),
    Pcm(PcmData),
    Stream(Arc<StreamBuffer>),
}

#[derive(Clone, Debug)]
pub struct SoundUpdate {
    pub id: u64,
    pub volume: f32,
    pub pitch: f32,
    pub emitter_position: Option<[f32; 3]>,
    pub emitter_velocity: [f32; 3],
    pub min_distance: f32,
    pub max_distance: f32,
    pub rolloff_mode: u8,
    pub group_volume: f32,
    pub effects: Vec<SoundEffectSettings>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SoundEffectKind {
    Chorus,
    Echo,
    Equalizer,
    Flange,
    PitchShift,
    Tremolo,
    Distortion,
    Compressor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoundEffectSettings {
    pub kind: SoundEffectKind,
    pub enabled: bool,
    pub priority: i32,
    pub depth: f32,
    pub rate: f32,
    pub mix: f32,
    pub delay: f32,
    pub decay: f32,
    pub dry_level: f32,
    pub wet_level: f32,
    pub feedback: f32,
    pub low_gain: f32,
    pub mid_gain: f32,
    pub high_gain: f32,
    pub low_frequency: f32,
    pub mid_frequency: f32,
    pub high_frequency: f32,
    pub octave: f32,
    pub duty: f32,
    pub frequency: f32,
    pub drive: f32,
    pub tone: f32,
    pub threshold: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    pub gain_makeup: f32,
}

pub struct AudioEngine {
    #[cfg(not(target_family = "wasm"))]
    sender: Option<Sender<AudioCommand>>,
    #[cfg(not(target_family = "wasm"))]
    worker: Option<JoinHandle<()>>,
    #[cfg(target_family = "wasm")]
    output: std::cell::RefCell<Option<AudioOutput>>,
    started: Instant,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    #[cfg(target_family = "wasm")]
    pub fn new() -> Self {
        let started = Instant::now();
        Self {
            output: std::cell::RefCell::new(AudioOutput::open(started)),
            started,
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        let (startup_sender, startup_receiver) = mpsc::sync_channel(1);
        let started = Instant::now();
        let worker = asterune_platform::thread::Builder::new()
            .name("asterune-audio".into())
            .spawn(move || {
                let Some(mut output) = AudioOutput::open(started) else {
                    let _ = startup_sender.send(false);
                    return;
                };
                let _ = startup_sender.send(true);
                while let Ok(command) = receiver.recv() {
                    if matches!(command, AudioCommand::Shutdown) {
                        break;
                    }
                    output.apply(command);
                }
            })
            .ok();
        let available = worker.is_some()
            && startup_receiver
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or(false);
        if worker.is_some() && !available {
            tracing::warn!("Audio output did not start within 2 s; sound disabled");
        }
        Self {
            sender: available.then_some(sender),
            worker,
            started,
        }
    }

    pub fn available(&self) -> bool {
        #[cfg(not(target_family = "wasm"))]
        return self.sender.is_some();
        #[cfg(target_family = "wasm")]
        return self.output.borrow().is_some();
    }

    pub fn time(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn set_groups(&self, groups: Vec<GroupSettings>) {
        self.send(AudioCommand::SetGroups(groups));
    }

    pub fn update_listener(&self, position: [f32; 3], right: [f32; 3], underwater: bool) {
        self.send(AudioCommand::SetListener {
            position,
            right: normalize(right),
            underwater,
        });
    }

    pub fn update_sound_service(&self, settings: SoundServiceSettings) {
        self.send(AudioCommand::SetService(settings));
    }

    pub fn set_output_volume(&self, volume: f32) {
        self.send(AudioCommand::SetOutputVolume(volume.clamp(0.0, 1.0)));
    }

    pub fn register_library(&self, entries: &'static [SoundLibraryEntry]) {
        self.send(AudioCommand::RegisterLibrary(entries));
    }

    pub fn play_oneshot(&self, name: &'static str, position: [f32; 3], gain: f32, pitch: f32) {
        self.send(AudioCommand::OneShot {
            name,
            position,
            gain,
            pitch,
        });
    }

    pub fn play_water_splash(&self, position: [f32; 3], intensity: f32) {
        self.play_oneshot(
            WATER_SPLASH_SOUND,
            position,
            water_splash_gain(intensity),
            1.0,
        );
    }

    pub fn play_sound(&self, playback: SoundPlayback) {
        self.send(AudioCommand::SoundPlay(playback));
    }

    pub fn pause_sound(&self, id: u64) {
        self.send(AudioCommand::SoundPause(id));
    }

    pub fn stop_sound(&self, id: u64) {
        self.send(AudioCommand::SoundStop(id));
    }

    pub fn update_sound(&self, update: SoundUpdate) {
        self.send(AudioCommand::SoundUpdate(update));
    }

    #[cfg(target_family = "wasm")]
    fn send(&self, command: AudioCommand) {
        if let Some(output) = self.output.borrow_mut().as_mut() {
            output.apply(command);
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn send(&self, command: AudioCommand) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(command);
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for AudioEngine {
    fn drop(&mut self) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(AudioCommand::Shutdown);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(not(target_family = "wasm"))]
type FileHandle = kira::sound::streaming::StreamingSoundHandle<String>;
#[cfg(target_family = "wasm")]
type FileHandle = pulled::PulledHandle;

enum Playing {
    Static(StaticSoundHandle),
    File(FileHandle),
    Stream(StreamControl),
}

impl Playing {
    fn stop(&mut self) {
        match self {
            Self::Static(handle) => handle.stop(Tween::default()),
            Self::File(handle) => handle.stop(Tween::default()),
            Self::Stream(control) => control.stop(),
        }
    }

    fn stopped(&self) -> bool {
        match self {
            Self::Static(handle) => handle.state() == PlaybackState::Stopped,
            Self::File(handle) => handle.state() == PlaybackState::Stopped,
            Self::Stream(control) => control.is_stopped(),
        }
    }
}

enum Bus {
    Sub(Box<TrackHandle>),
    Send(SendTrackHandle),
}

struct AudioOutput<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
    reverb: ReverbHandle,
    ambient: StaticSoundHandle,
    library: HashMap<&'static str, &'static [u8]>,
    decoded: HashMap<&'static str, StaticSoundData>,
    sounds: HashMap<u64, (Playing, bool)>,
    buses: HashMap<u64, Bus>,
    bus_structure: Vec<GroupSettings>,
    started: Instant,
    listener: [f32; 3],
    listener_right: [f32; 3],
    service: SoundServiceSettings,
    output_volume: f32,
}

impl AudioOutput {
    fn open(started: Instant) -> Option<Self> {
        Self::with_backend(started, Default::default())
    }
}

impl<B: Backend> AudioOutput<B> {
    fn with_backend(started: Instant, backend_settings: B::Settings) -> Option<Self>
    where
        B::Settings: Default,
    {
        let mut main_track = MainTrackBuilder::new();
        let reverb = main_track.add_effect(ReverbBuilder::new().mix(0.0));
        let mut manager = match AudioManager::<B>::new(AudioManagerSettings {
            backend_settings,
            main_track_builder: main_track,
            ..Default::default()
        }) {
            Ok(manager) => manager,
            Err(_) => {
                tracing::warn!("Audio output unavailable; sound disabled");
                return None;
            }
        };
        let ambient = manager.play(ambient_sound()).ok()?;
        tracing::info!("Audio output opened");
        Some(Self {
            manager,
            reverb,
            ambient,
            library: HashMap::new(),
            decoded: HashMap::new(),
            sounds: HashMap::new(),
            buses: HashMap::new(),
            bus_structure: Vec::new(),
            started,
            listener: [0.0; 3],
            listener_right: [1.0, 0.0, 0.0],
            service: SoundServiceSettings::default(),
            output_volume: 1.0,
        })
    }

    fn apply(&mut self, command: AudioCommand) {
        match command {
            AudioCommand::SetListener {
                position,
                right,
                underwater,
            } => {
                self.listener = finite_vector(position);
                self.listener_right = normalize(finite_vector(right));
                let target = if underwater { 0.11 } else { 0.0 };
                self.ambient.set_volume(
                    linear_to_decibels(target),
                    Tween {
                        duration: Duration::from_millis(35),
                        ..Default::default()
                    },
                );
            }
            AudioCommand::SetService(settings) => self.set_service(settings),
            AudioCommand::SetOutputVolume(volume) => self.set_output_volume(volume),
            AudioCommand::RegisterLibrary(entries) => {
                self.library = entries.iter().copied().collect();
                self.decoded.clear();
            }
            AudioCommand::OneShot {
                name,
                position,
                gain,
                pitch,
            } => {
                let (attenuation, pan) = spatial_mix(
                    self.listener,
                    self.listener_right,
                    finite_vector(position),
                    self.service.rolloff_scale,
                );
                let Some(data) = self.builtin(name) else {
                    return;
                };
                let sound = data
                    .volume(linear_to_decibels(attenuation * finite(gain).max(0.0)))
                    .panning(pan)
                    .playback_rate(PlaybackRate(f64::from(finite(pitch).clamp(0.01, 4.0))));
                let _ = self.manager.play(sound);
            }
            AudioCommand::SoundPlay(playback) => self.play_sound(playback),
            AudioCommand::SoundPause(id) => match self.sounds.get_mut(&id) {
                Some((Playing::Static(handle), _)) => handle.pause(Tween::default()),
                Some((Playing::File(handle), _)) => handle.pause(Tween::default()),
                Some((Playing::Stream(control), _)) => control.stop(),
                None => {}
            },
            AudioCommand::SoundStop(id) => {
                if let Some((mut playing, _)) = self.sounds.remove(&id) {
                    playing.stop();
                }
            }
            AudioCommand::SoundUpdate(update) => self.update_sound(update),
            AudioCommand::SetGroups(groups) => self.set_groups(groups),
            AudioCommand::Shutdown => {}
        }
    }

    fn play_sound(&mut self, playback: SoundPlayback) {
        if let Some((mut previous, _)) = self.sounds.remove(&playback.id) {
            previous.stop();
        }
        let routed = playback
            .group
            .is_some_and(|group| matches!(self.buses.get(&group), Some(Bus::Sub(_))));
        let effects = sorted_enabled_effects(playback.effects);
        let (gain, pan, rate) = self.sound_mix(
            playback.volume,
            playback.pitch,
            playback.emitter_position,
            playback.emitter_velocity,
            playback.min_distance,
            playback.max_distance,
            playback.rolloff_mode,
            if routed { 1.0 } else { playback.group_volume },
            &effects,
        );
        let delay = playback
            .start_at
            .map(|at| at - self.started.elapsed().as_secs_f64())
            .filter(|delay| delay.is_finite() && *delay > 0.0)
            .map(|delay| delay.min(3600.0));
        let prepared = match playback.source {
            SoundSource::Builtin(name) => match self.builtin(name) {
                Some(data) => PreparedSound::Memory(Box::new(data)),
                None => return,
            },
            SoundSource::Path(path) => match prepare_file(path) {
                Ok(prepared) => prepared,
                Err(error) => {
                    tracing::warn!("Cannot play sound {}: {error}", playback.id);
                    return;
                }
            },
            SoundSource::Bytes(bytes) => match prepare_bytes(&bytes) {
                Ok(prepared) => prepared,
                Err(error) => {
                    tracing::warn!("Cannot play sound {}: {error}", playback.id);
                    return;
                }
            },
            SoundSource::Pcm(pcm) => PreparedSound::Memory(Box::new(StaticSoundData {
                sample_rate: pcm.sample_rate.clamp(8_000, 192_000),
                frames: pcm.frames().into(),
                settings: StaticSoundSettings::new(),
                slice: None,
            })),
            SoundSource::Stream(buffer) => {
                let control = StreamControl::default();
                control.set(gain, pan);
                let data = StreamSoundData {
                    buffer,
                    control: control.clone(),
                    start_delay: delay.unwrap_or(0.0),
                };
                let played = match playback.group.and_then(|group| self.buses.get_mut(&group)) {
                    Some(Bus::Sub(track)) => track.play(data).is_ok(),
                    _ => self.manager.play(data).is_ok(),
                };
                if played {
                    self.sounds
                        .insert(playback.id, (Playing::Stream(control), routed));
                }
                return;
            }
        };
        let mut data = match prepared {
            PreparedSound::Memory(data) => *data,
            PreparedSound::Streaming { origin, metadata } => {
                if effects
                    .iter()
                    .any(|effect| effect.kind != SoundEffectKind::PitchShift)
                {
                    match origin.decode() {
                        Ok(data) => data,
                        Err(error) => {
                            tracing::warn!(
                                "Cannot decode sound {} ({origin:?}): {error}",
                                playback.id,
                            );
                            return;
                        }
                    }
                } else {
                    let mut sound =
                        match (PreparedSound::Streaming { origin, metadata }).open_stream() {
                            Ok(sound) => sound,
                            Err(error) => {
                                tracing::warn!("Cannot open sound {}: {error}", playback.id);
                                return;
                            }
                        }
                        .start_position(f64::from(playback.time_position.max(0.0)))
                        .volume(linear_to_decibels(gain))
                        .panning((pan + 1.0) * 0.5)
                        .playback_rate(PlaybackRate(f64::from(rate)));
                    if let Some(delay) = delay {
                        sound =
                            sound.start_time(StartTime::Delayed(Duration::from_secs_f64(delay)));
                    }
                    if playback.looped {
                        sound = sound.loop_region(..);
                    }
                    let handle = match playback.group.and_then(|group| self.buses.get_mut(&group)) {
                        Some(Bus::Sub(track)) => track.play(sound),
                        _ => self.manager.play(sound),
                    };
                    match handle {
                        Ok(handle) => {
                            self.sounds
                                .insert(playback.id, (Playing::File(handle), routed));
                        }
                        Err(error) => {
                            tracing::warn!("Cannot start sound {}: {error:?}", playback.id)
                        }
                    }
                    return;
                }
            }
        };
        apply_sound_effects(&mut data, &effects);
        let mut sound = data
            .start_position(f64::from(playback.time_position.max(0.0)))
            .volume(linear_to_decibels(gain))
            .panning((pan + 1.0) * 0.5)
            .playback_rate(PlaybackRate(f64::from(rate)));
        if let Some(delay) = delay {
            sound = sound.start_time(StartTime::Delayed(Duration::from_secs_f64(delay)));
        }
        if playback.looped {
            sound = sound.loop_region(..);
        }
        let handle = match playback.group.and_then(|group| self.buses.get_mut(&group)) {
            Some(Bus::Sub(track)) => track.play(sound).ok(),
            _ => self.manager.play(sound).ok(),
        };
        if let Some(handle) = handle {
            self.sounds
                .insert(playback.id, (Playing::Static(handle), routed));
        }
    }

    fn set_groups(&mut self, groups: Vec<GroupSettings>) {
        let structure = routing::structure_of(&groups);
        if structure == self.bus_structure {
            for group in &groups {
                let volume = linear_to_decibels(finite(group.volume).clamp(0.0, 10.0));
                match self.buses.get_mut(&group.id) {
                    Some(Bus::Sub(track)) => track.set_volume(volume, Tween::default()),
                    Some(Bus::Send(track)) => track.set_volume(volume, Tween::default()),
                    None => {}
                }
            }
            return;
        }
        self.bus_structure = structure;
        self.sounds.retain(|_, (playing, routed)| {
            if *routed {
                playing.stop();
            }
            !*routed
        });
        self.buses.clear();
        let send_targets: Vec<u64> = groups
            .iter()
            .filter_map(|group| group.send.map(|(target, _)| target))
            .collect();
        let duck_sources: Vec<u64> = groups
            .iter()
            .filter_map(|group| group.duck.map(|duck| duck.source))
            .collect();
        let levels: HashMap<u64, Level> = duck_sources
            .iter()
            .map(|id| (*id, Level::default()))
            .collect();
        let volume_of =
            |group: &GroupSettings| linear_to_decibels(finite(group.volume).clamp(0.0, 10.0));
        for group in groups
            .iter()
            .filter(|group| send_targets.contains(&group.id))
        {
            let mut builder = SendTrackBuilder::new().volume(volume_of(group));
            add_bus_effects(&mut builder, &group.effects);
            if let Some(level) = levels.get(&group.id) {
                builder.add_effect(routing::MeterBuilder(level.clone()));
            }
            if let Some(duck) = group.duck
                && let Some(level) = levels.get(&duck.source)
            {
                builder.add_effect(routing::DuckBuilder {
                    source: level.clone(),
                    settings: duck,
                });
            }
            if let Ok(track) = self.manager.add_send_track(builder) {
                self.buses.insert(group.id, Bus::Send(track));
            }
        }
        for group in routing::parents_first(&groups) {
            if send_targets.contains(&group.id) {
                continue;
            }
            let mut builder = TrackBuilder::new().volume(volume_of(&group));
            if let Some((target, level)) = group.send
                && let Some(Bus::Send(send)) = self.buses.get(&target)
            {
                builder =
                    builder.with_send(send.id(), linear_to_decibels(finite(level).clamp(0.0, 1.0)));
            }
            if let Some(level) = levels.get(&group.id) {
                builder.add_effect(routing::MeterBuilder(level.clone()));
            }
            if let Some(duck) = group.duck
                && let Some(level) = levels.get(&duck.source)
            {
                builder.add_effect(routing::DuckBuilder {
                    source: level.clone(),
                    settings: duck,
                });
            }
            let track = match group.parent.and_then(|parent| self.buses.get_mut(&parent)) {
                Some(Bus::Sub(parent)) => parent.add_sub_track(builder),
                _ => self.manager.add_sub_track(builder),
            };
            if let Ok(track) = track {
                self.buses.insert(group.id, Bus::Sub(Box::new(track)));
            }
        }
    }

    fn update_sound(&mut self, update: SoundUpdate) {
        let routed = self
            .sounds
            .get(&update.id)
            .is_some_and(|(_, routed)| *routed);
        let update = SoundUpdate {
            group_volume: if routed { 1.0 } else { update.group_volume },
            ..update
        };
        let effects = sorted_enabled_effects(update.effects);
        let (gain, pan, rate) = self.sound_mix(
            update.volume,
            update.pitch,
            update.emitter_position,
            update.emitter_velocity,
            update.min_distance,
            update.max_distance,
            update.rolloff_mode,
            update.group_volume,
            &effects,
        );
        match self.sounds.get_mut(&update.id) {
            Some((Playing::Static(handle), _)) => {
                handle.set_volume(linear_to_decibels(gain), Tween::default());
                handle.set_panning((pan + 1.0) * 0.5, Tween::default());
                handle.set_playback_rate(PlaybackRate(f64::from(rate)), Tween::default());
            }
            Some((Playing::File(handle), _)) => {
                handle.set_volume(linear_to_decibels(gain), Tween::default());
                handle.set_panning((pan + 1.0) * 0.5, Tween::default());
                handle.set_playback_rate(PlaybackRate(f64::from(rate)), Tween::default());
                while let Some(error) = handle.pop_error() {
                    tracing::warn!("Streaming sound {} failed: {error}", update.id);
                    handle.stop(Tween::default());
                }
            }
            Some((Playing::Stream(control), _)) => control.set(gain, pan),
            None => {}
        }
        self.sounds.retain(|_, (playing, _)| !playing.stopped());
    }

    fn sound_mix(
        &self,
        volume: f32,
        pitch: f32,
        emitter_position: Option<[f32; 3]>,
        emitter_velocity: [f32; 3],
        min_distance: f32,
        max_distance: f32,
        rolloff_mode: u8,
        group_volume: f32,
        effects: &[SoundEffectSettings],
    ) -> (f32, f32, f32) {
        let base = volume.clamp(0.0, 10.0) * group_volume.clamp(0.0, 10.0);
        let pitch = pitch.max(0.0) * effect_rate_multiplier(effects);
        let Some(position) = emitter_position.map(finite_vector) else {
            return (base, 0.0, pitch);
        };
        let (attenuation, pan) = spatial_sound_mix(
            self.listener,
            self.listener_right,
            position,
            min_distance.max(0.0),
            max_distance.max(min_distance.max(0.0) + f32::EPSILON),
            self.service.rolloff_scale,
            rolloff_mode,
        );
        let rate = doppler_rate(
            self.listener,
            position,
            finite_vector(emitter_velocity),
            self.service.distance_factor,
            self.service.doppler_scale,
        ) * pitch;
        (base * attenuation, pan, rate)
    }

    fn builtin(&mut self, name: &'static str) -> Option<StaticSoundData> {
        if let Some(data) = self.decoded.get(name) {
            return Some(data.clone());
        }
        let bytes = *self.library.get(name)?;
        let data = StaticSoundData::from_cursor(Cursor::new(bytes)).ok()?;
        Some(self.decoded.entry(name).or_insert(data).clone())
    }

    fn set_output_volume(&mut self, volume: f32) {
        self.output_volume = finite(volume).clamp(0.0, 1.0);
        self.write_main_volume();
    }

    fn write_main_volume(&mut self) {
        self.manager.main_track().set_volume(
            linear_to_decibels(self.service.master_volume * self.output_volume),
            Tween {
                duration: Duration::from_millis(10),
                ..Default::default()
            },
        );
    }

    fn set_service(&mut self, settings: SoundServiceSettings) {
        self.service = sanitize_settings(settings);
        self.write_main_volume();
        let (feedback, damping, mix) = reverb_parameters(self.service.ambient_reverb);
        let tween = Tween {
            duration: Duration::from_millis(30),
            ..Default::default()
        };
        self.reverb.set_feedback(feedback, tween);
        self.reverb.set_damping(damping, tween);
        self.reverb.set_mix(Mix(mix), tween);
    }
}

fn add_bus_effects(builder: &mut SendTrackBuilder, effects: &[SoundEffectSettings]) {
    for effect in sorted_enabled_effects(effects.to_vec()) {
        match effect.kind {
            SoundEffectKind::Echo => {
                builder.add_effect(
                    kira::effect::delay::DelayBuilder::new()
                        .delay_time(Duration::from_secs_f32(
                            finite(effect.delay).clamp(0.01, 2.0),
                        ))
                        .feedback(linear_to_decibels(finite(effect.feedback).clamp(0.0, 0.95)))
                        .mix(Mix(
                            finite(effect.wet_level.max(effect.decay)).clamp(0.0, 1.0)
                        )),
                );
            }
            SoundEffectKind::Distortion => {
                builder.add_effect(
                    kira::effect::distortion::DistortionBuilder::new()
                        .drive(Decibels(finite(effect.drive).clamp(0.0, 1.0) * 24.0))
                        .mix(Mix(finite(effect.mix).clamp(0.0, 1.0))),
                );
            }
            SoundEffectKind::Compressor => {
                builder.add_effect(
                    kira::effect::compressor::CompressorBuilder::new()
                        .threshold(f64::from(finite(effect.threshold)))
                        .ratio(f64::from(finite(effect.ratio).max(1.0)))
                        .attack_duration(Duration::from_secs_f32(
                            finite(effect.attack).clamp(0.0001, 1.0),
                        ))
                        .release_duration(Duration::from_secs_f32(
                            finite(effect.release).clamp(0.001, 5.0),
                        ))
                        .makeup_gain(Decibels(finite(effect.gain_makeup))),
                );
            }
            _ => {}
        }
    }
}

fn water_splash_gain(intensity: f32) -> f32 {
    (0.10 + finite(intensity).abs() * 0.014).clamp(0.10, 0.50)
}

fn ambient_sound() -> StaticSoundData {
    let mut noise = 0x41c6_ce57u32;
    let mut filtered = 0.0f32;
    let frames: Vec<_> = (0..SAMPLE_RATE * 4)
        .map(|sample| {
            noise = xorshift(noise);
            let white = (noise as f32 / u32::MAX as f32) * 2.0 - 1.0;
            filtered += (white - filtered) * 0.008;
            let time = sample as f32 / SAMPLE_RATE as f32;
            let mono = filtered * 0.65
                + (TAU * 46.0 * time).sin() * 0.18
                + (TAU * 73.0 * time).sin() * 0.08;
            Frame::from_mono(mono)
        })
        .collect();
    StaticSoundData {
        sample_rate: SAMPLE_RATE,
        frames: frames.into(),
        settings: StaticSoundSettings::new()
            .loop_region(..)
            .volume(Decibels::SILENCE),
        slice: None,
    }
}

fn sanitize_settings(mut settings: SoundServiceSettings) -> SoundServiceSettings {
    settings.doppler_scale = finite(settings.doppler_scale).max(0.0);
    settings.distance_factor = finite(settings.distance_factor).max(f32::EPSILON);
    settings.rolloff_scale = finite(settings.rolloff_scale).max(0.0);
    settings.ambient_reverb = settings.ambient_reverb.min(23);
    settings.master_volume = finite(settings.master_volume).clamp(0.0, 1.0);
    settings
}

fn reverb_parameters(preset: u8) -> (f64, f64, f32) {
    match preset {
        0 => (0.0, 1.0, 0.0),
        1 => (0.78, 0.42, 0.32),
        2 => (0.25, 0.9, 0.12),
        3 => (0.62, 0.55, 0.28),
        4 => (0.82, 0.25, 0.42),
        5 => (0.55, 0.65, 0.2),
        6 => (0.8, 0.32, 0.38),
        7 => (0.9, 0.25, 0.48),
        8 => (0.94, 0.18, 0.55),
        9 => (0.96, 0.15, 0.6),
        10 => (0.95, 0.22, 0.54),
        11 => (0.95, 0.3, 0.5),
        12 => (0.35, 0.85, 0.12),
        13 => (0.72, 0.5, 0.3),
        14 => (0.85, 0.35, 0.4),
        15 => (0.68, 0.55, 0.25),
        16 => (0.55, 0.72, 0.18),
        17 => (0.6, 0.65, 0.2),
        18 => (0.75, 0.6, 0.22),
        19 => (0.84, 0.42, 0.35),
        20 => (0.45, 0.8, 0.14),
        21 => (0.8, 0.45, 0.32),
        22 => (0.9, 0.4, 0.45),
        23 => (0.88, 0.72, 0.48),
        _ => (0.0, 1.0, 0.0),
    }
}

fn spatial_mix(
    listener: [f32; 3],
    right: [f32; 3],
    emitter: [f32; 3],
    rolloff_scale: f32,
) -> (f32, f32) {
    let delta = [
        emitter[0] - listener[0],
        emitter[1] - listener[1],
        emitter[2] - listener[2],
    ];
    let distance = dot(delta, delta).sqrt();
    let attenuation = (10.0 / distance.max(10.0))
        .powf(rolloff_scale.max(f32::EPSILON))
        .clamp(0.0, 1.0);
    let pan = dot(normalize(delta), right).clamp(-1.0, 1.0);
    (attenuation, pan)
}

fn spatial_sound_mix(
    listener: [f32; 3],
    right: [f32; 3],
    emitter: [f32; 3],
    min_distance: f32,
    max_distance: f32,
    rolloff_scale: f32,
    rolloff_mode: u8,
) -> (f32, f32) {
    let delta = [
        emitter[0] - listener[0],
        emitter[1] - listener[1],
        emitter[2] - listener[2],
    ];
    let distance = dot(delta, delta).sqrt();
    let far = max_distance.max(min_distance + f32::EPSILON);
    let attenuation = if distance <= min_distance {
        1.0
    } else if distance >= far {
        0.0
    } else {
        let t = ((distance - min_distance) / (far - min_distance)).clamp(0.0, 1.0);
        match rolloff_mode {
            1 => 1.0 - t,
            2 => (1.0 - t) * (1.0 - t),
            _ => (min_distance / distance.max(min_distance)).powf(rolloff_scale.max(f32::EPSILON)),
        }
    }
    .clamp(0.0, 1.0);
    let pan = dot(normalize(delta), right).clamp(-1.0, 1.0);
    (attenuation, pan)
}

fn doppler_rate(
    listener: [f32; 3],
    emitter: [f32; 3],
    emitter_velocity: [f32; 3],
    distance_factor: f32,
    doppler_scale: f32,
) -> f32 {
    if doppler_scale <= 0.0 {
        return 1.0;
    }
    let to_listener = normalize([
        listener[0] - emitter[0],
        listener[1] - emitter[1],
        listener[2] - emitter[2],
    ]);
    let source_speed = dot(emitter_velocity, to_listener) / distance_factor.max(f32::EPSILON);
    let speed_of_sound = 343.0;
    (speed_of_sound / (speed_of_sound - source_speed * doppler_scale).max(1.0)).clamp(0.5, 2.0)
}

fn sorted_enabled_effects(mut effects: Vec<SoundEffectSettings>) -> Vec<SoundEffectSettings> {
    effects.retain(|effect| effect.enabled);
    effects.sort_by_key(|effect| effect.priority);
    effects
}

fn effect_rate_multiplier(effects: &[SoundEffectSettings]) -> f32 {
    effects
        .iter()
        .filter(|effect| effect.kind == SoundEffectKind::PitchShift)
        .fold(1.0, |rate, effect| {
            rate * finite(effect.octave).clamp(0.01, 4.0)
        })
}

fn apply_sound_effects(data: &mut StaticSoundData, effects: &[SoundEffectSettings]) {
    if effects.is_empty() || data.frames.is_empty() {
        return;
    }
    let mut frames = data.frames.iter().copied().collect::<Vec<_>>();
    for effect in effects {
        match effect.kind {
            SoundEffectKind::Chorus | SoundEffectKind::Flange => {
                apply_modulated_delay(&mut frames, data.sample_rate, effect)
            }
            SoundEffectKind::Echo => apply_echo(&mut frames, data.sample_rate, effect),
            SoundEffectKind::Equalizer => apply_equalizer(&mut frames, data.sample_rate, effect),
            SoundEffectKind::PitchShift => {}
            SoundEffectKind::Tremolo => apply_tremolo(&mut frames, data.sample_rate, effect),
            SoundEffectKind::Distortion => apply_distortion(&mut frames, effect),
            SoundEffectKind::Compressor => apply_compressor(&mut frames, effect),
        }
    }
    data.frames = frames.into();
}

fn apply_modulated_delay(frames: &mut [Frame], sample_rate: u32, effect: &SoundEffectSettings) {
    let depth = finite(effect.depth).clamp(0.0, 1.0);
    let mix = finite(effect.mix).clamp(0.0, 1.0);
    if depth <= 0.0 || mix <= 0.0 {
        return;
    }
    let source = frames.to_vec();
    let base_delay = if effect.kind == SoundEffectKind::Flange {
        0.004
    } else {
        0.018
    };
    let sweep = if effect.kind == SoundEffectKind::Flange {
        0.003
    } else {
        0.012
    } * depth;
    let rate = finite(effect.rate).max(0.0);
    for (index, frame) in frames.iter_mut().enumerate() {
        let time = index as f32 / sample_rate.max(1) as f32;
        let delay = base_delay + sweep * (0.5 + 0.5 * (TAU * rate * time).sin());
        let delayed = delay_sample(&source, index, (delay * sample_rate as f32) as usize);
        *frame = mix_frames(*frame, delayed, mix);
    }
}

fn apply_echo(frames: &mut [Frame], sample_rate: u32, effect: &SoundEffectSettings) {
    let delay = (finite(effect.delay).clamp(0.0, 2.0) * sample_rate as f32) as usize;
    if delay == 0 {
        return;
    }
    let dry = db_to_linear(effect.dry_level);
    let wet = db_to_linear(effect.wet_level);
    let feedback = finite(effect.feedback).clamp(0.0, 0.98);
    let decay = finite(effect.decay).clamp(0.0, 1.0);
    for index in delay..frames.len() {
        let echo = frames[index - delay] * (wet * decay);
        frames[index] = frames[index] * dry + echo;
        frames[index - delay] += echo * feedback;
    }
}

fn apply_equalizer(frames: &mut [Frame], sample_rate: u32, effect: &SoundEffectSettings) {
    let low_gain = finite(effect.low_gain);
    let mid_gain = finite(effect.mid_gain);
    let high_gain = finite(effect.high_gain);
    if low_gain == 0.0 && mid_gain == 0.0 && high_gain == 0.0 {
        return;
    }
    let rate = sample_rate.max(1) as f32;
    let corner = |hz: f32, fallback: f32| {
        let hz = finite(hz);
        let hz = if hz > 0.0 { hz } else { fallback };
        hz.clamp(20.0, rate * 0.45)
    };

    let mut bands: Vec<Biquad> = Vec::with_capacity(3);
    if low_gain != 0.0 {
        bands.push(Biquad::low_shelf(
            rate,
            corner(effect.low_frequency, 400.0),
            low_gain,
        ));
    }
    if mid_gain != 0.0 {
        bands.push(Biquad::peaking(
            rate,
            corner(effect.mid_frequency, 1000.0),
            mid_gain,
        ));
    }
    if high_gain != 0.0 {
        bands.push(Biquad::high_shelf(
            rate,
            corner(effect.high_frequency, 4000.0),
            high_gain,
        ));
    }

    for band in &bands {
        let mut left = BiquadState::default();
        let mut right = BiquadState::default();
        for frame in frames.iter_mut() {
            frame.left = band.step(&mut left, frame.left);
            frame.right = band.step(&mut right, frame.right);
        }
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

#[derive(Clone, Copy, Default)]
struct BiquadState {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn normalized(b: [f32; 3], a: [f32; 3]) -> Self {
        let a0 = if a[0].abs() < f32::EPSILON { 1.0 } else { a[0] };
        Self {
            b0: b[0] / a0,
            b1: b[1] / a0,
            b2: b[2] / a0,
            a1: a[1] / a0,
            a2: a[2] / a0,
        }
    }

    fn low_shelf(sample_rate: f32, frequency: f32, gain_db: f32) -> Self {
        let amplitude = 10f32.powf(gain_db / 40.0);
        let omega = TAU * frequency / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / 2.0 * ((amplitude + 1.0 / amplitude) + 2.0).sqrt();
        let two_root_a_alpha = 2.0 * amplitude.sqrt() * alpha;
        let plus = amplitude + 1.0;
        let minus = amplitude - 1.0;
        Self::normalized(
            [
                amplitude * (plus - minus * cos + two_root_a_alpha),
                2.0 * amplitude * (minus - plus * cos),
                amplitude * (plus - minus * cos - two_root_a_alpha),
            ],
            [
                plus + minus * cos + two_root_a_alpha,
                -2.0 * (minus + plus * cos),
                plus + minus * cos - two_root_a_alpha,
            ],
        )
    }

    fn high_shelf(sample_rate: f32, frequency: f32, gain_db: f32) -> Self {
        let amplitude = 10f32.powf(gain_db / 40.0);
        let omega = TAU * frequency / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / 2.0 * ((amplitude + 1.0 / amplitude) + 2.0).sqrt();
        let two_root_a_alpha = 2.0 * amplitude.sqrt() * alpha;
        let plus = amplitude + 1.0;
        let minus = amplitude - 1.0;
        Self::normalized(
            [
                amplitude * (plus + minus * cos + two_root_a_alpha),
                -2.0 * amplitude * (minus + plus * cos),
                amplitude * (plus + minus * cos - two_root_a_alpha),
            ],
            [
                plus - minus * cos + two_root_a_alpha,
                2.0 * (minus - plus * cos),
                plus - minus * cos - two_root_a_alpha,
            ],
        )
    }

    fn peaking(sample_rate: f32, frequency: f32, gain_db: f32) -> Self {
        let amplitude = 10f32.powf(gain_db / 40.0);
        let omega = TAU * frequency / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / 2.0;
        Self::normalized(
            [1.0 + alpha * amplitude, -2.0 * cos, 1.0 - alpha * amplitude],
            [1.0 + alpha / amplitude, -2.0 * cos, 1.0 - alpha / amplitude],
        )
    }

    fn step(&self, state: &mut BiquadState, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * state.x1 + self.b2 * state.x2
            - self.a1 * state.y1
            - self.a2 * state.y2;
        state.x2 = state.x1;
        state.x1 = x;
        state.y2 = state.y1;
        state.y1 = y;
        y
    }
}

fn apply_tremolo(frames: &mut [Frame], sample_rate: u32, effect: &SoundEffectSettings) {
    let depth = finite(effect.depth).clamp(0.0, 1.0);
    let frequency = finite(effect.frequency).max(0.0);
    if depth <= 0.0 || frequency <= 0.0 {
        return;
    }
    let duty = finite(effect.duty).clamp(0.0, 1.0);
    for (index, frame) in frames.iter_mut().enumerate() {
        let phase = (index as f32 * frequency / sample_rate.max(1) as f32).fract();
        let lfo = if phase < duty { 1.0 } else { 0.0 };
        let smooth = 0.5 + 0.5 * (TAU * frequency * index as f32 / sample_rate.max(1) as f32).sin();
        let modulation = (lfo * 0.65 + smooth * 0.35).clamp(0.0, 1.0);
        *frame *= 1.0 - depth * modulation;
    }
}

fn apply_distortion(frames: &mut [Frame], effect: &SoundEffectSettings) {
    let drive = finite(effect.drive).clamp(0.0, 1.0);
    let tone = finite(effect.tone).clamp(0.0, 1.0);
    let mix = finite(effect.mix).clamp(0.0, 1.0);
    if drive <= 0.0 || mix <= 0.0 {
        return;
    }
    let pre_gain = 1.0 + drive * 24.0;
    let mut low = Frame::ZERO;
    let alpha = 0.05 + tone * 0.45;
    for frame in frames {
        let shaped = Frame::new(
            (frame.left * pre_gain).tanh(),
            (frame.right * pre_gain).tanh(),
        );
        low += (shaped - low) * alpha;
        *frame = mix_frames(*frame, low, mix);
    }
}

fn apply_compressor(frames: &mut [Frame], effect: &SoundEffectSettings) {
    let threshold = finite(effect.threshold);
    let ratio = finite(effect.ratio).max(1.0);
    let makeup = db_to_linear(effect.gain_makeup);
    let attack = finite(effect.attack).clamp(0.001, 1.0);
    let release = finite(effect.release).clamp(0.001, 2.0);
    let attack_alpha = attack / (attack + 0.01);
    let release_alpha = 0.01 / (release + 0.01);
    let mut gain = 1.0;
    for frame in frames {
        let peak = frame.left.abs().max(frame.right.abs()).max(1.0e-6);
        let level_db = 20.0 * peak.log10();
        let target = if level_db > threshold {
            let compressed = threshold + (level_db - threshold) / ratio;
            db_to_linear(compressed - level_db)
        } else {
            1.0
        };
        let alpha = if target < gain {
            attack_alpha
        } else {
            release_alpha
        };
        gain += (target - gain) * alpha;
        *frame *= gain * makeup;
    }
}

fn delay_sample(frames: &[Frame], index: usize, delay: usize) -> Frame {
    index
        .checked_sub(delay)
        .and_then(|delayed| frames.get(delayed))
        .copied()
        .unwrap_or(Frame::ZERO)
}

fn mix_frames(dry: Frame, wet: Frame, mix: f32) -> Frame {
    dry * (1.0 - mix) + wet * mix
}

fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(finite(db) / 20.0)
}

fn linear_to_decibels(value: f32) -> Decibels {
    if value <= 0.001 {
        Decibels::SILENCE
    } else {
        Decibels(20.0 * value.log10())
    }
}

fn xorshift(mut value: u32) -> u32 {
    value ^= value << 13;
    value ^= value >> 17;
    value ^ (value << 5)
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn finite_vector(vector: [f32; 3]) -> [f32; 3] {
    [finite(vector[0]), finite(vector[1]), finite(vector[2])]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(vector: [f32; 3]) -> [f32; 3] {
    let length = dot(vector, vector).sqrt();
    if length > 1.0e-6 {
        [vector[0] / length, vector[1] / length, vector[2] / length]
    } else {
        [1.0, 0.0, 0.0]
    }
}

#[cfg(test)]
mod tests;
