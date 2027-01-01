struct OceanParams {
    cascades: array<vec4<f32>, 3>,
    spectrum: vec4<f32>,
    wind: vec4<f32>,
    time: vec4<f32>,
    foam: vec4<f32>,
    spread: vec4<f32>,
}

const N: u32 = 256u;
const HALF_N: u32 = 128u;
const LOG_N: u32 = 8u;
const TAU: f32 = 6.2831853;
const PM_BETA: f32 = 1.25;
const CAPILLARY_LENGTH: f32 = 0.007;

@group(0) @binding(0) var<uniform> params: OceanParams;
@group(0) @binding(1) var<storage, read_write> rows: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> foam_state: array<f32>;
@group(0) @binding(3) var ocean_out: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(4) var<storage, read_write> initial: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> frequencies: array<f32>;

var<workgroup> line: array<vec4<f32>, 512>;

fn cmul(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}

fn times_i(a: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(-a.y, a.x);
}

fn hash(value: u32) -> u32 {
    var h = value * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    return (h >> 22u) ^ h;
}

fn gaussian_pair(bin: vec2<i32>, cascade: u32) -> vec2<f32> {
    let seed = hash(bitcast<u32>(bin.x) ^ hash(bitcast<u32>(bin.y) ^ hash(cascade + 0x51ed27u)));
    let a = hash(seed);
    let b = hash(seed ^ 0x9e3779b9u);
    let u1 = max(f32(a >> 8u) * (1.0 / 16777216.0), 1.0e-7);
    let u2 = f32(b >> 8u) * (1.0 / 16777216.0);
    let r = sqrt(-2.0 * log(u1));
    return r * vec2<f32>(cos(TAU * u2), sin(TAU * u2));
}

fn pierson_moskowitz(k: f32, peak: f32, scale: f32) -> f32 {
    let ratio = peak / k;
    let r2 = ratio * ratio;
    return scale * exp(-PM_BETA * r2 * r2) / (k * k * k * k);
}

fn bin_amplitude(k: vec2<f32>, cascade: u32) -> f32 {
    let band = params.cascades[cascade];
    let k_len = length(k);
    if k_len < max(band.y, 1.0e-5) || k_len >= band.z {
        return 0.0;
    }
    let along = dot(k / k_len, params.wind.xy);
    let lobe = max(0.5 + 0.5 * along, 1.0e-6);
    let swell = pierson_moskowitz(k_len, params.spectrum.x, params.spectrum.y)
        * params.spread.x * pow(lobe, params.wind.z);
    let chop = pierson_moskowitz(k_len, params.spectrum.z, params.spectrum.w)
        * params.spread.y * pow(lobe, params.wind.w);
    let damping = exp(-k_len * k_len * CAPILLARY_LENGTH * CAPILLARY_LENGTH);
    let dk = TAU / band.x;
    return sqrt(max((swell + chop) * damping, 0.0) * 0.25) * dk;
}

fn angular_frequency(k_len: f32) -> f32 {
    let w = sqrt(params.time.z * k_len);
    let w0 = TAU / params.time.y;
    return floor(w / w0) * w0;
}

struct Fields {
    a: vec4<f32>,
    b: vec4<f32>,
}

fn bin_index(texel: vec2<u32>, cascade: u32) -> u32 {
    return (cascade * N + texel.y) * N + texel.x;
}

@compute @workgroup_size(8, 8, 1)
fn cs_spectrum(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = id.xy;
    let cascade = id.z;
    let bin = vec2<i32>(texel) - vec2<i32>(i32(HALF_N));
    let k = vec2<f32>(bin) * (TAU / params.cascades[cascade].x);
    let k_len = length(k);
    let amplitude = bin_amplitude(k, cascade);
    let mirrored = bin_amplitude(-k, cascade);
    var still = vec4<f32>(0.0);
    if k_len >= 1.0e-6 && (amplitude > 0.0 || mirrored > 0.0) {
        let h0 = gaussian_pair(bin, cascade) * amplitude;
        let h0_mirror = gaussian_pair(-bin, cascade) * mirrored;
        still = vec4<f32>(h0, h0_mirror.x, -h0_mirror.y);
    }
    let index = bin_index(texel, cascade);
    initial[index] = still;
    frequencies[index] = angular_frequency(k_len);
}

