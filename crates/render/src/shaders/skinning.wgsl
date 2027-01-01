// Vertex positions must match the CPU implementation in `MeshDeformation::deform`.

struct SkinSource {
    position_nx: vec4<f32>,
    nyz_uv: vec4<f32>,
    weights: vec4<f32>,
    packed: vec4<u32>,
}
@group(0) @binding(0) var<storage, read> source: array<SkinSource>;
@group(0) @binding(1) var<storage, read> pose: array<vec4<f32>>;
struct PosedVertex {
    position_nx: vec4<f32>,
    nyz_uv: vec4<f32>,
    lightmap_uv: vec2<f32>,
    colour: vec2<u32>,
}
@group(0) @binding(2) var<storage, read_write> posed: array<PosedVertex>;
@group(0) @binding(3) var previous: texture_storage_2d<rgba32float, write>;

const HEADER: u32 = 2u;

fn bone(index: u32) -> mat4x4<f32> {
    let at = HEADER + index * 4u;
    return mat4x4<f32>(pose[at], pose[at + 1u], pose[at + 2u], pose[at + 3u]);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let header = pose[0];
    let vertex = id.x;
    if vertex >= bitcast<u32>(header.w) {
        return;
    }
    let a = source[vertex].position_nx;
    let b = source[vertex].nyz_uv;
    let weights = source[vertex].weights;
    let packed = source[vertex].packed;
    let bones = packed.x;
    var position = a.xyz;
    var normal = vec3<f32>(a.w, b.x, b.y);
    if (bones & 0xffu) != 0xffu {
        let scale = header.xyz;
        let at = vec4<f32>(position * scale, 1.0);
        let n = normal / scale;
        let length_n = length(n);
        let in_part = select(vec3<f32>(0.0), n / length_n, length_n > 0.0);
        var sum = vec3<f32>(0.0);
        var turned = vec3<f32>(0.0);
        for (var lane = 0u; lane < 4u; lane++) {
            let index = (bones >> (lane * 8u)) & 0xffu;
            if index == 0xffu {
                continue;
            }
            let matrix = bone(index);
            sum += (matrix * at).xyz * weights[lane];
            turned += (matrix * vec4<f32>(in_part, 0.0)).xyz * weights[lane];
        }
        position = sum / scale;
        let out_normal = turned * scale;
        let length_out = length(out_normal);
        if length_out > 0.0 {
            normal = out_normal / length_out;
        }
    }
    let flags = pose[1];
    var before = posed[vertex].position_nx.xyz;
    if bitcast<u32>(flags.x) != 0u {
        before = position;
    }
    let row = max(bitcast<u32>(flags.y), 1u);
    textureStore(previous, vec2<u32>(vertex % row, vertex / row), vec4<f32>(before, 1.0));
    posed[vertex].position_nx = vec4<f32>(position, normal.x);
    posed[vertex].nyz_uv = vec4<f32>(normal.yz, b.zw);
    posed[vertex].colour = packed.yz;
}
