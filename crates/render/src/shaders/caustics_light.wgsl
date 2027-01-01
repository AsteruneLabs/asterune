@group(0) @binding(50) var t_caustics: texture_2d<f32>;
@group(0) @binding(51) var<uniform> caustic_window: vec4<f32>;

const CAUSTIC_MEAN: f32 = 0.26;

fn caustic_phase(phase: f32) -> f32 {
    return phase - 6.2831855 * round(phase * 0.15915494);
}

fn caustic_layer(p: vec2<f32>, t: f32) -> f32 {
    let warp = vec2<f32>(
        sin(caustic_phase(p.y * 1.7 + t)),
        sin(caustic_phase(p.x * 1.5 - t * 0.9)),
    ) * 0.35;
    let q = p + warp;
    let sum = sin(caustic_phase(q.x * 1.9 + t * 1.1))
        + sin(caustic_phase(q.y * 2.1 - t * 0.8))
        + sin(caustic_phase((q.x + q.y) * 1.3 + t * 0.6));
    let ridge = max(1.0 - abs(sum * (1.0 / 3.0)), 0.0);
    return ridge * ridge * ridge;
}

fn caustics(p: vec2<f32>, t: f32) -> f32 {
    return caustic_layer(p * 0.62, t) * 0.75 + caustic_layer(p * 1.28 + vec2<f32>(17.3, 5.1), t * 1.3) * 0.55;
}

/// Depths across the caustic tile; must match `CAUSTIC_TILE` in caustics.wgsl.
const CAUSTIC_TILE: f32 = 4.0;
const CAUSTIC_TEXELS: f32 = 512.0;
const CAUSTIC_LEVEL_DEPTH: f32 = 0.25;
const CAUSTIC_MIN_DEPTH: f32 = 0.03;

fn caustic_level(entry: vec2<f32>, level: f32, footprint: f32) -> f32 {
    let tile = CAUSTIC_TILE * CAUSTIC_LEVEL_DEPTH * exp2(level);
    let angle = level * 2.399963;
    let turn = mat2x2<f32>(cos(angle), sin(angle), -sin(angle), cos(angle));
    let uv = turn * (entry / tile) + vec2<f32>(fract(level * 0.618034), fract(level * 0.381966));
    let lod = max(log2(max(footprint, 1e-5) * CAUSTIC_TEXELS / tile), 0.0);
    return textureSampleLevel(t_caustics, s_material, uv, lod).r;
}

fn caustic_gain(
    world_pos: vec3<f32>,
    depth: f32,
    strength: f32,
    elapsed: f32,
    visibility: f32,
    footprint: f32,
) -> f32 {
    if !world_has(OFF_CAUSTICS) || strength <= 0.0 || depth <= 0.0 {
        return 1.0;
    }
    let sun = normalize(camera.sun_dir.xyz);
    let elevation = max(sun.y, 0.0);
    if elevation <= 0.02 {
        return 1.0;
    }
    if caustic_window.w < 0.5 {
        let entry = world_pos.xz + sun.xz * (depth / max(elevation, 0.25));
        let spread = 1.0 / (1.0 + depth * 0.571);
        let resolved = 1.0 - smoothstep(0.6, 2.6, footprint);
        let amount = strength * 2.2 * spread * visibility * elevation * resolved;
        if amount <= 0.002 {
            return 1.0;
        }
        return max(1.0 + (caustics(entry * (spread / 0.28), elapsed) - CAUSTIC_MEAN) * amount, 0.0);
    }
    let bent = refract(-sun, vec3<f32>(0.0, 1.0, 0.0), 1.0 / 1.333);
    let entry = world_pos.xz - bent.xz * (depth / max(-bent.y, 0.1)) - caustic_window.xy;
    let amount = strength * visibility * smoothstep(0.02, 0.2, elevation) / (1.0 + depth * 0.06);
    if amount <= 0.002 {
        return 1.0;
    }
    let level = log2(max(depth, CAUSTIC_MIN_DEPTH) / CAUSTIC_LEVEL_DEPTH);
    let low = floor(level);
    let blend = (level - low) * 1.5707964;
    let near = caustic_level(entry, low, footprint);
    let far = caustic_level(entry, low + 1.0, footprint);
    let net = (near - 1.0) * cos(blend) + (far - 1.0) * sin(blend);
    return max(1.0 + net * amount, 0.0);
}
