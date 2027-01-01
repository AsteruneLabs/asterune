struct Params {
    tile: vec4<u32>,
    probe: vec4<f32>,
    sky: vec4<f32>,
    depth: vec4<f32>,
}

@group(0) @binding(0) var capture: texture_2d<f32>;
@group(0) @binding(1) var capture_depth: texture_depth_2d;
@group(0) @binding(2) var<storage, read> all_params: array<Params>;
@group(0) @binding(3) var irradiance_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var visibility_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var<storage, read_write> stats: array<vec4<f32>>;
@group(0) @binding(6) var environment: texture_cube<f32>;
@group(0) @binding(7) var environment_sampler: sampler;

const THREADS: u32 = 64u;
const PI: f32 = 3.14159265359;
const TILES_PER_ROW: u32 = 128u;
const IRRADIANCE_INTERIOR: u32 = 6u;
const VISIBILITY_INTERIOR: u32 = 8u;

const KIND_SURFACE: f32 = 0.0;
const KIND_SKY: f32 = 1.0;
const KIND_BACK: f32 = 2.0;

const LIGHT_GROUPS: u32 = 36u;
const DISTANCE_GROUPS: u32 = 64u;
const STATS_GROUP: u32 = 100u;

var<workgroup> sum_a: array<vec4<f32>, 64>;
var<workgroup> sum_b: array<vec4<f32>, 64>;
var<workgroup> sum_c: array<vec4<f32>, 64>;

fn face_direction(face: u32, s: f32, t: f32) -> vec3<f32> {
    switch face {
        case 0u: { return vec3<f32>(1.0, -t, -s); }
        case 1u: { return vec3<f32>(-1.0, -t, s); }
        case 2u: { return vec3<f32>(s, 1.0, t); }
        case 3u: { return vec3<f32>(s, -1.0, -t); }
        case 4u: { return vec3<f32>(s, -t, 1.0); }
        default: { return vec3<f32>(-s, -t, -1.0); }
    }
}

fn sign_not_zero(value: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), value >= vec2<f32>(0.0));
}

fn oct_decode(point: vec2<f32>) -> vec3<f32> {
    var direction = vec3<f32>(point.x, point.y, 1.0 - abs(point.x) - abs(point.y));
    if direction.z < 0.0 {
        let folded = (vec2<f32>(1.0) - abs(direction.yx)) * sign_not_zero(point);
        direction = vec3<f32>(folded, direction.z);
    }
    return normalize(direction);
}

fn border_source(x: u32, y: u32, interior: u32) -> vec2<u32> {
    let inside_x = x >= 1u && x <= interior;
    let inside_y = y >= 1u && y <= interior;
    if inside_x && inside_y {
        return vec2<u32>(x - 1u, y - 1u);
    }
    if inside_x {
        return vec2<u32>(interior - x, select(interior - 1u, 0u, y == 0u));
    }
    if inside_y {
        return vec2<u32>(select(interior - 1u, 0u, x == 0u), interior - y);
    }
    if x == 0u && y == 0u {
        return vec2<u32>(interior - 1u, interior - 1u);
    }
    if y == 0u {
        return vec2<u32>(0u, interior - 1u);
    }
    if x == 0u {
        return vec2<u32>(interior - 1u, 0u);
    }
    return vec2<u32>(0u, 0u);
}

fn linear_depth(params: Params, depth: f32) -> f32 {
    let near = params.depth.x;
    let far = params.depth.y;
    return near * far / (depth * (far - near) + near);
}

struct Seen {
    direction: vec3<f32>,
    solid_angle: f32,
    radiance: vec3<f32>,
    kind: f32,
    distance: f32,
    surface: f32,
}

fn seen(params: Params, row: u32, index: u32) -> Seen {
    let size = params.tile.w;
    let texel = 2.0 / f32(size);
    let max_distance = params.probe.w;
    let face = index / (size * size);
    let within = index % (size * size);
    let x = within % size;
    let y = within / size;
    let s = (f32(x) + 0.5) * texel - 1.0;
    let t = (f32(y) + 0.5) * texel - 1.0;
    let unnormalised = face_direction(face, s, t);
    let length_squared = dot(unnormalised, unnormalised);
    var out: Seen;
    out.solid_angle = texel * texel / (length_squared * sqrt(length_squared));
    out.direction = unnormalised * inverseSqrt(length_squared);
    let at = vec2<u32>(face * size + x, row * size + y);
    let colour = textureLoad(capture, at, 0);
    let depth = textureLoad(capture_depth, at, 0);
    out.kind = KIND_SURFACE;
    out.radiance = min(max(colour.rgb, vec3<f32>(0.0)), vec3<f32>(64.0));
    out.distance = max_distance;
    out.surface = 1e9;
    if colour.a < 0.0 {
        out.kind = KIND_BACK;
        out.radiance = vec3<f32>(0.0);
        out.surface = linear_depth(params, depth) * sqrt(length_squared);
        out.distance = min(out.surface * params.depth.z, max_distance);
    } else if depth <= 0.0 {
        out.kind = KIND_SKY;
        out.radiance = params.sky.rgb
            + textureSampleLevel(environment, environment_sampler, out.direction, 0.0).rgb * params.sky.w;
    } else {
        out.surface = linear_depth(params, depth) * sqrt(length_squared);
        out.distance = min(out.surface, max_distance);
    }
    return out;
}

