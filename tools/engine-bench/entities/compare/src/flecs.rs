use flecs_ecs::prelude::*;
use glam::{Mat4, Quat, Vec3};

use crate::harness::{Bench, sizes};
use crate::{bytes_of, kernels};

#[derive(Component, Clone, Copy)]
struct Transform(Mat4);
#[derive(Component, Clone, Copy)]
struct Position(Vec3);
#[derive(Component, Clone, Copy)]
struct Rotation(Vec3);
#[derive(Component, Clone, Copy)]
struct Velocity(Vec3);

#[derive(Component, Clone, Copy)]
struct Pose {
    position: Vec3,
    rotation: Quat,
    scale: f32,
}
#[derive(Component, Clone, Copy)]
struct Motion {
    linear: Vec3,
    angular: Vec3,
}

#[derive(Component, Clone, Copy)]
struct A(f32);
#[derive(Component, Clone, Copy)]
struct B(f32);
#[derive(Component, Clone, Copy)]
struct C(f32);
#[derive(Component, Clone, Copy)]
struct D(f32);
#[derive(Component, Clone, Copy)]
struct E(f32);

#[derive(Component, Clone, Copy)]
struct Data(f32);

fn spawn_standard(world: &World) {
    world
        .entity()
        .set(Transform(Mat4::from_scale(Vec3::ONE)))
        .set(Position(Vec3::X))
        .set(Rotation(Vec3::X))
        .set(Velocity(Vec3::X));
}

fn spawn_pose(world: &World, i: usize) -> Entity {
    let (position, rotation, linear, angular) = kernels::motion_state(i);
    world
        .entity()
        .set(Pose {
            position,
            rotation,
            scale: 1.0,
        })
        .set(Motion { linear, angular })
        .id()
}

macro_rules! fragmented {
    ($world:ident; $($name:ident),*) => {
        $(
            #[derive(Component, Clone, Copy)]
            struct $name(f32);
            for _ in 0..sizes::FRAGMENTED_PER_TYPE {
                $world.entity().set($name(0.0)).set(Data(1.0));
            }
        )*
    };
}

