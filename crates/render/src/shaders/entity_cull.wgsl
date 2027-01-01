struct StaticInstanceRaw {
    model_0: vec4<f32>,
    model_1: vec4<f32>,
    model_2: vec4<f32>,
    model_3: vec4<f32>,
    base_color: vec4<f32>,
    part_params: vec4<f32>,
    part_meta: vec4<u32>,
}

struct EntityFrame {
    planes: array<vec4<f32>, 6>,
    eye: vec4<f32>,
    shadow: vec4<f32>,
    counts: vec4<u32>,
    wind: vec4<f32>,
    limits: vec4<f32>,
    cascades: array<mat4x4<f32>, CASCADES>,
    fits: array<vec4<f32>, CASCADES>,
    casters: vec4<f32>,
}

const CASCADES: u32 = 6u;

struct EntityDraw {
    color: vec4<f32>,
    size: vec4<f32>,
    params: vec4<f32>,
    part_meta: vec4<u32>,
    shape: vec4<u32>,
    offset: vec4<f32>,
    rotation: vec4<f32>,
    extra: vec4<f32>,
}

@group(0) @binding(0) var<uniform> frame: EntityFrame;
@group(0) @binding(1) var<storage, read> ranges: array<vec2<u32>>;
@group(0) @binding(2) var<storage, read> data: array<u32>;
@group(0) @binding(3) var<storage, read> previous_data: array<u32>;
@group(0) @binding(4) var<storage, read> draws: array<EntityDraw>;
@group(0) @binding(5) var<storage, read_write> counters: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read_write> instances: array<StaticInstanceRaw>;
@group(0) @binding(7) var<storage, read_write> previous: array<mat4x4<f32>>;
@group(0) @binding(8) var<storage, read_write> shadow_instances: array<StaticInstanceRaw>;
@group(0) @binding(9) var<storage, read_write> indirect: array<u32>;

fn word(index: u32) -> f32 {
    return bitcast<f32>(data[index]);
}

fn previous_word(index: u32) -> f32 {
    return bitcast<f32>(previous_data[index]);
}

fn rotation_at(words: u32, last: bool) -> vec4<f32> {
    var low: u32;
    var high: u32;
    if last {
        low = previous_data[words];
        high = previous_data[words + 1u];
    } else {
        low = data[words];
        high = data[words + 1u];
    }
    return normalize(vec4<f32>(unpack2x16snorm(low), unpack2x16snorm(high)));
}

fn rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn multiply(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        a.w * b.xyz + b.w * a.xyz + cross(a.xyz, b.xyz),
        a.w * b.w - dot(a.xyz, b.xyz),
    );
}

fn model_matrix(position: vec3<f32>, q: vec4<f32>, scale: vec3<f32>) -> mat4x4<f32> {
    let x2 = q.x + q.x;
    let y2 = q.y + q.y;
    let z2 = q.z + q.z;
    let xx = q.x * x2;
    let xy = q.x * y2;
    let xz = q.x * z2;
    let yy = q.y * y2;
    let yz = q.y * z2;
    let zz = q.z * z2;
    let wx = q.w * x2;
    let wy = q.w * y2;
    let wz = q.w * z2;
    return mat4x4<f32>(
        vec4<f32>(1.0 - (yy + zz), xy + wz, xz - wy, 0.0) * scale.x,
        vec4<f32>(xy - wz, 1.0 - (xx + zz), yz + wx, 0.0) * scale.y,
        vec4<f32>(xz + wy, yz - wx, 1.0 - (xx + yy), 0.0) * scale.z,
        vec4<f32>(position, 1.0),
    );
}

fn in_frustum(center: vec3<f32>, radius: f32) -> bool {
    for (var plane = 0u; plane < 6u; plane += 1u) {
        if dot(frame.planes[plane].xyz, center) + frame.planes[plane].w < -radius {
            return false;
        }
    }
    return true;
}

fn part_model(
    position: vec3<f32>,
    rotation: vec4<f32>,
    scale: f32,
    d: EntityDraw,
    stiffness: f32,
    phase: f32,
    time: f32,
) -> mat4x4<f32> {
    var turn = multiply(rotation, d.rotation);
    var centre = position + rotate(rotation, d.offset.xyz * scale);
    if d.offset.w > 0.5 && stiffness > 0.0 {
        let height = max(d.offset.y * scale, 0.0);
        let gust = sin(time * 1.7 + phase) + 0.35 * sin(time * 3.9 + phase * 1.3);
        let lean = stiffness * gust;
        let along = vec3<f32>(frame.wind.x, 0.0, frame.wind.y);
        centre += along * (lean * height);
        let axis = vec3<f32>(frame.wind.y, 0.0, -frame.wind.x);
        let half = lean * 0.5;
        turn = multiply(vec4<f32>(axis * sin(half), cos(half)), turn);
    }
    return model_matrix(centre, turn, d.size.xyz * scale);
}

