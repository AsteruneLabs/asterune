use glam::Vec2;

use super::finite;
use super::math::Color;
use super::{EngineEnum, Handle, WorldError};
use crate::gui::VideoProperties;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::video::VideoEvent;
use crate::world::World;
use crate::world::content::AssetStatus;

super::engine_enum::engine_enum! {
    RollOffMode = "RollOffMode", crate::enums::ROLL_OFF_MODES {
        Inverse = 0,
        Linear = 1,
        LinearSquare = 2,
    }
}

super::engine_enum::engine_enum! {
    ScaleType = "ScaleType", crate::enums::SCALE_TYPES {
        Stretch = 0,
        Slice = 1,
        Tile = 2,
        Fit = 3,
        Crop = 4,
    }
}

super::engine_enum::engine_enum! {
    ResamplerMode = "ResamplerMode", crate::enums::RESAMPLER_MODES {
        Default = 0,
        Pixelated = 1,
    }
}

impl EngineEnum for AssetStatus {
    const ENUM: &'static str = "AssetStatus";

    fn items() -> &'static [(&'static str, u32)] {
        crate::enums::ASSET_STATUSES
    }

    fn from_value(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::Loading,
            2 => Self::Loaded,
            3 => Self::Failed,
            _ => return None,
        })
    }

    fn value(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Loading => 1,
            Self::Loaded => 2,
            Self::Failed => 3,
        }
    }
}

#[derive(Clone, Copy)]
pub struct VideoFrameRef<'w> {
    video: &'w VideoProperties,
    world: &'w World,
}

impl<'w> VideoFrameRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        let node = world.node(id).ok_or(WorldError::Gone {
            class: "VideoFrame",
            id,
        })?;
        match (&node.component, node.class) {
            (InstanceComponent::GuiObject(gui), ClassId::VideoFrame) => gui
                .video
                .as_deref()
                .map(|video| Self { video, world })
                .ok_or(WorldError::Gone {
                    class: "VideoFrame",
                    id,
                }),
            (_, class) => Err(WorldError::WrongClass {
                expected: "VideoFrame",
                found: class.name(),
                id,
            }),
        }
    }

    pub fn asset(&self) -> String {
        self.video.asset.clone()
    }
    pub fn autoplay(&self) -> bool {
        self.video.autoplay
    }
    pub fn looped(&self) -> bool {
        self.video.looped
    }
    pub fn volume(&self) -> f32 {
        self.video.volume
    }
    pub fn playback_speed(&self) -> f32 {
        self.video.speed
    }
    pub fn playback_position(&self) -> f64 {
        self.video.position
    }
    pub fn roll_off_mode(&self) -> RollOffMode {
        RollOffMode::from_value(u32::from(self.video.rolloff_mode)).unwrap_or(RollOffMode::Inverse)
    }
    pub fn rolloff_min_distance(&self) -> f32 {
        self.video.rolloff_min_distance
    }
    pub fn rolloff_max_distance(&self) -> f32 {
        self.video.rolloff_max_distance
    }
    pub fn sound_group(&self) -> Option<Handle<super::SoundGroup>> {
        self.video
            .sound_group
            .map(|id| Handle::new(self.world.scene_id(), id))
    }
    pub fn video_color(&self) -> Color {
        Color::from_array(self.video.color)
    }
    pub fn video_transparency(&self) -> f32 {
        self.video.transparency
    }
    pub fn scale_type(&self) -> ScaleType {
        ScaleType::from_value(self.video.scale_type).unwrap_or(ScaleType::Stretch)
    }
    pub fn resample_mode(&self) -> ResamplerMode {
        ResamplerMode::from_value(u32::from(self.video.resample_mode))
            .unwrap_or(ResamplerMode::Default)
    }
}

pub struct VideoFrameMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> VideoFrameMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn playback(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut VideoProperties),
    ) -> Result<(), WorldError> {
        VideoFrameRef::of(self.world, self.id)?;
        let id = self.id;
        self.world.instances_mut().edit_video(id, change);
        self.world.instances_mut().notify_changed(id, member);
        Ok(())
    }

    fn paint(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut VideoProperties),
    ) -> Result<(), WorldError> {
        VideoFrameRef::of(self.world, self.id)?;
        let id = self.id;
        self.world
            .instances_mut()
            .edit_gui(id, |gui| gui.video.as_deref_mut().map(change));
        self.world.instances_mut().notify_changed(id, member);
        Ok(())
    }
}

