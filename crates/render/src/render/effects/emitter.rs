use asterune_runtime::instance::NumberRangeComponent;
use glam::{Vec2, Vec3};

use crate::render::effects::particles::{Emitter, ParticleKind};
use crate::render::effects::sequence::ParticleCurves;

#[derive(Clone, Debug)]
pub struct EffectParams {
    pub kind: ParticleKind,
    pub position: Vec3,
    pub color: Vec3,
    pub secondary_color: Vec3,
    pub enabled: bool,
    pub rate: f32,
    pub lifetime: f32,
    pub lifetime_range: NumberRangeComponent,
    pub speed: f32,
    pub speed_range: NumberRangeComponent,
    pub size: f32,
    pub heat: f32,
    pub opacity: f32,
    pub rise_velocity: f32,
    pub velocity_spread: f32,
    pub rotation_range: NumberRangeComponent,
    pub rot_speed_range: NumberRangeComponent,
    pub acceleration: Vec3,
    pub z_offset: f32,
    pub drag: f32,
    pub locked_to_object: bool,
    pub velocity_inheritance: f32,
    pub custom_texture_key: u32,
    pub parent_velocity: Vec3,
    pub parent_rot_velocity: Vec3,
    pub emission_direction: Vec3,
    pub custom_curves: ParticleCurves,
    pub parent_half_size: Vec3,
    pub local_space: Option<u64>,
    pub anchor_rotation: glam::Quat,
}

pub fn build_emitters(params: EffectParams) -> Vec<Emitter> {
    let mut base = Emitter::new(params.kind, params.position);
    base.enabled = params.enabled;
    base.local_space = params.local_space;
    if base.local_space.is_some() {
        base.position = Vec3::ZERO;
    }
    match params.kind {
        ParticleKind::Fire => {
            let size = params.size;
            let heat = params.heat.max(0.0);
            let radius = size * 0.16;
            let intensity = (2.4 + heat * 0.08).clamp(1.5, 5.0);

            let mut flame = base.clone();
            flame.kind = ParticleKind::Fire;
            flame.color = params.color * intensity;
            flame.size = (size * 0.55).max(0.5);
            flame.rate = 40.0 + heat * 2.5;
            flame.lifetime = 0.6;
            flame.speed = 0.6;
            flame.rise = 1.6 + heat * 0.12 + size * 0.14;
            flame.growth = Vec2::splat(-flame.size * 0.55);
            flame.spin = Vec2::splat(60_f32.to_radians());
            flame.spread = 0.45;
            flame.spawn_box = Vec3::new(radius, radius * 0.4, radius);

            let mut core = base.clone();
            core.kind = ParticleKind::Fire;
            core.color = (params.color * intensity + params.secondary_color) * 1.1;
            core.size = (size * 0.38).max(0.3);
            core.rate = 28.0 + heat * 1.5;
            core.lifetime = 0.45;
            core.speed = 0.4;
            core.rise = 1.0 + heat * 0.08;
            core.growth = Vec2::splat(-core.size * 0.5);
            core.spin = Vec2::splat(90_f32.to_radians());
            core.spread = 0.3;
            core.spawn_box = Vec3::new(radius * 0.6, radius * 0.3, radius * 0.6);

            let mut sparks = base;
            sparks.kind = ParticleKind::FireSpark;
            sparks.color = params.secondary_color * (2.0 * intensity);
            sparks.size = (size * 0.05).max(0.06);
            sparks.rate = 10.0 + heat;
            sparks.lifetime = 0.7;
            sparks.speed = 0.6;
            sparks.rise = flame.rise + 1.5 + heat * 0.1;
            sparks.growth = Vec2::splat(-sparks.size / sparks.lifetime);
            sparks.spin = Vec2::splat(120_f32.to_radians());
            sparks.spread = 0.5;
            sparks.spawn_box = Vec3::new(radius, radius, radius);
            vec![flame, core, sparks]
        }
        ParticleKind::Smoke => {
            let size = params.size;
            let life = 5.0;
            let mut puff = base;
            puff.kind = ParticleKind::Smoke;
            puff.color = params.color;
            puff.alpha = params.opacity.clamp(0.0, 1.0);
            puff.size = size.max(0.05);
            puff.rate = params.rate.max(0.0);
            puff.lifetime = life;
            puff.speed = params.rise_velocity.max(0.0);
            puff.rise = 0.0;
            puff.growth = Vec2::splat(10.0 / life);
            puff.spin = Vec2::splat(20_f32.to_radians());
            puff.spread = 0.5;
            vec![puff]
        }
        ParticleKind::Sparkles => {
            let mut coarse = base.clone();
            coarse.kind = ParticleKind::Sparkles;
            coarse.color = params.color;
            coarse.size = params.size.max(0.05);
            coarse.rate = params.rate.max(0.0);
            coarse.lifetime = params.lifetime.max(0.5).max(1.3);
            coarse.speed = 5.0;
            coarse.growth = Vec2::splat(0.5);
            coarse.spin = Vec2::splat(70_f32.to_radians());
            coarse.spread = 1.0;

            let mut fine = base;
            fine.kind = ParticleKind::Sparkles;
            fine.color = params.color;
            fine.size = (params.size * 0.28).max(0.02);
            fine.rate = coarse.rate * 0.3;
            fine.lifetime = coarse.lifetime * 1.3;
            fine.speed = 8.0;
            fine.position = params.position + Vec3::Y * 0.15 * params.size.max(0.2);
            fine.growth = Vec2::splat(0.2);
            fine.spin = Vec2::splat(500_f32.to_radians());
            fine.spread = 1.0;
            vec![coarse, fine]
        }
        _ => {
            base.color = Vec3::ONE;
            base.alpha = 1.0;
            base.size = params.custom_curves.size.sample(0.0, 0.5, 0.0, f32::MAX);
            base.rate = params.rate;
            base.life = ordered_range(params.lifetime_range, params.lifetime);
            base.lifetime = (base.life.x + base.life.y) * 0.5;
            base.speed_range = ordered_range(params.speed_range, params.speed);
            base.speed = (base.speed_range.x + base.speed_range.y) * 0.5;
            base.rotation = degrees_range(params.rotation_range);
            base.spin = degrees_range(params.rot_speed_range);
            base.spread = params.velocity_spread.max(0.0).to_radians();
            base.global_force = params.acceleration;
            base.dampening = params.drag.max(0.0);
            base.z_offset = params.z_offset;
            base.velocity_inheritance = params.velocity_inheritance;
            base.custom_texture_key = params.custom_texture_key;
            base.parent_velocity = params.parent_velocity;
            base.parent_rot_velocity = params.parent_rot_velocity;
            base.direction = params.emission_direction.normalize_or_zero();
            base.spawn_box = params.parent_half_size.max(Vec3::ZERO);
            base.custom_curves = std::sync::Arc::new(params.custom_curves);
            if params.locked_to_object {
                base.local_space = params.local_space;
                base.position = Vec3::ZERO;
            }
            vec![base]
        }
    }
}

