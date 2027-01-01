@group(0) @binding(1) var t_edges: texture_2d<f32>;
@group(0) @binding(2) var t_area: texture_2d<f32>;
@group(0) @binding(3) var t_search: texture_2d<f32>;
@group(0) @binding(4) var s_linear: sampler;

fn edges_at(coord: vec2<f32>) -> vec2<f32> {
    return textureSampleLevel(t_edges, s_linear, coord, 0.0).rg;
}

fn decode_diag_bilinear(packed: vec2<f32>) -> vec2<f32> {
    let r = packed.r * abs(5.0 * packed.r - 5.0 * 0.75);
    return smaa_round(vec2<f32>(r, packed.g));
}

fn decode_diag_bilinear4(packed: vec4<f32>) -> vec4<f32> {
    let rb = packed.xz * abs(5.0 * packed.xz - 5.0 * 0.75);
    return smaa_round4(vec4<f32>(rb.x, packed.y, rb.y, packed.w));
}

struct DiagSearch {
    found: vec2<f32>,
    e: vec2<f32>,
}

fn search_diag1(texcoord: vec2<f32>, dir: vec2<f32>) -> DiagSearch {
    var coord = vec4<f32>(texcoord, -1.0, 1.0);
    let t = vec3<f32>(smaa.metrics.xy, 1.0);
    var e = vec2<f32>(0.0);
    loop {
        if !(coord.z < f32(SMAA_MAX_SEARCH_STEPS_DIAG - 1) && coord.w > 0.9) {
            break;
        }
        let xyz = t * vec3<f32>(dir, 1.0) + coord.xyz;
        e = edges_at(xyz.xy);
        coord = vec4<f32>(xyz, dot(e, vec2<f32>(0.5)));
    }
    return DiagSearch(coord.zw, e);
}

fn search_diag2(texcoord: vec2<f32>, dir: vec2<f32>) -> DiagSearch {
    var coord = vec4<f32>(texcoord, -1.0, 1.0);
    coord.x += 0.25 * smaa.metrics.x;
    let t = vec3<f32>(smaa.metrics.xy, 1.0);
    var e = vec2<f32>(0.0);
    loop {
        if !(coord.z < f32(SMAA_MAX_SEARCH_STEPS_DIAG - 1) && coord.w > 0.9) {
            break;
        }
        let xyz = t * vec3<f32>(dir, 1.0) + coord.xyz;
        e = decode_diag_bilinear(edges_at(xyz.xy));
        coord = vec4<f32>(xyz, dot(e, vec2<f32>(0.5)));
    }
    return DiagSearch(coord.zw, e);
}

fn area_diag(dist: vec2<f32>, e: vec2<f32>, offset: f32) -> vec2<f32> {
    var texcoord = vec2<f32>(SMAA_AREATEX_MAX_DISTANCE_DIAG) * e + dist;
    texcoord = SMAA_AREATEX_PIXEL_SIZE * texcoord + 0.5 * SMAA_AREATEX_PIXEL_SIZE;
    texcoord.x += 0.5;
    texcoord.y += SMAA_AREATEX_SUBTEX_SIZE * offset;
    return textureSampleLevel(t_area, s_linear, texcoord, 0.0).rg;
}

fn calculate_diag_weights(texcoord: vec2<f32>, e: vec2<f32>, subsample: vec4<f32>) -> vec2<f32> {
    var weights = vec2<f32>(0.0);
    let metrics = smaa.metrics;

    var d = vec4<f32>(0.0);
    if e.r > 0.0 {
        let left = search_diag1(texcoord, vec2<f32>(-1.0, 1.0));
        d.x = left.found.x + f32(left.e.y > 0.9);
        d.z = left.found.y;
    }
    let right = search_diag1(texcoord, vec2<f32>(1.0, -1.0));
    d.y = right.found.x;
    d.w = right.found.y;

    if d.x + d.y > 2.0 {
        let coords = vec4<f32>(-d.x + 0.25, d.x, d.y, -d.y - 0.25) * metrics.xyxy + texcoord.xyxy;
        let fetched = vec4<f32>(
            textureSampleLevel(t_edges, s_linear, coords.xy, 0.0, vec2<i32>(-1, 0)).rg,
            textureSampleLevel(t_edges, s_linear, coords.zw, 0.0, vec2<i32>(1, 0)).rg,
        );
        let decoded = decode_diag_bilinear4(fetched);
        let c = vec4<f32>(decoded.y, decoded.x, decoded.w, decoded.z);
        let cc = select(2.0 * c.xz + c.yw, vec2<f32>(0.0), d.zw >= vec2<f32>(0.9));
        weights += area_diag(d.xy, cc, subsample.z);
    }

    let up = search_diag2(texcoord, vec2<f32>(-1.0, -1.0));
    d.x = up.found.x;
    d.z = up.found.y;
    if textureSampleLevel(t_edges, s_linear, texcoord, 0.0, vec2<i32>(1, 0)).r > 0.0 {
        let down = search_diag2(texcoord, vec2<f32>(1.0, 1.0));
        d.y = down.found.x + f32(down.e.y > 0.9);
        d.w = down.found.y;
    } else {
        d.y = 0.0;
        d.w = 0.0;
    }

    if d.x + d.y > 2.0 {
        let coords = vec4<f32>(-d.x, -d.x, d.y, d.y) * metrics.xyxy + texcoord.xyxy;
        let c = vec4<f32>(
            textureSampleLevel(t_edges, s_linear, coords.xy, 0.0, vec2<i32>(-1, 0)).g,
            textureSampleLevel(t_edges, s_linear, coords.xy, 0.0, vec2<i32>(0, -1)).r,
            textureSampleLevel(t_edges, s_linear, coords.zw, 0.0, vec2<i32>(1, 0)).gr,
        );
        let cc = select(2.0 * c.xz + c.yw, vec2<f32>(0.0), d.zw >= vec2<f32>(0.9));
        weights += area_diag(d.xy, cc, subsample.w).gr;
    }
    return weights;
}

