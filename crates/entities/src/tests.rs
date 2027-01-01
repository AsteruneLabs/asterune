use glam::{Quat, Vec3};

use crate::*;

component! {
    pub struct Pose { pub position: Vec3, pub rotation: Quat, pub scale: f32 }
}
component! {
    pub struct Motion { pub linear: Vec3, pub angular: Vec3 }
}
component! {
    pub struct Life { pub remaining: f32 }
}
component! {
    pub struct Dead;
}
component! {
    pub struct Tagged { pub value: u32, pub other: Entity }
}
component! {
    pub struct Flag { pub on: bool }
}

fn pose(x: f32, z: f32) -> Pose {
    Pose {
        position: Vec3::new(x, 0.0, z),
        rotation: Quat::IDENTITY,
        scale: 1.0,
    }
}

fn motion(x: f32) -> Motion {
    Motion {
        linear: Vec3::new(x, 0.0, 0.0),
        angular: Vec3::ZERO,
    }
}

#[test]
fn stale_handle_never_reaches_new_entity() {
    let mut world = EntityWorld::new();
    let old = world.spawn((Life { remaining: 1.0 },));
    world.despawn(old);
    let new = world.spawn((Life { remaining: 2.0 },));
    assert_eq!(new.index, old.index, "the index is reused");
    assert_ne!(new.generation, old.generation);
    assert!(!world.contains(old));
    assert_eq!(world.get::<Life>(old), None);
    assert!(!world.set(old, Life { remaining: 9.0 }));
    assert!(!world.despawn(old));
    assert_eq!(world.get::<Life>(new), Some(Life { remaining: 2.0 }));
    assert!(!Entity::NULL.is_null() || world.get::<Life>(Entity::NULL).is_none());
}

#[test]
fn despawn_preserves_other_entity_locations() {
    let mut world = EntityWorld::new();
    let mut entities = Vec::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..2000).map(|i| {
            (Life {
                remaining: i as f32,
            },)
        }),
        Some(&mut entities),
    );
    assert_eq!(entities.len(), 2000);
    for (i, &e) in entities.iter().enumerate() {
        if i % 3 == 0 {
            world.despawn(e);
        }
    }
    for (i, &e) in entities.iter().enumerate() {
        if i % 3 == 0 {
            assert!(!world.contains(e));
        } else {
            assert_eq!(
                world.get::<Life>(e),
                Some(Life {
                    remaining: i as f32
                })
            );
        }
    }
    assert_eq!(world.len(), 2000 - 667);
}

#[test]
fn insert_and_remove_move_between_archetypes() {
    let mut world = EntityWorld::new();
    let a = world.spawn((pose(0.0, 0.0),));
    let b = world.spawn((pose(1.0, 0.0),));
    assert!(world.insert(a, motion(2.0)));
    assert_eq!(world.get::<Motion>(a), Some(motion(2.0)));
    assert_eq!(world.get::<Pose>(a), Some(pose(0.0, 0.0)));
    assert_eq!(world.get::<Pose>(b), Some(pose(1.0, 0.0)));
    assert!(world.insert(a, motion(3.0)), "insert overwrites");
    assert_eq!(world.get::<Motion>(a), Some(motion(3.0)));
    assert!(world.insert(a, Dead));
    assert!(world.has::<Dead>(a));
    assert!(world.remove::<Motion>(a));
    assert!(!world.remove::<Motion>(a));
    assert_eq!(world.get::<Motion>(a), None);
    assert!(world.has::<Dead>(a));
    assert_eq!(world.get::<Pose>(a), Some(pose(0.0, 0.0)));
    assert_eq!(world.get::<Pose>(b), Some(pose(1.0, 0.0)));
}

#[test]
fn destroying_owner_destroys_entities() {
    let mut world = EntityWorld::new();
    let forest = OwnerId(7);
    let mut trees = Vec::new();
    world.spawn_batch(
        forest,
        (0..10_000).map(|i| (pose(i as f32, 0.0),)),
        Some(&mut trees),
    );
    let loose = world.spawn((pose(0.0, 0.0),));
    assert_eq!(world.owner_len(forest), 10_000);
    assert_eq!(world.despawn_owner(forest), 10_000);
    assert_eq!(world.owner_len(forest), 0);
    assert!(trees.iter().all(|&t| !world.contains(t)));
    assert!(world.contains(loose));
    assert_eq!(world.len(), 1);
    let again = world.spawn_owned(forest, (pose(0.0, 0.0),));
    assert!(!trees.contains(&again));
}

