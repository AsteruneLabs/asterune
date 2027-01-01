use super::value::{get_bool, get_color, get_content, get_f32, get_i32, get_vector3};
use super::{PropMap, PropVal};
use crate::instance::object::ComponentKind;
use crate::instance::{
    AtmosphereComponent, CloudsComponent, Environment, EnvironmentComponent, EnvironmentComponents,
    LightmapsComponent, PostEffectComponent, SkyComponent,
};

fn fields(value: &Environment, p: &mut PropMap) {
    let f = |v: f32| PropVal::Float(v);
    let c = |v: [f32; 3]| PropVal::Color(v);
    let b = |v: bool| PropVal::Bool(v);
    let t = |v: &String| PropVal::Content(v.clone());
    match value {
        Environment::Sky(v) => {
            p.insert("SkyboxHdr", t(&v.skybox_hdr));
            p.insert("StarCount", PropVal::Int(i32::from(v.star_count)));
            p.insert("CelestialBodiesShown", b(v.celestial_bodies_shown));
            p.insert("SkyBrightness", f(v.sky_brightness));
            p.insert("TwilightGlow", f(v.twilight_glow));
            p.insert("SkyboxBrightness", f(v.skybox_brightness));
            p.insert("SkyboxRotation", f(v.skybox_rotation));
            p.insert("SunAngularSize", f(v.sun_angular_size));
            p.insert("MoonAngularSize", f(v.moon_angular_size));
            p.insert("MoonPhase", f(v.moon_phase));
            p.insert("SkyboxBk", t(&v.skybox_bk));
            p.insert("SkyboxDn", t(&v.skybox_dn));
            p.insert("SkyboxFt", t(&v.skybox_ft));
            p.insert("SkyboxLf", t(&v.skybox_lf));
            p.insert("SkyboxRt", t(&v.skybox_rt));
            p.insert("SkyboxUp", t(&v.skybox_up));
        }
        Environment::Atmosphere(v) => {
            p.insert("Density", f(v.density));
            p.insert("Color", c(v.color));
            p.insert("DecayColor", c(v.decay));
            p.insert("Glare", f(v.glare));
            p.insert("Haze", f(v.haze));
            p.insert("DistanceOffset", f(v.offset));
            p.insert("HeightFalloff", f(v.height_falloff));
            p.insert("HeightOffset", f(v.height_offset));
            p.insert("PlanetRadius", f(v.planet_radius));
            p.insert("RayleighScattering", f(v.rayleigh_scattering));
            p.insert("MieScattering", f(v.mie_scattering));
            p.insert("OzoneAbsorption", f(v.ozone_absorption));
        }
        Environment::Clouds(v) => {
            p.insert("Cover", f(v.cover));
            p.insert("Density", f(v.density));
            p.insert("Color", c(v.color));
            p.insert("WindSpeed", f(v.wind_speed));
            p.insert("WindDirection", PropVal::Vector3(v.wind_direction));
            p.insert("Altitude", f(v.altitude));
            p.insert("Thickness", f(v.thickness));
            p.insert("Detail", f(v.detail));
            p.insert("Seed", PropVal::Int(v.seed));
            p.insert("Scale", f(v.scale));
            p.insert("Variation", f(v.variation));
            p.insert("Evolution", f(v.evolution));
            p.insert("HighCover", f(v.high_cover));
            p.insert("HighImage", t(&v.high_image));
            p.insert("Enabled", b(v.enabled));
        }
        Environment::Lightmaps(v) => {
            p.insert("Enabled", b(v.enabled));
            p.insert("TexelsPerMetre", f(v.texels_per_metre));
            p.insert("MaxAtlasSize", PropVal::Int(v.max_atlas_size));
            p.insert("Padding", PropVal::Int(v.padding));
            p.insert("MaxCharts", PropVal::Int(v.max_charts));
            p.insert("Bounces", PropVal::Int(v.bounces));
            p.insert("Samples", PropVal::Int(v.samples));
            p.insert("BakedLighting", t(&v.baked_lighting));
        }
        Environment::Post(effect) => post_fields(effect, p),
    }
}

