@fragment
fn fs_gi_voxelize_terrain(in: TerrainVertOut) -> @location(0) vec4<f32> {
    var albedo = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 4u; i += 1u) {
        let id = in.materials[i];
        let weight = in.weights[i];
        if id == TERRAIN_NO_MATERIAL || weight <= 0.0 {
            continue;
        }
        albedo += terrain_tint(id) * terrain_look.colors[id & 255u].a * weight;
        total += weight;
    }
    albedo /= max(total, 1e-4);
    gi_deposit(in.world_pos, normalize(in.world_normal), albedo, vec3<f32>(0.0));
    return vec4<f32>(0.0);
}
