struct Grid {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    viewport: vec4<f32>,
    depth_map: vec4<f32>,
    eye: vec4<f32>,
    minor: vec4<f32>,
    major: vec4<f32>,
    axis_x: vec4<f32>,
    axis_z: vec4<f32>,
    hole: vec4<f32>,
    steady: vec4<f32>,
}

@group(0) @binding(0) var<uniform> grid: Grid;
@group(0) @binding(1) var scene_depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var<storage, read> steady: array<vec4<f32>>;

struct GridOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

const LEVELS: i32 = 5;
const HALF_WIDTH: f32 = 0.5;
const AXIS_HALF_WIDTH: f32 = 0.75;
const MIN_SPACING: f32 = 7.0;
const FADE_BEGINS: f32 = 0.3;

@vertex
fn vs_grid(@builtin(vertex_index) index: u32) -> GridOut {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    let ndc = corner * 2.0 - 1.0;
    var out: GridOut;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.ndc = ndc;
    return out;
}

fn unproject(ndc: vec2<f32>, depth: f32) -> vec3<f32> {
    let point = grid.inverse_view_proj * vec4<f32>(ndc, depth, 1.0);
    return point.xyz / point.w;
}

fn level_weight(ground: vec2<f32>, step: f32) -> f32 {
    let cells = ground / step;
    let per_pixel = max(fwidth(cells), vec2<f32>(1e-6));
    let to_line = abs(fract(cells - 0.5) - 0.5) / per_pixel;
    let coverage = clamp(vec2<f32>(HALF_WIDTH + 0.5) - to_line, vec2<f32>(0.0), vec2<f32>(1.0));
    let spacing = 1.0 / per_pixel;
    let shown = smoothstep(vec2<f32>(MIN_SPACING), vec2<f32>(MIN_SPACING * 3.0), spacing);
    let weight = coverage * shown;
    return max(weight.x, weight.y);
}

fn level_shown(ground: vec2<f32>, step: f32) -> f32 {
    let per_pixel = max(fwidth(ground / step), vec2<f32>(1e-6));
    let shown = smoothstep(vec2<f32>(MIN_SPACING), vec2<f32>(MIN_SPACING * 3.0), 1.0 / per_pixel);
    return max(shown.x, shown.y);
}

fn over(below: vec4<f32>, colour: vec4<f32>, weight: f32) -> vec4<f32> {
    let alpha = colour.a * weight;
    return vec4<f32>(
        colour.rgb * alpha + below.rgb * (1.0 - alpha),
        alpha + below.a * (1.0 - alpha),
    );
}

fn scene_farthest_around(pixel: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(scene_depth));
    var farthest = 1.0;
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let texel = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            var depth = textureLoad(scene_depth, texel, 0);
            if grid.steady.x > 0.5 {
                let kept = steady[texel.y * size.x + texel.x];
                depth = min(depth, min(kept.x, kept.z));
            }
            farthest = min(farthest, depth);
        }
    }
    return farthest;
}

@fragment
fn fs_grid(in: GridOut) -> @location(0) vec4<f32> {
    let start = unproject(in.ndc, 1.0);
    let through = unproject(in.ndc, 0.5);
    let ray = through - start;
    let crosses = abs(ray.y) > 1e-7;
    let along = select(-1.0, -(grid.eye.y + start.y) / ray.y, crosses);
    let reaches = crosses && along > 0.0;
    let hit = start + ray * select(0.0, along, reaches);
    let ground = grid.eye.xz + hit.xz;

    var colour = vec4<f32>(0.0);
    var finer_shown = 0.0;
    var step = 1.0;
    for (var level = 0; level < LEVELS; level += 1) {
        let tint = mix(grid.minor, grid.major, finer_shown);
        colour = over(colour, tint, level_weight(ground, step));
        finer_shown = level_shown(ground, step);
        step *= 10.0;
    }

    let axis_per_pixel = max(fwidth(ground), vec2<f32>(1e-6));
    let axis = clamp(vec2<f32>(AXIS_HALF_WIDTH + 0.5) - abs(ground) / axis_per_pixel, vec2<f32>(0.0), vec2<f32>(1.0));
    colour = over(colour, grid.axis_x, axis.y);
    colour = over(colour, grid.axis_z, axis.x);

    let distance = length(ground - grid.eye.xz);
    let reach = max(grid.eye.w, 1.0);
    colour.a *= 1.0 - smoothstep(reach * FADE_BEGINS, reach, distance);

    let bare = all(ground >= grid.hole.xy) && all(ground <= grid.hole.zw);
    if (!reaches || bare || colour.a <= 0.002) {
        discard;
    }

    let clip = grid.view_proj * vec4<f32>(hit, 1.0);
    let pixel = vec2<i32>(floor(in.position.xy * grid.depth_map.xy + grid.depth_map.zw));
    if (scene_farthest_around(pixel) > clip.z / clip.w * 1.0005) {
        discard;
    }
    return vec4<f32>(colour.rgb / colour.a, colour.a);
}
