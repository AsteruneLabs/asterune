use asterune_core_types::enums::{RENDER_LAYER_VIEWMODEL, SCENE_FRAMING_FIT, SCENE_FRAMING_MANUAL};
use asterune_runtime::reflection::UDimValue;
use bytemuck::Zeroable;

use crate::mesh;
use crate::render::constants::SHADOW_CASCADES;
use crate::render::depth::perspective_reverse_z;
use crate::render::geometry::bundle::{StaticInstance, draw_ranges};
use crate::render::geometry::mesh::{Geometry, GpuMesh, local_bounding_sphere, pack_surface_types};
use crate::render::gfx::Gfx;
use crate::render::gpu_lease::GpuLease;
use crate::render::gui::GuiRenderData;
use crate::render::lighting::environment_maps::{
    EnvironmentPrefilter, create_environment_texture, environment_level_roughness,
};
#[cfg(feature = "render-shadows")]
use crate::render::lighting::shadow::{
    ShadowQuality, frustum_slice_sphere, quantize_shadow_radius, shadow_ortho, sun_cascades,
};
use crate::render::multisample::scene_sampled_shader_for;
use crate::render::pipelines::{ENVIRONMENT_MIP_LEVELS, ENVIRONMENT_SIZE};
#[cfg(feature = "render-post")]
use crate::render::post::place_post::DepthOfFieldSettings;
use crate::render::post::temporal::TemporalView;
#[cfg(feature = "render-shadows")]
use crate::render::shaders::SHADOW_SHADER_SOURCE;
use crate::render::shaders::{
    CAMERA_UNIFORMS_SOURCE, GLOW_SOURCE_SHADER_SOURCE, SKY_SHADER_SOURCE,
    WATER_DEPTH_SHADER_SOURCE, WATER_SHADER_SOURCE, WORLD_SHADER_SOURCE,
};
use crate::render::uniforms::{CameraUniforms, ModelUniforms, SkyUniforms, sky_ray_matrix};
use crate::render::{ParticleBatcher, buffers, scene};

#[cfg(feature = "render-shadows")]
const FOV_Y_RADIANS: f32 = 70_f32.to_radians();

#[test]
fn unit_cube_bounding_sphere() {
    let (vertices, _) = mesh::cuboid(glam::Vec3::ONE);
    let (center, radius) = local_bounding_sphere(&vertices);
    assert!(center.length() < 1e-4);
    assert!((radius - 0.866_025_4).abs() < 1e-4);
}

#[test]
fn large_geometry_culled_by_bounds() {
    let (half, thickness) = (75.0, 4.0);
    let (vertices, _) = mesh::cuboid(glam::Vec3::new(half * 2.0, thickness, half * 2.0));
    let (local_center, local_radius) = local_bounding_sphere(&vertices);
    assert!(local_radius > half, "floor bound collapsed: {local_radius}");

    let model = glam::Mat4::from_translation(glam::Vec3::new(0.0, -thickness * 0.5, 0.0));
    let max_scale = model
        .x_axis
        .truncate()
        .length()
        .max(model.y_axis.truncate().length())
        .max(model.z_axis.truncate().length());
    let bounds = scene::BoundingSphere {
        center: model.transform_point3(local_center),
        radius: local_radius * max_scale,
    };

    let eye = glam::Vec3::new(-26.0, 20.0, -34.0);
    let forward = glam::Vec3::new(-26.0, -5.0, -34.0).normalize();
    let view = glam::camera::rh::view::look_at_mat4(eye, eye + forward, glam::Vec3::Y);
    let projection =
        glam::camera::rh::proj::directx::perspective(70_f32.to_radians(), 16.0 / 9.0, 0.1, 2000.0);
    let frustum = scene::Frustum::from_view_projection(projection * view);
    assert!(
        frustum.intersects(bounds),
        "floor wrongly culled with correct bounds"
    );

    let broken = scene::BoundingSphere {
        center: glam::Vec3::new(0.0, -thickness * 0.5, 0.0),
        radius: 0.866_025_4,
    };
    assert!(
        !frustum.intersects(broken),
        "sanity: the old tiny bound should have been culled here"
    );
}

#[test]
fn static_instance_keeps_every_material_id() {
    use asterune_core_types::enums;

    for id in 0..enums::MATERIALS.len() as u8 {
        let instance = StaticInstance::part(glam::Mat4::IDENTITY, [1.0; 4], id, "", [0; 6], 0.0);
        assert_eq!(instance.material() & 0xff, u32::from(id));
    }
}

#[test]
fn materials_have_distinct_physics() {
    use asterune_core_types::enums;

    let plastic = enums::material_physical_properties(enums::MATERIAL_PLASTIC);
    for (id, (name, _)) in enums::MATERIALS.iter().enumerate() {
        let properties = enums::material_physical_properties(id as u8);
        let is_plastic_family = matches!(*name, "Plastic" | "GlossyPlastic" | "Glow");
        if !is_plastic_family {
            assert!(
                properties != plastic,
                "{name} fell back to Plastic's physical properties"
            );
        }
        assert!(properties.density > 0.0, "{name} has no density");
    }
}

#[test]
fn surface_types_pack_in_normal_order() {
    assert_eq!(pack_surface_types([0, 1, 2, 3, 4, 10]), 0x00a4_3210);
}

#[test]
fn static_cluster_batch_limit() {
    assert_eq!(draw_ranges(24, 1_365).collect::<Vec<_>>(), vec![0..1_365]);
    assert_eq!(
        draw_ranges(24, 1_366).collect::<Vec<_>>(),
        vec![0..1_365, 1_365..1_366]
    );
}

#[test]
fn prefilter_levels_match_roughness_selection() {
    for level in 0..ENVIRONMENT_MIP_LEVELS {
        let roughness = environment_level_roughness(level);
        let selected = (roughness * roughness * (ENVIRONMENT_MIP_LEVELS - 1) as f32)
            .clamp(0.0, (ENVIRONMENT_MIP_LEVELS - 1) as f32);
        assert!(
            (selected - level as f32).abs() < 1e-4,
            "level {level} is filtered for roughness {roughness}, which selects {selected}"
        );
    }
    assert!(WORLD_SHADER_SOURCE.contains("roughness * roughness * 8.0"));
}

