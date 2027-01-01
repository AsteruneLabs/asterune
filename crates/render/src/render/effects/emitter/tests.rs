use asterune_runtime::instance::NumberRangeComponent;
use glam::Vec3;

use super::*;
use crate::render::effects::particles::{Particle, update_particles};
use crate::render::effects::sequence::{NumberSequenceCurve, ParticleCurves};

fn params(kind: ParticleKind) -> EffectParams {
    EffectParams {
        kind,
        position: Vec3::ZERO,
        color: Vec3::ONE,
        secondary_color: Vec3::ONE,
        enabled: true,
        rate: 20.0,
        lifetime: 2.0,
        lifetime_range: NumberRangeComponent::new(2.0, 2.0),
        speed: 4.0,
        speed_range: NumberRangeComponent::new(4.0, 4.0),
        size: 5.0,
        heat: 9.0,
        opacity: 0.5,
        rise_velocity: 1.0,
        velocity_spread: 0.0,
        rotation_range: Default::default(),
        rot_speed_range: Default::default(),
        acceleration: Vec3::ZERO,
        z_offset: 0.0,
        drag: 0.0,
        locked_to_object: false,
        velocity_inheritance: 0.0,
        custom_texture_key: 0,
        parent_velocity: Vec3::ZERO,
        parent_rot_velocity: Vec3::ZERO,
        emission_direction: Vec3::Y,
        custom_curves: ParticleCurves::default(),
        parent_half_size: Vec3::ZERO,
        local_space: None,
        anchor_rotation: glam::Quat::IDENTITY,
    }
}

#[test]
fn effects_have_reference_sub_emitter_counts() {
    assert_eq!(build_emitters(params(ParticleKind::Fire)).len(), 3);
    assert_eq!(build_emitters(params(ParticleKind::Sparkles)).len(), 2);
    assert_eq!(build_emitters(params(ParticleKind::Smoke)).len(), 1);
}

#[test]
fn fire_heat_increases_rate_speed_and_glow() {
    let cold = build_emitters(EffectParams {
        heat: 0.0,
        ..params(ParticleKind::Fire)
    });
    let hot = build_emitters(EffectParams {
        heat: 25.0,
        ..params(ParticleKind::Fire)
    });
    assert!(hot[0].rise > cold[0].rise);
    assert!(hot[0].rate > cold[0].rate);
    assert!(hot[0].color.x > cold[0].color.x);
}

#[test]
fn smoke_opacity_drives_particle_alpha() {
    let faint = build_emitters(EffectParams {
        opacity: 0.1,
        ..params(ParticleKind::Smoke)
    });
    let dense = build_emitters(EffectParams {
        opacity: 1.0,
        ..params(ParticleKind::Smoke)
    });
    assert_eq!(faint[0].color, dense[0].color);
    assert!(dense[0].alpha > faint[0].alpha);
}

#[test]
fn lifetime_curves_change_colour_and_alpha() {
    let (young_fire, young_alpha) = sample_lifetime(ParticleKind::Fire, 0.1);
    let (old_fire, old_alpha) = sample_lifetime(ParticleKind::Fire, 0.95);
    assert!(young_fire.length() > old_fire.length());
    assert!(young_alpha > old_alpha);
    let (_, smoke_start) = sample_lifetime(ParticleKind::Smoke, 0.0);
    let (_, smoke_middle) = sample_lifetime(ParticleKind::Smoke, 0.3);
    assert!(
        smoke_middle > smoke_start,
        "smoke fades in before dissipating"
    );
}

#[test]
fn custom_particle_sequences_interpolate() {
    use asterune_runtime::instance::{
        ColorSequenceKeypointComponent, NumberSequenceKeypointComponent,
    };
    let curves = ParticleCurves::from_components(
        &vec![
            ColorSequenceKeypointComponent {
                time: 0.0,
                value: [1.0, 0.0, 0.0],
                envelope: 0.0,
            },
            ColorSequenceKeypointComponent {
                time: 1.0,
                value: [0.0, 0.0, 1.0],
                envelope: 0.0,
            },
        ],
        &vec![
            NumberSequenceKeypointComponent {
                time: 0.0,
                value: 0.0,
                envelope: 0.0,
            },
            NumberSequenceKeypointComponent {
                time: 1.0,
                value: 1.0,
                envelope: 0.0,
            },
        ],
        &vec![
            NumberSequenceKeypointComponent {
                time: 0.0,
                value: 1.0,
                envelope: 0.0,
            },
            NumberSequenceKeypointComponent {
                time: 1.0,
                value: 3.0,
                envelope: 0.0,
            },
        ],
    );
    let (color, alpha, size) = curves.sample(0.5, 0.5);
    assert!((color.x - color.z).abs() < 0.001);
    assert!((alpha - 0.5).abs() < 0.001);
    assert!((size - 2.0).abs() < 0.001);
}