fn post_fields(effect: &PostEffectComponent, p: &mut PropMap) {
    use PostEffectComponent as E;
    let f = |v: f32| PropVal::Float(v);
    let c = |v: [f32; 3]| PropVal::Color(v);
    p.insert("Enabled", PropVal::Bool(effect.enabled()));
    match effect {
        E::Blur { size, .. } => {
            p.insert("Size", f(*size));
        }
        E::ColorCorrection {
            brightness,
            contrast,
            saturation,
            tint,
            ..
        } => {
            p.insert("Brightness", f(*brightness));
            p.insert("Contrast", f(*contrast));
            p.insert("Saturation", f(*saturation));
            p.insert("TintColor", c(*tint));
        }
        E::SunRays {
            intensity, spread, ..
        } => {
            p.insert("Intensity", f(*intensity));
            p.insert("Spread", f(*spread));
        }
        E::Bloom {
            threshold,
            size,
            intensity,
            energy_conserving,
            glow_halo,
            glow_halo_size,
            ..
        } => {
            p.insert("Intensity", f(*intensity));
            p.insert("Size", f(*size));
            p.insert("Threshold", f(*threshold));
            p.insert("EnergyConserving", PropVal::Bool(*energy_conserving));
            p.insert("GlowHalo", f(*glow_halo));
            p.insert("GlowHaloSize", f(*glow_halo_size));
        }
        E::DepthOfField {
            focus_distance,
            in_focus_radius,
            near_intensity,
            far_intensity,
            ..
        } => {
            p.insert("FocusDistance", f(*focus_distance));
            p.insert("InFocusRadius", f(*in_focus_radius));
            p.insert("NearIntensity", f(*near_intensity));
            p.insert("FarIntensity", f(*far_intensity));
        }
        E::ColorGrading {
            shadows_tint,
            midtones_tint,
            highlights_tint,
            temperature,
            tint,
            lookup_table,
            lookup_strength,
            ..
        } => {
            p.insert("ShadowsTint", c(*shadows_tint));
            p.insert("MidtonesTint", c(*midtones_tint));
            p.insert("HighlightsTint", c(*highlights_tint));
            p.insert("Temperature", f(*temperature));
            p.insert("Tint", f(*tint));
            p.insert("LookupTable", PropVal::Content(lookup_table.clone()));
            p.insert("LookupStrength", f(*lookup_strength));
        }
        E::Vignette {
            intensity,
            size,
            smoothness,
            color,
            ..
        } => {
            p.insert("Intensity", f(*intensity));
            p.insert("Size", f(*size));
            p.insert("Smoothness", f(*smoothness));
            p.insert("Color", c(*color));
        }
        E::ChromaticAberration { intensity, .. } | E::MotionBlur { intensity, .. } => {
            p.insert("Intensity", f(*intensity));
        }
        E::LensDistortion {
            intensity, zoom, ..
        } => {
            p.insert("Intensity", f(*intensity));
            p.insert("Zoom", f(*zoom));
        }
        E::FilmGrain {
            intensity, size, ..
        } => {
            p.insert("Intensity", f(*intensity));
            p.insert("Size", f(*size));
        }
        E::LocalExposure {
            highlight_contrast,
            shadow_contrast,
            detail_strength,
            ..
        } => {
            p.insert("HighlightContrastScale", f(*highlight_contrast));
            p.insert("ShadowContrastScale", f(*shadow_contrast));
            p.insert("DetailStrength", f(*detail_strength));
        }
        E::GlobalIllumination {
            indirect_intensity, ..
        } => {
            p.insert("IndirectIntensity", f(*indirect_intensity));
        }
        E::LensFlare {
            intensity,
            threshold,
            color,
            halo,
            dirt,
            ..
        } => {
            p.insert("Intensity", f(*intensity));
            p.insert("Threshold", f(*threshold));
            p.insert("Color", c(*color));
            p.insert("Halo", f(*halo));
            p.insert("Dirt", f(*dirt));
        }
        E::Wetness {
            wetness,
            puddles,
            rain,
            ..
        } => {
            p.insert("Wetness", f(*wetness));
            p.insert("Puddles", f(*puddles));
            p.insert("Rain", f(*rain));
        }
        E::Snow { coverage, .. } => {
            p.insert("Coverage", f(*coverage));
        }
        E::Fog(fog) => {
            p.insert("Density", f(fog.density));
            p.insert("Color", c(fog.color));
            p.insert("Height", f(fog.height));
            p.insert("HeightFalloff", f(fog.height_falloff));
            p.insert("StartDistance", f(fog.start_distance));
            p.insert("Anisotropy", f(fog.anisotropy));
            p.insert("Emission", c(fog.emission));
            p.insert("EmissionBrightness", f(fog.emission_brightness));
            p.insert("SunScattering", f(fog.sun_scattering));
            p.insert("LightScattering", f(fog.light_scattering));
            p.insert("AmbientScattering", f(fog.ambient_scattering));
            p.insert("MultipleScattering", f(fog.multiple_scattering));
            p.insert("Diffusion", f(fog.diffusion));
            p.insert("DiffusionSize", f(fog.diffusion_size));
            p.insert("Noise", f(fog.noise));
            p.insert("NoiseScale", f(fog.noise_scale));
            p.insert("NoiseVelocity", PropVal::Vector3(fog.noise_velocity));
            p.insert("Volumetric", PropVal::Bool(fog.volumetric));
            p.insert("VolumetricDistance", f(fog.volumetric_distance));
            p.insert("Smoothing", f(fog.smoothing));
        }
    }
}

