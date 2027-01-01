fn physical_atmosphere_active() -> bool {
    if !world_has(OFF_PHYSICAL_SKY) {
        return false;
    }
    return !world_has(OFF_CLASSIC_SKY) || atmosphere.sun_illuminance.w > 0.5;
}

@group(0) @binding(37) var cloud_shadow_map: texture_2d<f32>;

const CLOUD_SHADOW_FLOOR: f32 = 0.4;

fn cloud_shadow(world_pos: vec3<f32>) -> f32 {
    if !world_has(OFF_CLOUD_SHADOWS) || atmosphere.cloud_shape.y < 0.5 {
        return 1.0;
    }
    let sun = normalize(atmosphere.sun_direction.xyz);
    let layer = atmosphere.cloud_layer;
    let height = world_pos.y * atmosphere.camera.w;
    if sun.y <= 0.0 || height >= layer.x + layer.y {
        return 1.0;
    }
    let ground = (world_pos.xz - camera.camera_pos.xz) * atmosphere.camera.w
        - sun.xz / max(sun.y, 0.05) * max(height, 0.0);
    let uv = (ground - atmosphere.cloud_shadow.xy) / atmosphere.cloud_color.w + vec2<f32>(0.5);
    let edge = max(abs(uv.x - 0.5), abs(uv.y - 0.5));
    if edge >= 0.5 {
        return 1.0;
    }
    let depths = textureSampleLevel(cloud_shadow_map, atmosphere_clamp_sampler, uv, 0.0);
    let level = clamp((height - layer.x) / max(layer.y, 1e-3), 0.0, 1.0) * 3.0;
    var depth = mix(depths.z, 0.0, clamp(level - 2.0, 0.0, 1.0));
    if level < 2.0 {
        depth = mix(depths.y, depths.z, clamp(level - 1.0, 0.0, 1.0));
    }
    if level < 1.0 {
        depth = mix(depths.x, depths.y, level);
    }
    let shadow = mix(CLOUD_SHADOW_FLOOR, 1.0, exp(-depth));
    return mix(shadow, 1.0, smoothstep(0.4, 0.5, edge));
}

/// Must match `SCREEN_CLOUDS` in `render/post/screen_space.rs`.
const SCREEN_CLOUDS: u32 = 8192u;

