use bevy_ecs::prelude::*;
use bevy_ecs::world::CommandQueue;
use bevy_tasks::{ComputeTaskPool, TaskPoolBuilder};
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

fn standard() -> (Transform, Position, Rotation, Velocity) {
    (
        Transform(Mat4::from_scale(Vec3::ONE)),
        Position(Vec3::X),
        Rotation(Vec3::X),
        Velocity(Vec3::X),
    )
}

fn pose_bundle(i: usize) -> (Pose, Motion) {
    let (position, rotation, linear, angular) = kernels::motion_state(i);
    (
        Pose {
            position,
            rotation,
            scale: 1.0,
        },
        Motion { linear, angular },
    )
}

macro_rules! fragmented {
    ($world:ident; $($name:ident),*) => {
        $(
            #[derive(Component, Clone, Copy)]
            struct $name(f32);
            $world.spawn_batch((0..sizes::FRAGMENTED_PER_TYPE).map(|_| ($name(0.0), Data(1.0))));
        )*
    };
}

fn ab(mut query: Query<(&mut A, &mut B)>) {
    for (mut a, mut b) in query.iter_mut() {
        std::mem::swap(&mut a.0, &mut b.0);
    }
}

fn cd(mut query: Query<(&mut C, &mut D)>) {
    for (mut c, mut d) in query.iter_mut() {
        std::mem::swap(&mut c.0, &mut d.0);
    }
}

fn ce(mut query: Query<(&mut C, &mut E)>) {
    for (mut c, mut e) in query.iter_mut() {
        std::mem::swap(&mut c.0, &mut e.0);
    }
}

