struct RibbonPoint {
    position_width: vec4<f32>,
    side_u: vec4<f32>,
    color: vec4<f32>,
}

struct Ribbon {
    range: vec4<u32>,
    shading: vec4<f32>,
}

const RIBBON_FACE_CAMERA: u32 = 1u;

struct RibbonFrame {
    flags: vec4<f32>,
}

@group(1) @binding(1) var t_ribbon: texture_2d<f32>;
@group(1) @binding(2) var s_ribbon: sampler;

@group(2) @binding(0) var<storage, read> ribbon_points: array<RibbonPoint>;
@group(2) @binding(1) var<storage, read> ribbons: array<Ribbon>;
@group(2) @binding(2) var<uniform> ribbon_frame: RibbonFrame;

struct RibbonOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
    @location(3) @interpolate(flat) shading: vec2<f32>,
    @location(4) distance: f32,
}

fn point_position(index: u32) -> vec3<f32> {
    return ribbon_points[index].position_width.xyz;
}

@vertex
fn vs_ribbon(@builtin(vertex_index) vertex: u32, @builtin(instance_index) which: u32) -> RibbonOut {
    let ribbon = ribbons[which];
    let first = ribbon.range.x;
    let count = max(ribbon.range.y, 1u);
    let local = min(vertex / 2u, count - 1u);
    let index = first + local;
    let point = ribbon_points[index];
    let center = point.position_width.xyz;
    let side_sign = select(-1.0, 1.0, (vertex & 1u) == 1u);

    let before = point_position(first + select(local, local - 1u, local > 0u));
    let after = point_position(first + min(local + 1u, count - 1u));
    var tangent = after - before;
    if dot(tangent, tangent) < 1e-10 {
        tangent = vec3<f32>(0.0, 1.0, 0.0);
    }
    tangent = normalize(tangent);
    let to_eye = normalize(camera.camera_pos.xyz - center);
    var side = point.side_u.xyz;
    if (ribbon.range.z & RIBBON_FACE_CAMERA) != 0u || dot(side, side) < 1e-8 {
        side = cross(tangent, to_eye);
        if dot(side, side) < 1e-8 {
            side = cross(tangent, vec3<f32>(0.0, 1.0, 0.0));
        }
    }
    side = normalize(side);
    var world = center + side * (side_sign * point.position_width.w);
    world += to_eye * ribbon.shading.w;

    var out: RibbonOut;
    out.clip_pos = camera.view_proj * vec4<f32>(world, 1.0);
    out.uv = vec2<f32>(point.side_u.w - ribbon.shading.z, side_sign * 0.5 + 0.5);
    out.color = point.color;
    out.world = world;
    out.shading = ribbon.shading.xy;
    out.distance = out.clip_pos.w;
    return out;
}

fn ribbon_sample(in: RibbonOut) -> vec4<f32> {
    let along = vec2<f32>(fract(in.uv.x), in.uv.y);
    let texel = textureSampleGrad(t_ribbon, s_ribbon, along, dpdx(in.uv), dpdy(in.uv));
    var color = in.color.rgb * texel.rgb;
    let emission = clamp(in.shading.x, 0.0, 1.0);
    let influence = clamp(in.shading.y, 0.0, 1.0) * (1.0 - emission);
    if influence > 0.0 && ribbon_frame.flags.x > 0.5 {
        color *= mix(vec3<f32>(1.0), particle_light(in.world), influence);
    }
    return vec4<f32>(color, in.color.a * texel.a);
}

struct RibbonAir {
    inscatter: vec3<f32>,
    through: f32,
}

fn ribbon_air(world: vec3<f32>) -> RibbonAir {
    var air: RibbonAir;
    air.inscatter = apply_atmosphere(vec3<f32>(0.0), world);
    let through = apply_atmosphere(vec3<f32>(1.0), world) - air.inscatter;
    air.through = clamp(dot(through, vec3<f32>(1.0 / 3.0)), 0.0, 1.0);
    return air;
}

@fragment
fn fs_ribbon(in: RibbonOut) -> @location(0) vec4<f32> {
    let sample = ribbon_sample(in);
    let air = ribbon_air(in.world);
    let emission = clamp(in.shading.x, 0.0, 1.0);
    let blended = sample.a * (1.0 - emission);
    let color = sample.rgb * sample.a * air.through + air.inscatter * blended;
    return vec4<f32>(color, blended);
}

@fragment
fn fs_ribbon_additive(in: RibbonOut) -> @location(0) vec4<f32> {
    let sample = ribbon_sample(in);
    let air = ribbon_air(in.world);
    let emission = clamp(in.shading.x, 0.0, 1.0);
    return vec4<f32>(sample.rgb * sample.a * emission * air.through, 0.0);
}

struct RibbonOit {
    @location(0) accumulated: vec4<f32>,
    @location(1) revealage: vec4<f32>,
}

@fragment
fn fs_ribbon_oit(in: RibbonOut) -> RibbonOit {
    let sample = ribbon_sample(in);
    let air = ribbon_air(in.world);
    let emission = clamp(in.shading.x, 0.0, 1.0);
    let blended = sample.a * (1.0 - emission);
    let color = sample.rgb * blended * air.through + air.inscatter * blended;
    let depth = max(in.distance, 0.0);
    let weight = clamp(
        10.0 / (1e-5 + pow(depth / 5.0, 2.0) + pow(depth / 200.0, 6.0)),
        1e-2,
        3e3,
    );
    var out: RibbonOit;
    out.accumulated = vec4<f32>(color, blended) * weight;
    out.revealage = vec4<f32>(blended);
    return out;
}
