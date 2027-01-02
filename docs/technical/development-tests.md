# Running tests

The test runner for engine and Studio suites is `engine/scripts/test.mjs`. It invokes `cargo-nextest`, selects the requested workspace scope, and applies the GPU scheduling configuration in `.config/nextest.toml`.

Install `cargo-nextest` using the [pre-built installer](https://nexte.st/docs/installation/pre-built-binaries/) or `cargo install cargo-nextest --locked`. The runner requires nextest 0.9.133 or newer; CI uses 0.9.146.

## Common commands

```sh
# Engine CPU tests (no GPU adapter or display required).
node engine/scripts/test.mjs engine --cpu

# Studio CPU tests (document, editor, Astra, plugins, project, and CPU UI).
node engine/scripts/test.mjs studio --cpu

# Document edits, undo/redo, imports, and serialization without engine/wgpu/winit.
node engine/scripts/test.mjs document

# Filter by module/test substring or a nextest filter expression.
node engine/scripts/test.mjs engine --cpu -- editor_view::camera
node engine/scripts/test.mjs studio --cpu -- -E 'test(animation)'

# Include renderer tests for changes to visuals, shaders, picking, or GPU state.
node engine/scripts/test.mjs engine
node engine/scripts/test.mjs studio

# Both suites, or every supported desktop and shared test scope.
node engine/scripts/test.mjs
node engine/scripts/test.mjs all

# Compile without executing, or list tests selected by a filter.
node engine/scripts/test.mjs studio --no-run
node engine/scripts/test.mjs studio --cpu --list
```

CPU and full runs use the same Cargo test profile and compiled test binaries, so switching between them does not trigger recompilation. `--cpu` omits the GPU test group; full runs include it. Ignored capture tests and benchmarks remain opt-in. Nextest runs unit and integration tests; run `cargo test --doc --workspace` when modifying Rust documentation examples.

The default invocation builds the engine and Studio together, as CI does. Cargo reuses those test binaries after an `all` run. The `asterune-studio` library target includes shell and export scenarios; for example, run `cargo nextest run -p asterune-studio --lib tests::chrome::chrome_matches_tokens` to verify shell layout.

The `studio` scope includes the independent document and services suites. Running `cargo nextest run -p asterune-studio-services` executes project, export, and tooling tests without compiling the renderer or linking Studio. The `engine` scope includes the shared core-script contract tests. The `document` scope selects only `studio-document`, `core-scripts`, and `message`, so data-model work never builds renderer or windowing crates. CI enforces this dependency boundary with `python3 scripts/check_document_boundary.py`.

The engine suite also verifies delivery staging, chunk assembly, and remote character behavior without a display. The protocol crate tests delivery serials, including wrap-around and the reserved zero value.

## Shaders

`node engine/scripts/check-shaders.mjs` compiles every built-in shader on x86-64 Linux without a GPU. It builds the renderer on wgpu's `noop` backend, which checks each shader against its pipeline layout, translates every entry point to SPIR-V, Metal, and HLSL, and compiles the HLSL with Microsoft's `dxc`. CI runs it on every engine change.

Pipelines the renderer creates only on first use are registered next to their constructor with `check_on_demand!`. The check names any shader file that no pipeline covers. It cannot find a missing shader that is written inline in Rust, so always register those.

## Interface text

Studio draws text with DirectWrite on Windows and Core Text on macOS, following the user's ClearType contrast and gamma, or the Mac's `AppleFontSmoothing` setting, which is on unless the user turned it off. Linux, the web, and exported games use the engine's own rasterizer. Both live in `crates/text/src/raster`.

Studio's interface uses IBM Plex unless Settings > Appearance > Interface font is set to System, which draws it in the system's own fonts (`crates/text/src/text_metrics/system.rs`):

| System | Interface | Code |
| --- | --- | --- |
| Windows 11 | Segoe UI Variable | Consolas |
| Windows 10 | Segoe UI | Consolas |
| macOS | San Francisco | SF Mono |
| Linux | The desktop's interface font (KDE, or GNOME's `font-name`) | The desktop's monospace font |

