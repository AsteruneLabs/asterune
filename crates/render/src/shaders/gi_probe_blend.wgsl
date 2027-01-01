@group(0) @binding(0) var<storage, read> rays: array<vec2<u32>>;
@group(0) @binding(1) var<storage, read_write> light_history: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read_write> distance_history: array<u32>;
@group(0) @binding(3) var irradiance_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var visibility_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var<storage, read_write> states: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> keys: array<vec4<i32>>;
@group(0) @binding(7) var<storage, read> update_list: array<u32>;

const MAX_RAYS: u32 = 256u;
const MISS: f32 = 1e5;
const TEXELS: u32 = 36u;
const VIS_TEXELS: u32 = 64u;

var<workgroup> ray_light: array<vec4<f32>, MAX_RAYS>;
var<workgroup> ray_directions: array<vec4<f32>, MAX_RAYS>;
var<workgroup> light_tile: array<vec4<f32>, 36>;
var<workgroup> sh_terms: array<vec4<f32>, 36>;
var<workgroup> distance_tile: array<vec2<f32>, 64>;
var<workgroup> updates: u32;
var<workgroup> back_count: atomic<u32>;

fn border_source(texel: vec2<u32>, last: u32) -> vec2<u32> {
    var source = texel;
    let x_edge = texel.x == 0u || texel.x == last;
    let y_edge = texel.y == 0u || texel.y == last;
    if x_edge && y_edge {
        source = vec2<u32>(select(1u, last - 1u, texel.x == 0u), select(1u, last - 1u, texel.y == 0u));
    } else if x_edge {
        source = vec2<u32>(select(last - 1u, 1u, texel.x == 0u), last - texel.y);
    } else if y_edge {
        source = vec2<u32>(last - texel.x, select(last - 1u, 1u, texel.y == 0u));
    }
    return source - vec2<u32>(1u);
}

