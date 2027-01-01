use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use asterune_game_core::WorldRef;
use asterune_game_core::instance::*;
use asterune_game_core::providers::{Providers, Side};
use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel};
use asterune_game_core::{World, scripting};
use serde_json::json;

struct CountingAllocator;
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);
fn record(bytes: usize) {
    ALLOCATIONS.fetch_add(1, Relaxed);
    BYTES.fetch_add(bytes as u64, Relaxed);
    let live = LIVE.fetch_add(bytes as u64, Relaxed) + bytes as u64;
    PEAK.fetch_max(live, Relaxed);
}
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            record(layout.size());
        }
        pointer
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            record(layout.size());
        }
        pointer
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as u64, Relaxed);
        unsafe { System.dealloc(pointer, layout) };
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next = unsafe { System.realloc(pointer, layout, size) };
        if !next.is_null() {
            LIVE.fetch_sub(layout.size() as u64, Relaxed);
            record(size);
        }
        next
    }
}
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;
struct Solo<'a> {
    scripts: &'a ScriptHost,
    services: &'a mut Providers,
}
impl FrameHost for Solo<'_> {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        Some(self.scripts)
    }
    fn world(&self) -> &WorldRef {
        self.scripts.world_ref()
    }
    fn run(&mut self, system: HostSystem, _: &mut Frame) {
        if system == HostSystem::ServiceRequests {
            self.scripts.deliver_local_remotes();
            self.scripts
                .settle_service_requests(self.services, Side::Authority);
        }
    }
}
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .get(1)
        .expect("runtime_bench SCENE.astra [frames] [warmup]");
    let frames: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(600);
    let warmup: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(240);
    anyhow::ensure!(frames > 0);
    let source = std::fs::read_to_string(path)?;
    let world = WorldRef::new(World::new());
    scripting::install_asterune_packages(&mut world.borrow_mut());
    let scripts = ScriptHost::new(world.clone(), "runtime benchmark")?;
    scripts.allow_local_scripts();
    scripts.set_gui_viewport((1280, 720));
    world
        .borrow_mut()
        .add_player_standing(1, "BenchPlayer", glam::Vec3::new(0.0, 5.0, 0.0));
    scripts.fire_player_added(1);
    scripts.run(&source, path)?;
    let mut services = Providers::in_memory();
    let mut samples = Vec::with_capacity(frames);
    let (mut allocations, mut bytes) = (0, 0);
    for index in 0..warmup + frames {
        if index == warmup {
            allocations = ALLOCATIONS.load(Relaxed);
            bytes = BYTES.load(Relaxed);
            PEAK.store(LIVE.load(Relaxed), Relaxed);
        }
        let mut frame = Frame::new(1.0 / 60.0, Role::Solo).with_world_step(
            1.0 / 60.0,
            asterune_game_core::world::SimulationAuthority::Standalone,
        );
        let start = Instant::now();
        run_frame(
            &mut Solo {
                scripts: &scripts,
                services: &mut services,
            },
            &mut frame,
        );
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        if index >= warmup {
            samples.push(elapsed);
        }
        for log in scripts.drain_logs() {
            anyhow::ensure!(log.level != ScriptLogLevel::Error, "{}", log.message);
        }
    }
    let allocation_count = ALLOCATIONS.load(Relaxed) - allocations;
    let allocated_bytes = BYTES.load(Relaxed) - bytes;
    let live_bytes = LIVE.load(Relaxed);
    let peak_bytes = PEAK.load(Relaxed);
    let mean = samples.iter().sum::<f64>() / frames as f64;
    samples.sort_by(f64::total_cmp);
    let layouts = json!({
        "InstanceNode": size_of::<InstanceNode>(), "InstanceComponent": size_of::<InstanceComponent>(),
        "Object": size_of::<asterune_game_core::instance::object::ObjectComponent>(),
        "GuiObject": size_of::<asterune_game_core::gui::GuiObjectComponent>(),
        "TextProperties": size_of::<asterune_game_core::gui::TextProperties>(),
        "ImageProperties": size_of::<asterune_game_core::gui::ImageProperties>(),
        "SceneProperties": size_of::<asterune_game_core::gui::SceneProperties>(),
        "Lighting": size_of::<LightingRecord>(), "Particle": size_of::<ParticleComponent>(),
        "World": size_of::<WorldRecord>(), "Sound": size_of::<SoundComponent>(),
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "scene": path, "frames": frames, "warmup": warmup, "fixed_dt": 1.0 / 60.0,
            "mean_ms": mean, "median_ms": samples[frames / 2], "p99_ms": samples[(frames - 1) * 99 / 100],
            "allocations_per_frame": allocation_count as f64 / frames as f64,
            "allocated_bytes_per_frame": allocated_bytes as f64 / frames as f64,
            "live_heap_bytes": live_bytes, "peak_heap_bytes": peak_bytes,
            "objects": world.borrow().objects().count(), "instances": world.borrow().instances().len(),
            "layouts": layouts,
            "scope": "Fixed-step CPU simulation, no renderer/audio mixing/network; allocator instrumentation enabled in both builds. Rust heap only, excludes Astra's C allocator and driver allocations."
        }))?
    );
    Ok(())
}