#[test]
fn fade_in_renders_after_full_transparency() {
    use asterune_runtime::instance::NumberSequenceKeypointComponent;
    let fade_in = vec![
        NumberSequenceKeypointComponent {
            time: 0.0,
            value: 1.0,
            envelope: 0.0,
        },
        NumberSequenceKeypointComponent {
            time: 0.2,
            value: 0.0,
            envelope: 0.0,
        },
        NumberSequenceKeypointComponent {
            time: 1.0,
            value: 1.0,
            envelope: 0.0,
        },
    ];
    let curves = ParticleCurves::from_components(&Vec::new(), &fade_in, &Vec::new());
    let emitters = build_emitters(EffectParams {
        custom_curves: curves,
        ..params(ParticleKind::Custom)
    });
    assert_eq!(emitters[0].alpha, 1.0);
    let (_, alpha, _) = emitters[0].custom_curves.sample(0.2, 0.5);
    assert!((alpha - 1.0).abs() < 0.001, "fully shown at 0.2: {alpha}");
}

#[test]
fn custom_emitter_uses_ranges_and_parent_box() {
    let emitters = build_emitters(EffectParams {
        kind: ParticleKind::Custom,
        rate: 12.0,
        lifetime_range: NumberRangeComponent::new(1.0, 3.0),
        lifetime: 2.0,
        speed_range: NumberRangeComponent::new(4.0, 8.0),
        speed: 6.0,
        velocity_spread: 45.0,
        parent_half_size: Vec3::new(1.0, 2.0, 3.0),
        ..params(ParticleKind::Custom)
    });
    assert_eq!(emitters.len(), 1);
    assert_eq!(emitters[0].life, Vec2::new(1.0, 3.0));
    assert_eq!(emitters[0].speed_range, Vec2::new(4.0, 8.0));
    assert_eq!(emitters[0].spawn_box, Vec3::new(1.0, 2.0, 3.0));
    assert!((emitters[0].spread - 45_f32.to_radians()).abs() < 0.001);
}

#[test]
fn particles_rotate_and_grow() {
    let mut emitter = build_emitters(params(ParticleKind::Smoke)).remove(0);
    emitter.rate = 100.0;
    let mut particles = Vec::new();
    emitter.emit(0.1, &mut particles);
    assert!(!particles.is_empty());
    let (r0, s0) = (particles[0].rotation, particles[0].size);
    update_particles(&mut particles, 0.2);
    assert_ne!(particles[0].rotation, r0);
    assert!(
        particles[0].size.x > s0.x && particles[0].size.y > s0.y,
        "smoke grows"
    );
}

#[test]
fn explosion_stages() {
    assert_eq!(
        explosion_emitters(Vec3::ZERO).map(|v| v.kind),
        [
            ParticleKind::ExplosionCore,
            ParticleKind::ExplosionChunk,
            ParticleKind::ExplosionShockwave,
            ParticleKind::ExplosionSmoke
        ]
    );
}

