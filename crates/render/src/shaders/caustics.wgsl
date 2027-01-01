struct CausticParams {
    grid: vec4<f32>,
    sun: vec4<f32>,
}

@group(0) @binding(0) var<uniform> caustic_params: CausticParams;
@group(0) @binding(1) var caustic_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<storage, read_write> caustic_photons: array<atomic<u32>>;

@group(0) @binding(3) var caustic_mip_in: texture_2d<f32>;
@group(0) @binding(4) var caustic_mip_out: texture_storage_2d<rgba16float, write>;

/// Depths across the tile. Must match `CAUSTIC_TILE` in lighting.wgsl.
const CAUSTIC_TILE: f32 = 4.0;
const PHOTON_UNIT: f32 = 64.0;
const WATER_IOR: f32 = 1.333;



fn caustic_phase(phase: f32) -> f32 {
    return phase - 6.2831855 * round(phase * 0.15915494);
}

fn caustic_ripple(p: vec2<f32>, t: f32, cycles: vec2<f32>, amplitude: f32, speed: f32) -> vec2<f32> {
    let k = cycles * (6.2831855 / CAUSTIC_TILE);
    return k * (amplitude * cos(caustic_phase(dot(k, p) - speed * t)));
}

fn caustic_surface_slope(p: vec2<f32>, t: f32) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    slope += caustic_ripple(p, t, vec2<f32>(5.0, 2.0), 0.0072, 6.9);
    slope += caustic_ripple(p, t, vec2<f32>(-3.0, 6.0), 0.0064, 7.1);
    slope += caustic_ripple(p, t, vec2<f32>(1.0, -7.0), 0.0058, 7.3);
    slope += caustic_ripple(p, t, vec2<f32>(8.0, -3.0), 0.0047, 8.1);
    slope += caustic_ripple(p, t, vec2<f32>(-7.0, -6.0), 0.0040, 8.5);
    slope += caustic_ripple(p, t, vec2<f32>(4.0, 10.0), 0.0035, 9.0);
    slope += caustic_ripple(p, t, vec2<f32>(-11.0, 3.0), 0.0031, 9.3);
    slope += caustic_ripple(p, t, vec2<f32>(12.0, 7.0), 0.0024, 10.4);
    slope += caustic_ripple(p, t, vec2<f32>(-5.0, -14.0), 0.0021, 10.9);
    slope += caustic_ripple(p, t, vec2<f32>(15.0, -9.0), 0.0016, 11.9);
    slope += caustic_ripple(p, t, vec2<f32>(-17.0, -8.0), 0.0014, 12.3);
    slope += caustic_ripple(p, t, vec2<f32>(9.0, 19.0), 0.0012, 13.0);
    slope += caustic_ripple(p, t, vec2<f32>(-2.0, -9.0), 0.0030, 9.6);
    slope += caustic_ripple(p, t, vec2<f32>(10.0, -12.0), 0.0019, 11.2);
    slope += caustic_ripple(p, t, vec2<f32>(-14.0, 11.0), 0.0015, 11.8);
    slope += caustic_ripple(p, t, vec2<f32>(20.0, 3.0), 0.0011, 12.9);
    return slope;
}

fn caustic_throw(incident: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    let bent = refract(incident, n, 1.0 / WATER_IOR);
    return bent.xz / max(-bent.y, 0.05);
}

const SPLAT_SOURCES: u32 = 32u;
const SPLAT_SIDE: i32 = 32;
var<workgroup> splat_shared: array<atomic<u32>, 1024>;

fn caustic_deposit(texel: vec2<i32>, origin: vec2<i32>, size: i32, weight: f32) {
    let amount = u32(weight * PHOTON_UNIT + 0.5);
    if amount == 0u {
        return;
    }
    let local = texel - origin;
    if all(local >= vec2<i32>(0)) && all(local < vec2<i32>(SPLAT_SIDE)) {
        atomicAdd(&splat_shared[local.y * SPLAT_SIDE + local.x], amount);
    } else {
        let wrapped = ((texel % size) + size) % size;
        atomicAdd(&caustic_photons[wrapped.y * size + wrapped.x], amount);
    }
}