const THIN_FROM: f32 = 0.75;
const FADE_OVER: f32 = 0.3;

fn lot_of(slot: u32) -> f32 {
    let n = frame.counts.z;
    var h = ((data[5u * n + slot] ^ 0x3f800000u) * 0x9e3779b1u)
        ^ (data[12u * n + slot] * 0x85ebca77u);
    h = (h ^ (h >> 15u)) * 0xc2b2ae3du;
    return f32((h ^ (h >> 16u)) >> 8u) / 16777216.0;
}

fn coverage_at(away: f32, reach: f32, lot: f32) -> f32 {
    if reach <= 0.0 {
        return 1.0;
    }
    let last = reach * mix(1.0, THIN_FROM, lot);
    return smoothstep(0.0, 1.0, (last - away) / (reach * FADE_OVER));
}

fn changed_at(away: f32, begins: f32, radius: f32, scale: f32, card_at: f32) -> f32 {
    var at = max(radius, 0.25) * begins;
    var fade = 0.2;
    if begins < 0.0 {
        at = -begins * abs(scale) / frame.limits.w;
        fade = 0.08;
    }
    if card_at > 0.0 && at * 1.2 > card_at * 0.8 {
        at = max(at, card_at * 1.25);
    }
    let changed = smoothstep(at * (1.0 - fade), at * (1.0 + fade), away);
    return select(step(0.5, changed), changed, frame.limits.y > 0.0);
}

fn interval(begun: f32, ended: f32, coverage: f32) -> vec2<f32> {
    return coverage * (1.0 - vec2<f32>(begun, ended));
}

fn instance_of(
    model: mat4x4<f32>, d: EntityDraw, tint: vec3<f32>, band: vec2<f32>, seed: f32,
) -> StaticInstanceRaw {
    var out: StaticInstanceRaw;
    out.model_0 = model[0];
    out.model_1 = model[1];
    out.model_2 = model[2];
    out.model_3 = model[3];
    out.base_color = vec4<f32>(d.color.rgb * tint, 1.0);
    out.part_params = d.params;
    out.part_meta = d.part_meta;
    if band.x > 0.0 || band.y < 1.0 {
        let ends = vec2<u32>(round(band * 4095.0));
        out.part_meta.w = 0x80000000u | (u32(seed * 128.0) << 24u) | (ends.y << 12u) | ends.x;
    }
    return out;
}

const INNER: vec2<f32> = vec2<f32>(0.62, 0.77);
const SMALL_TEXELS: f32 = 24.0;

fn cascades_of(position: vec3<f32>, radius: f32, away: f32, active_mask: u32) -> u32 {
    var into = 0u;
    var held = false;
    for (var left = active_mask; left != 0u; left &= left - 1u) {
        let cascade = firstTrailingBit(left);
        let fit = frame.fits[cascade];
        let at = (frame.cascades[cascade] * vec4<f32>(position, 1.0)).xy;
        let reach = radius * 1.25 * fit.w;
        if any(abs(at) > vec2<f32>(1.0 + reach)) {
            continue;
        }
        let read = cascade + 1u == CASCADES && away > 0.75 * frame.shadow.w;
        let small = reach * frame.limits.z * 0.5 <= SMALL_TEXELS;
        if !held || read || !small {
            into |= 1u << cascade;
        }
        let relative = select(abs(at), abs(at - fit.xy) * fit.z, fit.z > 0.0);
        let edge = max(relative.x, relative.y) + reach * max(fit.z, 1.0);
        held = held || edge < select(INNER.y, INNER.x, cascade == 0u);
    }
    return into;
}

const WG_MAX_DRAWS: u32 = 32u;
const WG_BUCKETS: u32 = WG_MAX_DRAWS * (1u + CASCADES);
const CULL_WG: u32 = 128u;
var<workgroup> wg_counts: array<atomic<u32>, WG_BUCKETS>;
var<workgroup> wg_bases: array<u32, WG_BUCKETS>;

