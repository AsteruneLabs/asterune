use super::component_view::component_view;
use super::{Handle, WorldError};
use crate::instance::{InstanceComponent, InstanceId, SoundGroupComponent};

component_view!(
    SoundGroupRef,
    SoundGroupMut,
    SoundGroupComponent,
    "SoundGroup",
    sound_group,
    sound_group_mut
);

impl SoundGroupRef<'_> {
    fn handle(&self, id: Option<InstanceId>) -> Option<Handle<super::SoundGroup>> {
        id.map(|id| Handle::new(self.world.scene_id(), id))
    }
    pub fn volume(&self) -> f32 {
        self.component.volume
    }
    pub fn send_to(&self) -> Option<Handle<super::SoundGroup>> {
        self.handle(self.component.send_to)
    }
    pub fn send_level(&self) -> f32 {
        self.component.send_level
    }
    pub fn ducked_by(&self) -> Option<Handle<super::SoundGroup>> {
        self.handle(self.component.ducked_by)
    }
    pub fn duck_amount(&self) -> f32 {
        self.component.duck_amount
    }
    pub fn duck_attack(&self) -> f32 {
        self.component.duck_attack
    }
    pub fn duck_release(&self) -> f32 {
        self.component.duck_release
    }
}

impl SoundGroupMut<'_> {
    fn bounded(member: &'static str, value: f32, low: f32, high: f32) -> Result<f32, WorldError> {
        if value.is_finite() {
            Ok(value.clamp(low, high))
        } else {
            Err(WorldError::Invalid {
                property: member,
                reason: "must be finite".into(),
            })
        }
    }

    fn other_group(
        &self,
        member: &'static str,
        target: Option<Handle<super::SoundGroup>>,
    ) -> Result<Option<InstanceId>, WorldError> {
        let Some(target) = target else {
            return Ok(None);
        };
        let id = super::handle::resolve(self.world, target)?;
        let is_group = self
            .world
            .node(id)
            .is_some_and(|node| matches!(node.component, InstanceComponent::SoundGroup(_)));
        if !is_group || id == self.id {
            return Err(WorldError::Invalid {
                property: member,
                reason: "must be another SoundGroup".into(),
            });
        }
        Ok(Some(id))
    }
}

#[asterune_macros::api(class = "SoundGroup", family = "sound_group.mix", read = SoundGroupRef)]
impl SoundGroupMut<'_> {
    /// How loud it plays its sounds (0 to 10).
    #[api(
        property = "Volume", get = volume, replicate, changed,
        reflect = property("Volume", Variant::Float(1.0))
    )]
    pub fn set_volume(&mut self, volume: f32) -> Result<(), WorldError> {
        let volume = Self::bounded("Volume", volume, 0.0, 10.0)?;
        self.set("Volume", volume, |group| &mut group.volume)
    }

    /// The return bus it also feeds: another SoundGroup, or nil.
    #[api(
        property = "SendTo", get = send_to, replicate, changed,
        reflect = property("SendTo", Variant::Instance(None))
    )]
    pub fn set_send_to(
        &mut self,
        bus: Option<crate::world_api::Handle<crate::world_api::SoundGroup>>,
    ) -> Result<(), WorldError> {
        let bus = self.other_group("SendTo", bus)?;
        self.set("SendTo", bus, |group| &mut group.send_to)
    }

    /// How much of it reaches the bus (0 to 1).
    #[api(
        property = "SendLevel", get = send_level, replicate, changed,
        reflect = property("SendLevel", Variant::Float(0.5))
    )]
    pub fn set_send_level(&mut self, level: f32) -> Result<(), WorldError> {
        let level = Self::bounded("SendLevel", level, 0.0, 1.0)?;
        self.set("SendLevel", level, |group| &mut group.send_level)
    }

    /// The group whose loudness turns it down: another SoundGroup, or nil.
    #[api(
        property = "DuckedBy", get = ducked_by, replicate, changed,
        reflect = property("DuckedBy", Variant::Instance(None))
    )]
    pub fn set_ducked_by(
        &mut self,
        ducker: Option<crate::world_api::Handle<crate::world_api::SoundGroup>>,
    ) -> Result<(), WorldError> {
        let ducker = self.other_group("DuckedBy", ducker)?;
        self.set("DuckedBy", ducker, |group| &mut group.ducked_by)
    }

    /// How far down it goes at the other's full loudness (0 to 1).
    #[api(
        property = "DuckAmount", get = duck_amount, replicate, changed,
        reflect = property("DuckAmount", Variant::Float(0.5))
    )]
    pub fn set_duck_amount(&mut self, amount: f32) -> Result<(), WorldError> {
        let amount = Self::bounded("DuckAmount", amount, 0.0, 1.0)?;
        self.set("DuckAmount", amount, |group| &mut group.duck_amount)
    }

    /// How fast it goes down, in seconds (a thousandth to 10).
    #[api(
        property = "DuckAttack", get = duck_attack, replicate, changed,
        reflect = property("DuckAttack", Variant::Float(f64::from(0.05_f32)))
    )]
    pub fn set_duck_attack(&mut self, attack: f32) -> Result<(), WorldError> {
        let attack = Self::bounded("DuckAttack", attack, 0.001, 10.0)?;
        self.set("DuckAttack", attack, |group| &mut group.duck_attack)
    }

    /// How fast it comes back up, in seconds (a thousandth to 10).
    #[api(
        property = "DuckRelease", get = duck_release, replicate, changed,
        reflect = property("DuckRelease", Variant::Float(f64::from(0.4_f32)))
    )]
    pub fn set_duck_release(&mut self, release: f32) -> Result<(), WorldError> {
        let release = Self::bounded("DuckRelease", release, 0.001, 10.0)?;
        self.set("DuckRelease", release, |group| &mut group.duck_release)
    }
}
