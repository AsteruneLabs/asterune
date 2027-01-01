@group(0) @binding(0) var source: texture_2d_array<f32>;
@group(0) @binding(1) var destination: texture_storage_2d_array<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(destination);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let layer = i32(id.z);
    let p = vec2<i32>(id.xy) * 2;
    let sum = textureLoad(source, p, layer, 0)
        + textureLoad(source, p + vec2<i32>(1, 0), layer, 0)
        + textureLoad(source, p + vec2<i32>(0, 1), layer, 0)
        + textureLoad(source, p + vec2<i32>(1, 1), layer, 0);
    textureStore(destination, id.xy, layer, sum * 0.25);
}
