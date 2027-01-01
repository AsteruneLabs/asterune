struct PackMaterialSample {
    albedo: vec3<f32>,
    tangent_normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    occlusion: f32,
    tiling: f32,
    uv: vec2<f32>,
}

fn pack_tiling(entry: MaterialEntry) -> f32 {
    return select(entry.tiling, entry.overrides.z, entry.overrides.z > 0.0);
}


struct TilingBreak {
    offset_a: vec2<f32>,
    offset_b: vec2<f32>,
    blend: f32,
    amount: f32,
}

fn tiling_break(uv: vec2<f32>, amount: f32) -> TilingBreak {
    if amount <= 0.0 {
        return TilingBreak(vec2<f32>(0.0), vec2<f32>(0.0), 0.0, 0.0);
    }
    let k = value_noise(uv * 0.37) * 8.0;
    let index = floor(k);
    return TilingBreak(
        sin(vec2<f32>(3.0, 7.0) * index),
        sin(vec2<f32>(3.0, 7.0) * (index + 1.0)),
        smoothstep(0.25, 0.75, fract(k)),
        amount,
    );
}

fn sample_pack_map(
    map: u32,
    uv: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    layer: i32,
) -> vec4<f32> {
    if map == 0u {
        return textureSampleGrad(t_pack_color, s_material, uv, layer, uv_dx, uv_dy);
    }
    if map == 1u {
        return textureSampleGrad(t_pack_normal, s_material, uv, layer, uv_dx, uv_dy);
    }
    return textureSampleGrad(t_pack_surface, s_material, uv, layer, uv_dx, uv_dy);
}

fn sample_pack_map_broken(
    map: u32,
    uv: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    layer: i32,
    broken: TilingBreak,
) -> vec4<f32> {
    if broken.amount <= 0.0 {
        return sample_pack_map(map, uv, uv_dx, uv_dy, layer);
    }
    let a = sample_pack_map(map, uv + broken.offset_a, uv_dx, uv_dy, layer);
    let b = sample_pack_map(map, uv + broken.offset_b, uv_dx, uv_dy, layer);
    let varied = mix(a, b, broken.blend);
    if broken.amount >= 0.999 {
        return varied;
    }
    return mix(sample_pack_map(map, uv, uv_dx, uv_dy, layer), varied, broken.amount);
}

fn sample_pack_map_far(
    map: u32,
    uv: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    layer: i32,
    far_tiling: f32,
    blend: f32,
    broken: TilingBreak,
) -> vec4<f32> {
    let near = sample_pack_map_broken(map, uv, uv_dx, uv_dy, layer, broken);
    if far_tiling <= 0.0 || blend <= 0.0 {
        return near;
    }
    let far = sample_pack_map(
        map,
        uv * far_tiling,
        uv_dx * far_tiling,
        uv_dy * far_tiling,
        layer,
    );
    return mix(near, far, blend);
}

fn sample_pack_height(uv: vec2<f32>, uv_dx: vec2<f32>, uv_dy: vec2<f32>, layer: i32) -> f32 {
    return textureSampleGrad(t_pack_height, s_material, uv, layer, uv_dx, uv_dy).r;
}

fn parallax_uv(
    uv: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    layer: i32,
    ray: vec3<f32>,
    depth: f32,
    max_steps: f32,
) -> vec2<f32> {
    let dims = vec2<f32>(textureDimensions(t_pack_height));
    let dx = uv_dx * dims;
    let dy = uv_dy * dims;
    let dx2 = dot(dx, dx);
    let dy2 = dot(dy, dy);
    let max2 = max(dx2, dy2);
    let min2 = min(dx2, dy2);
    let height_lod = max(0.5 * log2(max(min2, max2 * (1.0 / 256.0))), 0.0);
    let anisotropic = max2 > 2.25 * min2 && max2 > 1.0;

    var surface_depth = 1.0 - textureSampleLevel(t_pack_height, s_material, uv, layer, height_lod).r;
    if surface_depth <= 0.0 && (!anisotropic || 1.0 - sample_pack_height(uv, uv_dx, uv_dy, layer) <= 0.0) {
        return uv;
    }
    let steepness = max(abs(ray.z), 0.05);
    let layer_count = clamp(mix(max_steps, max_steps * 0.25, steepness), 1.0, 64.0);
    let layer_depth = 1.0 / layer_count;
    let delta = ray.xy / steepness * depth * layer_depth;
    var current = uv;
    var current_depth = 0.0;
    var prev_surface_depth = surface_depth;
    for (var i = 0; i < 64 && f32(i) < layer_count && surface_depth > current_depth; i++) {
        prev_surface_depth = surface_depth;
        current += delta;
        current_depth += layer_depth;
        surface_depth = 1.0 - textureSampleLevel(t_pack_height, s_material, current, layer, height_lod).r;
    }
    var above = current - delta;
    var above_depth = current_depth - layer_depth;
    var below = current;
    var below_depth = current_depth;
    var above_surface = prev_surface_depth;
    var below_surface = surface_depth;
    if anisotropic {
        below_surface = 1.0 - sample_pack_height(below, uv_dx, uv_dy, layer);
        for (var j = 0; j < 4 && below_depth < 1.0 && below_surface > below_depth; j++) {
            above = below;
            above_depth = below_depth;
            below += delta;
            below_depth += layer_depth;
            below_surface = 1.0 - sample_pack_height(below, uv_dx, uv_dy, layer);
        }
        above_surface = 1.0 - sample_pack_height(above, uv_dx, uv_dy, layer);
        for (var j = 0; j < 4 && above_depth > 0.0 && above_surface <= above_depth; j++) {
            below = above;
            below_depth = above_depth;
            below_surface = above_surface;
            above -= delta;
            above_depth -= layer_depth;
            above_surface = 1.0 - sample_pack_height(above, uv_dx, uv_dy, layer);
        }
    }
    for (var i = 0; i < 4; i++) {
        let middle = (above + below) * 0.5;
        let middle_depth = (above_depth + below_depth) * 0.5;
        var middle_height: f32;
        if anisotropic {
            middle_height = sample_pack_height(middle, uv_dx, uv_dy, layer);
        } else {
            middle_height = textureSampleLevel(t_pack_height, s_material, middle, layer, height_lod).r;
        }
        let middle_surface = 1.0 - middle_height;
        if middle_surface > middle_depth {
            above = middle;
            above_depth = middle_depth;
            above_surface = middle_surface;
        } else {
            below = middle;
            below_depth = middle_depth;
            below_surface = middle_surface;
        }
    }
    let after = below_surface - below_depth;
    let before = above_surface - above_depth;
    let weight = after / min(after - before, -1e-5);
    return mix(below, above, clamp(weight, 0.0, 1.0));
}

