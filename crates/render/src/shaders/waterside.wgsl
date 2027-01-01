struct Window {
    window: vec4<f32>,
}

@group(0) @binding(0) var<uniform> map: Window;
@group(0) @binding(1) var t_height: texture_2d<f32>;
@group(0) @binding(2) var t_flow: texture_2d<f32>;

struct Block {
    @location(0) place: vec4<f32>,
    @location(1) page: vec4<f32>,
}

struct Out {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat) level: f32,
    @location(2) @interpolate(flat) reach: f32,
    @location(3) @interpolate(flat) paged: u32,
    @location(4) @interpolate(flat) running: u32,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, block: Block) -> Out {
    let step = vec2<f32>(f32(index & 1u), f32(index >> 1u)) * block.place.z;
    let at = (block.place.xy + step - map.window.xy) / map.window.z * 2.0;
    var out: Out;
    out.clip_pos = vec4<f32>(at.x, -at.y, 0.0, 1.0);
    out.texel = block.page.xy + step * abs(block.page.z);
    out.level = block.place.w - map.window.w;
    out.reach = block.page.w;
    out.paged = u32(block.page.z != 0.0);
    out.running = u32(block.page.z < 0.0);
    return out;
}

const DEEP: f32 = 64.0;

struct Wet {
    @location(0) heights: vec2<f32>,
    @location(1) current: vec4<f32>,
}

fn at_texel(texel: vec2<i32>) -> vec3<f32> {
    let surface = textureLoad(t_height, texel, 0).x;
    let depth = textureLoad(t_flow, texel, 0).w;
    if depth < -4.0 {
        return vec3<f32>(surface, surface, 0.0);
    }
    return vec3<f32>(surface, surface - depth, 1.0);
}

@fragment
fn fs_main(in: Out) -> Wet {
    var out: Wet;
    if in.paged == 0u {
        out.heights = vec2<f32>(in.level + in.reach, DEEP - in.level);
        out.current = vec4<f32>(0.0, 0.0, DEEP, 1.0);
        return out;
    }
    let low = floor(in.texel);
    let part = in.texel - low;
    let texel = vec2<i32>(low);
    var corners = array<vec3<f32>, 4>(
        at_texel(texel),
        at_texel(texel + vec2<i32>(1, 0)),
        at_texel(texel + vec2<i32>(0, 1)),
        at_texel(texel + vec2<i32>(1, 1)),
    );
    var weights = array<f32, 4>(
        (1.0 - part.x) * (1.0 - part.y),
        part.x * (1.0 - part.y),
        (1.0 - part.x) * part.y,
        part.x * part.y,
    );
    var all = vec2<f32>(0.0);
    var known = vec3<f32>(0.0);
    for (var index = 0; index < 4; index++) {
        let corner = corners[index];
        all += corner.xy * weights[index];
        known += vec3<f32>(corner.xy, 1.0) * corner.z * weights[index];
    }
    var here = all - vec2<f32>(0.6 * (1.0 - known.z), 0.0);
    if in.running > 0u {
        here = known.xy / max(known.z, 1e-3);
        here.x -= select(1.2 * (1.0 - known.z), 1000.0, known.z < 0.4);
    }
    here += in.level;
    out.heights = vec2<f32>(here.x + in.reach, -here.y);
    let flow = textureLoad(t_flow, vec2<i32>(in.texel + 0.5), 0);
    let running = select(vec2<f32>(0.0), flow.xy, in.running > 0u);
    out.current = vec4<f32>(running, max(flow.w, 0.0), select(0.0, 1.0, flow.w > -4.0));
    return out;
}
