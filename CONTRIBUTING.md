# Contributing to Asterune

## Issues and proposals

Check [open issues](https://github.com/AsteruneLabs/asterune/issues) before filing a bug. Include the Asterune version or commit SHA, your operating system, steps to reproduce the problem, and what you expected to happen instead. For rendering or viewport bugs, add your GPU model and driver version. Attach a minimal project that reproduces the issue if possible.

Before starting on a large feature or changing a public API or project file format, open an issue to discuss the design and how game authors will use it.

Report vulnerabilities privately using the [security policy](SECURITY.md).

## Build setup

### Prerequisites

- [Rust](https://rustup.rs/) (stable toolchain, edition 2024) with `rustfmt` and `clippy`.
- [Node.js 22+](https://nodejs.org/) for the build, test, and packaging scripts in `engine/scripts/`.
- Python 3 for the check scripts in `scripts/`.
- [cargo-nextest](https://nexte.st/docs/installation/pre-built-binaries/) 0.9.133+ (or `cargo install cargo-nextest --locked`) for running the test suites.

### Linux

[`.cargo/config.toml`](.cargo/config.toml) links Linux x86_64 builds with [mold](https://github.com/rui314/mold). On Ubuntu or Debian, install `mold` and the native libraries matching CI:

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config cmake clang mold \
  libasound2-dev libudev-dev libfontconfig-dev libwayland-dev \
  libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev libssl-dev \
  libzstd-dev libsqlite3-dev libgit2-dev
```

On Fedora or other distributions, install the matching development packages and `mold`. Running Studio or GPU tests also requires a working Vulkan driver. On btrfs filesystems, run [`scripts/setup-dev-target.sh`](scripts/setup-dev-target.sh) once to disable copy-on-write on `target/`.

### macOS

Install the Xcode Command Line Tools (`xcode-select --install`).

### Windows

Use the MSVC Rust toolchain along with the Visual Studio C++ build tools and the Windows SDK.

See [`docs/technical/development-builds.md`](docs/technical/development-builds.md) for focused crate builds, build profiles, full debugger symbols, and `--build-jobs` tuning on machines with less RAM.

## Checks and tests

Run all commands from the repository root.

```sh
cargo fmt --all --check
cargo check-all
python3 scripts/check_docs.py
```

To preview changes to the documentation website, see [`docs/README.md`](docs/README.md#run-the-website).

CI also runs `cargo clippy --workspace --all-targets -- -D warnings` (using the lint settings in `Cargo.toml`). If you touch [`crates/studio-document/`](crates/studio-document/), run `python3 scripts/check_document_boundary.py` to confirm it has not picked up renderer or windowing dependencies.

Use `engine/scripts/test.mjs` to run tests for the area you changed. It wraps `cargo-nextest` with the process isolation and GPU scheduling rules in `.config/nextest.toml`.

| Scope | Command | Notes |
| --- | --- | --- |
| Engine (CPU) | `node engine/scripts/test.mjs engine --cpu` | Skips GPU tests; no display or adapter needed |
| Studio (CPU) | `node engine/scripts/test.mjs studio --cpu` | Document, services, editor, Astra, and UI tests |
| Document model | `node engine/scripts/test.mjs document` | Builds without the renderer or windowing crates |
| Shared runtime | `node engine/scripts/test.mjs shared` | Core types, physics, scripting, networking, assets |
| Server / Player | `node engine/scripts/test.mjs server` | Also accepts `player`, `audio`, and `bridge` |
| Full workspace | `node engine/scripts/test.mjs all` | Every crate in a single nextest run |

`--cpu` uses the same compiled test binaries as a full run, so switching between them does not recompile. Drop `--cpu` when changing rendering, shaders, picking, or GPU state. Pass nextest filter arguments after `--` to narrow a run:

```sh
node engine/scripts/test.mjs engine --cpu -- editor_view::camera
node engine/scripts/test.mjs studio --cpu -- -E 'test(animation)'
```

See [`docs/technical/development-tests.md`](docs/technical/development-tests.md) for GPU test group registration, `--no-run` / `--list`, and CI details.

## Pull requests

Open pull requests against `main`. Fixes needed on an active release branch land on `main` first and are cherry-picked by maintainers.

Keep changes focused on one problem rather than mixing unrelated cleanups into the same branch. When fixing a bug, add a regression test where practical: give it a concise name that identifies the behavior under test (for example, `camera_clamps_pitch_at_poles`), assert an observable outcome, and derive the expected result independently of the implementation. Reserve comments for non-obvious invariants or constraints, and update the matching guide in [`docs/`](docs/README.md) when changing workflows, CLI flags, file formats, or public APIs.

In the PR description, explain what changed for the caller or game author, link any related issue, and list the checks you ran. Include a screenshot or short recording when a change affects the UI or renderer output.
