@group(0) @binding(40) var transmittance_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(41) var multiscattering_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(42) var sky_view_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(43) var aerial_out: texture_storage_3d<rgba16float, write>;

const TRANSMITTANCE_SAMPLES: f32 = 40.0;
const MULTISCATTERING_SAMPLES: f32 = 20.0;
const SKY_VIEW_SAMPLES: f32 = 48.0;
const AERIAL_STEPS_PER_SLICE: f32 = 4.0;

@compute @workgroup_size(8, 8, 1)
fn build_transmittance(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(vec2<f32>(id.xy) >= ATMOSPHERE_TRANSMITTANCE_SIZE) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / ATMOSPHERE_TRANSMITTANCE_SIZE;
    let r_mu = atmosphere_transmittance_r_mu(uv);
    let reach = atmosphere_ray_length(r_mu.x, r_mu.y);
    var depth = vec3<f32>(0.0);
    var previous = 0.0;
    for (var step = 0.0; step < TRANSMITTANCE_SAMPLES; step += 1.0) {
        let t = reach * (step + ATMOSPHERE_SAMPLE_OFFSET) / TRANSMITTANCE_SAMPLES;
        let r = sqrt(t * t + 2.0 * r_mu.x * r_mu.y * t + r_mu.x * r_mu.x);
        depth += atmosphere_medium(r).extinction * (t - previous);
        previous = t;
    }
    textureStore(transmittance_out, id.xy, vec4<f32>(exp(-depth), 1.0));
}


var<workgroup> second_order: array<vec3<f32>, 64>;
var<workgroup> transfer: array<vec3<f32>, 64>;

fn plastic_sequence(n: u32) -> vec2<f32> {
    return fract(vec2<f32>(0.5) + f32(n) * vec2<f32>(0.75487766624669276, 0.56984029099805327));
}

fn square_to_sphere(uv: vec2<f32>) -> vec3<f32> {
    let phi = ATMOSPHERE_TAU * uv.y;
    let z = 2.0 * uv.x - 1.0;
    let ring = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(ring * cos(phi), z, ring * sin(phi));
}

@compute @workgroup_size(1, 1, 64)
fn build_multiscattering(@builtin(global_invocation_id) id: vec3<u32>) {
    let uv = (vec2<f32>(id.xy) + 0.5) / ATMOSPHERE_MULTISCATTERING_SIZE;
    let unit = atmosphere_sub_uv_to_unit(uv, ATMOSPHERE_MULTISCATTERING_SIZE);
    let r = mix(atmosphere_bottom() + 1e-3, atmosphere_top(), clamp(unit.y, 0.0, 1.0));
    let mu_sun = clamp(unit.x * 2.0 - 1.0, -1.0, 1.0);
    let sun = vec3<f32>(sqrt(max(1.0 - mu_sun * mu_sun, 0.0)), mu_sun, 0.0);
    let ray = square_to_sphere(plastic_sequence(id.z));
    let origin = vec3<f32>(0.0, r, 0.0);

    let mu = ray.y;
    let reach = atmosphere_ray_length(r, mu);
    let dt = reach / MULTISCATTERING_SAMPLES;
    var throughput = vec3<f32>(1.0);
    var light = vec3<f32>(0.0);
    var scattered = vec3<f32>(0.0);
    for (var step = 0.0; step < MULTISCATTERING_SAMPLES; step += 1.0) {
        let t = dt * (step + 0.5);
        let position = origin + ray * t;
        let local_r = length(position);
        let up = position / local_r;
        let medium = atmosphere_medium(local_r);
        let step_transmittance = exp(-medium.extinction * dt);
        let extinction = max(medium.extinction, ATMOSPHERE_MIN_EXTINCTION);
        scattered += throughput * (medium.scattering - medium.scattering * step_transmittance) / extinction;
        let local_mu = dot(sun, up);
        let visible = select(1.0, 0.0, atmosphere_hits_ground(local_r, local_mu));
        let sunlight = atmosphere_sample_transmittance(local_r, local_mu) * visible;
        let source = medium.scattering * sunlight * 0.07957747155;
        light += throughput * (source - source * step_transmittance) / extinction;
        throughput *= step_transmittance;
    }
    if atmosphere_hits_ground(r, mu) {
        let surface = origin + ray * reach;
        let normal = normalize(surface);
        let local_mu = dot(sun, normal);
        let sunlight = atmosphere_sample_transmittance(atmosphere_bottom(), local_mu);
        light += throughput * sunlight * max(local_mu, 0.0) * atmosphere.planet.w * 0.31830988618;
    }
    let weight = 4.0 * ATMOSPHERE_PI / 64.0;
    second_order[id.z] = light * weight;
    transfer[id.z] = scattered * weight;
    workgroupBarrier();
    for (var stride = 32u; stride > 0u; stride >>= 1u) {
        if id.z < stride {
            second_order[id.z] += second_order[id.z + stride];
            transfer[id.z] += transfer[id.z + stride];
        }
        workgroupBarrier();
    }
    if id.z != 0u {
        return;
    }
    let isotropic = 0.07957747155;
    let l2 = second_order[0] * isotropic;
    let f = transfer[0] * isotropic;
    let psi = l2 / max(vec3<f32>(1.0) - f, vec3<f32>(1e-3));
    textureStore(multiscattering_out, id.xy, vec4<f32>(psi, 1.0));
}


@compute @workgroup_size(8, 8, 1)
fn build_sky_view(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(vec2<f32>(id.xy) >= ATMOSPHERE_SKY_VIEW_SIZE) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / ATMOSPHERE_SKY_VIEW_SIZE;
    let origin = atmosphere.camera.xyz;
    let r = length(origin);
    let direction = atmosphere_sky_view_direction(r, uv);
    let march = atmosphere_march(origin, direction, 1e9, SKY_VIEW_SAMPLES, true);
    textureStore(sky_view_out, id.xy, vec4<f32>(march.inscattering, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn build_aerial(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(vec2<f32>(id.xy) >= ATMOSPHERE_AERIAL_SIZE.xy) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / ATMOSPHERE_AERIAL_SIZE.xy;
    let direction = atmosphere_aerial_direction(uv);
    let origin = atmosphere.camera.xyz;
    var inscattering = vec3<f32>(0.0);
    var throughput = vec3<f32>(1.0);
    var previous = 0.0;
    var begin = 0.0;
    for (var slice = 0u; slice < u32(ATMOSPHERE_AERIAL_SIZE.z); slice += 1u) {
        let end = atmosphere_aerial_slice_distance(f32(slice));
        for (var step = 0.0; step < AERIAL_STEPS_PER_SLICE; step += 1.0) {
            let t = mix(begin, end, (step + ATMOSPHERE_SAMPLE_OFFSET) / AERIAL_STEPS_PER_SLICE);
            let dt = t - previous;
            previous = t;
            let position = origin + direction * t;
            let local_r = length(position);
            if local_r < atmosphere_bottom() {
                continue;
            }
            let medium = atmosphere_medium(local_r);
            let step_transmittance = exp(-medium.extinction * dt);
            let source = atmosphere_inscattering(position, direction, medium);
            inscattering += throughput * (source - source * step_transmittance)
                / max(medium.extinction, ATMOSPHERE_MIN_EXTINCTION);
            throughput *= step_transmittance;
        }
        begin = end;
        let mean = (throughput.r + throughput.g + throughput.b) / 3.0;
        textureStore(aerial_out, vec3<u32>(id.xy, slice), vec4<f32>(inscattering, mean));
    }
}