fn visit(slot: u32, write: bool, use_wg_counts: bool) {
    let n = frame.counts.z;
    let mesh = data[6u * n + slot];
    if mesh == 0u || mesh > frame.counts.w {
        return;
    }
    let span = ranges[mesh - 1u];
    if span.y == 0u {
        return;
    }
    let first = draws[span.x];
    let position = vec3<f32>(word(3u * slot), word(3u * slot + 1u), word(3u * slot + 2u));
    let scale = word(5u * n + slot);
    let radius = first.size.w * abs(scale);
    let away = distance(position, frame.eye.xyz) - radius;
    let visible = away <= frame.eye.w && in_frustum(position, radius);
    let active_mask = u32(frame.casters.y);
    let casts_shadow = first.shape.y != 0u && active_mask != 0u && frame.shadow.w > 0.0;
    var shadow_away = 0.0;
    var maybe_shadow = false;
    if casts_shadow {
        shadow_away = distance(position, frame.shadow.xyz) - radius;
        maybe_shadow = shadow_away <= frame.shadow.w
            && (first.extra.x <= 0.0 || shadow_away <= first.extra.x);
    }
    if !visible && !maybe_shadow {
        return;
    }
    let entity_cull = word(10u * n + slot);
    let needs_lot = first.color.a > 0.0 || entity_cull > 0.0 || first.extra.x > 0.0;
    var lot = 0.0;
    if needs_lot {
        lot = lot_of(slot);
    }
    let coverage = min(coverage_at(away, first.color.a, lot), coverage_at(away, entity_cull, lot));
    if coverage <= 0.0 {
        return;
    }
    var into = 0u;
    if maybe_shadow {
        into = cascades_of(position, radius, shadow_away + 2.0 * radius, active_mask);
    }
    if !visible && into == 0u {
        return;
    }
    let card_at = first.extra.y;
    var card = 0.0;
    if card_at > 0.0 {
        card = smoothstep(0.8 * card_at, card_at, away);
    }
    if frame.limits.y == 0.0 {
        card = step(0.5, card);
    }
    let mesh_coverage = coverage * (1.0 - card);
    let card_coverage = coverage * card;
    let shadow_coverage = min(coverage, coverage_at(shadow_away, first.extra.x, lot))
        * (1.0 - smoothstep(0.85, 1.0, shadow_away / max(frame.shadow.w, 0.001)));
    let draw_count = frame.counts.y;
    if !write {
        for (var i = 0u; i < span.y; i += 1u) {
            let index = span.x + i;
            let d = draws[index];
            let is_card = d.shape.z == 1u;
            var begun = 1.0;
            if d.extra.z != 0.0 {
                begun = changed_at(away, d.extra.z, radius, scale, card_at);
            }
            var ended = 0.0;
            if d.extra.w != 0.0 {
                ended = changed_at(away, d.extra.w, radius, scale, card_at);
            }
            let band = interval(begun, ended, mesh_coverage);
            let cast_band = interval(begun, ended, shadow_coverage);
            let seen = visible && select(band.y > band.x, card_coverage > 0.0, is_card);
            let shadowed = into != 0u && d.shape.y != 0u && cast_band.y > cast_band.x;
            if !seen && !shadowed {
                continue;
            }
            if use_wg_counts {
                if seen {
                    atomicAdd(&wg_counts[index], 1u);
                }
                for (var left = select(0u, into, shadowed); left != 0u; left &= left - 1u) {
                    let list = 1u + firstTrailingBit(left);
                    atomicAdd(&wg_counts[list * draw_count + index], 1u);
                }
            } else {
                if seen {
                    atomicAdd(&counters[index * 2u], 1u);
                }
                for (var left = select(0u, into, shadowed); left != 0u; left &= left - 1u) {
                    let list = 1u + firstTrailingBit(left);
                    atomicAdd(&counters[(list * draw_count + index) * 2u], 1u);
                }
            }
        }
        return;
    }
    let r = 3u * n + 2u * slot;
    let rotation = rotation_at(r, false);
    let t = 7u * n + 3u * slot;
    let tint = vec3<f32>(word(t), word(t + 1u), word(t + 2u));
    let stiffness = word(11u * n + slot);
    let phase = word(12u * n + slot);
    for (var i = 0u; i < span.y; i += 1u) {
        let index = span.x + i;
        let d = draws[index];
        let is_card = d.shape.z == 1u;
        var begun = 1.0;
        if d.extra.z != 0.0 {
            begun = changed_at(away, d.extra.z, radius, scale, card_at);
        }
        var ended = 0.0;
        if d.extra.w != 0.0 {
            ended = changed_at(away, d.extra.w, radius, scale, card_at);
        }
        let band = interval(begun, ended, mesh_coverage);
        let cast_band = interval(begun, ended, shadow_coverage);
        let seen = visible && select(band.y > band.x, card_coverage > 0.0, is_card);
        let shadowed = into != 0u && d.shape.y != 0u && cast_band.y > cast_band.x;
        if !seen && !shadowed {
            continue;
        }
        if is_card {
            let k = atomicAdd(&counters[index * 2u + 1u], 1u);
            if k < indirect[index * 5u + 4u] + indirect[index * 5u + 1u] {
                let ahead = rotate(rotation, vec3<f32>(0.0, 0.0, 1.0));
                var card: StaticInstanceRaw;
                card.model_0 = vec4<f32>(position + rotate(rotation, d.offset.xyz * scale), 1.0 - card_coverage);
                card.model_1 = vec4<f32>(d.size.xy * abs(scale), f32(d.shape.w), atan2(ahead.x, ahead.z));
                instances[k] = card;
            }
            continue;
        }
        let model = part_model(position, rotation, scale, d, stiffness, phase, frame.wind.z);
        if seen {
            if !needs_lot && (band.x > 0.0 || band.y < 1.0) && card_at <= 0.0 {
                lot = lot_of(slot);
            }
            let k = atomicAdd(&counters[index * 2u + 1u], 1u);
            if k < indirect[index * 5u + 4u] + indirect[index * 5u + 1u] {
                instances[k] = instance_of(model, d, tint, band, select(lot, 0.0, card_at > 0.0));
                if d.offset.w <= 0.5 || stiffness <= 0.0 {
                    let was = vec3<f32>(
                        previous_word(3u * slot),
                        previous_word(3u * slot + 1u),
                        previous_word(3u * slot + 2u),
                    );
                    let prev_low = previous_data[r];
                    let prev_high = previous_data[r + 1u];
                    if all(was == position) && prev_low == data[r] && prev_high == data[r + 1u] {
                        previous[k] = model;
                    } else {
                        let turned = normalize(vec4<f32>(unpack2x16snorm(prev_low), unpack2x16snorm(prev_high)));
                        previous[k] = part_model(was, turned, scale, d, 0.0, 0.0, frame.wind.w);
                    }
                } else {
                    let was = vec3<f32>(
                        previous_word(3u * slot),
                        previous_word(3u * slot + 1u),
                        previous_word(3u * slot + 2u),
                    );
                    let turned = rotation_at(r, true);
                    previous[k] = part_model(was, turned, scale, d, stiffness, phase, frame.wind.w);
                }
            }
        }
        if shadowed {
            if !needs_lot && (cast_band.x > 0.0 || cast_band.y < 1.0) {
                lot = lot_of(slot);
            }
            var caster = instance_of(model, d, tint, cast_band, lot);
            caster.part_params.z = frame.limits.z;
            for (var left = into; left != 0u; left &= left - 1u) {
                let list = 1u + firstTrailingBit(left);
                let at = (list * draw_count + index) * 5u;
                let k = atomicAdd(&counters[(list * draw_count + index) * 2u + 1u], 1u);
                if k < indirect[at + 4u] + indirect[at + 1u] {
                    shadow_instances[k] = caster;
                }
            }
        }
    }
}

