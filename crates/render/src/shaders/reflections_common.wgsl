fn octahedral_decode(encoded: vec2<f32>) -> vec3<f32> {
    let f = encoded * 2.0 - 1.0;
    var n = vec3<f32>(f.x, f.y, 1.0 - abs(f.x) - abs(f.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

fn lobe_overlap(a: f32, b: f32) -> f32 {
    let width = 0.05 + 0.45 * min(a, b);
    return 1.0 - smoothstep(width, 1.6 * width, abs(a - b));
}