#[test]
fn entity_movement_updates_cell_tables() {
    let mut world = EntityWorld::new();
    let position = world.field(Pose::position);
    world.set_spatial(position, 64.0);
    let a = world.spawn((pose(10.0, 10.0), motion(0.0)));
    let b = world.spawn((pose(100.0, 10.0), motion(0.0)));
    let c = world.spawn((pose(-10.0, -70.0), motion(0.0)));
    assert_eq!(world.cell_of_entity(a), Some(Cell::new(0, 0)));
    assert_eq!(world.cell_of_entity(b), Some(Cell::new(1, 0)));
    assert_eq!(world.cell_of_entity(c), Some(Cell::new(-1, -2)));
    let mut q = world.query().write::<Pose>().build();
    q.for_each_chunk(&mut world, |chunk| {
        for p in chunk.write(position) {
            p.x += 64.0;
        }
    });
    assert_eq!(world.maintain(), 3);
    assert_eq!(world.cell_of_entity(a), Some(Cell::new(1, 0)));
    assert_eq!(world.cell_of_entity(b), Some(Cell::new(2, 0)));
    assert_eq!(world.cell_of_entity(c), Some(Cell::new(0, -2)));
    assert_eq!(world.get::<Pose>(a).unwrap().position.x, 74.0);
    assert_eq!(world.maintain(), 0, "unchanged chunks aren't scanned again");
    let mut near = world
        .query()
        .read::<Pose>()
        .region(Region::Near {
            centre: Vec3::new(70.0, 0.0, 10.0),
            radius: 5.0,
        })
        .build();
    assert_eq!(near.count(&world), 1);
}

#[test]
fn batch_spawn_assigns_cells_by_position() {
    let mut world = EntityWorld::new();
    let position = world.field(Pose::position);
    world.set_spatial(position, 64.0);
    let mut out = Vec::new();
    world.spawn_batch(
        OwnerId(1),
        (0..1000).map(|i| {
            (pose(
                (i % 10) as f32 * 64.0 + 1.0,
                (i / 100) as f32 * 64.0 + 1.0,
            ),)
        }),
        Some(&mut out),
    );
    for (i, &e) in out.iter().enumerate() {
        assert_eq!(
            world.cell_of_entity(e),
            Some(Cell::new((i % 10) as i32, (i / 100) as i32))
        );
        assert_eq!(
            world.get::<Pose>(e).unwrap().position.x,
            (i % 10) as f32 * 64.0 + 1.0
        );
    }
    assert_eq!(world.memory().cells, 100);
}

#[test]
fn changed_query_filters_unmodified_chunks() {
    let mut world = EntityWorld::new();
    let mut all = Vec::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..10_000).map(|i| (pose(i as f32, 0.0),)),
        Some(&mut all),
    );
    let mut changed = world.query().changed::<Pose>().build();
    let mut rows = 0;
    changed.for_each_chunk_ref(&world, |chunk| rows += chunk.len());
    assert_eq!(rows, 10_000, "everything is new the first time");
    rows = 0;
    changed.for_each_chunk_ref(&world, |chunk| rows += chunk.len());
    assert_eq!(rows, 0);
    world.set(all[5], pose(-1.0, 0.0));
    changed.for_each_chunk_ref(&world, |chunk| rows += chunk.len());
    let capacity = world
        .archetypes()
        .iter()
        .find(|a| a.tables().len() == 1)
        .unwrap()
        .capacity();
    assert_eq!(rows, capacity, "one chunk changed");
}