fn spectrum_fields(texel: vec2<u32>, cascade: u32) -> Fields {
    var out: Fields;
    out.a = vec4<f32>(0.0);
    out.b = vec4<f32>(0.0);
    let index = bin_index(texel, cascade);
    let still = initial[index];
    if all(still == vec4<f32>(0.0)) {
        return out;
    }
    let bin = vec2<i32>(texel) - vec2<i32>(i32(HALF_N));
    let k = vec2<f32>(bin) * (TAU / params.cascades[cascade].x);
    let phase = frequencies[index] * params.time.x;
    let turn = vec2<f32>(cos(phase), -sin(phase));
    let h = cmul(still.xy, turn) + cmul(still.zw, vec2<f32>(turn.x, -turn.y));
    let inv = inverseSqrt(dot(k, k));
    let ih = times_i(h);
    let dx = -ih * (k.x * inv);
    let dz = -ih * (k.y * inv);
    let dxz = h * (k.x * k.y * inv);
    let sx = ih * k.x;
    let sz = ih * k.y;
    let dxx = h * (k.x * k.x * inv);
    let dzz = h * (k.y * k.y * inv);
    out.a = vec4<f32>(dx + times_i(dz), h + times_i(dxz));
    out.b = vec4<f32>(sx + times_i(sz), dxx + times_i(dzz));
    return out;
}

fn bit_reverse(index: u32) -> u32 {
    return reverseBits(index) >> (32u - LOG_N);
}

fn transform_line(t: u32) {
    for (var stage = 0u; stage < LOG_N; stage++) {
        workgroupBarrier();
        let half = 1u << stage;
        let j = t & (half - 1u);
        let a = ((t >> stage) << (stage + 1u)) + j;
        let b = a + half;
        let angle = TAU * f32(j) / f32(half << 1u);
        let w = vec2<f32>(cos(angle), sin(angle));
        let a0 = line[2u * a];
        let a1 = line[2u * a + 1u];
        let b0 = line[2u * b];
        let b1 = line[2u * b + 1u];
        let t0 = vec4<f32>(cmul(w, b0.xy), cmul(w, b0.zw));
        let t1 = vec4<f32>(cmul(w, b1.xy), cmul(w, b1.zw));
        line[2u * a] = a0 + t0;
        line[2u * a + 1u] = a1 + t1;
        line[2u * b] = a0 - t0;
        line[2u * b + 1u] = a1 - t1;
    }
    workgroupBarrier();
}

fn row_index(cascade: u32, z: u32, x: u32) -> u32 {
    return ((cascade * N + z) * N + x) * 2u;
}

@compute @workgroup_size(128)
fn cs_rows(
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
) {
    let row = group.x;
    let cascade = group.y;
    let t = local.x;
    for (var e = 0u; e < 2u; e++) {
        let x = t + e * HALF_N;
        let fields = spectrum_fields(vec2<u32>(x, row), cascade);
        let slot = bit_reverse(x);
        line[2u * slot] = fields.a;
        line[2u * slot + 1u] = fields.b;
    }
    transform_line(t);
    for (var e = 0u; e < 2u; e++) {
        let x = t + e * HALF_N;
        let index = row_index(cascade, row, x);
        rows[index] = line[2u * x];
        rows[index + 1u] = line[2u * x + 1u];
    }
}

@compute @workgroup_size(128)
fn cs_columns(
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
) {
    let column = group.x;
    let cascade = group.y;
    let t = local.x;
    for (var e = 0u; e < 2u; e++) {
        let z = t + e * HALF_N;
        let index = row_index(cascade, z, column);
        let slot = bit_reverse(z);
        line[2u * slot] = rows[index];
        line[2u * slot + 1u] = rows[index + 1u];
    }
    transform_line(t);
    let chop = params.cascades[cascade].w;
    for (var e = 0u; e < 2u; e++) {
        let z = t + e * HALF_N;
        let sign = select(1.0, -1.0, ((column + z) & 1u) == 1u);
        let a = line[2u * z] * sign;
        let b = line[2u * z + 1u] * sign;
        let jxx = 1.0 + chop * b.z;
        let jzz = 1.0 + chop * b.w;
        let jxz = chop * a.w;
        let jacobian = jxx * jzz - jxz * jxz;
        let fresh = clamp((params.foam.x - jacobian) * params.foam.y, 0.0, 1.0);
        let cell = (cascade * N + z) * N + column;
        let foam = max(foam_state[cell] * params.foam.z, fresh);
        foam_state[cell] = foam;
        let texel = vec2<u32>(column, z);
        textureStore(ocean_out, texel, cascade, vec4<f32>(a.x * chop, a.z, a.y * chop, foam));
        textureStore(ocean_out, texel, cascade + 3u, vec4<f32>(b.x, b.y, chop * b.z, chop * b.w));
    }
}
