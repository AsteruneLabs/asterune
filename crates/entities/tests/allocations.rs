use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{EntityWorld, OwnerId, Phase, Schedule, component};

struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the caller's layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: allocated by `alloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the caller's pointer and layout.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

component! { struct Pose { position: Vec3, rotation: Quat, scale: f32 } }
component! { struct Motion { linear: Vec3, angular: Vec3 } }
component! { struct Life { remaining: f32 } }

#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Expired {
    at: Vec3,
}

#[test]
fn steady_frame_allocates_nothing() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        let mut world = EntityWorld::new();
        let position = world.field(Pose::position);
        world.set_spatial(position, 64.0);
        let rotation = world.field(Pose::rotation);
        let linear = world.field(Motion::linear);
        let remaining = world.field(Life::remaining);
        let expired = world.event_stream::<Expired>("Expired");
        let spawn = |i: u32| {
            let x = (i % 1000) as f32;
            (
                Pose {
                    position: Vec3::new(x, 0.0, (i / 1000) as f32),
                    rotation: Quat::IDENTITY,
                    scale: 1.0,
                },
                Motion {
                    linear: Vec3::new(30.0, 0.0, 0.0),
                    angular: Vec3::ZERO,
                },
                Life {
                    remaining: (i % 50) as f32 / 10.0,
                },
            )
        };
        world.spawn_batch(OwnerId(1), (0..100_000).map(spawn), None);
        let mut schedule = Schedule::new();
        let motion = world.query().write::<Pose>().read::<Motion>().build();
        schedule.add("motion", Phase(0), vec![motion], move |ctx| {
            let dt = ctx.dt;
            ctx.par_for_each_chunk(0, |chunk, _| {
                let p = chunk.write(position);
                let r = chunk.write(rotation);
                let v = chunk.read(linear);
                for i in 0..chunk.len() {
                    p[i] += v[i] * dt;
                    r[i] = r[i].normalize();
                }
            });
        });
        let life = world.query().write::<Life>().read::<Pose>().build();
        schedule.add("lifetime", Phase(0), vec![life], move |ctx| {
            let dt = ctx.dt;
            ctx.par_for_each_chunk(0, |chunk, commands| {
                let l = chunk.write(remaining);
                let p = chunk.read(position);
                for i in 0..chunk.len() {
                    l[i] -= dt;
                    if l[i] <= 0.0 {
                        commands.despawn(chunk.entities()[i]);
                        commands.send(expired, Expired { at: p[i] });
                        commands.spawn_owned(OwnerId(1), spawn(i as u32));
                    }
                }
            });
        });
        let frame = |world: &mut EntityWorld, schedule: &mut Schedule| {
            schedule.run_phase(world, Phase(0), 1.0 / 30.0);
            world.clear_events();
        };
        for _ in 0..900 {
            frame(&mut world, &mut schedule);
        }
        assert_eq!(world.len(), 100_000);
        ALLOCATIONS.store(0, Ordering::Relaxed);
        COUNTING.store(true, Ordering::Relaxed);
        for _ in 0..60 {
            frame(&mut world, &mut schedule);
        }
        COUNTING.store(false, Ordering::Relaxed);
        let allocations = ALLOCATIONS.load(Ordering::Relaxed);
        assert_eq!(
            allocations, 0,
            "{allocations} allocations in 60 steady frames"
        );
    });
}
