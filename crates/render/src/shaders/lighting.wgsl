@group(0) @binding(3) var t_environment: texture_cube<f32>;
@group(0) @binding(4) var s_environment: sampler;
struct LegacyLightGrid { cells: array<vec4<f32>> }
@group(0) @binding(11) var<storage, read> t_light_grid: LegacyLightGrid;
@group(0) @binding(19) var t_environment_previous: texture_cube<f32>;

struct GpuLocalLight { data: mat4x4<f32>, axis: vec4<f32>, extra: vec4<f32> }
struct LocalLights { lights: array<GpuLocalLight> }
struct LightNode { low: vec3<f32>, light: u32, high: vec3<f32>, escape: u32 }
struct LightTree { nodes: array<LightNode> }
@group(0) @binding(20) var<storage, read> t_local_lights: LocalLights;
@group(0) @binding(43) var t_light_textures: texture_2d_array<f32>;
@group(0) @binding(44) var t_ltc: texture_2d_array<f32>;
@group(0) @binding(21) var<storage, read> t_light_tree: LightTree;
struct LightClusters { words: array<u32> }
@group(0) @binding(52) var<storage, read> t_light_clusters: LightClusters;
const LIGHT_CLUSTER_COUNT: u32 = 3456u;
const LIGHT_CLUSTER_LIST: u32 = 128u;

const LIGHT_CLUSTER_REACH: f32 = 560.0;

const CLUSTER_NONE: u32 = 0xffffffffu;

const CLUSTER_SLICE_SCALE: f32 = 2.00571884;
const CLUSTER_SLICE_BIAS: f32 = 5.68922382;

fn light_cluster_of_clip(clip: vec4<f32>) -> u32 {
    if clip.w > LIGHT_CLUSTER_REACH {
        return CLUSTER_NONE;
    }
    let w = max(clip.w, 1e-4);
    let ndc = clip.xy / w;
    let uv = clamp(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5), vec2<f32>(0.0), vec2<f32>(0.9999));
    let tile = vec2<u32>(uv * vec2<f32>(16.0, 9.0));
    let slice = u32(clamp(floor(log2(max(w, 0.14)) * CLUSTER_SLICE_SCALE + CLUSTER_SLICE_BIAS), 0.0, 23.0));
    return (slice * 9u + tile.y) * 16u + tile.x;
}

fn light_cluster_of(world_pos: vec3<f32>) -> u32 {
    return light_cluster_of_clip(temporal.unjittered_view_proj * vec4<f32>(world_pos, 1.0));
}

const CASCADE_COUNT: u32 = 6u;
const FAR_CASCADE: u32 = CASCADE_COUNT - 1u;

const SUN_TANGENT: f32 = 0.00465;
const SUN_TANGENT_DOUBLINGS: f32 = 10.0;
const SUN_BLOCKER_REACH: f32 = 6.72;
const SHADOW_FILTER_RADIUS: f32 = 16.0;

fn sun_shadow_tangent() -> f32 {
    let softness = clamp(camera.lighting_params.y, 0.0, 1.0);
    return SUN_TANGENT * exp2(SUN_TANGENT_DOUBLINGS * (softness - 0.5));
}

fn turned(offset: vec2<f32>, rotation: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        offset.x * rotation.x - offset.y * rotation.y,
        offset.x * rotation.y + offset.y * rotation.x,
    );
}

fn shadow_dither_angle(pixel: vec2<f32>) -> f32 {
    let magic = vec3<f32>(0.06711056, 0.00583715, 52.9829189);
    let turn = f32(u32(camera.projection.w) % 8u) * 0.61803399;
    return fract(magic.z * fract(dot(pixel, magic.xy)) + turn) * 6.28318530718;
}

struct CascadeGeometry {
    texel: f32,
    depth_range: f32,
    to_uv: f32,
}

fn cascade_geometry(cascade: u32) -> CascadeGeometry {
    let matrix = camera.cascade_view_proj[cascade];
    let half_extent = 1.0 / length(vec3<f32>(matrix[0].x, matrix[1].x, matrix[2].x));
    let depth_scale = length(vec3<f32>(matrix[0].z, matrix[1].z, matrix[2].z));
    let resolution = max(camera.camera_pos.w, 1.0);
    return CascadeGeometry(
        2.0 * half_extent / resolution,
        1.0 / max(depth_scale, 1e-9),
        1.0 / (2.0 * half_extent),
    );
}

fn far_cascade_on() -> bool {
    return any(camera.cascade_view_proj[FAR_CASCADE][0].xyz != vec3<f32>(0.0));
}

fn point_receiver_major(sample_ray: vec3<f32>, ray: vec3<f32>, normal: vec3<f32>) -> f32 {
    let length_ray = length(ray);
    let direction = sample_ray / max(length(sample_ray), 1e-6);
    var distance = length_ray;
    let facing = dot(direction, normal);
    if facing < -1e-3 {
        distance = clamp(dot(ray, normal) / facing, 0.5 * length_ray, length_ray);
    }
    let point = direction * distance;
    return max(max(abs(point.x), abs(point.y)), abs(point.z));
}

fn environment_sample(direction: vec3<f32>, lod: f32) -> vec3<f32> {
    let current = textureSampleLevel(t_environment, s_environment, direction, lod).rgb;
    let blend = clamp(camera.local_meta.z, 0.0, 1.0);
    if blend >= 0.999 {
        return current;
    }
    let previous = textureSampleLevel(
        t_environment_previous,
        s_environment,
        direction,
        lod,
    ).rgb;
    return mix(previous, current, blend);
}

struct EnvironmentSh {
    live: array<vec4<f32>, 9>,
    previous: array<vec4<f32>, 9>,
}
@group(0) @binding(35) var<uniform> environment_sh: EnvironmentSh;

fn sh_evaluate(c: array<vec4<f32>, 9>, n: vec3<f32>) -> vec3<f32> {
    let value = c[0].rgb * 0.282095
        + c[1].rgb * (0.488603 * n.y)
        + c[2].rgb * (0.488603 * n.z)
        + c[3].rgb * (0.488603 * n.x)
        + c[4].rgb * (1.092548 * n.x * n.y)
        + c[5].rgb * (1.092548 * n.y * n.z)
        + c[6].rgb * (0.315392 * (3.0 * n.z * n.z - 1.0))
        + c[7].rgb * (1.092548 * n.x * n.z)
        + c[8].rgb * (0.546274 * (n.x * n.x - n.y * n.y));
    return max(value, vec3<f32>(0.0));
}

