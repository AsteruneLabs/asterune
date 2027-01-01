struct Settings {
    values: vec4<f32>,
    tint: vec4<f32>,
    accessibility: vec4<f32>,
    grade_shadows: vec4<f32>,
    grade_midtones: vec4<f32>,
    grade_highlights: vec4<f32>,
    vignette: vec4<f32>,
    vignette_color: vec4<f32>,
    lens: vec4<f32>,
    grain: vec4<f32>,
    frame: vec4<f32>,
}

fn to_world(uv: vec2<f32>) -> vec2<f32> {
    return (uv - settings.frame.xy) / max(settings.frame.zw, vec2<f32>(1e-6));
}
fn from_world(uv: vec2<f32>) -> vec2<f32> {
    return settings.frame.xy + uv * settings.frame.zw;
}
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var<uniform> settings: Settings;
@group(0) @binding(3) var grading_table: texture_3d<f32>;


fn distort(uv: vec2<f32>, strength: f32, fit: f32) -> vec2<f32> {
    let aspect = max(settings.vignette.w, 1e-3);
    var centred = (to_world(uv) - 0.5) * vec2<f32>(aspect, 1.0);
    let r2 = dot(centred, centred);
    centred *= (1.0 + strength * r2) / fit;
    centred /= max(settings.lens.z, 0.1);
    return from_world(centred / vec2<f32>(aspect, 1.0) + 0.5);
}

fn distortion_fit(strength: f32) -> f32 {
    let aspect = max(settings.vignette.w, 1e-3);
    let corner = 0.25 * (aspect * aspect + 1.0);
    return 1.0 + max(strength, 0.0) * corner;
}

fn lens_sample(uv: vec2<f32>) -> vec4<f32> {
    let distortion = settings.lens.y * 0.5;
    let fringe = settings.lens.x * 0.035;
    if distortion == 0.0 && fringe == 0.0 {
        return textureSample(source, source_sampler, uv);
    }
    let fit = distortion_fit(distortion + fringe);
    let green = textureSample(source, source_sampler, distort(uv, distortion, fit));
    if fringe == 0.0 {
        return green;
    }
    let red = textureSample(source, source_sampler, distort(uv, distortion + fringe, fit)).r;
    let blue = textureSample(source, source_sampler, distort(uv, distortion - fringe, fit)).b;
    return vec4<f32>(red, green.g, blue, green.a);
}


fn to_display(linear: vec3<f32>) -> vec3<f32> {
    let low = linear * 12.92;
    let high = 1.055 * pow(max(linear, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, linear <= vec3<f32>(0.0031308));
}

fn from_display(encoded: vec3<f32>) -> vec3<f32> {
    let low = encoded / 12.92;
    let high = pow(max((encoded + 0.055) / 1.055, vec3<f32>(0.0)), vec3<f32>(2.4));
    return select(high, low, encoded <= vec3<f32>(0.04045));
}

fn color_correction(linear: vec3<f32>) -> vec3<f32> {
    let saturation = max(settings.values.z, 0.0);
    let contrast = settings.values.y;
    let brightness = settings.values.x;
    if saturation == 1.0 && contrast == 0.0 && brightness == 0.0 {
        return linear;
    }
    var shown = to_display(max(linear, vec3<f32>(0.0)));
    let luma = dot(shown, vec3<f32>(0.2126, 0.7152, 0.0722));
    shown = mix(vec3<f32>(luma), shown, saturation);
    shown = (shown - 0.5) * (1.0 + contrast) + 0.5 + brightness;
    return from_display(max(shown, vec3<f32>(0.0)));
}

fn grade(linear: vec3<f32>) -> vec3<f32> {
    var rgb = linear;
    let lift = (settings.grade_shadows.rgb - 0.5) * 0.3;
    let gain = 1.0 + (settings.grade_highlights.rgb - 0.5) * 0.8;
    let gamma = 1.0 / max(1.0 + (settings.grade_midtones.rgb - 0.5) * 1.2, vec3<f32>(0.1));
    if any(lift != vec3<f32>(0.0)) || any(gain != vec3<f32>(1.0)) || any(gamma != vec3<f32>(1.0)) {
        var encoded = to_display(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
        encoded = encoded * gain + lift * (1.0 - encoded);
        encoded = pow(max(encoded, vec3<f32>(0.0)), gamma);
        rgb = from_display(encoded);
    }
    let strength = settings.grade_midtones.w;
    if strength > 0.0 {
        let size = f32(textureDimensions(grading_table).x);
        let encoded = to_display(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
        let coordinate = encoded * ((size - 1.0) / size) + 0.5 / size;
        let looked_up = textureSampleLevel(grading_table, source_sampler, coordinate, 0.0).rgb;
        rgb = mix(rgb, from_display(looked_up), strength);
    }
    return rgb;
}


fn grain_hash(p: vec3<f32>) -> f32 {
    var q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yxz + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn film_grain(rgb: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let amount = settings.lens.w;
    if amount <= 0.0 {
        return rgb;
    }
    let pixel = uv * settings.grain.zw / max(settings.grain.x, 0.5);
    let frame = floor(settings.grain.y * 24.0);
    let cell = floor(pixel);
    let f = fract(pixel);
    let s = f * f * (3.0 - 2.0 * f);
    let a = grain_hash(vec3<f32>(cell, frame));
    let b = grain_hash(vec3<f32>(cell + vec2<f32>(1.0, 0.0), frame));
    let c = grain_hash(vec3<f32>(cell + vec2<f32>(0.0, 1.0), frame));
    let d = grain_hash(vec3<f32>(cell + vec2<f32>(1.0, 1.0), frame));
    let noise = mix(mix(a, b, s.x), mix(c, d, s.x), s.y) - 0.5;
    let luma = dot(to_display(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0))), vec3<f32>(0.2126, 0.7152, 0.0722));
    let midtones = 4.0 * luma * (1.0 - luma);
    return max(rgb * (1.0 + noise * amount * 0.6 * (0.3 + midtones)), vec3<f32>(0.0));
}

fn vignette(rgb: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let intensity = settings.vignette.x;
    if intensity <= 0.0 {
        return rgb;
    }
    let aspect = max(settings.vignette.w, 1e-3);
    let centred = (to_world(uv) - 0.5) * vec2<f32>(aspect, 1.0) / (0.5 * sqrt(aspect * aspect + 1.0));
    let distance = length(centred);
    let start = settings.vignette.y;
    let width = max(settings.vignette.z, 0.01);
    let amount = smoothstep(start, start + width, distance) * intensity;
    return mix(rgb, settings.vignette_color.rgb, amount);
}

struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> }

@vertex fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    var positions = array<vec2<f32>, 3>(vec2(-1.0, -3.0), vec2(3.0, 1.0), vec2(-1.0, 1.0));
    var out: Out;
    out.position = vec4(positions[index], 0.0, 1.0);
    out.uv = out.position.xy * vec2(0.5, -0.5) + 0.5;
    return out;
}

