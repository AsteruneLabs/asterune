struct SubSpawn {
    position: vec4<f32>,
    velocity: vec4<f32>,
}

struct SubQueue {
    count: atomic<u32>,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    heads: array<atomic<u32>, 1024>,
    records: array<SubSpawn>,
}

struct GpuAttractors {
    attractors: array<GpuAttractor, 32>,
}

@group(1) @binding(0) var<uniform> frame: GpuParticleFrame;
@group(1) @binding(1) var<storage, read_write> pool: array<GpuParticle>;
@group(1) @binding(2) var<storage, read> emitters: array<GpuEmitter>;
@group(1) @binding(3) var<storage, read> curves: array<vec4<f32>>;
@group(1) @binding(4) var<uniform> attractors: GpuAttractors;
@group(1) @binding(5) var<storage, read_write> sub_queue: SubQueue;
@group(1) @binding(6) var<storage, read_write> emission_grid: array<atomic<u32>>;

struct GpuParticleCollider {
    world_to_local: mat4x4<f32>,
    half_shape: vec4<f32>,
}

struct GpuParticleColliders {
    colliders: array<GpuParticleCollider, 64>,
}

@group(1) @binding(7) var<uniform> world_colliders: GpuParticleColliders;

struct ParticleState {
    position: vec3<f32>,
    velocity: vec3<f32>,
    age: f32,
    lifetime: f32,
    random: f32,
    dt: f32,
    time: f32,
    size: f32,
}

var<private> operator_emitter: u32;

fn param(i: u32) -> vec4<f32> {
    return emitters[operator_emitter].operator_params[min(i, 3u)];
}

fn time() -> f32 {
    return frame.time.y;
}

fn particle_operator(index: u32, particle: ParticleState) -> ParticleState {
    return particle;
}

fn cone_direction(axis: vec3<f32>, spread: f32, u: f32, v: f32) -> vec3<f32> {
    let cos_theta = 1.0 - u * (1.0 - cos(clamp(spread, 0.0, 3.14159265)));
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    let azimuth = v * 6.2831853;
    let local = vec3<f32>(sin_theta * cos(azimuth), cos_theta, sin_theta * sin(azimuth));
    let unit = select(vec3<f32>(0.0, 1.0, 0.0), normalize(axis), dot(axis, axis) > 1e-8);
    var tangent = cross(unit, vec3<f32>(0.0, 1.0, 0.0));
    if abs(unit.y) >= 0.99 {
        tangent = cross(unit, vec3<f32>(1.0, 0.0, 0.0));
    }
    tangent = normalize(tangent);
    let bitangent = normalize(cross(tangent, unit));
    return normalize(tangent * local.x + unit * local.y + bitangent * local.z);
}

fn emitter_flag(emitter: GpuEmitter, flag: u32) -> bool {
    return (emitter.options.x & flag) != 0u;
}

fn world_position(emitter: GpuEmitter, local: vec3<f32>) -> vec3<f32> {
    if emitter_flag(emitter, EMITTER_LOCKED) {
        return (emitter.frame * vec4<f32>(local, 1.0)).xyz;
    }
    return local;
}