#[asterune_macros::api(class = "VideoFrame", family = "video_frame.playback", read = VideoFrameRef)]
impl VideoFrameMut<'_> {
    /// The video file it plays (an asset ID).
    #[api(
        property = "Asset", get = asset, ty = "Content", replicate, changed,
        reflect = property("Asset", Variant::ContentId(String::new()))
    )]
    pub fn set_asset(&mut self, asset: String) -> Result<(), WorldError> {
        self.playback("Asset", |video| {
            video.asset = asset;
            video.laps = 0;
        })
    }

    /// Whether it plays from the start once the game runs.
    #[api(
        property = "Autoplay", get = autoplay, replicate, changed,
        reflect = property("Autoplay", Variant::Bool(crate::gui::VideoProperties::default().autoplay))
    )]
    pub fn set_autoplay(&mut self, autoplay: bool) -> Result<(), WorldError> {
        self.playback("Autoplay", |video| video.autoplay = autoplay)
    }

    /// Whether it starts again when it ends.
    #[api(
        property = "Looped", get = looped, replicate, changed,
        reflect = property("Looped", Variant::Bool(crate::gui::VideoProperties::default().looped))
    )]
    pub fn set_looped(&mut self, looped: bool) -> Result<(), WorldError> {
        self.playback("Looped", |video| video.looped = looped)
    }

    /// How loud its sound is (0 to 10).
    #[api(
        property = "Volume", get = volume, replicate, changed,
        reflect = property("Volume", Variant::Float(f64::from(crate::gui::VideoProperties::default().volume)))
    )]
    pub fn set_volume(&mut self, volume: f64) -> Result<(), WorldError> {
        let volume = finite("Volume", volume)?.clamp(0.0, 10.0) as f32;
        self.playback("Volume", |video| video.volume = volume)
    }

    /// How fast it plays (0 to 8; 1: as made).
    #[api(
        property = "PlaybackSpeed", get = playback_speed, replicate, changed,
        reflect = property("PlaybackSpeed", Variant::Float(f64::from(crate::gui::VideoProperties::default().speed)))
    )]
    pub fn set_playback_speed(&mut self, speed: f64) -> Result<(), WorldError> {
        let speed = finite("PlaybackSpeed", speed)?.clamp(0.0, 8.0) as f32;
        self.playback("PlaybackSpeed", |video| video.speed = speed)
    }

    /// Where its playhead is, in seconds: setting it seeks every copy there.
    #[api(
        property = "PlaybackPosition", get = playback_position, replicate, changed,
        reflect = property("PlaybackPosition", Variant::Float(0.0))
    )]
    pub fn set_playback_position(&mut self, position: f64) -> Result<(), WorldError> {
        let position = finite("PlaybackPosition", position)?;
        self.playback("PlaybackPosition", |video| video.cue_to(position))
    }

    /// How its sound fades with distance.
    #[api(
        property = "RollOffMode", get = roll_off_mode, ty = "Enum.RollOffMode", replicate, changed,
        reflect = property("RollOffMode", Variant::Enum(EnumValue { enum_name: "RollOffMode", value: 0 }))
    )]
    pub fn set_roll_off_mode(
        &mut self,
        mode: crate::world_api::RollOffMode,
    ) -> Result<(), WorldError> {
        self.playback("RollOffMode", |video| {
            video.rolloff_mode = mode.value() as u8
        })
    }

    /// How near its sound is at full volume, in metres (0 or more; the far
    /// distance follows it up).
    #[api(
        property = "RolloffMinDistance", get = rolloff_min_distance, replicate, changed,
        reflect = property("RolloffMinDistance", Variant::Float(f64::from(crate::gui::VideoProperties::default().rolloff_min_distance)))
    )]
    pub fn set_rolloff_min_distance(&mut self, distance: f64) -> Result<(), WorldError> {
        let distance = finite("RolloffMinDistance", distance)?.max(0.0) as f32;
        self.playback("RolloffMinDistance", |video| {
            video.rolloff_min_distance = distance;
            video.rolloff_max_distance = video.rolloff_max_distance.max(distance);
        })
    }

    /// How far its sound carries, in metres (no nearer than the near
    /// distance).
    #[api(
        property = "RolloffMaxDistance", get = rolloff_max_distance, replicate, changed,
        reflect = property("RolloffMaxDistance", Variant::Float(f64::from(crate::gui::VideoProperties::default().rolloff_max_distance)))
    )]
    pub fn set_rolloff_max_distance(&mut self, distance: f64) -> Result<(), WorldError> {
        let distance = finite("RolloffMaxDistance", distance)? as f32;
        self.playback("RolloffMaxDistance", |video| {
            video.rolloff_max_distance = distance.max(video.rolloff_min_distance);
        })
    }

    /// The SoundGroup its sound mixes through: a SoundGroup or nil.
    #[api(
        property = "SoundGroup", get = sound_group, replicate, changed,
        reflect = property("SoundGroup", Variant::Instance(None))
    )]
    pub fn set_sound_group(
        &mut self,
        group: Option<crate::world_api::Handle<crate::world_api::SoundGroup>>,
    ) -> Result<(), WorldError> {
        let group = group
            .map(|group| super::handle::resolve(self.world, group))
            .transpose()?;
        if let Some(id) = group
            && self.world.node(id).map(|node| node.class) != Some(ClassId::SoundGroup)
        {
            return Err(WorldError::Invalid {
                property: "SoundGroup",
                reason: "must be a SoundGroup or nil".into(),
            });
        }
        self.playback("SoundGroup", |video| video.sound_group = group)
    }
}

