struct GiCascade {
    origin: vec4<f32>,
    probe_base: vec4<i32>,
    focus: vec4<f32>,
}

struct GiUniforms {
    cascades: array<GiCascade, 8>,
    shape: vec4<u32>,
    probes: vec4<u32>,
    frame: vec4<u32>,
    params: vec4<f32>,
    periods: array<vec4<u32>, 2>,
    tune: vec4<f32>,
}

const GI_FACES: u32 = 6u;
const GI_TILES_PER_ROW: u32 = 256u;
const GI_TILE: f32 = 8.0;
const GI_INTERIOR: f32 = 6.0;
const GI_VIS_TILE: f32 = 10.0;
const GI_VIS_INTERIOR: f32 = 8.0;
const GI_OCCUPIED: u32 = 0x40000000u;
const GI_NO_SLOT: u32 = 0xffffffu;
const GI_SLOT_WORDS: u32 = 10u;
const GI_PI: f32 = 3.14159265;
const GI_SDF_RANGE: f32 = 16.0;

@group(0) @binding(66) var<uniform> gi: GiUniforms;

fn gi_on() -> bool {
    return (gi.frame.w & 1u) != 0u;
}

fn gi_res() -> u32 {
    return gi.shape.x;
}

fn gi_cascade_count() -> u32 {
    return gi.shape.y;
}

fn gi_voxel_size(c: u32) -> f32 {
    return gi.cascades[c].origin.w;
}

fn gi_probe_spacing(c: u32) -> f32 {
    return gi.cascades[c].origin.w * f32(gi.shape.z);
}

fn gi_visibility_slack(c: u32, variance: f32) -> f32 {
    let voxel = gi_voxel_size(c);
    return 0.5 * voxel * clamp(1.5 - sqrt(variance) / voxel, 0.0, 1.0);
}

fn gi_period(c: u32) -> u32 {
    return max(gi.periods[c / 4u][c % 4u], 1u);
}

fn gi_local(c: u32, p: vec3<f32>) -> vec3<f32> {
    return (p - gi.cascades[c].origin.xyz) / gi.cascades[c].origin.w;
}

fn gi_inside(c: u32, p: vec3<f32>, margin: f32) -> bool {
    let local = gi_local(c, p);
    let n = f32(gi_res());
    return all(local >= vec3<f32>(margin)) && all(local <= vec3<f32>(n - margin));
}

fn gi_voxel_index(c: u32, voxel: vec3<u32>) -> u32 {
    let n = gi_res();
    return ((c * n + voxel.z) * n + voxel.y) * n + voxel.x;
}

fn gi_slot_base(c: u32, slot: u32) -> u32 {
    return (c * gi.frame.y + slot) * GI_SLOT_WORDS;
}

fn gi_pack_rgb9e5(color: vec3<f32>) -> u32 {
    let clamped = clamp(color, vec3<f32>(0.0), vec3<f32>(65408.0));
    let largest = max(max(clamped.r, clamped.g), clamped.b);
    if largest < 1e-7 {
        return 0u;
    }
    var exponent = max(-16, i32(floor(log2(largest)))) + 16;
    var scale = exp2(f32(exponent - 15 - 9));
    if u32(floor(largest / scale + 0.5)) == 512u {
        exponent += 1;
        scale *= 2.0;
    }
    let mantissa = vec3<u32>(floor(clamped / scale + vec3<f32>(0.5)));
    return min(mantissa.r, 511u) | (min(mantissa.g, 511u) << 9u) | (min(mantissa.b, 511u) << 18u)
        | (u32(clamp(exponent, 0, 31)) << 27u);
}

fn gi_unpack_rgb9e5(packed: u32) -> vec3<f32> {
    let exponent = i32(packed >> 27u) - 15 - 9;
    let scale = exp2(f32(exponent));
    return vec3<f32>(
        f32(packed & 511u),
        f32((packed >> 9u) & 511u),
        f32((packed >> 18u) & 511u),
    ) * scale;
}

fn gi_unpack_albedo(word: u32) -> vec3<f32> {
    let root = vec3<f32>(f32(word & 255u), f32((word >> 8u) & 255u), f32((word >> 16u) & 255u)) / 255.0;
    return root * root;
}

