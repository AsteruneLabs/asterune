use rustc_hash::FxHashMap;

use asterune_game_core::instance::InstanceId;
use asterune_game_core::world::World;
use glam::{Quat, Vec2, Vec3, Vec3Swizzles};

use crate::render::{MOST_STIRS, STIR_REACH, Stir};

const DEEPEST: f32 = 0.6;
const UNSEEN: f32 = 1.2;
const NARROWEST: f32 = 0.35;
const LEAP: f32 = 4.0;
const LOOK: f32 = 0.5;

#[derive(Clone, Copy)]
struct Thing {
    id: InstanceId,
    middle: Vec3,
    rotation: Quat,
    half: Vec3,
}

impl Thing {
    fn reach(&self) -> Vec3 {
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| self.rotation * (axis * self.half));
        axes.iter().fold(Vec3::ZERO, |sum, axis| sum + axis.abs())
    }

    fn is_near(&self, eye: Vec3) -> bool {
        let aside = (self.middle - eye).xz().length();
        self.half.min_element() > 0.0 && aside < STIR_REACH + self.half.max_element()
    }

    fn outline(&self) -> (Vec2, f32) {
        let axes =
            [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| (self.rotation * (axis * self.half)).xz());
        let mut by_length = axes;
        by_length.sort_by(|a, b| b.length().total_cmp(&a.length()));
        let [long, wide, _] = by_length;
        let radius = wide.length().max(0.05);
        let ends = (long.length() - radius).max(0.0);
        (long.normalize_or_zero() * ends, radius)
    }
}

#[derive(Clone, Copy)]
struct Was {
    at: Vec2,
    deep: f32,
}

#[derive(Default)]
pub(crate) struct WaterWakes {
    was: FxHashMap<InstanceId, Was>,
    was_scratch: FxHashMap<InstanceId, Was>,
    things_scratch: Vec<Thing>,
    standing: Vec<Thing>,
    until_look: f32,
}

impl WaterWakes {
    pub(crate) fn stirs(&mut self, world: &World, eye: Vec3, seconds: f32) -> Vec<Stir> {
        let waters = world.waters();
        if seconds <= 0.0 {
            return Vec::new();
        }
        let near_box = |min: Vec3, max: Vec3| {
            let aside = eye.xz() - eye.xz().clamp(min.xz(), max.xz());
            aside.length_squared() < STIR_REACH * STIR_REACH
        };
        let has_nearby_water = waters
            .bodies()
            .any(|body| !body.surface.is_empty() && near_box(body.surface.min, body.surface.max))
            || waters.pools().next().is_some();
        if !has_nearby_water {
            self.was.clear();
            self.standing.clear();
            return Vec::new();
        }
        self.look_for_standing(world, eye, seconds);
        let scene = world.physics_scene();
        let mut things = std::mem::take(&mut self.things_scratch);
        things.clear();
        let eye_xz = eye.xz();
        for body in scene.bodies() {
            let max_half = body.half_extent.max_element();
            if body.half_extent.min_element() <= 0.0 {
                continue;
            }
            let loose = STIR_REACH + max_half + body.bounds_center.length();
            if (body.world.position.xz() - eye_xz).length_squared() >= loose * loose {
                continue;
            }
            let thing = Thing {
                id: body.id,
                middle: body.world.transform_point(body.bounds_center),
                rotation: body.world.rotation,
                half: body.half_extent,
            };
            if thing.is_near(eye) {
                things.push(thing);
            }
        }
        things.extend(&self.standing);
        let far = |thing: &Thing| thing.middle.distance_squared(eye);
        things.sort_unstable_by(|a, b| far(a).total_cmp(&far(b)));
        things.truncate(MOST_STIRS * 2);
        std::mem::swap(&mut self.was, &mut self.was_scratch);
        self.was.clear();
        let mut stirs = Vec::new();
        for thing in things.drain(..) {
            let (now, stir) = stir_of(world, &thing, self.was_scratch.remove(&thing.id), seconds);
            self.was.insert(thing.id, now);
            stirs.extend(stir);
        }
        self.things_scratch = things;
        self.was_scratch.clear();
        stirs.truncate(MOST_STIRS);
        stirs
    }

    fn look_for_standing(&mut self, world: &World, eye: Vec3, seconds: f32) {
        self.until_look -= seconds;
        if self.until_look > 0.0 {
            return;
        }
        self.until_look = LOOK;
        self.standing.clear();
        let near = |min: Vec3, max: Vec3| {
            let aside = eye.xz() - eye.xz().clamp(min.xz(), max.xz());
            aside.length() < STIR_REACH
        };
        let runs = world.waters().bodies().any(|body| {
            let surface = &body.surface;
            !surface.is_empty() && !surface.is_still() && near(surface.min, surface.max)
        });
        if !runs {
            return;
        }
        let scene = world.physics_scene();
        let standing = scene
            .colliders()
            .filter(|collider| collider.body.is_none() && collider.solid);
        let things = standing.map(|collider| Thing {
            id: collider.id,
            middle: collider.world.position,
            rotation: collider.world.rotation,
            half: collider.shape.size.abs() * 0.5,
        });
        self.standing.extend(
            things
                .filter(|thing| thing.is_near(eye))
                .filter(|thing| {
                    in_water(world, thing).is_some_and(|wet| wet.velocity != Vec2::ZERO)
                })
                .take(MOST_STIRS / 2),
        );
    }
}