fn born(emitter: GpuEmitter, seed: u32) -> GpuParticle {
    var particle: GpuParticle;
    let spread = emitter.direction.w;
    var direction_local = cone_direction(emitter.direction.xyz, spread, particle_random(seed, 0u), particle_random(seed, 1u));
    var offset = vec3<f32>(0.0);
    let surface_points = emitter.extra.z;
    if surface_points > 0u {
        let pick = min(u32(particle_random(seed, 13u) * f32(surface_points)), surface_points - 1u);
        let at = emitter.extra.y + pick * 2u;
        offset = curves[at].xyz;
        direction_local = cone_direction(curves[at + 1u].xyz, spread, particle_random(seed, 0u), particle_random(seed, 1u));
    } else if emitter.spawn.w > 0.0 {
        let shell = vec3<f32>(particle_random(seed, 2u), particle_random(seed, 3u), particle_random(seed, 4u)) * 2.0 - vec3<f32>(1.0);
        offset = select(vec3<f32>(0.0, 1.0, 0.0), normalize(shell), dot(shell, shell) > 1e-6)
            * emitter.spawn.w;
    } else {
        offset = (vec3<f32>(particle_random(seed, 2u), particle_random(seed, 3u), particle_random(seed, 4u)) * 2.0 - vec3<f32>(1.0))
            * emitter.spawn.xyz;
    }
    let speed = mix(emitter.speed_life.x, emitter.speed_life.y, particle_random(seed, 5u));
    let life = max(mix(emitter.speed_life.z, emitter.speed_life.w, particle_random(seed, 6u)), 0.01);
    let locked = emitter_flag(emitter, EMITTER_LOCKED);
    let rotation = mat3x3<f32>(emitter.frame[0].xyz, emitter.frame[1].xyz, emitter.frame[2].xyz);
    var position = offset;
    var direction = direction_local;
    var velocity = vec3<f32>(0.0);
    if !locked {
        position = (emitter.frame * vec4<f32>(offset, 1.0)).xyz;
        direction = normalize(rotation * direction_local);
        let lever = position - emitter.frame[3].xyz;
        velocity = emitter.inherit.xyz + cross(emitter.parent_spin.xyz, lever);
    }
    velocity += direction * speed + vec3<f32>(0.0, emitter.inherit.w, 0.0);
    particle.position_age = vec4<f32>(position, 0.0);
    particle.velocity_life = vec4<f32>(velocity, life);
    let spin = mix(emitter.rotation.z, emitter.rotation.w, particle_random(seed, 7u));
    let turned = mix(emitter.rotation.x, emitter.rotation.y, particle_random(seed, 8u));
    let mode = (emitter.options.x >> EMITTER_FLIPBOOK_MODE_SHIFT) & 3u;
    let sheet_layout = (emitter.options.x >> EMITTER_FLIPBOOK_LAYOUT_SHIFT) & 3u;
    let frames = f32(1u << (sheet_layout * 2u));
    var rate = mix(emitter.flipbook.x, emitter.flipbook.y, particle_random(seed, 9u));
    if mode == 3u {
        rate = -1.0 - floor(particle_random(seed, 10u) * frames);
    }
    var phase = 0.0;
    if emitter_flag(emitter, EMITTER_FLIPBOOK_START_RANDOM) {
        phase = particle_random(seed, 11u);
    }
    particle.shape = vec4<f32>(turned, spin, particle_random(seed, 12u), rate);
    particle.light = vec4<f32>(1.0, 1.0, 1.0, 0.0);
    let world = world_position(emitter, position);
    particle.previous = vec4<f32>(world, phase);
    particle.fog = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    return particle;
}

fn stuck(particle: GpuParticle) -> bool {
    return particle.light.w > 0.5;
}

struct DepthPoint {
    position: vec3<f32>,
    valid: bool,
}

fn depth_point(uv: vec2<f32>) -> DepthPoint {
    var point: DepthPoint;
    let depth = screen_depth_nearest(uv);
    point.valid = depth > 0.0;
    let ndc = screen_ndc(uv);
    let world = frame.inverse_view_proj * vec4<f32>(ndc, depth, 1.0);
    point.position = world.xyz / world.w;
    return point;
}

struct Contact {
    hit: bool,
    normal: vec3<f32>,
    depth: f32,
}

fn depth_contact(position: vec3<f32>, radius: f32, reach: f32) -> Contact {
    var contact: Contact;
    contact.hit = false;
    let clip = frame.view_proj * vec4<f32>(position, 1.0);
    if clip.w <= 0.0 {
        return contact;
    }
    let ndc = clip.xyz / clip.w;
    if any(abs(ndc.xy) > vec2<f32>(1.0)) {
        return contact;
    }
    let uv = screen_uv(ndc.xy);
    let center = depth_point(uv);
    if !center.valid {
        return contact;
    }
    let texel = 1.0 / screen_depth_size();
    let right = depth_point(uv + vec2<f32>(texel.x, 0.0));
    let left = depth_point(uv - vec2<f32>(texel.x, 0.0));
    let down = depth_point(uv + vec2<f32>(0.0, texel.y));
    let up = depth_point(uv - vec2<f32>(0.0, texel.y));
    var dx = right.position - center.position;
    if !right.valid || (left.valid && length(center.position - left.position) < length(dx)) {
        dx = center.position - left.position;
    }
    var dy = down.position - center.position;
    if !down.valid || (up.valid && length(center.position - up.position) < length(dy)) {
        dy = center.position - up.position;
    }
    var normal = cross(dy, dx);
    if dot(normal, normal) < 1e-12 {
        return contact;
    }
    normal = normalize(normal);
    let to_camera = camera.camera_pos.xyz - center.position;
    if dot(normal, to_camera) < 0.0 {
        normal = -normal;
    }
    let height = dot(position - center.position, normal);
    if height > radius || height < -reach {
        return contact;
    }
    contact.hit = true;
    contact.normal = normal;
    contact.depth = radius - height;
    return contact;
}

