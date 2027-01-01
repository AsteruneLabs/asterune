use std::f32::consts::{PI, TAU};

pub fn direction_to_uv(d: [f32; 3]) -> (f32, f32) {
    let u = 0.5 + d[0].atan2(-d[2]) / TAU;
    let v = d[1].clamp(-1.0, 1.0).acos() / PI;
    (u.rem_euclid(1.0), v)
}

pub fn uv_to_direction(u: f32, v: f32) -> [f32; 3] {
    let phi = (u - 0.5) * TAU;
    let theta = v * PI;
    [
        theta.sin() * phi.sin(),
        theta.cos(),
        -theta.sin() * phi.cos(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_direction_round_trips_as_negative_z() {
        let d = uv_to_direction(0.5, 0.5);
        assert!((d[2] + 1.0).abs() < 1e-6 && d[0].abs() < 1e-6 && d[1].abs() < 1e-6);
        for (u, v) in [(0.1, 0.3), (0.75, 0.6), (0.4, 0.9)] {
            let (u2, v2) = direction_to_uv(uv_to_direction(u, v));
            assert!(
                (u - u2).abs() < 1e-5 && (v - v2).abs() < 1e-5,
                "{u} {v} -> {u2} {v2}"
            );
        }
    }
}
