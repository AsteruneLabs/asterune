struct GiDumpInput {
    point: vec4<f32>,
    normal: vec4<f32>,
    eye: vec4<f32>,
}

@group(1) @binding(0) var<uniform> dump_input: GiDumpInput;
@group(1) @binding(1) var<storage, read_write> dump_out: array<vec4<f32>>;

const DUMP_HEADER: u32 = 1u;
const DUMP_WORDS: u32 = 6u;

@compute @workgroup_size(1)
fn dump() {
    let world_pos = dump_input.point.xyz;
    let n = normalize(dump_input.normal.xyz);
    let to_eye = normalize(dump_input.eye.xyz - world_pos);
    var c = 0u;
    if dump_input.point.w >= 0.0 {
        c = u32(dump_input.point.w);
    } else {
        loop {
            if c + 1u >= gi_cascade_count() || gi_cascade_weight(c, world_pos) > 0.0 {
                break;
            }
            c += 1u;
        }
    }
    let spacing = gi_probe_spacing(c);
    let p = world_pos + n * (0.2 * spacing) + to_eye * (0.3 * spacing);
    dump_out[0] = vec4<f32>(f32(c), p);
    let g = p / spacing - vec3<f32>(0.5);
    let base = floor(g);
    let alpha = g - base;
    let low = gi.cascades[c].probe_base.xyz;
    let high = low + vec3<i32>(gi.probes.xyz) - vec3<i32>(1);
    let irradiance_size = vec2<f32>(textureDimensions(t_gi_irradiance));
    let visibility_size = vec2<f32>(textureDimensions(t_gi_visibility));
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let at = DUMP_HEADER + corner * DUMP_WORDS;
        let offset = vec3<f32>(f32(corner & 1u), f32((corner >> 1u) & 1u), f32((corner >> 2u) & 1u));
        let k = vec3<i32>(base + offset);
        for (var word = 0u; word < DUMP_WORDS; word += 1u) {
            dump_out[at + word] = vec4<f32>(0.0);
        }
        if any(k < low) || any(k > high) {
            dump_out[at] = vec4<f32>(vec3<f32>(k), -1.0);
            continue;
        }
        let slot = gi_probe_slot(c, k);
        let state = gi_probe_states[slot];
        let probe = gi_probe_position(c, k) + state.xyz;
        dump_out[at] = vec4<f32>(probe, f32(slot));
        dump_out[at + 1u] = state;
        let to_probe = probe - p;
        let distance = max(length(to_probe), 1e-4);
        let direction = to_probe / distance;
        let trilinear = mix(vec3<f32>(1.0) - alpha, alpha, offset);
        let near = trilinear.x * trilinear.y * trilinear.z;
        let wrap = (dot(direction, n) + 1.0) * 0.5;
        var weight = wrap * wrap + 0.02;
        let moments = textureSampleLevel(
            t_gi_visibility,
            s_environment,
            gi_vis_atlas_uv(slot, -direction, visibility_size),
            0.0,
        ).xy;
        let variance = abs(moments.y - moments.x * moments.x);
        let slack = gi_visibility_slack(c, variance);
        var seen = 1.0;
        if distance > moments.x + slack {
            let difference = distance - moments.x - slack;
            let chebyshev = variance / max(variance + difference * difference, 1e-6);
            seen = chebyshev * chebyshev * chebyshev;
            let behind_by = clamp(moments.x / distance, 0.0, 1.0);
            let near_miss = behind_by * behind_by;
            weight *= max(seen, 0.02 * near_miss * near_miss);
        }
        weight = max(weight, 1e-6);
        if weight < 0.2 {
            weight = weight * weight * weight / 0.04;
        }
        weight *= near;
        if state.w < 0.5 {
            weight = 0.0;
        }
        dump_out[at + 2u] = vec4<f32>(distance, moments, seen);
        dump_out[at + 3u] = vec4<f32>(wrap, near, weight, dot(direction, n));
        dump_out[at + 4u] = textureSampleLevel(
            t_gi_irradiance,
            s_environment,
            gi_atlas_uv(slot, n, irradiance_size),
            0.0,
        );
        dump_out[at + 5u] = vec4<f32>(direction, 0.0);
    }
}