fn environment_diffuse(direction: vec3<f32>) -> vec3<f32> {
    let n = normalize(direction);
    let live = sh_evaluate(environment_sh.live, n);
    let blend = clamp(camera.local_meta.z, 0.0, 1.0);
    if blend >= 0.999 {
        return live;
    }
    return mix(sh_evaluate(environment_sh.previous, n), live, blend);
}

fn environment_gloss(direction: vec3<f32>, roughness: f32) -> vec3<f32> {
    let lod = clamp(roughness * roughness * 8.0, 0.0, 8.0);
    return environment_sample(normalize(direction), lod);
}

const REFLECTED_GROUND_ALBEDO: f32 = 0.3;

fn environment_reflection(direction: vec3<f32>, roughness: f32) -> vec3<f32> {
    let d = normalize(direction);
    let sky = environment_gloss(d, roughness);
    let below = smoothstep(-0.02, 0.12 + roughness * 0.5, -d.y);
    if below <= 0.0 {
        return sky;
    }
    let sun = normalize(camera.sun_dir.xyz);
    let ground = REFLECTED_GROUND_ALBEDO * (
        camera.key_color.rgb * max(sun.y, 0.0)
        + camera.ambient.rgb
        + environment_diffuse(vec3<f32>(0.0, 1.0, 0.0)) * camera.lighting_params.z
    );
    return mix(sky, max(sky, ground), below);
}

fn light_grid_cell(cell: vec3<i32>) -> vec4<f32> {
    let size = vec3<i32>(camera.light_grid_size.xyz);
    if any(cell < vec3<i32>(0)) || any(cell >= size) {
        return camera.light_grid_border;
    }
    let index = (cell.z * size.y + cell.y) * size.x + cell.x;
    return t_light_grid.cells[u32(index)];
}

fn legacy_light_grid_sample(world_pos: vec3<f32>) -> vec4<f32> {
    if !world_has(OFF_LIGHT_GRID) || camera.light_grid_size.w < 0.5 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let cell_position = (world_pos - camera.light_grid_origin.xyz)
        * camera.light_grid_origin.w - vec3<f32>(0.5);
    let base = vec3<i32>(floor(cell_position));
    let blend = fract(cell_position);
    let size = vec3<i32>(camera.light_grid_size.xyz);
    if all(base >= vec3<i32>(0)) && all(base + vec3<i32>(1) < size) {
        let sx = u32(size.x);
        let sxy = sx * u32(size.y);
        let i0 = u32((base.z * size.y + base.y) * size.x + base.x);
        let x00 = mix(t_light_grid.cells[i0], t_light_grid.cells[i0 + 1u], blend.x);
        let x10 = mix(t_light_grid.cells[i0 + sx], t_light_grid.cells[i0 + sx + 1u], blend.x);
        let i1 = i0 + sxy;
        let x01 = mix(t_light_grid.cells[i1], t_light_grid.cells[i1 + 1u], blend.x);
        let x11 = mix(t_light_grid.cells[i1 + sx], t_light_grid.cells[i1 + sx + 1u], blend.x);
        return mix(mix(x00, x10, blend.y), mix(x01, x11, blend.y), blend.z);
    }
    if any(base < vec3<i32>(-1)) || any(base >= size) {
        return camera.light_grid_border;
    }
    let x00 = mix(light_grid_cell(base), light_grid_cell(base + vec3<i32>(1, 0, 0)), blend.x);
    let x10 = mix(light_grid_cell(base + vec3<i32>(0, 1, 0)), light_grid_cell(base + vec3<i32>(1, 1, 0)), blend.x);
    let x01 = mix(light_grid_cell(base + vec3<i32>(0, 0, 1)), light_grid_cell(base + vec3<i32>(1, 0, 1)), blend.x);
    let x11 = mix(light_grid_cell(base + vec3<i32>(0, 1, 1)), light_grid_cell(base + vec3<i32>(1, 1, 1)), blend.x);
    return mix(mix(x00, x10, blend.y), mix(x01, x11, blend.y), blend.z);
}

fn legacy_light_grid_sky(world_pos: vec3<f32>) -> f32 {
    if !world_has(OFF_LIGHT_GRID) || camera.light_grid_size.w < 0.5 {
        return 1.0;
    }
    let cell_position = (world_pos - camera.light_grid_origin.xyz)
        * camera.light_grid_origin.w - vec3<f32>(0.5);
    let base = vec3<i32>(floor(cell_position));
    let blend = fract(cell_position);
    let size = vec3<i32>(camera.light_grid_size.xyz);
    if all(base >= vec3<i32>(0)) && all(base + vec3<i32>(1) < size) {
        let sx = u32(size.x);
        let sxy = sx * u32(size.y);
        let i0 = u32((base.z * size.y + base.y) * size.x + base.x);
        let x00 = mix(t_light_grid.cells[i0].a, t_light_grid.cells[i0 + 1u].a, blend.x);
        let x10 = mix(t_light_grid.cells[i0 + sx].a, t_light_grid.cells[i0 + sx + 1u].a, blend.x);
        let i1 = i0 + sxy;
        let x01 = mix(t_light_grid.cells[i1].a, t_light_grid.cells[i1 + 1u].a, blend.x);
        let x11 = mix(t_light_grid.cells[i1 + sx].a, t_light_grid.cells[i1 + sx + 1u].a, blend.x);
        return mix(mix(x00, x10, blend.y), mix(x01, x11, blend.y), blend.z);
    }
    if any(base < vec3<i32>(-1)) || any(base >= size) {
        return camera.light_grid_border.a;
    }
    let x00 = mix(light_grid_cell(base).a, light_grid_cell(base + vec3<i32>(1, 0, 0)).a, blend.x);
    let x10 = mix(light_grid_cell(base + vec3<i32>(0, 1, 0)).a, light_grid_cell(base + vec3<i32>(1, 1, 0)).a, blend.x);
    let x01 = mix(light_grid_cell(base + vec3<i32>(0, 0, 1)).a, light_grid_cell(base + vec3<i32>(1, 0, 1)).a, blend.x);
    let x11 = mix(light_grid_cell(base + vec3<i32>(0, 1, 1)).a, light_grid_cell(base + vec3<i32>(1, 1, 1)).a, blend.x);
    return mix(mix(x00, x10, blend.y), mix(x01, x11, blend.y), blend.z);
}

const PI: f32 = 3.14159265359;

fn d_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = max(roughness * roughness, 0.002);
    let a2 = a * a;
    let d = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(PI * d * d, 1e-7);
}

fn v_smith_ggx(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    let a = max(roughness * roughness, 0.002);
    let a2 = a * a;
    let lambda_v = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2);
    let lambda_l = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2);
    return 0.5 / max(lambda_v + lambda_l, 1e-6);
}

