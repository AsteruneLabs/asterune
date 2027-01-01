// Must match `SHADE_JOB_BYTES` in `render/post/reflections.rs`.
struct RtShadeJob {
    ids: vec4<u32>,
    position: vec3<f32>,
    reach: u32,
    object_pos: vec3<f32>,
    normal: u32,
    object_normal: u32,
    direction: u32,
    screen: vec2<u32>,
}

struct RtShadeTally {
    groups: vec3<u32>,
    count: atomic<u32>,
    first_row: u32,
    rows: u32,
}

struct RtShadeDispatch {
    groups: vec3<u32>,
    count: u32,
    first_row: u32,
}

@group(2) @binding(0) var<storage, read_write> rt_found_jobs: array<RtShadeJob>;
@group(2) @binding(1) var<storage, read_write> rt_tally: RtShadeTally;
@group(2) @binding(0) var<storage, read> rt_jobs: array<RtShadeJob>;
@group(2) @binding(1) var<storage, read> rt_dispatch: RtShadeDispatch;

const RT_JOB_GLOSSY: u32 = 0x80000000u;
const RT_SHADE_GROUP: u32 = 64u;
const RT_SUN_SHADOW_RAY: bool = true;

const RT_EVERY: u32 = 0u;
const RT_ALL_BUT_TURNS: u32 = 1u;
const RT_TURNS: u32 = 2u;

fn trace_texel(texel: vec2<i32>, job: ptr<function, RtShadeJob>, which: u32) -> bool {
    let size = vec2<u32>(textureDimensions(t_screen_depth));
    if any(vec2<u32>(texel) * u32(trace_scale()) >= size) {
        return false;
    }
    let source = ray_source(texel, size);
    if which != RT_EVERY && (which == RT_TURNS) != takes_turns(source) {
        return false;
    }
    if !source.traced {
        store_untraced(texel);
        return false;
    }
    if source.resting {
        store_resting(texel, source.surface, source.position);
        return false;
    }
    let surface = source.surface;
    let noise = reflection_noise(vec2<u32>(texel), 0u, 1u, takes_turns(source));
    let direction = lobe_direction(source.view, surface.normal, surface.roughness, noise);
    var reach = MISS_DISTANCE;
    let planar = planar_reflection(source.uv, source.position, surface.normal, direction, &reach);
    if planar.a >= 0.0 {
        store_traced_light(texel, held_to_peak(planar, source.glossy));
        store_traced_ray(texel, surface, reach, source.position);
        return false;
    }
    let origin = rt_reflection_origin(source.position, surface.normal, source.eye_distance);
    let found = rt_nearest(origin, direction, 0.0, RT_REACH, RT_MASK_ALL, 0u);
    if found.kind == RAY_QUERY_INTERSECTION_NONE {
        store_traced_light(texel, vec4<f32>(0.0));
        store_traced_ray(texel, surface, MISS_DISTANCE, source.position);
        return false;
    }
    let hit = rt_hit(found, origin, direction);
    store_traced_ray(texel, surface, hit.t, source.position);
    let screen = rt_screen_light(hit, size);
    if screen.a >= 1.0 {
        store_traced_light(texel, held_to_peak(vec4<f32>(min(screen.rgb, vec3<f32>(32.0)), 1.0), source.glossy));
        return false;
    }
    var place = bitcast<vec2<u32>>(hit.uv);
    if rt_instances[hit.instance].geometry.w == RT_GEOMETRY_TERRAIN {
        place = vec2<u32>(found.primitive_index, pack2x16unorm(found.barycentrics));
    }
    let footprint = rt_footprint(source.eye_distance, hit.t, surface.roughness, size);
    let shown = min(screen.rgb, vec3<f32>(HISTORY_DEPTH_LIMIT));
    *job = RtShadeJob(
        vec4<u32>(
            u32(texel.x) | (u32(texel.y) << 16u),
            hit.instance | select(0u, RT_JOB_GLOSSY, source.glossy),
            place,
        ),
        hit.position,
        pack2x16float(vec2<f32>(hit.t, footprint)),
        hit.object_pos,
        pack2x16unorm(octahedral_encode(hit.normal)),
        pack2x16unorm(octahedral_encode(hit.object_normal)),
        pack2x16unorm(octahedral_encode(direction)),
        vec2<u32>(pack2x16float(shown.rg), pack2x16float(vec2<f32>(shown.b, screen.a))),
    );
    return true;
}

