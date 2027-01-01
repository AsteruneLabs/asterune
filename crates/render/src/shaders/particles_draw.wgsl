@group(1) @binding(1) var t_particle: texture_2d<f32>;
@group(1) @binding(2) var s_particle: sampler;

@group(2) @binding(0) var<uniform> frame: GpuParticleFrame;
@group(2) @binding(1) var<storage, read> pool: array<GpuParticle>;
@group(2) @binding(2) var<storage, read> emitters: array<GpuEmitter>;
@group(2) @binding(3) var<storage, read> curves: array<vec4<f32>>;

struct ParticleOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) fog: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) current_clip: vec4<f32>,
    @location(5) previous_clip: vec4<f32>,
}

fn collapsed() -> ParticleOut {
    var out: ParticleOut;
    out.clip_pos = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    return out;
}

fn flipbook_origin(frame_index: u32, grid: u32) -> vec2<f32> {
    return vec2<f32>(f32(frame_index % grid), f32(frame_index / grid)) / f32(grid);
}

@vertex
fn vs_particle(@builtin(vertex_index) corner: u32, @builtin(instance_index) slot: u32) -> ParticleOut {
    let particle = pool[slot];
    if !particle_alive(particle) {
        return collapsed();
    }
    let emitter_index = emitter_for(slot);
    let emitter = emitters[emitter_index];
    let age = particle.position_age.w;
    let life = particle.velocity_life.w;
    let t = age / life;
    let curve = sample_curves(emitter_index, t, particle.shape.z);
    let size = max(emitter.size.xy + emitter.size.zw * age, vec2<f32>(0.0)) * curve.size;
    let alpha = emitter.color.a * curve.color.a;
    if alpha <= 0.0 || max(size.x, size.y) <= 0.0 {
        return collapsed();
    }
    let locked = (emitter.options.x & EMITTER_LOCKED) != 0u;
    var position = particle.position_age.xyz;
    var velocity = particle.velocity_life.xyz;
    var previous = particle.previous.xyz;
    if locked {
        position = (emitter.frame * vec4<f32>(position, 1.0)).xyz;
        let rotation = mat3x3<f32>(emitter.frame[0].xyz, emitter.frame[1].xyz, emitter.frame[2].xyz);
        velocity = rotation * velocity;
    }
    let eye = frame.eye.xyz;
    var to_eye = eye - position;
    if dot(to_eye, to_eye) < 1e-8 {
        to_eye = vec3<f32>(0.0, 0.0, 1.0);
    }
    to_eye = normalize(to_eye);
    let shift = -to_eye * emitter.parent_spin.w;
    position += shift;
    previous += shift;

    let orientation = (emitter.options.x >> EMITTER_ORIENTATION_SHIFT) & 3u;
    var right = vec3<f32>(1.0, 0.0, 0.0);
    var up = vec3<f32>(0.0, 1.0, 0.0);
    let speed = length(velocity);
    let along = select(vec3<f32>(0.0, 1.0, 0.0), velocity / max(speed, 1e-6), speed > 1e-4);
    if orientation == 1u {
        let flat = vec3<f32>(to_eye.x, 0.0, to_eye.z);
        let facing = select(vec3<f32>(0.0, 0.0, 1.0), normalize(flat), dot(flat, flat) > 1e-8);
        right = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), facing));
        up = vec3<f32>(0.0, 1.0, 0.0);
    } else if orientation == 2u {
        up = along;
        var side = cross(up, to_eye);
        if dot(side, side) < 1e-8 {
            side = cross(up, vec3<f32>(1.0, 0.0, 0.0));
        }
        right = normalize(side);
    } else if orientation == 3u {
        var side = cross(along, vec3<f32>(0.0, 1.0, 0.0));
        if dot(side, side) < 1e-8 {
            side = cross(along, vec3<f32>(1.0, 0.0, 0.0));
        }
        right = normalize(side);
        up = normalize(cross(right, along));
    } else {
        var side = cross(vec3<f32>(0.0, 1.0, 0.0), to_eye);
        if dot(side, side) < 1e-8 {
            side = vec3<f32>(1.0, 0.0, 0.0);
        }
        right = normalize(side);
        up = cross(to_eye, right);
    }
    let roll = particle.shape.x;
    let rolled_right = right * cos(roll) + up * sin(roll);
    let rolled_up = up * cos(roll) - right * sin(roll);
    let corner_xy = vec2<f32>(f32(corner & 1u), f32(corner >> 1u)) * 2.0 - vec2<f32>(1.0);
    var extent = max(size, vec2<f32>(0.02)) * 0.5;
    var alpha_scale = 1.0;
    if frame.fog.z > 0.0 {
        let centre = camera.view_proj * vec4<f32>(position, 1.0);
        let probe = camera.view_proj * vec4<f32>(position + up * 0.01, 1.0);
        if centre.w > 1e-4 && probe.w > 1e-4 {
            let pixels_per_metre = length(probe.xy / probe.w - centre.xy / centre.w) * 50.0 * frame.fog.z;
            let smallest = 1.0 / max(pixels_per_metre, 1e-6);
            let grown = max(extent, vec2<f32>(smallest));
            alpha_scale = (extent.x * extent.y) / (grown.x * grown.y);
            extent = grown;
        }
    }
    let offset = rolled_right * (corner_xy.x * extent.x) + rolled_up * (corner_xy.y * extent.y);
    let world = position + offset;

    var out: ParticleOut;
    out.clip_pos = camera.view_proj * vec4<f32>(world, 1.0);
    out.current_clip = temporal.unjittered_view_proj * vec4<f32>(world, 1.0);
    out.previous_clip = temporal.previous_view_proj * vec4<f32>(previous + offset, 1.0);

    let sheet_layout = (emitter.options.x >> EMITTER_FLIPBOOK_LAYOUT_SHIFT) & 3u;
    let grid = 1u << sheet_layout;
    let frames = grid * grid;
    let mode = (emitter.options.x >> EMITTER_FLIPBOOK_MODE_SHIFT) & 3u;
    var first = 0u;
    var second = 0u;
    var blend = 0.0;
    if frames > 1u {
        let rate = particle.shape.w;
        let phase = particle.previous.w * f32(frames);
        if rate < 0.0 {
            first = min(u32(-1.0 - rate), frames - 1u);
            second = first;
        } else if mode == 1u {
            let position_in = min(t * f32(frames), f32(frames) - 0.001);
            first = u32(position_in);
            second = min(first + 1u, frames - 1u);
            blend = fract(position_in);
        } else if mode == 2u {
            let span = f32(frames - 1u);
            let travelled = (age * rate + phase) % (2.0 * span);
            let place = select(travelled, 2.0 * span - travelled, travelled > span);
            first = min(u32(place), frames - 1u);
            second = min(first + 1u, frames - 1u);
            blend = fract(place);
        } else {
            let place = age * rate + phase;
            first = u32(floor(place)) % frames;
            second = (first + 1u) % frames;
            blend = fract(place);
        }
    }
    let corner_uv = vec2<f32>(corner_xy.x * 0.5 + 0.5, 0.5 - corner_xy.y * 0.5) / f32(grid);
    out.uv = vec4<f32>(flipbook_origin(first, grid) + corner_uv, flipbook_origin(second, grid) + corner_uv);

    let emission = clamp(emitter.collision.w, 0.0, 1.0);
    let influence = clamp(emitter.collision.z, 0.0, 1.0) * (1.0 - emission);
    let lit = mix(vec3<f32>(1.0), particle.light.rgb, influence);
    out.color = vec4<f32>(emitter.color.rgb * curve.color.rgb * emitter.flipbook.z * lit, alpha * alpha_scale);
    out.fog = particle.fog;
    let soft = select(emitter.misc.y, clamp(max(size.x, size.y) * 0.35, 0.1, 4.0), emitter.misc.y <= 0.0);
    out.params = vec4<f32>(blend, emission, soft, out.current_clip.w);
    return out;
}

