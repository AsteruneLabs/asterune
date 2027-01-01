struct StillFrame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    viewport: vec4<f32>,
    pyramid: vec4<u32>,
    counts: vec4<u32>,
}

struct Item {
    low: vec3<f32>,
    group: u32,
    high: vec3<f32>,
    indices: u32,
    first_index: u32,
    base_vertex: u32,
    radius: f32,
    row: u32,
}

struct Instance {
    model: mat4x4<f32>,
    base_color: vec4<f32>,
    part_params: vec4<f32>,
    part_meta: vec4<u32>,
}

struct Draw {
    indices: u32,
    instances: u32,
    first_index: u32,
    base_vertex: u32,
    first_instance: u32,
}

@group(0) @binding(0) var<uniform> frame: StillFrame;
@group(0) @binding(1) var<storage, read> items: array<Item>;
@group(0) @binding(2) var<storage, read> models: array<Instance>;
@group(0) @binding(3) var<storage, read_write> found: array<u32>;
@group(0) @binding(4) var<storage, read_write> draws: array<Draw>;
@group(0) @binding(5) var<storage, read_write> counts: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read> group_first: array<u32>;
@group(1) @binding(8) var pyramid: texture_2d<f32>;

const EARLY: u32 = 0u;
const LATE: u32 = 1u;
const VISIBLE: u32 = 2u;

const SPAN: f32 = 4.0;

const NEARER: f32 = 1.001;

const SEEN: u32 = 1u;
const FOUND_EARLY: u32 = 2u;
const FOUND_LATE: u32 = 4u;

fn continues(index: u32) -> bool {
    return index + 1u < frame.counts.x
        && items[index + 1u].indices != 0u
        && items[index + 1u].row == items[index].row
        && items[index + 1u].first_index == items[index].first_index + items[index].indices;
}

fn append(index: u32, what: u32, list: u32) {
    let source = items[index];
    if source.indices == 0u || (found[index] & what) == 0u
        || (index > 0u && (found[index - 1u] & what) != 0u && items[index - 1u].indices != 0u && continues(index - 1u)) {
        return;
    }
    var indices = source.indices;
    var last = index;
    while continues(last) && (found[last + 1u] & what) != 0u {
        last += 1u;
        indices += items[last].indices;
    }
    let at = atomicAdd(&counts[list * frame.counts.y + source.group], 1u);
    draws[list * frame.counts.z + group_first[source.group] + at] =
        Draw(indices, 1u, source.first_index, source.base_vertex, source.row);
}

struct Placed {
    in_view: bool,
    crossing: bool,
    low: vec2<f32>,
    high: vec2<f32>,
    nearest: f32,
}

fn place(index: u32) -> Placed {
    let source = items[index];
    let model = models[source.row].model;
    var placed: Placed;
    let middle = (source.low + source.high) * 0.5;
    let scale = max(length(model[0].xyz), max(length(model[1].xyz), length(model[2].xyz)));
    let world = (model * vec4<f32>(middle, 1.0)).xyz;
    if distance(world, frame.eye.xyz) - source.radius * scale > frame.eye.w {
        return placed;
    }
    let to_clip = frame.view_proj * model;
    let reach = (source.high - source.low) * 0.5;
    let center = to_clip * vec4<f32>(middle, 1.0);
    let x = to_clip[0] * reach.x;
    let y = to_clip[1] * reach.y;
    let z = to_clip[2] * reach.z;
    placed.low = vec2<f32>(1e9);
    placed.high = vec2<f32>(-1e9);
    var outside = 63u;
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let clip = center
            + select(-x, x, (corner & 1u) != 0u)
            + select(-y, y, (corner & 2u) != 0u)
            + select(-z, z, (corner & 4u) != 0u);
        let side = clip.w * 1.01;
        outside &= select(0u, 1u, clip.x < -side)
            | select(0u, 2u, clip.x > side)
            | select(0u, 4u, clip.y < -side)
            | select(0u, 8u, clip.y > side)
            | select(0u, 16u, clip.z < 0.0)
            | select(0u, 32u, clip.z > clip.w);
        if clip.w <= 1e-4 {
            placed.crossing = true;
        } else {
            let ndc = clip.xyz / clip.w;
            placed.low = min(placed.low, ndc.xy);
            placed.high = max(placed.high, ndc.xy);
            placed.nearest = max(placed.nearest, ndc.z);
        }
    }
    placed.in_view = outside == 0u;
    return placed;
}

fn occluded(placed: Placed) -> bool {
    let nearest = placed.nearest * NEARER;
    if placed.crossing || nearest >= 1.0 {
        return false;
    }
    let size = vec2<f32>(frame.pyramid.xy);
    let uv_low = clamp(
        vec2<f32>(placed.low.x * 0.5 + 0.5, 0.5 - placed.high.y * 0.5),
        vec2<f32>(0.0),
        vec2<f32>(1.0),
    );
    let uv_high = clamp(
        vec2<f32>(placed.high.x * 0.5 + 0.5, 0.5 - placed.low.y * 0.5),
        vec2<f32>(0.0),
        vec2<f32>(1.0),
    );
    let margin = vec2<f32>(1.5);
    let pixel_low = max((frame.viewport.xy + uv_low * frame.viewport.zw) * size - margin, vec2<f32>(0.0));
    let pixel_high = (frame.viewport.xy + uv_high * frame.viewport.zw) * size + margin;
    let extent = pixel_high - pixel_low;
    let level = min(
        u32(max(ceil(log2(max(extent.x, extent.y) / SPAN)), 0.0)),
        frame.pyramid.z - 1u,
    );
    let last_texel = vec2<i32>(textureDimensions(pyramid, level)) - vec2<i32>(1);
    let texel = f32(1u << level);
    let first = min(vec2<i32>(pixel_low / texel), last_texel);
    let last = min(vec2<i32>(pixel_high / texel), last_texel);
    for (var y = first.y; y <= last.y; y += 1) {
        for (var x = first.x; x <= last.x; x += 1) {
            if nearest >= textureLoad(pyramid, vec2<i32>(x, y), i32(level)).r {
                return false;
            }
        }
    }
    return true;
}

@compute @workgroup_size(64)
fn cull_early(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if index >= frame.counts.x {
        return;
    }
    let before = found[index] & SEEN;
    if before != 0u && items[index].indices != 0u && place(index).in_view {
        found[index] = SEEN | FOUND_EARLY;
    } else {
        found[index] = before;
    }
}

@compute @workgroup_size(64)
fn list_early(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < frame.counts.x {
        append(id.x, FOUND_EARLY, EARLY);
    }
}

@compute @workgroup_size(64)
fn cull_late(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if index >= frame.counts.x {
        return;
    }
    let before = (found[index] & SEEN) != 0u;
    var now = false;
    if items[index].indices != 0u {
        let placed = place(index);
        now = placed.in_view && !occluded(placed);
    }
    found[index] = select(0u, select(SEEN | FOUND_LATE, SEEN, before), now);
}

@compute @workgroup_size(64)
fn list_late(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < frame.counts.x {
        append(id.x, FOUND_LATE, LATE);
        append(id.x, SEEN, VISIBLE);
    }
}
