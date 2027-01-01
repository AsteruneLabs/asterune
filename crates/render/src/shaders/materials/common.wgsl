struct MaterialSurface {
    albedo: vec3<f32>,
    roughness: f32,
    specular: f32,
    emission: f32,
    reflectance: f32,
    metallic: f32,
    occlusion: f32,
}

fn material_surface(albedo: vec3<f32>, roughness: f32, specular: f32, emission: f32) -> MaterialSurface {
    return MaterialSurface(albedo, roughness, specular, emission, 0.0, 0.0, 1.0);
}

fn material_plain() -> MaterialSurface {
    return material_surface(vec3<f32>(1.0), 0.72, 0.10, 0.0);
}

const MATERIAL_UNIT: f32 = 0.28;

fn material_uv(world: vec3<f32>, normal: vec3<f32>) -> vec2<f32> {
    let position = world / MATERIAL_UNIT;
    let axis = abs(normal);
    if axis.y >= axis.x && axis.y >= axis.z {
        return position.xz * 0.5;
    }
    if axis.x >= axis.z {
        return position.zy * 0.5;
    }
    return position.xy * 0.5;
}

fn hash21(point: vec2<f32>) -> f32 {
    let p = fract(point * vec2<f32>(123.34, 456.21));
    return fract((p.x + p.y) * (p.x * p.y + 45.32));
}

fn value_noise(point: vec2<f32>) -> f32 {
    let cell = floor(point);
    let local = fract(point);
    let blend = local * local * (vec2<f32>(3.0) - 2.0 * local);
    return mix(
        mix(hash21(cell), hash21(cell + vec2<f32>(1.0, 0.0)), blend.x),
        mix(hash21(cell + vec2<f32>(0.0, 1.0)), hash21(cell + vec2<f32>(1.0, 1.0)), blend.x),
        blend.y,
    );
}

fn fbm(point: vec2<f32>) -> f32 {
    var p = point;
    var amplitude = 0.55;
    var result = 0.0;
    for (var octave = 0; octave < 4; octave += 1) {
        result += value_noise(p) * amplitude;
        p = p * 2.03 + vec2<f32>(17.1, 9.2);
        amplitude *= 0.48;
    }
    return result;
}

fn grid_line(value: f32, width: f32) -> f32 {
    let centered = abs(fract(value) - 0.5);
    return smoothstep(0.5 - width, 0.5, centered);
}

fn source_material_uv(world: vec3<f32>, normal: vec3<f32>) -> vec2<f32> {
    let position = world / MATERIAL_UNIT;
    let axis = abs(normal);
    if axis.y >= axis.x && axis.y >= axis.z {
        return position.xz;
    }
    if axis.x >= axis.z {
        return position.zy;
    }
    return position.xy;
}

fn source_material_uv_gradients(position: vec3<f32>, normal: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(
        source_material_uv(dpdx(position), normal),
        source_material_uv(dpdy(position), normal),
    );
}

fn tangent_frame(
    world_normal: vec3<f32>,
    world_pos: vec3<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
) -> mat3x3<f32> {
    let position_dx = dpdx(world_pos);
    let position_dy = dpdy(world_pos);
    let raw_tangent = position_dx * uv_dy.y - position_dy * uv_dx.y;
    let raw_bitangent = position_dy * uv_dx.x - position_dx * uv_dy.x;
    let fallback = normalize(cross(
        world_normal,
        select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(world_normal.y) > 0.9),
    ));
    let tangent = select(fallback, normalize(raw_tangent), dot(raw_tangent, raw_tangent) > 1e-20);
    let bitangent = select(
        cross(world_normal, tangent),
        normalize(raw_bitangent),
        dot(raw_bitangent, raw_bitangent) > 1e-20,
    );
    return mat3x3<f32>(tangent, bitangent, world_normal);
}

fn apply_tangent_normal(
    world_normal: vec3<f32>,
    world_pos: vec3<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    tangent_normal: vec3<f32>,
) -> vec3<f32> {
    let frame = tangent_frame(world_normal, world_pos, uv_dx, uv_dy);
    return normalize(frame * tangent_normal);
}
