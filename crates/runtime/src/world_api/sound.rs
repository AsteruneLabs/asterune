use super::{Handle, Sound, WorldEdit, WorldError, WorldRead};
use crate::instance::{InstanceComponent, InstanceId, SoundComponent};
use crate::world::{SoundEditError, SoundEvent, SoundEventKind, SoundProperty, World};

#[derive(Clone, Copy)]
pub struct SoundRef<'w> {
    sound: &'w SoundComponent,
}

impl<'w> SoundRef<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        sound_ref(world, id)
    }

    pub fn asset(&self) -> &str {
        &self.sound.sound_id
    }

    pub fn asset_id(&self) -> String {
        self.sound.sound_id.clone()
    }

    pub fn volume(&self) -> f32 {
        self.sound.volume
    }

    pub fn playback_speed(&self) -> f32 {
        self.sound.pitch
    }

    pub fn playback_position(&self) -> f32 {
        self.sound.time_position
    }

    pub fn rolloff_min_distance(&self) -> f32 {
        self.sound.min_distance
    }

    pub fn rolloff_max_distance(&self) -> f32 {
        self.sound.max_distance
    }

    pub fn looped(&self) -> bool {
        self.sound.looped
    }

    pub fn is_playing(&self) -> bool {
        self.sound.is_playing
    }

    pub fn play_count(&self) -> u32 {
        self.sound.play_count
    }
}

pub struct SoundMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

fn sound_error(id: InstanceId) -> impl Fn(SoundEditError) -> WorldError {
    move |error| match error {
        SoundEditError::NotASound => WorldError::Gone { class: "Sound", id },
        SoundEditError::NotFinite => WorldError::Invalid {
            property: "Sound",
            reason: "must be finite".into(),
        },
    }
}

impl<'w> SoundMut<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    #[inline]
    fn set(&mut self, property: SoundProperty) -> Result<(), WorldError> {
        self.world
            .set_sound(self.id, property)
            .map_err(sound_error(self.id))
    }

    pub fn get(&self) -> SoundRef<'_> {
        match &self
            .world
            .node(self.id)
            .expect("a SoundMut's sound is alive")
            .component
        {
            InstanceComponent::Sound(sound) => SoundRef { sound },
            _ => unreachable!("a SoundMut is only made for a Sound"),
        }
    }

    pub fn set_rolloff(&mut self, min: f32, max: f32) -> Result<(), WorldError> {
        self.set_rolloff_min_distance(min)?;
        self.set_rolloff_max_distance(max)
    }

    pub fn set_sound_group(
        &mut self,
        group: Option<Handle<super::SoundGroup>>,
    ) -> Result<(), WorldError> {
        let group = group
            .map(|group| super::handle::resolve(self.world, group))
            .transpose()?;
        self.set(SoundProperty::SoundGroup(group))
    }
}

#[asterune_macros::api(class = "Sound", family = "sound.playback", read = SoundRef)]
impl SoundMut<'_> {
    /// What it plays (an asset ID).
    #[api(
        property = "Asset", get = asset_id, ty = "Content", replicate, changed,
        reflect = property("Asset", Variant::ContentId(String::new()))
    )]
    #[inline]
    pub fn set_asset(&mut self, asset: String) -> Result<(), WorldError> {
        self.set(SoundProperty::Asset(asset))
    }

    /// How loud it plays (0 to 10).
    #[api(
        property = "Volume", get = volume, replicate, changed,
        reflect = property("Volume", Variant::Float(0.5))
    )]
    #[inline]
    pub fn set_volume(&mut self, volume: f32) -> Result<(), WorldError> {
        self.set(SoundProperty::Volume(volume))
    }

    /// How fast it plays, and so its pitch (1 as recorded).
    #[api(
        property = "PlaybackSpeed", get = playback_speed, replicate, changed,
        reflect = property("PlaybackSpeed", Variant::Float(1.0))
    )]
    #[inline]
    pub fn set_playback_speed(&mut self, speed: f32) -> Result<(), WorldError> {
        self.set(SoundProperty::PlaybackSpeed(speed))
    }

    /// Whether it starts again when it ends.
    #[api(
        property = "Looped", get = looped, replicate, changed,
        reflect = property("Looped", Variant::Bool(false))
    )]
    #[inline]
    pub fn set_looped(&mut self, looped: bool) -> Result<(), WorldError> {
        self.set(SoundProperty::Looped(looped))
    }
}