#[test]
fn write_marks_only_target_field_and_component() {
    let mut world = EntityWorld::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..100).map(|i| (pose(i as f32, 0.0),)),
        None,
    );
    let position = world.field(Pose::position);
    let rotation = world.field(Pose::rotation);
    let pose_id = world.registry().id_of::<Pose>().unwrap();
    let ticks = |world: &EntityWorld| {
        let mut out = None;
        world
            .read_query(&[pose_id], &[])
            .for_each_chunk_ref(world, |chunk| {
                out = Some((
                    chunk.changed_tick(pose_id).unwrap(),
                    chunk.field_changed_tick(position).unwrap(),
                    chunk.field_changed_tick(rotation).unwrap(),
                ));
            });
        out.unwrap()
    };
    let (spawned, p0, r0) = ticks(&world);
    assert_eq!((p0, r0), (spawned, spawned), "a spawn marks every field");
    let mut moving = world.query().write::<Pose>().build();
    moving.for_each_chunk(&mut world, |chunk| {
        for p in chunk.write(position) {
            p.x += 1.0;
        }
    });
    let (component, p1, r1) = ticks(&world);
    assert!(p1 > p0, "the written field moved");
    assert_eq!(component, p1, "and so did its component");
    assert_eq!(r1, r0, "the field nobody wrote did not");
}

#[test]
fn write_in_reused_chunk_marks_field() {
    let mut world = EntityWorld::new();
    let mut old = Vec::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..100).map(|_| (Life { remaining: 1.0 },)),
        Some(&mut old),
    );
    for entity in old {
        world.despawn(entity);
    }
    let entity = world.spawn((pose(0.0, 0.0),));
    let scale = world.field(Pose::scale);
    let pose_id = world.registry().id_of::<Pose>().unwrap();
    let tick = |world: &EntityWorld| {
        let mut out = None;
        world
            .read_query(&[pose_id], &[])
            .for_each_chunk_ref(world, |chunk| out = chunk.field_changed_tick(scale));
        out.unwrap()
    };
    let spawned = tick(&world);
    world.set(entity, pose(1.0, 0.0));
    assert!(tick(&world) > spawned, "{} after {spawned}", tick(&world));
}

#[test]
fn parallel_iteration_visits_every_row_once() {
    let mut world = EntityWorld::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..100_000).map(|i| (pose(0.0, 0.0), motion(i as f32))),
        None,
    );
    let position = world.field(Pose::position);
    let linear = world.field(Motion::linear);
    let mut q = world.query().write::<Pose>().read::<Motion>().build();
    q.par_for_each_chunk(&mut world, |chunk| {
        let p = chunk.write(position);
        let v = chunk.read(linear);
        for i in 0..chunk.len() {
            p[i] += v[i];
        }
    });
    assert_eq!(q.rows_visited(), 100_000);
    let mut sum = 0.0f64;
    let mut r = world.query().read::<Pose>().build();
    r.for_each_chunk_ref(&world, |chunk| {
        sum += chunk.read(position).iter().map(|p| p.x as f64).sum::<f64>()
    });
    assert_eq!(sum, (0..100_000).map(|i| i as f64).sum::<f64>());
}

#[test]
#[should_panic(expected = "doesn't write")]
fn writing_undeclared_component_panics() {
    let mut world = EntityWorld::new();
    world.spawn((pose(0.0, 0.0),));
    let position = world.field(Pose::position);
    let mut q = world.query().read::<Pose>().build();
    q.for_each_chunk(&mut world, |chunk| {
        chunk.write(position);
    });
}

#[test]
#[should_panic(expected = "borrowed twice")]
fn borrowing_column_twice_mutably_panics() {
    let mut world = EntityWorld::new();
    world.spawn((pose(0.0, 0.0),));
    let position = world.field(Pose::position);
    let mut q = world.query().write::<Pose>().build();
    q.for_each_chunk(&mut world, |chunk| {
        let _a = chunk.write(position);
        let _b = chunk.write(position);
    });
}

