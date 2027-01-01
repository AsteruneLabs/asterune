struct SpatialUpscale {
    display: vec4<f32>,
    render: vec4<f32>,
}

@group(0) @binding(0) var t_scene: texture_2d<f32>;
@group(0) @binding(1) var<uniform> upscale: SpatialUpscale;

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> FullscreenOut {
    var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -3.0), vec2<f32>(3.0, 1.0), vec2<f32>(-1.0, 1.0));
    var out: FullscreenOut;
    out.position = vec4<f32>(positions[index], 0.0, 1.0);
    out.uv = out.position.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    return out;
}

fn load(pixel: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(t_scene));
    return textureLoad(t_scene, clamp(pixel, vec2<i32>(0), size - 1), 0).rgb;
}

fn lanczos(x: f32) -> f32 {
    let distance = abs(x);
    if distance < 1e-4 {
        return 1.0;
    }
    if distance >= 2.0 {
        return 0.0;
    }
    let pi_x = 3.14159265 * distance;
    return 2.0 * sin(pi_x) * sin(pi_x * 0.5) / (pi_x * pi_x);
}

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    if any(uv < upscale.display.xy) || any(uv > upscale.display.xy + upscale.display.zw) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let size = vec2<f32>(textureDimensions(t_scene));
    let local = (uv - upscale.display.xy) / upscale.display.zw;
    let position = (upscale.render.xy + local * upscale.render.zw) * size - 0.5;
    let base = floor(position);
    let f = position - base;
    let corner = vec2<i32>(base);
    let low = vec2<i32>(upscale.render.xy * size);
    let high = vec2<i32>((upscale.render.xy + upscale.render.zw) * size) - 1;
    let wx = vec4<f32>(lanczos(-1.0 - f.x), lanczos(-f.x), lanczos(1.0 - f.x), lanczos(2.0 - f.x));
    let wy = vec4<f32>(lanczos(-1.0 - f.y), lanczos(-f.y), lanczos(1.0 - f.y), lanczos(2.0 - f.y));
    var total = vec3<f32>(0.0);
    var nearest_min = vec3<f32>(1e30);
    var nearest_max = vec3<f32>(-1e30);
    for (var row = 0; row < 4; row += 1) {
        var line = vec3<f32>(0.0);
        for (var column = 0; column < 4; column += 1) {
            let color = load(clamp(corner + vec2<i32>(column - 1, row - 1), low, high));
            line += color * wx[column];
            if row == 1 || row == 2 {
                if column == 1 || column == 2 {
                    nearest_min = min(nearest_min, color);
                    nearest_max = max(nearest_max, color);
                }
            }
        }
        total += line * wy[row];
    }
    let weight = dot(wx, vec4<f32>(1.0)) * dot(wy, vec4<f32>(1.0));
    let color = clamp(total / max(weight, 1e-4), nearest_min, nearest_max);
    return vec4<f32>(color, 1.0);
}