fn search_length(e: vec2<f32>, offset: f32) -> f32 {

    var scale = SMAA_SEARCHTEX_SIZE * vec2<f32>(0.5, -1.0);
    var bias = SMAA_SEARCHTEX_SIZE * vec2<f32>(offset, 1.0);
    scale += vec2<f32>(-1.0, 1.0);
    bias += vec2<f32>(0.5, -0.5);
    scale *= 1.0 / SMAA_SEARCHTEX_PACKED_SIZE;
    bias *= 1.0 / SMAA_SEARCHTEX_PACKED_SIZE;
    return textureSampleLevel(t_search, s_linear, scale * e + bias, 0.0).r;
}

fn search_x_left(start: vec2<f32>, end: f32) -> f32 {
    var texcoord = start;
    var e = vec2<f32>(0.0, 1.0);
    loop {
        if !(texcoord.x > end && e.g > 0.8281 && e.r == 0.0) {
            break;
        }
        e = edges_at(texcoord);
        texcoord = -vec2<f32>(2.0, 0.0) * smaa.metrics.xy + texcoord;
    }
    let offset = -(255.0 / 127.0) * search_length(e, 0.0) + 3.25;
    return smaa.metrics.x * offset + texcoord.x;
}

fn search_x_right(start: vec2<f32>, end: f32) -> f32 {
    var texcoord = start;
    var e = vec2<f32>(0.0, 1.0);
    loop {
        if !(texcoord.x < end && e.g > 0.8281 && e.r == 0.0) {
            break;
        }
        e = edges_at(texcoord);
        texcoord = vec2<f32>(2.0, 0.0) * smaa.metrics.xy + texcoord;
    }
    let offset = -(255.0 / 127.0) * search_length(e, 0.5) + 3.25;
    return -smaa.metrics.x * offset + texcoord.x;
}

fn search_y_up(start: vec2<f32>, end: f32) -> f32 {
    var texcoord = start;
    var e = vec2<f32>(1.0, 0.0);
    loop {
        if !(texcoord.y > end && e.r > 0.8281 && e.g == 0.0) {
            break;
        }
        e = edges_at(texcoord);
        texcoord = -vec2<f32>(0.0, 2.0) * smaa.metrics.xy + texcoord;
    }
    let offset = -(255.0 / 127.0) * search_length(e.gr, 0.0) + 3.25;
    return smaa.metrics.y * offset + texcoord.y;
}

fn search_y_down(start: vec2<f32>, end: f32) -> f32 {
    var texcoord = start;
    var e = vec2<f32>(1.0, 0.0);
    loop {
        if !(texcoord.y < end && e.r > 0.8281 && e.g == 0.0) {
            break;
        }
        e = edges_at(texcoord);
        texcoord = vec2<f32>(0.0, 2.0) * smaa.metrics.xy + texcoord;
    }
    let offset = -(255.0 / 127.0) * search_length(e.gr, 0.5) + 3.25;
    return -smaa.metrics.y * offset + texcoord.y;
}

fn area(dist: vec2<f32>, e1: f32, e2: f32, offset: f32) -> vec2<f32> {
    var texcoord = vec2<f32>(SMAA_AREATEX_MAX_DISTANCE) * smaa_round(4.0 * vec2<f32>(e1, e2)) + dist;
    texcoord = SMAA_AREATEX_PIXEL_SIZE * texcoord + 0.5 * SMAA_AREATEX_PIXEL_SIZE;
    texcoord.y = SMAA_AREATEX_SUBTEX_SIZE * offset + texcoord.y;
    return textureSampleLevel(t_area, s_linear, texcoord, 0.0).rg;
}

