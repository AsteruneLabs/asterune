@group(0) @binding(75) var t_waterside: texture_2d<f32>;
@group(0) @binding(76) var<uniform> waterside_window: vec4<f32>;

fn waterside(position: vec3<f32>) -> vec2<f32> {
    let across = waterside_window.z;
    let away = (position.xz - waterside_window.xy) / max(across, 1.0);
    let edge = max(abs(away.x), abs(away.y));
    if across <= 0.0 || edge >= 0.5 {
        return vec2<f32>(0.0);
    }
    let there = textureSampleLevel(t_waterside, s_environment, away + 0.5, 0.0).xy;
    let height = position.y - waterside_window.w;
    if height > there.x + 0.4 || height < -there.y - 2.0 {
        return vec2<f32>(0.0);
    }
    let ragged = (fbm(position.xz * 1.9) - 0.5) * 0.35;
    let over = height - there.x + ragged * min(there.x + there.y + 0.2, 1.0);
    let wet = (1.0 - smoothstep(-0.06, 0.16, over)) * smoothstep(-2.0, -1.0, height + there.y);
    let near = 1.0 - smoothstep(0.42, 0.5, edge);
    return vec2<f32>(wet, wet * smoothstep(-0.45, -0.2, over)) * near;
}