#[test]
fn command_buffers_apply_in_order() {
    let mut world = EntityWorld::new();
    let a = world.spawn((Life { remaining: 1.0 },));
    let mut commands = CommandBuffer::new();
    commands.insert(a, Dead);
    commands.spawn((Life { remaining: 2.0 },));
    commands.despawn(a);
    commands.spawn_owned(OwnerId(3), (Life { remaining: 3.0 }, Dead));
    assert_eq!(world.len(), 1);
    world.apply(&mut commands);
    assert!(commands.is_empty());
    assert!(!world.contains(a));
    assert_eq!(world.len(), 2);
    assert_eq!(world.owner_len(OwnerId(3)), 1);
}

#[test]
fn parallel_system_with_commands_is_deterministic() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..50_000).map(|i| {
                    (Life {
                        remaining: (i % 7) as f32,
                    },)
                }),
                None,
            );
            let remaining = world.field(Life::remaining);
            let q = world.query().write::<Life>().build();
            let mut schedule = Schedule::new();
            schedule.add("lifetime", Phase(0), vec![q], move |ctx| {
                let dt = ctx.dt;
                ctx.par_for_each_chunk(0, |chunk, commands| {
                    let life = chunk.write(remaining);
                    for (i, r) in life.iter_mut().enumerate() {
                        *r -= dt;
                        if *r <= 0.0 {
                            commands.despawn(chunk.entities()[i]);
                            commands.spawn((Life { remaining: 10.0 }, Dead));
                        }
                    }
                });
            });
            schedule.run_phase(&mut world, Phase(0), 1.0);
            world
                .iter_entities()
                .map(|e| (e, world.get::<Life>(e).unwrap().remaining.to_bits()))
                .collect::<Vec<_>>()
        })
    };
    let one = run(1);
    assert_eq!(one.len(), 50_000);
    assert_eq!(one, run(8));
    assert_eq!(one, run(3));
}

#[test]
fn schedule_runs_non_conflicting_systems_together() {
    component! { struct A { v: f32 } }
    component! { struct B { v: f32 } }
    component! { struct C { v: f32 } }
    component! { struct D { v: f32 } }
    component! { struct E { v: f32 } }
    let mut world = EntityWorld::new();
    world.spawn((
        A { v: 1.0 },
        B { v: 2.0 },
        C { v: 3.0 },
        D { v: 4.0 },
        E { v: 5.0 },
    ));
    let ab = world.query().write::<A>().write::<B>().build();
    let cd = world.query().write::<C>().write::<D>().build();
    let ce = world.query().write::<C>().write::<E>().build();
    let mut schedule = Schedule::new();
    let fa = world.field(A::v);
    let fb = world.field(B::v);
    schedule.add("ab", Phase(1), vec![ab], move |ctx| {
        ctx.for_each_chunk(0, |chunk, _| {
            let a = chunk.write(fa);
            let b = chunk.write(fb);
            for i in 0..chunk.len() {
                std::mem::swap(&mut a[i], &mut b[i]);
            }
        })
    });
    schedule.add("cd", Phase(1), vec![cd], |_| {});
    schedule.add("ce", Phase(1), vec![ce], |_| {});
    schedule.run_phase(&mut world, Phase(1), 0.0);
    let reports = schedule.reports(&world);
    assert_eq!(
        reports.iter().map(|r| r.batch).collect::<Vec<_>>(),
        vec![0, 0, 1]
    );
    assert_eq!(reports[0].rows, 1);
    let conflicts = schedule.conflicts(&world);
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].first, "cd");
    assert_eq!(conflicts[0].second, "ce");
    assert_eq!(conflicts[0].component.as_deref(), Some("C"));
    let e = world.iter_entities().next().unwrap();
    assert_eq!(world.get::<A>(e).unwrap().v, 2.0);
}

