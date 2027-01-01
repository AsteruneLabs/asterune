use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use asterune_game_core::World;
use asterune_game_core::input_actions::InputAssets;
use asterune_game_core::instance::object::{
    BuiltinComponent, CameraCollision, CameraNoise, CameraRig, Confiner, Curve, Dolly, Follow,
    GroupComposer, ImpulseListener, ImpulseSource, Orbit, PanTilt, StateDrivenRig, TargetGroup,
};
use asterune_game_core::world_api::{Object, WorldEdit};
use glam::Vec3;

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

fn counting() -> bool {
    COUNTING.try_with(Cell::get).unwrap_or(false)
}

// SAFETY: forwards to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if counting() {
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
        if counting() {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the caller's pointer and layout.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const INPUT: &str = include_str!("../../../engine/packages/asterune/character/input.json");

fn scene(collide: bool, dolly: bool) -> (World, u64) {
    let mut world = World::new();
    world.set_input_assets(
        InputAssets::from_json(INPUT, Some("@asterune/character"), "input.json").unwrap(),
    );
    let body = world.add_body("Walker", Vec3::ZERO, false).unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.read().world_root();
    scene
        .spawn(
            Object::block()
                .size(Vec3::new(100.0, 1.0, 100.0))
                .anchored()
                .at(Vec3::new(0.0, -0.5, 0.0)),
            root,
        )
        .unwrap();
    scene
        .spawn(
            Object::block()
                .size(Vec3::new(20.0, 10.0, 1.0))
                .anchored()
                .at(Vec3::new(0.0, 5.0, 6.0)),
            root,
        )
        .unwrap();
    let mut rig = Object::empty()
        .named("CharacterCamera")
        .with(BuiltinComponent::CameraRig(CameraRig::default()))
        .with(BuiltinComponent::Orbit(Orbit {
            target: Some(body),
            distance: 12.5,
            max_distance: 112.0,
            height: 0.56,
            zoom_action: "@asterune/character:Zoom".into(),
            first_person_below: 1.26,
            ..Default::default()
        }))
        .with(BuiltinComponent::PanTilt(PanTilt {
            action: "@asterune/character:Look".into(),
            sensitivity: 0.4,
            ..Default::default()
        }));
    if collide {
        rig = rig.with(BuiltinComponent::CameraCollision(CameraCollision::default()));
    }
    scene.spawn(rig, root).unwrap();
    if dolly {
        let rail = Curve::through([-10.0, 0.0, 10.0].map(|x| Vec3::new(x, 3.0, -8.0)));
        let path = scene
            .spawn(
                Object::empty()
                    .named("Rail")
                    .with(BuiltinComponent::Curve(rail)),
                root,
            )
            .unwrap();
        scene
            .spawn(
                Object::empty()
                    .named("Dolly")
                    .with(BuiltinComponent::CameraRig(CameraRig {
                        priority: 1,
                        update_always: true,
                        ..Default::default()
                    }))
                    .with(BuiltinComponent::Dolly(Dolly {
                        path: Some(path.id()),
                        track: Some(body),
                        ..Default::default()
                    })),
                root,
            )
            .unwrap();
    }
    (world, body)
}

#[test]
fn steady_camera_brain_frame_allocates_nothing() {
    let (mut world, _) = scene(true, true);
    for _ in 0..30 {
        world.step_camera_brain(1.0 / 60.0, None);
    }
    let camera = world.current_camera().unwrap();
    assert!(world.live_camera_rig().is_some());
    ALLOCATIONS.store(0, Ordering::Relaxed);
    COUNTING.set(true);
    for _ in 0..600 {
        world.step_camera_brain(1.0 / 60.0, None);
    }
    COUNTING.set(false);
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    assert_eq!(allocations, 0, "{allocations} allocations in 600 frames");
    let eye = world
        .instances()
        .component::<asterune_game_core::instance::CameraComponent>(camera)
        .unwrap()
        .position;
    assert!(eye.z < 6.0, "clear of the wall: {eye}");
}

#[test]
fn steady_frame_with_extensions_allocates_nothing() {
    let (mut world, body) = scene(true, false);
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.read().world_root();
    for x in [-4.0, 4.0] {
        let member = scene
            .spawn(Object::empty().at(Vec3::new(x, 1.0, 0.0)), root)
            .unwrap();
        scene
            .instance_mut(member)
            .unwrap()
            .add_tag("Squad".into())
            .unwrap();
    }
    let group = scene
        .spawn(
            Object::empty().with(BuiltinComponent::TargetGroup(TargetGroup {
                tag: "Squad".into(),
                ..Default::default()
            })),
            root,
        )
        .unwrap();
    let bounds = scene
        .spawn(
            Object::block()
                .size(Vec3::splat(60.0))
                .anchored()
                .at(Vec3::new(0.0, 30.0, 0.0)),
            root,
        )
        .unwrap();
    scene
        .spawn(
            Object::empty()
                .named("Overview")
                .with(BuiltinComponent::CameraRig(CameraRig {
                    update_always: true,
                    ..Default::default()
                }))
                .with(BuiltinComponent::Follow(Follow {
                    target: Some(group.id()),
                    offset: Vec3::new(0.0, 6.0, 12.0),
                    ..Default::default()
                }))
                .with(BuiltinComponent::GroupComposer(GroupComposer {
                    target: Some(group.id()),
                    ..Default::default()
                })),
            root,
        )
        .unwrap();
    let source = scene
        .spawn(
            Object::empty()
                .at(Vec3::new(3.0, 0.0, 3.0))
                .with(BuiltinComponent::ImpulseSource(ImpulseSource {
                    propagation_speed: 30.0,
                    ..Default::default()
                })),
            root,
        )
        .unwrap();
    let states = scene
        .spawn(
            Object::empty()
                .named("States")
                .with(BuiltinComponent::CameraRig(CameraRig {
                    priority: 50,
                    ..Default::default()
                }))
                .with(BuiltinComponent::StateDrivenRig(StateDrivenRig {
                    target: Some(body),
                    ..Default::default()
                }))
                .with(BuiltinComponent::Confiner(Confiner {
                    bounds: Some(bounds.id()),
                    ..Default::default()
                }))
                .with(BuiltinComponent::CameraNoise(CameraNoise::default()))
                .with(BuiltinComponent::ImpulseListener(ImpulseListener::default())),
            root,
        )
        .unwrap();
    for (name, distance) in [("Walk", 8.0), ("Fall", 14.0), ("Default", 10.0)] {
        scene
            .spawn(
                Object::empty()
                    .named(name)
                    .with(BuiltinComponent::CameraRig(CameraRig::default()))
                    .with(BuiltinComponent::Orbit(Orbit {
                        target: Some(body),
                        distance,
                        ..Default::default()
                    })),
                states,
            )
            .unwrap();
    }
    for _ in 0..30 {
        world.step_camera_brain(1.0 / 60.0, None);
    }
    assert_eq!(world.live_camera_rig(), Some(states.id()));
    assert!(world.generate_impulse(source.id(), 1.0));
    ALLOCATIONS.store(0, Ordering::Relaxed);
    COUNTING.set(true);
    for frame in 0..600 {
        if frame % 100 == 0 {
            world.generate_impulse(source.id(), 1.0);
        }
        world.step_camera_brain(1.0 / 60.0, None);
    }
    COUNTING.set(false);
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    assert_eq!(allocations, 0, "{allocations} allocations in 600 frames");
}

#[test]
#[ignore = "a measurement"]
fn camera_brain_frame_cost() {
    for (name, collide) in [("orbit", false), ("orbit + collision", true)] {
        let (mut world, _) = scene(collide, false);
        for _ in 0..100 {
            world.step_camera_brain(1.0 / 60.0, None);
        }
        let frames: u32 = std::env::var("CAMERA_BENCH_FRAMES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(200_000);
        let started = std::time::Instant::now();
        for _ in 0..frames {
            world.step_camera_brain(1.0 / 60.0, None);
        }
        let ns = started.elapsed().as_secs_f64() / f64::from(frames) * 1e9;
        println!("camera brain, {name}, one frame: {ns:.1} ns");
    }
}
