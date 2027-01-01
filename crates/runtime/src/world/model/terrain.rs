use glam::Vec3;

use crate::instance::terrain::TerrainMaterial;
use crate::instance::{InstanceComponent, InstanceId, TerrainComponent};
use crate::world::collision::{Aabb, PrimitiveCollider};
use crate::world::ground::Ground;
use crate::world::model::World;
use crate::world::model::parallel::{read, write};

impl World {
    pub fn terrain_id(&self) -> Option<InstanceId> {
        crate::datamodel::world_terrain(self.instances(), self.world_root_id)
    }

    pub fn terrain(&self) -> Option<&TerrainComponent> {
        let id = self.terrain_id()?;
        match &self.node(id)?.component {
            InstanceComponent::Terrain(terrain) => Some(terrain),
            _ => None,
        }
    }

    pub fn terrain_mut(&mut self) -> Option<&mut TerrainComponent> {
        let id = self.terrain_id()?;
        match &mut self.node_mut(id)?.component {
            InstanceComponent::Terrain(terrain) => Some(terrain),
            _ => None,
        }
    }

    pub fn sync_ground_features(&mut self) {
        if let Some(terrain) = self.terrain_id() {
            crate::instance::object::curve_terrain::sync(self.instances_mut(), terrain);
        }
    }

    pub fn ground(&self) -> Option<Ground> {
        let id = self.terrain_id()?;
        let field = &self.terrain()?.field;
        if let Some(ground) = read(&self.ground).as_ref()
            && ground.is_of(id, field)
        {
            return Some(ground.clone());
        }
        let mut held = write(&self.ground);
        let ground = match held.take() {
            Some(ground) if ground.is_of(id, field) => Some(ground),
            Some(ground) => ground.brought_to(id, field),
            None => Ground::of(id, field),
        };
        held.clone_from(&ground);
        ground
    }

    pub fn adopt_ground(&mut self, old: &mut World) {
        *write(&self.ground) = write(&old.ground).take();
        self.waters = std::mem::take(&mut old.waters);
    }

    pub fn sync_waters(&mut self, now: f64, dt: f32) {
        let mut waters = std::mem::take(&mut self.waters);
        waters.sync(self.instances(), self.ground().as_ref(), dt);
        let wind = Vec3::from_array(self.data_model.world_record().global_wind);
        waters.run(self.instances(), now, dt, wind);
        self.waters = waters;
    }

    pub fn waters(&self) -> &crate::world::water::Waters {
        &self.waters
    }

    pub fn waters_mut(&mut self) -> &mut crate::world::water::Waters {
        &mut self.waters
    }

    pub(super) fn prepare_ground(&self, ground: &Ground) {
        const AROUND: f32 = 6.0;
        const AHEAD: f32 = 0.5;
        for &id in self
            .instances()
            .builtin_ids(crate::instance::object::ComponentKind::Movement)
            .iter()
        {
            let Some(motor) = self.controller_motion(id) else {
                continue;
            };
            let next = motor.position + motor.velocity.clamp_length_max(100.0) * AHEAD;
            ground.prepare(&Aabb {
                min: motor.position.min(next) - AROUND,
                max: motor.position.max(next) + AROUND,
            });
        }
    }

    pub fn colliders_near(&self, bounds: &Aabb) -> Vec<PrimitiveCollider> {
        let mut near: Vec<PrimitiveCollider> = self
            .primitive_colliders()
            .iter()
            .filter(|collider| collider.bounds.overlaps_or_touches(bounds))
            .cloned()
            .collect();
        if let Some(ground) = self.ground() {
            near.extend(ground.colliders_in(bounds));
        }
        near
    }

    pub fn adopt_physics_scene(&mut self, old: &mut World) {
        let mut scene = std::mem::take(old.physics_scene.get_mut());
        scene.sync_across(old.instances(), self.instances());
        *self.physics_scene.get_mut() = scene;
    }

    pub fn terrain_material_at(&self, point: Vec3) -> Option<TerrainMaterial> {
        let sample = self.ground()?.sample(point);
        (sample.distance < 1.0).then_some(sample.material)
    }
}