Letters the font lacks, and fonts that cannot be found, come from IBM Plex. Studio in a browser cannot read the computer's fonts, so it does not offer the setting. Game text is always IBM Plex, in Studio's viewport too, so it matches the exported game: only worlds that call `use_system_fonts` on their instances, as Studio's interface does, mark their text for the system's fonts.

CI runs the rasterizer tests on Windows and macOS, compares line widths with the system's own, and attaches a picture to each run (`text-Windows`, `text-Windows-11`, and `text-macOS`) with the engine's text on the left and the system's on the right. To draw it locally:

```sh
cargo run -p asterune-text --features raster --example text_specimen text.png
```

## Profiles and scheduling

`[profile.test]` inherits `[profile.dev]` in the root `Cargo.toml`:

- Local ThinLTO is disabled (`lto = "off"`), matching development dependencies and preventing broad LLVM reoptimization after small source edits.
- Incremental compilation is enabled for workspace crates.
- 256 codegen units are used by default. The Astra VM and Naga each use 1 codegen unit so hot functions inline across modules.
- Compute-heavy engine, runtime, scripting, and game-core crates compile at `opt-level = 1`; the Astra VM and checker (`luau-lang`) compile at `opt-level = 3`; Studio and other local crates compile at `opt-level = 0` for fast rebuilds.
- DWARF debug information is disabled (`debug = false`) for faster compilation and linking while preserving panic file/line locations and `.symtab` backtrace symbols. Enable `"line-tables-only"` or `"full"` per crate when attaching a debugger.
- Cold third-party dependencies compile at `opt-level = 0`; CPU-hot cross-platform dependencies (allocator, physics, math, shaders, codecs, compression, text/SVG) are optimized once and cached without debug symbols.

The first run compiles dependencies for the configured profile; subsequent edits reuse incremental artifacts. See [Development builds](development-builds.md) for enabling full debugger symbols and [Cargo's profile reference](https://doc.rust-lang.org/cargo/reference/profiles.html) for profile details.

Nextest executes each test in its own OS process, allowing CPU tests to run concurrently without sharing Studio's active asset directory or installed material library, and preventing CPU tests from blocking on a `GpuLease` held by another test in the same process. See nextest's [process-per-test](https://nexte.st/docs/design/why-process-per-test/) and [test groups](https://nexte.st/docs/configuration/test-groups/) documentation.

`.config/nextest.toml` runs one test per logical CPU and up to eight concurrent renderer tests (the GPU group). GPU tests receive scheduling priority so CPU tests overlap with rendering; the longest `asterune-game-core` CPU tests (Aegis Valley, shipped projects, ECS showcase, fixture corpus, and similar suites) are prioritized next so long tests run alongside shorter ones instead of trailing at the end. Studio and engine tests execute Astra in the interpreter (`LUAU_NATIVE=off`, configured by the nextest setup script): each test process runs for only 1–2 seconds, and native codegen previously spent about a quarter of Studio test CPU compiling functions right before process exit.

When adding a test that creates a renderer or GPU device, including indirect rendering through MCP previews or plugin test hosts, add its name to the GPU group filter in `.config/nextest.toml`. `Gfx` asserts membership in the GPU test group before acquiring a renderer so unclassified tests fail immediately rather than contending for the adapter. Tests that create a raw `wgpu` device directly must also be classified in that group. Thread-level GPU leases remain active for plain `cargo test` runs.

`all` runs every crate in a single nextest invocation so one GPU group coordinates all renderer tests. Separate nextest invocations have independent test groups and should be run sequentially. Renderer tests need a hardware GPU: on Mesa's software renderer they take hours, and some exceed 10 GiB of memory.

## Continuous integration

`engine-checks.yml` runs `test.mjs --cpu` on GitHub's runners, which have no GPU, for the `engine`, `studio`, and `rest` scopes. Together these cover every crate in the workspace. Its jobs build from scratch, side by side.

Run the renderer tests on a machine with a GPU before merging a rendering change and before each release:

```sh
node engine/scripts/test.mjs -- -E 'group(gpu)'
```

## Documentation checks

Run `python3 scripts/check_docs.py` from the repository root to check local Markdown links and heading anchors. CI runs the same check.

Run `cargo test -p asterune-scripting -p asterune-runtime -p asterune-env --lib` to verify executable examples and generated references. See [Feature tests and benchmarks](feature-tests.md) for individual test commands.