#[test]
fn tables_round_trip_through_blobs() {
    let mut world = EntityWorld::new();
    let position = world.field(Pose::position);
    world.set_spatial(position, 64.0);
    world.spawn_batch(
        OwnerId(2),
        (0..5000).map(|i| {
            (
                pose((i % 300) as f32, (i / 300) as f32),
                Life {
                    remaining: i as f32,
                },
            )
        }),
        None,
    );
    let mut q = world.query().read::<Pose>().read::<Life>().build();
    let mut blob = Vec::new();
    let tables = world.save_query(&mut q, &mut blob);
    assert!(tables > 1, "split by cell");

    let mut other = EntityWorld::new();
    let position = other.field(Pose::position);
    other.set_spatial(position, 64.0);
    other.register::<Pose>();
    other.register::<Life>();
    let mut migration = Migration::default();
    assert_eq!(
        other.load_tables(OwnerId(9), &blob, &mut migration),
        Ok(5000)
    );
    assert!(migration.is_empty(), "the same layout migrates nothing");
    assert_eq!(other.owner_len(OwnerId(9)), 5000);
    let mut sum = 0.0f64;
    let remaining = other.field(Life::remaining);
    let mut r = other.query().read::<Life>().read::<Pose>().build();
    r.for_each_chunk_ref(&other, |chunk| {
        let cell = chunk.cell();
        for (l, p) in chunk.read(remaining).iter().zip(chunk.read(position)) {
            sum += *l as f64;
            assert_eq!(Cell::of(*p, 64.0), cell);
        }
    });
    assert_eq!(sum, (0..5000).map(|i| i as f64).sum::<f64>());

    let mut stranger = EntityWorld::new();
    let pose = stranger
        .register_dynamic(
            "Pose",
            &[
                ("Health".into(), FieldKind::I32, vec![]),
                ("Position".into(), FieldKind::Vec3, vec![]),
                ("Scale".into(), FieldKind::I32, vec![]),
            ],
        )
        .unwrap();
    stranger.register::<Life>();
    let mut migration = Migration::default();
    assert_eq!(
        stranger.load_tables(OwnerId(1), &blob, &mut migration),
        Ok(5000)
    );
    assert_eq!(
        migration.reset,
        vec![(
            "Pose.Health".to_owned(),
            "the field is new in this build".to_owned()
        )]
    );
    assert_eq!(
        migration.dropped,
        vec![(
            "Pose.Rotation".to_owned(),
            "the field is not in this build".to_owned()
        )]
    );
    let entity = stranger.iter_entities().next().unwrap();
    let mut bytes = [0u8; 4];
    assert!(stranger.read_field_raw(entity, pose, 2, &mut bytes));
    assert_eq!(
        i32::from_le_bytes(bytes),
        1,
        "Scale 1.0 became the integer 1"
    );

    let mut without_life = EntityWorld::new();
    without_life.register::<Pose>();
    let mut migration = Migration::default();
    assert_eq!(
        without_life.load_tables(OwnerId(1), &blob, &mut migration),
        Ok(5000)
    );
    assert_eq!(migration.dropped.len(), 1);
    assert_eq!(migration.dropped[0].0, "Life");
}

#[test]
fn blob_load_ignores_component_registration_order() {
    let mut world = EntityWorld::new();
    let mode = world
        .register_dynamic(
            "Mode",
            &[(
                "state".into(),
                FieldKind::Enum,
                vec!["Idle".into(), "Run".into()],
            )],
        )
        .unwrap();
    world.register::<Life>();
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&1u32.to_le_bytes());
    let life = world.registry().by_name("Life").unwrap();
    world.spawn_dynamic(
        OwnerId::NONE,
        &[(mode, &bytes[..]), (life, &7.0f32.to_le_bytes()[..])],
    );
    let table = world.tables().find(|t| t.len == 1).expect("the table").id;
    let mut blob = Vec::new();
    world.save_table(table, &mut blob);

    let mut other = EntityWorld::new();
    other.register::<Life>();
    let mode = other
        .register_dynamic(
            "Mode",
            &[(
                "state".into(),
                FieldKind::Enum,
                vec!["Walk".into(), "Run".into(), "Idle".into()],
            )],
        )
        .unwrap();
    let mut migration = Migration::default();
    assert_eq!(other.load_tables(OwnerId(1), &blob, &mut migration), Ok(1));
    assert!(migration.is_empty(), "{migration:?}");
    let entity = other.iter_entities().next().unwrap();
    assert_eq!(other.get::<Life>(entity), Some(Life { remaining: 7.0 }));
    let mut state = [0u8; 4];
    assert!(other.read_field_raw(entity, mode, 0, &mut state));
    assert_eq!(u32::from_le_bytes(state), 1, "Run is still Run");
}