fn world_contact(position: vec3<f32>, radius: f32) -> Contact {
    var contact: Contact;
    contact.hit = false;
    let count = min(frame.world.x, 64u);
    for (var index = 0u; index < count; index += 1u) {
        let collider = world_colliders.colliders[index];
        let local = (collider.world_to_local * vec4<f32>(position, 1.0)).xyz;
        var distance = 0.0;
        var normal = vec3<f32>(0.0, 1.0, 0.0);
        if collider.half_shape.w > 0.5 {
            let length_from = length(local);
            distance = length_from - collider.half_shape.x;
            if length_from > 1e-5 {
                normal = local / length_from;
            }
        } else {
            let q = abs(local) - collider.half_shape.xyz;
            let outside = max(q, vec3<f32>(0.0));
            distance = length(outside) + min(max(q.x, max(q.y, q.z)), 0.0);
            if dot(outside, outside) > 1e-10 {
                normal = normalize(outside * sign(local));
            } else if q.x >= q.y && q.x >= q.z {
                normal = vec3<f32>(sign(local.x), 0.0, 0.0);
            } else if q.y >= q.z {
                normal = vec3<f32>(0.0, sign(local.y), 0.0);
            } else {
                normal = vec3<f32>(0.0, 0.0, sign(local.z));
            }
        }
        let depth = radius - distance;
        if depth > 0.0 && (!contact.hit || depth > contact.depth) {
            let rotation = mat3x3<f32>(
                collider.world_to_local[0].xyz,
                collider.world_to_local[1].xyz,
                collider.world_to_local[2].xyz,
            );
            contact.hit = true;
            contact.normal = normalize(transpose(rotation) * normal);
            contact.depth = depth;
        }
    }
    return contact;
}

fn queue_sub_spawn(emitter: GpuEmitter, position: vec3<f32>, velocity: vec3<f32>) {
    let child = emitter.options.z;
    if child == 0u || emitter.options.w == 0u {
        return;
    }
    let slot = atomicAdd(&sub_queue.count, 1u);
    if slot >= frame.counts.z {
        return;
    }
    sub_queue.records[slot].position = vec4<f32>(position, bitcast<f32>(child - 1u));
    sub_queue.records[slot].velocity = vec4<f32>(velocity, f32(emitter.options.w));
}

fn emit_into_fog(position: vec3<f32>, radiance: vec3<f32>, size: f32) {
    let offset = position - camera.camera_pos.xyz;
    let distance = length(offset);
    let reach = frame.fog.x;
    if distance < 0.5 || distance >= reach {
        return;
    }
    let clip = frame.fog_ray_to_clip * vec4<f32>(offset / distance, 1.0);
    if clip.w <= 0.0 {
        return;
    }
    let ndc = clip.xy / clip.w;
    if any(abs(ndc) >= vec2<f32>(1.0)) {
        return;
    }
    let grid = frame.grid.xyz;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let w = sqrt(distance / reach);
    let place = vec3<f32>(uv, w) * vec3<f32>(grid) - vec3<f32>(0.5);
    let base = floor(place);
    let blend = place - base;
    let slices = f32(grid.z);
    let k = clamp(floor(w * slices), 0.0, slices - 1.0);
    let depth = reach * (2.0 * k + 1.0) / (slices * slices);
    let solid_angle = (2.0 / max(frame.fog_ray_to_clip[0][0], 1e-4))
        * (2.0 / max(frame.fog_ray_to_clip[1][1], 1e-4)) / f32(grid.x * grid.y);
    let volume = max(distance * distance * solid_angle * depth, 1e-3);
    let density = radiance * (size * size * frame.fog.y / volume);
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let offset = vec3<f32>(f32(corner & 1u), f32((corner >> 1u) & 1u), f32(corner >> 2u));
        let cell = base + offset;
        if any(cell < vec3<f32>(0.0)) || any(cell >= vec3<f32>(grid)) {
            continue;
        }
        let weight = select(1.0 - blend, blend, offset > vec3<f32>(0.5));
        let share = weight.x * weight.y * weight.z;
        if share <= 0.0 {
            continue;
        }
        let at = vec3<u32>(cell);
        let index = ((at.z * grid.y + at.y) * grid.x + at.x) * 3u;
        let fixed = vec3<u32>(clamp(density * share * 1024.0, vec3<f32>(0.0), vec3<f32>(1.0e6)));
        atomicAdd(&emission_grid[index], fixed.x);
        atomicAdd(&emission_grid[index + 1u], fixed.y);
        atomicAdd(&emission_grid[index + 2u], fixed.z);
    }
}