#[asterune_macros::api(class = "VideoFrame", family = "video_frame.picture", read = VideoFrameRef)]
impl VideoFrameMut<'_> {
    /// The colour its picture is multiplied by.
    #[api(
        property = "VideoColor", get = video_color, replicate, changed,
        reflect = appearance("VideoColor", Variant::Color(crate::gui::VideoProperties::default().color))
    )]
    pub fn set_video_color(&mut self, color: crate::world_api::Color) -> Result<(), WorldError> {
        self.paint("VideoColor", |video| video.color = color.to_array())
    }

    /// How see-through its picture is (0 to 1; a non-finite one is 0).
    #[api(
        property = "VideoTransparency", get = video_transparency, replicate, changed,
        reflect = appearance("VideoTransparency", Variant::Float(f64::from(crate::gui::VideoProperties::default().transparency)))
    )]
    pub fn set_video_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
        let transparency = if transparency.is_finite() {
            transparency.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.paint("VideoTransparency", |video| {
            video.transparency = transparency
        })
    }

    /// How its picture fills it (a video is stretched, fitted or cropped:
    /// Slice and Tile, for pictures made to repeat, stretch it).
    #[api(
        property = "ScaleType", get = scale_type, ty = "Enum.ScaleType", replicate, changed,
        reflect = property("ScaleType", Variant::Enum(EnumValue { enum_name: "ScaleType", value: 0 }))
    )]
    pub fn set_scale_type(&mut self, scale: crate::world_api::ScaleType) -> Result<(), WorldError> {
        let scale = match scale {
            ScaleType::Slice | ScaleType::Tile => ScaleType::Stretch,
            other => other,
        };
        self.paint("ScaleType", |video| video.scale_type = scale.value())
    }

    /// How its picture is scaled.
    #[api(
        property = "ResampleMode", get = resample_mode, ty = "Enum.ResamplerMode", replicate, changed,
        reflect = property("ResampleMode", Variant::Enum(EnumValue { enum_name: "ResamplerMode", value: 0 }))
    )]
    pub fn set_resample_mode(
        &mut self,
        mode: crate::world_api::ResamplerMode,
    ) -> Result<(), WorldError> {
        self.paint("ResampleMode", |video| {
            video.resample_mode = mode.value() as u8
        })
    }
}

#[asterune_macros::api(class = "VideoFrame", family = "video_frame.state", read = VideoFrameRef)]
impl VideoFrameRef<'_> {
    /// Whether it is playing.
    #[api(
        property = "Playing", read_only,
        reflect = property("Playing", Variant::Bool(false)).read_only()
    )]
    pub fn playing(&self) -> bool {
        self.video.playing
    }

    /// How long it is, in seconds (0 until its file has been opened).
    #[api(
        property = "Duration", read_only,
        reflect = property("Duration", Variant::Float(0.0)).in_category(PropertyCategory::State).read_only()
    )]
    pub fn duration(&self) -> f64 {
        self.video.duration
    }

    /// How many pictures a second it has.
    #[api(
        property = "FrameRate", read_only,
        reflect = property("FrameRate", Variant::Float(0.0)).in_category(PropertyCategory::State).read_only()
    )]
    pub fn frame_rate(&self) -> f32 {
        self.video.frame_rate
    }

    /// Where loading its asset is.
    #[api(
        property = "Status", read_only, ty = "Enum.AssetStatus",
        reflect = property("Status", Variant::Enum(EnumValue { enum_name: "AssetStatus", value: 0 })).in_category(PropertyCategory::State).read_only()
    )]
    pub fn status(&self) -> crate::world::content::AssetStatus {
        AssetStatus::from_value(u32::from(self.video.status)).unwrap_or(AssetStatus::None)
    }

    /// Why loading its asset failed (empty when it did not).
    #[api(
        property = "LoadError", read_only,
        reflect = property("LoadError", Variant::String(String::new())).in_category(PropertyCategory::State).read_only()
    )]
    pub fn load_error(&self) -> String {
        self.video.failure.clone()
    }

    /// Its picture's size, in pixels.
    #[api(
        property = "Resolution", read_only,
        reflect = property("Resolution", Variant::Vector2([0.0; 2])).in_category(PropertyCategory::State).read_only()
    )]
    pub fn resolution(&self) -> glam::Vec2 {
        let [width, height] = self.video.resolution;
        Vec2::new(width as f32, height as f32)
    }
}

