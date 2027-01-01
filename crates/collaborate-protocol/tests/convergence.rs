mod common;

use common::harness::{Faults, Sim};

fn run(seed: u64, clients: usize, steps: u64, faults: Faults) {
    let mut sim = Sim::new(seed, clients, faults);
    sim.run(steps);
    sim.settle();
    sim.check();
}

fn run_seeds(seeds: std::ops::Range<u64>, clients: usize, steps: u64, faults: Faults) {
    let all: Vec<u64> = seeds.collect();
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .min(8)
        .min(all.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&seed) = all.get(idx) else { break };
                    run(seed, clients, steps, faults);
                }
            });
        }
    });
}

#[test]
fn converges_without_faults() {
    run_seeds(0..10, 3, 200, Faults::NONE);
}

#[test]
fn converges_under_faults() {
    run_seeds(0..40, 4, 300, Faults::ROUGH);
}

#[test]
fn converges_after_long_partitions() {
    let faults = Faults {
        partition: 8,
        ..Faults::NONE
    };
    run_seeds(100..115, 3, 400, faults);
}

#[test]
fn converges_with_frequent_restarts() {
    let faults = Faults {
        restart: 5,
        delay: 20,
        ..Faults::NONE
    };
    run_seeds(200..215, 3, 300, faults);
}
