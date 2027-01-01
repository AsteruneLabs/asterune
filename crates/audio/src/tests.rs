mod playback;

use super::*;

#[test]
fn positional_mix_inverse_distance_and_directional() {
    let near = spatial_mix([0.0; 3], [1.0, 0.0, 0.0], [10.0, 0.0, 0.0], 1.0);
    let far = spatial_mix([0.0; 3], [1.0, 0.0, 0.0], [100.0, 0.0, 0.0], 1.0);
    assert_eq!(near.1, 1.0);
    assert!(far.0 < near.0 * 0.11);
}

#[test]
fn service_settings_are_finite_and_bounded() {
    let value = sanitize_settings(SoundServiceSettings {
        doppler_scale: f32::NAN,
        distance_factor: -4.0,
        rolloff_scale: f32::INFINITY,
        ambient_reverb: 99,
        master_volume: 3.0,
    });
    assert_eq!(value.doppler_scale, 0.0);
    assert_eq!(value.distance_factor, f32::EPSILON);
    assert_eq!(value.ambient_reverb, 23);
    assert_eq!(value.master_volume, 1.0);
}

#[test]
fn sound_rolloff_doppler_bounded() {
    let inverse = spatial_sound_mix(
        [0.0; 3],
        [1.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        10.0,
        100.0,
        1.0,
        0,
    );
    let linear = spatial_sound_mix(
        [0.0; 3],
        [1.0, 0.0, 0.0],
        [55.0, 0.0, 0.0],
        10.0,
        100.0,
        1.0,
        1,
    );
    assert!(inverse.0 > 0.0 && inverse.0 <= 1.0);
    assert!((linear.0 - 0.5).abs() < 0.001);
    assert!(doppler_rate([0.0; 3], [10.0, 0.0, 0.0], [-30.0, 0.0, 0.0], 1.0, 1.0) > 1.0);
    assert_eq!(
        doppler_rate([0.0; 3], [10.0, 0.0, 0.0], [-30.0, 0.0, 0.0], 1.0, 0.0),
        1.0
    );
}

#[test]
fn sound_effects_process() {
    let mut data = StaticSoundData {
        sample_rate: 48_000,
        frames: vec![Frame::from_mono(0.25); 256].into(),
        settings: StaticSoundSettings::new(),
        slice: None,
    };
    let effects = vec![
        SoundEffectSettings {
            kind: SoundEffectKind::PitchShift,
            enabled: true,
            priority: 0,
            depth: 0.0,
            rate: 0.0,
            mix: 0.0,
            delay: 0.0,
            decay: 0.0,
            dry_level: 0.0,
            wet_level: 0.0,
            feedback: 0.0,
            low_gain: 0.0,
            mid_gain: 0.0,
            high_gain: 0.0,
            low_frequency: 400.0,
            mid_frequency: 1000.0,
            high_frequency: 4000.0,
            octave: 1.5,
            duty: 0.0,
            frequency: 0.0,
            drive: 0.0,
            tone: 0.0,
            threshold: 0.0,
            ratio: 1.0,
            attack: 0.0,
            release: 0.0,
            gain_makeup: 0.0,
        },
        SoundEffectSettings {
            kind: SoundEffectKind::Distortion,
            enabled: true,
            priority: 1,
            depth: 0.0,
            rate: 0.0,
            mix: 1.0,
            delay: 0.0,
            decay: 0.0,
            dry_level: 0.0,
            wet_level: 0.0,
            feedback: 0.0,
            low_gain: 0.0,
            mid_gain: 0.0,
            high_gain: 0.0,
            low_frequency: 400.0,
            mid_frequency: 1000.0,
            high_frequency: 4000.0,
            octave: 1.0,
            duty: 0.0,
            frequency: 0.0,
            drive: 0.8,
            tone: 1.0,
            threshold: 0.0,
            ratio: 1.0,
            attack: 0.0,
            release: 0.0,
            gain_makeup: 0.0,
        },
    ];
    assert!((effect_rate_multiplier(&effects) - 1.5).abs() < 0.001);
    apply_sound_effects(&mut data, &effects);
    assert!(data.frames[32].left != 0.25);
}

fn tone(hz: f32, sample_rate: u32) -> Vec<Frame> {
    (0..sample_rate)
        .map(|index| {
            let value = (TAU * hz * index as f32 / sample_rate as f32).sin() * 0.5;
            Frame::new(value, value)
        })
        .collect()
}

fn rms(frames: &[Frame]) -> f32 {
    let tail = &frames[frames.len() / 10..];
    (tail.iter().map(|f| f.left * f.left).sum::<f32>() / tail.len() as f32).sqrt()
}

#[test]
fn equalizer_band_isolation() {
    let sample_rate = 48_000;
    let mut effect = SoundEffectSettings {
        kind: SoundEffectKind::Equalizer,
        enabled: true,
        priority: 0,
        depth: 0.0,
        rate: 0.0,
        mix: 0.0,
        delay: 0.0,
        decay: 0.0,
        dry_level: 0.0,
        wet_level: 0.0,
        feedback: 0.0,
        low_gain: 0.0,
        mid_gain: 0.0,
        high_gain: 0.0,
        low_frequency: 200.0,
        mid_frequency: 1000.0,
        high_frequency: 6000.0,
        octave: 1.0,
        duty: 0.0,
        frequency: 0.0,
        drive: 0.0,
        tone: 0.0,
        threshold: 0.0,
        ratio: 1.0,
        attack: 0.0,
        release: 0.0,
        gain_makeup: 0.0,
    };

    effect.low_gain = -12.0;
    let (low, high) = (tone(60.0, sample_rate), tone(10_000.0, sample_rate));
    let reference = (rms(&low), rms(&high));

    let mut cut_low = low.clone();
    apply_equalizer(&mut cut_low, sample_rate, &effect);
    let mut untouched_high = high.clone();
    apply_equalizer(&mut untouched_high, sample_rate, &effect);

    let low_db = 20.0 * (rms(&cut_low) / reference.0).log10();
    let high_db = 20.0 * (rms(&untouched_high) / reference.1).log10();
    assert!(low_db < -8.0, "the low tone was cut: {low_db} dB");
    assert!(high_db.abs() < 0.5, "the high tone was not: {high_db} dB");

    effect.low_gain = 0.0;
    effect.high_gain = 12.0;
    let mut boosted_high = high.clone();
    apply_equalizer(&mut boosted_high, sample_rate, &effect);
    let mut untouched_low = low.clone();
    apply_equalizer(&mut untouched_low, sample_rate, &effect);
    let high_db = 20.0 * (rms(&boosted_high) / reference.1).log10();
    let low_db = 20.0 * (rms(&untouched_low) / reference.0).log10();
    assert!(high_db > 8.0, "the high tone was boosted: {high_db} dB");
    assert!(low_db.abs() < 0.5, "the low tone was not: {low_db} dB");

    effect.high_gain = 0.0;
    let mut flat = low.clone();
    apply_equalizer(&mut flat, sample_rate, &effect);
    assert_eq!(flat, low);
}