#[asterune_macros::api(class = "VideoFrame", family = "video_frame.control", read = VideoFrameRef)]
impl VideoFrameMut<'_> {
    /// Plays it from the start.
    #[api(method = "Play", parallel = "SerialOnly", reflect = method("Play"))]
    pub fn play(&mut self) -> Result<(), WorldError> {
        self.playback("Playing", |video| {
            video.playing = true;
            video.cue_to(0.0);
        })?;
        self.world.record_video_event(self.id, VideoEvent::Played);
        Ok(())
    }

    /// Pauses it where it is (every copy on the same picture).
    #[api(method = "Pause", parallel = "SerialOnly", reflect = method("Pause"))]
    pub fn pause(&mut self) -> Result<(), WorldError> {
        self.playback("Playing", |video| {
            video.playing = false;
            video.cue_to(video.position);
        })?;
        self.world.record_video_event(self.id, VideoEvent::Paused);
        Ok(())
    }

    /// Plays on from where it paused (from the start when it had ended).
    #[api(method = "Resume", parallel = "SerialOnly", reflect = method("Resume"))]
    pub fn resume(&mut self) -> Result<(), WorldError> {
        self.playback("Playing", |video| {
            video.playing = true;
            let at = if video.duration > 0.0 && video.position >= video.duration {
                0.0
            } else {
                video.position
            };
            video.cue_to(at);
        })?;
        self.world.record_video_event(self.id, VideoEvent::Played);
        Ok(())
    }

    /// Stops it, its playhead back at the start.
    #[api(method = "Stop", parallel = "SerialOnly", reflect = method("Stop"))]
    pub fn stop(&mut self) -> Result<(), WorldError> {
        self.playback("Playing", |video| {
            video.playing = false;
            video.cue_to(0.0);
        })?;
        self.world.record_video_event(self.id, VideoEvent::Stopped);
        Ok(())
    }
}

#[asterune_macros::api(class = "VideoFrame", family = "video_frame.signals", read = VideoFrameRef)]
impl VideoFrameRef<'_> {
    /// Fires when it starts playing (Play, Resume, or Autoplay).
    #[api(event = "Played", reflect = event("Played"))]
    pub fn played(event: &(crate::instance::InstanceId, crate::video::VideoEvent)) -> Option<()> {
        matches!(event.1, crate::video::VideoEvent::Played).then_some(())
    }

    /// Fires when Pause pauses it.
    #[api(event = "Paused", reflect = event("Paused"))]
    pub fn paused(event: &(crate::instance::InstanceId, crate::video::VideoEvent)) -> Option<()> {
        matches!(event.1, crate::video::VideoEvent::Paused).then_some(())
    }

    /// Fires when Stop stops it.
    #[api(event = "Stopped", reflect = event("Stopped"))]
    pub fn stopped(event: &(crate::instance::InstanceId, crate::video::VideoEvent)) -> Option<()> {
        matches!(event.1, crate::video::VideoEvent::Stopped).then_some(())
    }

    /// Fires when it plays to its end (and does not loop).
    #[api(event = "Ended", reflect = event("Ended"))]
    pub fn ended(event: &(crate::instance::InstanceId, crate::video::VideoEvent)) -> Option<()> {
        matches!(event.1, crate::video::VideoEvent::Ended).then_some(())
    }

    /// Fires each time a looped video starts over.
    #[api(event = "DidLoop", reflect = event("DidLoop"))]
    pub fn did_loop(event: &(crate::instance::InstanceId, crate::video::VideoEvent)) -> Option<()> {
        matches!(event.1, crate::video::VideoEvent::DidLoop).then_some(())
    }

    /// Fires when its video has loaded (its Duration and Resolution known).
    #[api(event = "Loaded", reflect = event("Loaded"))]
    pub fn loaded(event: &(crate::instance::InstanceId, crate::video::VideoEvent)) -> Option<()> {
        matches!(event.1, crate::video::VideoEvent::Loaded).then_some(())
    }

    /// Fires with why its video could not load.
    #[api(event = "LoadFailed", args = "reason", reflect = event("LoadFailed"))]
    pub fn load_failed(
        event: &(crate::instance::InstanceId, crate::video::VideoEvent),
    ) -> Option<(String,)> {
        match &event.1 {
            crate::video::VideoEvent::LoadFailed(reason) => Some((reason.clone(),)),
            _ => None,
        }
    }
}