fn ordered_range(range: NumberRangeComponent, fallback: f32) -> Vec2 {
    let min = range.min.min(range.max);
    let max = range.min.max(range.max);
    let midpoint = (min + max) * 0.5;
    if fallback > 0.0 && ((min, max) == (0.0, 0.0) || (midpoint - fallback).abs() > 0.001) {
        Vec2::splat(fallback)
    } else {
        Vec2::new(min, max)
    }
}

fn degrees_range(range: NumberRangeComponent) -> Vec2 {
    Vec2::new(
        range.min.min(range.max).to_radians(),
        range.min.max(range.max).to_radians(),
    )
}

pub fn sample_lifetime(kind: ParticleKind, normalized_age: f32) -> (Vec3, f32) {
    let t = normalized_age.clamp(0.0, 1.0);
    match kind {
        ParticleKind::Fire => {
            let brightness = piecewise(t, &[(0.0, 1.35), (0.25, 1.0), (0.58, 0.32), (1.0, 0.03)]);
            let alpha = piecewise(t, &[(0.0, 0.55), (0.10, 1.0), (0.58, 1.0), (1.0, 0.0)]);
            (Vec3::splat(brightness), alpha)
        }
        ParticleKind::FireSpark => {
            let ember = Vec3::new(1.0, 0.95, 0.55).lerp(Vec3::new(0.30, 0.08, 0.04), t);
            let alpha = piecewise(t, &[(0.0, 0.0), (0.35, 0.75), (0.75, 0.65), (1.0, 0.0)]);
            (ember, alpha)
        }
        ParticleKind::Smoke | ParticleKind::ExplosionSmoke => {
            let alpha = piecewise(t, &[(0.0, 0.08), (0.28, 0.60), (0.45, 0.52), (1.0, 0.0)]);
            (Vec3::ONE, alpha)
        }
        ParticleKind::Sparkles => {
            let tint = Vec3::new(0.55, 0.45, 1.0).lerp(Vec3::new(0.25, 0.35, 0.75), t);
            let alpha = piecewise(t, &[(0.0, 0.0), (0.42, 0.72), (0.72, 0.58), (1.0, 0.0)]);
            (tint, alpha)
        }
        ParticleKind::ExplosionCore
        | ParticleKind::ExplosionChunk
        | ParticleKind::ExplosionShockwave => {
            let color = Vec3::ONE.lerp(Vec3::new(1.0, 0.18, 0.03), t);
            (color, 1.0 - t)
        }
        ParticleKind::Custom => (Vec3::ONE, 1.0 - t),
    }
}

fn piecewise(t: f32, points: &[(f32, f32)]) -> f32 {
    for pair in points.windows(2) {
        let [(ta, va), (tb, vb)] = pair else { continue };
        if t <= *tb {
            let f = ((t - *ta) / (*tb - *ta).max(f32::EPSILON)).clamp(0.0, 1.0);
            return va + (vb - va) * f;
        }
    }
    points.last().map_or(0.0, |point| point.1)
}

pub fn explosion_emitters(position: Vec3) -> [Emitter; 4] {
    let mut core = Emitter::new(ParticleKind::ExplosionCore, position);
    core.rate = 60.0;
    core.lifetime = 0.25;
    core.speed = 8.0;
    let mut chunks = Emitter::new(ParticleKind::ExplosionChunk, position);
    chunks.rate = 35.0;
    chunks.speed = 18.0;
    let mut wave = Emitter::new(ParticleKind::ExplosionShockwave, position);
    wave.rate = 1.0;
    wave.speed = 0.0;
    wave.size = 4.0;
    let mut smoke = Emitter::new(ParticleKind::ExplosionSmoke, position);
    smoke.rate = 25.0;
    smoke.lifetime = 3.0;
    [core, chunks, wave, smoke]
}

#[cfg(test)]
mod tests;
