# Studio and deployment builds

Build Studio, player templates, and device clients from the repository root. For workspace configuration, see [Development builds](development-builds.md).

## Command line

Run `cargo build -p asterune-cli` to build `target/debug/asterune`.

## Headless baking

You can bake lighting from the command line without opening the Studio UI:

```sh
cargo run --release -p asterune-studio -- bake <project> [--scene <key>] \
  [--quality preview|production] [--stale] [--timeout <seconds>]
```

## Studio MCP

From the repository root:

```sh
cargo build -p asterune-studio
target/debug/asterune-studio mcp install
target/debug/asterune-studio open /absolute/path/to/my-game
```

To test client selection, status, and removal with the debug binary, run these commands. They change the MCP configuration for Cursor and VS Code.

```sh
target/debug/asterune-studio mcp install cursor vscode
target/debug/asterune-studio mcp status
target/debug/asterune-studio mcp config
target/debug/asterune-studio mcp uninstall cursor vscode
```

## Web Studio

Build the [web player](../guides/export.md#web) first (used when exporting games from web Studio), then build the Studio web bundle:

```sh
node engine/scripts/build-player.mjs --web
node engine/scripts/build-studio-web.mjs
```

## Local server

For local development without exporting, build and run `asterune-server` directly:

```sh
cargo build -p asterune-server
target/debug/asterune-server --game /absolute/path/to/game.astg \
  --listen 127.0.0.1:27015 --status 127.0.0.1:8080 --log-json
```

## Server plugin example

See [`rejoin_delay.rs`](../../crates/server/examples/rejoin_delay.rs) for a working plugin that enforces a 1-minute cooldown after kicks and sends a private join notice:

```sh
cargo run -p asterune-server --example rejoin_delay -- --game /path/to/game.astg
```

## Player templates

Build Studio and stage a release player template for your host platform:

```sh
cargo build -p asterune-studio
node engine/scripts/build-player.mjs
ASTERUNE_PLAYER_TEMPLATES="$PWD/engine/player-templates" \
  target/debug/asterune-studio templates
ASTERUNE_PLAYER_TEMPLATES="$PWD/engine/player-templates" \
  target/debug/asterune-studio export ./my-game ./out --profile linux-release
```

Build the web player template on any platform with `clang`, `rustup target add wasm32-unknown-unknown`, and `rustup component add rust-src`:

```sh
node engine/scripts/build-player.mjs --web
```

`build-player.mjs` and `build-server.mjs` stage templates under `engine/player-templates/` and `engine/server-templates/` and support `--debug` (used by Debug exports) and `--out <directory>`. `build-player.mjs`, `build-server.mjs`, and `build-studio.mjs` also take `--quick`, which builds the player, the server, and Studio in one Cargo run so they share every engine crate. It skips whole-program optimization, debug symbols, and hiding local paths, and it uses the compact script bindings of development builds; use it to test exports, not for programs you ship.

### Astra templates per preset

Astra games ship on prebuilt player templates and require no native toolchain. Smaller templates are available for `basic-3d` and `standard-3d` presets in addition to `full`:

```sh
node engine/scripts/build-player.mjs                       # full: player-templates/<target>/
node engine/scripts/build-player.mjs --preset basic-3d     # player-templates/<target>/basic-3d/
node engine/scripts/build-player.mjs --preset standard-3d  # player-templates/<target>/standard-3d/
```

Release templates compile under the `shipping` Cargo profile with whole-program optimization, stripped paths, and debug symbols extracted to an adjacent `symbols/` directory (copied into each export's `BuildInfo/`). Descriptor `features` list `volume` (volume playback) and `key-slot` (sealed builds); older templates lacking these features trigger a rebuild warning during preflight.

Windows player templates and Studio include Microsoft's `dxcompiler.dll`, which `engine/scripts/_shader-compiler.mjs` downloads and verifies. PCs without a Vulkan driver run on Direct3D 12, whose built-in shader compiler rejects some engine shaders.

The [Build Player Templates workflow](../../.github/workflows/player-templates.yml) compiles the supported targets and runs an exported game on each; the exported server is tested on Linux. Runs for pushes and pull requests build with `--quick`, and pull requests leave out Intel Macs. They start from the last build of `main`: `.github/actions/setup` restores its `target/`, and `scripts/source_times.py` gives unchanged sources their old modification times so Cargo rebuilds only crates that differ. Start the workflow by hand for templates to ship: that run uploads `player-templates` and `server-templates` artifacts. Package Studio with downloaded templates using:

```sh
node engine/scripts/build-studio.mjs --templates /path/to/player-templates \
  --server-templates /path/to/server-templates
```

Output defaults to `engine/dist/studio/`. All five player targets are required by default; pass `--require linux-x86_64` to narrow requirements for local builds, or `--studio <directory>` to package a Studio that is already built. Server templates are optional. Release players omit `dev-tools`; local Cargo builds can enable them with `--features dev-tools`.

## Export profiles and verification

List profiles, write the profile file, and export a desktop build with the debug binary.

```sh
target/debug/asterune-studio export ./my-game --list-profiles
target/debug/asterune-studio export ./my-game --write-profile
target/debug/asterune-studio export ./my-game ./out --profile desktop-release
```

Check the project and verify its build report.

```sh
target/debug/asterune-studio doctor ./my-game --json
target/debug/asterune-studio verify ./out/BuildInfo/MyGame-linux-x86_64.build.json
```

## Server templates

```sh
node engine/scripts/build-server.mjs
ASTERUNE_SERVER_TEMPLATES="$PWD/engine/server-templates" \
  target/debug/asterune-studio templates --server
ASTERUNE_SERVER_TEMPLATES="$PWD/engine/server-templates" \
  target/debug/asterune-studio export ./my-game ./out --profile dedicated-server-linux
```

## Android Bridge

Install an Android SDK, Android NDK, JDK 17 or newer, and the Android Rust targets, then build and install Bridge from the repository root:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
node engine/scripts/build-android.mjs --install
```

The build script discovers the SDK via `ANDROID_HOME`, `ANDROID_SDK_ROOT`, or standard SDK paths. Set `ANDROID_NDK_HOME` or `JAVA_HOME` to select a specific NDK or JDK. Compile SDK and NDK versions are defined in [`build.gradle.kts`](../../engine/platform/android/app/build.gradle.kts), with Android 10 (API 29) as the minimum supported version.

By default, the build packages both `arm64-v8a` and `x86_64` ABIs and writes the APK to `engine/platform/android/dist/asterune-bridge.apk`.
- Pass `--abi arm64-v8a` or `--abi x86_64` to build a single ABI.
- Pass `--debug` for a debug build.
- Pass `--install` to deploy to a connected device via `adb`.

To type-check the Rust code without building an APK (requires SDK, NDK, and Rust target, but not a JDK):

```sh
node engine/scripts/build-android.mjs --check --abi arm64-v8a
```

## Update feeds

Official releases use `ASTERUNE_OFFICIAL=1` to embed `updates.asterune.com` and the public key from `crates/version/updates.pub`. Local builds and forks disable the updater by default; forks can enable their own update feed at build time with `ASTERUNE_BUILD_UPDATE_URL` and `ASTERUNE_BUILD_UPDATE_KEY` (minisign public key).
