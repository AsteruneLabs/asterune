use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use asterune_game_core::World;
use asterune_game_core::instance::ClassId;
use asterune_game_core::instance::object::EntitySpawner;
use asterune_game_core::system_phase::SystemPhase;
use asterune_game_core::world_api::Object;
use glam::Vec3;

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

fn frame(world: &mut World) {
    for phase in SystemPhase::ALL {
        world.run_entity_phase(phase, 1.0 / 60.0);
    }
}

#[test]
fn steady_entity_frame_allocates_nothing() {
    let mut world = World::new();
    let root = world.world_root_id();
    world.spawn(
        Object::empty()
            .size(Vec3::new(400.0, 40.0, 400.0))
            .with(EntitySpawner {
                count: 50_000,
                speed: 8.0,
                spin: 2.0,
                lifetime: 1.5,
                gravity_scale: 1.0,
                ..Default::default()
            }),
    );
    let part = world.spawn(asterune_game_core::world_api::Object::block());
    assert!(world.set_instance_parent(part, Some(root)));
    let entities = world.entities_mut();
    let target = entities.attach_target(part);
    let owner = entities.owner_for(part);
    entities.world_mut().spawn_batch(
        owner,
        (0..1000).map(|i| {
            (
                asterune_game_core::entities::Transform::IDENTITY,
                asterune_game_core::entities::AttachedTo {
                    instance: target,
                    offset_position: Vec3::new(i as f32 * 0.01, 1.0, 0.0),
                    offset_rotation: glam::Quat::IDENTITY,
                    offset_scale: 1.0,
                },
            )
        }),
        None,
    );
    let floor = world.spawn(
        asterune_game_core::world_api::Object::block()
            .anchored()
            .size(Vec3::new(400.0, 2.0, 400.0))
            .at(Vec3::new(0.0, -1.0, 0.0)),
    );
    assert!(world.set_instance_parent(floor, Some(root)));
    let gun = world.spawn(asterune_game_core::world_api::Object::block());
    assert!(world.set_instance_parent(gun, Some(root)));
    let entities = world.entities_mut();
    let owner = entities.owner_for(gun);
    entities.world_mut().spawn_batch(
        owner,
        (0..2000).map(|i| {
            (
                asterune_game_core::entities::Transform::at(Vec3::new(
                    (i % 50) as f32 * 4.0 - 100.0,
                    150.0,
                    (i / 50) as f32 * 4.0 - 80.0,
                )),
                asterune_game_core::entities::Velocity::moving(Vec3::new(0.0, 0.0, 0.5)),
                asterune_game_core::entities::Projectile {
                    radius: 0.05,
                    ignore_owner: true,
                },
            )
        }),
        None,
    );
    let shared = world.data_model.get_service(ClassId::Shared).unwrap();
    let model = world.create_instance(ClassId::Object).unwrap();
    assert!(world.set_instance_parent(model, Some(shared)));
    let body = world.spawn(asterune_game_core::world_api::Object::block());
    assert!(world.set_instance_parent(body, Some(model)));
    world.add_player_standing(1, "Player1", Vec3::ZERO);
    let post = world.create_instance(ClassId::Folder).unwrap();
    assert!(world.set_instance_parent(post, Some(root)));
    let entities = world.entities_mut();
    let template = entities.add_template(asterune_game_core::entities::PromotionTemplate {
        model,
        within: 30.0,
        beyond: 40.0,
        limit: 10,
    });
    let owner = entities.owner_for(post);
    entities.world_mut().spawn_batch(
        owner,
        (0..30).map(|i| {
            (
                asterune_game_core::entities::Transform::at(Vec3::new(
                    (i % 6) as f32 * 4.0 - 10.0,
                    1.0,
                    (i / 6) as f32 * 4.0 - 8.0,
                )),
                asterune_game_core::entities::Promotable { template },
            )
        }),
        None,
    );
    for _ in 0..600 {
        frame(&mut world);
    }
    assert_eq!(world.entities().len(), 53_030);
    assert_eq!(world.entities().promoted_count(), 10);
    asterune_game_core::entities::pool().install(|| {
        ALLOCATIONS.store(0, Ordering::Relaxed);
        COUNTING.store(true, Ordering::Relaxed);
        for _ in 0..120 {
            frame(&mut world);
        }
        COUNTING.store(false, Ordering::Relaxed);
    });
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    assert_eq!(world.entities().len(), 53_030);
    assert_eq!(world.entities().promoted_count(), 10);
    assert_eq!(
        allocations, 0,
        "{allocations} allocations in 120 steady frames"
    );
}
