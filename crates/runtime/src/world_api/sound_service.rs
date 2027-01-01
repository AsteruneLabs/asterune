use super::{EngineEnum, Handle, WorldError};
use crate::instance::{AudioComponent, ClassId, InstanceComponent, InstanceId};
use crate::world::World;

super::engine_enum::engine_enum! {
    ReverbType = "ReverbType", crate::enums::REVERB_TYPES {
        NoReverb = 0,
        GenericReverb = 1,
        PaddedCell = 2,
        Room = 3,
        Bathroom = 4,
        LivingRoom = 5,
        StoneRoom = 6,
        Auditorium = 7,
        ConcertHall = 8,
        Cave = 9,
        Arena = 10,
        Hangar = 11,
        CarpettedHallway = 12,
        Hallway = 13,
        StoneCorridor = 14,
        Alley = 15,
        Forest = 16,
        City = 17,
        Mountains = 18,
        Quarry = 19,
        Plain = 20,
        ParkingLot = 21,
        SewerPipe = 22,
        UnderWater = 23,
    }
}

fn service(world: &World) -> Option<(InstanceId, &AudioComponent)> {
    let id = world.data_model.get_service(ClassId::Audio)?;
    match &world.node(id)?.component {
        InstanceComponent::Audio(sound) => Some((id, sound)),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub struct AudioRef<'w> {
    sound: &'w AudioComponent,
    scene: super::SceneId,
}

impl<'w> AudioRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World) -> Result<Self, WorldError> {
        let (_, sound) = service(world).ok_or(WorldError::Refused {
            operation: "Audio",
            reason: "is unavailable".into(),
        })?;
        Ok(Self {
            sound,
            scene: world.scene_id(),
        })
    }

    pub fn doppler_scale(&self) -> f32 {
        self.sound.doppler_scale
    }
    pub fn distance_factor(&self) -> f32 {
        self.sound.distance_factor
    }
    pub fn rolloff_scale(&self) -> f32 {
        self.sound.rolloff_scale
    }
    pub fn master_volume(&self) -> f32 {
        self.sound.master_volume
    }
    pub fn respect_filtering_enabled(&self) -> bool {
        self.sound.respect_filtering_enabled
    }
    pub fn ambient_reverb(&self) -> ReverbType {
        ReverbType::from_value(u32::from(self.sound.ambient_reverb)).unwrap_or(ReverbType::NoReverb)
    }
}

pub struct AudioMut<'w> {
    world: &'w mut World,
}

impl<'w> AudioMut<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w mut World) -> Self {
        Self { world }
    }

    fn edit(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut AudioComponent),
    ) -> Result<(), WorldError> {
        let Some((id, _)) = service(self.world) else {
            return Err(WorldError::Refused {
                operation: "Audio",
                reason: "is unavailable".into(),
            });
        };
        if let Some(InstanceComponent::Audio(sound)) =
            self.world.node_mut(id).map(|node| &mut node.component)
        {
            change(sound);
        }
        self.world.instances_mut().notify_changed(id, member);
        Ok(())
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

#[asterune_macros::api(class = "Audio", family = "sound_service.mix", read = AudioRef)]
impl AudioMut<'_> {
    /// Whether a client's sounds stay its own.
    #[api(
        property = "RespectFilteringEnabled", get = respect_filtering_enabled, replicate, changed,
        reflect = property("RespectFilteringEnabled", Variant::Bool(true))
    )]
    pub fn set_respect_filtering_enabled(&mut self, respect: bool) -> Result<(), WorldError> {
        self.edit("RespectFilteringEnabled", |sound| {
            sound.respect_filtering_enabled = respect;
        })
    }

    /// How loud everything plays (0 to 1).
    #[api(
        property = "MasterVolume", get = master_volume, replicate, changed,
        reflect = property("MasterVolume", Variant::Float(1.0))
    )]
    pub fn set_master_volume(&mut self, volume: f32) -> Result<(), WorldError> {
        let volume = finite_or_zero(volume).clamp(0.0, 1.0);
        self.edit("MasterVolume", |sound| sound.master_volume = volume)
    }
}

#[asterune_macros::api(class = "Audio", family = "sound_service.listener", read = AudioRef)]
impl AudioRef<'_> {
    /// The audio clock, in seconds: what `Sound:PlayAt` waits for.
    #[api(
        method = "GetAudioTime", returns = "number", parallel = "ReadParallel",
        reflect = method("GetAudioTime")
    )]
    pub fn get_audio_time(&self) -> Result<f64, WorldError> {
        Ok(self.sound.audio_time)
    }
}

impl AudioRef<'_> {
    pub fn listener(&self) -> Option<Handle<super::Object>> {
        self.sound.listener.map(|id| Handle::new(self.scene, id))
    }
}

#[asterune_macros::api(class = "Audio", family = "sound_service.listening", read = AudioRef)]
impl AudioMut<'_> {
    /// The Object the place's sound is heard from (none: the camera, the
    /// default): where it is, with the camera's left and right, as a
    /// top-down game hears around its character.
    #[api(
        property = "Listener", get = listener, replicate, changed,
        reflect = property("Listener", Variant::Instance(None))
    )]
    pub fn set_listener(
        &mut self,
        object: Option<Handle<super::Object>>,
    ) -> Result<(), WorldError> {
        let object = match object {
            Some(object) => Some(super::handle::resolve(self.world, object)?),
            None => None,
        };
        self.edit("Listener", |sound| sound.listener = object)
    }
}