#[cfg(test)]
mod tests {
    use asterune_core_types::terrain::generate::{Biome, GenerateOptions};
    use asterune_core_types::terrain::shapes::Shape;
    use glam::IVec2;

    use super::*;
    use crate::terrain::edit::fill;

    fn world_with_ground() -> World {
        let mut world = World::new();
        let terrain = world.terrain_mut().expect("every place has terrain");
        crate::terrain::landscape::flat(
            &mut terrain.field,
            IVec2::splat(-40),
            IVec2::splat(40),
            2.0,
            TerrainMaterial::GRASS,
        );
        world
    }

    fn mound(world: &mut World) {
        let shape = Shape::Ball {
            center: Vec3::new(0.75, 2.0, 0.75),
            radius: 2.5,
        };
        let field = &mut world.terrain_mut().unwrap().field;
        fill(field, &shape, Some(TerrainMaterial::ROCK));
    }

    fn all() -> Aabb {
        Aabb {
            min: Vec3::splat(-60.0),
            max: Vec3::splat(60.0),
        }
    }

    fn top_at(world: &World, x: f32, z: f32) -> f32 {
        world
            .ground()
            .unwrap()
            .colliders_in(&all())
            .iter()
            .filter_map(|collider| collider.cast_ray_down(Vec3::new(x, 12.5, z), 25.0))
            .map(|hit| hit.position.y)
            .fold(f32::MIN, f32::max)
    }

    #[test]
    fn collision_meshes_follow_edits() {
        let mut world = world_with_ground();
        assert!((top_at(&world, 0.75, 0.75) - 2.0).abs() < 0.014);
        mound(&mut world);
        let top = top_at(&world, 0.75, 0.75);
        assert!((top - 4.5).abs() < 0.05, "{top}");
        assert_eq!(
            world.terrain_material_at(Vec3::new(0.75, top, 0.75)),
            Some(TerrainMaterial::ROCK)
        );
    }

    fn meshed_again(world: &mut World, edit: impl FnOnce(&mut World)) -> (usize, usize) {
        let meshes = |world: &World| {
            let mut out = std::collections::BTreeMap::new();
            world.ground().unwrap().visit(&all(), |at, collider| {
                let mesh = collider.mesh.as_ref().unwrap();
                let place = std::ptr::from_ref(mesh.0.as_ref()).cast::<u8>() as usize;
                out.insert(at.to_array(), (place, collider.clone()));
            });
            out
        };
        let before = meshes(world);
        edit(world);
        let after = meshes(world);
        let again = after
            .iter()
            .filter(|(at, (place, _))| before.get(*at).is_none_or(|(old, _)| old != place))
            .count();
        (again, after.len())
    }

    #[test]
    fn edit_remeshes_only_affected_cubes() {
        let mut world = world_with_ground();
        let (again, all) = meshed_again(&mut world, mound);
        assert!((1..=8).contains(&again), "{again} of {all}");
        assert!(all > 20, "{all}");
    }

    #[test]
    fn edited_copy_reuses_unchanged_meshes() {
        let mut world = world_with_ground();
        let (again, _) = meshed_again(&mut world, |world| {
            let terrain = world.terrain_mut().unwrap();
            terrain.field = terrain.field.clone();
            mound(world);
        });
        assert!((1..=8).contains(&again), "{again}");
    }

    #[test]
    fn replacing_world_adopts_ground() {
        let mut world = world_with_ground();
        let (again, all) = meshed_again(&mut world, |world| {
            let mut next = World::new();
            next.terrain_mut().unwrap().field = world.terrain().unwrap().field.clone();
            next.adopt_ground(world);
            *world = next;
        });
        assert_eq!(again, 0, "of {all}");
    }

    #[test]
    fn retained_terrain_snapshot_survives_edit() {
        let mut world = world_with_ground();
        let held = world.ground().unwrap();
        mound(&mut world);
        assert!(top_at(&world, 0.75, 0.75) > 4.0);
        let height = held.floors(0.75, 0.75, -50.0, 50.0)[0].height;
        assert!((height - 2.0).abs() < 0.01, "{height}");
        assert!(
            held.colliders_in(&all())
                .iter()
                .all(|c| c.bounds.max.y < 2.1)
        );
    }