#[asterune_macros::api(class = "Sound", family = "sound.spatial", read = SoundRef)]
impl SoundMut<'_> {
    /// Seconds into it.
    #[api(
        property = "PlaybackPosition", get = playback_position, replicate, changed,
        reflect = property("PlaybackPosition", Variant::Float(0.0))
    )]
    pub fn set_playback_position(&mut self, seconds: f32) -> Result<(), WorldError> {
        self.set(SoundProperty::PlaybackPosition(seconds))
    }

    /// Full volume within this many metres (at least 0; the max follows a
    /// larger min).
    #[api(
        property = "RolloffMinDistance", get = rolloff_min_distance, replicate, changed,
        reflect = property("RolloffMinDistance", Variant::Float(3.0))
    )]
    pub fn set_rolloff_min_distance(&mut self, metres: f32) -> Result<(), WorldError> {
        self.set(SoundProperty::RolloffMinDistance(metres))
    }

    /// Silent past this many metres (at least the min).
    #[api(
        property = "RolloffMaxDistance", get = rolloff_max_distance, replicate, changed,
        reflect = property("RolloffMaxDistance", Variant::Float(28.0))
    )]
    pub fn set_rolloff_max_distance(&mut self, metres: f32) -> Result<(), WorldError> {
        self.set(SoundProperty::RolloffMaxDistance(metres))
    }
}

#[asterune_macros::api(class = "Sound", family = "sound.control", read = SoundRef)]
impl SoundMut<'_> {
    /// Plays it from the start (heard as `Played`).
    #[api(
        method = "Play", returns = "", parallel = "SerialOnly",
        reflect = method("Play")
    )]
    pub fn play(&mut self) -> Result<(), WorldError> {
        self.world.play_sound(self.id).map_err(sound_error(self.id))
    }

    /// Pauses it where it is (heard as `Paused`).
    #[api(
        method = "Pause", returns = "", parallel = "SerialOnly",
        reflect = method("Pause")
    )]
    pub fn pause(&mut self) -> Result<(), WorldError> {
        self.world
            .pause_sound(self.id)
            .map_err(sound_error(self.id))
    }

    /// Stops it and rewinds it (heard as `Stopped`).
    #[api(
        method = "Stop", returns = "", parallel = "SerialOnly",
        reflect = method("Stop")
    )]
    pub fn stop(&mut self) -> Result<(), WorldError> {
        self.world.stop_sound(self.id).map_err(sound_error(self.id))
    }

    /// Plays it on from where it paused (heard as `Played`).
    #[api(
        method = "Resume", returns = "", parallel = "SerialOnly",
        reflect = method("Resume")
    )]
    pub fn resume(&mut self) -> Result<(), WorldError> {
        self.world
            .resume_sound(self.id)
            .map_err(sound_error(self.id))
    }

    /// Plays it from the start when the audio clock (`Audio:
    /// GetAudioTime`) reaches `audio_time` seconds, sample-exact.
    #[api(
        method = "PlayAt", args = "audioTime", returns = "", parallel = "SerialOnly",
        reflect = method("PlayAt")
    )]
    pub fn play_at(&mut self, audio_time: f64) -> Result<(), WorldError> {
        self.world
            .play_sound_at(self.id, audio_time)
            .map_err(sound_error(self.id))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PcmSamplesIn(pub Vec<f32>);

fn pcm_format(
    member: &'static str,
    sample_rate: Option<f64>,
    channels: Option<u32>,
) -> Result<(u32, u8), WorldError> {
    let sample_rate = sample_rate.unwrap_or(48_000.0);
    if !(8_000.0..=192_000.0).contains(&sample_rate) {
        return Err(WorldError::Invalid {
            property: member,
            reason: "takes a sample rate of 8000 to 192000".into(),
        });
    }
    let channels = channels.unwrap_or(1);
    if !(1..=2).contains(&channels) {
        return Err(WorldError::Invalid {
            property: member,
            reason: "takes 1 or 2 channels".into(),
        });
    }
    Ok((sample_rate as u32, channels as u8))
}

#[asterune_macros::api(class = "Sound", family = "sound.pcm", read = SoundRef)]
impl SoundMut<'_> {
    /// Plays `samples` (none: its `Asset` again) at `sampleRate` (48000
    /// when none) in `channels` (1 or 2, interleaved; 1 when none).
    /// Samples beyond -1..1 are clamped, ones not finite are silence.
    #[api(
        method = "SetPcm", args = "samples, sampleRate, channels",
        arg_types = "(buffer | { number })?, number?, number?", returns = "",
        parallel = "SerialOnly", reflect = method("SetPcm")
    )]
    pub fn set_pcm(
        &mut self,
        samples: Option<crate::world_api::PcmSamplesIn>,
        sample_rate: Option<f64>,
        channels: Option<u32>,
    ) -> Result<(), WorldError> {
        let pcm = match samples {
            None => None,
            Some(PcmSamplesIn(samples)) => {
                if samples.len() > crate::audio::MAX_PCM_SAMPLES {
                    return Err(WorldError::Invalid {
                        property: "SetPcm",
                        reason: format!("takes at most {} samples", crate::audio::MAX_PCM_SAMPLES),
                    });
                }
                let (sample_rate, channels) = pcm_format("SetPcm", sample_rate, channels)?;
                let samples: Vec<f32> = samples
                    .into_iter()
                    .map(|sample| {
                        if sample.is_finite() {
                            sample.clamp(-1.0, 1.0)
                        } else {
                            0.0
                        }
                    })
                    .collect();
                Some(std::sync::Arc::new(crate::audio::PcmSamples {
                    sample_rate,
                    channels,
                    samples: samples.into(),
                }))
            }
        };
        self.world
            .set_sound_pcm(self.id, pcm)
            .map_err(sound_error(self.id))
    }

    /// A stream it plays from now on: push samples into it while it plays.
    #[api(
        method = "CreateStream", args = "sampleRate, channels", arg_types = "number?, number?",
        returns = "AudioStream", parallel = "SerialOnly", reflect = method("CreateStream")
    )]
    pub fn create_stream(
        &mut self,
        sample_rate: Option<f64>,
        channels: Option<u32>,
    ) -> Result<std::sync::Arc<crate::audio::AudioStream>, WorldError> {
        let (sample_rate, channels) = pcm_format("CreateStream", sample_rate, channels)?;
        self.world
            .stream_sound(self.id, sample_rate, channels)
            .map_err(sound_error(self.id))
    }
}