#[test]
fn emitter_edits_preserve_live_particles() {
    assert!(std::mem::size_of::<Particle>() <= 192);
    let params = custom_params();
    let mut emitter = build_emitters(params.clone()).remove(0);
    emitter.rate = 2.0;
    let mut particles = Vec::new();
    emitter.emit(1.0, &mut particles);
    assert_eq!(particles.len(), 2);
    assert!(std::sync::Arc::ptr_eq(
        &particles[0].custom_curves,
        &particles[1].custom_curves
    ));

    let mut refreshed = build_emitters(params.clone()).remove(0);
    refreshed.inherit_state(&emitter);
    assert!(std::sync::Arc::ptr_eq(
        &emitter.custom_curves,
        &refreshed.custom_curves
    ));
    let old_sample = particles[0].custom_curves.sample(0.5, 0.5);
    let mut changed = build_emitters(EffectParams {
        custom_curves: ParticleCurves {
            size: NumberSequenceCurve::constant(9.0),
            ..params.custom_curves
        },
        ..params
    })
    .remove(0);
    changed.inherit_state(&refreshed);
    changed.emit(1.0, &mut particles);
    assert_eq!(particles[0].custom_curves.sample(0.5, 0.5), old_sample);
    assert_eq!(
        particles.last().unwrap().custom_curves.sample(0.5, 0.5).2,
        9.0
    );
    assert!(!std::sync::Arc::ptr_eq(
        &particles[0].custom_curves,
        &particles.last().unwrap().custom_curves
    ));
}

fn custom_params() -> EffectParams {
    EffectParams {
        kind: ParticleKind::Custom,
        position: Vec3::ZERO,
        color: Vec3::ONE,
        secondary_color: Vec3::ONE,
        enabled: true,
        rate: 1.0,
        lifetime: 2.0,
        lifetime_range: NumberRangeComponent::new(2.0, 2.0),
        speed: 0.0,
        speed_range: NumberRangeComponent::new(0.0, 0.0),
        size: 1.0,
        heat: 0.0,
        opacity: 1.0,
        rise_velocity: 0.0,
        velocity_spread: 0.0,
        rotation_range: Default::default(),
        rot_speed_range: Default::default(),
        acceleration: Vec3::ZERO,
        z_offset: 0.0,
        drag: 0.0,
        locked_to_object: false,
        velocity_inheritance: 0.0,
        custom_texture_key: 0,
        parent_velocity: Vec3::ZERO,
        parent_rot_velocity: Vec3::ZERO,
        emission_direction: Vec3::Y,
        custom_curves: ParticleCurves::default(),
        parent_half_size: Vec3::ZERO,
        local_space: None,
        anchor_rotation: glam::Quat::IDENTITY,
    }
}

#[test]
fn velocity_inheritance_adds_parent_velocity() {
    let mut emitter = build_emitters(EffectParams {
        velocity_inheritance: 0.5,
        parent_velocity: Vec3::new(8.0, -2.0, 4.0),
        ..custom_params()
    })
    .remove(0);

    let mut particles = Vec::new();
    emitter.emit(1.0, &mut particles);

    assert_eq!(particles.len(), 1);
    assert_eq!(particles[0].velocity, Vec3::new(4.0, -1.0, 2.0));
}

#[test]
fn velocity_inheritance_includes_angular_velocity() {
    let mut emitter = build_emitters(EffectParams {
        velocity_inheritance: 0.25,
        parent_half_size: Vec3::new(2.0, 0.0, 2.0),
        parent_rot_velocity: Vec3::new(0.0, 4.0, 0.0),
        ..custom_params()
    })
    .remove(0);

    let mut particles = Vec::new();
    emitter.emit(1.0, &mut particles);

    let expected = Vec3::new(0.0, 4.0, 0.0).cross(particles[0].position) * 0.25;
    assert!((particles[0].velocity - expected).length() < 0.001);
}

#[test]
fn locked_particles_ignore_parent_velocity() {
    let mut emitter = build_emitters(EffectParams {
        locked_to_object: true,
        velocity_inheritance: 1.0,
        parent_velocity: Vec3::new(5.0, 0.0, 0.0),
        local_space: Some(7),
        ..custom_params()
    })
    .remove(0);

    let mut particles = Vec::new();
    emitter.emit(1.0, &mut particles);

    assert_eq!(particles[0].velocity, Vec3::ZERO);
    assert_eq!(particles[0].local_space, Some(7));
}

#[test]
fn custom_particles_carry_texture_key() {
    let mut emitter = build_emitters(EffectParams {
        custom_texture_key: 0x51_c0_01,
        ..custom_params()
    })
    .remove(0);

    let mut particles = Vec::new();
    emitter.emit(1.0, &mut particles);

    assert_eq!(particles[0].custom_texture_key, 0x51_c0_01);
}