fn f90_of(f0: vec3<f32>) -> f32 {
    return saturate(max(f0.r, max(f0.g, f0.b)) * 50.0);
}

fn f_schlick(f0: vec3<f32>, v_dot_h: f32) -> vec3<f32> {
    let t = clamp(1.0 - v_dot_h, 0.0, 1.0);
    let t2 = t * t;
    return f0 + (vec3<f32>(f90_of(f0)) - f0) * (t2 * t2 * t);
}

fn direct_specular(
    n: vec3<f32>,
    view: vec3<f32>,
    light_direction: vec3<f32>,
    f0: vec3<f32>,
    roughness: f32,
) -> vec3<f32> {
    let half_vector = normalize(view + light_direction);
    let n_dot_v = clamp(dot(n, view), 1e-4, 1.0);
    let n_dot_l = clamp(dot(n, light_direction), 0.0, 1.0);
    let n_dot_h = clamp(dot(n, half_vector), 0.0, 1.0);
    let v_dot_h = clamp(dot(view, half_vector), 0.0, 1.0);
    let specular = d_ggx(n_dot_h, roughness)
        * v_smith_ggx(n_dot_v, n_dot_l, roughness)
        * f_schlick(f0, v_dot_h);
    return specular * n_dot_l * PI;
}

@group(0) @binding(27) var t_dfg: texture_2d<f32>;