#[test]
fn reverse_z_depth_precision() {
    let cameras = [
        (
            "game",
            perspective_reverse_z(70_f32.to_radians(), 16.0 / 9.0, 0.05, 2_000.0),
        ),
        (
            "editor",
            perspective_reverse_z(50_f32.to_radians(), 16.0 / 9.0, 0.1, 100_000.0),
        ),
    ];
    for (name, projection) in cameras {
        for distance in [10.0_f32, 200.0, 500.0, 1_000.0, 1_500.0, 1_900.0] {
            let depth_at = |z: f32| {
                let clip = projection * glam::Vec4::new(0.0, 0.0, -z, 1.0);
                clip.z / clip.w
            };
            let near_face = depth_at(distance);
            let far_face = depth_at(distance + 0.25);
            let separation = near_face - far_face;
            assert!(
                separation > 0.0,
                "{name} at {distance}: the nearer surface is not the greater depth"
            );
            let spacing = (near_face.max(f32::MIN_POSITIVE) * f32::EPSILON).max(f32::MIN_POSITIVE);
            assert!(
                separation > spacing * 8.0,
                "{name} at {distance} metres, a quarter metre is {separation} of depth against a \
                 float spacing of {spacing} — the buffer cannot separate the two surfaces"
            );
        }
    }
}

#[test]
fn smoothstep_edges_ascending() {
    let sources: [(&str, &str); 8] = [
        ("sky.wgsl", SKY_SHADER_SOURCE.get()),
        ("world.wgsl", WORLD_SHADER_SOURCE.get()),
        ("water.wgsl", WATER_SHADER_SOURCE.get()),
        ("overlay.wgsl", wgsl!("overlay")),
        ("editor_grid.wgsl", wgsl!("editor_grid")),
        ("screen_lighting.wgsl", wgsl!("screen_lighting")),
        ("screen_trace.wgsl", wgsl!("screen_trace")),
        ("glow_source.wgsl", GLOW_SOURCE_SHADER_SOURCE.get()),
    ];
    for (name, source) in sources {
        for (number, line) in source.lines().enumerate() {
            let mut rest = line;
            while let Some(at) = rest.find("smoothstep(") {
                rest = &rest[at + "smoothstep(".len()..];
                let Some(comma) = rest.find(',') else { break };
                let Some(second) = rest[comma + 1..].find(',') else {
                    break;
                };
                let low = rest[..comma].trim();
                let high = rest[comma + 1..comma + 1 + second].trim();
                if let (Ok(low), Ok(high)) = (low.parse::<f32>(), high.parse::<f32>()) {
                    assert!(
                        low < high,
                        "{name}:{}: smoothstep({low}, {high}, ..) runs its edges backwards",
                        number + 1
                    );
                }
            }
        }
    }
}

#[test]
fn scene_shaders_build_at_all_sample_counts() {
    let sources = [
        ("depth_pyramid.wgsl", wgsl!("depth_pyramid")),
        ("water_depth.wgsl", WATER_DEPTH_SHADER_SOURCE.get()),
        ("depth_of_field.wgsl", wgsl!("post/depth_of_field")),
    ];
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return;
    };
    let (device, _) =
        pollster::block_on(adapter.request_device(&Default::default())).expect("test device");
    for samples in [1, 2, 4] {
        for (name, source) in sources {
            let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(name),
                source: crate::render::builtin_shaders::wgsl(
                    scene_sampled_shader_for(source, samples).into(),
                ),
            });
            let error = pollster::block_on(error_scope.pop());
            assert!(error.is_none(), "{name} at {samples} sample(s): {error:?}");
        }
    }
}

#[test]
fn quality_preset_applies_mid_session() {
    use crate::render::GuiRenderData;
    use crate::render::effects::PostProcess;
    use crate::settings::Quality;

    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping live quality switch: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new({
        let (vertices, indices) = mesh::billboard_quad();
        Geometry::new(&gfx, &vertices, &indices)
    });
    let gui = GuiRenderData::default();
    let view_projection = glam::camera::rh::proj::directx::perspective(1.0, 1.0, 0.1, 100.0)
        * glam::camera::rh::view::look_at_mat4(
            glam::Vec3::splat(8.0),
            glam::Vec3::ZERO,
            glam::Vec3::Y,
        );
    let frame = |gfx: &mut Gfx| {
        gfx.render(
            std::iter::empty(),
            None,
            &particles,
            &gui,
            glam::Vec3::splat(8.0),
            view_projection,
            PostProcess::default(),
            None,
        )
        .expect("offscreen frame");
    };

    let error_scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    frame(&mut gfx);
    #[cfg(feature = "render-shadows")]
    let started_at = gfx.shadow_resolution();
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let mut mesh = crate::render::GpuMesh::new(
        &gfx,
        crate::render::Geometry::new(&gfx, &vertices, &indices),
        Some((&[255; 4], 1)),
        [1.0; 4],
        [1.0; 2],
        true,
        1,
    );
    assert_eq!(gfx.texture_anisotropy(), 16);
    assert!(gfx.apply_quality(Quality::Low.profile()));
    assert_eq!(
        gfx.texture_anisotropy(),
        1,
        "Low filters without anisotropy"
    );
    let drawn = mesh.id;
    mesh.synced_revision.set(7);
    mesh.rebind(&gfx);
    assert_ne!(
        mesh.synced_revision.get(),
        7,
        "a still part's model is written again, or it is left out of instancing"
    );
    assert_ne!(
        mesh.id, drawn,
        "a rebound mesh is a new draw for the bundles"
    );
    frame(&mut gfx);
    #[cfg(feature = "render-shadows")]
    assert_eq!(
        gfx.shadow_resolution(),
        2048.0,
        "the map should have shrunk"
    );
    assert!(gfx.apply_quality(Quality::Ultra.profile()));
    frame(&mut gfx);
    #[cfg(feature = "render-shadows")]
    {
        assert_eq!(gfx.shadow_resolution(), 4096.0, "and grown again");
        assert_eq!(
            started_at, 4096.0,
            "a client told nothing starts on the richest preset"
        );
    }
    assert!(!gfx.apply_quality(Quality::Ultra.profile()));
    #[cfg(feature = "render-atmosphere")]
    {
        let mut reduced_fog = Quality::Ultra.profile();
        reduced_fog.fog_resolution = 2;
        let generation = gfx.world_bind_generation.get();
        assert!(
            gfx.apply_quality(reduced_fog),
            "fog-only changes invalidate bindings"
        );
        assert_eq!(gfx.world_bind_generation.get(), generation + 1);
        frame(&mut gfx);
        assert!(!gfx.apply_quality(reduced_fog));
    }
    let error = pollster::block_on(error_scope.pop());
    assert!(
        error.is_none(),
        "switching preset failed validation: {error:?}"
    );
}