fn from_fields(kind: ComponentKind, p: &PropMap) -> Option<Environment> {
    let mut value = Environment::default_of(kind)?;
    let f = |name: &str, held: &mut f32| *held = get_f32(p, name).unwrap_or(*held);
    let c = |name: &str, held: &mut [f32; 3]| *held = get_color(p, name).unwrap_or(*held);
    let b = |name: &str, held: &mut bool| *held = get_bool(p, name).unwrap_or(*held);
    let t = |name: &str, held: &mut String| {
        if let Some(value) = get_content(p, name) {
            *held = value;
        }
    };
    match &mut value {
        Environment::Sky(v) => {
            let v: &mut SkyComponent = v;
            t("SkyboxHdr", &mut v.skybox_hdr);
            if let Some(count) = get_i32(p, "StarCount") {
                v.star_count = count.clamp(0, 5000) as u16;
            }
            b("CelestialBodiesShown", &mut v.celestial_bodies_shown);
            f("SkyBrightness", &mut v.sky_brightness);
            f("TwilightGlow", &mut v.twilight_glow);
            f("SkyboxBrightness", &mut v.skybox_brightness);
            f("SkyboxRotation", &mut v.skybox_rotation);
            f("SunAngularSize", &mut v.sun_angular_size);
            f("MoonAngularSize", &mut v.moon_angular_size);
            f("MoonPhase", &mut v.moon_phase);
            t("SkyboxBk", &mut v.skybox_bk);
            t("SkyboxDn", &mut v.skybox_dn);
            t("SkyboxFt", &mut v.skybox_ft);
            t("SkyboxLf", &mut v.skybox_lf);
            t("SkyboxRt", &mut v.skybox_rt);
            t("SkyboxUp", &mut v.skybox_up);
        }
        Environment::Atmosphere(v) => {
            let v: &mut AtmosphereComponent = v;
            f("Density", &mut v.density);
            c("Color", &mut v.color);
            c("DecayColor", &mut v.decay);
            f("Glare", &mut v.glare);
            f("Haze", &mut v.haze);
            f("DistanceOffset", &mut v.offset);
            f("HeightFalloff", &mut v.height_falloff);
            f("HeightOffset", &mut v.height_offset);
            f("PlanetRadius", &mut v.planet_radius);
            f("RayleighScattering", &mut v.rayleigh_scattering);
            f("MieScattering", &mut v.mie_scattering);
            f("OzoneAbsorption", &mut v.ozone_absorption);
        }
        Environment::Clouds(v) => {
            let v: &mut CloudsComponent = v;
            f("Cover", &mut v.cover);
            f("Density", &mut v.density);
            c("Color", &mut v.color);
            f("WindSpeed", &mut v.wind_speed);
            v.wind_direction = get_vector3(p, "WindDirection").unwrap_or(v.wind_direction);
            f("Altitude", &mut v.altitude);
            f("Thickness", &mut v.thickness);
            f("Detail", &mut v.detail);
            v.seed = get_i32(p, "Seed").unwrap_or(v.seed);
            f("Scale", &mut v.scale);
            f("Variation", &mut v.variation);
            f("Evolution", &mut v.evolution);
            f("HighCover", &mut v.high_cover);
            t("HighImage", &mut v.high_image);
            b("Enabled", &mut v.enabled);
        }
        Environment::Lightmaps(v) => {
            let v: &mut LightmapsComponent = v;
            b("Enabled", &mut v.enabled);
            f("TexelsPerMetre", &mut v.texels_per_metre);
            v.texels_per_metre = v.texels_per_metre.clamp(0.05, 64.0);
            let int = |name: &str, value: &mut i32, low: i32, high: i32| {
                *value = get_i32(p, name).unwrap_or(*value).clamp(low, high);
            };
            int("MaxAtlasSize", &mut v.max_atlas_size, 128, 8192);
            int("Padding", &mut v.padding, 0, 16);
            int("MaxCharts", &mut v.max_charts, 1, 4096);
            int("Bounces", &mut v.bounces, 1, 4);
            int("Samples", &mut v.samples, 8, 4096);
            if let Some(content) = get_content(p, "BakedLighting") {
                v.baked_lighting = content;
            }
        }
        Environment::Post(effect) => {
            use PostEffectComponent as E;
            b("Enabled", effect.enabled_mut());
            match effect {
                E::Blur { size, .. } => f("Size", size),
                E::ColorCorrection {
                    brightness,
                    contrast,
                    saturation,
                    tint,
                    ..
                } => {
                    f("Brightness", brightness);
                    f("Contrast", contrast);
                    f("Saturation", saturation);
                    c("TintColor", tint);
                }
                E::SunRays {
                    intensity, spread, ..
                } => {
                    f("Intensity", intensity);
                    f("Spread", spread);
                }
                E::Bloom {
                    threshold,
                    size,
                    intensity,
                    energy_conserving,
                    glow_halo,
                    glow_halo_size,
                    ..
                } => {
                    f("Intensity", intensity);
                    f("Size", size);
                    f("Threshold", threshold);
                    b("EnergyConserving", energy_conserving);
                    f("GlowHalo", glow_halo);
                    f("GlowHaloSize", glow_halo_size);
                }
                E::DepthOfField {
                    focus_distance,
                    in_focus_radius,
                    near_intensity,
                    far_intensity,
                    ..
                } => {
                    f("FocusDistance", focus_distance);
                    f("InFocusRadius", in_focus_radius);
                    f("NearIntensity", near_intensity);
                    f("FarIntensity", far_intensity);
                }
                E::ColorGrading {
                    shadows_tint,
                    midtones_tint,
                    highlights_tint,
                    temperature,
                    tint,
                    lookup_table,
                    lookup_strength,
                    ..
                } => {
                    c("ShadowsTint", shadows_tint);
                    c("MidtonesTint", midtones_tint);
                    c("HighlightsTint", highlights_tint);
                    f("Temperature", temperature);
                    f("Tint", tint);
                    t("LookupTable", lookup_table);
                    f("LookupStrength", lookup_strength);
                }
                E::Vignette {
                    intensity,
                    size,
                    smoothness,
                    color,
                    ..
                } => {
                    f("Intensity", intensity);
                    f("Size", size);
                    f("Smoothness", smoothness);
                    c("Color", color);
                }
                E::ChromaticAberration { intensity, .. } | E::MotionBlur { intensity, .. } => {
                    f("Intensity", intensity);
                }
                E::LensDistortion {
                    intensity, zoom, ..
                } => {
                    f("Intensity", intensity);
                    f("Zoom", zoom);
                }
                E::FilmGrain {
                    intensity, size, ..
                } => {
                    f("Intensity", intensity);
                    f("Size", size);
                }
                E::LocalExposure {
                    highlight_contrast,
                    shadow_contrast,
                    detail_strength,
                    ..
                } => {
                    f("HighlightContrastScale", highlight_contrast);
                    f("ShadowContrastScale", shadow_contrast);
                    f("DetailStrength", detail_strength);
                }
                E::GlobalIllumination {
                    indirect_intensity, ..
                } => f("IndirectIntensity", indirect_intensity),
                E::LensFlare {
                    intensity,
                    threshold,
                    color,
                    halo,
                    dirt,
                    ..
                } => {
                    f("Intensity", intensity);
                    f("Threshold", threshold);
                    c("Color", color);
                    f("Halo", halo);
                    f("Dirt", dirt);
                }
                E::Wetness {
                    wetness,
                    puddles,
                    rain,
                    ..
                } => {
                    f("Wetness", wetness);
                    f("Puddles", puddles);
                    f("Rain", rain);
                }
                E::Snow { coverage, .. } => f("Coverage", coverage),
                E::Fog(fog) => {
                    f("Density", &mut fog.density);
                    c("Color", &mut fog.color);
                    f("Height", &mut fog.height);
                    f("HeightFalloff", &mut fog.height_falloff);
                    f("StartDistance", &mut fog.start_distance);
                    f("Anisotropy", &mut fog.anisotropy);
                    c("Emission", &mut fog.emission);
                    f("EmissionBrightness", &mut fog.emission_brightness);
                    f("SunScattering", &mut fog.sun_scattering);
                    f("LightScattering", &mut fog.light_scattering);
                    f("AmbientScattering", &mut fog.ambient_scattering);
                    f("MultipleScattering", &mut fog.multiple_scattering);
                    f("Diffusion", &mut fog.diffusion);
                    f("DiffusionSize", &mut fog.diffusion_size);
                    f("Noise", &mut fog.noise);
                    f("NoiseScale", &mut fog.noise_scale);
                    fog.noise_velocity =
                        get_vector3(p, "NoiseVelocity").unwrap_or(fog.noise_velocity);
                    b("Volumetric", &mut fog.volumetric);
                    f("VolumetricDistance", &mut fog.volumetric_distance);
                    f("Smoothing", &mut fog.smoothing);
                }
            }
        }
    }
    Some(value)
}

