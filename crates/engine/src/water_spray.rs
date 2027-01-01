use asterune_game_core::instance::{
    ClassId, NumberRangeComponent, NumberSequenceKeypointComponent, ParticleComponent,
};
use asterune_game_core::world::World;
use glam::{Quat, Vec3};

use crate::particle_sim::ParticleAnchor;

const MIST: &str = "astasset://textures/particles/spray_main.dds";
const DROPS: &str = "astasset://textures/particles/drops_main.dds";
const GRAVITY: f32 = -9.81;
const FARTHEST: f32 = 140.0;
const MOST_FALLS: usize = 8;
const FIRST_ID: u64 = 1 << 61;

pub(crate) struct Spray {
    pub(crate) id: u64,
    pub(crate) anchor: ParticleAnchor,
    pub(crate) emitter: ParticleComponent,
    pub(crate) burst: u32,
}

#[derive(Default)]
pub(crate) struct WaterSpray {
    splashes: Vec<(Vec3, f32)>,
    count: u64,
}

impl WaterSpray {
    pub(crate) fn clear(&mut self) {
        self.splashes.clear();
    }

    pub(crate) fn splash(&mut self, at: Vec3, speed: f32, gravity: f32) {
        const HIGHEST: f32 = 6.0;
        let height = speed * speed / (2.0 * gravity.max(1.0));
        let force = (height / HIGHEST).sqrt().clamp(0.1, 1.0);
        self.splashes.push((at, force));
    }

    pub(crate) fn textures(world: &World) -> &'static [&'static str] {
        let waters = world.waters();
        if waters.bodies().next().is_some() || waters.pools().next().is_some() {
            &[MIST, DROPS]
        } else {
            &[]
        }
    }

    pub(crate) fn emitters(&mut self, world: &World, eye: Vec3) -> Vec<Spray> {
        let mut falls: Vec<_> = world
            .waters()
            .bodies()
            .flat_map(|body| body.surface.falls.iter().map(move |fall| (body.id, fall)))
            .map(|(id, fall)| (fall.foot.distance(eye), id, fall))
            .filter(|(distance, ..)| *distance < FARTHEST)
            .collect();
        falls.sort_by(|a, b| a.0.total_cmp(&b.0));
        falls.truncate(MOST_FALLS);
        let mut sprays = Vec::new();
        for (_, id, fall) in falls {
            let width = fall.half_width * 2.0 + 0.5;
            let anchor = |up: f32, depth: f32| ParticleAnchor {
                position: fall.foot + Vec3::Y * up,
                rotation: Quat::from_rotation_arc(Vec3::Z, fall.down),
                size: Vec3::new(width, 0.2, depth),
                velocity: Vec3::ZERO,
                rot_velocity: Vec3::ZERO,
            };
            let place = fall.foot.x.to_bits() ^ fall.foot.z.to_bits().rotate_left(16);
            let id = FIRST_ID | (((id << 33) ^ (u64::from(place) << 1)) & ((1 << 60) - 1));
            let force = (fall.drop / 8.0).clamp(0.15, 1.5);
            sprays.push(Spray {
                id,
                anchor: anchor(0.5, 3.0),
                emitter: mist(width * 6.0, force),
                burst: 0,
            });
            sprays.push(Spray {
                id: id | 1,
                anchor: anchor(0.1, 1.6),
                emitter: drops(width * 16.0, force),
                burst: 0,
            });
        }
        for (at, force) in self.splashes.drain(..) {
            self.count += 1;
            let id = FIRST_ID | (1 << 60) | (self.count << 1);
            let anchor = || ParticleAnchor {
                position: at,
                rotation: Quat::IDENTITY,
                size: Vec3::new(0.8, 0.05, 0.8) * force,
                velocity: Vec3::ZERO,
                rot_velocity: Vec3::ZERO,
            };
            sprays.push(Spray {
                id,
                anchor: anchor(),
                emitter: mist(0.0, force * 0.4),
                burst: (5.0 * force).ceil() as u32,
            });
            sprays.push(Spray {
                id: id | 1,
                anchor: anchor(),
                emitter: drops(0.0, force),
                burst: (40.0 * force).ceil() as u32,
            });
        }
        sprays
    }
}

fn sequence(points: &[(f32, f32, f32)]) -> Vec<NumberSequenceKeypointComponent> {
    points
        .iter()
        .map(|&(time, value, envelope)| NumberSequenceKeypointComponent {
            time,
            value,
            envelope,
        })
        .collect()
}

fn between(min: f32, max: f32) -> (NumberRangeComponent, f32) {
    (NumberRangeComponent { min, max }, (min + max) * 0.5)
}