#[test]
fn post_pass_matches_cpu_model() {
    use crate::render::GuiRenderData;
    use crate::render::effects::PostProcess;

    let Ok(mut gfx) = Gfx::new_offscreen(16, 16) else {
        eprintln!("skipping post grade check: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let particles = ParticleBatcher::new({
        let (vertices, indices) = mesh::billboard_quad();
        Geometry::new(&gfx, &vertices, &indices)
    });
    let gui = GuiRenderData::default();
    let view_projection = glam::camera::rh::proj::directx::perspective(1.0, 1.0, 0.1, 100.0);
    let centre = |gfx: &mut Gfx, settings: PostProcess| -> [f32; 3] {
        let pixels = gfx
            .render(
                std::iter::empty(),
                None,
                &particles,
                &gui,
                glam::Vec3::ZERO,
                view_projection,
                settings,
                Some([0.6, 0.15, 0.05]),
            )
            .expect("offscreen frame")
            .expect("readback");
        let at = (8 * 16 + 8) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]].map(|byte| f32::from(byte) / 255.0)
    };
    let decode = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    let encode = |channel: f32| {
        if channel <= 0.003_130_8 {
            channel * 12.92
        } else {
            1.055 * channel.powf(1.0 / 2.4) - 0.055
        }
    };
    let plain = centre(&mut gfx, PostProcess::default());
    assert!(plain[0] > plain[1] + 0.1, "a red frame to grade: {plain:?}");
    for settings in [
        PostProcess {
            blur: 0.5,
            ..PostProcess::default()
        },
        PostProcess {
            saturation: 0.0,
            ..PostProcess::default()
        },
        PostProcess {
            saturation: 1.4,
            brightness: 0.05,
            contrast: 0.2,
            ..PostProcess::default()
        },
    ] {
        let graded = centre(&mut gfx, settings);
        let linear = glam::Vec3::from_array(plain.map(decode));
        let expected = settings
            .color(linear)
            .clamp(glam::Vec3::ZERO, glam::Vec3::ONE)
            .to_array()
            .map(encode);
        for channel in 0..3 {
            assert!(
                (graded[channel] - expected[channel]).abs() <= 2.5 / 255.0,
                "{settings:?}: channel {channel} came out {} for {}",
                graded[channel],
                expected[channel]
            );
        }
    }
}

#[test]
fn rendered_white_balance_neutralizes_matching_light() {
    use crate::render::GuiRenderData;
    use crate::render::effects::PostProcess;
    use asterune_runtime::instance::LightComponent;

    let Ok(mut gfx) = Gfx::new_offscreen(16, 16) else {
        eprintln!("skipping white balance check: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let particles = ParticleBatcher::new({
        let (vertices, indices) = mesh::billboard_quad();
        Geometry::new(&gfx, &vertices, &indices)
    });
    let gui = GuiRenderData::default();
    let view_projection = glam::camera::rh::proj::directx::perspective(1.0, 1.0, 0.1, 100.0);
    let tungsten = LightComponent::temperature_gain(3200.0).map(|gain| gain * 0.25);
    let mut centre = |white_balance| -> [i32; 3] {
        let pixels = gfx
            .render(
                std::iter::empty(),
                None,
                &particles,
                &gui,
                glam::Vec3::ZERO,
                view_projection,
                PostProcess {
                    white_balance,
                    ..PostProcess::default()
                },
                Some(tungsten),
            )
            .expect("offscreen frame")
            .expect("readback");
        let at = (8 * 16 + 8) * 4;
        [0, 1, 2].map(|channel| i32::from(pixels[at + channel]))
    };
    let daylight = centre([6500.0, 0.0]);
    assert!(
        daylight[0] > daylight[2] + 40,
        "tungsten under daylight balance: {daylight:?}"
    );
    let balanced = centre([3200.0, 0.0]);
    let spread = balanced.iter().max().unwrap() - balanced.iter().min().unwrap();
    assert!(spread <= 3, "tungsten under its own balance: {balanced:?}");
}

#[cfg(feature = "render-post")]
#[test]
fn bloom_applied_before_tonemap() {
    use crate::render::GuiRenderData;
    use crate::render::effects::PostProcess;

    let Ok(mut gfx) = Gfx::new_offscreen(16, 16) else {
        eprintln!("skipping HDR bloom check: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let particles = ParticleBatcher::new({
        let (vertices, indices) = mesh::billboard_quad();
        Geometry::new(&gfx, &vertices, &indices)
    });
    let gui = GuiRenderData::default();
    let view_projection = glam::camera::rh::proj::directx::perspective(1.0, 1.0, 0.1, 100.0);
    let centre = |gfx: &mut Gfx, settings: PostProcess| -> u32 {
        let error_scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pixels = gfx
            .render(
                std::iter::empty(),
                None,
                &particles,
                &gui,
                glam::Vec3::ZERO,
                view_projection,
                settings,
                Some([0.5, 0.5, 0.5]),
            )
            .expect("offscreen frame")
            .expect("readback");
        let error = pollster::block_on(error_scope.pop());
        assert!(
            error.is_none(),
            "the post chain failed validation: {error:?}"
        );
        let at = (8 * 16 + 8) * 4;
        u32::from(pixels[at]) + u32::from(pixels[at + 1]) + u32::from(pixels[at + 2])
    };
    let plain = centre(&mut gfx, PostProcess::default());
    let bloomed = centre(
        &mut gfx,
        PostProcess {
            bloom_threshold: 0.1,
            bloom_size: 8.0,
            bloom_intensity: 1.0,
            ..PostProcess::default()
        },
    );
    assert!(
        bloomed > plain,
        "bloom should brighten a bright frame: {bloomed} vs {plain}"
    );
    gfx.set_depth_of_field(Some(DepthOfFieldSettings {
        focus_distance: 10.0,
        in_focus_radius: 5.0,
        near_intensity: 0.5,
        far_intensity: 0.5,
    }));
    let focused = centre(
        &mut gfx,
        PostProcess {
            bloom_threshold: 0.1,
            bloom_size: 8.0,
            bloom_intensity: 1.0,
            ..PostProcess::default()
        },
    );
    assert!(focused > plain);
}

