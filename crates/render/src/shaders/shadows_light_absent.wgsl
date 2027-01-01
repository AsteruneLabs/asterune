fn point_shadow_size() -> f32 {
    return 1.0;
}

fn point_contact(
    visibility: f32,
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    light_pos: vec3<f32>,
    range: f32,
    slot: f32,
    shadow_near: f32,
) -> f32 {
    return visibility;
}

fn point_shadow(
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    light_pos: vec3<f32>,
    range: f32,
    slot: f32,
    shadow_near: f32,
    rotation: vec2<f32>,
    source_radius: f32,
    soft: bool,
) -> f32 {
    return 1.0;
}

fn projected_local_shadow(
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    slot: f32,
    light_index: u32,
    angle: f32,
    soft: bool,
) -> f32 {
    return 1.0;
}

fn local_thickness(position: vec3<f32>, local: mat4x4<f32>, normal: vec3<f32>) -> f32 {
    return -1.0;
}

fn cascade_index(world_pos: vec3<f32>, world_normal: vec3<f32>) -> u32 {
    return 0u;
}

fn sun_shadow(
    world_pos: vec3<f32>,
    world_normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    pixel: vec2<f32>,
) -> f32 {
    return 1.0;
}

fn sun_shadow_water(world_pos: vec3<f32>, world_normal: vec3<f32>, pixel: vec2<f32>) -> f32 {
    return 1.0;
}

fn sun_shadow_in_cascades(world_pos: vec3<f32>) -> f32 {
    return -1.0;
}

fn sun_shadow_fast(world_pos: vec3<f32>, footprint: f32) -> f32 {
    return 1.0;
}

fn point_shadow_fast(world_pos: vec3<f32>, light_pos: vec3<f32>, range: f32, slot: f32, shadow_near: f32) -> f32 {
    return 1.0;
}

fn projected_local_shadow_fast(world_pos: vec3<f32>, slot: f32, light_index: u32) -> f32 {
    return 1.0;
}

fn sun_transmission(
    position: vec3<f32>,
    n: vec3<f32>,
    view: vec3<f32>,
    sun: vec3<f32>,
    layers: SurfaceLayers,
) -> vec3<f32> {
    return vec3<f32>(0.0);
}
