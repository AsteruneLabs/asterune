const GRID_W: u32 = 128u;
const GRID_H: u32 = 72u;
const BINS: u32 = 24u;
const LOG_MIN: f32 = -12.0;
const LOG_RANGE: f32 = 18.0;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const FIXED: f32 = 262144.0;

struct LocalExposureUniforms {
    shape: vec4<f32>,
    flags: vec4<f32>,
}

@group(0) @binding(0) var t_scene: texture_2d<f32>;
@group(0) @binding(1) var t_adapted: texture_2d<f32>;
@group(0) @binding(2) var<uniform> le: LocalExposureUniforms;
@group(0) @binding(3) var<storage, read_write> grid_a: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> grid_b: array<vec2<f32>>;
@group(0) @binding(5) var grid_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(6) var<storage, read_write> means_a: array<vec2<f32>>;
@group(0) @binding(7) var<storage, read_write> means_b: array<vec2<f32>>;
@group(0) @binding(8) var blurred_out: texture_storage_2d<rgba16float, write>;

fn cell_index(cell: vec2<u32>) -> u32 {
    return cell.y * GRID_W + cell.x;
}

fn used() -> vec2<u32> {
    return vec2<u32>(le.shape.yz);
}

const SUB_HISTOGRAMS: u32 = 8u;
var<workgroup> bin_sum: array<atomic<u32>, BINS * SUB_HISTOGRAMS>;
var<workgroup> bin_share: array<atomic<u32>, BINS * SUB_HISTOGRAMS>;

@compute @workgroup_size(16, 16, 1)
fn build(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    if index < BINS * SUB_HISTOGRAMS {
        atomicStore(&bin_sum[index], 0u);
        atomicStore(&bin_share[index], 0u);
    }
    workgroupBarrier();
    let cell = group.xy;
    let cell_size = u32(le.shape.x);
    let size = textureDimensions(t_scene);
    var exposure = le.shape.w;
    if le.flags.x > 0.5 {
        exposure *= exp2(textureLoad(t_adapted, vec2<i32>(0), 0).r);
    }
    let stride = select(1u, 2u, cell_size >= 32u);
    let span = (cell_size + (16u * stride - 1u)) / (16u * stride);
    let low = cell * cell_size;
    let high = min(low + vec2<u32>(cell_size), size);
    let samples = (cell_size / stride) * (cell_size / stride);
    let weight = FIXED / f32(max(samples, 1u));
    let inv_log_range_bins = f32(BINS) / LOG_RANGE;
    let sub_base = (index & (SUB_HISTOGRAMS - 1u)) * BINS;
    for (var y = 0u; y < span; y += 1u) {
        let py = low.y + (local.y + y * 16u) * stride;
        if py >= high.y {
            continue;
        }
        for (var x = 0u; x < span; x += 1u) {
            let px = low.x + (local.x + x * 16u) * stride;
            if px >= high.x {
                continue;
            }
            let luminance = dot(max(textureLoad(t_scene, vec2<u32>(px, py), 0).rgb, vec3<f32>(0.0)), LUMA) * exposure;
            let relative = clamp(log2(max(luminance, 1e-8)) - LOG_MIN, 0.0, LOG_RANGE);
            let position = clamp(relative * inv_log_range_bins - 0.5, 0.0, f32(BINS - 1u));
            let first = u32(floor(position));
            let second = min(first + 1u, BINS - 1u);
            let t = position - f32(first);
            let w0 = (1.0 - t) * weight;
            let w1 = t * weight;
            atomicAdd(&bin_share[sub_base + first], u32(w0 + 0.5));
            atomicAdd(&bin_sum[sub_base + first], u32(w0 * relative + 0.5));
            atomicAdd(&bin_share[sub_base + second], u32(w1 + 0.5));
            atomicAdd(&bin_sum[sub_base + second], u32(w1 * relative + 0.5));
        }
    }
    workgroupBarrier();
    if index < BINS {
        var total_sum = 0u;
        var total_share = 0u;
        for (var s = 0u; s < SUB_HISTOGRAMS; s += 1u) {
            let slot = s * BINS + index;
            total_sum += atomicLoad(&bin_sum[slot]);
            total_share += atomicLoad(&bin_share[slot]);
        }
        let sum = f32(total_sum) / FIXED;
        let share = f32(total_share) / FIXED;
        grid_a[cell_index(cell) * BINS + index] = vec2<f32>(sum, share);
    }
}