#[cfg(feature = "render-shadows")]
#[test]
fn cascade_snaps_to_texels() {
    let quality = ShadowQuality::High;
    for play in [0.0, 3.3] {
        let matrix = shadow_ortho(
            glam::Vec3::new(17.123, 4.5, -9.876),
            glam::Vec3::new(0.4, 0.8, 0.3).normalize(),
            quantize_shadow_radius(41.7),
            quality.resolution(),
            play,
        );
        let clip_origin = matrix * glam::Vec3::ZERO.extend(1.0);
        let threshold = quality.resolution() as f32 * 0.5;
        for axis in [clip_origin.x, clip_origin.y] {
            let texels = axis * threshold;
            assert!((texels - texels.round()).abs() < 0.001, "{play}: {texels}");
        }
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn cascade_padding_reduces_updates_and_preserves_coverage() {
    let sun = glam::Vec3::new(0.4, 0.8, 0.3).normalize();
    let (radius, play) = (40.0, 4.0);
    let across = sun.any_orthonormal_vector();
    let mut last = glam::Mat4::ZERO;
    let mut steps = 0;
    for tenth in 0..500 {
        let center = glam::Vec3::new(0.071, 0.02, -0.07) * tenth as f32;
        let matrix = shadow_ortho(center, sun, radius, 4096, play);
        steps += u32::from(matrix != last);
        last = matrix;
        for turn in 0..16 {
            let around = glam::Quat::from_axis_angle(sun, turn as f32 * 0.39);
            let edge = matrix.project_point3(center + around * across * (radius - play));
            assert!(edge.truncate().abs().max_element() <= 1.0, "{edge}");
        }
    }
    assert!((10..40).contains(&steps), "{steps}");
}

#[cfg(feature = "render-shadows")]
#[test]
fn cascades_follow_view_frustum() {
    let sun = glam::Vec3::new(0.3, 0.9, 0.2).normalize();
    let eye = glam::Vec3::new(120.0, 30.0, -60.0);
    let forward = glam::Vec3::new(0.0, -0.2, -1.0).normalize();
    let cascades = sun_cascades(
        eye,
        forward,
        FOV_Y_RADIANS,
        16.0 / 9.0,
        sun,
        ShadowQuality::High,
        600.0,
        2400.0,
    )
    .map(|(map, _)| map);
    assert_eq!(cascades.len(), SHADOW_CASCADES);

    let inside = |matrix: glam::Mat4, point: glam::Vec3| {
        let clip = matrix * point.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 && ndc.z > 0.0 && ndc.z < 1.0
    };

    assert!(inside(cascades[0], eye + forward * 1.0));
    assert!(inside(cascades[1], eye + forward * 6.0));
    let far = eye + forward * 320.0;
    assert!(!inside(cascades[0], far));
    assert!(
        (0..SHADOW_CASCADES).any(|cascade| inside(cascades[cascade], far)),
        "the cascade set must reach the configured shadow distance"
    );
    assert!(!inside(cascades[0], eye - forward * 40.0));

    let far_cascade = cascades[crate::render::constants::FAR_CASCADE];
    for point in [
        eye + forward * 2000.0,
        eye - forward * 2000.0,
        eye + glam::Vec3::X * 1500.0,
    ] {
        assert!(
            inside(far_cascade, point),
            "the far cascade reaches {point}"
        );
    }
    let short = sun_cascades(
        eye,
        forward,
        FOV_Y_RADIANS,
        16.0 / 9.0,
        sun,
        ShadowQuality::High,
        600.0,
        560.0,
    )
    .map(|(map, _)| map);
    let far_off = short[crate::render::constants::FAR_CASCADE];
    assert!(!inside(far_off, eye) && !inside(far_off, eye + forward * 300.0));
}

#[cfg(feature = "render-shadows")]
#[test]
fn cascade_blend_tracks_eye_across_cache_steps() {
    let sun = glam::Vec3::new(0.4, 0.8, 0.3).normalize();
    let mut previous = None;
    let mut steps = 0;
    for i in 0..200 {
        let eye = glam::Vec3::X * (i as f32 * 0.07);
        let (map, blend) = sun_cascades(
            eye,
            -glam::Vec3::Z,
            1.0,
            1.6,
            sun,
            ShadowQuality::High,
            600.0,
            2400.0,
        )[1];
        let point = eye + glam::Vec3::new(6.0, 1.0, -9.0);
        let offset =
            (map.project_point3(point).truncate() - glam::Vec2::new(blend[0], blend[1])) * blend[2];
        assert!(offset.length() > 0.1);
        if let Some((last, before)) = previous {
            steps += usize::from(map != last);
            assert!(offset.distance(before) < 0.00001, "{offset} vs {before}");
        }
        previous = Some((map, offset));
    }
    assert!(steps > 0);
}

#[cfg(feature = "render-shadows")]
#[test]
fn close_cascade_resolves_thin_casters() {
    for (quality, distance) in [(ShadowQuality::High, 600.0), (ShadowQuality::Ultra, 900.0)] {
        let maps = sun_cascades(
            glam::Vec3::ZERO,
            -glam::Vec3::Z,
            FOV_Y_RADIANS,
            16.0 / 9.0,
            glam::Vec3::Y,
            quality,
            distance,
            2400.0,
        )
        .map(|(map, _)| map);
        let width = maps[0].transform_vector3(glam::Vec3::X * 0.016);
        assert!(width.truncate().length() * quality.resolution() as f32 * 0.5 >= 6.0);
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn detail_cascade_preserves_outdoor_resolution() {
    for (quality, distance) in [(ShadowQuality::High, 600.0), (ShadowQuality::Ultra, 900.0)] {
        let maps = sun_cascades(
            glam::Vec3::ZERO,
            -glam::Vec3::Z,
            FOV_Y_RADIANS,
            16.0 / 9.0,
            glam::Vec3::Y,
            quality,
            distance,
            2400.0,
        )
        .map(|(map, _)| map);
        let resolution = quality.resolution() as f32;
        for (depth, width) in [(10.0, 0.028), (40.0, 0.028), (85.0, 0.064), (150.0, 0.19)] {
            let point = -glam::Vec3::Z * depth;
            let map = maps
                .iter()
                .find(|map| {
                    let ndc = map.project_point3(point);
                    ndc.truncate().abs().max_element() < 1.0 - 34.0 / resolution
                        && (0.0..1.0).contains(&ndc.z)
                })
                .expect("no cascade covers the view axis");
            let texels = map
                .transform_vector3(glam::Vec3::X * width)
                .truncate()
                .length()
                * resolution
                * 0.5;
            let expected = if quality == ShadowQuality::High {
                1.0
            } else {
                2.0
            };
            assert!(
                texels >= expected,
                "{quality:?} at {depth} m covers {texels} texels"
            );
        }
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn cascade_retains_filter_margin_at_view_corners() {
    let quality = ShadowQuality::Low;
    let maps = sun_cascades(
        glam::Vec3::ZERO,
        -glam::Vec3::Z,
        std::f32::consts::FRAC_PI_2,
        1.0,
        glam::Vec3::new(-1.0, 1.0, 0.0).normalize(),
        quality,
        180.0,
        180.0,
    )
    .map(|(map, _)| map);
    let outer = maps[crate::render::constants::FAR_CASCADE - 1];
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            let corner = glam::Vec3::new(x, y, -1.0) * 179.0;
            let ndc = outer.project_point3(corner);
            let margin = 1.0 - ndc.truncate().abs().max_element();
            assert!(margin * quality.resolution() as f32 * 0.5 >= 17.0);
        }
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn frustum_slice_sphere_encloses_slice() {
    let fov = FOV_Y_RADIANS;
    let aspect = 16.0 / 9.0;
    for (near, far) in [(0.1_f32, 8.0_f32), (8.0, 40.0), (40.0, 200.0)] {
        let (axis, radius) = frustum_slice_sphere(near, far, fov, aspect);
        let tan_y = (fov * 0.5).tan();
        let tan_x = tan_y * aspect;
        for depth in [near, far] {
            for x in [-1.0_f32, 1.0] {
                for y in [-1.0_f32, 1.0] {
                    let corner = glam::Vec3::new(x * tan_x * depth, y * tan_y * depth, depth);
                    let distance = (corner - glam::Vec3::new(0.0, 0.0, axis)).length();
                    assert!(
                        distance <= radius + 1e-3,
                        "corner at {depth} escapes the fitted sphere"
                    );
                }
            }
        }
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn point_shadow_faces_match_cube_orientation() {
    let views = crate::render::effects::point_shadow_views(glam::Vec3::ZERO, 20.0, 1.0);
    let project = |matrix: glam::Mat4, direction: glam::Vec3| {
        let clip = matrix * direction.extend(1.0);
        clip.truncate() / clip.w
    };
    let up = project(views[0], glam::Vec3::new(4.0, 3.0, 0.0));
    assert!(up.y > 0.0, "+X face is vertically mirrored");
    let left = project(views[0], glam::Vec3::new(4.0, 0.0, 3.0));
    assert!(left.x < 0.0, "+X face is horizontally mirrored");
    let up_back = project(views[5], glam::Vec3::new(0.0, 3.0, -4.0));
    assert!(up_back.y > 0.0, "-Z face is vertically mirrored");
}

#[test]
fn model_and_temporal_uniforms_match_wgsl() {
    fn declared_size(source: &str, name: &str) -> usize {
        let body = source
            .split_once(&format!("struct {name} {{"))
            .unwrap_or_else(|| panic!("{name} is declared"))
            .1
            .split_once("\n}")
            .expect("closing brace")
            .0;
        body.lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//"))
            .filter_map(|line| line.strip_suffix(','))
            .filter_map(|line| line.split_once(':'))
            .map(|(_, ty)| match ty.trim() {
                "mat4x4<f32>" => 64,
                "vec4<f32>" => 16,
                "vec2<f32>" => 8,
                "u32" | "f32" => 4,
                other => panic!("unhandled WGSL type {other}"),
            })
            .sum()
    }
    assert_eq!(
        declared_size(wgsl!("model_uniforms"), "ModelUniforms"),
        std::mem::size_of::<ModelUniforms>(),
        "shaders/model_uniforms.wgsl and ModelUniforms have diverged"
    );
    assert_eq!(
        declared_size(CAMERA_UNIFORMS_SOURCE.get(), "TemporalView"),
        std::mem::size_of::<TemporalView>(),
        "shaders/camera_uniforms.wgsl and TemporalView have diverged"
    );
    for (name, shader) in [
        ("world", WORLD_SHADER_SOURCE),
        ("water", WATER_SHADER_SOURCE),
        ("neon glow", GLOW_SOURCE_SHADER_SOURCE),
        #[cfg(feature = "render-shadows")]
        ("shadow", SHADOW_SHADER_SOURCE),
    ] {
        assert_eq!(
            shader.matches("struct ModelUniforms {").count(),
            1,
            "the {name} shader must take ModelUniforms from the shared file"
        );
    }
}

#[test]
fn camera_uniform_matches_wgsl() {
    fn wgsl_size(field: &str) -> usize {
        if let Some(rest) = field.strip_prefix("array<mat4x4<f32>, ") {
            let count: usize = rest.trim_end_matches('>').parse().expect("array length");
            return 64 * count;
        }
        if let Some(rest) = field.strip_prefix("array<vec4<f32>, ") {
            let count: usize = rest.trim_end_matches('>').parse().expect("array length");
            return 16 * count;
        }
        match field {
            "mat4x4<f32>" => 64,
            "vec4<f32>" => 16,
            other => panic!("unhandled WGSL type {other}"),
        }
    }

    let source = CAMERA_UNIFORMS_SOURCE;
    let body = source
        .split_once("struct CameraUniforms {")
        .expect("shared declaration")
        .1
        .split_once("\n}")
        .expect("closing brace")
        .0;
    let declared: usize = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| line.strip_suffix(','))
        .filter_map(|line| line.split_once(':'))
        .map(|(_, ty)| wgsl_size(ty.trim()))
        .sum();

    assert_eq!(
        declared,
        std::mem::size_of::<CameraUniforms>(),
        "shaders/camera_uniforms.wgsl and CameraUniforms have diverged"
    );

    for (name, shader) in [
        ("world", WORLD_SHADER_SOURCE),
        ("water", WATER_SHADER_SOURCE),
        ("neon glow", GLOW_SOURCE_SHADER_SOURCE),
    ] {
        assert_eq!(
            shader.matches("struct CameraUniforms {").count(),
            1,
            "{name} shader must declare CameraUniforms exactly once, via the shared file"
        );
    }
}

#[test]
fn shadow_cascade_count_matches_shader() {
    assert!(
        WORLD_SHADER_SOURCE.contains(&format!("const CASCADE_COUNT: u32 = {SHADOW_CASCADES}u;")),
        "world shader CASCADE_COUNT disagrees with SHADOW_CASCADES"
    );
}

#[test]
fn environment_prefilter_seamless() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        eprintln!("skipping environment prefilter validation: no WGPU adapter");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("environment_prefilter_test_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .expect("test device");

    let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let texture = create_environment_texture(&device, "environment_prefilter_test_cube");
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("environment_prefilter_test_sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    let prefilter = EnvironmentPrefilter::new(&device, &texture, &sampler);

    for directional in [false, true] {
        const ONE: [u8; 2] = 0x3c00_u16.to_le_bytes();
        let mut base = vec![0_u8; (ENVIRONMENT_SIZE * ENVIRONMENT_SIZE * 8 * 6) as usize];
        for face in 0..6 {
            for y in 0..ENVIRONMENT_SIZE {
                for x in 0..ENVIRONMENT_SIZE {
                    let offset =
                        (((face * ENVIRONMENT_SIZE + y) * ENVIRONMENT_SIZE + x) * 8) as usize;
                    for channel in 0..4 {
                        let bits = if channel == 3 {
                            ONE
                        } else if directional {
                            let values = [0x3000_u16, 0x3400, 0x3800, 0x3a00, 0x3c00, 0x4000];
                            let region = (face + x / 64 + 2 * (y / 64) + channel as u32) as usize;
                            values[region % values.len()].to_le_bytes()
                        } else if (x + y) % 2 == 0 {
                            ONE
                        } else {
                            [0; 2]
                        };
                        base[offset + channel * 2..offset + channel * 2 + 2].copy_from_slice(&bits);
                    }
                }
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &base,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8 * ENVIRONMENT_SIZE),
                rows_per_image: Some(ENVIRONMENT_SIZE),
            },
            wgpu::Extent3d {
                width: ENVIRONMENT_SIZE,
                height: ENVIRONMENT_SIZE,
                depth_or_array_layers: 6,
            },
        );

        const LEVEL: u32 = 3;
        let size = ENVIRONMENT_SIZE >> LEVEL;
        let row_bytes = 256_u32.max(size * 8);
        let readback = buffers::readback(
            &device,
            "environment_prefilter_readback",
            u64::from(row_bytes * size),
        );
        let cube_bytes: u64 = (1..ENVIRONMENT_MIP_LEVELS)
            .map(|level| {
                let side = (ENVIRONMENT_SIZE >> level).max(1);
                u64::from((side * 8).div_ceil(256) * 256 * side * 6)
            })
            .sum();
        let comparison = buffers::readback(
            &device,
            "environment_prefilter_schedule_comparison",
            cube_bytes * 2,
        );
        let copy_mips = |encoder: &mut wgpu::CommandEncoder, mut offset: u64| {
            for level in 1..ENVIRONMENT_MIP_LEVELS {
                let side = (ENVIRONMENT_SIZE >> level).max(1);
                let row = (side * 8).div_ceil(256) * 256;
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: level,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &comparison,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset,
                            bytes_per_row: Some(row),
                            rows_per_image: Some(side),
                        },
                    },
                    wgpu::Extent3d {
                        width: side,
                        height: side,
                        depth_or_array_layers: 6,
                    },
                );
                offset += u64::from(row * side * 6);
            }
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        prefilter.run_reference(&mut encoder, 1..ENVIRONMENT_MIP_LEVELS);
        copy_mips(&mut encoder, 0);
        queue.submit([encoder.finish()]);
        for faces in [0..2, 2..4, 4..6] {
            let mut encoder = device.create_command_encoder(&Default::default());
            prefilter.run_faces(&mut encoder, 1..2, faces);
            queue.submit([encoder.finish()]);
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("environment_prefilter_test_encoder"),
        });
        prefilter.run(&mut encoder, 2..ENVIRONMENT_MIP_LEVELS);
        copy_mips(&mut encoder, cube_bytes);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: LEVEL,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(size),
                },
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        comparison.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        let compared = comparison
            .slice(..)
            .get_mapped_range()
            .expect("buffer readback must be mapped");
        for (index, (raster, compute)) in compared[..cube_bytes as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(compared[cube_bytes as usize..].as_chunks::<2>().0.iter())
            .enumerate()
        {
            let raster = u16::from_le_bytes([raster[0], raster[1]]);
            let compute = u16::from_le_bytes([compute[0], compute[1]]);
            assert!(
                raster.abs_diff(compute) <= 2,
                "filter mismatch at channel {index} (directional={directional}): {raster:#x} vs {compute:#x}"
            );
        }
        drop(compared);
        comparison.unmap();

        let mapped = readback
            .slice(..)
            .get_mapped_range()
            .expect("buffer readback must be mapped");
        let red = |x: u32, y: u32| {
            let at = (y * row_bytes + x * 8) as usize;
            let bits = u16::from_le_bytes([mapped[at], mapped[at + 1]]);
            let exponent = i32::from((bits >> 10) & 0x1f);
            let mantissa = f32::from(bits & 0x3ff) / 1024.0;
            if exponent == 0 {
                mantissa * 2.0_f32.powi(-14)
            } else {
                (1.0 + mantissa) * 2.0_f32.powi(exponent - 15)
            }
        };
        let center = red(size / 2, size / 2);
        let corner = red(0, 0);
        if !directional {
            assert!(
                (center - 0.5).abs() < 0.03,
                "a 50/50 black-and-white cube must filter to the mean of the light, 0.5: got {center}"
            );
            assert!(
                (center - corner).abs() < 0.03,
                "a uniform cube must filter identically at a face's centre and its \
         corner; a gap there is a face seam: centre {center}, corner {corner}"
            );
        }
        drop(mapped);
        readback.unmap();
    }
    let error = pollster::block_on(error_scope.pop());
    assert!(
        error.is_none(),
        "environment prefilter WGPU validation failed: {error:?}"
    );
}

#[test]
fn viewmodel_draws_over_near_wall() {
    use crate::render::GuiRenderData;
    use crate::render::effects::PostProcess;

    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping view model depth test: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let particles = ParticleBatcher::new({
        let (vertices, indices) = mesh::billboard_quad();
        Geometry::new(&gfx, &vertices, &indices)
    });
    let gui = GuiRenderData::default();

    let mut camera_uniforms = CameraUniforms::zeroed();
    camera_uniforms.ambient = [1.0, 1.0, 1.0, 0.0];
    camera_uniforms.indoor_ambient = [1.0, 1.0, 1.0, 0.0];
    camera_uniforms.key_color = [0.0, 0.0, 0.0, 1.0];
    camera_uniforms.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];

    let cube = {
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        Geometry::new(&gfx, &vertices, &indices)
    };
    let eye = glam::Vec3::ZERO;
    let view_projection = perspective_reverse_z(1.0, 1.0, 0.05, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, glam::Vec3::new(0.0, 0.0, -1.0), glam::Vec3::Y);

    let wall = GpuMesh::new(
        &gfx,
        cube.clone(),
        None,
        [1.0, 0.0, 0.0, 1.0],
        [1.0, 1.0],
        false,
        0,
    );
    wall.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -0.5))
            * glam::Mat4::from_scale(glam::Vec3::new(8.0, 8.0, 0.2)),
    );
    let mut gun = GpuMesh::new(&gfx, cube, None, [0.0, 0.0, 1.0, 1.0], [1.0, 1.0], false, 0);
    gun.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -1.5))
            * glam::Mat4::from_scale(glam::Vec3::splat(0.4)),
    );

    let mut centre_pixel = |gfx: &mut Gfx, wall: &GpuMesh, gun: &GpuMesh| -> [u8; 3] {
        camera_uniforms.view_proj = view_projection.to_cols_array_2d();
        camera_uniforms.camera_pos = [eye.x, eye.y, eye.z, 1.0];
        gfx.write_frame_uniforms(
            &camera_uniforms,
            &SkyUniforms {
                ndc_to_ray: sky_ray_matrix(view_projection),
                sun_dir: [0.0, 1.0, 0.0, 0.0],
                settings: [0.0, 0.0, 0.0, 0.0],
                ..Default::default()
            },
        );
        let pixels = gfx
            .render(
                [wall, gun].into_iter(),
                None,
                &particles,
                &gui,
                eye,
                view_projection,
                PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("readback");
        let index = ((32 * 64) + 32) * 4;
        [pixels[index], pixels[index + 1], pixels[index + 2]]
    };

    let occluded = centre_pixel(&mut gfx, &wall, &gun);
    assert!(
        occluded[0] > occluded[2],
        "an ordinary part behind the wall must lose to it, got {occluded:?}"
    );

    gun.set_render_layer(RENDER_LAYER_VIEWMODEL);
    let layered = centre_pixel(&mut gfx, &wall, &gun);
    assert!(
        layered[2] > layered[0],
        "a view model must draw over the wall, got {layered:?}"
    );
}