fn screen_clouds(world_pos: vec3<f32>, pixel_distance: f32) -> vec4<f32> {
    if (WORLD_SCREEN_OFF & SCREEN_CLOUDS) != 0u || (u32(camera.screen_space.x) & SCREEN_CLOUDS) == 0u {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let r_base = atmosphere_bottom() + atmosphere.cloud_layer.x;
    let cam_r = atmosphere_camera_radius();
    let dist_km = pixel_distance * atmosphere.camera.w;
    if cam_r < r_base {
        let pos_r = length(
            atmosphere.camera.xyz + (world_pos - camera.camera_pos.xyz) * atmosphere.camera.w,
        );
        if pos_r < r_base && (r_base - pos_r) * 0.97 > 0.02 + dist_km * 0.03 {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    }
    let clip = camera.view_proj * vec4<f32>(world_pos, 1.0);
    if clip.w <= 1e-6 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let ndc = clip.xy / clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let pixel = (camera.viewport.xy + uv * camera.viewport.zw) * atmosphere.cloud_view.xy;
    return cloud_view_sample(pixel, dist_km);
}

fn haze_sun_phase(view: vec3<f32>) -> f32 {
    let lobe = camera.atmosphere_color.a * 0.5;
    if lobe <= 0.0 {
        return 0.25;
    }
    let cos_sun = dot(view, normalize(camera.sun_dir.xyz));
    let g = 0.72;
    let denominator = max(1.0 + g * g - 2.0 * g * cos_sun, 1e-4);
    let forward = 0.25 * (1.0 - g * g) / (denominator * sqrt(denominator));
    return (0.25 + lobe * forward) / (1.0 + lobe);
}

fn physical_haze_source(view: vec3<f32>) -> vec3<f32> {
    let albedo = camera.atmosphere_color.rgb;
    var source = albedo * (camera.key_color.rgb * haze_sun_phase(view) + physical_haze_fill());
    let haze = camera.atmosphere_decay.a;
    if haze > 0.0 {
        let horizon = 1.0 - abs(view.y);
        source *= 1.0 + haze * 0.10 * horizon * horizon;
    }
    return source;
}

fn physical_haze_fill() -> vec3<f32> {
    let sky = atmosphere_skylight();
    let ground = 0.2 * (camera.key_color.rgb * max(normalize(camera.sun_dir.xyz).y, 0.0) + sky);
    return 0.5 * (sky + ground) + camera.ambient.rgb * 0.1;
}


fn sky_behind_draw_distance(view: vec3<f32>) -> vec3<f32> {
    var color = atmosphere_sky(view);
    let altitude = atmosphere_camera_radius() - atmosphere.planet.x;
    let near_ground = (1.0 - smoothstep(3.0, 15.0, altitude)) * (1.0 - planet_ground_weight());
    if near_ground > 0.0 && view.y < 0.0 {
        let mirrored = atmosphere_sky(vec3<f32>(view.x, -view.y, view.z));
        let depth = smoothstep(0.0, 0.9, -view.y);
        color = mix(color, mirrored * mix(1.0, 0.45, depth), near_ground);
    }
    return color;
}

fn physical_atmosphere_terms(world_pos: vec3<f32>) -> AtmosphereTerms {
    let to_pixel = world_pos - camera.camera_pos.xyz;
    let pixel_distance = length(to_pixel);
    if pixel_distance < 1e-4 {
        return AtmosphereTerms(vec3<f32>(1.0), vec3<f32>(0.0));
    }
    let view = to_pixel / pixel_distance;
    let fade = surface_fade;
    var behind = vec3<f32>(0.0);
    if fade > 0.0 {
        behind = sky_behind_draw_distance(view);
    }
    var transmitted: vec3<f32>;
    var inscattered: vec3<f32>;
    if air_active() {
        if atmosphere.fog.z > 0.5 && pixel_distance <= atmosphere.fog.x {
            transmitted = vec3<f32>(1.0);
            inscattered = vec3<f32>(0.0);
        } else {
            var transmittance = atmosphere_transmittance(world_pos);
            if atmosphere.fog.z > 0.5 {
                let reach = atmosphere.fog.x;
                transmittance = transmittance / max(
                    atmosphere_transmittance(camera.camera_pos.xyz + view * reach),
                    vec3<f32>(1e-6),
                );
            }
            let haze = physical_haze_source(view) * (vec3<f32>(1.0) - transmittance);
            transmitted = transmittance;
            inscattered = haze;
            if fade > 0.0 {
                behind = behind * transmittance + haze;
            }
        }
    } else {
        let fog = clamp(
            (pixel_distance - camera.fog_params.x) * camera.fog_params.z,
            0.0,
            1.0,
        );
        transmitted = vec3<f32>(1.0 - fog);
        inscattered = camera.fog_color.rgb * fog;
        if fade > 0.0 {
            behind = mix(behind, camera.fog_color.rgb, fog);
        }
    }
    if (world_has(OFF_VOLUMETRIC_FOG) && scene_fog_active()) {
        let fog = scene_fog(view, pixel_distance);
        transmitted = transmitted * fog.a;
        inscattered = inscattered * fog.a + fog.rgb;
        if fade > 0.0 {
            behind = behind * fog.a + fog.rgb;
        }
    }
    let aerial = atmosphere_aerial_perspective(view, pixel_distance * atmosphere.camera.w);
    let clouds = screen_clouds(world_pos, pixel_distance);
    let surface_scale = (1.0 - fade) * clouds.a;
    let surface_inscatter = mix(inscattered * aerial.a + aerial.rgb, behind, fade);
    return AtmosphereTerms(
        transmitted * (aerial.a * surface_scale),
        surface_inscatter * clouds.a + clouds.rgb,
    );
}

fn apply_physical_atmosphere(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let terms = physical_atmosphere_terms(world_pos);
    return color * terms.transmitted + terms.inscattered;
}

fn classic_volumetric_fog_terms(
    transmitted: vec3<f32>,
    inscattered: vec3<f32>,
    world_pos: vec3<f32>,
) -> AtmosphereTerms {
    if !(world_has(OFF_VOLUMETRIC_FOG) && scene_fog_active()) {
        return AtmosphereTerms(transmitted, inscattered);
    }
    let to_pixel = world_pos - camera.camera_pos.xyz;
    let pixel_distance = length(to_pixel);
    let fog = scene_fog(to_pixel / max(pixel_distance, 1e-4), pixel_distance);
    return AtmosphereTerms(transmitted * fog.a, inscattered * fog.a + fog.rgb);
}

fn apply_classic_volumetric_fog(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    if !(world_has(OFF_VOLUMETRIC_FOG) && scene_fog_active()) {
        return color;
    }
    let to_pixel = world_pos - camera.camera_pos.xyz;
    let pixel_distance = length(to_pixel);
    let fog = scene_fog(to_pixel / max(pixel_distance, 1e-4), pixel_distance);
    return color * fog.a + fog.rgb;
}

fn physical_medium_visibility(world_pos: vec3<f32>) -> f32 {
    let to_pixel = world_pos - camera.camera_pos.xyz;
    let pixel_distance = length(to_pixel);
    let view = to_pixel / max(pixel_distance, 1e-4);
    let planet = atmosphere_aerial_perspective(view, pixel_distance * atmosphere.camera.w).a
        * screen_clouds(world_pos, pixel_distance).a;
    if !air_active() {
        let fog = clamp((pixel_distance - camera.fog_params.x) * camera.fog_params.z, 0.0, 1.0);
        return (1.0 - fog) * planet;
    }
    let transmittance = atmosphere_transmittance(world_pos);
    return clamp(dot(transmittance, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0) * planet;
}
