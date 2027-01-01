use crate::instance::{ComponentClass, InstanceComponent, InstanceId, SoundComponent};
use crate::world::model::{EventLog, World};

#[derive(Clone, Debug, PartialEq)]
pub enum SoundProperty {
    Asset(String),
    Volume(f32),
    PlaybackSpeed(f32),
    PlaybackPosition(f32),
    Looped(bool),
    RolloffMinDistance(f32),
    RolloffMaxDistance(f32),
    SoundGroup(Option<InstanceId>),
    RollOffMode(u8),
    PlayOnRemove(bool),
}

impl SoundProperty {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Asset(_) => "Asset",
            Self::Volume(_) => "Volume",
            Self::PlaybackSpeed(_) => "PlaybackSpeed",
            Self::PlaybackPosition(_) => "PlaybackPosition",
            Self::Looped(_) => "Looped",
            Self::RolloffMinDistance(_) => "RolloffMinDistance",
            Self::RolloffMaxDistance(_) => "RolloffMaxDistance",
            Self::SoundGroup(_) => "SoundGroup",
            Self::RollOffMode(_) => "RollOffMode",
            Self::PlayOnRemove(_) => "PlayOnRemove",
        }
    }

    pub fn apply(self, sound: &mut SoundComponent) -> Result<(), SoundEditError> {
        let finite = |value: f32| {
            if value.is_finite() {
                Ok(value)
            } else {
                Err(SoundEditError::NotFinite)
            }
        };
        match self {
            Self::Asset(asset) => {
                sound.sound_id = asset;
                sound.sound_length = 0.0;
            }
            Self::Volume(value) => sound.volume = finite(value)?.clamp(0.0, 10.0),
            Self::PlaybackSpeed(value) => sound.pitch = finite(value)?.max(0.0),
            Self::PlaybackPosition(value) => sound.time_position = finite(value)?.max(0.0),
            Self::Looped(looped) => sound.looped = looped,
            Self::RolloffMinDistance(value) => {
                sound.min_distance = finite(value)?.max(0.0);
                sound.max_distance = sound.max_distance.max(sound.min_distance);
            }
            Self::RolloffMaxDistance(value) => {
                sound.max_distance = finite(value)?.max(sound.min_distance);
            }
            Self::SoundGroup(group) => sound.sound_group = group,
            Self::RollOffMode(mode) => sound.rolloff_mode = mode.min(2),
            Self::PlayOnRemove(play) => sound.play_on_remove = play,
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEditError {
    NotASound,
    NotFinite,
}

impl std::fmt::Display for SoundEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotASound => "the instance is not a live Sound",
            Self::NotFinite => "the value must be finite",
        })
    }
}

impl std::error::Error for SoundEditError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEventKind {
    Played,
    Paused,
    Stopped,
    Ended,
    DidLoop { loops: u32 },
}

impl SoundEventKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Played => "Played",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
            Self::Ended => "Ended",
            Self::DidLoop { .. } => "DidLoop",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundEvent {
    pub sound: InstanceId,
    pub kind: SoundEventKind,
    pub asset: std::sync::Arc<str>,
}

impl World {
    fn record_sound(&mut self, id: InstanceId, kind: SoundEventKind, asset: std::sync::Arc<str>) {
        self.sound_events.push(SoundEvent {
            sound: id,
            kind,
            asset,
        });
    }

    fn sound_mut(&mut self, id: InstanceId) -> Result<&mut SoundComponent, SoundEditError> {
        match self.node_mut(id).map(|node| &mut node.component) {
            Some(InstanceComponent::Sound(sound)) => Ok(sound),
            _ => Err(SoundEditError::NotASound),
        }
    }

    pub fn set_sound(
        &mut self,
        id: InstanceId,
        property: SoundProperty,
    ) -> Result<(), SoundEditError> {
        let name = property.name();
        property.apply(self.sound_mut(id)?)?;
        self.instances_mut().notify_changed(id, name);
        Ok(())
    }

    pub fn set_sound_pcm(
        &mut self,
        id: InstanceId,
        pcm: Option<std::sync::Arc<crate::audio::PcmSamples>>,
    ) -> Result<(), SoundEditError> {
        let sound = self.sound_mut(id)?;
        sound.sound_length = pcm.as_ref().map_or(0.0, |pcm| pcm.duration() as f32);
        sound.pcm = pcm;
        sound.stream = None;
        Ok(())
    }

