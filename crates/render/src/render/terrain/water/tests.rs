use super::*;

const REF_WAVE_SIZE: f32 = 0.042;

#[test]
fn point_submerged_uses_surface_and_footprint() {
    use glam::{Quat, Vec3};
    let center = Vec3::new(0.0, -0.5, 42.0);
    let size = Vec3::new(36.0, 2.0, 22.0);
    let margin = 0.3;
    let at = |x, y, z| point_submerged(Vec3::new(x, y, z), center, Quat::IDENTITY, size, margin);

    assert!(at(0.0, -0.5, 42.0), "eye at the centre is submerged");
    assert!(
        at(0.0, 0.4, 42.0),
        "eye just below the surface is submerged"
    );
    assert!(!at(0.0, 1.0, 42.0), "eye well above the surface is dry");
    assert!(
        at(0.0, 0.5 + margin - 0.01, 42.0),
        "wave headroom counts as submerged"
    );
    assert!(
        !at(0.0, 0.5 + margin + 0.5, 42.0),
        "beyond the wave headroom is dry"
    );
    assert!(!at(30.0, -0.5, 42.0), "eye outside the XZ footprint is dry");
    assert!(!at(0.0, -2.0, 42.0), "eye below the pool floor is dry");
}

#[test]
fn point_submerged_respects_rotation() {
    use glam::{Quat, Vec3};
    let center = Vec3::new(0.0, 0.0, 0.0);
    let size = Vec3::new(36.0, 2.0, 4.0);
    let rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    assert!(point_submerged(
        Vec3::new(0.0, 0.0, 10.0),
        center,
        rot,
        size,
        0.0
    ));
    assert!(!point_submerged(
        Vec3::new(10.0, 0.0, 0.0),
        center,
        rot,
        size,
        0.0
    ));
}

#[test]
fn water_absorbs_red_faster_than_blue() {
    let teal = [0.0116_f32, 0.1069, 0.1384];
    let (extinction, albedo) = water_optics(teal, 0.68);

    assert!(
        extinction[0] > extinction[1] && extinction[1] > extinction[2],
        "extinction {extinction:?} must fall from red to blue"
    );
    assert!(
        extinction[0] / extinction[2] > 10.0,
        "red:blue extinction ratio {} is too flat to read as water",
        extinction[0] / extinction[2]
    );
    assert!(albedo[2] > albedo[1] && albedo[1] > albedo[0]);
    assert!(albedo[2] > 0.3, "albedo {albedo:?} collapsed toward black");

    let transmitted = |distance: f32| {
        (0..3)
            .map(|c| (-extinction[c] * distance).exp())
            .sum::<f32>()
            / 3.0
    };
    assert!(
        transmitted(0.28) > 0.5,
        "a hand's depth of water must stay clear"
    );
    assert!(transmitted(16.8) < 0.1, "17 m of water must go opaque");
    assert!(transmitted(0.28) > transmitted(2.24) * 1.5);
}

#[test]
fn water_optics_track_transparency() {
    let teal = [0.0116_f32, 0.1069, 0.1384];
    let clear = water_optics(teal, 0.1).0;
    let murky = water_optics(teal, 0.95).0;
    for channel in 0..3 {
        assert!(
            murky[channel] > clear[channel],
            "denser water must absorb faster on channel {channel}"
        );
    }
    for color in [[0.0_f32; 3], [1.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] {
        for density in [0.0_f32, 0.5, 1.0] {
            let (extinction, albedo) = water_optics(color, density);
            assert!(
                extinction
                    .iter()
                    .chain(&albedo)
                    .all(|v| v.is_finite() && *v >= 0.0)
            );
        }
    }
}

#[test]
fn foam_requires_swell() {
    assert_eq!(whitecap_amount(0.0), 0.0);
    assert_eq!(
        whitecap_amount(REF_WAVE_SIZE),
        0.0,
        "a calm pond must not foam"
    );
    assert!(whitecap_amount(0.168) > 0.0);
    assert!(whitecap_amount(0.336) > 0.9, "a storm must break white");
    assert!(whitecap_amount(0.252) > whitecap_amount(0.168));

    assert!(shore_foam_width(0.0) > 0.0);
    assert!(shore_foam_width(0.252) > shore_foam_width(0.042) * 2.0);
}
