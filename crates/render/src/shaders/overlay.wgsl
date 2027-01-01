struct Lines {
    view_proj: mat4x4<f32>,
    viewport: vec4<f32>,
    depth_map: vec4<f32>,
    steady: vec4<f32>,
}

@group(0) @binding(0) var<uniform> lines: Lines;
@group(0) @binding(1) var scene_depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var<storage, read> steady: array<vec4<f32>>;

struct Segment {
    @location(0) a: vec3<f32>,
    @location(1) a_color: vec4<f32>,
    @location(2) b: vec3<f32>,
    @location(3) b_color: vec4<f32>,
}

struct LineOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) @interpolate(linear) across: f32,
}

const HALF_WIDTH: f32 = 0.5;
const FRINGE: f32 = 1.0;
const NEAR_W: f32 = 1e-3;

@vertex
fn vs_line(@builtin(vertex_index) index: u32, segment: Segment) -> LineOut {
    var a = lines.view_proj * vec4<f32>(segment.a, 1.0);
    var b = lines.view_proj * vec4<f32>(segment.b, 1.0);
    var a_color = segment.a_color;
    var b_color = segment.b_color;
    var out: LineOut;
    if (a.w < NEAR_W && b.w < NEAR_W) {
        out.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return out;
    }
    if (a.w < NEAR_W) {
        let t = (NEAR_W - a.w) / (b.w - a.w);
        a = mix(a, b, t);
        a_color = mix(a_color, b_color, t);
    }
    if (b.w < NEAR_W) {
        let t = (NEAR_W - b.w) / (a.w - b.w);
        b = mix(b, a, t);
        b_color = mix(b_color, a_color, t);
    }
    let half_size = lines.viewport.zw * 0.5;
    let along_pixels = b.xy / b.w * half_size - a.xy / a.w * half_size;
    let length = length(along_pixels);
    let along = select(vec2<f32>(1.0, 0.0), along_pixels / length, length > 1e-4);
    let side = vec2<f32>(-along.y, along.x);
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let corner = corners[index];
    let reach = HALF_WIDTH + FRINGE;
    let at_b = corner.x > 0.5;
    let end = select(a, b, at_b);
    let offset = (side * corner.y + along * (corner.x * 2.0 - 1.0)) * reach;
    out.position = vec4<f32>(end.xy + offset / half_size * end.w, end.z, end.w);
    out.color = select(a_color, b_color, at_b);
    out.across = corner.y * reach;
    return out;
}

fn shade(in: LineOut) -> vec4<f32> {
    let coverage = clamp(HALF_WIDTH + 0.5 - abs(in.across), 0.0, 1.0);
    return vec4<f32>(in.color.rgb, in.color.a * coverage);
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return shade(in);
}

// The overlay skips temporal jitter. Sample neighboring depths to avoid flicker at silhouettes.
fn scene_farthest_around(pixel: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(scene_depth));
    var farthest = 1.0;
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let texel = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            var depth = textureLoad(scene_depth, texel, 0);
            if lines.steady.x > 0.5 {
                let kept = steady[texel.y * size.x + texel.x];
                depth = min(depth, min(kept.x, kept.z));
            }
            farthest = min(farthest, depth);
        }
    }
    return farthest;
}

@fragment
fn fs_line_occluded(in: LineOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(floor(in.position.xy * lines.depth_map.xy + lines.depth_map.zw));
    if (scene_farthest_around(pixel) > in.position.z * 1.0005) {
        discard;
    }
    return shade(in);
}
