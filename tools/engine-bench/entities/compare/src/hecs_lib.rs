use glam::{Mat4, Quat, Vec3};
use hecs::{CommandBuffer, World};
use rayon::prelude::*;

use crate::harness::{Bench, sizes};
use crate::{bytes_of, kernels};

#[derive(Clone, Copy)]
struct Transform(Mat4);
#[derive(Clone, Copy)]
struct Position(Vec3);
#[derive(Clone, Copy)]
struct Rotation(Vec3);
#[derive(Clone, Copy)]
struct Velocity(Vec3);

#[derive(Clone, Copy)]
struct Pose {
    position: Vec3,
    rotation: Quat,
    scale: f32,
}
#[derive(Clone, Copy)]
struct Motion {
    linear: Vec3,
    angular: Vec3,
}

#[derive(Clone, Copy)]
struct A(f32);
#[derive(Clone, Copy)]
struct B(f32);
#[derive(Clone, Copy)]
struct C(f32);
#[derive(Clone, Copy)]
struct D(f32);
#[derive(Clone, Copy)]
struct E(f32);

#[derive(Clone, Copy)]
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
            #[derive(Clone, Copy)]
            struct $name(f32);
            $world.spawn_batch((0..sizes::FRAGMENTED_PER_TYPE).map(|_| ($name(0.0), Data(1.0))));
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
            world
        },
        |world| {
            for (velocity, position) in world.query_mut::<(&Velocity, &mut Position)>() {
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
            world
        },
        |world| {
            for data in world.query_mut::<&mut Data>() {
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
            world
        },
        |world| {
            world
                .query_mut::<(&mut Position, &mut Transform)>()
                .into_iter_batched(64)
                .par_bridge()
                .for_each(|batch| {
                    for (position, matrix) in batch {
                        kernels::heavy(&mut matrix.0, &mut position.0);
                    }
                });
        },
    );

    bench.iter(
        "add_remove",
        sizes::ADD_REMOVE,
        1,
        || {
            let mut world = World::new();
            let entities: Vec<_> = world
                .spawn_batch((0..sizes::ADD_REMOVE).map(|_| (A(0.0),)))
                .collect();
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.insert_one(entity, B(0.0)).unwrap();
            }
            for &entity in entities.iter() {
                world.remove_one::<B>(entity).unwrap();
            }
        },
    );

    bench.skip("schedule", "hecs has no scheduler");

    bench.iter(
        "serialize",
        sizes::SERIALIZE,
        1,
        || {
            let mut world = World::new();
            world.spawn_batch((0..sizes::SERIALIZE).map(|_| standard()));
            (world, Vec::<u8>::with_capacity(1 << 20))
        },
        |(world, out)| {
            out.clear();
            for (t, p, r, v) in world.query_mut::<(&Transform, &Position, &Rotation, &Velocity)>() {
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
            let warm: Vec<_> = world
                .spawn_batch((0..sizes::SPAWN_BATCH).map(pose_bundle))
                .collect();
            for entity in warm {
                world.despawn(entity).unwrap();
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
            let entities: Vec<_> = world
                .spawn_batch((0..sizes::DESPAWN_BATCH).map(pose_bundle))
                .collect();
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.despawn(entity).unwrap();
            }
        },
    );

    bench.skip("cell_move", "hecs has no spatial partition");
    bench.skip("changed_scan", "hecs has no change ticks");

    bench.iter(
        "command_apply",
        sizes::COMMAND_APPLY,
        1,
        || {
            let mut world = World::new();
            let entities: Vec<_> = world
                .spawn_batch((0..sizes::COMMAND_APPLY).map(pose_bundle))
                .collect();
            (world, entities, CommandBuffer::new())
        },
        |(world, entities, commands)| {
            for &entity in entities.iter() {
                commands.despawn(entity);
            }
            for i in 0..sizes::COMMAND_APPLY {
                let (pose, motion) = pose_bundle(i);
                commands.spawn((pose, motion));
            }
            commands.run_on(world);
            entities.clear();
            entities.extend(
                world
                    .query_mut::<(hecs::Entity, &Pose)>()
                    .into_iter()
                    .map(|(entity, _)| entity),
            );
        },
    );

    motion(bench, 1_000_000, threads);
}

fn motion(bench: &mut Bench, count: usize, threads: usize) {
    bench.iter(
        "motion",
        count,
        threads,
        || {
            let mut world = World::new();
            world.spawn_batch((0..count).map(pose_bundle));
            world
        },
        |world| {
            world
                .query_mut::<(&mut Pose, &Motion)>()
                .into_iter_batched(4096)
                .par_bridge()
                .for_each(|batch| {
                    for (pose, motion) in batch {
                        kernels::integrate(
                            &mut pose.position,
                            &mut pose.rotation,
                            motion.linear,
                            motion.angular,
                            kernels::DT,
                        );
                    }
                });
        },
    );
}

#[allow(dead_code)]
fn unused(_: (C, D, E)) {}
