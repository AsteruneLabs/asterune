use super::object::{finite_in, setters};
use super::{ComponentMut, ComponentRef, EngineEnum, ParticleAttractor, WorldError};

pub type ParticleAttractorRef<'w> = ComponentRef<'w, ParticleAttractor>;
pub type ParticleAttractorMut<'w> = ComponentMut<'w, ParticleAttractor>;

super::engine_enum::engine_enum! {
    ParticleAttractorShape = "ParticleAttractorShape", crate::enums::PARTICLE_ATTRACTOR_SHAPES {
        Sphere = 0,
        Box = 1,
    }
}

impl ParticleAttractorRef<'_> {
    pub fn shape(&self) -> ParticleAttractorShape {
        ParticleAttractorShape::from_value(u32::from(self.shape))
            .unwrap_or(ParticleAttractorShape::Sphere)
    }
}

setters!(ParticleAttractor {
    set_enabled(enabled: bool) => "ParticleAttractor.Enabled";
    set_strength(strength: f32) => "ParticleAttractor.Strength", check finite_in("Strength", f32::MIN, f32::MAX);
    set_shape(shape: ParticleAttractorShape) => "ParticleAttractor.Shape", check |item: ParticleAttractorShape| Ok(item.value() as u8);
    set_radius(radius: f32) => "ParticleAttractor.Radius", check finite_in("Radius", 0.0, f32::MAX);
    set_attenuation(attenuation: f32) => "ParticleAttractor.Attenuation", check finite_in("Attenuation", 0.0, f32::MAX);
    set_directionality(directionality: f32) => "ParticleAttractor.Directionality", check finite_in("Directionality", 0.0, 1.0);
});