impl SoundRef<'_> {
    pub fn roll_off_mode(&self) -> crate::world_api::RollOffMode {
        use super::EngineEnum;
        crate::world_api::RollOffMode::from_value(u32::from(self.sound.rolloff_mode))
            .unwrap_or(crate::world_api::RollOffMode::Inverse)
    }
    pub fn sound_group_id(&self) -> Option<InstanceId> {
        self.sound.sound_group
    }
    pub fn play_on_remove(&self) -> bool {
        self.sound.play_on_remove
    }
}

#[asterune_macros::api(class = "Sound", family = "sound.routing", read = SoundRouteRef)]
impl SoundMut<'_> {
    /// How it fades with distance.
    #[api(
        property = "RollOffMode", get = roll_off_mode, ty = "Enum.RollOffMode", replicate, changed,
        reflect = property("RollOffMode", Variant::Enum(EnumValue { enum_name: "RollOffMode", value: 0 }))
    )]
    pub fn set_roll_off_mode(
        &mut self,
        mode: crate::world_api::RollOffMode,
    ) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.set(SoundProperty::RollOffMode(mode.value() as u8))
    }

    /// The SoundGroup it mixes through: a SoundGroup or nil.
    #[api(
        property = "SoundGroup", get = sound_group, replicate, changed,
        reflect = property("SoundGroup", Variant::Instance(None))
    )]
    pub fn set_sound_group_property(
        &mut self,
        group: Option<crate::world_api::Handle<crate::world_api::SoundGroup>>,
    ) -> Result<(), WorldError> {
        if let Some(group) = group {
            let id = super::handle::resolve(self.world, group)?;
            if self.world.node(id).map(|node| node.class)
                != Some(crate::instance::ClassId::SoundGroup)
            {
                return Err(WorldError::Invalid {
                    property: "SoundGroup",
                    reason: "must be a SoundGroup or nil".into(),
                });
            }
        }
        self.set_sound_group(group)
    }

    /// Whether it plays once more when it is destroyed.
    #[api(property = "PlayOnRemove", get = play_on_remove, replicate, changed)]
    pub fn set_play_on_remove(&mut self, play: bool) -> Result<(), WorldError> {
        self.set(SoundProperty::PlayOnRemove(play))
    }
}

