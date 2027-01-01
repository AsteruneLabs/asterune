use super::value::{get_bool, get_color, get_content, get_f32, get_string, get_u32};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        ClassId::Environment => Component::Environment(crate::instance::SceneEnvironment {
            record: crate::instance::LightingRecord {
                brightness: get_f32(p, "Brightness").unwrap_or(1.0),
                ambient: get_color(p, "Ambient").unwrap_or([0.4; 3]),
                outdoor_ambient: get_color(p, "OutdoorAmbient").unwrap_or([0.5; 3]),
                fog_color: get_color(p, "FogColor").unwrap_or([0.75; 3]),
                fog_start: get_f32(p, "FogStart").unwrap_or(0.0),
                fog_end: get_f32(p, "FogEnd").unwrap_or(28_000.0),
                clock_time: get_f32(p, "ClockTime")
                    .or_else(|| get_string(p, "TimeOfDay").and_then(|v| parse_clock_time(&v)))
                    .unwrap_or(14.0),
                geographic_latitude: get_f32(p, "GeographicLatitude").unwrap_or(41.7333),
                global_shadows: get_bool(p, "GlobalShadows").unwrap_or(false),
                outlines: get_bool(p, "Outlines").unwrap_or(true),
                color_shift_top: get_color(p, "ColorShift_Top").unwrap_or([0.0; 3]),
                color_shift_bottom: get_color(p, "ColorShift_Bottom").unwrap_or([0.0; 3]),
                exposure_compensation: get_f32(p, "ExposureCompensation").unwrap_or(0.0),
                style: get_u32(p, "Style")
                    .map(|value| value.min(1) as u8)
                    .or_else(|| {
                        get_u32(p, "Technology").map(|value| u8::from(matches!(value, 4 | 5)))
                    })
                    .unwrap_or(crate::enums::LIGHTING_STYLE_CLASSIC),
                shadow_softness: get_f32(p, "ShadowSoftness").unwrap_or(0.5),
                environment_diffuse_scale: get_f32(p, "EnvironmentDiffuseScale").unwrap_or(0.0),
                environment_specular_scale: get_f32(p, "EnvironmentSpecularScale").unwrap_or(0.0),
                exposure_mode: get_u32(p, "ExposureMode").unwrap_or(0).min(1) as u8,
                min_exposure: get_f32(p, "MinExposure").unwrap_or(-2.0),
                ambient_brightness: get_f32(p, "AmbientBrightness").unwrap_or(1.0),
                max_exposure: get_f32(p, "MaxExposure").unwrap_or(2.0),
                adaptation_speed: get_f32(p, "AdaptationSpeed").unwrap_or(1.5),
                tonemapper: get_u32(p, "Tonemapper")
                    .filter(|value| {
                        crate::enums::TONEMAPPERS
                            .iter()
                            .any(|(_, item)| item == value)
                    })
                    .unwrap_or(0) as u8,
                shadow_color: get_color(p, "ShadowColor").unwrap_or([0.7, 0.7, 0.72]),
                prioritize_lighting_quality: get_bool(p, "PrioritizeLightingQuality")
                    .unwrap_or(false),
            },
            components: super::environment::components_from_props(p),
        }),
        PointLight | SpotLight | SurfaceLight | AreaLight => {
            Component::Light(crate::instance::LightComponent {
                enabled: get_bool(p, "Enabled").unwrap_or(true),
                shadows: get_bool(p, "Shadows").unwrap_or(false),
                color: get_color(p, "Color").unwrap_or([1.0; 3]),
                brightness: get_f32(p, "Brightness").unwrap_or(1.0),
                range: get_f32(p, "Range").unwrap_or(2.0),
                angle: get_f32(p, "Angle").unwrap_or(90.0),
                face: get_u32(p, "Face").unwrap_or(5) as u8,
                temperature: get_f32(p, "Temperature")
                    .unwrap_or(crate::instance::LightComponent::NEUTRAL_TEMPERATURE),
                source_radius: get_f32(p, "SourceRadius").unwrap_or(0.07),
                render_layer: get_u32(p, "RenderLayer").unwrap_or(0) as u8,
                width: get_f32(p, "Width").unwrap_or(1.0),
                height: get_f32(p, "Height").unwrap_or(1.0),
                two_sided: get_bool(p, "TwoSided").unwrap_or(false),
                volumetric: get_bool(p, "Volumetric").unwrap_or(false),
                volumetric_intensity: get_f32(p, "VolumetricIntensity").unwrap_or(1.0),
                contact_shadows: get_bool(p, "ContactShadows").unwrap_or(false),
                texture: get_content(p, "Texture").unwrap_or_default(),
                ies_profile: get_content(p, "IesProfile").unwrap_or_default(),
            })
        }
        LightingScenario => {
            let defaults = crate::instance::LightingScenarioComponent::default();
            Component::LightingScenario(crate::instance::LightingScenarioComponent {
                enabled: get_bool(p, "Enabled").unwrap_or(defaults.enabled),
                brightness: get_f32(p, "Brightness")
                    .map_or(defaults.brightness, |value| value.clamp(0.0, 16.0)),
                fade_time: get_f32(p, "FadeTime")
                    .map_or(defaults.fade_time, |value| value.clamp(0.0, 60.0)),
                components: super::environment::components_from_props(p),
            })
        }
        _ => unreachable!("class routed to the lighting property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Environment(service) => {
            super::environment::components_props(&service.components, p);
            let l = &service.record;
            p.insert("Brightness", PropVal::Float(l.brightness));
            p.insert("Ambient", PropVal::Color(l.ambient));
            p.insert("OutdoorAmbient", PropVal::Color(l.outdoor_ambient));
            p.insert("FogColor", PropVal::Color(l.fog_color));
            p.insert("FogStart", PropVal::Float(l.fog_start));
            p.insert("FogEnd", PropVal::Float(l.fog_end));
            p.insert("ClockTime", PropVal::Float(l.clock_time));
            p.insert("GeographicLatitude", PropVal::Float(l.geographic_latitude));
            p.insert("GlobalShadows", PropVal::Bool(l.global_shadows));
            p.insert("Outlines", PropVal::Bool(l.outlines));
            p.insert("ColorShift_Top", PropVal::Color(l.color_shift_top));
            p.insert("ColorShift_Bottom", PropVal::Color(l.color_shift_bottom));
            p.insert(
                "ExposureCompensation",
                PropVal::Float(l.exposure_compensation),
            );
            p.insert("Style", PropVal::Token(u32::from(l.style)));
            p.insert("ShadowSoftness", PropVal::Float(l.shadow_softness));
            p.insert(
                "EnvironmentDiffuseScale",
                PropVal::Float(l.environment_diffuse_scale),
            );
            p.insert(
                "EnvironmentSpecularScale",
                PropVal::Float(l.environment_specular_scale),
            );
            p.insert("ExposureMode", PropVal::Token(u32::from(l.exposure_mode)));
            p.insert("MinExposure", PropVal::Float(l.min_exposure));
            p.insert("AmbientBrightness", PropVal::Float(l.ambient_brightness));
            p.insert("MaxExposure", PropVal::Float(l.max_exposure));
            p.insert("AdaptationSpeed", PropVal::Float(l.adaptation_speed));
            p.insert("Tonemapper", PropVal::Token(u32::from(l.tonemapper)));
            p.insert("ShadowColor", PropVal::Color(l.shadow_color));
            p.insert(
                "PrioritizeLightingQuality",
                PropVal::Bool(l.prioritize_lighting_quality),
            );
        }
        Component::Light(v) => {
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert("Shadows", PropVal::Bool(v.shadows));
            p.insert("Color", PropVal::Color(v.color));
            p.insert("Brightness", PropVal::Float(v.brightness));
            p.insert("Range", PropVal::Float(v.range));
            p.insert("Angle", PropVal::Float(v.angle));
            p.insert("Face", PropVal::Token(u32::from(v.face)));
            p.insert("Temperature", PropVal::Float(v.temperature));
            p.insert("SourceRadius", PropVal::Float(v.source_radius));
            p.insert("RenderLayer", PropVal::Token(u32::from(v.render_layer)));
            p.insert("Width", PropVal::Float(v.width));
            p.insert("Height", PropVal::Float(v.height));
            p.insert("TwoSided", PropVal::Bool(v.two_sided));
            p.insert("Volumetric", PropVal::Bool(v.volumetric));
            p.insert(
                "VolumetricIntensity",
                PropVal::Float(v.volumetric_intensity),
            );
            p.insert("ContactShadows", PropVal::Bool(v.contact_shadows));
            p.insert("Texture", PropVal::Content(v.texture.clone()));
            p.insert("IesProfile", PropVal::Content(v.ies_profile.clone()));
            super::keep_declared(
                &record.class,
                p,
                &["Angle", "Face", "Width", "Height", "TwoSided"],
            );
        }
        Component::LightingScenario(v) => {
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert("Brightness", PropVal::Float(v.brightness));
            p.insert("FadeTime", PropVal::Float(v.fade_time));
            super::environment::components_props(&v.components, p);
        }
        _ => unreachable!("component routed to the lighting property codec"),
    }
}

fn parse_clock_time(value: &str) -> Option<f32> {
    let mut parts = value.split(':').map(str::trim).map(str::parse::<f32>);
    let hours = parts.next()?.ok()?;
    let minutes = parts.next().and_then(Result::ok).unwrap_or(0.0);
    let seconds = parts.next().and_then(Result::ok).unwrap_or(0.0);
    Some(hours + minutes / 60.0 + seconds / 3600.0)
}
