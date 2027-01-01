use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

use asterune_game_core::WorldRef;
use asterune_game_core::entities::script::script_work_running;
use asterune_game_core::schedule::{Frame, Role, run_frame};
use asterune_game_core::scripting::HeadlessHost;
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::world::{SimulationAuthority, World};
use asterune_luau_vm::native::tiering;

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static COUNTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

// SAFETY: forwards to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) && script_work_running() && !tiering() {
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
        if COUNTING.load(Ordering::Relaxed) && script_work_running() && !tiering() {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the caller's pointer and layout.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn frames(host: &ScriptHost, n: usize) {
    for _ in 0..n {
        let dt = 1.0 / 60.0;
        let mut frame =
            Frame::new(dt, Role::Solo).with_world_step(dt, SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(host), &mut frame);
    }
}

const STEER: &str = r#"
local function steer(dt, chunk)
    local pos, vel = chunk[Entity.Transform].Position, chunk[Entity.Velocity].Linear
    for i = 1, chunk.count do
        vel[i] = (vector.create(0, 50, 0) - pos[i]) * 0.01
    end
end
"#;

#[test]
fn steady_frame_of_astra_entity_systems_allocates_nothing() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world, "Allocations").unwrap();
    let parallel = format!(
        "{STEER}\nEntities.system(\"Drift\", {{ parallel = true }})\
         :query(Entity.Transform, Entity.Velocity):writes(Entity.Velocity):eachChunk(steer)"
    );
    host.run(
        &format!(
            r#"
            Entities.spawn(50000, {{
                [Entity.Transform] = function(i) return {{ Position = Vector3.new(i % 300, 20, i // 300) }} end,
                [Entity.Velocity] = {{}},
            }}, {{ owner = world }})
            {STEER}
            Entities.system("Steer", {{ owner = world }})
                :query(Entity.Transform, Entity.Velocity)
                :writes(Entity.Velocity)
                :eachChunk(steer)
            for g = 1, 4 do
                local group = Instance.new("ExecutionGroup")
                group.ExecutionMode = Enum.ExecutionMode.Parallel
                group.Parent = world
                local script = Instance.new("Script")
                script.Source = [==[{parallel}]==]
                script.Parent = group
            end
            "#
        ),
        "setup",
    )
    .unwrap();
    frames(&host, 240);
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .map(|l| l.message)
        .filter(|m| m.contains("rror"))
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mut counted = Vec::new();
    while counted.last() != Some(&0) && counted.len() < 5 {
        ALLOCATIONS.store(0, Ordering::Relaxed);
        COUNTING.store(true, Ordering::Relaxed);
        frames(&host, 60);
        COUNTING.store(false, Ordering::Relaxed);
        counted.push(ALLOCATIONS.load(Ordering::Relaxed));
    }
    assert_eq!(
        counted.last(),
        Some(&0),
        "allocations in each 60 frames: {counted:?}"
    );
}