#[test]
fn viewmodel_cutouts_preserve_mutual_occlusion() {
    let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    viewmodel_cutouts_case(gfx);
}

pub(super) fn viewmodel_cutouts_case(mut gfx: Gfx) {
    use crate::render::{GuiRenderData, SURFACE_APPEARANCE, effects::PostProcess};
    use glam::Vec3;

    gfx.world_variants.build_synchronously();
    gfx.set_offscreen_readback(true);
    gfx.set_screen_space(true);
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let piece = |color, size, z| {
        let mut mesh = GpuMesh::new(&gfx, cube.clone(), None, color, [1.0; 2], false, 0);
        mesh.write_model(
            &gfx,
            glam::Mat4::from_translation(Vec3::Z * z) * glam::Mat4::from_scale(Vec3::splat(size)),
        );
        mesh.set_render_layer(RENDER_LAYER_VIEWMODEL);
        mesh
    };
    let near = piece([0.0, 0.0, 1.0, 1.0], 0.2, -1.0);
    let far = piece([0.0, 1.0, 0.0, 1.0], 0.6, -2.0);
    let mut cut_out = piece([0.0, 0.0, 1.0, 1.0], 0.2, -1.0);
    let clear = gfx.upload_texture(&[255, 255, 255, 0], 1);
    let masked = SURFACE_APPEARANCE | (2 << 6) | (16384 << 8);
    cut_out.set_surface_maps(&gfx, Some(&clear), None, None, None, masked);
    cut_out.rewrite(&gfx);

    let view = perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view.to_cols_array_2d();
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view),
        ..Default::default()
    };
    let mut centre = |pieces: [&GpuMesh; 2]| {
        gfx.write_frame_uniforms(&camera, &sky);
        let pixels = gfx
            .render(
                pieces.into_iter(),
                None,
                &particles,
                &GuiRenderData::default(),
                Vec3::ZERO,
                view,
                PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap();
        assert!(gfx.screen_space.frame.get().draws_prepass());
        let at = (32 * 64 + 32) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    };
    for pieces in [[&near, &far], [&far, &near]] {
        let [_, green, blue] = centre(pieces);
        assert!(
            blue > green,
            "the near piece shows: {green} green, {blue} blue"
        );
    }
    for pieces in [[&cut_out, &far], [&far, &cut_out]] {
        let [_, green, blue] = centre(pieces);
        assert!(
            green > blue,
            "the hole shows the far piece: {green} green, {blue} blue"
        );
    }
}

