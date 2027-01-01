# Development builds

Use Cargo’s `-p` flag from the repository root to build only the package you need.

```sh
# Engine library without the player, examples, or Studio.
cargo build -p asterune-engine --lib

# Player binary and engine.
cargo build -p asterune-player

# Studio binary.
cargo build -p asterune-studio --bin asterune-studio

# Shared simulation and scripting crate.
cargo build -p asterune-game-core --lib
```

Use `cargo check` instead of `cargo build` when checking types and borrow-checker errors; it skips LLVM code generation and linking. Pass `--timings` to write a build timing report to `target/cargo-timings/`. Filtering tests or targeting a single module still compiles its containing crate.

## Memory and concurrency during builds and tests

Cargo builds with all logical CPUs minus two (`jobs = -2` in `.cargo/config.toml`; CI sets `CARGO_BUILD_JOBS=default` to use them all) and serializes linking to one `mold` invocation at a time (`MOLD_JOBS = "1"`). Plain `cargo test` runs eight tests concurrently per test binary. Nextest runs one process per logical CPU (`test-threads = "num-cpus"`), with up to eight concurrent GPU tests, isolating Studio process-wide state between tests. Engine and Studio test processes run with `RAYON_NUM_THREADS=2` so concurrent test processes do not each spawn a thread pool sized to the full CPU count.

Run the Studio suite with `cargo nextest run -p asterune-studio --lib`. On memory-constrained machines, pass `--build-jobs 2` to limit compiler parallelism or `--test-threads 4` to limit test processes. Keep `target/` on disk if the system temporary directory is RAM-backed.

## Compiler settings

The root `Cargo.toml` configures `[profile.dev]` for fast incremental builds:

- Incremental compilation is enabled with 256 codegen units by default.
- DWARF debug information is disabled (`debug = false`) for faster codegen, smaller object files, and faster linking, while retaining panic file/line locations and `.symtab` symbol names in backtraces.
- `lto = "off"` disables LLVM's local ThinLTO pass. Cargo's default `lto = false` still runs local ThinLTO for optimized crates, which can reoptimize other codegen units after a small edit.
- Third-party dependencies default to `opt-level = 0` without debug symbols so cold IPC, windowing, accessibility, HTTP, TLS, and proc-macro crates build quickly without target-specific warnings. CPU-hot cross-platform dependencies (allocator, math, collections, Rapier/Parry, shader validation, codecs, compression, text/SVG rasterizers, and Cranelift) are explicitly optimized once and cached.
- Naga and the Astra VM each use one codegen unit so hot functions inline across modules in the shader parser and interpreter.
- Compute-heavy workspace crates (engine, runtime, scripting, game-core, render, physics, and related crates) use `opt-level = 1`. The Astra VM and type checker use `opt-level = 3`. Studio and other local crates use `opt-level = 0`.
- `[profile.test]` inherits `[profile.dev]` verbatim so builds and tests reuse compiled artifacts when feature sets match.