fn white(texture: &str, rate: f32) -> ParticleComponent {
    let mut emitter = ParticleComponent::for_class(ClassId::ParticleEmitter)
        .expect("a ParticleEmitter has defaults");
    emitter.texture = texture.to_owned();
    emitter.set_color([0.93, 0.97, 1.0]);
    emitter.rate = rate;
    emitter.light_influence = 1.0;
    emitter.light_emission = 0.0;
    (emitter.rotation_range, _) = between(0.0, 360.0);
    emitter
}

fn mist(rate: f32, force: f32) -> ParticleComponent {
    let mut emitter = white(MIST, rate);
    emitter.brightness = 1.7;
    let size = 1.4 + force * 2.6;
    emitter.size_sequence = sequence(&[(0.0, size * 0.4, size * 0.1), (1.0, size, size * 0.3)]);
    emitter.transparency_sequence =
        sequence(&[(0.0, 1.0, 0.0), (0.12, 0.45, 0.1), (1.0, 1.0, 0.0)]);
    (emitter.lifetime_range, emitter.lifetime) = between(1.2, 2.6);
    (emitter.speed_range, emitter.speed) = between(0.6, 1.4 + force * 2.4);
    emitter.velocity_spread = 50.0;
    (emitter.rot_speed_range, _) = between(-25.0, 25.0);
    emitter.drag = 1.1;
    emitter.acceleration = [0.0, -0.25, 0.0];
    emitter
}

fn drops(rate: f32, force: f32) -> ParticleComponent {
    let mut emitter = white(DROPS, rate);
    let size = 0.35 + force * 0.5;
    emitter.size_sequence = sequence(&[(0.0, size * 0.4, size * 0.2), (1.0, size, size * 0.4)]);
    emitter.transparency_sequence = sequence(&[(0.0, 0.1, 0.1), (0.6, 0.25, 0.1), (1.0, 1.0, 0.0)]);
    let speed = 2.2 + force * 3.6;
    (emitter.speed_range, emitter.speed) = between(speed * 0.4, speed);
    let life = 2.0 * speed / -GRAVITY;
    (emitter.lifetime_range, emitter.lifetime) = between(life * 0.45, life);
    (emitter.rot_speed_range, _) = between(-60.0, 60.0);
    emitter.velocity_spread = 32.0;
    emitter.acceleration = [0.0, GRAVITY, 0.0];
    emitter.drag = 0.2;
    emitter
}

#[cfg(test)]
mod tests {
    use asterune_game_core::instance::object::{BuiltinComponent, Water, WaterForm};
    use asterune_game_core::world_api::Object;

    use super::*;

    #[test]
    fn splash_intensity_scales_with_impact_speed() {
        let world = World::new();
        let mut spray = WaterSpray::default();
        let at = Vec3::new(3.0, 1.0, 2.0);
        let mut thrown = |speed| {
            spray.splash(at, speed, 9.81);
            let made = spray.emitters(&world, at);
            assert!(made.iter().all(|made| made.anchor.position == at));
            assert!(made.iter().all(|made| made.emitter.rate == 0.0));
            made.iter().map(|made| made.burst).sum::<u32>()
        };
        let (soft, hard) = (thrown(1.5), thrown(10.0));
        assert!(0 < soft && soft < hard, "{soft} {hard}");
        assert!(spray.emitters(&world, at).is_empty());
    }

    #[test]
    fn water_triggers_splash_texture_preload() {
        let mut world = World::new();
        assert!(WaterSpray::textures(&world).is_empty());
        let sea = world.spawn(Object::empty());
        let water = Water {
            form: WaterForm::Sea,
            ..Water::default()
        };
        let _ = world
            .instances_mut()
            .add_builtin(sea, BuiltinComponent::Water(water));
        while {
            world.sync_waters(0.0, 0.0);
            world.waters().is_settling()
        } {}
        let mut spray = WaterSpray::default();
        spray.splash(Vec3::ZERO, 4.0, 9.81);
        let wanted = WaterSpray::textures(&world);
        for made in spray.emitters(&world, Vec3::ZERO) {
            assert!(wanted.contains(&made.emitter.texture.as_str()));
        }
    }

    #[test]
    fn consecutive_splashes_use_distinct_emitters() {
        let world = World::new();
        let mut spray = WaterSpray::default();
        let mut ids = std::collections::HashSet::new();
        for _ in 0..3 {
            spray.splash(Vec3::ZERO, 4.0, 9.81);
            for made in spray.emitters(&world, Vec3::ZERO) {
                assert!(ids.insert(made.id));
            }
        }
        assert_eq!(ids.len(), 6);
    }
}