#[test]
fn scene_frame_redraws_on_change() {
    for format in [
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    ] {
        scene_frame_case(format);
    }
}

fn scene_frame_case(format: wgpu::TextureFormat) {
    use asterune_runtime::World;
    use asterune_runtime::instance::ClassId;

    let Ok(mut gfx) = Gfx::new_offscreen_as(128, 128, format) else {
        eprintln!("skipping the SceneFrame test: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let particles = ParticleBatcher::new({
        let (vertices, indices) = mesh::billboard_quad();
        Geometry::new(&gfx, &vertices, &indices)
    });

    let mut world = World::new();
    let player_gui = world.create_instance(ClassId::PlayerUI).unwrap();
    let screen = world.create_instance(ClassId::ScreenGui).unwrap();
    world.set_instance_parent(screen, Some(player_gui));
    let scene = world.create_instance(ClassId::SceneFrame).unwrap();
    world.set_instance_parent(scene, Some(screen));
    world.instances_mut().edit_gui(scene, |gui| {
        gui.size = [
            UDimValue {
                scale: 0.0,
                offset: 64,
            },
            UDimValue {
                scale: 0.0,
                offset: 64,
            },
        ];
        gui.background_transparency = 1.0;
        gui.border_size_pixel = 0;
        let scene = gui.scene.as_mut().unwrap();
        scene.environment = false;
    });
    let ball = world.spawn(asterune_runtime::world_api::Object::block());
    world.set_instance_parent(ball, Some(scene));
    {
        world
            .object_mut(ball)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .source = asterune_runtime::instance::object::GeometrySource::Primitive(
            asterune_runtime::instance::object::Shape::Ball,
        );
        world
            .object_mut(ball)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = glam::Vec3::splat(2.0);
        world
            .object_mut(ball)
            .unwrap()
            .renderable
            .as_mut()
            .unwrap()
            .color = [1.0, 0.0, 0.0, 1.0];
    }

    fn draw(gfx: &mut Gfx, particles: &ParticleBatcher, world: &World) -> Vec<u8> {
        let data = GuiRenderData::from_arena(world.instances(), (128, 128), (0.0, 0.0, 0.0, 0.0));
        assert_eq!(data.scene_views.len(), 1);
        gfx.render(
            std::iter::empty(),
            None,
            particles,
            &data,
            glam::Vec3::ZERO,
            glam::Mat4::IDENTITY,
            crate::render::effects::PostProcess::default(),
            None,
        )
        .expect("render a frame with a scene in it")
        .expect("offscreen readback")
    }

    let pixels = draw(&mut gfx, &particles, &world);
    assert_eq!(gfx.scene_draws(), 1, "one scene, one draw");
    let at = |x: usize, y: usize| {
        let base = (y * 128 + x) * 4;
        [pixels[base], pixels[base + 1], pixels[base + 2]]
    };
    let [r, g, b] = at(32, 32);
    assert!(
        r > g + 40 && r > b + 40,
        "the middle of the scene is not the red ball at {format:?}: {r} {g} {b}"
    );
    let corner = at(2, 2);
    assert!(
        corner != [r, g, b],
        "the scene painted its whole rectangle: {corner:?}"
    );
    assert_eq!(
        at(100, 100),
        corner,
        "a scene drew outside its own rectangle"
    );

    draw(&mut gfx, &particles, &world);
    draw(&mut gfx, &particles, &world);
    assert_eq!(gfx.scene_draws(), 1, "a still scene redrew itself");

    world
        .object_mut(ball)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.0, 0.0, 1.0, 1.0];
    let pixels = draw(&mut gfx, &particles, &world);
    assert_eq!(gfx.scene_draws(), 2, "a changed scene did not redraw");
    let base = (32 * 128 + 32) * 4;
    let (r, b) = (pixels[base], pixels[base + 2]);
    assert!(b > r + 40, "the ball did not turn blue: {r} .. {b}");

    let error_scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    assert!(
        gfx.apply_quality(crate::settings::Quality::Low.profile()),
        "the renderer should not already be on the cheapest preset"
    );
    draw(&mut gfx, &particles, &world);
    assert_eq!(
        gfx.scene_draws(),
        3,
        "a preset change left the tile on the bind group it was drawn with"
    );
    let error = pollster::block_on(error_scope.pop());
    assert!(
        error.is_none(),
        "the scene drew against the replaced resources: {error:?}"
    );

    assert_eq!(gfx.scene_geometry_count(), 1, "the ball");
    for height in 1..=6 {
        world
            .object_mut(ball)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .source = asterune_runtime::instance::object::GeometrySource::Primitive(
            asterune_runtime::instance::object::Shape::Truss,
        );
        world
            .object_mut(ball)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = glam::Vec3::new(2.0, 2.0 * height as f32, 2.0);
        draw(&mut gfx, &particles, &world);
        assert_eq!(
            gfx.scene_geometry_count(),
            1,
            "one truss size at a time, height {height}"
        );
    }
    world.set_instance_parent(scene, None);
    let data = GuiRenderData::from_arena(world.instances(), (128, 128), (0.0, 0.0, 0.0, 0.0));
    assert!(data.scene_views.is_empty());
    gfx.render(
        std::iter::empty(),
        None,
        &particles,
        &data,
        glam::Vec3::ZERO,
        glam::Mat4::IDENTITY,
        crate::render::effects::PostProcess::default(),
        None,
    )
    .unwrap();
    assert_eq!(gfx.scene_geometry_count(), 0, "nothing shown, nothing held");
}

