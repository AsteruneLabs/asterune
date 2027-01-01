use crate::instance::ClassId;
use crate::reflection::Variant;
use crate::reflection::registry::descriptors::{MemberDescriptor, declared, property};

pub(super) fn add_members_lighting(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == Environment {
        let environment = crate::world_api::lighting_environment_reflection(id);
        let declared = |name: &str| {
            environment
                .iter()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        let exposure = crate::world_api::lighting_exposure_reflection(id);
        let queries = crate::world_api::lighting_queries_reflection(id);
        let exposed = |name: &str| {
            exposure
                .iter()
                .chain(&queries)
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend([
            declared("Brightness"),
            declared("Ambient"),
            declared("OutdoorAmbient"),
            declared("FogColor"),
            declared("FogStart"),
            declared("FogEnd"),
            declared("ClockTime"),
            declared("GeographicLatitude"),
            exposed("ColorShift_Top"),
            exposed("ColorShift_Bottom"),
            exposed("ShadowColor"),
            declared("GlobalShadows"),
            declared("Outlines"),
        ]);
        members.extend(
            [
                "ShadowSoftness",
                "EnvironmentDiffuseScale",
                "EnvironmentSpecularScale",
                "PrioritizeLightingQuality",
                "Style",
                "ExposureCompensation",
                "ExposureMode",
                "MinExposure",
                "AmbientBrightness",
                "MaxExposure",
                "AdaptationSpeed",
                "Tonemapper",
                "GetSunDirection",
                "GetMoonDirection",
                "GetIndirectLight",
            ]
            .map(exposed),
        );
    }
    if id == LightingScenario {
        members.extend(crate::world_api::lighting_scenario_blend_reflection(id));
    }
    if id.is_a("Light") {
        let output = crate::world_api::light_output_reflection(id);
        let emission = crate::world_api::light_emission_reflection(id);
        members.extend([
            declared(&emission, "Enabled"),
            declared(&output, "Shadows"),
            declared(&output, "Color"),
            declared(&output, "Brightness"),
            declared(&output, "Range"),
            declared(&emission, "Temperature"),
            declared(&emission, "SourceRadius"),
            declared(&emission, "Volumetric"),
            declared(&emission, "VolumetricIntensity"),
            declared(&emission, "ContactShadows"),
            declared(&emission, "Texture"),
            declared(&emission, "IesProfile"),
            declared(&emission, "RenderLayer"),
        ]);
        if matches!(id, SpotLight | SurfaceLight) {
            members.extend(crate::world_api::spot_light_cone_reflection(id));
        }
        if id != PointLight {
            members.push(declared(&emission, "Face"));
        }
        if id == AreaLight {
            members.extend(crate::world_api::area_light_shape_reflection(id));
        }
    }
    if id == ShaderEffect {
        let pass = crate::world_api::shader_effect_pass_reflection(id);
        let state = crate::world_api::shader_effect_state_reflection(id);
        members.extend([
            declared(&pass, "Enabled"),
            declared(&pass, "Priority"),
            declared(&pass, "Source"),
            declared(&state, "CompileError"),
            declared(&state, "Compiled"),
            declared(&state, "Parameters"),
            declared(&pass, "SetParameter"),
            declared(&state, "GetParameter"),
        ]);
    }
    if id == SurfaceShader || id == ParticleOperator || id == GuiShader {
        let fresh = crate::instance::ShaderSourceComponent::for_class(id);
        members.extend([
            property("Source", Variant::String(fresh.source)),
            property("CompileError", Variant::String(String::new())).read_only(),
            property("Compiled", Variant::Bool(false)).read_only(),
        ]);
    }
}
