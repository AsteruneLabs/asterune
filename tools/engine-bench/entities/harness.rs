#![allow(dead_code)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use serde::Serialize;

pub const DEFAULT_THREADS: usize = 8;

const SAMPLE_TARGET: Duration = Duration::from_millis(5);
const WARMUP: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, Serialize)]
pub struct Measurement {
    pub workload: String,
    pub library: String,
    pub entities: usize,
    pub threads: usize,
    pub median_ns: f64,
    pub p99_ns: f64,
    pub min_ns: f64,
    pub mean_ns: f64,
    pub variation: f64,
    pub runs_per_sample: usize,
    pub samples: Vec<f64>,
}

impl Measurement {
    pub fn ns_per_entity(&self) -> f64 {
        self.median_ns / self.entities.max(1) as f64
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Skipped {
    pub workload: String,
    pub library: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub library: String,
    pub machine: String,
    pub threads: usize,
    pub measurements: Vec<Measurement>,
    pub skipped: Vec<Skipped>,
}

pub struct Options {
    pub samples: usize,
    pub filter: Vec<String>,
    pub output: Option<String>,
    pub threads: usize,
    pub rest: Vec<String>,
}

impl Options {
    pub fn from_args() -> Self {
        let mut options = Options {
            samples: 30,
            filter: Vec::new(),
            output: None,
            threads: DEFAULT_THREADS,
            rest: Vec::new(),
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--quick" => options.samples = 8,
                "--samples" => {
                    options.samples = args.next().and_then(|v| v.parse().ok()).unwrap_or(30)
                }
                "--filter" => {
                    options.filter = args
                        .next()
                        .unwrap_or_default()
                        .split(',')
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                }
                "--output" => options.output = args.next(),
                "--threads" => {
                    options.threads = args
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(options.threads)
                }
                "--bench" => {}
                _ => options.rest.push(arg),
            }
        }
        options
    }
}

pub struct Bench {
    library: String,
    options: Options,
    measurements: Vec<Measurement>,
    skipped: Vec<Skipped>,
}

impl Bench {
    pub fn new(library: &str, options: Options) -> Self {
        Bench {
            library: library.to_owned(),
            options,
            measurements: Vec::new(),
            skipped: Vec::new(),
        }
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    pub fn wants(&self, workload: &str) -> bool {
        self.options.filter.is_empty()
            || self
                .options
                .filter
                .iter()
                .any(|f| workload.starts_with(f.as_str()))
    }

    pub fn skip(&mut self, workload: &str, reason: &str) {
        if self.wants(workload) {
            self.skipped.push(Skipped {
                workload: workload.to_owned(),
                library: self.library.clone(),
                reason: reason.to_owned(),
            });
        }
    }

    pub fn iter<S, R>(
        &mut self,
        workload: &str,
        entities: usize,
        threads: usize,
        setup: impl FnOnce() -> S,
        mut routine: impl FnMut(&mut S) -> R,
    ) {
        if !self.wants(workload) {
            return;
        }
        let mut state = setup();
        let started = Instant::now();
        let mut runs = 0usize;
        while started.elapsed() < WARMUP || runs < 3 {
            black_box(routine(&mut state));
            runs += 1;
        }
        let per_run = started.elapsed() / runs as u32;
        let runs_per_sample =
            (SAMPLE_TARGET.as_nanos() / per_run.as_nanos().max(1)).clamp(1, 1_000_000) as usize;
        let mut samples = Vec::with_capacity(self.options.samples);
        for _ in 0..self.options.samples {
            let start = Instant::now();
            for _ in 0..runs_per_sample {
                black_box(routine(&mut state));
            }
            samples.push(start.elapsed().as_nanos() as f64 / runs_per_sample as f64);
        }
        drop(state);
        self.record(workload, entities, threads, runs_per_sample, samples);
    }

    pub fn iter_batched<S, R>(
        &mut self,
        workload: &str,
        entities: usize,
        threads: usize,
        mut setup: impl FnMut() -> S,
        mut routine: impl FnMut(&mut S) -> R,
    ) {
        if !self.wants(workload) {
            return;
        }
        let started = Instant::now();
        let mut runs = 0usize;
        while started.elapsed() < WARMUP || runs < 3 {
            let mut state = setup();
            black_box(routine(&mut state));
            runs += 1;
        }
        let mut samples = Vec::with_capacity(self.options.samples);
        let mut states: Vec<S> = Vec::new();
        for _ in 0..self.options.samples {
            let mut state = setup();
            let start = Instant::now();
            black_box(routine(&mut state));
            samples.push(start.elapsed().as_nanos() as f64);
            states.push(state);
            if states.len() >= 4 {
                states.clear();
            }
        }
        drop(states);
        self.record(workload, entities, threads, 1, samples);
    }

    pub fn record(
        &mut self,
        workload: &str,
        entities: usize,
        threads: usize,
        runs_per_sample: usize,
        samples: Vec<f64>,
    ) {
        let measurement = summarize(
            &self.library,
            workload,
            entities,
            threads,
            runs_per_sample,
            samples,
        );
        eprintln!(
            "{:<10} {:<28} {:>9} entities {:>2}t  median {:>12}  p99 {:>12}  ±{:.1}%",
            self.library,
            workload,
            entities,
            threads,
            format_ns(measurement.median_ns),
            format_ns(measurement.p99_ns),
            measurement.variation * 100.0,
        );
        self.measurements.push(measurement);
    }

    pub fn measurements(&self) -> &[Measurement] {
        &self.measurements
    }

    pub fn finish(self) {
        self.finish_with(serde_json::Value::Null);
    }

    pub fn finish_with(self, extra: serde_json::Value) {
        let report = Report {
            library: self.library,
            machine: machine(),
            threads: self.options.threads,
            measurements: self.measurements,
            skipped: self.skipped,
        };
        let mut value = serde_json::to_value(&report).expect("the report serializes");
        if let (Some(object), serde_json::Value::Object(extra)) = (value.as_object_mut(), extra) {
            object.extend(extra);
        }
        let json = serde_json::to_string_pretty(&value).expect("the report serializes");
        match &self.options.output {
            Some(path) => std::fs::write(path, json).expect("the report is written"),
            None => println!("{json}"),
        }
    }
}

pub fn summarize(
    library: &str,
    workload: &str,
    entities: usize,
    threads: usize,
    runs_per_sample: usize,
    samples: Vec<f64>,
) -> Measurement {
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len().max(1);
    let median = if sorted.is_empty() {
        0.0
    } else if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    };
    let p99 = sorted
        .get(
            ((0.99 * n as f64).ceil() as usize)
                .saturating_sub(1)
                .min(n - 1),
        )
        .copied()
        .unwrap_or(0.0);
    let mean = sorted.iter().sum::<f64>() / n as f64;
    let var = sorted.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / n as f64;
    Measurement {
        workload: workload.to_owned(),
        library: library.to_owned(),
        entities,
        threads,
        median_ns: median,
        p99_ns: p99,
        min_ns: sorted.first().copied().unwrap_or(0.0),
        mean_ns: mean,
        variation: if mean > 0.0 { var.sqrt() / mean } else { 0.0 },
        runs_per_sample,
        samples,
    }
}

pub fn format_ns(ns: f64) -> String {
    if ns >= 1e6 {
        format!("{:.3} ms", ns / 1e6)
    } else if ns >= 1e3 {
        format!("{:.2} µs", ns / 1e3)
    } else {
        format!("{ns:.1} ns")
    }
}

fn machine() -> String {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split(':').nth(1))
                .map(|name| name.trim().to_owned())
        })
        .unwrap_or_else(|| "unknown CPU".to_owned());
    format!("{cpu}, {} {}", std::env::consts::OS, std::env::consts::ARCH)
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

pub mod sizes {
    pub const SIMPLE_INSERT: usize = 10_000;
    pub const SIMPLE_ITER: usize = 10_000;
    pub const FRAGMENTED_PER_TYPE: usize = 20;
    pub const FRAGMENTED_TYPES: usize = 26;
    pub const HEAVY_COMPUTE: usize = 1_000;
    pub const HEAVY_COMPUTE_INVERSIONS: usize = 100;
    pub const ADD_REMOVE: usize = 10_000;
    pub const SCHEDULE_PER_SET: usize = 10_000;
    pub const SERIALIZE: usize = 1_000;
    pub const SPAWN_BATCH: usize = 100_000;
    pub const DESPAWN_BATCH: usize = 100_000;
    pub const CELL_MOVE: usize = 100_000;
    pub const CHANGED_SCAN: usize = 100_000;
    pub const CHANGED_COUNT: usize = 1_000;
    pub const COMMAND_APPLY: usize = 10_000;
}
