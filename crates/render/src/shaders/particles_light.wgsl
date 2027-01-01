const PARTICLE_DIRECT_SHARE: f32 = 0.65;

fn particle_ambient(position: vec3<f32>) -> vec3<f32> {
    let sky = max(environment_sh.live[0].rgb * 0.282095, vec3<f32>(0.0)) * camera.lighting_params.z;
    if !realistic_lighting_on() {
        return sky + camera.ambient.rgb * 0.5;
    }
    let grid = legacy_light_grid_sample(position);
    let sky_visibility = mix(1.0, grid.a, camera.light_grid_size.w);
    var ambient = mix(camera.indoor_ambient.rgb, camera.ambient.rgb * 0.65, sky_visibility)
        + sky * sky_visibility;
    let traced = particle_gi(position, camera.ambient.rgb * 0.65 + sky);
    ambient = mix(ambient, traced.rgb, traced.a);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let above = reflection_probe_light(position, up, up, 1.0);
    let below = reflection_probe_light(position, -up, -up, 1.0);
    ambient = mix(ambient, 0.5 * (above.diffuse + below.diffuse), above.diffuse_weight);
    let volume_above = probe_volume_light(position, up, vec3<f32>(0.0));
    let volume_below = probe_volume_light(position, -up, vec3<f32>(0.0));
    let volume_sky = 0.5 * (volume_above.sky + volume_below.sky);
    let volume_light = 0.5 * (volume_above.irradiance + volume_below.irradiance)
        + (camera.ambient.rgb * 0.65 + sky) * volume_sky
        + camera.indoor_ambient.rgb * (1.0 - volume_sky);
    return mix(ambient, volume_light, volume_above.weight);
}

fn particle_light(position: vec3<f32>) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    if max3(camera.key_color.rgb) > 0.0 {
        let sun = normalize(camera.sun_dir.xyz);
        let visibility = sun_shadow(position, sun, sun, NOT_ROUND, vec2<f32>(0.0)) * cloud_shadow(position);
        light = camera.key_color.rgb * visibility * PARTICLE_DIRECT_SHARE;
    }
    light += particle_ambient(position);
    let local_count = u32(camera.local_meta.x);
    let node_count = select(0u, local_count * 2u - 1u, local_count > 0u);
    var node_index = 0u;
    loop {
        if node_index >= node_count { break; }
        let node = t_light_tree.nodes[node_index];
        if any(position < node.low) || any(position > node.high) {
            node_index = node.escape;
            continue;
        }
        node_index += 1u;
        if node.light == 0u { continue; }
        let index = node.light - 1u;
        let extra = t_local_lights.lights[index].extra;
        let local = t_local_lights.lights[index].data;
        let delta = local[0].xyz - position;
        let distance_squared = dot(delta, delta);
        let range = max(local[3].x, 0.001);
        if distance_squared >= range * range { continue; }
        let distance_to_light = sqrt(distance_squared);
        let to_light = delta / max(distance_to_light, 0.001);
        let kind = local[0].w;
        var cone = 1.0;
        if kind > 2.5 {
            let facing = dot(-to_light, normalize(local[2].xyz));
            cone = select(clamp(facing, 0.0, 1.0), clamp(abs(facing), 0.0, 1.0), kind > 3.5);
        } else if kind > 0.5 {
            let axis_cosine = dot(-to_light, normalize(local[2].xyz));
            let outer = local[2].w;
            cone = smoothstep(outer, mix(outer, 1.0, 0.35), axis_cosine);
        }
        if cone <= 0.0 { continue; }
        let falloff = max(distance_to_light, 0.14);
        let window = clamp(1.0 - pow(distance_to_light / range, 4.0), 0.0, 1.0);
        let attenuation = 1.96 / (falloff * falloff) * window * window;
        var shadow = 1.0;
        let rotation = vec2<f32>(1.0, 0.0);
        if local[3].y > 0.0 {
            shadow = point_shadow(position, vec3<f32>(0.0), vec3<f32>(0.0), NOT_ROUND, local[0].xyz, range, local[3].y, local[3].w, rotation, extra.x, false);
        } else if local[3].y < 0.0 {
            shadow = projected_local_shadow(position, vec3<f32>(0.0), vec3<f32>(0.0), NOT_ROUND, local[3].y, index, 0.0, false);
        }
        light += local[1].rgb * light_texture_factor(index, position) * local[1].w
            * attenuation * cone * shadow * PARTICLE_DIRECT_SHARE;
    }
    return light;
}