fn dfg(n_dot_v: f32, roughness: f32) -> vec2<f32> {
    let size = 64.0;
    let coordinate = clamp(vec2<f32>(n_dot_v, roughness), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv = coordinate * ((size - 1.0) / size) + vec2<f32>(0.5 / size);
    return max(textureSampleLevel(t_dfg, s_environment, uv, 0.0).rg, vec2<f32>(5e-5));
}

struct EnvironmentResponse {
    specular: vec3<f32>,
    diffuse: vec3<f32>,
    diffuse_share: vec3<f32>,
    energy_compensation: vec3<f32>,
}

fn environment_response(
    f0: vec3<f32>,
    dielectric_f0: vec3<f32>,
    diffuse_color: vec3<f32>,
    n_dot_v: f32,
    roughness: f32,
) -> EnvironmentResponse {
    let ab = dfg(n_dot_v, roughness);
    let single = ab.x + ab.y;
    let missed = 1.0 - single;
    let specular_single = f0 * ab.x + ab.y * f90_of(f0);
    let specular_average = f0 + (vec3<f32>(f90_of(f0)) - f0) / 21.0;
    let specular_multiple =
        specular_single * specular_average / (vec3<f32>(1.0) - missed * specular_average) * missed;
    let dielectric_single = dielectric_f0 * ab.x + ab.y * f90_of(dielectric_f0);
    let dielectric_average = dielectric_f0 + (vec3<f32>(f90_of(dielectric_f0)) - dielectric_f0) / 21.0;
    let dielectric_multiple = dielectric_single * dielectric_average
        / (vec3<f32>(1.0) - missed * dielectric_average) * missed;
    let diffuse_share = vec3<f32>(1.0) - (dielectric_single + dielectric_multiple);
    var response: EnvironmentResponse;
    response.specular = specular_single;
    response.diffuse = specular_multiple + diffuse_color * diffuse_share;
    response.diffuse_share = diffuse_share;
    response.energy_compensation = vec3<f32>(1.0) + f0 * (1.0 / single - 1.0);
    return response;
}

fn specular_energy_compensation(f0: vec3<f32>, n_dot_v: f32, roughness: f32) -> vec3<f32> {
    let ab = dfg(n_dot_v, roughness);
    return vec3<f32>(1.0) + f0 * (1.0 / (ab.x + ab.y) - 1.0);
}

struct SurfaceLayers {
    clearcoat: f32,
    clearcoat_roughness: f32,
    coat_normal: vec3<f32>,
    anisotropy: f32,
    tangent: vec3<f32>,
    bitangent: vec3<f32>,
    sheen: vec3<f32>,
    sheen_roughness: f32,
    subsurface: f32,
    subsurface_color: vec3<f32>,
    curvature: f32,
    diffuse_roughness: f32,
    diffuse_albedo: vec3<f32>,
}

fn surface_layers_none(n: vec3<f32>) -> SurfaceLayers {
    return SurfaceLayers(
        0.0,
        0.05,
        n,
        0.0,
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
        vec3<f32>(0.0),
        0.5,
        0.0,
        vec3<f32>(0.0),
        0.0,
        0.0,
        vec3<f32>(0.0),
    );
}

const EON_FUJII_A: f32 = 0.5 - 2.0 / (3.0 * PI);
const EON_FUJII_MEAN: f32 = 2.0 / 3.0 - 28.0 / (15.0 * PI);

fn eon_fujii_albedo(mu: f32, a: f32, r: f32) -> f32 {
    let x = 1.0 - mu;
    let g = x * (0.0571085289 + x * (0.491881867 + x * (-0.332181442 + x * 0.0714429953)));
    return a * (1.0 + r * g);
}

fn eon_multiple_share(a: f32, r: f32, albedo: vec3<f32>) -> vec3<f32> {
    let mean = a * (1.0 + EON_FUJII_MEAN * r);
    let rho = clamp(albedo, vec3<f32>(0.0), vec3<f32>(0.999));
    return rho * mean / ((vec3<f32>(1.0) - rho * (1.0 - mean)) * max(1.0 - mean, 1e-4));
}

fn eon_direct(n: vec3<f32>, view: vec3<f32>, light: vec3<f32>, layers: SurfaceLayers) -> vec3<f32> {
    let r = layers.diffuse_roughness;
    if r <= 0.0 {
        return vec3<f32>(1.0);
    }
    let mu_i = clamp(dot(n, light), 1e-4, 1.0);
    let mu_o = clamp(dot(n, view), 1e-4, 1.0);
    let s = dot(light, view) - mu_i * mu_o;
    let s_over_t = select(s, s / max(mu_i, mu_o), s > 0.0);
    let a = 1.0 / (1.0 + EON_FUJII_A * r);
    let single = a * (1.0 + r * s_over_t);
    let lost = (1.0 - eon_fujii_albedo(mu_i, a, r)) * (1.0 - eon_fujii_albedo(mu_o, a, r));
    return vec3<f32>(max(single, 0.0)) + eon_multiple_share(a, r, layers.diffuse_albedo) * lost;
}

fn eon_ambient(n_dot_v: f32, layers: SurfaceLayers) -> vec3<f32> {
    let r = layers.diffuse_roughness;
    if r <= 0.0 {
        return vec3<f32>(1.0);
    }
    let a = 1.0 / (1.0 + EON_FUJII_A * r);
    let fujii = eon_fujii_albedo(clamp(n_dot_v, 1e-4, 1.0), a, r);
    return vec3<f32>(fujii) + eon_multiple_share(a, r, layers.diffuse_albedo) * (1.0 - fujii)
        * (1.0 - a * (1.0 + EON_FUJII_MEAN * r));
}

fn max3(v: vec3<f32>) -> f32 {
    return max(v.x, max(v.y, v.z));
}

fn clearcoat_fresnel(layers: SurfaceLayers, cosine: f32) -> f32 {
    let t = clamp(1.0 - cosine, 0.0, 1.0);
    let t2 = t * t;
    return (0.04 + 0.96 * (t2 * t2 * t)) * layers.clearcoat;
}

struct CoatResponse {
    specular: f32,
    fresnel: f32,
}

fn clearcoat_direct(layers: SurfaceLayers, view: vec3<f32>, light: vec3<f32>, roughness: f32) -> CoatResponse {
    if !world_has(OFF_SURFACE_LAYERS) || layers.clearcoat <= 0.0 {
        return CoatResponse(0.0, 0.0);
    }
    let n = layers.coat_normal;
    let h = normalize(view + light);
    let n_dot_l = clamp(dot(n, light), 0.0, 1.0);
    let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
    let l_dot_h = clamp(dot(light, h), 0.0, 1.0);
    let fresnel = clearcoat_fresnel(layers, l_dot_h);
    let visibility = 0.25 / max(l_dot_h * l_dot_h, 1e-4);
    return CoatResponse(d_ggx(n_dot_h, roughness) * visibility * fresnel * n_dot_l * PI, fresnel);
}

fn anisotropic_specular(
    n: vec3<f32>,
    view: vec3<f32>,
    light: vec3<f32>,
    f0: vec3<f32>,
    roughness: f32,
    layers: SurfaceLayers,
) -> vec3<f32> {
    let h = normalize(view + light);
    let n_dot_v = clamp(dot(n, view), 1e-4, 1.0);
    let n_dot_l = clamp(dot(n, light), 0.0, 1.0);
    let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
    let v_dot_h = clamp(dot(view, h), 0.0, 1.0);
    let t = layers.tangent;
    let b = layers.bitangent;
    let ab = max(roughness * roughness, 0.002);
    let at = mix(ab, 1.0, layers.anisotropy * layers.anisotropy);
    let a2 = at * ab;
    let f = vec3<f32>(ab * dot(t, h), at * dot(b, h), a2 * n_dot_h);
    let w2 = a2 / max(dot(f, f), 1e-12);
    let d = a2 * w2 * w2 / PI;
    let lambda_v = n_dot_l * length(vec3<f32>(at * dot(t, view), ab * dot(b, view), n_dot_v));
    let lambda_l = n_dot_v * length(vec3<f32>(at * dot(t, light), ab * dot(b, light), n_dot_l));
    let v = clamp(0.5 / max(lambda_v + lambda_l, 1e-6), 0.0, 1.0);
    return d * v * f_schlick(f0, v_dot_h) * n_dot_l * PI;
}

fn base_specular(
    n: vec3<f32>,
    view: vec3<f32>,
    light: vec3<f32>,
    f0: vec3<f32>,
    roughness: f32,
    layers: SurfaceLayers,
) -> vec3<f32> {
    if world_has(OFF_SURFACE_LAYERS) && layers.anisotropy > 0.0 {
        return anisotropic_specular(n, view, light, f0, roughness, layers);
    }
    return direct_specular(n, view, light, f0, roughness);
}

fn sheen_direct(n: vec3<f32>, view: vec3<f32>, light: vec3<f32>, layers: SurfaceLayers) -> vec3<f32> {
    if !world_has(OFF_SURFACE_LAYERS) || max3(layers.sheen) <= 0.0 {
        return vec3<f32>(0.0);
    }
    let h = normalize(view + light);
    let n_dot_v = clamp(dot(n, view), 1e-4, 1.0);
    let n_dot_l = clamp(dot(n, light), 0.0, 1.0);
    let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
    let alpha = max(layers.sheen_roughness * layers.sheen_roughness, 0.07);
    let inverse_alpha = 1.0 / alpha;
    let sin2h = max(1.0 - n_dot_h * n_dot_h, 0.0078125);
    let d = (2.0 + inverse_alpha) * pow(sin2h, inverse_alpha * 0.5) / (2.0 * PI);
    let v = 1.0 / max(4.0 * (n_dot_l + n_dot_v - n_dot_l * n_dot_v), 1e-4);
    return layers.sheen * d * v * n_dot_l * PI;
}

fn sheen_albedo(layers: SurfaceLayers, cosine: f32) -> f32 {
    if !world_has(OFF_SURFACE_LAYERS) || max3(layers.sheen) <= 0.0 {
        return 0.0;
    }
    let r = clamp(layers.sheen_roughness, 0.07, 1.0);
    let t = 1.0 - clamp(cosine, 0.0, 1.0);
    let grazing = t * t * t;
    return max3(layers.sheen) * clamp(0.1 + 0.25 * r + 0.3 * grazing * (1.0 - 0.5 * r), 0.0, 1.0);
}

fn diffuse_response(n: vec3<f32>, view: vec3<f32>, light: vec3<f32>, layers: SurfaceLayers) -> vec3<f32> {
    let n_dot_l = dot(n, light);
    if !world_has(OFF_SURFACE_LAYERS) || layers.subsurface <= 0.0 {
        if !(n_dot_l > 0.0) {
            return vec3<f32>(0.0);
        }
        return n_dot_l * eon_direct(n, view, light, layers);
    }
    let reach = SUBSURFACE_REACH * layers.subsurface * (vec3<f32>(0.25) + layers.subsurface_color);
    let wrap = clamp(reach * layers.curvature * 2.0, vec3<f32>(0.0), vec3<f32>(1.0));
    return max((vec3<f32>(n_dot_l) + wrap) / ((vec3<f32>(1.0) + wrap) * (vec3<f32>(1.0) + wrap)), vec3<f32>(0.0));
}

const SUBSURFACE_REACH: f32 = 0.02;

fn local_receiver_distance(direction: vec3<f32>, length_ray: f32, to_plane: f32, normal: vec3<f32>) -> f32 {
    let along = dot(direction, normal);
    if along > 0.02 && to_plane > 0.0 {
        return clamp(to_plane / along, 0.67 * length_ray, 1.5 * length_ray);
    }
    return length_ray;
}

fn subsurface_through(
    thickness: f32,
    n: vec3<f32>,
    view: vec3<f32>,
    to_light: vec3<f32>,
    layers: SurfaceLayers,
) -> vec3<f32> {
    let facing = dot(n, to_light);
    let far_side = 1.0 - smoothstep(-0.15, 0.15, facing);
    if far_side <= 0.0 || thickness < 0.0 {
        return vec3<f32>(0.0);
    }
    let reach = SUBSURFACE_REACH * layers.subsurface * (vec3<f32>(0.25) + layers.subsurface_color);
    let through = exp(-thickness / max(reach, vec3<f32>(1e-5)));
    let leaving = clamp(0.25 - facing * 0.75, 0.0, 1.0);
    let forward = pow(clamp(dot(view, -to_light), 0.0, 1.0), 6.0);
    return layers.subsurface_color * layers.subsurface * through * leaving
        * (0.5 + 0.8 * forward) * far_side;
}

fn environment_brdf(f0: vec3<f32>, roughness: f32, n_dot_v: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = vec4<f32>(roughness) * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
    let scale_bias = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * scale_bias.x + vec3<f32>(scale_bias.y * f90_of(f0));
}

@group(0) @binding(6) var s_material: sampler;

fn sun_specular(
    n: vec3<f32>,
    view: vec3<f32>,
    f0: vec3<f32>,
    roughness: f32,
) -> vec3<f32> {
    let sun = normalize(camera.sun_dir.xyz);
    let widening = sun_lobe_widening(roughness);
    return direct_specular(n, view, sun, f0, widening.x) * widening.y;
}

fn sun_lobe_widening(roughness: f32) -> vec2<f32> {
    let angular_radius = sun_shadow_tangent();
    let alpha = max(roughness * roughness, 1e-5);
    let widened = clamp(alpha + angular_radius, alpha, 1.0);
    let normalization = (alpha / widened) * (alpha / widened);
    return vec2<f32>(sqrt(widened), normalization);
}

fn anisotropic_reflection_normal(
    n: vec3<f32>,
    view: vec3<f32>,
    roughness: f32,
    layers: SurfaceLayers,
) -> vec3<f32> {
    if !world_has(OFF_SURFACE_LAYERS) || layers.anisotropy <= 0.0 {
        return n;
    }
    let grain = layers.bitangent;
    let bent = cross(cross(grain, view), grain);
    if dot(bent, bent) < 1e-8 {
        return n;
    }
    let bend = 1.0 - layers.anisotropy * (1.0 - roughness);
    let bend4 = bend * bend * bend * bend;
    return normalize(mix(normalize(bent), n, bend4));
}

fn ltc_integrate_edge(v1: vec3<f32>, v2: vec3<f32>) -> f32 {
    let x = dot(v1, v2);
    let y = abs(x);
    let a = 0.8543985 + (0.4965155 + 0.0145206 * y) * y;
    let b = 3.4175940 + (4.1616724 + y) * y;
    let v = a / b;
    let theta_sintheta = select(0.5 * inverseSqrt(max(1.0 - x * x, 1e-7)) - v, v, x > 0.0);
    return cross(v1, v2).z * theta_sintheta;
}

fn ltc_integrate_quad_corners(
    c0: vec3<f32>,
    c1: vec3<f32>,
    c2: vec3<f32>,
    c3: vec3<f32>,
) -> f32 {
    var first = vec3<f32>(0.0);
    var prev = vec3<f32>(0.0);
    var has_first = false;
    var sum = 0.0;
    for (var i = 0u; i < 4u; i++) {
        var a = c0;
        var b = c1;
        if i == 1u {
            a = c1;
            b = c2;
        } else if i == 2u {
            a = c2;
            b = c3;
        } else if i == 3u {
            a = c3;
            b = c0;
        }
        if a.z >= 0.0 {
            let vn = normalize(a);
            if !has_first {
                first = vn;
                prev = vn;
                has_first = true;
            } else {
                sum += ltc_integrate_edge(prev, vn);
                prev = vn;
            }
        }
        if (a.z >= 0.0) != (b.z >= 0.0) {
            let vn = normalize(mix(a, b, a.z / (a.z - b.z)));
            if !has_first {
                first = vn;
                prev = vn;
                has_first = true;
            } else {
                sum += ltc_integrate_edge(prev, vn);
                prev = vn;
            }
        }
    }
    if !has_first {
        return 0.0;
    }
    sum += ltc_integrate_edge(prev, first);
    return abs(sum);
}

struct AreaLightResponse {
    diffuse: vec3<f32>,
    specular: vec3<f32>,
}

fn ltc_rectangle(
    p: vec3<f32>,
    n: vec3<f32>,
    view: vec3<f32>,
    f0: vec3<f32>,
    roughness: f32,
    center: vec3<f32>,
    u: vec3<f32>,
    v: vec3<f32>,
) -> AreaLightResponse {
    let n_dot_v = clamp(dot(n, view), 1e-4, 1.0);
    let lut_uv = vec2<f32>(roughness, sqrt(1.0 - n_dot_v)) * (63.0 / 64.0) + vec2<f32>(0.5 / 64.0);
    let m = textureSampleLevel(t_ltc, s_environment, lut_uv, 0, 0.0);
    let fresnel = textureSampleLevel(t_ltc, s_environment, lut_uv, 1, 0.0);
    let t1 = normalize(view - n * dot(view, n));
    let t2 = -cross(n, t1);
    let basis = transpose(mat3x3<f32>(t1, t2, n));
    let d_center = basis * (center - p);
    let d_u = basis * u;
    let d_v = basis * v;
    let diffuse = ltc_integrate_quad_corners(
        d_center + d_u - d_v,
        d_center - d_u - d_v,
        d_center - d_u + d_v,
        d_center + d_u + d_v,
    );
    let minv = mat3x3<f32>(
        vec3<f32>(m.x, 0.0, m.y),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(m.z, 0.0, m.w),
    );
    let sc_center = minv * d_center;
    let sc_u = minv * d_u;
    let sc_v = minv * d_v;
    let specular = ltc_integrate_quad_corners(
        sc_center + sc_u - sc_v,
        sc_center - sc_u - sc_v,
        sc_center - sc_u + sc_v,
        sc_center + sc_u + sc_v,
    );
    let area = max(4.0 * length(u) * length(v), 1e-5);
    let scale = 0.98 / area;
    var response: AreaLightResponse;
    response.diffuse = vec3<f32>(diffuse * scale);
    response.specular = (f0 * fresnel.x + (vec3<f32>(1.0) - f0) * fresnel.y) * specular * scale;
    return response;
}

fn light_texture_factor(index: u32, position: vec3<f32>) -> vec3<f32> {
    return filtered_light_texture(index, position, 0.0);
}

fn filtered_light_texture(index: u32, position: vec3<f32>, footprint: f32) -> vec3<f32> {
    let light = t_local_lights.lights[index];
    let code = u32(light.extra.w + 0.5);
    if !world_has(OFF_LIGHT_TEXTURES) || code == 0u {
        return vec3<f32>(1.0);
    }
    let kind = light.data[0].w;
    let offset = position - light.data[0].xyz;
    let distance = max(length(offset), 1e-6);
    let from_light = offset / distance;
    let axis = normalize(light.data[2].xyz);
    let reference = light.axis.xyz - axis * dot(light.axis.xyz, axis);
    let tangent = select(
        normalize(reference),
        normalize(cross(select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(axis.y) > 0.9), axis)),
        dot(reference, reference) < 1e-8,
    );
    let bitangent = cross(axis, tangent);
    var factor = vec3<f32>(1.0);
    let cookie = code % 32u;
    if cookie > 0u && kind > 0.5 && kind < 2.5 {
        let along = dot(from_light, axis);
        let cosine = clamp(light.data[2].w, 1e-3, 0.9999);
        let spread = sqrt(1.0 - cosine * cosine) / cosine;
        let across = vec2<f32>(dot(from_light, tangent), dot(from_light, bitangent))
            / max(along * spread, 1e-4);
        let uv = vec2<f32>(0.5) + vec2<f32>(0.5, -0.5) * across;
        if along <= 0.0 || any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
            return vec3<f32>(0.0);
        }
        let diameter = max(2.0 * distance * along * spread, 1e-5);
        let texels = footprint * f32(textureDimensions(t_light_textures).x) / diameter;
        let lod = log2(max(texels, 1.0));
        factor *= textureSampleLevel(t_light_textures, s_environment, uv, i32(cookie - 1u), lod).rgb;
    } else if cookie > 0u && kind > 2.5 {
        let across = vec2<f32>(dot(from_light, tangent), dot(from_light, bitangent));
        let uv = clamp(vec2<f32>(0.5) + vec2<f32>(0.5, -0.5) * across, vec2<f32>(0.0), vec2<f32>(1.0));
        factor *= textureSampleLevel(t_light_textures, s_environment, uv, i32(cookie - 1u), 4.0).rgb;
    } else if cookie > 0u && kind < 0.5 {
        let latitude = acos(clamp(dot(from_light, axis), -1.0, 1.0)) / PI;
        let longitude = fract(atan2(dot(from_light, bitangent), dot(from_light, tangent)) / (2.0 * PI));
        factor *= textureSampleLevel(
            t_light_textures,
            s_environment,
            vec2<f32>(longitude, latitude),
            i32(cookie - 1u),
            0.0,
        ).rgb;
    }
    let profile = code / 32u;
    if profile > 0u {
        let vertical = acos(clamp(dot(from_light, axis), -1.0, 1.0)) / PI;
        let horizontal = fract(atan2(dot(from_light, bitangent), dot(from_light, tangent)) / (2.0 * PI));
        factor *= textureSampleLevel(
            t_light_textures,
            s_environment,
            vec2<f32>(horizontal, vertical),
            i32(profile - 1u),
            0.0,
        ).r;
    }
    return factor;
}