    fn false_falls(world: &World, start: Vec3, direction: Vec3, seconds: f32) -> (usize, usize) {
        use crate::world::motor::{MoveInput, Mover};
        let field = &world.terrain().unwrap().field;
        let ground = |x: f32, z: f32| {
            crate::terrain::query::surface_height(field, x, z, 112.0, -28.0).unwrap_or(f32::MIN)
        };
        let mut character =
            Mover::new(Vec3::new(start.x, ground(start.x, start.z) + 0.14, start.z));
        let mut steps = 0;
        let mut falls = 0;
        let dt = crate::world::motor::MOTOR_FIXED_DT;
        for tick in 0..(seconds / dt) as usize {
            let events = character.step(
                dt,
                MoveInput {
                    direction,
                    camera_relative: false,
                    ..Default::default()
                },
                0.0,
                world,
            );
            if tick < 60 {
                continue;
            }
            steps += 1;
            let under = ground(character.position.x, character.position.z);
            let touching = (character.position.y - under).abs() < 0.28;
            let flicker = matches!(
                events.state,
                crate::world::CharacterStateType::Freefall
                    | crate::world::CharacterStateType::Landed
            );
            if flicker && touching {
                falls += 1;
            }
        }
        (falls, steps)
    }

    #[test]
    fn rolling_hills_preserve_ground_contact() {
        let mut world = World::new();
        let terrain = world.terrain_mut().unwrap();
        crate::terrain::generate::generate(
            &mut terrain.field,
            &GenerateOptions {
                min: Vec3::new(-44.8, -8.96, -44.8),
                max: Vec3::new(44.8, 44.8, 44.8),
                biomes: vec![Biome::Hills, Biome::Mountains],
                seed: 3,
                ..Default::default()
            },
        );
        let mut worst = (0, 1);
        for direction in [Vec3::X, Vec3::NEG_Z, Vec3::new(-0.7, 0.0, 0.7)] {
            let (falls, steps) = false_falls(&world, Vec3::ZERO, direction, 4.0);
            tracing::info!("{direction}: {falls} of {steps} steps in freefall on the ground");
            if falls * worst.1 > worst.0 * steps {
                worst = (falls, steps);
            }
        }
        assert!(
            worst.0 * 100 <= worst.1,
            "fell on solid slopes {} of {} steps",
            worst.0,
            worst.1
        );
    }

    #[test]
    fn character_climbs_hill_and_reads_ground_material() {
        use crate::world::motor::{MoveInput, Mover};
        let mut world = world_with_ground();
        let terrain = world.terrain_mut().unwrap();
        let hill = Shape::Ball {
            center: Vec3::new(11.2, -11.2, 0.0),
            radius: 17.92,
        };
        fill(&mut terrain.field, &hill, Some(TerrainMaterial::ROCK));
        let mut character = Mover::new(Vec3::new(-8.4, 2.52, 0.0));
        let mut highest: f32 = 0.0;
        for _ in 0..(240 * 4) {
            character.step(
                1.0 / 240.0,
                MoveInput {
                    direction: Vec3::X,
                    camera_relative: false,
                    ..Default::default()
                },
                0.0,
                &world,
            );
            highest = highest.max(character.position.y);
            let ground = crate::terrain::query::surface_height(
                &world.terrain().unwrap().field,
                character.position.x,
                character.position.z,
                56.0,
                -14.0,
            )
            .unwrap_or_else(|| panic!("no ground at {:?}", character.position));
            assert!(
                character.position.y > ground - 0.28,
                "sank into the hill at {:?} (ground {ground})",
                character.position
            );
        }
        assert!(
            character.position.x > 2.8,
            "walked on, at {:?}",
            character.position
        );
        assert!(highest > 4.48, "climbed the hill, highest {highest}");
        assert_eq!(
            world.terrain_material_at(character.position),
            Some(TerrainMaterial::ROCK)
        );
    }
}