pub fn run(bench: &mut Bench) {
    let threads = bench.options().threads;

    bench.iter(
        "simple_insert",
        sizes::SIMPLE_INSERT,
        1,
        || (),
        |_| {
            let world = World::new();
            for _ in 0..sizes::SIMPLE_INSERT {
                spawn_standard(&world);
            }
            world
        },
    );

    bench.iter(
        "simple_iter",
        sizes::SIMPLE_ITER,
        1,
        || {
            let world = World::new();
            for _ in 0..sizes::SIMPLE_ITER {
                spawn_standard(&world);
            }
            let query = world.new_query::<(&Velocity, &mut Position)>();
            (query, world)
        },
        |(query, _)| {
            query.run(|mut it| {
                while it.next() {
                    let velocity = it.field::<Velocity>(0);
                    let mut position = it.field_mut::<Position>(1);
                    for i in it.iter() {
                        position[i].0 += velocity[i].0;
                    }
                }
            });
        },
    );

    bench.iter(
        "fragmented_iter",
        sizes::FRAGMENTED_PER_TYPE * sizes::FRAGMENTED_TYPES,
        1,
        || {
            let world = World::new();
            fragmented!(world; Z0, Z1, Z2, Z3, Z4, Z5, Z6, Z7, Z8, Z9, Z10, Z11, Z12, Z13, Z14, Z15, Z16, Z17, Z18, Z19, Z20, Z21, Z22, Z23, Z24, Z25);
            let query = world.new_query::<&mut Data>();
            (query, world)
        },
        |(query, _)| {
            query.run(|mut it| {
                while it.next() {
                    let mut data = it.field_mut::<Data>(0);
                    for i in it.iter() {
                        data[i].0 *= 2.0;
                    }
                }
            });
        },
    );

    bench.iter(
        "heavy_compute",
        sizes::HEAVY_COMPUTE,
        threads,
        || {
            let world = World::new();
            world.set_threads(threads as i32);
            for _ in 0..sizes::HEAVY_COMPUTE {
                world
                    .entity()
                    .set(Transform(Mat4::from_axis_angle(Vec3::X, 1.2)))
                    .set(Position(Vec3::X))
                    .set(Rotation(Vec3::X))
                    .set(Velocity(Vec3::X));
            }
            world
                .system::<(&mut Position, &mut Transform)>()
                .par_each(|(position, matrix)| kernels::heavy(&mut matrix.0, &mut position.0));
            world
        },
        |world| world.progress(),
    );

    bench.iter(
        "add_remove",
        sizes::ADD_REMOVE,
        1,
        || {
            let world = World::new();
            let entities: Vec<Entity> = (0..sizes::ADD_REMOVE)
                .map(|_| world.entity().set(A(0.0)).id())
                .collect();
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.entity_from_id(entity).set(B(0.0));
            }
            for &entity in entities.iter() {
                world.entity_from_id(entity).remove(B::id());
            }
        },
    );

    bench.iter(
        "schedule",
        sizes::SCHEDULE_PER_SET * 4,
        threads,
        || {
            let world = World::new();
            world.set_threads(threads as i32);
            for _ in 0..sizes::SCHEDULE_PER_SET {
                world.entity().set(A(0.0)).set(B(0.0));
                world.entity().set(A(0.0)).set(B(0.0)).set(C(0.0));
                world
                    .entity()
                    .set(A(0.0))
                    .set(B(0.0))
                    .set(C(0.0))
                    .set(D(0.0));
                world
                    .entity()
                    .set(A(0.0))
                    .set(B(0.0))
                    .set(C(0.0))
                    .set(E(0.0));
            }
            world
                .system::<(&mut A, &mut B)>()
                .par_each(|(a, b)| std::mem::swap(&mut a.0, &mut b.0));
            world
                .system::<(&mut C, &mut D)>()
                .par_each(|(c, d)| std::mem::swap(&mut c.0, &mut d.0));
            world
                .system::<(&mut C, &mut E)>()
                .par_each(|(c, e)| std::mem::swap(&mut c.0, &mut e.0));
            world
        },
        |world| world.progress(),
    );

    bench.iter(
        "serialize",
        sizes::SERIALIZE,
        1,
        || {
            let world = World::new();
            for _ in 0..sizes::SERIALIZE {
                spawn_standard(&world);
            }
            let query = world.new_query::<(&Transform, &Position, &Rotation, &Velocity)>();
            (query, world, Vec::<u8>::with_capacity(1 << 20))
        },
        |(query, _, out)| {
            out.clear();
            query.run(|mut it| {
                while it.next() {
                    let t = it.field::<Transform>(0);
                    let p = it.field::<Position>(1);
                    let r = it.field::<Rotation>(2);
                    let v = it.field::<Velocity>(3);
                    for i in it.iter() {
                        out.extend_from_slice(bytes_of(&t[i].0));
                        out.extend_from_slice(bytes_of(&p[i].0));
                        out.extend_from_slice(bytes_of(&r[i].0));
                        out.extend_from_slice(bytes_of(&v[i].0));
                    }
                }
            });
            out.len()
        },
    );

    bench.iter_batched(
        "spawn_batch",
        sizes::SPAWN_BATCH,
        1,
        || {
            let world = World::new();
            let warm: Vec<Entity> = (0..sizes::SPAWN_BATCH)
                .map(|i| spawn_pose(&world, i))
                .collect();
            for entity in warm {
                world.entity_from_id(entity).destruct();
            }
            world
        },
        |world| {
            world.defer_begin();
            for i in 0..sizes::SPAWN_BATCH {
                spawn_pose(world, i);
            }
            world.defer_end();
        },
    );

    bench.iter_batched(
        "despawn_batch",
        sizes::DESPAWN_BATCH,
        1,
        || {
            let world = World::new();
            let entities: Vec<Entity> = (0..sizes::DESPAWN_BATCH)
                .map(|i| spawn_pose(&world, i))
                .collect();
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.entity_from_id(entity).destruct();
            }
        },
    );

    bench.skip("cell_move", "flecs has no spatial partition");
    bench.skip(
        "changed_scan",
        "flecs tracks changes per table, so it can't skip the unchanged rows of a table of 100,000",
    );

    bench.iter(
        "command_apply",
        sizes::COMMAND_APPLY,
        1,
        || {
            let world = World::new();
            let entities: Vec<Entity> = (0..sizes::COMMAND_APPLY)
                .map(|i| spawn_pose(&world, i))
                .collect();
            let all = world.new_query::<&Pose>();
            (all, world, entities)
        },
        |(all, world, entities)| {
            world.defer_begin();
            for &entity in entities.iter() {
                world.entity_from_id(entity).destruct();
            }
            for i in 0..sizes::COMMAND_APPLY {
                spawn_pose(world, i);
            }
            world.defer_end();
            entities.clear();
            all.each_entity(|entity, _| entities.push(entity.id()));
        },
    );

    let count = 1_000_000;
    bench.iter(
        "motion",
        count,
        threads,
        || {
            let world = World::new();
            world.set_threads(threads as i32);
            for i in 0..count {
                spawn_pose(&world, i);
            }
            world
                .system::<(&mut Pose, &Motion)>()
                .par_each(|(pose, motion)| {
                    kernels::integrate(
                        &mut pose.position,
                        &mut pose.rotation,
                        motion.linear,
                        motion.angular,
                        kernels::DT,
                    )
                });
            world
        },
        |world| world.progress(),
    );
}