See [Cargo's profile reference](https://doc.rust-lang.org/cargo/reference/profiles.html) for compiler and runtime tradeoffs.

The first build after a profile change refreshes affected artifacts. Edits to widely used types or generics invalidate more compilation units than localized edits. Because development builds are only lightly optimized, use `--release` for representative frame and physics performance (see [Optimized builds](#optimized-builds)).

## Optimized builds

Four optimized profiles are configured in the workspace:

| Profile | Purpose | Settings |
| --- | --- | --- |
| `release` (`--release`) | Fast optimized iteration for the gallery, benchmarks, and testing a place at representative speed | `opt-level = 3`, incremental, 256 codegen units, no local ThinLTO |
| `dist` (`--profile dist`) | Distributed dedicated server and Android builds, base profile for `studio`, and final performance benchmarks | Cargo release defaults: non-incremental, 16 codegen units, local ThinLTO |
| `studio` | Distributed Studio builds (`build-studio.mjs`) | `dist` with `limited` debug info for workspace crates so crash report backtraces include full function paths, inlined frames, and source lines |
| `shipping` | Exported game player (`build-player.mjs`) | `dist` with fat LTO, 1 codegen unit, split and stripped symbols |

`release` recompiles only modified codegen units, so a one-line edit in `asterune-game-core` rebuilds the Astra benchmark in seconds rather than minutes, at a small runtime cost compared to `dist`. `build-server.mjs` and `build-android.mjs` use `dist` for release builds, `build-studio.mjs` uses `studio`, and `--debug` selects `dev`. `--quick` builds use `release`.

## Linker and target directory

`.cargo/config.toml` configures Linux builds to link with [mold](https://github.com/rui314/mold) (`dnf install mold` or `apt install mold`; installed in CI). On every edit, `mold` relinks the `asterune-game-core` unit-test binary in under one second, compared to 1.4–3.3 s with Rust's bundled `rust-lld`. Setting `RUSTFLAGS` overrides `.cargo/config.toml` and falls back to the default linker (which `build-player.mjs` shipping templates do).

On Btrfs filesystems, disable copy-on-write and compression on `target/`: incremental compilation rewrites hundreds of megabytes per build across the dependency graph, query cache, and object files. Run `scripts/setup-dev-target.sh` to create `target/` with these attributes.

## Full debugger symbols

Enable full DWARF symbols only for the crates you are actively debugging:

```sh
cargo build -p asterune-studio --bin asterune-studio \
  --config 'profile.dev.package.asterune-studio.debug="full"' \
  --config 'profile.dev.package.asterune-engine.debug="full"' \
  --config 'profile.dev.package.asterune-game-core.debug="full"'
```

This increases compile time, link time, and disk usage. Omit the `--config` flags to return to the default development profile. Keeping a stable profile, toolchain, and feature set preserves incremental cache reuse; avoid routine `cargo clean`.

## Workspace structure

All crates belong to a single Cargo workspace at the repository root with one lockfile, one `target/` directory, and one stable toolchain. The engine, Studio, player, and dedicated server share compiled artifacts whenever their feature sets match.

## Build cache size

Use `cargo check-all` to type-check every workspace target, including examples, without linking binaries. Use a targeted `cargo build -p` when you need an executable. Examples are gated behind the `examples` feature:

```sh
cargo run -p asterune-game-core --features examples --example terrain_bench --release
cargo build -p asterune-engine --features examples --example sandbox
```

Integration tests for `asterune-game-core` are compiled into a single `integration` test binary with separate module files. Filter by module name to run a subset:

```sh
cargo test -p asterune-game-core --test integration physics_assemblies::
```

Changes to features, compiler versions, or profiles accumulate cached build variants in `target/`, which Cargo's global cache collector does not clean. Inspect or prune the workspace debug cache (64 GiB default budget):

```sh
python3 scripts/prune-build-cache.py
python3 scripts/prune-build-cache.py --apply
```

The script acquires exclusive, nonblocking locks on Cargo's profile, build, and artifact lock files and skips execution if a build is active. When the cache exceeds the budget, it deletes superseded copies of workspace crates oldest-first until usage fits under the limit, preserving the three newest copies of every dependency so the next build remains warm. Only if that is insufficient does it remove all debug artifacts. It keeps the profile directory and all lock-file inodes intact so concurrent Cargo invocations wait until cleanup completes. Source files, release builds, Android outputs, and captures such as `target/vprobe` are not touched. Sizes are measured from allocated file blocks with hardlinks counted once; on Btrfs with compression or shared extents, this acts as a conservative budget rather than exact reclaimed physical space. To run cleanup periodically, schedule `scripts/prune-build-cache.py --apply` with a user systemd timer or cron job.

## Benchmarks and the gallery

```sh
# Optimized benchmark and gallery during development.
cargo run --release -p asterune-game-core --features examples --example astra_engine_bench
cargo run --release -p asterune-engine --features examples --example gallery

# Final performance measurements.
cargo run --profile dist -p asterune-game-core --features examples --example astra_engine_bench
```

Avoid alternating profiles, features, or `RUSTFLAGS` within a single `target/` directory. Each combination produces separate artifacts, and the first build of each configuration compiles cold.