struct Wet {
    deep: f32,
    velocity: Vec2,
}

fn in_water(world: &World, thing: &Thing) -> Option<Wet> {
    let half = thing.reach().y;
    let bottom = thing.middle.y - half;
    let found = world.sample_water(thing.middle.with_y(bottom), 0.0)?;
    let under = found.height - (thing.middle.y + half);
    let deep = (found.height - bottom).clamp(0.0, DEEPEST.min(half * 2.0));
    let shows = 1.0 - (under / UNSEEN).clamp(0.0, 1.0);
    (shows > 0.0).then_some(Wet {
        deep: deep * shows,
        velocity: found.velocity.xz(),
    })
}

fn stir_of(world: &World, thing: &Thing, was: Option<Was>, seconds: f32) -> (Was, Option<Stir>) {
    const SLOWEST: f32 = 0.12;
    const LEAST: f32 = 0.002;
    const WHITE: [f32; 2] = [2.0, 6.5];
    let at = thing.middle.xz();
    let wet = in_water(world, thing);
    let deep = wet.as_ref().map_or(0.0, |wet| wet.deep);
    let now = Was { at, deep };
    let Some(was) = was.filter(|was| was.at.distance(at) < LEAP) else {
        return (now, None);
    };
    if deep <= 0.0 && was.deep <= 0.0 {
        return (now, None);
    }
    let velocity = wet.map_or(Vec2::ZERO, |wet| wet.velocity);
    let before = was.at + velocity * seconds;
    let speed = before.distance(at) / seconds;
    if speed < SLOWEST && (deep - was.deep).abs() < LEAST {
        return (now, None);
    }
    let (along, wide) = thing.outline();
    let radius = wide.max(NARROWEST);
    let share = wide / radius;
    let sinking = (deep - was.deep).max(0.0) / seconds;
    let white = ((speed.max(sinking) - WHITE[0]) / (WHITE[1] - WHITE[0])).clamp(0.0, 1.0);
    let stir = Stir {
        before: before.to_array(),
        now: at.to_array(),
        along: along.to_array(),
        deep: [was.deep * share, deep * share],
        radius,
        foam: white * (deep / 0.3).min(1.0) * share,
        ..Stir::default()
    };
    (now, Some(stir))
}

#[cfg(test)]
mod tests {
    use asterune_game_core::instance::object::{BuiltinComponent, Water, WaterForm};
    use asterune_game_core::world_api::Object;

    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn sea_with_crate(at: Vec3) -> (World, InstanceId) {
        let mut world = World::new();
        let sea = world.spawn(Object::empty().at(Vec3::ZERO));
        let mut water = Water {
            form: WaterForm::Sea,
            ..Water::default()
        };
        water.look.wave_size = 0.0;
        let _ = world
            .instances_mut()
            .add_builtin(sea, BuiltinComponent::Water(water));
        let body = Object::block().size(Vec3::splat(2.0)).at(at);
        let crate_ = world.spawn(body);
        while {
            world.sync_waters(0.0, 0.0);
            world.waters().is_settling()
        } {}
        (world, crate_)
    }

    fn move_to(world: &mut World, id: InstanceId, at: Vec3) {
        let mut pose = world.world_pose(id).unwrap();
        pose.position = at;
        world.set_object_world_frame(id, "Position", pose).unwrap();
    }

    #[test]
    fn surface_motion_stirs_entire_path() {
        let (mut world, id) = sea_with_crate(Vec3::new(3.0, 0.5, 0.0));
        let mut wakes = WaterWakes::default();
        let eye = Vec3::Y * 5.0;
        assert_eq!(wakes.stirs(&world, eye, FRAME), []);
        assert_eq!(wakes.stirs(&world, eye, FRAME), [], "it stands still");
        move_to(&mut world, id, Vec3::new(3.1, 0.5, 0.0));
        let stirs = wakes.stirs(&world, eye, FRAME);
        let [stir] = stirs.as_slice() else {
            panic!("{stirs:?}");
        };
        assert_eq!((stir.before, stir.now), ([3.0, 0.0], [3.1, 0.0]));
        assert!((stir.deep[1] - 0.5).abs() < 0.01, "{stir:?}");
        assert!((stir.radius - 1.0).abs() < 0.01, "{stir:?}");
    }

    #[test]
    fn submerged_and_airborne_motion_skip_ripples() {
        for height in [-4.0, 1.5] {
            let (mut world, id) = sea_with_crate(Vec3::new(3.0, height, 0.0));
            let mut wakes = WaterWakes::default();
            wakes.stirs(&world, Vec3::ZERO, FRAME);
            move_to(&mut world, id, Vec3::new(3.1, height, 0.0));
            assert_eq!(wakes.stirs(&world, Vec3::ZERO, FRAME), [], "at {height}");
        }
    }
}
