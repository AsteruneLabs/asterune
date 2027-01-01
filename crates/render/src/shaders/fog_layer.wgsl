const FOG_LAYER_PI: f32 = 3.14159265359;
const FOG_LAYER_REACH: f32 = 1.0e6;

fn fog_layer_active() -> bool {
    return atmosphere.fog_layer_light.w > 0.5;
}

fn fog_layer_in_froxels() -> bool {
    return atmosphere.fog_layer_light.w > 1.5;
}

fn fog_layer_hg(cosine: f32, g: f32) -> f32 {
    let gg = g * g;
    let d = max(1.0 + gg - 2.0 * g * cosine, 1e-4);
    return (1.0 - gg) / (4.0 * FOG_LAYER_PI * d * sqrt(d));
}

fn fog_sun_scattering(cosine: f32, g: f32, depth: f32, multiple: f32) -> f32 {
    var total = FOG_LAYER_PI * fog_layer_hg(cosine, g) * exp(-depth);
    if multiple <= 0.0 || depth <= 0.0 {
        return total;
    }
    let thick = 1.0 - exp(-depth);
    var strength = 1.0;
    var reach = 1.0;
    var spread = 1.0;
    for (var order = 1; order < 4; order += 1) {
        strength *= 0.55 * multiple;
        reach *= 0.4;
        spread *= 0.5;
        total += thick * strength * FOG_LAYER_PI * fog_layer_hg(cosine, g * spread) * exp(-depth * reach);
    }
    return total;
}

fn fog_layer_mean(from_height: f32, to_height: f32) -> f32 {
    let inverse = atmosphere.fog_layer.z;
    if inverse <= 0.0 {
        return 1.0;
    }
    let low = min(from_height, to_height);
    let high = max(from_height, to_height);
    let span = high - low;
    if span < 1e-3 {
        return exp(-max(low, 0.0) * inverse);
    }
    if high <= 0.0 {
        return 1.0;
    }
    let below = clamp(-low / span, 0.0, 1.0);
    let above = (exp(-max(low, 0.0) * inverse) - exp(-high * inverse)) / (inverse * span);
    return below + above;
}

fn fog_layer_eye_height() -> f32 {
    return atmosphere.fog_layer_origin.y - atmosphere.fog_layer.y;
}

fn fog_layer_depth(rise: f32, begin: f32, end: f32) -> f32 {
    let start = max(begin, atmosphere.fog_layer.w);
    let stop = min(end, FOG_LAYER_REACH);
    if stop <= start {
        return 0.0;
    }
    let eye = fog_layer_eye_height();
    let mean = fog_layer_mean(eye + rise * start, eye + rise * stop);
    return atmosphere.fog_layer.x * mean * (stop - start);
}

fn fog_layer_sun_depth(height: f32, sun_y: f32) -> f32 {
    let inverse = atmosphere.fog_layer.z;
    if inverse <= 0.0 {
        return 0.0;
    }
    let rise = max(sun_y, 0.04);
    let above = exp(-max(height, 0.0) * inverse) / inverse;
    return atmosphere.fog_layer.x * (above + max(-height, 0.0)) / rise;
}

fn fog_layer_centre(from_height: f32, to_height: f32) -> f32 {
    let low = min(from_height, to_height);
    let high = max(from_height, to_height);
    let inverse = atmosphere.fog_layer.z;
    if inverse <= 0.0 || high - low < 1e-3 {
        return 0.5 * (low + high);
    }
    let below = max(min(high, 0.0) - low, 0.0);
    let floor = max(low, 0.0);
    let span = max(high, 0.0) - floor;
    let fade = exp(-span * inverse);
    let above = exp(-floor * inverse) * (1.0 - fade) / inverse;
    var above_centre = floor + 0.5 * span;
    if span * inverse > 1e-3 {
        above_centre = floor + 1.0 / inverse - span * fade / max(1.0 - fade, 1e-6);
    }
    let below_centre = 0.5 * (low + min(high, 0.0));
    return (below * below_centre + above * above_centre) / max(below + above, 1e-6);
}

fn fog_layer_source(view: vec3<f32>, height: f32, sun_visibility: f32, ambient: vec3<f32>) -> vec3<f32> {
    let sun = normalize(atmosphere.sun_direction.xyz);
    let depth = fog_layer_sun_depth(height, sun.y);
    let phase = fog_sun_scattering(
        dot(view, sun),
        atmosphere.fog_layer_color.w,
        depth,
        atmosphere.fog_layer_emission.w,
    );
    let light = atmosphere.key.rgb * (phase * sun_visibility * atmosphere.fog_layer_light.x)
        + ambient * atmosphere.fog_layer_light.y;
    return atmosphere.fog_layer_color.rgb * light + atmosphere.fog_layer_emission.rgb;
}

fn fog_layer_segment(view: vec3<f32>, begin: f32, end: f32) -> vec4<f32> {
    let depth = fog_layer_depth(view.y, begin, end) * atmosphere.fog_layer_origin.w;
    if depth <= 1e-6 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let transmittance = exp(-depth);
    let start = max(begin, atmosphere.fog_layer.w);
    let stop = min(end, start + 1.0e4);
    let eye = fog_layer_eye_height();
    let centre = fog_layer_centre(eye + view.y * start, eye + view.y * stop);
    let height = mix(eye + view.y * start, centre, transmittance);
    let source = fog_layer_source(view, height, 1.0, fog_layer_skylight());
    return vec4<f32>(source * (1.0 - transmittance), transmittance);
}

fn scene_fog_active() -> bool {
    return volumetric_fog_active() || fog_layer_active();
}

fn scene_fog_transmittance(view: vec3<f32>, distance: f32) -> f32 {
    var transmittance = 1.0;
    var begin = 0.0;
    if volumetric_fog_active() {
        transmittance = volumetric_fog(view, distance).a;
        if fog_layer_in_froxels() {
            begin = atmosphere.fog.x;
        }
    }
    if fog_layer_active() && distance > begin {
        transmittance *= exp(-fog_layer_depth(view.y, begin, distance) * atmosphere.fog_layer_origin.w);
    }
    return transmittance;
}

/// RGB stores scattered light and alpha stores transmittance.
fn scene_fog(view: vec3<f32>, distance: f32) -> vec4<f32> {
    var fog = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    var begin = 0.0;
    if volumetric_fog_active() {
        fog = volumetric_fog(view, distance);
        if fog_layer_in_froxels() {
            begin = atmosphere.fog.x;
        }
    }
    if fog_layer_active() && distance > begin {
        let layer = fog_layer_segment(view, begin, distance);
        fog = vec4<f32>(fog.rgb + fog.a * layer.rgb, fog.a * layer.a);
    }
    return fog;
}
