// Must match `TerrainLookUniform` in `render/terrain/surface.rs`.
struct TerrainLook {
    words: array<vec4<u32>, 64>,
    colors: array<vec4<f32>, 256>,
    depths: array<vec4<f32>, 64>,
    brush_center: vec4<f32>,
    brush_color: vec4<f32>,
    brush_shape: vec4<f32>,
    brush_extra: vec4<f32>,
    region_min: vec4<f32>,
    region_max: vec4<f32>,
    region_color: vec4<f32>,
    params: vec4<f32>,
    eye: vec4<f32>,
    previous_eye: vec4<f32>,
}

@group(2) @binding(0) var<uniform> terrain_look: TerrainLook;

struct TerrainVertIn {
    @location(0) place: vec4<u32>,
    @location(1) parent: u32,
    @location(2) normal: vec2<f32>,
    @location(3) parent_normal: vec2<f32>,
    @location(4) materials: vec4<u32>,
    @location(5) shares: vec4<f32>,
    @location(6) traits: vec4<f32>,
    @location(7) chunk: vec4<f32>,
    @location(8) morph: vec2<f32>,
}

fn terrain_shares(in: TerrainVertIn, morph: f32) -> vec4<f32> {
    let coarser = vec3<f32>(in.shares.w, vec2<f32>(vec2<u32>(in.place.w & 255u, in.place.w >> 8u)) / 255.0);
    let three = mix(in.shares.xyz, coarser, morph);
    return vec4<f32>(three, 1.0 - three.x - three.y - three.z);
}

fn terrain_place(in: TerrainVertIn) -> vec3<f32> {
    let cells = vec3<f32>(in.place.xyz) / 1024.0 - 2.0;
    return in.chunk.xyz + cells * in.chunk.w;
}

fn terrain_parent_place(in: TerrainVertIn) -> vec3<f32> {
    let cell = vec3<f32>((in.place.xyz >> vec3<u32>(11u)) * 2u) - 2.0;
    let part = vec3<u32>(in.parent, in.parent >> 10u, in.parent >> 20u) & vec3<u32>(1023u);
    return in.chunk.xyz + (cell + vec3<f32>(part) / 512.0) * in.chunk.w;
}

const TERRAIN_FOLDS: u32 = 1073741824u;

fn terrain_fold_place(in: TerrainVertIn) -> vec3<f32> {
    let cell = vec3<f32>((in.place.xyz >> vec3<u32>(11u)) * 2u) - 2.0;
    let halves = vec2<u32>(round(in.parent_normal * 32767.0));
    let word = halves.x | (halves.y << 15u);
    let part = vec3<u32>(word, word >> 10u, word >> 20u) & vec3<u32>(1023u);
    return in.chunk.xyz + (cell + (vec3<f32>(part) / 1023.0 * 3.0 - 1.0) * 2.0) * in.chunk.w;
}

const TERRAIN_FOLD_FROM: f32 = 0.9;

fn terrain_moved(in: TerrainVertIn, place: vec3<f32>, morph: f32) -> vec3<f32> {
    let moved = mix(place, terrain_parent_place(in), morph);
    if morph <= TERRAIN_FOLD_FROM || (in.parent & TERRAIN_FOLDS) == 0u {
        return moved;
    }
    let open = sqrt((1.0 - morph) / (1.0 - TERRAIN_FOLD_FROM));
    return mix(terrain_fold_place(in), moved, open);
}

fn terrain_faces(in: TerrainVertIn, morph: f32) -> vec3<f32> {
    let normal = terrain_normal(in.normal);
    if (in.parent & TERRAIN_FOLDS) != 0u {
        return normal;
    }
    return mix(normal, terrain_normal(in.parent_normal), morph);
}

fn terrain_morph(place: vec3<f32>, eye: vec3<f32>, morph: vec2<f32>) -> f32 {
    if morph.x == morph.y { return 0.0; }
    let part = clamp((distance(place, eye) - morph.x) / (morph.y - morph.x), 0.0, 1.0);
    let slow = 0.3;
    let speed = 1.0 / (1.0 - 0.5 * slow);
    let left = 1.0 - part;
    return select(speed * part, 1.0 - speed * left * left / (2.0 * slow), left < slow);
}

fn terrain_normal(packed: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - abs(packed.x) - abs(packed.y);
    let fold = max(-z, 0.0);
    let side = select(vec2<f32>(-1.0), vec2<f32>(1.0), packed >= vec2<f32>(0.0));
    return normalize(vec3<f32>(packed - side * fold, z));
}

fn terrain_depth(materials: vec4<u32>, shares: vec4<f32>) -> f32 {
    var depth = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let index = materials[i] & 255u;
        depth += shares[i] * terrain_look.depths[index / 4u][index % 4u];
    }
    return depth;
}

fn terrain_relief_share(away: f32) -> f32 {
    let reach = terrain_look.params.z;
    if reach <= 0.0 {
        return 0.0;
    }
    return 1.0 - smoothstep(0.45, 0.97, away / reach);
}

fn terrain_relief_side(away: f32) -> f32 {
    return max(away * terrain_look.params.w, 0.02);
}

fn terrain_relief_origin() -> vec3<f32> {
    return floor(terrain_look.eye.xyz);
}