fn sample_pack_material(
    entry: MaterialEntry,
    position: vec3<f32>,
    object_normal: vec3<f32>,
    view_distance: f32,
    world_pos: vec3<f32>,
    world_normal: vec3<f32>,
    view: vec3<f32>,
) -> PackMaterialSample {
    let layer = i32(entry.slot);
    let tiling = pack_tiling(entry);
    var uv = source_material_uv(position, object_normal) * tiling;
    let gradients = source_material_uv_gradients(position, object_normal) * tiling;
    let uv_dx = gradients.xy;
    let uv_dy = gradients.zw;
    let far_blend = select(
        0.0,
        clamp(view_distance / max(entry.far_distance, 0.28), 0.0, 1.0),
        entry.far_tiling > 0.0,
    );

    let authored = realistic_lighting_on() || (entry.flags & MATERIAL_FLAG_VARIANT) != 0u;

    let has_height = (entry.flags & MATERIAL_FLAG_HAS_HEIGHT) != 0u;
    if has_height {
        let parallax_depth = entry.relief.y;
        let fade = 1.0 - smoothstep(16.8, 33.6, view_distance);
        if authored && parallax_depth > 0.0 && temporal.parallax_steps > 0.5 && fade > 0.0 {
            let ray = -view;
            let frame = tangent_frame(world_normal, world_pos, uv_dx, uv_dy);
            let ray_t = vec3<f32>(dot(ray, frame[0]), dot(ray, frame[1]), dot(ray, world_normal));
            let grazing_fade = smoothstep(0.08, 0.3, abs(ray_t.z));
            if grazing_fade > 0.0 {
                uv = parallax_uv(
                    uv,
                    uv_dx,
                    uv_dy,
                    layer,
                    ray_t,
                    parallax_depth / MATERIAL_UNIT * tiling * fade * grazing_fade,
                    temporal.parallax_steps,
                );
            }
        }
    }
    let broken = tiling_break(uv, select(0.0, entry.relief.z, authored));

    let color = sample_pack_map_far(0u, uv, uv_dx, uv_dy, layer, entry.far_tiling, far_blend, broken);
    var albedo = color.rgb * entry.brightness;

    var tangent_normal = vec3<f32>(0.0, 0.0, 1.0);
    if (entry.flags & MATERIAL_FLAG_HAS_NORMAL) != 0u {
        let encoded = sample_pack_map_far(
            1u,
            uv,
            uv_dx,
            uv_dy,
            layer,
            entry.far_tiling,
            far_blend,
            broken,
        );
        var axes = (encoded.ag * 2.0 - vec2<f32>(1.0)) * entry.normal_strength;
        if authored && entry.detail_strength > 0.0 {
            let detail_fade = 1.0 - smoothstep(3.36, 11.2, view_distance);
            if detail_fade > 0.0 {
                let scale = max(entry.detail_tiling, 1.0);
                let detail = sample_pack_map(1u, uv * scale, uv_dx * scale, uv_dy * scale, layer);
                axes += (detail.ag * 2.0 - vec2<f32>(1.0)) * entry.detail_strength * detail_fade;
            }
        }
        tangent_normal = vec3<f32>(
            axes,
            sqrt(max(1.0 - dot(axes, axes), 0.0)),
        );
        let shading_fade = clamp(1.0 - view_distance / 84.0, 0.0, 1.0);
        tangent_normal = vec3<f32>(tangent_normal.xy * shading_fade, tangent_normal.z);
    }

    var roughness = entry.roughness;
    var metallic = entry.metallic;
    var occlusion = 1.0;
    if (entry.flags & MATERIAL_FLAG_HAS_SURFACE) != 0u {
        let surface = sample_pack_map_far(
            2u,
            uv,
            uv_dx,
            uv_dy,
            layer,
            entry.far_tiling,
            far_blend,
            broken,
        );
        occlusion = surface.r;
        roughness = clamp(surface.g * entry.roughness, 0.03, 1.0);
        metallic = clamp(surface.b * entry.metallic, 0.0, 1.0);
    }

    return PackMaterialSample(
        albedo,
        normalize(tangent_normal),
        roughness,
        metallic,
        occlusion,
        tiling,
        uv,
    );
}
