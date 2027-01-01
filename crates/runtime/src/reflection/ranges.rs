use crate::instance::ClassId;
use crate::reflection::ReflectionRegistry;

const OPEN: f32 = f32::INFINITY;

type Ranges = &'static [(&'static str, f32, f32)];

const LIGHT: Ranges = &[
    ("Brightness", 0.0, OPEN),
    ("Range", 0.0, OPEN),
    ("Angle", 0.0, OPEN),
    ("Temperature", 1000.0, 15_000.0),
    ("SourceRadius", 0.0, 16.0),
    ("VolumetricIntensity", 0.0, 64.0),
    ("Width", 0.0025, 150.0),
    ("Height", 0.0025, 150.0),
];

const LIGHTING_SCENARIO: Ranges = &[("Brightness", 0.0, 16.0), ("FadeTime", 0.0, 60.0)];

const PARTICLE_EMITTER: Ranges = &[
    ("Rate", 0.0, OPEN),
    ("Brightness", 0.0, OPEN),
    ("LightInfluence", 0.0, 1.0),
    ("Bounciness", 0.0, 1.0),
    ("CollisionFriction", 0.0, 1.0),
    ("VolumetricEmission", 0.0, OPEN),
    ("SubEmitterCount", 1.0, 64.0),
];

const BEAM: Ranges = &[
    ("Brightness", 0.0, OPEN),
    ("LightEmission", 0.0, 1.0),
    ("LightInfluence", 0.0, 1.0),
    ("TextureLength", 0.001, OPEN),
    ("Segments", 1.0, 1000.0),
];

const TRAIL: Ranges = &[
    ("Brightness", 0.0, OPEN),
    ("LightEmission", 0.0, 1.0),
    ("LightInfluence", 0.0, 1.0),
    ("TextureLength", 0.001, OPEN),
    ("MaxLength", 0.0, OPEN),
];

const MATERIAL_VARIANT: Ranges = &[
    ("Roughness", -1.0, 1.0),
    ("Metalness", -1.0, 1.0),
    ("MetersPerTile", 0.0, OPEN),
];

const OBJECT: Ranges = &[
    ("Renderable.Transparency", 0.0, 1.0),
    ("Renderable.Reflectance", 0.0, 1.0),
    ("RigidBody.GravityScale", -64.0, 64.0),
    ("RigidBody.Mass", 0.0, OPEN),
    ("VehicleSeat.ThrottleFloat", -1.0, 1.0),
    ("VehicleSeat.SteerFloat", -1.0, 1.0),
    ("LodGroup.VisibilityRange", 0.0, OPEN),
    ("Scale", 0.001, OPEN),
    ("Volume.Priority", -1_000_000.0, 1_000_000.0),
    ("Volume.BlendDistance", 0.0, OPEN),
    ("Volume.Weight", 0.0, 1.0),
    ("FogVolume.Density", 0.0, OPEN),
    ("FogVolume.EmissionBrightness", 0.0, OPEN),
    ("FogVolume.HeightFalloff", 0.0, OPEN),
    ("FogVolume.EdgeFade", 0.0, 1.0),
    ("FogVolume.Anisotropy", -0.9, 0.9),
    ("FogVolume.Noise", 0.0, 1.0),
    ("FogVolume.NoiseScale", 0.01, OPEN),
    ("ReflectionProbe.Intensity", 0.0, 16.0),
    ("ReflectionProbe.BlendDistance", 0.0, OPEN),
    ("ReflectionProbe.Priority", -1_000_000.0, 1_000_000.0),
    ("LightProbeVolume.Intensity", 0.0, 16.0),
    ("LightProbeVolume.ProbeSpacing", 0.125, OPEN),
    ("LightProbeVolume.Bounces", 1.0, 4.0),
    ("LightProbeVolume.BlendDistance", 0.0, OPEN),
    ("LightProbeVolume.NormalBias", 0.0, 2.0),
    ("LightProbeVolume.ViewBias", 0.0, 2.0),
    ("LightProbeVolume.Priority", -1_000_000.0, 1_000_000.0),
    ("DecalProjector.Transparency", 0.0, 1.0),
    ("DecalProjector.AngleFade", 0.0, 1.0),
    ("ParticleAttractor.Radius", 0.0, OPEN),
    ("ParticleAttractor.Attenuation", 0.0, OPEN),
    ("ParticleAttractor.Directionality", 0.0, 1.0),
    ("EntitySpawner.Count", 0.0, 10_000_000.0),
    ("EntitySpawner.Speed", 0.0, OPEN),
    ("EntitySpawner.Spin", 0.0, OPEN),
    ("EntitySpawner.Lifetime", 0.0, OPEN),
];

fn ranges(class: ClassId) -> Ranges {
    match class {
        ClassId::PointLight | ClassId::SpotLight | ClassId::SurfaceLight | ClassId::AreaLight => {
            LIGHT
        }
        ClassId::LightingScenario => LIGHTING_SCENARIO,
        ClassId::ParticleEmitter => PARTICLE_EMITTER,
        ClassId::Beam => BEAM,
        ClassId::Trail => TRAIL,
        ClassId::MaterialVariant => MATERIAL_VARIANT,
        ClassId::Object => OBJECT,
        _ => &[],
    }
}

pub fn number_range(class: ClassId, name: &str) -> Option<(f32, f32)> {
    ranges(class)
        .iter()
        .find(|(property, ..)| *property == name)
        .map(|&(_, min, max)| (min, max))
}

pub fn number_ranges(class: ClassId) -> impl Iterator<Item = (&'static str, f32, f32)> {
    let registry = ReflectionRegistry::standard();
    ranges(class)
        .iter()
        .copied()
        .filter(move |(name, ..)| registry.member(class.name(), name).is_some())
}
