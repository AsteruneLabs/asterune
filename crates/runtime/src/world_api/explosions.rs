use super::component_view::component_view;
use super::{Class, Handle, WorldEdit, WorldError, WorldRead};
use crate::instance::ExplosionComponent;

component_view!(ExplosionRef, ExplosionMut, ExplosionComponent, "Explosion");

impl ExplosionRef<'_> {
    pub fn blast_radius(&self) -> f32 {
        self.component.blast_radius
    }

    pub fn blast_pressure(&self) -> f32 {
        self.component.blast_pressure
    }

    pub fn destroy_joint_radius_percent(&self) -> f32 {
        self.component.destroy_joint_radius_percent
    }

    pub fn tumble(&self) -> f32 {
        self.component.tumble
    }

    pub fn max_spin(&self) -> f32 {
        self.component.max_spin
    }

    pub fn position(&self) -> glam::Vec3 {
        self.component.position
    }
}

#[asterune_macros::api(class = "Explosion", family = "explosion.blast", read = ExplosionRef)]
impl ExplosionMut<'_> {
    /// Blast radius in metres, from 0 to 100.
    #[api(property = "BlastRadius", get = blast_radius, replicate, changed)]
    pub fn set_blast_radius(&mut self, metres: f32) -> Result<(), WorldError> {
        self.set("BlastRadius", metres.clamp(0.0, 100.0), |blast| {
            &mut blast.blast_radius
        })
    }

    /// Nonnegative impulse strength applied to objects within the blast radius.
    #[api(property = "BlastPressure", get = blast_pressure, replicate, changed)]
    pub fn set_blast_pressure(&mut self, pressure: f32) -> Result<(), WorldError> {
        self.set("BlastPressure", pressure.max(0.0), |blast| {
            &mut blast.blast_pressure
        })
    }

    /// Fraction of the blast radius in which joints break, from 0 to 1.
    #[api(
        property = "DestroyJointRadiusPercent", get = destroy_joint_radius_percent, replicate, changed
    )]
    pub fn set_destroy_joint_radius_percent(&mut self, share: f32) -> Result<(), WorldError> {
        self.set(
            "DestroyJointRadiusPercent",
            share.clamp(0.0, 1.0),
            |blast| &mut blast.destroy_joint_radius_percent,
        )
    }

    /// Blast origin. All coordinates must be finite.
    #[api(property = "Position", get = position, replicate, changed)]
    pub fn set_position(&mut self, position: glam::Vec3) -> Result<(), WorldError> {
        if !position.is_finite() {
            return Err(WorldError::Invalid {
                property: "Position",
                reason: "must be finite".into(),
            });
        }
        self.set("Position", position, |blast| &mut blast.position)
    }
}

#[asterune_macros::api(class = "Explosion", family = "explosion.spin", read = ExplosionRef)]
impl ExplosionMut<'_> {
    /// Nonnegative spin multiplier. Set to zero to apply only linear motion.
    #[api(property = "Tumble", get = tumble, replicate, changed)]
    pub fn set_tumble(&mut self, share: f32) -> Result<(), WorldError> {
        self.set("Tumble", share.max(0.0), |blast| &mut blast.tumble)
    }

    /// Maximum angular speed in radians per second. Limits spin on small debris.
    #[api(property = "MaxSpin", get = max_spin, replicate, changed)]
    pub fn set_max_spin(&mut self, speed: f32) -> Result<(), WorldError> {
        self.set("MaxSpin", speed.max(0.0), |blast| &mut blast.max_spin)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExplosionHit {
    pub explosion: crate::instance::InstanceId,
    pub part: Handle<super::Object>,
    pub distance: f32,
}

#[asterune_macros::api(class = "Explosion", family = "explosion.signals", read = ExplosionRef)]
impl ExplosionRef<'_> {
    /// Reports the affected part and its distance from the blast origin in metres.
    #[api(event = "Hit", args = "part, distance", reflect = event("Hit"))]
    pub fn hit(
        event: &crate::world_api::ExplosionHit,
    ) -> Option<(Handle<crate::world_api::Object>, f32)> {
        Some((event.part, event.distance))
    }
}

impl WorldRead<'_> {
    pub fn explosion_hits_since(&self, cursor: u64) -> (Vec<ExplosionHit>, u64) {
        let log = self.world.explosion_hits();
        (log.since(cursor).copied().collect(), log.end())
    }

    pub fn explosion<T: Class>(
        &self,
        explosion: Handle<T>,
    ) -> Result<ExplosionRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, explosion)?;
        ExplosionRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn explosion_mut<T: Class>(
        &mut self,
        explosion: Handle<T>,
    ) -> Result<ExplosionMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, explosion)?;
        ExplosionRef::of(self.world, id)?;
        Ok(ExplosionMut::unchecked(self.world, id))
    }
}