#[test]
fn dynamic_components_are_written_from_packed_bytes() {
    let mut world = EntityWorld::new();
    let boid = world
        .register_dynamic(
            "Boid",
            &[
                ("speed".into(), FieldKind::F32, vec![]),
                ("flock".into(), FieldKind::U32, vec![]),
                ("heading".into(), FieldKind::Vec3, vec![]),
            ],
        )
        .unwrap();
    let info = world.registry().info(boid).clone();
    assert_eq!(info.size, 20);
    let mut bytes = vec![0u8; info.size];
    bytes[0..4].copy_from_slice(&6.0f32.to_le_bytes());
    bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
    bytes[8..12].copy_from_slice(&1.0f32.to_le_bytes());
    let e = world.spawn_dynamic(OwnerId::NONE, &[(boid, &bytes)]);
    let speed = world.registry().field_by_index::<f32>(boid, 0).unwrap();
    let mut q = world.query().write_id(boid).build();
    q.for_each_chunk(&mut world, |chunk| {
        assert_eq!(chunk.read(speed), &[6.0]);
    });
    let mut out = [0u8; 12];
    assert!(world.read_field_raw(e, boid, 2, &mut out));
    assert_eq!(f32::from_le_bytes(out[0..4].try_into().unwrap()), 1.0);
    assert!(world.registry().field_by_index::<Vec3>(boid, 0).is_err());
    assert!(matches!(
        world.register_dynamic(
            "Bad",
            &[(
                "m".into(),
                FieldKind::Raw {
                    size: 64,
                    align: 16
                },
                vec![]
            )]
        ),
        Err(SchemaError::NotForScripts { .. })
    ));
}

#[test]
fn events_arrive_after_phase_in_order() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Hit {
        entity: Entity,
        at: f32,
    }
    let mut world = EntityWorld::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..3000).map(|i| {
            (Life {
                remaining: i as f32,
            },)
        }),
        None,
    );
    let hits = world.event_stream::<Hit>("ProjectileHit");
    let remaining = world.field(Life::remaining);
    let q = world.query().read::<Life>().build();
    let mut schedule = Schedule::new();
    schedule.add("hits", Phase(0), vec![q], move |ctx| {
        ctx.par_for_each_chunk(0, |chunk, commands| {
            for (i, r) in chunk.read(remaining).iter().enumerate() {
                if (*r as u32).is_multiple_of(1000) {
                    commands.send(
                        hits,
                        Hit {
                            entity: chunk.entities()[i],
                            at: *r,
                        },
                    );
                }
            }
        })
    });
    schedule.run_phase(&mut world, Phase(0), 0.0);
    let got: Vec<f32> = world.events(hits).iter().map(|h| h.at).collect();
    assert_eq!(got, vec![0.0, 1000.0, 2000.0]);
    world.clear_events();
    assert!(world.events(hits).is_empty());
}

#[test]
fn memory_report_counts_components() {
    let mut world = EntityWorld::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..1000).map(|_| {
            (Tagged {
                value: 1,
                other: Entity::NULL,
            },)
        }),
        None,
    );
    let report = world.memory();
    assert_eq!(report.entities, 1000);
    assert_eq!(report.per_component, vec![("Tagged".to_owned(), 12 * 1000)]);
    assert!(report.chunks >= 1);
}

#[test]
fn changed_query_detects_spawns_and_despawns() {
    let mut world = EntityWorld::new();
    let mut all = Vec::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..10_000).map(|i| (pose(i as f32, 0.0),)),
        Some(&mut all),
    );
    let mut changed = world.query().changed::<Pose>().build();
    let mut rows = 0;
    changed.for_each_chunk_ref(&world, |chunk| rows += chunk.len());
    assert_eq!(rows, 10_000);
    let spawned = world.spawn((pose(-5.0, 0.0),));
    rows = 0;
    changed.for_each_chunk_ref(&world, |chunk| rows += chunk.len());
    assert!(rows > 0, "a spawn after the run is seen");
    rows = 0;
    changed.for_each_chunk_ref(&world, |chunk| rows += chunk.len());
    assert_eq!(rows, 0);
    world.despawn(all[0]);
    let mut seen = Vec::new();
    changed.for_each_chunk_ref(&world, |chunk| seen.extend_from_slice(chunk.entities()));
    assert!(
        seen.contains(&spawned),
        "the row moved into the hole is seen"
    );
}

