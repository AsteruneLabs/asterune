# Native modules: Rust functions for Astra games

An Astra game can call into Rust for CPU-bound work (noise generation, pathfinding over custom data, parsing, compression) without converting the entire project to a Rust game. A **native module** is a Rust crate located in `native/<name>/`; functions annotated with `#[astra_export]` are exposed to scripts via `require("@native/<name>")`.

```rust
// native/noise/src/lib.rs
use asterune_luau_native::astra_export;

/// Fractal noise at (x, y).
#[astra_export]
fn fbm(x: f64, y: f64, octaves: Option<u32>) -> f64 {
    my_noise::fbm(x, y, octaves.unwrap_or(4))
}

#[astra_export]
fn parse_level(text: &str) -> Result<Vec<f64>, String> {
    my_format::parse(text).map_err(|error| error.to_string())
}

asterune_luau_native::module!();
```

```luau
local noise = require("@native/noise")
local height = noise.fbm(x, z, 6)
local ok, err = pcall(noise.parse_level, text)  -- Err becomes an Astra error naming the function
```

Every exported function also receives a yielding counterpart, `<name>Async`, that executes on a worker thread so the calling script yields while the frame continues. Use it for work that exceeds a single frame budget (level generation, mesh construction, large graph searches):

```luau
task.spawn(function()
    local level = gen.build_levelAsync(seed)  -- yields; errors are raised at the call site
end)
```

Arguments are validated before the script yields. Functions whose names already end in `Async`, or whose `<name>Async` counterpart is exported explicitly by the module, do not receive a generated twin. Because calls can execute concurrently on multiple worker threads, shared module state must be thread-safe (`static` values must be `Sync`; `thread_local!` storage is per worker thread).

Studio derives Astra types directly from the Rust signatures: `noise.fbm` is typed as `(x: number, y: number, octaves: number?) -> number` in the script editor with completion and type checking.

## Creating a native module

```sh
asterune native new noise      # creates native/noise/ (Cargo.toml, src/lib.rs) and enables NativeModules
asterune native build          # builds all modules for the host target (--target <key>, --json)
asterune native list           # lists built modules and their generated Astra types
```

A native module is a Cargo package compiled as a `cdylib` (the scaffold also configures `rlib` so `cargo test` runs unit tests) depending on `asterune-luau-native`. Because `asterune-luau-native` has no engine dependencies, modules compile in seconds. The folder name defines the module name and must start with a letter and contain only lowercase letters, digits, `-`, and `_`.

