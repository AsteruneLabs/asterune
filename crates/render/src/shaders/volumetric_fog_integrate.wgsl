@group(0) @binding(0) var<uniform> fog: FogUniforms;
@group(0) @binding(1) var fog_injected: texture_3d<f32>;
@group(0) @binding(2) var fog_integrated_out: texture_storage_3d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn integrate(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(fog_integrated_out);
    if any(id.xy >= size.xy) {
        return;
    }
    let slices = f32(size.z);
    var light = vec3<f32>(0.0);
    var transmittance = 1.0;
    var previous = 0.0;
    for (var slice = 0u; slice < size.z; slice += 1u) {
        let fraction = f32(slice + 1u) / slices;
        let end = fog_distance(fraction, fog.params.x);
        let step = end - previous;
        previous = end;
        let froxel = textureLoad(fog_injected, vec3<u32>(id.xy, slice), 0);
        let step_transmittance = exp(-froxel.a * step);
        let depth = select((1.0 - step_transmittance) / max(froxel.a, 1e-9), step, froxel.a * step < 1e-4);
        light += transmittance * froxel.rgb * depth;
        transmittance *= step_transmittance;
        textureStore(fog_integrated_out, vec3<u32>(id.xy, slice), vec4<f32>(light, transmittance));
    }
}