fn texel_direction(texel: vec2<u32>, interior: f32) -> vec3<f32> {
    let uv = (vec2<f32>(texel) + vec2<f32>(0.5)) / interior;
    return gi_oct_decode(uv * 2.0 - vec2<f32>(1.0));
}

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@compute @workgroup_size(128)
fn blend(@builtin(local_invocation_index) thread: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let listed = group.x;
    let entry = update_list[listed];
    let probe = entry / GI_PHASES;
    let count = gi_probe_count();
    let c = probe / count;
    if c >= gi_cascade_count() {
        return;
    }
    let ray_count = min(gi.shape.w, MAX_RAYS);
    let spacing = gi_probe_spacing(c);
    let reach = spacing * 3.0;
    if thread == 0u {
        let key = keys[probe];
        updates = u32(max(key.w, 0));
        let next = key.w + 1;
        keys[probe].w = select(next, next - i32(GI_PHASES), next >= 1000000);
        atomicStore(&back_count, 0u);
    }
    workgroupBarrier();
    var local_backs = 0u;
    for (var i = thread; i < ray_count; i += 128u) {
        let ray = rays[listed * gi.shape.w + i];
        let raw_d = bitcast<f32>(ray.y);
        ray_light[i] = vec4<f32>(gi_unpack_rgb9e5(ray.x), raw_d);
        var vis_d = min(abs(raw_d), reach);
        if raw_d < 0.0 {
            vis_d = min(vis_d, spacing * 0.05);
            local_backs += 1u;
        }
        ray_directions[i] = vec4<f32>(gi_ray_direction(i, ray_count, entry), vis_d);
    }
    if local_backs > 0u {
        atomicAdd(&back_count, local_backs);
    }
    workgroupBarrier();
    let age = workgroupUniformLoad(&updates);
    let phase = age % GI_PHASES;
    let share = 1.0 / f32(phase + 1u);
    let first = age < GI_PHASES;
    let publish = first || phase + 1u == GI_PHASES;
    let sh_slot = gi_probe_sh_slot(probe);
    if thread == 0u {
        let previous = select(0.0, states[sh_slot].w, phase != 0u);
        let backs = previous + f32(atomicLoad(&back_count));
        states[sh_slot].w = backs;
        if publish {
            states[probe].w = select(1.0, 0.0, backs * share > 0.45 * f32(ray_count));
        }
    }

    if thread < TEXELS {
        let direction = texel_direction(vec2<u32>(thread % 6u, thread / 6u), GI_INTERIOR);
        var sum = vec3<f32>(0.0);
        var sky = 0.0;
        var total = 0.0;
        for (var i = 0u; i < ray_count; i += 1u) {
            let cosine = dot(direction, ray_directions[i].xyz);
            if cosine <= 0.0 {
                continue;
            }
            let ray = ray_light[i];
            if ray.a >= 0.0 {
                sum += ray.rgb * cosine;
            }
            sky += select(0.0, cosine, ray.a >= MISS);
            total += cosine;
        }
        var fresh_light = vec4<f32>(0.0);
        if total > 0.0 {
            fresh_light = vec4<f32>(sum / total, sky / total);
        }
        let slot = probe * TEXELS + thread;
        let stored = light_history[slot];
        if phase != 0u {
            let mean = vec4<f32>(unpack2x16float(stored.x), unpack2x16float(stored.y));
            fresh_light = mix(mean, fresh_light, share);
        }
        var light = fresh_light;
        var published = stored.zw;
        if publish && !first {
            let previous = vec4<f32>(unpack2x16float(stored.z), unpack2x16float(stored.w));
            let cycles = f32(age / GI_PHASES);
            let settling = cycles / (cycles + 1.0);
            let hysteresis = min(pow(gi.params.x, f32(GI_PHASES)), settling);
            let before = luminance(previous.rgb);
            let after = luminance(fresh_light.rgb);
            let change = abs(after - before) / max(max(before, after), 0.02);
            light = mix(fresh_light, previous, mix(hysteresis, 0.25, smoothstep(0.6, 0.9, change)));
        }
        if publish {
            published = vec2<u32>(pack2x16float(light.rg), pack2x16float(light.ba));
        }
        light_history[slot] = vec4<u32>(pack2x16float(fresh_light.rg), pack2x16float(fresh_light.ba), published);
        light_tile[thread] = light;
    } else if thread < TEXELS + VIS_TEXELS {
        let vis_lane = thread - TEXELS;
        let direction = texel_direction(vec2<u32>(vis_lane % 8u, vis_lane / 8u), GI_VIS_INTERIOR);
        var moments = vec2<f32>(0.0);
        var sharp_total = 0.0;
        var closest_cosine = -1.0;
        var closest_distance = reach;
        for (var i = 0u; i < ray_count; i += 1u) {
            let rd = ray_directions[i];
            let cosine = dot(direction, rd.xyz);
            if cosine <= 0.0 {
                continue;
            }
            let distance = rd.w;
            if cosine > closest_cosine {
                closest_cosine = cosine;
                closest_distance = distance;
            }
            if cosine > 0.6812 {
                let c2 = cosine * cosine;
                let c8 = c2 * c2 * c2 * c2;
                let sharp = c8 * c8 * c8;
                if sharp > 1e-4 {
                    moments += vec2<f32>(distance, distance * distance) * sharp;
                    sharp_total += sharp;
                }
            }
        }
        var fresh_distance = vec2<f32>(closest_distance, closest_distance * closest_distance);
        if sharp_total > 0.05 {
            fresh_distance = moments / sharp_total;
        }
        let slot = probe * VIS_TEXELS + vis_lane;
        var distance = fresh_distance;
        if phase != 0u {
            distance = mix(unpack2x16float(distance_history[slot]), fresh_distance, share);
        }
        distance_history[slot] = pack2x16float(distance);
        distance_tile[vis_lane] = distance;
    }
    workgroupBarrier();

    if !publish {
        return;
    }

    if thread < 64u {
        let origin = vec2<u32>(gi_tile_origin(probe));
        let texel = vec2<u32>(thread % 8u, thread / 8u);
        let source = border_source(texel, 7u);
        textureStore(irradiance_out, origin + texel, light_tile[source.y * 6u + source.x]);
    }
    if thread < 100u {
        let vis_origin = vec2<u32>(gi_vis_tile_origin(probe));
        let vis_texel = vec2<u32>(thread % 10u, thread / 10u);
        let vis_source = border_source(vis_texel, 9u);
        textureStore(
            visibility_out,
            vis_origin + vis_texel,
            vec4<f32>(distance_tile[vis_source.y * 8u + vis_source.x], 0.0, 0.0),
        );
    }

    if thread < TEXELS {
        let dir = texel_direction(vec2<u32>(thread % 6u, thread / 6u), GI_INTERIOR);
        let luma = luminance(light_tile[thread].rgb);
        sh_terms[thread] = vec4<f32>(dir * luma, luma);
    }
    workgroupBarrier();

    if thread == 0u {
        var sh_sum = vec4<f32>(0.0);
        for (var i = 0u; i < TEXELS; i += 1u) {
            sh_sum += sh_terms[i];
        }
        var r = 1.5 * sh_sum.xyz / max(sh_sum.w, 1e-4);
        let r_len = length(r);
        if r_len > 0.75 {
            r *= 0.75 / r_len;
        }
        states[sh_slot] = vec4<f32>(r, states[sh_slot].w);
    }
}
