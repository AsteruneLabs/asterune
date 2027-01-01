const BINS: u32 = 64u;

struct ExposureUniforms {
    params: vec4<f32>,
    histogram: vec4<f32>,
    rect: vec4<f32>,
    style: vec4<f32>,
}


@group(0) @binding(0) var t_scene: texture_2d<f32>;
@group(0) @binding(1) var<uniform> settings: ExposureUniforms;
@group(0) @binding(2) var<storage, read_write> histogram: array<atomic<u32>, 64>;
@group(0) @binding(3) var<storage, read_write> result: vec4<f32>;

var<workgroup> local_histogram: array<atomic<u32>, 64>;

fn bin_of(luminance: f32) -> u32 {
    if luminance < 1e-5 {
        return 0u;
    }
    let normalized = clamp(
        (log2(luminance) - settings.histogram.x) / settings.histogram.y,
        0.0,
        1.0,
    );
    return u32(normalized * f32(BINS - 2u) + 1.0);
}

fn metering_weight(uv: vec2<f32>) -> u32 {
    let offset = (uv - 0.5) * vec2<f32>(1.6, 2.0);
    let falloff = 1.0 - smoothstep(0.2, 0.9, length(offset));
    return 1u + u32(round(3.0 * falloff));
}

@compute @workgroup_size(16, 16, 1)
fn compute_histogram(
    @builtin(global_invocation_id) global: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    if index < BINS {
        atomicStore(&local_histogram[index], 0u);
    }
    workgroupBarrier();
    let size = vec2<u32>(settings.rect.zw);
    let pixel = global.xy + vec2<u32>(settings.rect.xy);
    if global.x < size.x && global.y < size.y && all(pixel < textureDimensions(t_scene)) {
        let rgb = max(textureLoad(t_scene, vec2<i32>(pixel), 0).rgb, vec3<f32>(0.0));
        let luminance = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let uv = (vec2<f32>(global.xy) + 0.5) / vec2<f32>(size);
        atomicAdd(&local_histogram[bin_of(luminance)], metering_weight(uv));
    }
    workgroupBarrier();
    if index < BINS {
        atomicAdd(&histogram[index], atomicLoad(&local_histogram[index]));
    }
}

fn compensation(measured: f32) -> f32 {
    var curve_x = array<f32, 5>(-10.0, -6.0, -3.0, 0.0, 3.0);
    var curve_y = array<f32, 5>(-2.0, -1.25, -0.35, 0.0, 0.5);
    if measured <= curve_x[0] {
        return curve_y[0];
    }
    for (var index = 1; index < 5; index++) {
        if measured <= curve_x[index] {
            let t = (measured - curve_x[index - 1]) / (curve_x[index] - curve_x[index - 1]);
            return mix(curve_y[index - 1], curve_y[index], t);
        }
    }
    return curve_y[4];
}

const NIGHT_RAMP: vec2<f32> = vec2<f32>(-8.0, -5.0);

fn realistic_night(measured: f32) -> f32 {
    let night = 1.0 - smoothstep(NIGHT_RAMP.x, NIGHT_RAMP.y, measured);
    return night * (compensation(measured) - 1.0);
}

@compute @workgroup_size(1, 1, 1)
fn compute_average() {
    var counts: array<u32, 64>;
    var total = 0u;
    for (var index = 1u; index < BINS; index++) {
        counts[index] = atomicExchange(&histogram[index], 0u);
        total += counts[index];
    }
    atomicStore(&histogram[0], 0u);
    let low = f32(total) * settings.histogram.z;
    let high = f32(total) * (1.0 - settings.histogram.w);
    var seen = 0.0;
    var sum = 0.0;
    var weight = 0.0;
    for (var index = 1u; index < BINS; index++) {
        let count = f32(counts[index]);
        let kept = max(min(seen + count, high) - max(seen, low), 0.0);
        seen += count;
        let bin_log = settings.histogram.x
            + (f32(index) - 0.5) / f32(BINS - 2u) * settings.histogram.y;
        sum += kept * bin_log;
        weight += kept;
    }
    if weight <= 0.0 {
        result = vec4<f32>(0.0, 0.0, 0.0, result.w);
        return;
    }
    let measured = sum / weight;
    var wanted: f32;
    if settings.style.x > 0.5 {
        wanted = clamp(
            log2(0.18) - measured + realistic_night(measured),
            settings.params.x,
            settings.params.y,
        ) + 1.0;
    } else {
        wanted = clamp(
            log2(0.18) - measured + compensation(measured),
            settings.params.x,
            settings.params.y,
        );
    }
    let rate = 1.0 - exp(-max(settings.params.z, 0.0) * max(settings.params.w, 0.0));
    result = vec4<f32>(wanted, measured, 1.0, mix(result.w, wanted, clamp(rate, 0.0, 1.0)));
}


@group(0) @binding(4) var<storage, read> metered: vec4<f32>;

struct Out { @builtin(position) position: vec4<f32> }

@vertex fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    var positions = array<vec2<f32>, 3>(vec2(-1.0, -3.0), vec2(3.0, 1.0), vec2(-1.0, 1.0));
    return Out(vec4(positions[index], 0.0, 1.0));
}

@fragment fn fs_adapt(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(metered.w, 0.0, 0.0, 1.0);
}