Build outputs live under `.asterune/native/` (compiled libraries, Cargo's target directory, and `modules.json`, which Studio reads). Exclude `.asterune/` from version control.

## In Studio

Starting Play builds all project native modules automatically; build errors appear in Output and Studio falls back to the last good build. Editing any file under `native/` restarts the active playtest. Dedicated servers launched for multiplayer playtests load the same build.

The script editor reads `@native/<name>` type definitions from the latest build; requiring an unbuilt module reports how to build it. Studio requires [project trust](capabilities.md#project-trust) to build or load native modules.

## Accessing the scene

A function taking `game: &mut Game` as its first parameter interacts with the live scene through the Astra API: reading and writing properties, calling methods, fetching services, and creating instances. Access uses the same classes, error messages, capabilities, and shipped-code checks as the calling script. The `Game` parameter is supplied automatically and is omitted when calling from Astra (`step(objects, dt)` below takes two arguments in Astra).

```rust
use asterune_luau_native::{Game, Instance, Vector3, astra_export};

#[astra_export]
fn step(game: &mut Game, objects: Vec<Instance>, dt: f64) -> Result<(), String> {
    let at: Vec<Vector3> = game.get_many(&objects, "Position")?;
    let moved = at.iter().map(|position| *position + Vector3::new(0.0, dt as f32, 0.0));
    game.set_many(&objects, "Position", moved)
}

#[astra_export]
fn spawn_marker(game: &mut Game, name: &str) -> Result<Instance, String> {
    let world = game.world()?;
    let marker = game.new_instance("Object")?;
    game.set(marker, "Name", name)?;
    game.set(marker, "Parent", world)?;
    Ok(marker)
}
```

| `Game` | Astra |
|---|---|
| `world()`, `service(name)` | `world`, `game:GetService(name)` |
| `get(target, name)`, `set(target, name, value)` | `target[name]`, `target[name] = value` |
| `method(target, name, args)`, `method_all` | `target:name(args…)` (first result / all results) |
| `call(function, args)`, `call_all` | `function(args…)` |
| `global(name)` | global value, converted (tables arrive as plain data) |
| `global_handle(name)`, `get_handle(target, name)` | value returned as an opaque `Handle` |
| `new_instance(class)` | `Instance.new(class)` |
| `get_many(targets, name)`, `set_many(targets, name, values)` | read or write one member across many instances in a single call |

Method and function arguments accept `()`, a tuple of up to eight values, or a `Vec<Value>`. Any runtime error (unknown member, destroyed instance, missing capability) is returned as `Err` containing the Astra error message.

Functions taking `&mut Game` run exclusively on the frame thread and do not generate an `…Async` twin. Each call crosses the engine boundary, so batch reads and writes with `get_many` and `set_many` instead of looping per instance. `Object.Position` and `Object.Transform` read and write scene storage directly (while applying standard script access checks); all other properties route through their Astra accessors.

Typical release timings on 1,000 `Object`s:

| Operation | Astra | Native |
|---|---|---|
| Pairwise separation pass and position update | 18.6 ms | 1.3 ms |
| Read and write `Position` with no computation | 0.25 ms | 0.47 ms |

Native modules pay off when doing substantial computation per instance; crossing the boundary solely to copy values costs roughly twice as much as direct Astra access.

## Type mapping

| Rust | Astra |
|---|---|
| `bool` | `boolean` |
| `f64`, `f32`, integers | `number` (integer parameters must be whole numbers in range) |
| `String`, `&str` | `string` |
| `asterune_luau_native::Buffer` | `buffer` |
| `Option<T>` | `T?` |
| `Vec<T>` | array `{ T }` (`1..n`) |
| `HashMap<String, T>`, `BTreeMap<String, T>` | map `{ [string]: T }` |
| `Vector3` | `Vector3` |
| `Transform` (position and unit quaternion `[x, y, z, w]`) | `Transform` |
| `Color` | `Color` |
| `Instance` (stable ID referencing the same instance across calls) | instance (`nil` once destroyed) |
| `Handle` | any other value (`EnumItem`, function, signal, library table, etc.) |
| `asterune_luau_native::Value` | any of the above |
| `Result<T, E: Display>` (return type only) | `T`, or raises an Astra error |

A `Handle` is valid only until the outermost native call returns: modules may pass it back to Astra or `Game` during that call, but must not store it across calls (`Instance` values may be stored across calls). `…Async` functions cannot take `Handle` arguments.

Type mismatches raise an error identifying the function and argument position. Rust panics are caught at the boundary and converted into Astra errors. Values cross a versioned C ABI using a compact tagged binary encoding, so a module compiled with any Rust toolchain works with any compatible player binary.

## Capability and trust

`require("@native/...")` requires `NativeModules`, a shipped-tier capability ([Capabilities](capabilities.md)). Scripts sent by a server can never load native code. Export warns if a project contains native modules while `NativeModules` is disabled.

## Export

Exporting an Astra project builds every native module for each target platform (cross-compiling where the corresponding Rust target is installed) and places the resulting libraries in `natives/` beside the binary. Each module's name, platform, filename, and SHA-256 hash are recorded in the player manifest for clients and in `natives.json` beside the executable for dedicated servers.

At runtime, the player loads only libraries matching its platform when the manifest enables `NativeModules`, and rejects any library whose hash does not match. Dedicated servers load `natives.json` with the same hash verification (no capability flag is required since server scripts are operator-owned); set `ASTERUNE_NATIVES_LIST` to override the list path. Targets whose native build fails or cannot be cross-compiled are skipped and noted in the export report.

## Limitations

- Synchronous calls run on the frame thread; use `<name>Async` for work that may stall rendering.
- `Game` routes through the Astra API (aside from `Object.Position` and `Object.Transform`). If your entire simulation loop should be written in Rust, create a Rust game ([Rust games](rust-games.md)).
- [Web exports](export.md#web) do not support native modules; exporting a project that uses them to Web is rejected.
