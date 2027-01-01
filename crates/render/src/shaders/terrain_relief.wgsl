// Must match `ReliefUniform` in `render/terrain/relief.rs`.
struct Relief {
    view_proj: mat4x4<f32>,
}

// Up to 64 triangles of one chunk. Must match `Job` in
// `render/terrain/relief.rs`.
struct Job {
    chunk: vec4<f32>,
    morph: vec2<f32>,
    first: u32,
    base: u32,
    triangles: u32,
    pad_a: u32,
    pad_b: u32,
    pad_c: u32,
}

// Must match `wgpu::util::DrawIndexedIndirectArgs`.
struct Draw {
    index_count: u32,
    instance_count: atomic<u32>,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

struct Vertex {
    words: array<u32, 8>,
}

// Must match `PATCH_ATTRIBUTES` in `render/terrain/relief.rs`.
struct Patch {
    words: array<u32, 20>,
}

@group(0) @binding(0) var<uniform> relief: Relief;
@group(0) @binding(1) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(2) var<storage, read> indices: array<u32>;
@group(0) @binding(3) var<storage, read> jobs: array<Job>;
@group(0) @binding(4) var<storage, read_write> draws: array<Draw, 5>;
@group(0) @binding(5) var<storage, read_write> patches: array<Patch>;

// Must match `ROOM` in `render/terrain/relief.rs`.
var<private> ROOM: array<u32, 4> = array<u32, 4>(65536u, 32768u, 16384u, 8192u);

fn room(cut: u32) -> u32 {
    if cut == 0u {
        return arrayLength(&patches) - ROOM[0] - ROOM[1] - ROOM[2] - ROOM[3];
    }
    return ROOM[cut - 1u];
}

struct Corner {
    place: vec3<f32>,
    normal: vec3<f32>,
    shares: vec4<f32>,
    traits: vec2<f32>,
    depth: f32,
}

fn corner(job: Job, index: u32, materials: ptr<function, u32>) -> Corner {
    let at = job.first + index;
    let word = indices[at / 2u];
    let v = vertices[job.base + ((word >> (16u * (at % 2u))) & 0xffffu)].words;
    var in: TerrainVertIn;
    in.place = vec4<u32>(v[0] & 0xffffu, v[0] >> 16u, v[1] & 0xffffu, v[1] >> 16u);
    in.parent = v[2];
    in.normal = unpack2x16snorm(v[3]);
    in.parent_normal = unpack2x16snorm(v[4]);
    in.materials = unpack4xU8(v[5]);
    in.shares = unpack4x8unorm(v[6]);
    in.traits = unpack4x8unorm(v[7]);
    in.chunk = job.chunk;
    in.morph = job.morph;
    *materials = v[5];
    let place = terrain_place(in);
    let morph = terrain_morph(place, terrain_look.eye.xyz, in.morph);
    var out: Corner;
    out.place = terrain_moved(in, place, morph);
    out.normal = normalize(terrain_faces(in, morph));
    out.shares = terrain_shares(in, morph);
    out.traits = mix(in.traits.xy, in.traits.zw, morph);
    out.depth = terrain_depth(in.materials, out.shares);
    return out;
}

fn halvings(a: Corner, b: Corner) -> u32 {
    let eye = terrain_look.eye.xyz;
    if max(distance(a.place, eye), distance(b.place, eye)) >= terrain_look.params.z {
        return 0u;
    }
    let away = distance((a.place + b.place) * 0.5, eye);
    let side = terrain_relief_side(away);
    if max(a.depth, b.depth) * terrain_relief_share(away) < side * 0.2 {
        return 0u;
    }
    return u32(clamp(round(log2(distance(a.place, b.place) / side)), 0.0, 4.0));
}

fn seen(a: Corner, b: Corner, c: Corner) -> bool {
    let center = (a.place + b.place + c.place) / 3.0;
    let radius = max(distance(center, a.place), max(distance(center, b.place), distance(center, c.place)))
        + max(a.depth, max(b.depth, c.depth));
    let rows = transpose(relief.view_proj);
    var planes = array<vec4<f32>, 4>(rows[3] + rows[0], rows[3] - rows[0], rows[3] + rows[1], rows[3] - rows[1]);
    for (var i = 0; i < 4; i++) {
        if dot(planes[i], vec4<f32>(center, 1.0)) < -radius * length(planes[i].xyz) {
            return false;
        }
    }
    let to_eye = normalize(terrain_look.eye.xyz - center);
    return max(dot(a.normal, to_eye), max(dot(b.normal, to_eye), dot(c.normal, to_eye))) > -0.5;
}

fn pack_normal(n: vec3<f32>) -> u32 {
    let flat_ = n / (abs(n.x) + abs(n.y) + abs(n.z));
    let side = select(vec2<f32>(-1.0), vec2<f32>(1.0), flat_.xy >= vec2<f32>(0.0));
    return pack2x16snorm(flat_.xy + side * max(-flat_.z, 0.0));
}

@compute @workgroup_size(64)
fn cs_relief(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) triangle: u32) {
    let job = jobs[group.x];
    if triangle >= job.triangles {
        return;
    }
    var materials: u32;
    var corners = array<Corner, 3>(
        corner(job, triangle * 3u, &materials),
        corner(job, triangle * 3u + 1u, &materials),
        corner(job, triangle * 3u + 2u, &materials),
    );
    if !seen(corners[0], corners[1], corners[2]) {
        return;
    }
    var edges = vec3<u32>(
        halvings(corners[0], corners[1]),
        halvings(corners[1], corners[2]),
        halvings(corners[2], corners[0]),
    );
    var cut = max(edges.x, max(edges.y, edges.z));
    var at = atomicAdd(&draws[cut].instance_count, 1u);
    if at >= room(cut) {
        atomicSub(&draws[cut].instance_count, 1u);
        cut = 0u;
        edges = vec3<u32>(0u);
        at = atomicAdd(&draws[0].instance_count, 1u);
        if at >= room(0u) {
            atomicSub(&draws[0].instance_count, 1u);
            return;
        }
    }
    for (var before = 0u; before < cut; before++) {
        at += room(before);
    }
    var made: Patch;
    let origin = terrain_relief_origin();
    for (var i = 0u; i < 3u; i++) {
        let place = bitcast<vec3<u32>>(corners[i].place - origin);
        made.words[i * 3u] = place.x;
        made.words[i * 3u + 1u] = place.y;
        made.words[i * 3u + 2u] = place.z;
        made.words[9u + i] = pack_normal(corners[i].normal);
        made.words[12u + i] = pack4x8unorm(corners[i].shares);
        made.words[15u + i] = pack2x16unorm(corners[i].traits);
    }
    made.words[18] = materials;
    made.words[19] = edges.x | (edges.y << 8u) | (edges.z << 16u);
    patches[at] = made;
}
