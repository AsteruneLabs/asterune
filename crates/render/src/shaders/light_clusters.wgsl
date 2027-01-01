struct GpuLocalLight { data: mat4x4<f32>, axis: vec4<f32>, extra: vec4<f32> }
struct LightNode { low: vec3<f32>, light: u32, high: vec3<f32>, escape: u32 }

struct ClusterFrame {
    inverse_view_proj: mat4x4<f32>,
    projection: vec4<f32>,
    eye: vec4<f32>,
    depth_row: vec4<f32>,
}

const CLUSTER_TILES_X: u32 = 16u;
const CLUSTER_TILES_Y: u32 = 9u;
const CLUSTER_SLICES: u32 = 24u;
const CLUSTER_COUNT: u32 = 3456u;
const LIGHT_CLUSTER_CAPACITY: u32 = 128u;
const CLUSTER_OVERFLOWED: u32 = 0xffffffffu;
const CLUSTER_NEAR: f32 = 0.14;
const CLUSTER_FAR: f32 = 560.0;

@group(0) @binding(0) var<uniform> clusters_frame: ClusterFrame;
@group(0) @binding(1) var<storage, read> lights: array<GpuLocalLight>;
@group(0) @binding(2) var<storage, read_write> clusters: array<u32>;
@group(0) @binding(3) var<storage, read> tree: array<LightNode>;

fn slice_distance(slice: f32) -> f32 {
    return CLUSTER_NEAR * pow(CLUSTER_FAR / CLUSTER_NEAR, slice / f32(CLUSTER_SLICES));
}

fn unproject(ndc: vec2<f32>, distance: f32) -> vec3<f32> {
    let depth = clusters_frame.projection.y / distance - clusters_frame.projection.x;
    let world = clusters_frame.inverse_view_proj * vec4<f32>(ndc, depth, 1.0);
    return world.xyz / world.w;
}

fn side_plane(first: vec2<f32>, second: vec2<f32>, inside: vec3<f32>) -> vec4<f32> {
    let eye = clusters_frame.eye.xyz;
    let a = unproject(first, 1.0) - eye;
    let b = unproject(second, 1.0) - eye;
    var normal = normalize(cross(a, b));
    if dot(normal, inside - eye) < 0.0 {
        normal = -normal;
    }
    return vec4<f32>(normal, -dot(normal, eye));
}