@fragment fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let dimensions = vec2<f32>(textureDimensions(source));
    let step = settings.values.w / dimensions;

    var color = lens_sample(in.uv);
    if settings.values.w > 0.0 {
        color *= 0.24;
        color += lens_sample(in.uv + vec2(step.x, 0.0)) * 0.12;
        color += lens_sample(in.uv - vec2(step.x, 0.0)) * 0.12;
        color += lens_sample(in.uv + vec2(0.0, step.y)) * 0.12;
        color += lens_sample(in.uv - vec2(0.0, step.y)) * 0.12;
        color += lens_sample(in.uv + step) * 0.07;
        color += lens_sample(in.uv - step) * 0.07;
        color += lens_sample(in.uv + vec2(step.x, -step.y)) * 0.07;
        color += lens_sample(in.uv + vec2(-step.x, step.y)) * 0.07;
    }
    var rgb = color.rgb;
    rgb = color_correction(rgb);
    rgb = rgb * max(settings.tint.rgb, vec3<f32>(0.0));
    rgb = grade(rgb);
    rgb = vignette(rgb, in.uv);
    rgb = film_grain(rgb, in.uv);
    rgb = accessibility(rgb);
    return vec4(rgb, color.a);
}

fn daltonize(rgb: vec3<f32>, mode: i32) -> vec3<f32> {
    let to_lms = mat3x3<f32>(
        vec3(0.31399022, 0.15537241, 0.01775239),
        vec3(0.63951294, 0.75789446, 0.10944209),
        vec3(0.04649755, 0.08670142, 0.87256922),
    );
    let from_lms = mat3x3<f32>(
        vec3(5.47221206, -1.12524190, 0.02980165),
        vec3(-4.64196010, 2.29317094, -0.19318073),
        vec3(0.16963708, -0.16789520, 1.16364789),
    );
    let lms = to_lms * rgb;
    var simulated = lms;
    if mode == 1 {
        simulated.x = 1.05118294 * lms.y - 0.05116099 * lms.z;
    } else if mode == 2 {
        simulated.y = 0.9513092 * lms.x + 0.04866992 * lms.z;
    } else {
        simulated.z = -0.86744736 * lms.x + 1.86727089 * lms.y;
    }
    let error = rgb - from_lms * simulated;
    var shift: vec3<f32>;
    if mode == 3 {
        shift = vec3(0.7 * error.z + error.x, 0.7 * error.z + error.y, 0.0);
    } else {
        shift = vec3(0.0, 0.7 * error.x + error.y, 0.7 * error.x + error.z);
    }
    return clamp(rgb + shift, vec3(0.0), vec3(1.0));
}

fn accessibility(rgb: vec3<f32>) -> vec3<f32> {
    var out = rgb;
    let mode = i32(settings.accessibility.x + 0.5);
    if mode > 0 {
        out = daltonize(out, mode);
    }
    if settings.accessibility.y > 0.5 {
        out = clamp((out - 0.45) * 1.3 + 0.5, vec3(0.0), vec3(1.0));
    }
    return out;
}
