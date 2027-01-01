use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

use asterune_game_core::instance::terrain::generate::GenerateOptions;
use asterune_game_core::terrain::generate::generate;
use asterune_game_core::world::World;
use glam::Vec3;

struct Counted;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn added(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(live, Relaxed);
}

unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            added(layout.size());
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            added(layout.size());
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next = unsafe { System.realloc(ptr, layout, size) };
        if !next.is_null() {
            LIVE.fetch_sub(layout.size(), Relaxed);
            added(size);
        }
        next
    }
}

#[global_allocator]
static ALLOCATOR: Counted = Counted;

fn report(label: &str, started: Instant) {
    let live = LIVE.load(Relaxed);
    let peak = PEAK.swap(live, Relaxed);
    let rss = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = rss
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .unwrap_or("");
    println!(
        "{label}: {:.2} ms, live {:.2} MiB, peak {:.2} MiB; {rss}",
        started.elapsed().as_secs_f64() * 1000.0,
        live as f64 / 1048576.0,
        peak as f64 / 1048576.0
    );
}

fn main() {
    rayon::ThreadPoolBuilder::new().build_global().unwrap();
    let width = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(4096.0);
    let mut world = World::new();
    report("empty world", Instant::now());
    for cycle in 0..3 {
        let started = Instant::now();
        generate(
            &mut world.terrain_mut().unwrap().field,
            &GenerateOptions {
                min: Vec3::new(-width * 0.5, -64.0, -width * 0.5),
                max: Vec3::new(width * 0.5, 256.0, width * 0.5),
                ..GenerateOptions::default()
            },
        );
        report(&format!("{cycle} generated"), started);
        let started = Instant::now();
        world.step(1.0 / 60.0);
        report(&format!("{cycle} first physics step"), started);
        let started = Instant::now();
        for _ in 0..600 {
            world.step(1.0 / 60.0);
        }
        report(&format!("{cycle} 600 idle steps"), started);
        let started = Instant::now();
        world.terrain_mut().unwrap().field.clear();
        world.step(1.0 / 60.0);
        report(&format!("{cycle} cleared"), started);
    }
    drop(world);
    report("world dropped", Instant::now());
}
