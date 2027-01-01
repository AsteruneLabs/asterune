struct StaticInstanceRaw {
    model_0: vec4<f32>,
    model_1: vec4<f32>,
    model_2: vec4<f32>,
    model_3: vec4<f32>,
    base_color: vec4<f32>,
    part_params: vec4<f32>,
    part_meta: vec4<u32>,
}

struct CullGroup {
    range: vec4<u32>,
}

struct CullFrame {
    view_proj: mat4x4<f32>,
    planes: array<vec4<f32>, 6>,
    eye: vec4<f32>,
    viewport: vec4<f32>,
    pyramid: vec4<u32>,
    counts: vec4<u32>,
    groups: array<CullGroup, 128>,
}

struct CullDraw {
    group: u32,
    offset: u32,
    index_count: u32,
    limit: u32,
}

@group(0) @binding(0) var<uniform> cull: CullFrame;
@group(0) @binding(1) var<storage, read> source: array<StaticInstanceRaw>;
@group(0) @binding(2) var<storage, read> bounds: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> visible: array<u32>;
@group(0) @binding(4) var<storage, read_write> output: array<StaticInstanceRaw>;
@group(0) @binding(5) var<storage, read_write> counters: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read> draws: array<CullDraw>;
@group(0) @binding(7) var<storage, read_write> indirect: array<u32>;
@group(1) @binding(8) var pyramid: texture_2d<f32>;

fn group_of(instance: u32) -> u32 {
    var low = 0u;
    var high = cull.counts.y;
    loop {
        if high - low <= 1u {
            break;
        }
        let middle = (low + high) / 2u;
        if cull.groups[middle].range.x <= instance {
            low = middle;
        } else {
            high = middle;
        }
    }
    return low;
}

fn in_view(sphere: vec4<f32>) -> bool {
    for (var plane = 0u; plane < 6u; plane += 1u) {
        if dot(cull.planes[plane].xyz, sphere.xyz) + cull.planes[plane].w < -sphere.w {
            return false;
        }
    }
    let reach = cull.eye.w;
    return distance(sphere.xyz, cull.eye.xyz) - sphere.w <= reach;
}

fn occluded(sphere: vec4<f32>) -> bool {
    if cull.pyramid.w == 0u {
        return false;
    }
    var low = vec2<f32>(1e9);
    var high = vec2<f32>(-1e9);
    var nearest = 0.0;
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let signs = vec3<f32>(
            select(-1.0, 1.0, (corner & 1u) != 0u),
            select(-1.0, 1.0, (corner & 2u) != 0u),
            select(-1.0, 1.0, (corner & 4u) != 0u),
        );
        let clip = cull.view_proj * vec4<f32>(sphere.xyz + signs * sphere.w, 1.0);
        if clip.w <= 1e-4 {
            return false;
        }
        let ndc = clip.xyz / clip.w;
        low = min(low, ndc.xy);
        high = max(high, ndc.xy);
        nearest = max(nearest, ndc.z);
    }
    if nearest >= 1.0 {
        return false;
    }
    let size = vec2<f32>(cull.pyramid.xy);
    let uv_low = clamp(vec2<f32>(low.x * 0.5 + 0.5, 0.5 - high.y * 0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv_high = clamp(vec2<f32>(high.x * 0.5 + 0.5, 0.5 - low.y * 0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let pixel_low = (cull.viewport.xy + uv_low * cull.viewport.zw) * size - vec2<f32>(1.0);
    let pixel_high = (cull.viewport.xy + uv_high * cull.viewport.zw) * size + vec2<f32>(1.0);
    let extent = max(pixel_high - pixel_low, vec2<f32>(1.0));
    let level = min(u32(max(ceil(log2(max(extent.x, extent.y) * 0.5)), 0.0)), cull.pyramid.z - 1u);
    let level_size = vec2<i32>(textureDimensions(pyramid, level));
    let scale = f32(1u << level);
    let first = clamp(vec2<i32>(floor(max(pixel_low, vec2<f32>(0.0)) / scale)), vec2<i32>(0), level_size - vec2<i32>(1));
    let last = clamp(vec2<i32>(floor(max(pixel_high, vec2<f32>(0.0)) / scale)), vec2<i32>(0), level_size - vec2<i32>(1));
    var farthest = 1.0;
    for (var y = first.y; y <= last.y; y += 1) {
        for (var x = first.x; x <= last.x; x += 1) {
            farthest = min(farthest, textureLoad(pyramid, vec2<i32>(x, y), i32(level)).r);
        }
    }
    return nearest < farthest;
}

fn append(instance: u32, group: u32, phase: u32) {
    let slot = atomicAdd(&counters[phase * cull.counts.y + group], 1u);
    let range = cull.groups[group].range;
    if slot >= range.y {
        return;
    }
    output[phase * cull.counts.x + range.x + slot] = source[instance];
}

@compute @workgroup_size(64)
fn cull_early(@builtin(global_invocation_id) id: vec3<u32>) {
    let instance = id.x + id.y * 65535u * 64u;
    if instance >= cull.counts.x {
        return;
    }
    let sphere = bounds[instance];
    if visible[instance] != 0u && in_view(sphere) {
        append(instance, group_of(instance), 0u);
    }
}

@compute @workgroup_size(64)
fn cull_late(@builtin(global_invocation_id) id: vec3<u32>) {
    let instance = id.x + id.y * 65535u * 64u;
    if instance >= cull.counts.x {
        return;
    }
    let sphere = bounds[instance];
    if !in_view(sphere) {
        visible[instance] = 0u;
        return;
    }
    let seen = !occluded(sphere);
    if seen && visible[instance] == 0u {
        append(instance, group_of(instance), 1u);
    }
    visible[instance] = select(0u, 1u, seen);
}

@compute @workgroup_size(64)
fn finalize(@builtin(global_invocation_id) id: vec3<u32>) {
    let draw = id.x;
    let phase = id.y;
    if draw >= cull.counts.z {
        return;
    }
    let entry = draws[draw];
    let count = min(atomicLoad(&counters[phase * cull.counts.y + entry.group]), cull.groups[entry.group].range.y);
    let instances = min(max(i32(count) - i32(entry.offset), 0), i32(entry.limit));
    let base = (phase * cull.counts.z + draw) * 5u;
    indirect[base] = entry.index_count;
    indirect[base + 1u] = u32(instances);
    indirect[base + 2u] = 0u;
    indirect[base + 3u] = 0u;
    indirect[base + 4u] = select(
        0u,
        phase * cull.counts.x + cull.groups[entry.group].range.x + entry.offset,
        cull.counts.w != 0u,
    );
}