pub fn run(bench: &mut Bench) {
    let threads = bench.options().threads;
    ComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(threads).build());

    bench.iter(
        "simple_insert",
        sizes::SIMPLE_INSERT,
        1,
        || (),
        |_| {
            let mut world = World::new();
            world.spawn_batch((0..sizes::SIMPLE_INSERT).map(|_| standard()));
            world
        },
    );

    bench.iter(
        "simple_iter",
        sizes::SIMPLE_ITER,
        1,
        || {
            let mut world = World::new();
            world.spawn_batch((0..sizes::SIMPLE_ITER).map(|_| standard()));
            let query = world.query::<(&Velocity, &mut Position)>();
            (world, query)
        },
        |(world, query)| {
            for (velocity, mut position) in query.iter_mut(world) {
                position.0 += velocity.0;
            }
        },
    );

    bench.iter(
        "fragmented_iter",
        sizes::FRAGMENTED_PER_TYPE * sizes::FRAGMENTED_TYPES,
        1,
        || {
            let mut world = World::new();
            fragmented!(world; Z0, Z1, Z2, Z3, Z4, Z5, Z6, Z7, Z8, Z9, Z10, Z11, Z12, Z13, Z14, Z15, Z16, Z17, Z18, Z19, Z20, Z21, Z22, Z23, Z24, Z25);
            let query = world.query::<&mut Data>();
            (world, query)
        },
        |(world, query)| {
            for mut data in query.iter_mut(world) {
                data.0 *= 2.0;
            }
        },
    );

    bench.iter(
        "heavy_compute",
        sizes::HEAVY_COMPUTE,
        threads,
        || {
            let mut world = World::new();
            world.spawn_batch((0..sizes::HEAVY_COMPUTE).map(|_| {
                (
                    Transform(Mat4::from_axis_angle(Vec3::X, 1.2)),
                    Position(Vec3::X),
                    Rotation(Vec3::X),
                    Velocity(Vec3::X),
                )
            }));
            let query = world.query::<(&mut Position, &mut Transform)>();
            (world, query)
        },
        |(world, query)| {
            query
                .par_iter_mut(world)
                .for_each(|(mut position, mut matrix)| {
                    kernels::heavy(&mut matrix.0, &mut position.0);
                });
        },
    );

    bench.iter(
        "add_remove",
        sizes::ADD_REMOVE,
        1,
        || {
            let mut world = World::new();
            let entities: Vec<Entity> = world
                .spawn_batch((0..sizes::ADD_REMOVE).map(|_| A(0.0)))
                .collect();
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.entity_mut(entity).insert(B(0.0));
            }
            for &entity in entities.iter() {
                world.entity_mut(entity).remove::<B>();
            }
        },
    );

    bench.iter(
        "schedule",
        sizes::SCHEDULE_PER_SET * 4,
        threads,
        || {
            let mut world = World::new();
            world.spawn_batch((0..sizes::SCHEDULE_PER_SET).map(|_| (A(0.0), B(0.0))));
            world.spawn_batch((0..sizes::SCHEDULE_PER_SET).map(|_| (A(0.0), B(0.0), C(0.0))));
            world.spawn_batch(
                (0..sizes::SCHEDULE_PER_SET).map(|_| (A(0.0), B(0.0), C(0.0), D(0.0))),
            );
            world.spawn_batch(
                (0..sizes::SCHEDULE_PER_SET).map(|_| (A(0.0), B(0.0), C(0.0), E(0.0))),
            );
            let mut schedule = Schedule::default();
            schedule.add_systems((ab, cd, ce));
            schedule.run(&mut world);
            (world, schedule)
        },
        |(world, schedule)| schedule.run(world),
    );

    bench.iter(
        "serialize",
        sizes::SERIALIZE,
        1,
        || {
            let mut world = World::new();
            world.spawn_batch((0..sizes::SERIALIZE).map(|_| standard()));
            let query = world.query::<(&Transform, &Position, &Rotation, &Velocity)>();
            (world, query, Vec::<u8>::with_capacity(1 << 20))
        },
        |(world, query, out)| {
            out.clear();
            for (t, p, r, v) in query.iter(world) {
                out.extend_from_slice(bytes_of(&t.0));
                out.extend_from_slice(bytes_of(&p.0));
                out.extend_from_slice(bytes_of(&r.0));
                out.extend_from_slice(bytes_of(&v.0));
            }
            out.len()
        },
    );

    bench.iter_batched(
        "spawn_batch",
        sizes::SPAWN_BATCH,
        1,
        || {
            let mut world = World::new();
            let warm: Vec<Entity> = world
                .spawn_batch((0..sizes::SPAWN_BATCH).map(pose_bundle))
                .collect();
            for entity in warm {
                world.despawn(entity);
            }
            world
        },
        |world| {
            world
                .spawn_batch((0..sizes::SPAWN_BATCH).map(pose_bundle))
                .count()
        },
    );

    bench.iter_batched(
        "despawn_batch",
        sizes::DESPAWN_BATCH,
        1,
        || {
            let mut world = World::new();
            let entities: Vec<Entity> = world
                .spawn_batch((0..sizes::DESPAWN_BATCH).map(pose_bundle))
                .collect();
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.despawn(entity);
            }
        },
    );

    bench.skip("cell_move", "bevy_ecs has no spatial partition");

    bench.iter(
        "changed_scan",
        sizes::CHANGED_SCAN,
        1,
        || {
            let mut world = World::new();
            let entities: Vec<Entity> = world
                .spawn_batch((0..sizes::CHANGED_SCAN).map(pose_bundle))
                .collect();
            let changed = world.query_filtered::<&Pose, Changed<Pose>>();
            (world, entities, changed)
        },
        |(world, entities, changed)| {
            world.clear_trackers();
            for &entity in entities.iter().take(sizes::CHANGED_COUNT) {
                world.get_mut::<Pose>(entity).unwrap().position.x += 1.0;
            }
            changed.iter(world).count()
        },
    );

    bench.iter(
        "command_apply",
        sizes::COMMAND_APPLY,
        1,
        || {
            let mut world = World::new();
            let entities: Vec<Entity> = world
                .spawn_batch((0..sizes::COMMAND_APPLY).map(pose_bundle))
                .collect();
            let all = world.query_filtered::<Entity, With<Pose>>();
            (world, entities, CommandQueue::default(), all)
        },
        |(world, entities, queue, all)| {
            {
                let mut commands = Commands::new(queue, world);
                for &entity in entities.iter() {
                    commands.entity(entity).despawn();
                }
                for i in 0..sizes::COMMAND_APPLY {
                    commands.spawn(pose_bundle(i));
                }
            }
            queue.apply(world);
            entities.clear();
            entities.extend(all.iter(world));
        },
    );

    let count = 1_000_000;
    bench.iter(
        "motion",
        count,
        threads,
        || {
            let mut world = World::new();
            world.spawn_batch((0..count).map(pose_bundle));
            let query = world.query::<(&mut Pose, &Motion)>();
            (world, query)
        },
        |(world, query)| {
            query.par_iter_mut(world).for_each(|(mut pose, motion)| {
                let pose = &mut *pose;
                kernels::integrate(
                    &mut pose.position,
                    &mut pose.rotation,
                    motion.linear,
                    motion.angular,
                    kernels::DT,
                );
            });
        },
    );
}
