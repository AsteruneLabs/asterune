fn particle_gi(position: vec3<f32>, open: vec3<f32>) -> vec4<f32> {
    var light = vec3<f32>(0.0);
    var sky = 0.0;
    var weight = 0.0;
    for (var axis = 0u; axis < 3u; axis += 1u) {
        var direction = vec3<f32>(0.0);
        direction[axis] = 1.0;
        let traced = gi_light(position, direction, vec3<f32>(0.0), -direction);
        if traced.weight <= 0.0 {
            return vec4<f32>(0.0);
        }
        light += traced.light.rgb + traced.second;
        sky += traced.light.a;
        weight += traced.weight;
    }
    light /= 6.0;
    sky /= 3.0;
    let lit = (light + camera.indoor_ambient.rgb * (1.0 - sky)) * gi.tune.x;
    return vec4<f32>(lit, weight / 3.0);
}