#[test]
fn scene_frame_camera_per_view() {
    use asterune_runtime::World;
    use asterune_runtime::instance::ClassId;

    use crate::render::GuiRenderData;

    let Ok(mut gfx) = Gfx::new_offscreen(128, 128) else {
        eprintln!("skipping the SceneFrame camera test: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let particles = ParticleBatcher::new({
        let (vertices, indices) = mesh::billboard_quad();
        Geometry::new(&gfx, &vertices, &indices)
    });

    let mut world = World::new();
    let player_gui = world.create_instance(ClassId::PlayerUI).unwrap();
    let screen = world.create_instance(ClassId::ScreenGui).unwrap();
    world.set_instance_parent(screen, Some(player_gui));
    let mut scene_at = |x: i32, framing: u8| {
        let scene = world.create_instance(ClassId::SceneFrame).unwrap();
        world.set_instance_parent(scene, Some(screen));
        world.instances_mut().edit_gui(scene, |gui| {
            let udim = |offset| UDimValue { scale: 0.0, offset };
            gui.position = [udim(x), udim(32)];
            gui.size = [udim(64), udim(64)];
            gui.background_transparency = 1.0;
            gui.border_size_pixel = 0;
            let scene = gui.scene.as_mut().unwrap();
            scene.environment = false;
            scene.framing = framing;
            scene.camera_position = glam::Vec3::new(0.0, 0.0, -6.0);
            scene.camera_rotation = glam::Quat::IDENTITY;
        });
        let ball = world.spawn(asterune_runtime::world_api::Object::block());
        world.set_instance_parent(ball, Some(scene));
        world
            .object_mut(ball)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .source = asterune_runtime::instance::object::GeometrySource::Primitive(
            asterune_runtime::instance::object::Shape::Ball,
        );
        world
            .object_mut(ball)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = glam::Vec3::splat(2.0);
        world
            .object_mut(ball)
            .unwrap()
            .renderable
            .as_mut()
            .unwrap()
            .color = [1.0, 0.0, 0.0, 1.0];
    };
    scene_at(0, SCENE_FRAMING_FIT);
    scene_at(64, SCENE_FRAMING_MANUAL);

    let data = GuiRenderData::from_arena(world.instances(), (128, 128), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.scene_views.len(), 2);
    let pixels = gfx
        .render(
            std::iter::empty(),
            None,
            &particles,
            &data,
            glam::Vec3::ZERO,
            glam::Mat4::IDENTITY,
            crate::render::effects::PostProcess::default(),
            None,
        )
        .expect("render a frame with two scenes in it")
        .expect("offscreen readback");
    assert_eq!(gfx.scene_draws(), 2, "both scenes drew in the one frame");
    let at = |x: usize, y: usize| {
        let base = (y * 128 + x) * 4;
        [pixels[base], pixels[base + 1], pixels[base + 2]]
    };
    let red = |[r, g, b]: [u8; 3]| r > g + 40 && r > b + 40;
    assert!(
        red(at(32, 64)),
        "the framed scene shows its ball: {:?}",
        at(32, 64)
    );
    assert!(
        !red(at(96, 64)),
        "the scene looking away drew the other scene's view: {:?}",
        at(96, 64)
    );
}