fn reduce_sums(thread: u32) {
    for (var stride = 32u; stride > 0u; stride >>= 1u) {
        workgroupBarrier();
        if thread < stride {
            sum_a[thread] += sum_a[thread + stride];
            sum_b[thread] += sum_b[thread + stride];
            sum_c[thread] += sum_c[thread + stride];
        }
    }
    workgroupBarrier();
}

fn nearer(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return select(a, b, b.w < a.w);
}

@compute @workgroup_size(64, 1, 1)
fn integrate(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) thread: u32,
) {
    let row = group.y;
    let params = all_params[row];
    let size = params.tile.w;
    let total = 6u * size * size;
    let sky_apart = (params.tile.z & 1u) != 0u;
    let slot = params.tile.x;
    let tile_at = vec2<u32>(slot % TILES_PER_ROW, slot / TILES_PER_ROW);
    let output = group.x;

    if output < LIGHT_GROUPS {
        let interior = vec2<u32>(output % IRRADIANCE_INTERIOR, output / IRRADIANCE_INTERIOR);
        let point = (vec2<f32>(interior) + vec2<f32>(0.5)) / f32(IRRADIANCE_INTERIOR) * 2.0
            - vec2<f32>(1.0);
        let normal = oct_decode(point);
        var light = vec4<f32>(0.0);
        for (var index = thread; index < total; index += THREADS) {
            let texel = seen(params, row, index);
            let cosine = max(dot(texel.direction, normal), 0.0) * texel.solid_angle;
            if texel.kind == KIND_SKY && sky_apart {
                light.w += cosine;
            } else if texel.kind != KIND_BACK {
                light += vec4<f32>(texel.radiance * cosine, 0.0);
            }
        }
        sum_a[thread] = light;
        sum_b[thread] = vec4<f32>(0.0);
        sum_c[thread] = vec4<f32>(0.0);
        reduce_sums(thread);
        let tile = IRRADIANCE_INTERIOR + 2u;
        let at = vec2<u32>(thread % tile, thread / tile);
        if all(border_source(at.x, at.y, IRRADIANCE_INTERIOR) == interior) {
            textureStore(irradiance_out, tile_at * tile + at, sum_a[0] / PI);
        }
        return;
    }

    if output < LIGHT_GROUPS + DISTANCE_GROUPS {
        let which = output - LIGHT_GROUPS;
        let interior = vec2<u32>(which % VISIBILITY_INTERIOR, which / VISIBILITY_INTERIOR);
        let point = (vec2<f32>(interior) + vec2<f32>(0.5)) / f32(VISIBILITY_INTERIOR) * 2.0
            - vec2<f32>(1.0);
        let axis = oct_decode(point);
        var moments = vec4<f32>(0.0);
        for (var index = thread; index < total; index += THREADS) {
            let texel = seen(params, row, index);
            let weight = pow(max(dot(texel.direction, axis), 0.0), params.depth.w);
            moments += vec4<f32>(texel.distance, texel.distance * texel.distance, 1.0, 0.0) * weight;
        }
        sum_a[thread] = moments;
        sum_b[thread] = vec4<f32>(0.0);
        sum_c[thread] = vec4<f32>(0.0);
        reduce_sums(thread);
        let mean = sum_a[0].xy / max(sum_a[0].z, 1e-6);
        let tile = VISIBILITY_INTERIOR + 2u;
        for (var texel = thread; texel < tile * tile; texel += THREADS) {
            let at = vec2<u32>(texel % tile, texel / tile);
            if all(border_source(at.x, at.y, VISIBILITY_INTERIOR) == interior) {
                textureStore(visibility_out, tile_at * tile + at, vec4<f32>(mean, 0.0, 0.0));
            }
        }
        return;
    }

    var backs = 0.0;
    var back = vec4<f32>(0.0, 0.0, 0.0, 1e9);
    var front = vec4<f32>(0.0, 0.0, 0.0, 1e9);
    for (var index = thread; index < total; index += THREADS) {
        let texel = seen(params, row, index);
        if texel.kind == KIND_BACK {
            backs += 1.0;
            back = nearer(back, vec4<f32>(texel.direction, texel.surface));
        } else if texel.kind == KIND_SURFACE {
            front = nearer(front, vec4<f32>(texel.direction, texel.surface));
        }
    }
    sum_a[thread] = vec4<f32>(backs, 0.0, 0.0, 0.0);
    sum_b[thread] = back;
    sum_c[thread] = front;
    for (var stride = 32u; stride > 0u; stride >>= 1u) {
        workgroupBarrier();
        if thread < stride {
            sum_a[thread] += sum_a[thread + stride];
            sum_b[thread] = nearer(sum_b[thread], sum_b[thread + stride]);
            sum_c[thread] = nearer(sum_c[thread], sum_c[thread + stride]);
        }
    }
    workgroupBarrier();
    if thread == 0u {
        let base = params.tile.y * 3u;
        stats[base] = vec4<f32>(sum_a[0].x / f32(total), sum_b[0].w, sum_c[0].w, 0.0);
        stats[base + 1u] = vec4<f32>(sum_b[0].xyz, 0.0);
        stats[base + 2u] = vec4<f32>(sum_c[0].xyz, 0.0);
    }
}
