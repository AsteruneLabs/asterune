struct GpuMeshDraw {
    ring: vec4<u32>,
    mesh: vec4<u32>,
}

struct MeshParticleInstance {
    model: mat4x4<f32>,
    base_color: vec4<f32>,
    part_params: vec4<f32>,
    part_meta: vec4<u32>,
}

@group(0) @binding(0) var<uniform> frame: GpuParticleFrame;
@group(0) @binding(1) var<storage, read> pool: array<GpuParticle>;
@group(0) @binding(2) var<storage, read> emitters: array<GpuEmitter>;
@group(0) @binding(3) var<storage, read> curves: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> mesh_draws: array<GpuMeshDraw>;
@group(0) @binding(5) var<storage, read_write> mesh_instances: array<MeshParticleInstance>;
@group(0) @binding(6) var<storage, read_write> mesh_args: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read_write> mesh_shadow_instances: array<MeshParticleInstance>;
@group(0) @binding(8) var<storage, read_write> mesh_bounds: array<atomic<i32>>;

const MESH_ARGS_WORDS: u32 = 5u;
const MESH_BOUNDS_WORDS: u32 = 8u;
const MESH_BOUNDS_SCALE: f32 = 16.0;
const MESH_BOUNDS_LIMIT: f32 = 1048576.0;

@compute @workgroup_size(64)
fn reset_mesh_draws(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= frame.world.y {
        return;
    }
    let base = id.x * MESH_ARGS_WORDS;
    atomicStore(&mesh_args[base], mesh_draws[id.x].mesh.x);
    atomicStore(&mesh_args[base + 1u], 0u);
    atomicStore(&mesh_args[base + 2u], 0u);
    atomicStore(&mesh_args[base + 3u], 0u);
    atomicStore(&mesh_args[base + 4u], 0u);
    let bounds = id.x * MESH_BOUNDS_WORDS;
    for (var axis = 0u; axis < 3u; axis += 1u) {
        atomicStore(&mesh_bounds[bounds + axis], 2147483647);
        atomicStore(&mesh_bounds[bounds + 3u + axis], -2147483647);
    }
    atomicStore(&mesh_bounds[bounds + 6u], 0);
    atomicStore(&mesh_bounds[bounds + 7u], 0);
}

fn measure(draw_index: u32, center: vec3<f32>, radius: f32) {
    let base = draw_index * MESH_BOUNDS_WORDS;
    let low = clamp((center - radius) * MESH_BOUNDS_SCALE, vec3<f32>(-MESH_BOUNDS_LIMIT), vec3<f32>(MESH_BOUNDS_LIMIT));
    let high = clamp((center + radius) * MESH_BOUNDS_SCALE, vec3<f32>(-MESH_BOUNDS_LIMIT), vec3<f32>(MESH_BOUNDS_LIMIT));
    atomicMin(&mesh_bounds[base], i32(floor(low.x)));
    atomicMin(&mesh_bounds[base + 1u], i32(floor(low.y)));
    atomicMin(&mesh_bounds[base + 2u], i32(floor(low.z)));
    atomicMax(&mesh_bounds[base + 3u], i32(ceil(high.x)));
    atomicMax(&mesh_bounds[base + 4u], i32(ceil(high.y)));
    atomicMax(&mesh_bounds[base + 5u], i32(ceil(high.z)));
}

fn mesh_particle_model(position: vec3<f32>, velocity: vec3<f32>, size: f32, rotation: f32) -> mat4x4<f32> {
    let across = cross(velocity, vec3<f32>(0.0, 1.0, 0.0));
    let length_squared = dot(across, across);
    let axis = select(vec3<f32>(1.0, 0.0, 0.0), across * inverseSqrt(length_squared), length_squared > 1e-20);
    let s = sin(rotation);
    let c = cos(rotation);
    let t = 1.0 - c;
    let k = max(size, 0.0);
    let x = axis.x;
    let y = axis.y;
    let z = axis.z;
    return mat4x4<f32>(
        vec4<f32>(t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0.0) * k,
        vec4<f32>(t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0.0) * k,
        vec4<f32>(t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0.0) * k,
        vec4<f32>(position, 1.0),
    );
}

@compute @workgroup_size(64)
fn write_mesh_instances(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
) {
    let draw_index = group.y;
    let draw = mesh_draws[draw_index];
    if id.x >= draw.ring.y {
        return;
    }
    let particle = pool[draw.ring.x + id.x];
    if !particle_alive(particle) {
        return;
    }
    let emitter_index = draw.ring.z;
    let emitter = emitters[emitter_index];
    let age = particle.position_age.w;
    let curve = sample_curves(emitter_index, age / particle.velocity_life.w, particle.shape.z);
    let size = max(emitter.size.x + emitter.size.z * age, 0.0) * curve.size;
    if emitter.color.a * curve.color.a <= 0.0 || size <= 0.0 {
        return;
    }
    var position = particle.position_age.xyz;
    var velocity = particle.velocity_life.xyz;
    if (emitter.options.x & EMITTER_LOCKED) != 0u {
        position = (emitter.frame * vec4<f32>(position, 1.0)).xyz;
        velocity = mat3x3<f32>(emitter.frame[0].xyz, emitter.frame[1].xyz, emitter.frame[2].xyz) * velocity;
    }
    let at = atomicAdd(&mesh_args[draw_index * MESH_ARGS_WORDS + 1u], 1u);
    var instance: MeshParticleInstance;
    instance.model = mesh_particle_model(position, velocity, size, particle.shape.x);
    instance.base_color = vec4<f32>(emitter.color.rgb * curve.color.rgb * emitter.flipbook.z, 1.0);
    instance.part_params = vec4<f32>(1.0, 1.0, 0.0, 0.0);
    instance.part_meta = vec4<u32>(1u, 0u, 0u, 0u);
    mesh_instances[draw.ring.w + at] = instance;

    let dt = frame.time.x;
    let next_age = age + dt;
    let next_curve = sample_curves(emitter_index, min(next_age / particle.velocity_life.w, 1.0), particle.shape.z);
    let next_size = max(emitter.size.x + emitter.size.z * next_age, 0.0) * next_curve.size;
    let next_position = position + velocity * dt + emitter.force.xyz * (0.5 * dt * dt);
    let next_velocity = velocity + emitter.force.xyz * dt;
    var shadow = instance;
    shadow.model = mesh_particle_model(next_position, next_velocity, next_size, particle.shape.x + particle.shape.y * dt);
    if next_age >= particle.velocity_life.w {
        shadow.model = mat4x4<f32>();
    }
    mesh_shadow_instances[draw.ring.w + at] = shadow;

    let radius = bitcast<f32>(draw.mesh.y);
    measure(draw_index, position, radius * size);
    measure(draw_index, next_position, radius * max(next_size, size));
    let speed = min(length(next_velocity) * MESH_BOUNDS_SCALE, MESH_BOUNDS_LIMIT);
    atomicMax(&mesh_bounds[draw_index * MESH_BOUNDS_WORDS + 6u], i32(ceil(speed)));
    atomicAdd(&mesh_bounds[draw_index * MESH_BOUNDS_WORDS + 7u], 1);
}
