@group(1) @binding(14) var t_set_aside: texture_2d<f32>;

const RT_SCREEN_DEPTH_SHARE: f32 = 0.02;
const RT_SCREEN_DEPTH_FLOOR: f32 = 0.04;
const RT_SCREEN_EDGE: f32 = 0.04;
const RT_REACH: f32 = 4000.0;

const RAY_TRACED_REFLECTIONS: bool = true;

fn rt_reflection_origin(position: vec3<f32>, normal: vec3<f32>, eye_distance: f32) -> vec3<f32> {
    return position + normal * (0.01 + eye_distance * 0.0015);
}

fn rt_footprint(eye_distance: f32, travelled: f32, roughness: f32, size: vec2<u32>) -> f32 {
    let vp = camera.view_proj;
    let focal = length(vec3<f32>(vp[0].y, vp[1].y, vp[2].y));
    let pixel_angle = 2.0 / (f32(size.y) * max(focal, 1e-3));
    let spread = pixel_angle + roughness * roughness * 0.5;
    return eye_distance * pixel_angle + travelled * spread;
}

fn rt_screen_light(hit: RtHit, size: vec2<u32>) -> vec4<f32> {
    let clip = camera.view_proj * vec4<f32>(hit.position, 1.0);
    let to_eye = camera.camera_pos.xyz - hit.position;
    if clip.w <= 0.0 || hit.back || dot(hit.normal, to_eye) <= 0.0 {
        return vec4<f32>(0.0);
    }
    let ndc = clip.xy / clip.w;
    let local = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if any(local <= vec2<f32>(0.0)) || any(local >= vec2<f32>(1.0)) {
        return vec4<f32>(0.0);
    }
    let pixel = vec2<i32>(screen_uv(ndc) * vec2<f32>(size));
    let seen = screen_linear_depth(screen_depth_texel(pixel));
    let tolerance = max(seen * RT_SCREEN_DEPTH_SHARE, RT_SCREEN_DEPTH_FLOOR);
    if abs(seen - clip.w) > tolerance {
        return vec4<f32>(0.0);
    }
    let edge = min(min(local.x, 1.0 - local.x), min(local.y, 1.0 - local.y));
    let set_aside = textureLoad(t_set_aside, pixel, 0);
    let color = textureLoad(t_scene, pixel, 0).rgb
        + select(vec3<f32>(0.0), set_aside.rgb, set_aside.a > 0.0);
    return vec4<f32>(color, smoothstep(0.0, RT_SCREEN_EDGE, edge));
}

fn traced_reflection(
    position: vec3<f32>,
    normal: vec3<f32>,
    direction: vec3<f32>,
    mirror: vec3<f32>,
    roughness: f32,
    distance_to_eye: f32,
    size: vec2<u32>,
    hit_reach: ptr<function, f32>,
) -> vec4<f32> {
    let origin = rt_reflection_origin(position, normal, distance_to_eye);
    var ray_origin = origin;
    var ray_direction = direction;
    var ray_reach = RT_REACH;
    var flags = 0u;
    var shading = RtShading(vec3<f32>(0.0), rt_no_shadow_ray());
    var screen = vec4<f32>(0.0);
    loop {
        let found = rt_nearest(ray_origin, ray_direction, 0.0, ray_reach, RT_MASK_ALL, flags);
        if flags != 0u {
            let lit = select(vec3<f32>(0.0), shading.shadow.light, found.kind == RAY_QUERY_INTERSECTION_NONE);
            let color = mix(shading.color + lit, screen.rgb, screen.a);
            return vec4<f32>(min(color, vec3<f32>(32.0)), 1.0);
        }
        let hit = rt_hit(found, origin, direction);
        if !hit.hit {
            *hit_reach = MISS_DISTANCE;
            return vec4<f32>(0.0);
        }
        *hit_reach = min(hit.t, MISS_DISTANCE);
        screen = rt_screen_light(hit, size);
        if screen.a >= 1.0 {
            return vec4<f32>(min(screen.rgb, vec3<f32>(32.0)), 1.0);
        }
        let footprint = rt_footprint(distance_to_eye, hit.t, roughness, size);
        shading = rt_shade(hit, direction, footprint);
        if dot(shading.shadow.light, shading.shadow.light) <= 0.0 {
            let color = mix(shading.color, screen.rgb, screen.a);
            return vec4<f32>(min(color, vec3<f32>(32.0)), 1.0);
        }
        ray_origin = shading.shadow.origin;
        ray_direction = shading.shadow.toward;
        ray_reach = shading.shadow.reach;
        flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT;
    }
    return vec4<f32>(0.0);
}
