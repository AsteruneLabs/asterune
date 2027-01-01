const TONEMAPPER_NEUTRAL: u32 = 0u;
const TONEMAPPER_AGX: u32 = 1u;
const TONEMAPPER_ACES: u32 = 2u;
const TONEMAPPER_TONY_MC_MAPFACE: u32 = 3u;
const TONEMAPPER_NONE: u32 = 4u;

@group(0) @binding(4) var t_tony_mc_mapface: texture_3d<f32>;
@group(0) @binding(5) var s_tony_mc_mapface: sampler;

fn tonemap_curve(color_in: vec3<f32>, method: u32) -> vec3<f32> {
    let color = max(color_in, vec3<f32>(0.0));
    switch method {
        case TONEMAPPER_AGX: { return agx(color); }
        case TONEMAPPER_ACES: { return aces_fitted(color); }
        case TONEMAPPER_TONY_MC_MAPFACE: { return tony_mc_mapface(color); }
        case TONEMAPPER_NONE: { return color; }
        default: { return pbr_neutral(color); }
    }
}


fn pbr_neutral(color_in: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.15;
    var color = color_in;

    let darkest = min(color.r, min(color.g, color.b));
    let offset = select(0.04, darkest - 6.25 * darkest * darkest, darkest < 0.08);
    color -= vec3<f32>(offset);

    let peak = max(color.r, max(color.g, color.b));
    if peak < start_compression {
        return color;
    }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    color *= new_peak / peak;

    let blend = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(color, vec3<f32>(new_peak), blend);
}


const AGX_CONTRAST: f32 = 1.25;
const AGX_CROSSOVER: f32 = 0.18;
const AGX_TOE_A: f32 = 0.534111561194757;
const AGX_SLOPE: f32 = 1.025;
const AGX_W: f32 = 324.415125;

fn agx_curve(x: vec3<f32>) -> vec3<f32> {
    let shoulder_max = 1.0 - AGX_CROSSOVER;
    var s = x - AGX_CROSSOVER;
    let slope_s = AGX_SLOPE * s;
    s = slope_s * (1.0 + s / AGX_W) / (1.0 + slope_s / shoulder_max) + AGX_CROSSOVER;
    var t = pow(x, vec3<f32>(AGX_CONTRAST));
    t = t / (t + AGX_TOE_A);
    return select(s, t, x < vec3<f32>(AGX_CROSSOVER));
}

fn agx(color: vec3<f32>) -> vec3<f32> {
    let inset = mat3x3<f32>(
        0.544814746488245, 0.140416948464053, 0.0888104196149096,
        0.373787398372697, 0.754137554567394, 0.178871756420858,
        0.0813978551390581, 0.105445496968552, 0.732317823964232,
    );
    let outset = mat3x3<f32>(
        1.96488741169489, -0.299313364904742, -0.164352742528393,
        -0.855988495690215, 1.32639796461980, -0.238183969428088,
        -0.108898916004672, -0.0270845997150571, 1.40253671195648,
    );
    let curved = min(agx_curve(inset * color), vec3<f32>(1.0));
    return max(outset * curved, vec3<f32>(0.0));
}


fn aces_fitted(color: vec3<f32>) -> vec3<f32> {
    let rgb_to_rrt = mat3x3<f32>(
        vec3<f32>(0.59719, 0.35458, 0.04823),
        vec3<f32>(0.07600, 0.90834, 0.01566),
        vec3<f32>(0.02840, 0.13383, 0.83777),
    );
    let odt_to_rgb = mat3x3<f32>(
        vec3<f32>(1.60475, -0.53108, -0.07367),
        vec3<f32>(-0.10208, 1.10813, -0.00605),
        vec3<f32>(-0.00327, -0.07276, 1.07602),
    );
    let v = color * rgb_to_rrt;
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.4329510) + 0.238081;
    return with_hue_of(color, saturate((a / b) * odt_to_rgb));
}

fn with_hue_of(color: vec3<f32>, mapped: vec3<f32>) -> vec3<f32> {
    let low = min(color.r, min(color.g, color.b));
    let high = max(color.r, max(color.g, color.b));
    let range = max(high - low, 1e-6);
    let pure = smoothstep(0.85, 0.98, range / max(high, 1e-6));
    let darkest = min(mapped.r, min(mapped.g, mapped.b)) * 0.4;
    let brightest = max(mapped.r, max(mapped.g, mapped.b));
    let kept = mix(vec3<f32>(darkest), vec3<f32>(brightest), (color - low) / range);
    return mix(mapped, kept, pure);
}


fn tony_mc_mapface(color: vec3<f32>) -> vec3<f32> {
    let size = 48.0;
    let encoded = color / (color + 1.0);
    let uv = encoded * ((size - 1.0) / size) + 0.5 / size;
    return textureSampleLevel(t_tony_mc_mapface, s_tony_mc_mapface, saturate(uv), 0.0).rgb;
}

fn dither(pixel: vec2<f32>) -> f32 {
    let magic = vec3<f32>(0.06711056, 0.00583715, 52.9829189);
    let a = fract(magic.z * fract(dot(pixel, magic.xy)));
    let b = fract(magic.z * fract(dot(pixel + vec2<f32>(37.0, 17.0), magic.xy)));
    return (a + b - 1.0) / 255.0;
}

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
    let lo = color * 12.92;
    let hi = 1.055 * pow(color, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, color <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    let lo = color / 12.92;
    let hi = pow((color + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, color <= vec3<f32>(0.04045));
}