fn horizontal_corner(weights: vec2<f32>, texcoord: vec4<f32>, d: vec2<f32>) -> vec2<f32> {
    let left_right = step(d.xy, d.yx);

    let rounding = (1.0 - SMAA_CORNER_ROUNDING_NORM) * left_right / (left_right.x + left_right.y);
    var factor = vec2<f32>(1.0);
    factor.x -= rounding.x * textureSampleLevel(t_edges, s_linear, texcoord.xy, 0.0, vec2<i32>(0, 1)).r;
    factor.x -= rounding.y * textureSampleLevel(t_edges, s_linear, texcoord.zw, 0.0, vec2<i32>(1, 1)).r;
    factor.y -= rounding.x * textureSampleLevel(t_edges, s_linear, texcoord.xy, 0.0, vec2<i32>(0, -2)).r;
    factor.y -= rounding.y * textureSampleLevel(t_edges, s_linear, texcoord.zw, 0.0, vec2<i32>(1, -2)).r;
    return weights * saturate(factor);
}

fn vertical_corner(weights: vec2<f32>, texcoord: vec4<f32>, d: vec2<f32>) -> vec2<f32> {
    let left_right = step(d.xy, d.yx);
    let rounding = (1.0 - SMAA_CORNER_ROUNDING_NORM) * left_right / (left_right.x + left_right.y);
    var factor = vec2<f32>(1.0);
    factor.x -= rounding.x * textureSampleLevel(t_edges, s_linear, texcoord.xy, 0.0, vec2<i32>(1, 0)).g;
    factor.x -= rounding.y * textureSampleLevel(t_edges, s_linear, texcoord.zw, 0.0, vec2<i32>(1, 1)).g;
    factor.y -= rounding.x * textureSampleLevel(t_edges, s_linear, texcoord.xy, 0.0, vec2<i32>(-2, 0)).g;
    factor.y -= rounding.y * textureSampleLevel(t_edges, s_linear, texcoord.zw, 0.0, vec2<i32>(-2, 1)).g;
    return weights * saturate(factor);
}

@fragment
fn fs_weights(in: FullscreenOut) -> @location(0) vec4<f32> {
    let metrics = smaa.metrics;

    let subsample = smaa.subsample;
    let pixcoord = in.position.xy;
    let texcoord = pixcoord * metrics.xy;
    let offset0 = metrics.xyxy * vec4<f32>(-0.25, -0.125, 1.25, -0.125) + texcoord.xyxy;
    let offset1 = metrics.xyxy * vec4<f32>(-0.125, -0.25, -0.125, 1.25) + texcoord.xyxy;
    let offset2 = metrics.xxyy * vec4<f32>(-2.0, 2.0, -2.0, 2.0) * f32(SMAA_MAX_SEARCH_STEPS)
        + vec4<f32>(offset0.xz, offset1.yw);

    var weights = vec4<f32>(0.0);
    var e = edges_at(texcoord);

    if e.g > 0.0 {
        let diagonal = calculate_diag_weights(texcoord, e, subsample);
        weights = vec4<f32>(diagonal, weights.zw);
        if diagonal.x == -diagonal.y {
            var coords = vec3<f32>(0.0);
            coords.x = search_x_left(offset0.xy, offset2.x);
            coords.y = offset1.y;
            let e1 = edges_at(coords.xy).r;
            coords.z = search_x_right(offset0.zw, offset2.y);
            let d = abs(smaa_round(metrics.zz * vec2<f32>(coords.x, coords.z) - pixcoord.xx));
            let sqrt_d = sqrt(d);
            let e2 = textureSampleLevel(t_edges, s_linear, coords.zy, 0.0, vec2<i32>(1, 0)).r;
            var horizontal = area(sqrt_d, e1, e2, subsample.y);
            coords.y = texcoord.y;
            horizontal = horizontal_corner(horizontal, coords.xyzy, d);
            weights = vec4<f32>(horizontal, weights.zw);
        } else {
            e.r = 0.0;
        }
    }

    if e.r > 0.0 {
        var coords = vec3<f32>(0.0);
        coords.y = search_y_up(offset1.xy, offset2.z);
        coords.x = offset0.x;
        let e1 = edges_at(coords.xy).g;
        coords.z = search_y_down(offset1.zw, offset2.w);
        let d = abs(smaa_round(metrics.ww * vec2<f32>(coords.y, coords.z) - pixcoord.yy));
        let sqrt_d = sqrt(d);
        let e2 = textureSampleLevel(t_edges, s_linear, coords.xz, 0.0, vec2<i32>(0, 1)).g;
        var vertical = area(sqrt_d, e1, e2, subsample.x);
        coords.x = texcoord.x;
        vertical = vertical_corner(vertical, coords.xyxz, d);
        weights = vec4<f32>(weights.xy, vertical);
    }
    return weights;
}
