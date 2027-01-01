#![allow(dead_code)]

#[path = "../../harness.rs"]
mod harness;
#[path = "../../kernels.rs"]
mod kernels;

use harness::{Bench, Options};

mod bevy;
mod flecs;
mod hecs_lib;

fn main() {
    let mut options = Options::from_args();
    let mut library = String::from("hecs");
    let mut rest = std::mem::take(&mut options.rest).into_iter();
    while let Some(arg) = rest.next() {
        if arg == "--library" {
            library = rest.next().expect("--library needs a name");
        }
    }
    rayon::ThreadPoolBuilder::new()
        .num_threads(options.threads)
        .build_global()
        .expect("the rayon pool starts once");
    let mut bench = Bench::new(&library, options);
    match library.as_str() {
        "hecs" => hecs_lib::run(&mut bench),
        "bevy" => bevy::run(&mut bench),
        "flecs" => flecs::run(&mut bench),
        other => panic!("unknown library {other}"),
    }
    bench.finish();
}

fn bytes_of<T: Copy>(value: &T) -> &[u8] {
    // SAFETY: every type passed is plain `f32` data without padding.
    unsafe {
        std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
    }
}