    pub fn stream_sound(
        &mut self,
        id: InstanceId,
        sample_rate: u32,
        channels: u8,
    ) -> Result<std::sync::Arc<crate::audio::AudioStream>, SoundEditError> {
        let sound = self.sound_mut(id)?;
        let stream = crate::audio::AudioStream::new(sample_rate, channels);
        sound.pcm = None;
        sound.stream = Some(crate::audio::StreamRef(std::sync::Arc::clone(&stream)));
        sound.sound_length = 0.0;
        Ok(stream)
    }

    pub fn play_sound(&mut self, id: InstanceId) -> Result<(), SoundEditError> {
        let sound = self.sound_mut(id)?;
        sound.is_playing = true;
        sound.time_position = 0.0;
        sound.play_at = None;
        sound.loops = 0;
        sound.play_count = sound.play_count.saturating_add(1);
        sound.playback_generation = sound.playback_generation.wrapping_add(1);
        let asset = sound.asset_shared();
        self.instances_mut().notify_changed(id, "Playing");
        self.record_sound(id, SoundEventKind::Played, asset);
        Ok(())
    }

    pub fn stop_sound(&mut self, id: InstanceId) -> Result<(), SoundEditError> {
        let sound = self.sound_mut(id)?;
        sound.is_playing = false;
        sound.time_position = 0.0;
        sound.stop_generation = sound.stop_generation.wrapping_add(1);
        let asset = sound.asset_shared();
        self.instances_mut().notify_changed(id, "Playing");
        self.record_sound(id, SoundEventKind::Stopped, asset);
        Ok(())
    }

    pub fn pause_sound(&mut self, id: InstanceId) -> Result<(), SoundEditError> {
        let sound = self.sound_mut(id)?;
        sound.is_playing = false;
        sound.pause_generation = sound.pause_generation.wrapping_add(1);
        let asset = sound.asset_shared();
        self.instances_mut().notify_changed(id, "Playing");
        self.record_sound(id, SoundEventKind::Paused, asset);
        Ok(())
    }

    pub fn resume_sound(&mut self, id: InstanceId) -> Result<(), SoundEditError> {
        let sound = self.sound_mut(id)?;
        sound.is_playing = true;
        sound.playback_generation = sound.playback_generation.wrapping_add(1);
        let asset = sound.asset_shared();
        self.instances_mut().notify_changed(id, "Playing");
        self.record_sound(id, SoundEventKind::Played, asset);
        Ok(())
    }

    pub fn play_sound_at(&mut self, id: InstanceId, audio_time: f64) -> Result<(), SoundEditError> {
        if !audio_time.is_finite() {
            return Err(SoundEditError::NotFinite);
        }
        let sound = self.sound_mut(id)?;
        sound.is_playing = true;
        sound.time_position = 0.0;
        sound.loops = 0;
        sound.play_at = Some(audio_time);
        sound.play_count = sound.play_count.saturating_add(1);
        sound.playback_generation = sound.playback_generation.wrapping_add(1);
        self.instances_mut().notify_changed(id, "Playing");
        Ok(())
    }

    pub fn sound_events(&self) -> &EventLog<SoundEvent> {
        &self.sound_events
    }

    pub fn step_sounds(&mut self, dt: f32) {
        let ids = self
            .instances()
            .component_ids(ComponentClass::Sound)
            .to_vec();
        let mut finished = Vec::new();
        for id in ids {
            let Some(InstanceComponent::Sound(sound)) =
                self.node_mut(id).map(|node| &mut node.component)
            else {
                continue;
            };
            if !sound.is_playing || sound.sound_length <= 0.0 {
                continue;
            }
            sound.time_position += dt.max(0.0) * sound.pitch.max(0.0);
            if sound.time_position < sound.sound_length {
                continue;
            }
            let asset = sound.asset_shared();
            let kind = if sound.looped {
                sound.time_position %= sound.sound_length.max(f32::EPSILON);
                sound.loops = sound.loops.saturating_add(1);
                SoundEventKind::DidLoop { loops: sound.loops }
            } else {
                sound.time_position = sound.sound_length;
                sound.is_playing = false;
                sound.stop_generation = sound.stop_generation.wrapping_add(1);
                if sound.transient {
                    finished.push(id);
                }
                SoundEventKind::Ended
            };
            self.record_sound(id, kind, asset);
        }
        for id in finished {
            let _ = self.instances_mut().destroy(id);
        }
    }
}
