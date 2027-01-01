use glam::Vec3;

use super::math::Color;
use super::object::{finite_box, finite_in, setters};
use super::{
    ComponentMut, ComponentRef, DecalProjector, EngineEnum, FogVolume, LightProbeVolume,
    ReflectionProbe, ReverbType, Volume, WorldError,
};

pub type FogVolumeRef<'w> = ComponentRef<'w, FogVolume>;
pub type FogVolumeMut<'w> = ComponentMut<'w, FogVolume>;
pub type VolumeRef<'w> = ComponentRef<'w, Volume>;
pub type VolumeMut<'w> = ComponentMut<'w, Volume>;
pub type ReflectionProbeRef<'w> = ComponentRef<'w, ReflectionProbe>;
pub type ReflectionProbeMut<'w> = ComponentMut<'w, ReflectionProbe>;
pub type LightProbeVolumeRef<'w> = ComponentRef<'w, LightProbeVolume>;
pub type LightProbeVolumeMut<'w> = ComponentMut<'w, LightProbeVolume>;
pub type DecalProjectorRef<'w> = ComponentRef<'w, DecalProjector>;
pub type DecalProjectorMut<'w> = ComponentMut<'w, DecalProjector>;

super::engine_enum::engine_enum! {
    VolumeShape = "VolumeShape", crate::enums::VOLUME_SHAPES {
        Box = 0,
        Ellipsoid = 1,
    }
}

super::engine_enum::engine_enum! {
    FogVolumeShape = "FogVolumeShape", crate::enums::FOG_VOLUME_SHAPES {
        Box = 0,
        Ellipsoid = 1,
        Cylinder = 2,
    }
}

super::engine_enum::engine_enum! {
    ReflectionProbeUpdateMode = "ReflectionProbeUpdateMode", crate::enums::REFLECTION_PROBE_UPDATE_MODES {
        Baked = 0,
        Once = 1,
        OnChange = 2,
        Always = 3,
    }
}

super::engine_enum::engine_enum! {
    BakeState = "BakeState", crate::enums::BAKE_STATES {
        NotBaked = 0,
        Baking = 1,
        Baked = 2,
        Stale = 3,
    }
}

impl FogVolumeRef<'_> {
    pub fn shape(&self) -> FogVolumeShape {
        FogVolumeShape::from_value(u32::from(self.shape)).unwrap_or(FogVolumeShape::Box)
    }

    pub fn albedo(&self) -> Color {
        Color::from_array(self.albedo)
    }

    pub fn emission(&self) -> Color {
        Color::from_array(self.emission)
    }
}

impl VolumeRef<'_> {
    pub fn shape(&self) -> VolumeShape {
        VolumeShape::from_value(u32::from(self.shape)).unwrap_or(VolumeShape::Box)
    }

    pub fn reverb(&self) -> ReverbType {
        ReverbType::from_value(u32::from(self.reverb)).unwrap_or(ReverbType::NoReverb)
    }
}

impl ReflectionProbeRef<'_> {
    pub fn update_mode(&self) -> ReflectionProbeUpdateMode {
        ReflectionProbeUpdateMode::from_value(u32::from(self.update_mode))
            .unwrap_or(ReflectionProbeUpdateMode::Baked)
    }
}

impl DecalProjectorRef<'_> {
    pub fn color(&self) -> Color {
        Color::from_array(self.color)
    }
}

macro_rules! bakes {
    ($kind:ident) => {
        impl ComponentRef<'_, $kind> {
            pub fn bake_state(&self) -> BakeState {
                BakeState::from_value(u32::from(self.bake_state)).unwrap_or(BakeState::NotBaked)
            }
        }

        impl ComponentMut<'_, $kind> {
            pub fn bake(&mut self) -> Result<(), WorldError> {
                self.edit(concat!(stringify!($kind), ".Bake"), |probe| {
                    probe.bake_request = probe.bake_request.wrapping_add(1);
                })
            }
        }
    };
}

bakes!(ReflectionProbe);
bakes!(LightProbeVolume);

setters!(FogVolume {
    set_enabled(enabled: bool) => "FogVolume.Enabled";
    set_shape(shape: FogVolumeShape) => "FogVolume.Shape", check |item: FogVolumeShape| Ok(item.value() as u8);
    set_density(density: f32) => "FogVolume.Density", check finite_in("Density", 0.0, f32::MAX);
    set_albedo(albedo: Color) => "FogVolume.Albedo", check |color: Color| Ok(color.to_array());
    set_emission(emission: Color) => "FogVolume.Emission", check |color: Color| Ok(color.to_array());
    set_emission_brightness(emission_brightness: f32) => "FogVolume.EmissionBrightness", check finite_in("EmissionBrightness", 0.0, f32::MAX);
    set_height_falloff(height_falloff: f32) => "FogVolume.HeightFalloff", check finite_in("HeightFalloff", 0.0, f32::MAX);
    set_edge_fade(edge_fade: f32) => "FogVolume.EdgeFade", check finite_in("EdgeFade", 0.0, 1.0);
    set_anisotropy(anisotropy: f32) => "FogVolume.Anisotropy", check finite_in("Anisotropy", -0.9, 0.9);
    set_noise(noise: f32) => "FogVolume.Noise", check finite_in("Noise", 0.0, 1.0);
    set_noise_scale(noise_scale: f32) => "FogVolume.NoiseScale", check finite_in("NoiseScale", 0.01, f32::MAX);
    set_noise_velocity(noise_velocity: Vec3) => "FogVolume.NoiseVelocity", check finite_box("NoiseVelocity", f32::MIN);
    set_density_texture(density_texture: String) => "FogVolume.DensityTexture";
});