pub(crate) fn components_props(components: &EnvironmentComponents, p: &mut PropMap) {
    for component in components.iter() {
        component_props(component, p);
    }
}

pub(crate) fn component_props(component: &EnvironmentComponent, p: &mut PropMap) {
    let kind = component.kind();
    p.insert(kind.saved_key(), PropVal::Bool(true));
    let mut own = PropMap::new();
    fields(&component.value, &mut own);
    for (name, value) in own {
        p.insert(field_prop(kind, name), value);
    }
}

pub(crate) fn components_from_props(p: &PropMap) -> EnvironmentComponents {
    let mut components = EnvironmentComponents::default();
    for kind in ComponentKind::ALL {
        if !kind.environment() || !matches!(p.get(kind.saved_key()), Some(PropVal::Bool(true))) {
            continue;
        }
        let prefix = format!("{}.", kind.name());
        let own: PropMap = p
            .iter()
            .filter_map(|(name, value)| {
                let field = name.strip_prefix(prefix.as_str())?;
                let field = intern(kind, field)?;
                Some((field, settle(kind, field, value.clone())?))
            })
            .collect();
        if let Some(value) = from_fields(kind, &own) {
            components.insert(EnvironmentComponent::new(value));
        }
    }
    components
}

fn settle(kind: ComponentKind, field: &str, value: PropVal) -> Option<PropVal> {
    let range = kind.info().field(field).and_then(|info| info.range);
    let wrap = match (kind, field) {
        (ComponentKind::Sky, "SkyboxRotation") => Some(360.0),
        (ComponentKind::Sky, "MoonPhase") => Some(1.0),
        _ => None,
    };
    Some(match value {
        PropVal::Float(v) if v.is_nan() => return None,
        PropVal::Float(v) => PropVal::Float(match (wrap, range) {
            (Some(turn), _) if v.is_finite() => v.rem_euclid(turn),
            (_, Some((low, high))) => v.clamp(low as f32, high as f32),
            _ => v,
        }),
        PropVal::Int(v) => PropVal::Int(match range {
            Some((low, high)) => v.clamp(low as i32, high as i32),
            None => v,
        }),
        other => other,
    })
}

fn field_prop(kind: ComponentKind, field: &str) -> &'static str {
    super::objects::field_prop(kind, field)
        .unwrap_or_else(|| panic!("{}.{field} is not in FIELDS", kind.name()))
}

fn intern(kind: ComponentKind, field: &str) -> Option<&'static str> {
    super::objects::FIELDS
        .iter()
        .find(|spec| spec.kind == kind && spec.field() == field)
        .map(|spec| spec.field())
}

pub(crate) fn defaults(kind: ComponentKind) -> PropMap {
    let mut components = EnvironmentComponents::default();
    if let Some(value) = Environment::default_of(kind) {
        components.insert(EnvironmentComponent::new(value));
    }
    let mut p = PropMap::new();
    components_props(&components, &mut p);
    p.remove(kind.saved_key());
    p
}
