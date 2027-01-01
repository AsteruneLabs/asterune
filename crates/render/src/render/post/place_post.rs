use crate::render::effects;
use crate::render::post::local_exposure::LocalExposureSettings;
use crate::settings::QualityProfile;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthOfFieldSettings {
    pub focus_distance: f32,
    pub in_focus_radius: f32,
    pub near_intensity: f32,
    pub far_intensity: f32,
}

impl DepthOfFieldSettings {
    pub fn is_active(&self) -> bool {
        self.near_intensity > 0.001 || self.far_intensity > 0.001
    }
}

pub struct PlacePostEffects {
    pub settings: effects::PostProcess,
    pub grading_table: Option<(String, f32)>,
    pub depth_of_field: Option<DepthOfFieldSettings>,
    pub local_exposure: LocalExposureSettings,
    pub global_illumination: crate::render::lighting::dynamic_gi::PlaceGi,
    pub weather: [f32; 3],
    pub snow: f32,
    pub fog: Option<crate::render::sky::fog_layer::FogSettings>,
}

fn sanitize(value: f32, low: f32, high: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

pub fn place_post_effects(
    world: &asterune_runtime::world::World,
    quality: &QualityProfile,
) -> PlacePostEffects {
    use asterune_runtime::instance::PostEffectComponent;
    use glam::Vec3;

    let mut settings = effects::PostProcess::default();
    let mut grading_table: Option<(String, f32)> = None;
    let mut depth_of_field: Option<DepthOfFieldSettings> = None;
    let mut local_exposure: Option<LocalExposureSettings> = None;
    let mut global_illumination = crate::render::lighting::dynamic_gi::PlaceGi::default();
    let mut neon: Option<(f32, f32)> = None;
    let mut weather = [0.0f32; 3];
    let mut snow = 0.0f32;
    let mut fog = None;
    let effects = world.post_effects();
    for effect in &effects {
        match effect {
            PostEffectComponent::Blur {
                enabled: true,
                size,
            } => settings.blur = settings.blur.max(*size),
            PostEffectComponent::ColorCorrection {
                enabled: true,
                brightness,
                contrast,
                saturation,
                tint,
            } => {
                settings.brightness += *brightness;
                settings.contrast += *contrast;
                settings.saturation += *saturation;
                settings.tint *= Vec3::from_array(*tint);
            }
            PostEffectComponent::Bloom {
                enabled: true,
                threshold,
                size,
                intensity,
                energy_conserving,
                glow_halo,
                glow_halo_size,
            } if quality.glow => {
                settings.bloom_threshold = *threshold;
                settings.bloom_size = *size;
                settings.bloom_intensity = *intensity;
                settings.bloom_energy_conserving = *energy_conserving;
                let glow = sanitize(*glow_halo, 0.0, 8.0, 1.0);
                let reach = sanitize(*glow_halo_size, 0.25, 4.0, 1.0);
                neon = Some((glow, reach));
            }
            PostEffectComponent::ColorGrading {
                enabled: true,
                shadows_tint,
                midtones_tint,
                highlights_tint,
                temperature,
                tint,
                lookup_table,
                lookup_strength,
            } => {
                settings.grade_shadows = Vec3::from_array(*shadows_tint);
                settings.grade_midtones = Vec3::from_array(*midtones_tint);
                settings.grade_highlights = Vec3::from_array(*highlights_tint);
                settings.white_balance = [*temperature, *tint];
                if !lookup_table.trim().is_empty() {
                    grading_table = Some((lookup_table.clone(), *lookup_strength));
                }
            }
            PostEffectComponent::Vignette {
                enabled: true,
                intensity,
                size,
                smoothness,
                color,
            } => {
                settings.vignette = [*intensity, *size, *smoothness];
                settings.vignette_color = Vec3::from_array(*color);
            }
            PostEffectComponent::ChromaticAberration {
                enabled: true,
                intensity,
            } => settings.chromatic_aberration = settings.chromatic_aberration.max(*intensity),
            PostEffectComponent::LensDistortion {
                enabled: true,
                intensity,
                zoom,
            } => {
                settings.distortion = *intensity;
                settings.distortion_zoom = *zoom;
            }
            PostEffectComponent::FilmGrain {
                enabled: true,
                intensity,
                size,
            } => {
                settings.grain = settings.grain.max(*intensity);
                settings.grain_size = *size;
            }
            PostEffectComponent::MotionBlur {
                enabled: true,
                intensity,
            } if quality.glow => settings.motion_blur = settings.motion_blur.max(*intensity),
            PostEffectComponent::LocalExposure {
                enabled: true,
                highlight_contrast,
                shadow_contrast,
                detail_strength,
            } => {
                let highlight = sanitize(*highlight_contrast, 0.0, 1.0, 1.0);
                let shadow = sanitize(*shadow_contrast, 0.0, 1.0, 1.0);
                let settings = local_exposure.get_or_insert(LocalExposureSettings {
                    highlight_contrast: highlight,
                    shadow_contrast: shadow,
                    ..LocalExposureSettings::OFF
                });
                settings.highlight_contrast = settings.highlight_contrast.min(highlight);
                settings.shadow_contrast = settings.shadow_contrast.min(shadow);
                settings.detail = sanitize(*detail_strength, 0.0, 4.0, 1.0);
            }
            PostEffectComponent::GlobalIllumination {
                enabled,
                indirect_intensity,
            } => {
                global_illumination.enabled =
                    Some(global_illumination.enabled.unwrap_or(true) && *enabled);
                if *enabled {
                    global_illumination.intensity *= sanitize(*indirect_intensity, 0.0, 4.0, 1.0);
                }
            }
            PostEffectComponent::Wetness {
                enabled: true,
                wetness,
                puddles,
                rain,
            } => {
                weather[0] = weather[0].max(sanitize(*wetness, 0.0, 1.0, 0.0));
                weather[1] = weather[1].max(sanitize(*puddles, 0.0, 1.0, 0.0));
                weather[2] = weather[2].max(sanitize(*rain, 0.0, 1.0, 0.0));
            }
            PostEffectComponent::Snow {
                enabled: true,
                coverage,
            } => snow = snow.max(sanitize(*coverage, 0.0, 1.0, 0.0)),
            PostEffectComponent::Fog(effect) => {
                fog = crate::render::sky::fog_layer::FogSettings::new(effect, world.clock());
            }
            PostEffectComponent::LensFlare {
                enabled: true,
                intensity,
                threshold,
                color,
                halo,
                dirt,
            } if quality.glow => {
                let intensity = sanitize(*intensity, 0.0, 4.0, 1.0);
                let threshold = sanitize(*threshold, 0.0, 50.0, 8.0);
                let halo = sanitize(*halo, 0.0, 2.0, 0.5);
                let dirt = sanitize(*dirt, 0.0, 2.0, 0.0);
                settings.lens_flare = [intensity, threshold, halo, dirt];
                settings.lens_flare_color = Vec3::from_array(*color).max(Vec3::ZERO);
            }
            PostEffectComponent::SunRays {
                enabled: true,
                intensity,
                spread,
            } => {
                settings.rays_intensity = *intensity;
                settings.rays_spread = *spread;
            }
            PostEffectComponent::DepthOfField {
                enabled: true,
                focus_distance,
                in_focus_radius,
                near_intensity,
                far_intensity,
            } => {
                let candidate = DepthOfFieldSettings {
                    focus_distance: *focus_distance,
                    in_focus_radius: *in_focus_radius,
                    near_intensity: *near_intensity,
                    far_intensity: *far_intensity,
                };
                if candidate.is_active()
                    && depth_of_field.is_none_or(|current| {
                        candidate.near_intensity + candidate.far_intensity
                            > current.near_intensity + current.far_intensity
                    })
                {
                    depth_of_field = Some(candidate);
                }
            }
            _ => {}
        }
    }
    if let Some((glow, reach)) = neon {
        settings.glow_halo = glow;
        settings.glow_halo_size = reach;
    }
    let local_exposure = local_exposure.unwrap_or(if world.lighting.is_realistic() {
        LocalExposureSettings::REALISTIC_DEFAULT
    } else {
        LocalExposureSettings::OFF
    });
    PlacePostEffects {
        settings,
        grading_table,
        depth_of_field,
        local_exposure,
        global_illumination,
        weather,
        snow,
        fog,
    }
}

pub fn project_sun_rays(
    settings: &mut effects::PostProcess,
    view_projection: glam::Mat4,
    sun: glam::Vec3,
) {
    if settings.rays_intensity <= 0.0
        && !settings.wants_lens_flare()
        && settings.bloom_intensity <= 0.0
    {
        return;
    }
    let clip = view_projection * sun.extend(0.0);
    if clip.w <= 0.0 {
        settings.sun_visible = 0.0;
        return;
    }
    let ndc = clip.truncate() / clip.w;
    settings.sun_uv = glam::Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    settings.sun_visible = if (-1.5..=1.5).contains(&ndc.x) && (-1.5..=1.5).contains(&ndc.y) {
        1.0
    } else {
        0.0
    };
}

#[cfg(test)]
mod tests {
    use asterune_runtime::instance::object::{BuiltinComponent, ComponentKind};
    use asterune_runtime::instance::{
        Environment, EnvironmentComponent, InstanceId, PostEffectComponent,
    };
    use asterune_runtime::world::World;

    use super::*;
    use crate::settings::Quality;

    fn effect(
        world: &mut World,
        host: InstanceId,
        kind: ComponentKind,
        edit: impl FnOnce(&mut PostEffectComponent),
    ) {
        let mut effect = PostEffectComponent::default_of(kind).unwrap();
        edit(&mut effect);
        let component = BuiltinComponent::Environment(Box::new(EnvironmentComponent::new(
            Environment::Post(effect),
        )));
        world.add_builtin(host, component).unwrap();
    }

    #[test]
    fn place_post_effects_from_lighting() {
        let mut world = World::new();
        let lighting = world.environment_or_new();
        effect(&mut world, lighting, ComponentKind::Vignette, |_| {});
        effect(&mut world, lighting, ComponentKind::Bloom, |_| {});
        effect(&mut world, lighting, ComponentKind::MotionBlur, |_| {});
        let elsewhere = world
            .create_instance(asterune_runtime::instance::ClassId::Camera)
            .unwrap();
        effect(&mut world, elsewhere, ComponentKind::FilmGrain, |grain| {
            if let PostEffectComponent::FilmGrain { intensity, .. } = grain {
                *intensity = 0.9;
            }
        });

        let ultra = place_post_effects(&world, &Quality::Ultra.profile());
        assert!(
            ultra.settings.vignette[0] > 0.0,
            "Lighting's vignette draws"
        );
        assert!(ultra.settings.bloom_intensity > 0.0 && ultra.settings.motion_blur > 0.0);
        assert_eq!(
            ultra.settings.grain, 0.0,
            "the other camera's grain does not"
        );

        let low = place_post_effects(&world, &Quality::Low.profile());
        assert_eq!(
            low.settings.bloom_intensity, 0.0,
            "no glow preset, no bloom"
        );
        assert_eq!(low.settings.motion_blur, 0.0);
        assert!(low.settings.vignette[0] > 0.0, "a vignette is not glow");

        world
            .remove_builtin(lighting, ComponentKind::Vignette)
            .unwrap();
        let off = place_post_effects(&world, &Quality::Ultra.profile());
        assert_eq!(off.settings.vignette[0], 0.0, "taking it off turns it off");
    }

    #[test]
    fn place_fog_comes_from_fog_component() {
        let mut world = World::new();
        let lighting = world.environment_or_new();
        let profile = Quality::Ultra.profile();
        assert!(place_post_effects(&world, &profile).fog.is_none());

        effect(&mut world, lighting, ComponentKind::Fog, |fog| {
            if let PostEffectComponent::Fog(fog) = fog {
                fog.density = 0.2;
                fog.color = [1.0, 0.5, 0.0];
                fog.height_falloff = 50.0;
                fog.diffusion = 3.0;
            }
        });
        let fog = place_post_effects(&world, &profile)
            .fog
            .expect("a Fog draws");
        assert_eq!(fog.density, 0.2);
        assert!(
            (fog.albedo - glam::Vec3::new(1.0, 0.214, 0.0))
                .abs()
                .max_element()
                < 1e-3
        );
        assert_eq!(fog.inverse_falloff, 0.02);
        assert_eq!(fog.diffusion, 1.0, "kept to its range");

        world.remove_builtin(lighting, ComponentKind::Fog).unwrap();
        effect(&mut world, lighting, ComponentKind::Fog, |fog| {
            if let PostEffectComponent::Fog(fog) = fog {
                fog.enabled = false;
            }
        });
        assert!(
            place_post_effects(&world, &profile).fog.is_none(),
            "a Fog switched off draws nothing"
        );
    }

    #[test]
    fn bloom_and_sun_rays_use_independent_parameters() {
        let mut world = World::new();
        let lighting = world.environment_or_new();
        effect(&mut world, lighting, ComponentKind::Bloom, |bloom| {
            if let PostEffectComponent::Bloom { threshold, .. } = bloom {
                *threshold = 3.5;
            }
        });
        effect(&mut world, lighting, ComponentKind::SunRays, |rays| {
            if let PostEffectComponent::SunRays { spread, .. } = rays {
                *spread = 0.3;
            }
        });
        let ultra = place_post_effects(&world, &Quality::Ultra.profile());
        assert_eq!(ultra.settings.bloom_threshold, 3.5, "above the starting 1");
        assert_eq!(ultra.settings.rays_spread, 0.3, "below the starting 1");

        let camera = world.current_camera().unwrap();
        effect(&mut world, camera, ComponentKind::Bloom, |bloom| {
            if let PostEffectComponent::Bloom { threshold, .. } = bloom {
                *threshold = 2.5;
            }
        });
        let both = place_post_effects(&world, &Quality::Ultra.profile());
        assert_eq!(both.settings.bloom_threshold, 2.5);
        assert_eq!(
            both.settings.rays_spread, 0.3,
            "Lighting's sun rays still draw"
        );
    }

    #[test]
    fn lighting_lens_flare_projects_sun() {
        let mut world = World::new();
        let lighting = world.environment_or_new();
        let none = place_post_effects(&world, &Quality::Ultra.profile());
        assert!(!none.settings.wants_lens_flare(), "no effect, no flare");

        effect(&mut world, lighting, ComponentKind::LensFlare, |flare| {
            if let PostEffectComponent::LensFlare { dirt, .. } = flare {
                *dirt = 0.7;
            }
        });
        let mut ultra = place_post_effects(&world, &Quality::Ultra.profile()).settings;
        assert!(ultra.wants_lens_flare());
        assert_eq!(
            ultra.lens_flare,
            [1.0, 8.0, 0.5, 0.7],
            "the effect's defaults and dirt"
        );

        let view = glam::camera::rh::proj::directx::perspective(1.2, 16.0 / 9.0, 0.1, 1000.0);
        project_sun_rays(&mut ultra, view, glam::Vec3::NEG_Z);
        assert_eq!(ultra.sun_visible, 1.0);
        assert!((ultra.sun_uv - glam::Vec2::splat(0.5)).length() < 1e-4);

        let moved = view
            * glam::camera::rh::view::look_to_mat4(
                glam::Vec3::new(30.0, 2.0, -40.0),
                glam::Vec3::NEG_Z,
                glam::Vec3::Y,
            );
        project_sun_rays(&mut ultra, moved, glam::Vec3::NEG_Z);
        assert_eq!(ultra.sun_visible, 1.0);
        assert!(
            (ultra.sun_uv - glam::Vec2::splat(0.5)).length() < 1e-4,
            "{}",
            ultra.sun_uv
        );

        let low = place_post_effects(&world, &Quality::Low.profile());
        assert!(!low.settings.wants_lens_flare(), "no glow preset, no flare");
    }
}