setters!(ReflectionProbe {
    set_enabled(enabled: bool) => "ReflectionProbe.Enabled";
    set_intensity(intensity: f32) => "ReflectionProbe.Intensity", check finite_in("Intensity", 0.0, 16.0);
    set_blend_distance(blend_distance: f32) => "ReflectionProbe.BlendDistance", check finite_in("BlendDistance", 0.0, f32::MAX);
    set_parallax_correction(parallax_correction: bool) => "ReflectionProbe.ParallaxCorrection";
    set_update_mode(update_mode: ReflectionProbeUpdateMode) => "ReflectionProbe.UpdateMode", check |item: ReflectionProbeUpdateMode| Ok(item.value() as u8);
    set_projection_size(projection_size: Vec3) => "ReflectionProbe.ProjectionSize", check finite_box("ProjectionSize", 0.0);
    set_projection_offset(projection_offset: Vec3) => "ReflectionProbe.ProjectionOffset", check finite_box("ProjectionOffset", f32::MIN);
    set_priority(priority: i32) => "ReflectionProbe.Priority", check |value: i32| Ok(value.clamp(-1_000_000, 1_000_000));
    set_baked_lighting(baked_lighting: String) => "ReflectionProbe.BakedLighting";
});

setters!(LightProbeVolume {
    set_enabled(enabled: bool) => "LightProbeVolume.Enabled";
    set_intensity(intensity: f32) => "LightProbeVolume.Intensity", check finite_in("Intensity", 0.0, 16.0);
    set_probe_spacing(probe_spacing: f32) => "LightProbeVolume.ProbeSpacing", check finite_in("ProbeSpacing", 0.125, f32::MAX);
    set_bounces(bounces: u8) => "LightProbeVolume.Bounces", check |value: u8| Ok(value.clamp(1, 4));
    set_blend_distance(blend_distance: f32) => "LightProbeVolume.BlendDistance", check finite_in("BlendDistance", 0.0, f32::MAX);
    set_sky_occlusion(sky_occlusion: bool) => "LightProbeVolume.SkyOcclusion";
    set_normal_bias(normal_bias: f32) => "LightProbeVolume.NormalBias", check finite_in("NormalBias", 0.0, 2.0);
    set_view_bias(view_bias: f32) => "LightProbeVolume.ViewBias", check finite_in("ViewBias", 0.0, 2.0);
    set_priority(priority: i32) => "LightProbeVolume.Priority", check |value: i32| Ok(value.clamp(-1_000_000, 1_000_000));
    set_baked_lighting(baked_lighting: String) => "LightProbeVolume.BakedLighting";
});

setters!(DecalProjector {
    set_enabled(enabled: bool) => "DecalProjector.Enabled";
    set_texture(texture: String) => "DecalProjector.Texture";
    set_normal_map(normal_map: String) => "DecalProjector.NormalMap";
    set_surface_map(surface_map: String) => "DecalProjector.SurfaceMap";
    set_color(color: Color) => "DecalProjector.Color", check |color: Color| Ok(color.to_array());
    set_transparency(transparency: f32) => "DecalProjector.Transparency", check finite_in("Transparency", 0.0, 1.0);
    set_angle_fade(angle_fade: f32) => "DecalProjector.AngleFade", check finite_in("AngleFade", 0.0, 1.0);
    set_sort_order(sort_order: i32) => "DecalProjector.SortOrder";
});

setters!(Volume {
    set_enabled(enabled: bool) => "Volume.Enabled";
    set_global(global: bool) => "Volume.Global";
    set_shape(shape: VolumeShape) => "Volume.Shape", check |item: VolumeShape| Ok(item.value() as u8);
    set_priority(priority: i32) => "Volume.Priority", check |value: i32| Ok(value.clamp(-1_000_000, 1_000_000));
    set_blend_distance(blend_distance: f32) => "Volume.BlendDistance", check finite_in("BlendDistance", 0.0, f32::MAX);
    set_weight(weight: f32) => "Volume.Weight", check finite_in("Weight", 0.0, 1.0);
    set_reverb(reverb: ReverbType) => "Volume.Reverb", check |item: ReverbType| Ok(item.value() as u8);
});