@compute @workgroup_size(64)
fn simulate(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x + id.y * 65535u * 64u;
    if slot >= frame.counts.x || u32(frame.time.z) == 0u {
        return;
    }
    let emitter_index = emitter_for(slot);
    let emitter = emitters[emitter_index];
    let ring = emitter.ring;
    if slot < ring.x || slot - ring.x >= ring.y {
        return;
    }
    var particle = pool[slot];
    if emitter_flag(emitter, EMITTER_CLEAR) {
        particle.position_age.w = -1.0;
    }
    let local_slot = slot - ring.x;
    let birth = (local_slot + ring.y - ring.z % ring.y) % ring.y;
    let seed = particle_hash(emitter.options.y ^ (birth * 0x85ebca6bu));
    var fresh = false;
    if birth < ring.w {
        particle = born(emitter, seed);
        fresh = true;
    } else if !particle_alive(particle) {
        particle.position_age.w = -1.0;
        pool[slot] = particle;
        return;
    }
    let dt = frame.time.x;
    let locked = emitter_flag(emitter, EMITTER_LOCKED);
    if !fresh {
        var previous_world = particle.position_age.xyz;
        if locked {
            previous_world = (emitter.previous_frame * vec4<f32>(particle.position_age.xyz, 1.0)).xyz;
        }
        particle.previous = vec4<f32>(previous_world, particle.previous.w);
    }
    var position = particle.position_age.xyz;
    var velocity = particle.velocity_life.xyz;
    let life = particle.velocity_life.w;
    let was_alive = particle.position_age.w < life;
    var age = particle.position_age.w + select(dt, 0.0, fresh);
    var collided = false;
    var died_by_collision = false;
    let size_now = sample_curves(emitter_index, age / life, particle.shape.z).size
        * max(emitter.size.x + emitter.size.z * age, 0.0);
    if !stuck(particle) && !fresh {
        var acceleration = emitter.force.xyz;
        if locked {
            let rotation = mat3x3<f32>(emitter.frame[0].xyz, emitter.frame[1].xyz, emitter.frame[2].xyz);
            acceleration = transpose(rotation) * acceleration;
        }
        if emitter_flag(emitter, EMITTER_ATTRACTED) && !locked {
            let count = u32(frame.time.w);
            for (var index = 0u; index < count; index += 1u) {
                let attractor = attractors.attractors[index];
                let offset = position - attractor.position_strength.xyz;
                let local = (attractor.world_to_local * vec4<f32>(position, 1.0)).xyz;
                var distance = 0.0;
                if attractor.extent_shape.w > 0.5 {
                    let scaled = abs(local / max(attractor.extent_shape.xyz, vec3<f32>(1e-4)));
                    distance = max(scaled.x, max(scaled.y, scaled.z));
                } else {
                    distance = length(offset) / max(attractor.extent_shape.x, 1e-4);
                }
                if distance > 1.0 {
                    continue;
                }
                let amount = pow(max(1.0 - distance, 0.0), max(attractor.falloff.x, 0.0));
                let away = select(vec3<f32>(0.0), normalize(offset), dot(offset, offset) > 1e-8);
                let direction = mix(away, attractor.axis.xyz, clamp(attractor.falloff.y, 0.0, 1.0));
                let unit = select(vec3<f32>(0.0), normalize(direction), dot(direction, direction) > 1e-8);
                acceleration -= unit * amount * attractor.position_strength.w;
            }
        }
        position += velocity * dt + acceleration * (0.5 * dt * dt);
        velocity += acceleration * dt;
        velocity *= exp2(-emitter.force.w * dt);
        if emitter_flag(emitter, EMITTER_BUOYANT) {
            velocity.y += dt * 0.8;
        }
        particle.shape.x += particle.shape.y * dt;

        if emitter.extra.x != 0u {
            operator_emitter = emitter_index;
            let state = particle_operator(
                emitter.extra.x,
                ParticleState(position, velocity, age, life, particle.shape.z, dt, frame.time.y, size_now),
            );
            position = state.position;
            velocity = state.velocity;
            age = max(state.age, 0.0);
        }

        let mode = emitter.options.x & EMITTER_COLLISION_MASK;
        let world_collide = emitter_flag(emitter, EMITTER_WORLD_COLLIDE) && frame.world.x > 0u;
        if mode != 0u && !locked && ((frame.counts.y & FRAME_DEPTH) != 0u || world_collide) && age < life {
            let radius = max(size_now * 0.25, 0.05);
            let reach = max(length(velocity) * dt * 2.0, 0.5);
            var contact: Contact;
            contact.hit = false;
            if (frame.counts.y & FRAME_DEPTH) != 0u {
                contact = depth_contact(position, radius, reach);
            }
            if world_collide {
                let solid = world_contact(position, radius);
                if solid.hit && (!contact.hit || solid.depth > contact.depth) {
                    contact = solid;
                }
            }
            if contact.hit {
                let response = dot(contact.normal, velocity);
                if response < 0.0 || contact.depth > 0.0 {
                    collided = true;
                    position += contact.normal * max(contact.depth, 0.0);
                    if mode == COLLISION_DIE {
                        age = life;
                        died_by_collision = true;
                    } else if mode == COLLISION_STICK {
                        velocity = vec3<f32>(0.0);
                        particle.light.w = 1.0;
                    } else if response < 0.0 {
                        let bounce = emitter.collision.x;
                        let friction = emitter.collision.y;
                        velocity -= contact.normal * response;
                        velocity = mix(velocity, vec3<f32>(0.0), clamp(friction, 0.0, 1.0));
                        let trigger = step(2.0 / clamp(bounce + 1.0, 1.0, 2.0), abs(response));
                        velocity -= contact.normal * response * bounce * trigger;
                    }
                }
            }
        }
    }
    particle.position_age = vec4<f32>(position, age);
    particle.velocity_life = vec4<f32>(velocity, life);
    let world = world_position(emitter, position);

    let on_collision = emitter_flag(emitter, EMITTER_SUB_ON_COLLISION);
    let dying = was_alive && age >= life;
    if (dying && !on_collision) || (collided && on_collision) {
        var world_velocity = velocity;
        if locked {
            let rotation = mat3x3<f32>(emitter.frame[0].xyz, emitter.frame[1].xyz, emitter.frame[2].xyz);
            world_velocity = rotation * velocity;
        }
        queue_sub_spawn(emitter, world, world_velocity);
    }
    if age >= life {
        particle.position_age.w = -1.0;
        pool[slot] = particle;
        return;
    }

    if emitter_flag(emitter, EMITTER_LIT) && (frame.counts.y & FRAME_REALISTIC) != 0u {
        particle.light = vec4<f32>(particle_light(world), particle.light.w);
    } else {
        particle.light = vec4<f32>(vec3<f32>(1.0), particle.light.w);
    }
    let inscatter = apply_atmosphere(vec3<f32>(0.0), world);
    let through = apply_atmosphere(vec3<f32>(1.0), world) - inscatter;
    particle.fog = vec4<f32>(inscatter, clamp(dot(through, vec3<f32>(1.0 / 3.0)), 0.0, 1.0));

    if emitter.flipbook.w > 0.0 && (frame.counts.y & FRAME_FOG_EMISSION) != 0u {
        let curve = sample_curves(emitter_index, age / life, particle.shape.z);
        let radiance = emitter.color.rgb * curve.color.rgb * emitter.flipbook.z
            * (emitter.color.a * curve.color.a) * emitter.flipbook.w;
        emit_into_fog(world, radiance, size_now);
    }
    pool[slot] = particle;
}