@compute @workgroup_size(64)
fn assign(@builtin(global_invocation_id) id: vec3<u32>) {
    let cluster = id.x;
    if cluster >= CLUSTER_COUNT {
        return;
    }
    let tile_x = cluster % CLUSTER_TILES_X;
    let tile_y = (cluster / CLUSTER_TILES_X) % CLUSTER_TILES_Y;
    let slice = cluster / (CLUSTER_TILES_X * CLUSTER_TILES_Y);
    let uv_low = vec2<f32>(f32(tile_x) / f32(CLUSTER_TILES_X), f32(tile_y) / f32(CLUSTER_TILES_Y));
    let uv_high = vec2<f32>(f32(tile_x + 1u) / f32(CLUSTER_TILES_X), f32(tile_y + 1u) / f32(CLUSTER_TILES_Y));
    let left = uv_low.x * 2.0 - 1.0;
    let right = uv_high.x * 2.0 - 1.0;
    let top = 1.0 - uv_low.y * 2.0;
    let bottom = 1.0 - uv_high.y * 2.0;
    let near = select(slice_distance(f32(slice)), 0.0, slice == 0u);
    let far = slice_distance(f32(slice + 1u));
    var low = vec3<f32>(1e30);
    var high = vec3<f32>(-1e30);
    var corners: array<vec3<f32>, 8>;
    var sphere_center = vec3<f32>(0.0);
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let ndc = vec2<f32>(select(left, right, (corner & 1u) != 0u), select(bottom, top, (corner & 2u) != 0u));
        let d = select(near, far, (corner & 4u) != 0u);
        var point = clusters_frame.eye.xyz;
        if d > 0.0 { point = unproject(ndc, d); }
        corners[corner] = point;
        sphere_center += point;
        low = min(low, point);
        high = max(high, point);
    }
    sphere_center *= 0.125;
    var sphere_radius = 0.0;
    for (var corner = 0u; corner < 8u; corner += 1u) {
        sphere_radius = max(sphere_radius, length(corners[corner] - sphere_center));
    }
    let inside = unproject(vec2<f32>((left + right) * 0.5, (top + bottom) * 0.5), (near + far) * 0.5);
    let plane_left = side_plane(vec2<f32>(left, bottom), vec2<f32>(left, top), inside);
    let plane_right = side_plane(vec2<f32>(right, bottom), vec2<f32>(right, top), inside);
    let plane_bottom = side_plane(vec2<f32>(left, bottom), vec2<f32>(right, bottom), inside);
    let plane_top = side_plane(vec2<f32>(left, top), vec2<f32>(right, top), inside);
    let count = u32(clusters_frame.projection.z);
    let node_count = select(0u, count * 2u - 1u, count > 0u);
    var found = 0u;
    let base = CLUSTER_COUNT + cluster * LIGHT_CLUSTER_CAPACITY;
    var node_index = 0u;
    var overflowed = false;
    loop {
        if node_index >= node_count { break; }
        let node = tree[node_index];
        if any(node.high < low) || any(node.low > high) {
            node_index = node.escape;
            continue;
        }
        node_index += 1u;
        if node.light == 0u { continue; }
        let index = node.light - 1u;
        let local = lights[index].data;
        let kind = local[0].w;
        let range = max(local[3].x, 0.001);
        var half_diag = 0.0;
        if kind > 1.5 {
            half_diag = length(vec4<f32>(lights[index].axis.xyz, local[3].z));
        }
        let reach = range + half_diag;
        let centre = local[0].xyz;
        let depth = dot(clusters_frame.depth_row.xyz, centre) + clusters_frame.depth_row.w;
        if depth + reach < near || depth - reach > far {
            continue;
        }
        let closest = clamp(centre, low, high);
        let to_box = closest - centre;
        if dot(to_box, to_box) > reach * reach {
            continue;
        }
        let outside = dot(plane_left.xyz, centre) + plane_left.w < -reach
            || dot(plane_right.xyz, centre) + plane_right.w < -reach
            || dot(plane_bottom.xyz, centre) + plane_bottom.w < -reach
            || dot(plane_top.xyz, centre) + plane_top.w < -reach;
        if outside {
            continue;
        }
        if kind > 0.5 && kind < 3.5 {
            let dir_len = length(local[2].xyz);
            if dir_len > 1e-6 {
                let dir = local[2].xyz / dir_len;
                let outer = select(local[2].w, 0.0, kind > 2.5);
                if outer >= 0.0 {
                    let plane_slack = select(0.0, abs(dot(lights[index].axis.xyz, dir)), kind > 1.5);
                    var max_along = -1e30;
                    for (var c = 0u; c < 8u; c += 1u) {
                        max_along = max(max_along, dot(corners[c] - centre, dir));
                    }
                    if max_along <= -plane_slack {
                        continue;
                    }
                    if outer > 0.0 && kind < 2.5 {
                        let v = sphere_center - centre;
                        let v_along = dot(v, dir);
                        let sin_a = sqrt(max(1.0 - outer * outer, 0.0));
                        let perp = sqrt(max(dot(v, v) - v_along * v_along, 0.0));
                        let bound = sphere_radius + half_diag;
                        if v_along < -bound || v_along > reach + sphere_radius
                            || outer * perp - sin_a * v_along > bound {
                            continue;
                        }
                    }
                }
            }
        }
        if found == LIGHT_CLUSTER_CAPACITY {
            overflowed = true;
            break;
        }
        clusters[base + found] = index;
        found += 1u;
    }
    clusters[cluster] = select(found, CLUSTER_OVERFLOWED, overflowed);
}