fn gi_word_slot(word: u32) -> u32 {
    return word & GI_NO_SLOT;
}

fn gi_faces(word: u32) -> u32 {
    return (word >> 24u) & 63u;
}

fn gi_face_normal(face: u32) -> vec3<f32> {
    let axis = face / 2u;
    let sign = select(1.0, -1.0, (face & 1u) == 1u);
    var normal = vec3<f32>(0.0);
    normal[axis] = sign;
    return normal;
}

fn gi_probe_count() -> u32 {

    return gi.probes.w;
}

fn gi_wrap(value: i32, size: i32) -> i32 {
    let rest = value % size;
    return select(rest, rest + size, rest < 0);
}

fn gi_probe_slot(c: u32, k: vec3<i32>) -> u32 {
    let size = vec3<i32>(gi.probes.xyz);
    let wrapped = vec3<u32>(vec3<i32>(gi_wrap(k.x, size.x), gi_wrap(k.y, size.y), gi_wrap(k.z, size.z)));
    return c * gi_probe_count() + (wrapped.z * gi.probes.y + wrapped.y) * gi.probes.x + wrapped.x;
}

fn gi_slot_probe(c: u32, local: u32) -> vec3<i32> {
    let size = vec3<i32>(gi.probes.xyz);
    let s = vec3<i32>(
        i32(local % gi.probes.x),
        i32((local / gi.probes.x) % gi.probes.y),
        i32(local / (gi.probes.x * gi.probes.y)),
    );
    let base = gi.cascades[c].probe_base.xyz;
    return base + vec3<i32>(gi_wrap(s.x - base.x, size.x), gi_wrap(s.y - base.y, size.y), gi_wrap(s.z - base.z, size.z));
}

fn gi_probe_sh_slot(slot: u32) -> u32 {
    return gi.probes.w * gi.shape.y + slot;
}

fn gi_rain_column(c: u32, column: vec2<u32>) -> u32 {
    let n = gi_res();
    return 2u * gi.probes.w * gi.shape.y + (c * n + column.y) * n + column.x;
}

fn gi_probe_position(c: u32, k: vec3<i32>) -> vec3<f32> {
    return (vec3<f32>(k) + vec3<f32>(0.5)) * gi_probe_spacing(c);
}

fn gi_sign_not_zero(value: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), value >= vec2<f32>(0.0));
}

fn gi_oct_encode(direction: vec3<f32>) -> vec2<f32> {
    let length_l1 = abs(direction.x) + abs(direction.y) + abs(direction.z);
    var point = direction.xy / max(length_l1, 1e-6);
    if direction.z < 0.0 {
        point = (vec2<f32>(1.0) - abs(point.yx)) * gi_sign_not_zero(point);
    }
    return point;
}

fn gi_oct_decode(encoded: vec2<f32>) -> vec3<f32> {
    var direction = vec3<f32>(encoded, 1.0 - abs(encoded.x) - abs(encoded.y));
    if direction.z < 0.0 {
        direction = vec3<f32>((vec2<f32>(1.0) - abs(direction.yx)) * gi_sign_not_zero(direction.xy), direction.z);
    }
    return normalize(direction);
}

fn gi_tile_origin(slot: u32) -> vec2<f32> {
    return vec2<f32>(f32(slot % GI_TILES_PER_ROW), f32(slot / GI_TILES_PER_ROW)) * GI_TILE;
}

fn gi_vis_tile_origin(slot: u32) -> vec2<f32> {
    return vec2<f32>(f32(slot % GI_TILES_PER_ROW), f32(slot / GI_TILES_PER_ROW)) * GI_VIS_TILE;
}

const GI_PHASES: u32 = 4u;

fn gi_ray_direction(index: u32, count: u32, entry: u32) -> vec3<f32> {
    let probe = entry / GI_PHASES;
    let i = index * GI_PHASES + entry % GI_PHASES;
    let z = 1.0 - 2.0 * (f32(i) + 0.5) / f32(count * GI_PHASES);
    let r = sqrt(max(1.0 - z * z, 0.0));
    let turn = f32(probe * 2654435769u) * (6.2831853 / 4294967296.0);
    let phi = 2.39996323 * f32(i) + turn;
    return vec3<f32>(r * cos(phi), r * sin(phi), z);
}