@compute @workgroup_size(64)
fn sub_spawn(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = min(atomicLoad(&sub_queue.count), frame.counts.z);
    if id.x >= count {
        return;
    }
    let record = sub_queue.records[id.x];
    let child = bitcast<u32>(record.position.w);
    if child >= u32(frame.time.z) {
        return;
    }
    let emitter = emitters[child];
    let ring = emitter.ring;
    if ring.y == 0u {
        return;
    }
    let births = u32(record.velocity.w);
    let first = atomicAdd(&sub_queue.heads[child], births);
    let at = bitcast<vec3<u32>>(record.position.xyz);
    let origin = particle_hash(at.x ^ particle_hash(at.y ^ particle_hash(at.z)));
    for (var n = 0u; n < births; n += 1u) {
        let slot = ring.x + (first + n) % ring.y;
        let seed = particle_hash(emitter.options.y ^ particle_hash(origin + n + 0x51ed27u));
        var particle = born(emitter, seed);
        let offset = particle.position_age.xyz - emitter.frame[3].xyz;
        let position = record.position.xyz + select(offset, vec3<f32>(0.0), emitter_flag(emitter, EMITTER_LOCKED));
        particle.position_age = vec4<f32>(position, 0.0);
        let inherited = record.velocity.xyz * emitter.misc.x;
        particle.velocity_life = vec4<f32>(particle.velocity_life.xyz + inherited, particle.velocity_life.w);
        particle.previous = vec4<f32>(position, particle.previous.w);
        particle.fog = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        pool[slot] = particle;
    }
}
