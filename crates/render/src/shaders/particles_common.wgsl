struct GpuParticle {
    position_age: vec4<f32>,
    velocity_life: vec4<f32>,
    previous: vec4<f32>,
    shape: vec4<f32>,
    light: vec4<f32>,
    fog: vec4<f32>,
}

struct GpuEmitter {
    frame: mat4x4<f32>,
    previous_frame: mat4x4<f32>,
    spawn: vec4<f32>,
    direction: vec4<f32>,
    speed_life: vec4<f32>,
    size: vec4<f32>,
    color: vec4<f32>,
    rotation: vec4<f32>,
    force: vec4<f32>,
    inherit: vec4<f32>,
    parent_spin: vec4<f32>,
    collision: vec4<f32>,
    flipbook: vec4<f32>,
    ring: vec4<u32>,
    options: vec4<u32>,
    misc: vec4<f32>,
    extra: vec4<u32>,
    operator_params: array<vec4<f32>, 4>,
}

struct GpuAttractor {
    world_to_local: mat4x4<f32>,
    position_strength: vec4<f32>,
    extent_shape: vec4<f32>,
    falloff: vec4<f32>,
    axis: vec4<f32>,
}

struct GpuParticleFrame {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    fog_ray_to_clip: mat4x4<f32>,
    time: vec4<f32>,
    counts: vec4<u32>,
    fog: vec4<f32>,
    grid: vec4<u32>,
    eye: vec4<f32>,
    world: vec4<u32>,
}

const EMITTER_COLLISION_MASK: u32 = 3u;
const COLLISION_BOUNCE: u32 = 1u;
const COLLISION_DIE: u32 = 2u;
const COLLISION_STICK: u32 = 3u;
const EMITTER_ORIENTATION_SHIFT: u32 = 2u;
const EMITTER_FLIPBOOK_LAYOUT_SHIFT: u32 = 4u;
const EMITTER_FLIPBOOK_MODE_SHIFT: u32 = 6u;
const EMITTER_FLIPBOOK_START_RANDOM: u32 = 256u;
const EMITTER_LOCKED: u32 = 512u;
const EMITTER_SUB_ON_COLLISION: u32 = 1024u;
const EMITTER_LIT: u32 = 2048u;
const EMITTER_CURVE_SIZE: u32 = 4096u;
const EMITTER_CLEAR: u32 = 8192u;
const EMITTER_ATTRACTED: u32 = 16384u;
const EMITTER_BUOYANT: u32 = 32768u;
const EMITTER_WORLD_COLLIDE: u32 = 65536u;

const FRAME_DEPTH: u32 = 1u;
const FRAME_REALISTIC: u32 = 2u;
const FRAME_FOG_EMISSION: u32 = 4u;

const CURVE_SAMPLES: u32 = 32u;

fn particle_alive(particle: GpuParticle) -> bool {
    return particle.position_age.w >= 0.0 && particle.position_age.w < particle.velocity_life.w;
}

fn particle_life_fraction(particle: GpuParticle) -> f32 {
    return clamp(particle.position_age.w / max(particle.velocity_life.w, 1e-4), 0.0, 1.0);
}

fn particle_hash(value: u32) -> u32 {
    let state = value * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn particle_random(seed: u32, n: u32) -> f32 {
    return f32(particle_hash(seed ^ (n * 0x9e3779b9u)) >> 8u) / 16777216.0;
}


fn emitter_for(slot: u32) -> u32 {
    var low = 0u;
    var high = u32(frame.time.z);
    loop {
        if high - low <= 1u {
            break;
        }
        let middle = (low + high) / 2u;
        if emitters[middle].ring.x <= slot {
            low = middle;
        } else {
            high = middle;
        }
    }
    return low;
}

struct CurveSample {
    color: vec4<f32>,
    size: f32,
}

fn sample_curves(emitter: u32, t: f32, trajectory: f32) -> CurveSample {
    let position = clamp(t, 0.0, 1.0) * f32(CURVE_SAMPLES - 1u);
    let index = min(u32(floor(position)), CURVE_SAMPLES - 2u);
    let blend = position - f32(index);
    let base = emitter * CURVE_SAMPLES * 2u + index * 2u;
    let a0 = curves[base];
    let a1 = curves[base + 1u];
    let b0 = curves[base + 2u];
    let b1 = curves[base + 3u];
    let color = mix(a0.rgb, b0.rgb, blend);
    let alpha = mix(mix(a0.a, a1.x, trajectory), mix(b0.a, b1.x, trajectory), blend);
    let size = mix(mix(a1.y, a1.z, trajectory), mix(b1.y, b1.z, trajectory), blend);
    var sample: CurveSample;
    sample.color = vec4<f32>(color, alpha);
    sample.size = max(size, 0.0);
    return sample;
}

