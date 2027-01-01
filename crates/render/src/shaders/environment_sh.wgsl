@group(0) @binding(0) var source: texture_2d_array<f32>;
@group(0) @binding(1) var<storage, read_write> coefficients: array<vec4<f32>, 9>;

const LEVEL: i32 = 4;
const SIZE: u32 = 16u;
const THREADS: u32 = 64u;

var<workgroup> partial: array<array<vec3<f32>, 9>, 64>;

fn face_direction(face: u32, s: f32, t: f32) -> vec3<f32> {
    switch face {
        case 0u: { return vec3<f32>(1.0, -t, -s); }
        case 1u: { return vec3<f32>(-1.0, -t, s); }
        case 2u: { return vec3<f32>(s, 1.0, t); }
        case 3u: { return vec3<f32>(s, -1.0, -t); }
        case 4u: { return vec3<f32>(s, -t, 1.0); }
        default: { return vec3<f32>(-s, -t, -1.0); }
    }
}

@compute @workgroup_size(64, 1, 1)
fn project(@builtin(local_invocation_index) thread: u32) {
    var sum: array<vec3<f32>, 9>;
    for (var i = 0u; i < 9u; i += 1u) {
        sum[i] = vec3<f32>(0.0);
    }
    let total = 6u * SIZE * SIZE;
    let texel = 2.0 / f32(SIZE);
    for (var index = thread; index < total; index += THREADS) {
        let face = index / (SIZE * SIZE);
        let within = index % (SIZE * SIZE);
        let x = within % SIZE;
        let y = within / SIZE;
        let s = (f32(x) + 0.5) * texel - 1.0;
        let t = (f32(y) + 0.5) * texel - 1.0;
        let unnormalised = face_direction(face, s, t);
        let length_squared = dot(unnormalised, unnormalised);
        let weight = texel * texel / (length_squared * sqrt(length_squared));
        let n = unnormalised * inverseSqrt(length_squared);
        let radiance = textureLoad(source, vec2<i32>(i32(x), i32(y)), i32(face), LEVEL).rgb * weight;
        sum[0] += radiance * 0.282095;
        sum[1] += radiance * (0.488603 * n.y);
        sum[2] += radiance * (0.488603 * n.z);
        sum[3] += radiance * (0.488603 * n.x);
        sum[4] += radiance * (1.092548 * n.x * n.y);
        sum[5] += radiance * (1.092548 * n.y * n.z);
        sum[6] += radiance * (0.315392 * (3.0 * n.z * n.z - 1.0));
        sum[7] += radiance * (1.092548 * n.x * n.z);
        sum[8] += radiance * (0.546274 * (n.x * n.x - n.y * n.y));
    }
    partial[thread] = sum;
    workgroupBarrier();
    for (var stride = THREADS / 2u; stride > 0u; stride >>= 1u) {
        if thread < stride {
            for (var i = 0u; i < 9u; i += 1u) {
                partial[thread][i] += partial[thread + stride][i];
            }
        }
        workgroupBarrier();
    }
    if thread == 0u {
        let bands = array<f32, 9>(1.0, 0.6666667, 0.6666667, 0.6666667, 0.25, 0.25, 0.25, 0.25, 0.25);
        for (var i = 0u; i < 9u; i += 1u) {
            coefficients[i] = vec4<f32>(partial[0][i] * bands[i], 0.0);
        }
    }
}
