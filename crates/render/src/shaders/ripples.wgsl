struct Step {
    corner: vec2<i32>,
    before: vec2<i32>,
    seconds: f32,
    cell: f32,
    stirs: u32,
    unused: u32,
}

struct Stir {
    before: vec2<f32>,
    now: vec2<f32>,
    along: vec2<f32>,
    deep: vec2<f32>,
    radius: f32,
    foam: f32,
    unused: vec2<f32>,
}

@group(0) @binding(0) var<uniform> step_now: Step;
@group(0) @binding(1) var<uniform> map: vec4<f32>;
@group(0) @binding(2) var<storage, read> stirs: array<Stir>;
@group(0) @binding(3) var t_kept: texture_2d<f32>;
@group(0) @binding(4) var t_current: texture_2d<f32>;
@group(0) @binding(5) var s_linear: sampler;
@group(0) @binding(6) var made: texture_storage_2d<rgba16float, write>;

const SIDE: i32 = 256;
const FASTEST: f32 = 2.6;
const DRAG: f32 = 0.45;
const FOAM_FADES: f32 = 0.22;
const SMOOTHING: f32 = 0.02;
const FOAM_SPREADS: f32 = 0.12;
const PUSH: f32 = 0.7;
const HIGHEST: f32 = 0.55;
const EDGE: f32 = 14.0;

fn kept(texel: vec2<i32>) -> vec4<f32> {
    if any(texel < vec2<i32>(0)) || any(texel >= vec2<i32>(SIDE)) {
        return vec4<f32>(0.0);
    }
    return textureLoad(t_kept, texel, 0);
}

fn kept_between(at: vec2<f32>) -> vec4<f32> {
    let low = floor(at);
    let part = at - low;
    let texel = vec2<i32>(low);
    return mix(
        mix(kept(texel), kept(texel + vec2<i32>(1, 0)), part.x),
        mix(kept(texel + vec2<i32>(0, 1)), kept(texel + vec2<i32>(1, 1)), part.x),
        part.y,
    );
}

fn kept_sharp(at: vec2<f32>) -> vec4<f32> {
    let low = floor(at);
    let t = at - low;
    let texel = vec2<i32>(low);
    var across = array<vec2<f32>, 4>(
        t * (t * (1.0 - 0.5 * t) - 0.5),
        1.0 + t * t * (1.5 * t - 2.5),
        t * (0.5 + t * (2.0 - 1.5 * t)),
        t * t * (0.5 * t - 0.5),
    );
    var sum = vec4<f32>(0.0);
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            sum += kept(texel + vec2<i32>(x - 1, y - 1)) * (across[x].x * across[y].y);
        }
    }
    return sum;
}

fn column(stir: Stir, middle: vec2<f32>, at: vec2<f32>, radius: f32) -> f32 {
    let aside = at - middle;
    let along = clamp(dot(aside, stir.along) / max(dot(stir.along, stir.along), 1e-6), -1.0, 1.0);
    return 1.0 - smoothstep(0.3, 1.2, length(aside - stir.along * along) / radius);
}

@compute @workgroup_size(8, 8)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec2<i32>(id.xy);
    let at = (vec2<f32>(step_now.corner + texel) + 0.5) * step_now.cell;

    var current = vec3<f32>(0.0, 0.0, 64.0);
    if map.z > 0.0 {
        let uv = (at - map.xy) / map.z + 0.5;
        if all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0)) {
            current = textureSampleLevel(t_current, s_linear, uv, 0.0).xyz;
        }
    }
    let carried = current.xy * step_now.seconds / step_now.cell;
    let source = texel + step_now.corner - step_now.before;
    var here: vec4<f32>;
    var round: vec4<f32>;
    if dot(carried, carried) < 1e-7 {
        here = kept(source);
        round = kept(source + vec2<i32>(1, 0)) + kept(source - vec2<i32>(1, 0))
            + kept(source + vec2<i32>(0, 1)) + kept(source - vec2<i32>(0, 1));
    } else {
        let place = vec2<f32>(source) - carried;
        here = kept_sharp(place);
        round = kept_between(place + vec2<f32>(1.0, 0.0)) + kept_between(place - vec2<f32>(1.0, 0.0))
            + kept_between(place + vec2<f32>(0.0, 1.0)) + kept_between(place - vec2<f32>(0.0, 1.0));
    }

    let bend = (round.xyz - 4.0 * here.xyz) / (step_now.cell * step_now.cell);
    let speed = min(9.81 * max(current.z, 0.0), FASTEST * FASTEST);
    var rising = here.y + (speed * bend.x + SMOOTHING * bend.y) * step_now.seconds;
    rising *= exp(-DRAG * step_now.seconds);
    var height = here.x + rising * step_now.seconds;
    var foam = max(here.z + FOAM_SPREADS * bend.z * step_now.seconds, 0.0)
        * exp(-FOAM_FADES * step_now.seconds);

    for (var index = 0u; index < step_now.stirs; index++) {
        let stir = stirs[index];
        height += PUSH * (stir.deep.y * column(stir, stir.now, at, stir.radius)
            - stir.deep.x * column(stir, stir.before, at, stir.radius));
        foam = max(foam, stir.foam * column(stir, stir.now, at, stir.radius * 1.2));
    }
    foam = max(foam, 0.7 * smoothstep(0.9, 2.2, -bend.x));

    let inside = vec2<f32>(min(texel, SIDE - 1 - texel));
    let lasting = smoothstep(0.0, EDGE, min(inside.x, inside.y)) * smoothstep(0.0, 0.3, current.z);
    let stays = mix(exp(-12.0 * step_now.seconds), 1.0, lasting);
    height = clamp(height * stays, -HIGHEST, HIGHEST);
    textureStore(made, texel, vec4<f32>(height, rising * stays, foam * stays, 0.0));
}