#[derive(Clone, Copy)]
pub struct SoundRouteRef<'w> {
    sound: SoundRef<'w>,
    scene: super::SceneId,
}

impl<'w> SoundRouteRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        Ok(Self {
            sound: SoundRef::of(world, id)?,
            scene: world.scene_id(),
        })
    }

    pub fn roll_off_mode(&self) -> crate::world_api::RollOffMode {
        self.sound.roll_off_mode()
    }
    pub fn sound_group(&self) -> Option<Handle<super::SoundGroup>> {
        self.sound
            .sound_group_id()
            .map(|id| Handle::new(self.scene, id))
    }
    pub fn play_on_remove(&self) -> bool {
        self.sound.play_on_remove()
    }
}

#[asterune_macros::api(class = "Sound", family = "sound.state", read = SoundRef)]
impl SoundRef<'_> {
    /// How long it is, in seconds (0 until its asset has loaded).
    #[api(
        property = "Duration", read_only,
        reflect = property("Duration", Variant::Float(0.0)).read_only()
    )]
    pub fn duration(&self) -> f32 {
        self.sound.sound_length
    }

    /// Whether it is playing now (`Play`, `Pause`, `Stop` and `Resume`
    /// change it).
    #[api(
        property = "Playing", read_only,
        reflect = property("Playing", Variant::Bool(false)).read_only()
    )]
    pub fn playing(&self) -> bool {
        self.sound.is_playing
    }
}

#[asterune_macros::api(class = "Sound", family = "sound.signals", read = SoundRef)]
impl SoundRef<'_> {
    /// Fires when it starts playing (`Play`, `Resume`).
    #[api(event = "Played", args = "soundId", reflect = event("Played"))]
    pub fn played(event: &SoundEvent) -> Option<(String,)> {
        matches!(event.kind, SoundEventKind::Played).then(|| (event.asset.to_string(),))
    }

    /// Fires when it is paused.
    #[api(event = "Paused", args = "soundId", reflect = event("Paused"))]
    pub fn paused(event: &SoundEvent) -> Option<(String,)> {
        matches!(event.kind, SoundEventKind::Paused).then(|| (event.asset.to_string(),))
    }

    /// Fires when it is stopped.
    #[api(event = "Stopped", args = "soundId", reflect = event("Stopped"))]
    pub fn stopped(event: &SoundEvent) -> Option<(String,)> {
        matches!(event.kind, SoundEventKind::Stopped).then(|| (event.asset.to_string(),))
    }

    /// Fires when it plays to its end without looping.
    #[api(event = "Ended", args = "soundId", reflect = event("Ended"))]
    pub fn ended(event: &SoundEvent) -> Option<(String,)> {
        matches!(event.kind, SoundEventKind::Ended).then(|| (event.asset.to_string(),))
    }

    /// Fires each time a looped sound comes round, with how many times it
    /// has since it was played.
    #[api(
        event = "DidLoop", args = "soundId, numOfTimesLooped",
        arg_types = "string, number", reflect = event("DidLoop")
    )]
    pub fn did_loop(event: &SoundEvent) -> Option<(String, u32)> {
        match event.kind {
            SoundEventKind::DidLoop { loops } => Some((event.asset.to_string(), loops)),
            _ => None,
        }
    }
}

fn sound_ref(world: &World, id: InstanceId) -> Result<SoundRef<'_>, WorldError> {
    match world.node(id).map(|node| &node.component) {
        Some(InstanceComponent::Sound(sound)) => Ok(SoundRef { sound }),
        _ => Err(WorldError::Gone { class: "Sound", id }),
    }
}

impl WorldRead<'_> {
    pub fn sound(&self, handle: Handle<Sound>) -> Result<SoundRef<'_>, WorldError> {
        let id = self.resolve(handle)?;
        sound_ref(self.world, id)
    }

    pub fn sound_events_since(&self, cursor: u64) -> (Vec<SoundEvent>, u64) {
        let log = self.world.sound_events();
        (log.since(cursor).cloned().collect(), log.end())
    }
}

impl WorldEdit<'_> {
    pub fn sound(&self, handle: Handle<Sound>) -> Result<SoundRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        sound_ref(self.world, id)
    }

    pub fn sound_mut(&mut self, handle: Handle<Sound>) -> Result<SoundMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        sound_ref(self.world, id)?;
        Ok(SoundMut {
            world: self.world,
            id,
        })
    }
}