struct DiffuseLamp {
    light: vec3<f32>,
    direction: vec3<f32>,
    distance: f32,
}

fn diffuse_lamp(index: u32, position: vec3<f32>, normal: vec3<f32>) -> DiffuseLamp {
    let dark = DiffuseLamp(vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    let local = t_local_lights.lights[index].data;
    let extra = t_local_lights.lights[index].extra;
    if (u32(extra.y) & 1u) == 0u {
        return dark;
    }
    let kind = local[0].w;
    let range = max(local[3].x, 0.001);
    var source = local[0].xyz;
    let rectangle = kind > 1.5;
    var area = 0.0;
    if rectangle {
        let axis_u = t_local_lights.lights[index].axis.xyz;
        let extent_u = length(axis_u);
        let unit_u = axis_u / max(extent_u, 0.001);
        let unit_v = normalize(cross(local[2].xyz, unit_u));
        let from_center = position - source;
        source += unit_u * clamp(dot(from_center, unit_u), -extent_u, extent_u);
        source += unit_v * clamp(dot(from_center, unit_v), -local[3].z, local[3].z);
        area = 4.0 * extent_u * local[3].z;
    }
    let delta = source - position;
    let distance_squared = dot(delta, delta);
    if distance_squared >= range * range {
        return dark;
    }
    let distance = sqrt(distance_squared);
    let to_light = delta / max(distance, 0.001);
    let ndotl = dot(normal, to_light);
    if ndotl <= 0.0 {
        return dark;
    }
    let facing = dot(-to_light, normalize(local[2].xyz));
    var cone = 1.0;
    if kind > 2.5 {
        cone = select(clamp(facing, 0.0, 1.0), clamp(abs(facing), 0.0, 1.0), kind > 3.5);
    } else if kind > 0.5 {
        let outer = local[2].w;
        cone = smoothstep(outer, mix(outer, 1.0, 0.35), facing);
    }
    if cone <= 0.0 {
        return dark;
    }
    let d2 = distance_squared / (range * range);
    let window = clamp(1.0 - d2 * d2, 0.0, 1.0);
    var falloff: f32;
    if rectangle {
        falloff = area * max(abs(facing), 0.0) / (PI * distance_squared + area);
    } else {
        let near = max(distance, 0.14);
        falloff = 1.96 / (near * near);
    }
    let light = local[1].rgb * local[1].w * falloff * window * window * cone * ndotl;
    return DiffuseLamp(light * light_texture_factor(index, position), to_light, distance);
}

fn lamp_visibility_fast(index: u32, position: vec3<f32>) -> f32 {
    let local = t_local_lights.lights[index].data;
    let slot = select(0.0, local[3].y, world_has(OFF_LIGHT_SHADOWS));
    if slot > 0.0 {
        return point_shadow_fast(position, local[0].xyz, local[3].x, slot, local[3].w);
    }
    if slot < 0.0 {
        return projected_local_shadow_fast(position, slot, index);
    }
    return 1.0;
}

struct LocalLightResponse {
    diffuse: vec3<f32>,
    specular: vec3<f32>,
    first_visibility: f32,
    layered: vec3<f32>,
}

struct MeshSphere {
    radius: f32,
    short: f32,
    fold: f32,
    relief: f32,
}

const NOT_ROUND: MeshSphere = MeshSphere(0.0, 0.0, 0.0, 0.0);

const FOLD_HEIGHT: f32 = 0.01;
const FOLD_SHARE: f32 = 0.1;

fn accumulate_local_lights(
    world_pos: vec3<f32>,
    current_clip: vec4<f32>,
    n: vec3<f32>,
    geometric_normal: vec3<f32>,
    receiver: vec3<f32>,
    sphere: MeshSphere,
    shadow_position: vec3<f32>,
    view: vec3<f32>,
    f0: vec3<f32>,
    roughness: f32,
    pixel: vec2<f32>,
    layer_mask: u32,
    in_screen: bool,
    layers: SurfaceLayers,
) -> LocalLightResponse {
    var response = LocalLightResponse(vec3<f32>(0.0), vec3<f32>(0.0), 1.0, vec3<f32>(0.0));
    if !world_has(OFF_LOCAL_LIGHTS) {
        return response;
    }
    let local_count = u32(camera.local_meta.x);
    if local_count == 0u {
        return response;
    }
    var footprint = 0.0;
    if world_has(OFF_LIGHT_TEXTURES) {
        footprint = max(length(dpdx(world_pos)), length(dpdy(world_pos)));
    }
    let node_count = local_count * 2u - 1u;
    var node_index = 0u;
    var cluster = CLUSTER_NONE;
    if (u32(camera.screen_space.x) & FRAME_CLUSTERED_LIGHTS) != 0u {
        if current_clip.w > 0.0 {
            cluster = light_cluster_of_clip(current_clip);
        } else {
            cluster = light_cluster_of(world_pos);
        }
    }
    var clustered = cluster != CLUSTER_NONE;
    var cursor = 0u;
    var end = 0u;
    if clustered {
        let count = t_light_clusters.words[cluster];
        if count == 0u {
            return response;
        }
        if count > LIGHT_CLUSTER_LIST {
            clustered = false;
        } else {
            cursor = LIGHT_CLUSTER_COUNT + cluster * LIGHT_CLUSTER_LIST;
            end = cursor + count;
        }
    }
    if !clustered && !screen_compiled(FRAME_LIGHT_TREE) {
        return response;
    }
    var local_shadow_angle = 0.0;
    var local_shadow_rotation = vec2<f32>(1.0, 0.0);
    var shadow_angle_ready = false;
    loop {
        var index = 0u;
        if clustered || !screen_compiled(FRAME_LIGHT_TREE) {
            if cursor >= end { break; }
            index = t_light_clusters.words[cursor];
            cursor += 1u;
        } else {
            if node_index >= node_count { break; }
            let node = t_light_tree.nodes[node_index];
            if any(world_pos < node.low) || any(world_pos > node.high) {
                node_index = node.escape;
                continue;
            }
            node_index += 1u;
            if node.light == 0u { continue; }
            index = node.light - 1u;
        }
        let head = t_local_lights.lights[index].data[0];
        if head.w < 1.5 {
            let reach = max(t_local_lights.lights[index].data[3].x, 0.001);
            let away = head.xyz - world_pos;
            if dot(away, away) >= reach * reach { continue; }
        }
        let extra = t_local_lights.lights[index].extra;
        if (u32(extra.y) & layer_mask) == 0u { continue; }
        let local = t_local_lights.lights[index].data;
        let kind = local[0].w;
        let is_rectangle = world_has(OFF_AREA_LIGHTS) && kind > 1.5;
        var source_position = local[0].xyz;
        if is_rectangle {
            let axis_u = t_local_lights.lights[index].axis.xyz;
            let extent_u = length(axis_u);
            let unit_u = axis_u / max(extent_u, 0.001);
            let unit_v = normalize(cross(local[2].xyz, unit_u));
            let from_center = world_pos - source_position;
            source_position += unit_u * clamp(dot(from_center, unit_u), -extent_u, extent_u);
            source_position += unit_v * clamp(dot(from_center, unit_v), -local[3].z, local[3].z);
        }
        let delta = source_position - world_pos;
        let distance_squared = dot(delta, delta);
        let range = max(local[3].x, 0.001);
        if distance_squared < range * range {
            let distance_to_light = sqrt(distance_squared);
            let direction_to_light = delta / max(distance_to_light, 0.001);
            var cone = 1.0;
            if kind > 0.5 {
                let facing = dot(-direction_to_light, normalize(local[2].xyz));
                if kind > 2.5 {
                    if is_rectangle && kind < 3.5 && facing <= 0.0 {
                        continue;
                    }
                    cone = select(
                        clamp(facing, 0.0, 1.0),
                        clamp(abs(facing), 0.0, 1.0),
                        kind > 3.5,
                    );
                } else {
                    let outer = local[2].w;
                    let inner = mix(outer, 1.0, 0.35);
                    cone = smoothstep(outer, inner, facing);
                }
                if cone <= 0.0 { continue; }
            }
            let keep_debug_vis = world_has(OFF_DEBUG_VIEWS) && index == 0u;
            let shadow_slot = select(0.0, local[3].y, world_has(OFF_LIGHT_SHADOWS));
            var geometric_ndotl = 0.0;
            var ndotl = 0.0;
            if is_rectangle {
                let axis_u = t_local_lights.lights[index].axis.xyz;
                let unit_v = normalize(cross(local[2].xyz, axis_u / max(length(axis_u), 0.001)));
                let axis_v = unit_v * local[3].z;
                let to_center = local[0].xyz - world_pos;
                let above_horizon = dot(to_center, n) + abs(dot(axis_u, n)) + abs(dot(axis_v, n)) > 0.0;
                let coat_above = world_has(OFF_SURFACE_LAYERS) && layers.clearcoat > 0.0
                    && (dot(to_center, layers.coat_normal) + abs(dot(axis_u, layers.coat_normal)) + abs(dot(axis_v, layers.coat_normal)) > 0.0);
                if !keep_debug_vis && !above_horizon && !coat_above {
                    continue;
                }
            } else {
                geometric_ndotl = dot(n, direction_to_light);
                let source_wrap = select(0.18, 0.55, kind > 0.5);
                let material_wrap = mix(0.55, 1.0, roughness);
                let wrap = source_wrap * material_wrap * camera.lighting_params.z;
                ndotl = clamp((geometric_ndotl + wrap) / (1.0 + wrap), 0.0, 1.0);
                if shadow_slot != 0.0 {
                    let ends = select(vec2<f32>(-0.05, 0.0), vec2<f32>(0.0, 0.1), sphere.radius > 0.0);
                    ndotl *= smoothstep(ends.x, ends.y, dot(geometric_normal, direction_to_light));
                }
                let has_subsurface = world_has(OFF_SURFACE_LAYERS) && layers.subsurface > 0.0;
                let has_coat = world_has(OFF_SURFACE_LAYERS) && layers.clearcoat > 0.0
                    && dot(layers.coat_normal, direction_to_light) > 0.0;
                if !keep_debug_vis && !has_subsurface && ndotl <= 0.0 && geometric_ndotl <= 0.0 && !has_coat {
                    continue;
                }
            }
            let inverse_square = 1.96 / max(distance_squared, 0.14 * 0.14);
            let range_r2 = distance_squared / (range * range);
            let window = clamp(1.0 - range_r2 * range_r2, 0.0, 1.0);
            let window_squared = window * window;
            let attenuation = inverse_square * window_squared;
            let peak_radiance = select(
                local[1].w * attenuation * cone,
                local[1].w * window_squared * select(cone, 1.0, kind > 2.5),
                is_rectangle,
            );
            if !keep_debug_vis && peak_radiance < 1e-4 {
                continue;
            }
            let textured = filtered_light_texture(index, world_pos, footprint);
            if !keep_debug_vis && max3(textured) <= 1e-4 {
                continue;
            }
            var visibility = 1.0;
            if shadow_slot != 0.0 {
                if !shadow_angle_ready {
                    local_shadow_angle = shadow_dither_angle(pixel);
                    if screen_compiled(FRAME_POINT_SHADOWS) {
                        local_shadow_rotation = vec2<f32>(cos(local_shadow_angle), sin(local_shadow_angle));
                    }
                    shadow_angle_ready = true;
                }
                if screen_compiled(FRAME_POINT_SHADOWS) && shadow_slot > 0.0 {
                    let shadow_ndotl = clamp(dot(receiver, direction_to_light), 0.0, 1.0);
                    let slope = sqrt(1.0 - shadow_ndotl * shadow_ndotl);
                    let texel = 2.0 * distance_to_light / point_shadow_size();
                    let local_shadow_position = shadow_position + receiver * texel * (0.25 + 1.5 * slope);
                    visibility = point_shadow(
                        local_shadow_position,
                        receiver,
                        geometric_normal,
                        sphere,
                        local[0].xyz,
                        range,
                        shadow_slot,
                        local[3].w,
                        local_shadow_rotation,
                        extra.x,
                        screen_has(FRAME_SOFT_SHADOWS),
                    );
                    visibility = point_contact(
                        visibility,
                        shadow_position,
                        receiver,
                        geometric_normal,
                        sphere,
                        local[0].xyz,
                        range,
                        shadow_slot,
                        local[3].w,
                    );
                } else if screen_compiled(FRAME_PROJECTED_SHADOWS) && shadow_slot < 0.0 {
                    visibility = projected_local_shadow(
                        shadow_position,
                        receiver,
                        geometric_normal,
                        sphere,
                        shadow_slot,
                        index,
                        local_shadow_angle,
                        screen_has(FRAME_SOFT_SHADOWS),
                    );
                }
            }
            if screen_has(SCREEN_CONTACT_SHADOWS) && in_screen && (u32(extra.y) & 4u) != 0u
                && visibility > 0.0 && dot(receiver, direction_to_light) > 0.0 {
                visibility *= contact_shadow(
                    shadow_position, receiver, direction_to_light, min(distance_to_light, camera.screen_space.y),
                );
            }
            if keep_debug_vis { response.first_visibility = visibility; }
            if visibility <= 0.0 && (is_rectangle || !world_has(OFF_SURFACE_LAYERS) || layers.subsurface <= 0.0) {
                continue;
            }
            if is_rectangle {
                let axis_u = t_local_lights.lights[index].axis.xyz;
                let unit_v = normalize(cross(local[2].xyz, axis_u / max(length(axis_u), 0.001)));
                let area = ltc_rectangle(
                    world_pos,
                    n,
                    view,
                    f0,
                    roughness,
                    local[0].xyz,
                    axis_u,
                    unit_v * local[3].z,
                );
                let emitted = local[1].rgb * local[1].w * window_squared * visibility * textured
                    * select(cone, 1.0, kind > 2.5);
                var coat_weight = 1.0;
                if world_has(OFF_SURFACE_LAYERS) && layers.clearcoat > 0.0 {
                    let coat = ltc_rectangle(
                        world_pos,
                        layers.coat_normal,
                        view,
                        vec3<f32>(0.04),
                        layers.clearcoat_roughness,
                        local[0].xyz,
                        axis_u,
                        unit_v * local[3].z,
                    );
                    response.layered += emitted * coat.specular * layers.clearcoat;
                    coat_weight = 1.0 - clearcoat_fresnel(layers, clamp(dot(layers.coat_normal, view), 0.0, 1.0));
                }
                response.diffuse += emitted * area.diffuse * coat_weight;
                response.specular += emitted * area.specular * coat_weight;
                continue;
            }
            let radiance = local[1].rgb * local[1].w
                * attenuation * cone * visibility * textured;
            let coat = clearcoat_direct(layers, view, direction_to_light, layers.clearcoat_roughness);
            let under = (1.0 - coat.fresnel)
                * (1.0 - sheen_albedo(layers, clamp(dot(n, view), 0.0, 1.0)));
            var diffuse_factor = ndotl * eon_direct(n, view, direction_to_light, layers);
            if world_has(OFF_SURFACE_LAYERS) && layers.subsurface > 0.0 {
                diffuse_factor = diffuse_response(n, view, direction_to_light, layers);
                if world_has(OFF_LIGHT_SHADOWS) && local[3].y != 0.0
                    && dot(geometric_normal, direction_to_light) < 0.15 {
                    let crossed = local_thickness(world_pos, local, geometric_normal);
                    response.diffuse += local[1].rgb * local[1].w * attenuation * cone * textured * under
                        * subsurface_through(crossed, geometric_normal, view, direction_to_light, layers);
                }
            }
            response.diffuse += radiance * diffuse_factor * under;
            if world_has(OFF_SURFACE_LAYERS) {
                response.layered += radiance * (coat.specular + sheen_direct(n, view, direction_to_light, layers));
            }
            if geometric_ndotl > 0.0 {
                let subtended = extra.x / max(distance_to_light, 0.0028);
                let widened = clamp(roughness + subtended * 0.5, roughness, 1.0);
                response.specular += radiance * under
                    * base_specular(n, view, direction_to_light, f0, widened, layers);
            }
        }
    }
    return response;
}