fn caustic_splat_one(source: vec2<u32>, origin: vec2<i32>) {
    let sources = u32(caustic_params.grid.y);
    let size = i32(caustic_params.grid.x);
    let t = caustic_params.grid.w;
    let p = (vec2<f32>(source) + vec2<f32>(0.5)) * (CAUSTIC_TILE / f32(sources));
    let slope = caustic_surface_slope(p, t);
    let n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    let incident = -normalize(caustic_params.sun.xyz);
    let shift = caustic_throw(incident, n) - caustic_throw(incident, vec3<f32>(0.0, 1.0, 0.0));
    let landing = p + shift * caustic_params.grid.z;
    let q = landing * (f32(size) / CAUSTIC_TILE) - vec2<f32>(0.5);
    let base = floor(q);
    let f = q - base;
    let texel = vec2<i32>(base);
    caustic_deposit(texel, origin, size, (1.0 - f.x) * (1.0 - f.y));
    caustic_deposit(texel + vec2<i32>(1, 0), origin, size, f.x * (1.0 - f.y));
    caustic_deposit(texel + vec2<i32>(0, 1), origin, size, (1.0 - f.x) * f.y);
    caustic_deposit(texel + vec2<i32>(1, 1), origin, size, f.x * f.y);
}

@compute @workgroup_size(16, 16)
fn splat(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let size = i32(caustic_params.grid.x);
    let sources = u32(caustic_params.grid.y);
    let block_texels = f32(SPLAT_SOURCES) * f32(size) / f32(sources);
    let margin = (SPLAT_SIDE - i32(ceil(block_texels))) / 2;
    let origin = vec2<i32>(floor(vec2<f32>(group.xy) * block_texels)) - vec2<i32>(margin);
    for (var i = index; i < 1024u; i += 256u) {
        atomicStore(&splat_shared[i], 0u);
    }
    workgroupBarrier();
    let first = group.xy * SPLAT_SOURCES + local.xy * 2u;
    for (var j = 0u; j < 4u; j += 1u) {
        let source = first + vec2<u32>(j & 1u, j >> 1u);
        if all(source < vec2<u32>(sources)) {
            caustic_splat_one(source, origin);
        }
    }
    workgroupBarrier();
    for (var i = index; i < 1024u; i += 256u) {
        let amount = atomicLoad(&splat_shared[i]);
        if amount > 0u {
            let texel = origin + vec2<i32>(i32(i) % SPLAT_SIDE, i32(i) / SPLAT_SIDE);
            let wrapped = ((texel % size) + size) % size;
            atomicAdd(&caustic_photons[wrapped.y * size + wrapped.x], amount);
        }
    }
}

@compute @workgroup_size(8, 8)
fn resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = i32(caustic_params.grid.x);
    if i32(id.x) >= size || i32(id.y) >= size {
        return;
    }
    let sources = caustic_params.grid.y;
    let per_texel = sources * sources / f32(size * size) * PHOTON_UNIT;
    var sum = 0.0;
    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            let texel = ((vec2<i32>(id.xy) + vec2<i32>(dx, dy)) % size + size) % size;
            let weight = f32((2 - abs(dx)) * (2 - abs(dy)));
            sum += f32(atomicLoad(&caustic_photons[texel.y * size + texel.x])) * weight;
        }
    }
    let intensity = sum / (16.0 * per_texel);
    textureStore(caustic_output, vec2<i32>(id.xy), vec4<f32>(intensity, 0.0, 0.0, 1.0));
}

@compute @workgroup_size(8, 8)
fn downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(caustic_mip_out);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let source = vec2<i32>(id.xy) * 2;
    let sum = textureLoad(caustic_mip_in, source, 0) + textureLoad(caustic_mip_in, source + vec2<i32>(1, 0), 0)
        + textureLoad(caustic_mip_in, source + vec2<i32>(0, 1), 0) + textureLoad(caustic_mip_in, source + vec2<i32>(1, 1), 0);
    textureStore(caustic_mip_out, vec2<i32>(id.xy), sum * 0.25);
}