var<workgroup> group_jobs: atomic<u32>;
var<workgroup> group_base: u32;

@compute @workgroup_size(8, 8, 1)
fn trace_rays(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    let texel = vec2<i32>(id.xy + vec2<u32>(0u, rt_tally.first_row));
    var job: RtShadeJob;
    let on_lattice = ray_share() > 1 && all(past_lattice(texel) == vec2<i32>(0));
    let left = trace_texel(texel, &job, select(RT_EVERY, RT_ALL_BUT_TURNS, on_lattice));
    leave_job(left, job, local);
}

@compute @workgroup_size(8, 8, 1)
fn trace_lattice(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    let phase = vec2<i32>(params.sampling.zw);
    var at = vec2<i32>(id.xy);
    if ray_share() == 2 {
        at = vec2<i32>(at.x * 2 + ((at.y + i32(rt_tally.first_row) + phase.x + phase.y) & 1), at.y);
    } else {
        at = at * 2 - phase;
    }
    var job: RtShadeJob;
    var left = false;
    if all(at >= vec2<i32>(0)) && at.y < i32(rt_tally.rows) {
        left = trace_texel(at + vec2<i32>(0, i32(rt_tally.first_row)), &job, RT_TURNS);
    }
    leave_job(left, job, local);
}

fn leave_job(left: bool, job: RtShadeJob, local: u32) {
    var slot = 0u;
    if left {
        slot = atomicAdd(&group_jobs, 1u);
    }
    workgroupBarrier();
    if local == 0u {
        let count = atomicLoad(&group_jobs);
        if count > 0u {
            group_base = atomicAdd(&rt_tally.count, count);
        }
    }
    let base = workgroupUniformLoad(&group_base);
    if left {
        rt_found_jobs[base + slot] = job;
    }
}

@compute @workgroup_size(1, 1, 1)
fn prepare_shade() {
    let count = atomicLoad(&rt_tally.count);
    rt_tally.groups = vec3<u32>((count + RT_SHADE_GROUP - 1u) / RT_SHADE_GROUP, 1u, 1u);
}

@compute @workgroup_size(64, 1, 1)
fn shade_hits(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= rt_dispatch.count {
        return;
    }
    let job = rt_jobs[id.x];
    let texel = vec2<i32>(vec2<u32>(job.ids.x & 0xffffu, job.ids.x >> 16u));
    let reach = unpack2x16float(job.reach);

    var hit = rt_miss();
    hit.hit = true;
    hit.t = reach.x;
    hit.position = job.position;
    hit.normal = octahedral_decode(unpack2x16unorm(job.normal));
    hit.object_pos = job.object_pos;
    hit.object_normal = octahedral_decode(unpack2x16unorm(job.object_normal));
    hit.instance = job.ids.y & ~RT_JOB_GLOSSY;
    hit.uv = bitcast<vec2<f32>>(job.ids.zw);
    if RT_HAS_TERRAIN {
        let record = rt_instances[hit.instance];
        if record.geometry.w == RT_GEOMETRY_TERRAIN {
            let first = record.geometry.y + job.ids.z * 3u;
            hit.corners = vec3<u32>(rt_indices[first], rt_indices[first + 1u], rt_indices[first + 2u])
                + vec3<u32>(record.geometry.x);
            let across = unpack2x16unorm(job.ids.w);
            hit.barycentric = vec3<f32>(1.0 - across.x - across.y, across);
        }
    }

    let shading = rt_shade(hit, octahedral_decode(unpack2x16unorm(job.direction)), reach.y);
    var light = shading.color;
    let shadow = shading.shadow;
    if RT_SUN_SHADOW_RAY && dot(shadow.light, shadow.light) > 0.0 {
        let blocker = rt_nearest(shadow.origin, shadow.toward, 0.0, shadow.reach, RT_MASK_ALL, RAY_FLAG_TERMINATE_ON_FIRST_HIT);
        if blocker.kind == RAY_QUERY_INTERSECTION_NONE {
            light += shadow.light;
        }
    }
    let screen = vec4<f32>(unpack2x16float(job.screen.x), unpack2x16float(job.screen.y));
    let color = min(mix(light, screen.rgb, screen.a), vec3<f32>(32.0));
    store_traced_light(texel, held_to_peak(vec4<f32>(color, 1.0), (job.ids.y & RT_JOB_GLOSSY) != 0u));
}