const TAPS: array<f32, 5> = array<f32, 5>(0.0625, 0.25, 0.375, 0.25, 0.0625);

@compute @workgroup_size(BINS, 1, 1)
fn blur_x(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) bin: u32) {
    let cell = group.xy;
    if any(cell >= used()) {
        return;
    }
    var total = vec2<f32>(0.0);
    for (var tap = 0; tap < 5; tap += 1) {
        let x = i32(cell.x) + tap - 2;
        if x < 0 || x >= i32(used().x) {
            continue;
        }
        total += grid_a[cell_index(vec2<u32>(u32(x), cell.y)) * BINS + bin] * TAPS[tap];
    }
    grid_b[cell_index(cell) * BINS + bin] = total;
}

@compute @workgroup_size(BINS, 1, 1)
fn blur_y(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) bin: u32) {
    let cell = group.xy;
    if any(cell >= used()) {
        return;
    }
    var total = vec2<f32>(0.0);
    for (var tap = 0; tap < 5; tap += 1) {
        let y = i32(cell.y) + tap - 2;
        if y < 0 || y >= i32(used().y) {
            continue;
        }
        total += grid_b[cell_index(vec2<u32>(cell.x, u32(y))) * BINS + bin] * TAPS[tap];
    }
    grid_a[cell_index(cell) * BINS + bin] = total;
}

var<workgroup> column: array<vec2<f32>, BINS>;

@compute @workgroup_size(BINS, 1, 1)
fn blur_z(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) bin: u32) {
    let cell = group.xy;
    if any(cell >= used()) {
        return;
    }
    let base = cell_index(cell) * BINS;
    var total = vec2<f32>(0.0);
    for (var tap = 0; tap < 5; tap += 1) {
        let z = i32(bin) + tap - 2;
        if z < 0 || z >= i32(BINS) {
            continue;
        }
        total += grid_a[base + u32(z)] * TAPS[tap];
    }
    textureStore(grid_out, vec3<u32>(cell, bin), vec4<f32>(total, 0.0, 0.0));
    column[bin] = grid_a[base + bin];
    workgroupBarrier();
    if bin == 0u {
        var sum = vec2<f32>(0.0);
        for (var i = 0u; i < BINS; i += 1u) {
            sum += column[i];
        }
        means_a[cell_index(cell)] = sum;
    }
}

fn gaussian(offset: i32) -> f32 {
    let sigma = max(le.flags.z, 0.5);
    let x = f32(offset) / sigma;
    return exp(-0.5 * x * x);
}

@compute @workgroup_size(8, 8, 1)
fn wide_x(@builtin(global_invocation_id) id: vec3<u32>) {
    let cell = id.xy;
    if any(cell >= used()) {
        return;
    }
    let radius = i32(le.flags.y);
    var total = vec2<f32>(0.0);
    for (var offset = -radius; offset <= radius; offset += 1) {
        let x = i32(cell.x) + offset;
        if x < 0 || x >= i32(used().x) {
            continue;
        }
        total += means_a[cell_index(vec2<u32>(u32(x), cell.y))] * gaussian(offset);
    }
    means_b[cell_index(cell)] = total;
}

@compute @workgroup_size(8, 8, 1)
fn wide_y(@builtin(global_invocation_id) id: vec3<u32>) {
    let cell = id.xy;
    if any(cell >= used()) {
        return;
    }
    let radius = i32(le.flags.y);
    var total = vec2<f32>(0.0);
    for (var offset = -radius; offset <= radius; offset += 1) {
        let y = i32(cell.y) + offset;
        if y < 0 || y >= i32(used().y) {
            continue;
        }
        total += means_b[cell_index(vec2<u32>(cell.x, u32(y)))] * gaussian(offset);
    }
    let mean = select(0.0, total.x / total.y, total.y > 1e-6) + LOG_MIN;
    textureStore(blurred_out, cell, vec4<f32>(mean, 0.0, 0.0, 0.0));
}