#[test]
fn invalid_blobs_preserve_storage() {
    let mut world = EntityWorld::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..3).map(|i| {
            (Life {
                remaining: i as f32,
            },)
        }),
        None,
    );
    let table = world.tables().find(|t| t.len == 3).expect("the table").id;
    let mut blob = Vec::new();
    world.save_table(table, &mut blob);
    let record = 2 + "Life".len() + 8 + 2 + (2 + "remaining".len() + 1 + 2 + 2 + 2);
    let header = 8;
    let mut twice = Vec::new();
    twice.extend_from_slice(&blob[..6]);
    twice.extend_from_slice(&2u16.to_le_bytes());
    twice.extend_from_slice(&blob[header..header + record]);
    twice.extend_from_slice(&blob[header..header + record]);
    twice.extend_from_slice(&blob[header + record..]);
    twice.extend_from_slice(&blob[header + record + 4..]);
    let mut other = EntityWorld::new();
    other.register::<Life>();
    assert!(matches!(
        other.load_tables(OwnerId(1), &twice, &mut Migration::default()),
        Err(BlobError::SchemaMismatch(_))
    ));
    assert!(other.is_empty());

    let mut world = EntityWorld::new();
    world.spawn((Flag { on: true },));
    let table = world.tables().find(|t| t.len == 1).expect("the table").id;
    let mut blob = Vec::new();
    world.save_table(table, &mut blob);
    *blob.last_mut().unwrap() = 7;
    let mut other = EntityWorld::new();
    let flag = other.register::<Flag>();
    assert_eq!(
        other.load_tables(OwnerId(1), &blob, &mut Migration::default()),
        Ok(1)
    );
    let entity = other.iter_entities().next().unwrap();
    let mut byte = [0u8];
    assert!(other.read_field_raw(entity, flag, 0, &mut byte));
    assert_eq!(byte, [1]);
    let spawned = other.spawn_dynamic(OwnerId(1), &[(flag, &[9u8][..])]);
    assert!(other.read_field_raw(spawned, flag, 0, &mut byte));
    assert_eq!(byte, [1]);
    assert_eq!(other.get::<Flag>(spawned), Some(Flag { on: true }));
}

#[test]
fn world_round_trips_with_handles() {
    let mut world = EntityWorld::new();
    world.register::<Life>();
    let owner = OwnerId(3);
    let kept: Vec<Entity> = (0..10)
        .map(|index| {
            world.spawn_owned(
                owner,
                (Life {
                    remaining: index as f32,
                },),
            )
        })
        .collect();
    let gone = [kept[2], kept[7]];
    for entity in gone {
        assert!(world.despawn(entity));
    }
    let other = world.spawn_owned(OwnerId(5), (Life { remaining: 99.0 },));
    let bytes = world.save_world();

    let mut restored = EntityWorld::new();
    restored.register::<Life>();
    let (loaded, migration) = restored.load_world(&bytes).unwrap();
    assert_eq!(loaded, 9);
    assert!(migration.is_empty());
    for (index, entity) in kept.iter().enumerate() {
        if gone.contains(entity) && *entity != other {
            assert!(
                restored.get::<Life>(*entity).is_none(),
                "{entity:?} stays despawned"
            );
            continue;
        }
        let life = restored
            .get::<Life>(*entity)
            .expect("kept under its handle");
        assert_eq!(life.remaining, index as f32);
        assert_eq!(restored.owner_of(*entity), Some(owner));
    }
    assert_eq!(restored.get::<Life>(other).unwrap().remaining, 99.0);
    assert_eq!(restored.owner_of(other), Some(OwnerId(5)));
    let next_before = world.spawn_owned(owner, (Life { remaining: 0.0 },));
    let next_after = restored.spawn_owned(owner, (Life { remaining: 0.0 },));
    assert_eq!(next_before, next_after);
}
