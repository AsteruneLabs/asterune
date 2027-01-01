struct SightFrame {
    ndc_to_world: mat4x4<f32>,
    viewport: vec4<f32>,
    pixel: vec4<u32>,
    lamps: array<vec4<f32>, 24>,
    views: array<mat4x4<f32>, 16>,
}

@group(0) @binding(0) var<uniform> frame: SightFrame;
@group(0) @binding(1) var<storage, read_write> seen: atomic<u32>;
@group(1) @binding(8) var pyramid: texture_2d<f32>;

// Must match `BLOCK` in `light_sight.rs`.
const BLOCK: u32 = 8u;
const POINTS: u32 = 8u;
const LAMPS: u32 = 24u;

var<workgroup> group_seen: atomic<u32>;

@compute @workgroup_size(8, 8, 1)
fn look(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    let pixel = id.xy * BLOCK + frame.pixel.xy;
    let at = (vec2<f32>(pixel) + 0.5 - frame.viewport.xy) / frame.viewport.zw;
    if all(at >= vec2<f32>(0.0)) && all(at <= vec2<f32>(1.0)) && all(pixel < textureDimensions(pyramid)) {
        let depth = textureLoad(pyramid, vec2<i32>(pixel), 0).r;
        if depth > 0.0 {
            let world = frame.ndc_to_world * vec4<f32>(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, depth, 1.0);
            let place = world.xyz / world.w;
            var bits = 0u;
            for (var lamp = 0u; lamp < LAMPS; lamp += 1u) {
                let offset = place - frame.lamps[lamp].xyz;
                let range = frame.lamps[lamp].w;
                var lit = dot(offset, offset) <= range * range;
                if lit && lamp >= POINTS {
                    let clip = frame.views[lamp - POINTS] * vec4<f32>(place, 1.0);
                    lit = clip.w > 0.0 && all(abs(clip.xy) <= vec2<f32>(clip.w * 1.05));
                }
                bits |= select(0u, 1u << lamp, lit);
            }
            atomicOr(&group_seen, bits);
        }
    }
    workgroupBarrier();
    if local == 0u {
        let bits = atomicLoad(&group_seen);
        if bits != 0u {
            atomicOr(&seen, bits);
        }
    }
}