fn particle_coverage(in: ParticleOut) -> vec4<f32> {
    let first = textureSample(t_particle, s_particle, in.uv.xy);
    let second = textureSample(t_particle, s_particle, in.uv.zw);
    let texel = mix(first, second, in.params.x);
    var coverage = in.color.a * texel.a;
    if (frame.counts.y & FRAME_DEPTH) != 0u {
        let behind = screen_depth_texel(vec2<i32>(in.clip_pos.xy));
        if behind > 0.0 {
            let gap = screen_linear_depth(behind) - in.params.w;
            coverage *= clamp(gap / max(in.params.z, 1e-3), 0.0, 1.0);
        }
    }
    return vec4<f32>(in.color.rgb * texel.rgb, coverage);
}

fn blended_share(in: ParticleOut, sample: vec4<f32>) -> vec4<f32> {
    let a = sample.a;
    let blended = a * (1.0 - in.params.y);
    let color = sample.rgb * a * a * (1.0 - in.params.y) * in.fog.a + in.fog.rgb * blended;
    return vec4<f32>(color, blended);
}

fn added_share(in: ParticleOut, sample: vec4<f32>) -> vec3<f32> {
    let a = sample.a;
    return sample.rgb * a * a * in.params.y * in.fog.a;
}

@fragment
fn fs_blend(in: ParticleOut) -> @location(0) vec4<f32> {
    let sample = particle_coverage(in);
    let blended = blended_share(in, sample);
    return vec4<f32>(blended.rgb + added_share(in, sample), blended.a);
}

@fragment
fn fs_additive(in: ParticleOut) -> @location(0) vec4<f32> {
    let sample = particle_coverage(in);
    return vec4<f32>(added_share(in, sample), 0.0);
}

struct ParticleOit {
    @location(0) accumulated: vec4<f32>,
    @location(1) revealage: vec4<f32>,
}

@fragment
fn fs_oit(in: ParticleOut) -> ParticleOit {
    let sample = particle_coverage(in);
    let blended = blended_share(in, sample);
    let depth = max(in.params.w, 0.0);
    let weight = clamp(
        10.0 / (1e-5 + pow(depth / 5.0, 2.0) + pow(depth / 200.0, 6.0)),
        1e-2,
        3e3,
    );
    var out: ParticleOit;
    out.accumulated = vec4<f32>(blended.rgb, blended.a) * weight;
    out.revealage = vec4<f32>(blended.a);
    return out;
}

@fragment
fn fs_motion(in: ParticleOut) -> @location(0) vec4<f32> {
    let sample = particle_coverage(in);
    var motion = vec2<f32>(0.0);
    if in.current_clip.w > 0.0 && in.previous_clip.w > 0.0 {
        motion = (in.current_clip.xy / in.current_clip.w - in.previous_clip.xy / in.previous_clip.w)
            * temporal.motion_scale.xy;
    }
    return vec4<f32>(motion, 0.0, clamp(sample.a * 1.5, 0.0, 1.0));
}

@fragment
fn fs_distance(in: ParticleOut) -> @location(0) f32 {
    let sample = particle_coverage(in);
    let solid = sample.a > 0.35 && in.current_clip.w > 0.0;
    return select(65504.0, min(in.current_clip.w, 64992.0), solid);
}
