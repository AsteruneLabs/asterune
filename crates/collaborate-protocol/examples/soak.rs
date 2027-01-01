#[path = "../tests/common/harness.rs"]
mod harness;

use std::time::{Duration, Instant};

use harness::{Faults, Sim};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut minutes = 1.0f64;
    let mut first = 1_000u64;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--minutes" => minutes = args.next().and_then(|v| v.parse().ok()).unwrap_or(minutes),
            "--seed" => first = args.next().and_then(|v| v.parse().ok()).unwrap_or(first),
            _ => {}
        }
    }
    let end = Instant::now() + Duration::from_secs_f64(minutes * 60.0);
    let mut seed = first;
    let mut runs = 0u64;
    while Instant::now() < end {
        let clients = 2 + (seed % 5) as usize;
        let mut sim = Sim::new(seed, clients, Faults::ROUGH);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sim.run(500);
            sim.settle();
            sim.check();
        }));
        if outcome.is_err() {
            eprintln!("seed {seed} ({clients} clients) failed");
            std::process::exit(1);
        }
        runs += 1;
        if runs.is_multiple_of(50) {
            println!("{runs} runs, through seed {seed}: {:?}", sim.stats);
        }
        seed += 1;
    }
    println!("{runs} runs passed (seeds {first}..{seed})");
}