@compute @workgroup_size(128)
fn cull_count(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let range_index = group.x + group.y * 65535u;
    if range_index >= frame.counts.x {
        return;
    }
    let range = ranges[frame.counts.w + range_index];
    let draw_count = frame.counts.y;
    let use_wg = draw_count <= WG_MAX_DRAWS;
    let total_buckets = draw_count * (1u + CASCADES);
    if use_wg {
        for (var b = lane; b < total_buckets; b += CULL_WG) {
            atomicStore(&wg_counts[b], 0u);
        }
        workgroupBarrier();
    }
    for (var row = lane; row < range.y; row += CULL_WG) {
        visit(range.x + row, false, use_wg);
    }
    if use_wg {
        workgroupBarrier();
        for (var b = lane; b < total_buckets; b += CULL_WG) {
            let count = atomicLoad(&wg_counts[b]);
            if count > 0u {
                atomicAdd(&counters[b * 2u], count);
            }
        }
    }
}

@compute @workgroup_size(128)
fn cull_write(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let range_index = group.x + group.y * 65535u;
    if range_index >= frame.counts.x {
        return;
    }
    let range = ranges[frame.counts.w + range_index];
    let draw_count = frame.counts.y;
    if draw_count > WG_MAX_DRAWS {
        for (var row = lane; row < range.y; row += CULL_WG) {
            visit(range.x + row, true, false);
        }
        return;
    }
    let n = frame.counts.z;
    let total_buckets = draw_count * (1u + CASCADES);
    for (var base_row = 0u; base_row < range.y; base_row += CULL_WG) {
        for (var b = lane; b < total_buckets; b += CULL_WG) {
            atomicStore(&wg_counts[b], 0u);
        }
        workgroupBarrier();

        let row = base_row + lane;
        var slot = 0u;
        var fast_active = false;
        var fallback_multi = false;
        var draw_index = 0u;
        var seen = false;
        var shadowed = false;
        var into = 0u;
        var position = vec3<f32>(0.0);
        var scale = 1.0;
        var band = vec2<f32>(0.0, 1.0);
        var cast_band = vec2<f32>(0.0, 1.0);
        var lot = 0.0;
        var needs_lot = false;
        var vis_off = 0u;
        var shad_offs = array<u32, CASCADES>();

        if row < range.y {
            slot = range.x + row;
            let mesh = data[6u * n + slot];
            if mesh != 0u && mesh <= frame.counts.w {
                let span = ranges[mesh - 1u];
                if span.y == 1u {
                    let index = span.x;
                    let d = draws[index];
                    if d.shape.z == 1u {
                        fallback_multi = true;
                    } else {
                        position = vec3<f32>(word(3u * slot), word(3u * slot + 1u), word(3u * slot + 2u));
                        scale = word(5u * n + slot);
                        let radius = d.size.w * abs(scale);
                        let away = distance(position, frame.eye.xyz) - radius;
                        let visible = away <= frame.eye.w && in_frustum(position, radius);
                        let active_mask = u32(frame.casters.y);
                        let casts_shadow = d.shape.y != 0u && active_mask != 0u && frame.shadow.w > 0.0;
                        var shadow_away = 0.0;
                        var maybe_shadow = false;
                        if casts_shadow {
                            shadow_away = distance(position, frame.shadow.xyz) - radius;
                            maybe_shadow = shadow_away <= frame.shadow.w
                                && (d.extra.x <= 0.0 || shadow_away <= d.extra.x);
                        }
                        if visible || maybe_shadow {
                            let entity_cull = word(10u * n + slot);
                            needs_lot = d.color.a > 0.0 || entity_cull > 0.0 || d.extra.x > 0.0;
                            if needs_lot {
                                lot = lot_of(slot);
                            }
                            let coverage = min(coverage_at(away, d.color.a, lot), coverage_at(away, entity_cull, lot));
                            if coverage > 0.0 {
                                if maybe_shadow {
                                    into = cascades_of(position, radius, shadow_away + 2.0 * radius, active_mask);
                                }
                                if visible || into != 0u {
                                    let card_at = d.extra.y;
                                    var card = 0.0;
                                    if card_at > 0.0 {
                                        card = smoothstep(0.8 * card_at, card_at, away);
                                    }
                                    if frame.limits.y == 0.0 {
                                        card = step(0.5, card);
                                    }
                                    let mesh_coverage = coverage * (1.0 - card);
                                    let shadow_coverage = min(coverage, coverage_at(shadow_away, d.extra.x, lot))
                                        * (1.0 - smoothstep(0.85, 1.0, shadow_away / max(frame.shadow.w, 0.001)));
                                    var begun = 1.0;
                                    if d.extra.z != 0.0 {
                                        begun = changed_at(away, d.extra.z, radius, scale, card_at);
                                    }
                                    var ended = 0.0;
                                    if d.extra.w != 0.0 {
                                        ended = changed_at(away, d.extra.w, radius, scale, card_at);
                                    }
                                    band = interval(begun, ended, mesh_coverage);
                                    cast_band = interval(begun, ended, shadow_coverage);
                                    seen = visible && band.y > band.x;
                                    shadowed = into != 0u && d.shape.y != 0u && cast_band.y > cast_band.x;
                                    if seen || shadowed {
                                        fast_active = true;
                                        draw_index = index;
                                        if seen {
                                            vis_off = atomicAdd(&wg_counts[index], 1u);
                                        }
                                        if shadowed {
                                            for (var left = into; left != 0u; left &= left - 1u) {
                                                let c = firstTrailingBit(left);
                                                shad_offs[c] = atomicAdd(&wg_counts[(1u + c) * draw_count + index], 1u);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if span.y > 1u {
                    fallback_multi = true;
                }
            }
        }
        workgroupBarrier();

        for (var b = lane; b < total_buckets; b += CULL_WG) {
            let count = atomicLoad(&wg_counts[b]);
            if count > 0u {
                wg_bases[b] = atomicAdd(&counters[b * 2u + 1u], count);
            }
        }
        workgroupBarrier();

        if fast_active {
            let d = draws[draw_index];
            let r = 3u * n + 2u * slot;
            let rotation = rotation_at(r, false);
            let t = 7u * n + 3u * slot;
            let tint = vec3<f32>(word(t), word(t + 1u), word(t + 2u));
            let stiffness = word(11u * n + slot);
            let phase = word(12u * n + slot);
            let model = part_model(position, rotation, scale, d, stiffness, phase, frame.wind.z);
            if seen {
                let k = wg_bases[draw_index] + vis_off;
                if k < indirect[draw_index * 5u + 4u] + indirect[draw_index * 5u + 1u] {
                    if !needs_lot && (band.x > 0.0 || band.y < 1.0) && d.extra.y <= 0.0 {
                        lot = lot_of(slot);
                        needs_lot = true;
                    }
                    instances[k] = instance_of(model, d, tint, band, select(lot, 0.0, d.extra.y > 0.0));
                    if d.offset.w <= 0.5 || stiffness <= 0.0 {
                        let was = vec3<f32>(
                            previous_word(3u * slot),
                            previous_word(3u * slot + 1u),
                            previous_word(3u * slot + 2u),
                        );
                        let prev_low = previous_data[r];
                        let prev_high = previous_data[r + 1u];
                        if all(was == position) && prev_low == data[r] && prev_high == data[r + 1u] {
                            previous[k] = model;
                        } else {
                            let turned = normalize(vec4<f32>(unpack2x16snorm(prev_low), unpack2x16snorm(prev_high)));
                            previous[k] = part_model(was, turned, scale, d, 0.0, 0.0, frame.wind.w);
                        }
                    } else {
                        let was = vec3<f32>(
                            previous_word(3u * slot),
                            previous_word(3u * slot + 1u),
                            previous_word(3u * slot + 2u),
                        );
                        let turned = rotation_at(r, true);
                        previous[k] = part_model(was, turned, scale, d, stiffness, phase, frame.wind.w);
                    }
                }
            }
            if shadowed {
                if !needs_lot && (cast_band.x > 0.0 || cast_band.y < 1.0) {
                    lot = lot_of(slot);
                }
                var caster = instance_of(model, d, tint, cast_band, lot);
                caster.part_params.z = frame.limits.z;
                for (var left = into; left != 0u; left &= left - 1u) {
                    let c = firstTrailingBit(left);
                    let list = 1u + c;
                    let bucket = list * draw_count + draw_index;
                    let at = bucket * 5u;
                    let k = wg_bases[bucket] + shad_offs[c];
                    if k < indirect[at + 4u] + indirect[at + 1u] {
                        shadow_instances[k] = caster;
                    }
                }
            }
        } else if fallback_multi {
            visit(slot, true, false);
        }
    }
}

@compute @workgroup_size(1)
fn prefix() {
    let draw_count = frame.counts.y;
    var base = 0u;
    for (var list = 0u; list <= CASCADES; list += 1u) {
        let limit = u32(select(frame.casters.x, frame.limits.x, list == 0u));
        if list == 1u {
            base = 0u;
        }
        for (var d = 0u; d < draw_count; d += 1u) {
            let at = (list * draw_count + d) * 2u;
            let wanted = atomicLoad(&counters[at]);
            let count = min(wanted, limit - min(base, limit));
            atomicStore(&counters[at + 1u], base);
            let args = (list * draw_count + d) * 5u;
            indirect[args] = draws[d].shape.x;
            indirect[args + 1u] = count;
            indirect[args + 2u] = 0u;
            indirect[args + 3u] = select(0u, base, draws[d].shape.z == 1u);
            indirect[args + 4u] = base;
            base += count;
        }
    }
}
