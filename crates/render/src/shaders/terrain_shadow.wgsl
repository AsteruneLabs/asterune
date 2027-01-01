struct Cascade {
    view_proj: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> cascade: Cascade;

@vertex
fn vs_terrain_shadow(in: TerrainVertIn) -> @builtin(position) vec4<f32> {
    let place = terrain_place(in);
    let morph = terrain_morph(place, terrain_look.eye.xyz, in.morph);
    let relief = terrain_depth(in.materials, terrain_shares(in, morph)) * 0.5;
    let cell = select(in.chunk.w * (1.0 + morph), 0.0, (in.parent & TERRAIN_FOLDS) != 0u);
    let sunk = terrain_faces(in, morph) * (relief + 0.2 * cell);
    return cascade.view_proj * vec4<f32>(terrain_moved(in, place, morph) - sunk, 1.0);
}
