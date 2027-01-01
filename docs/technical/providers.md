# Providers

Host providers handle data stores, HTTP requests, content files, wall-clock time, randomness, and OS integration. The `World` records each request in shared queues regardless of scripting language (for example, Astra's `Storage` and a Rust game's `scene.data_store_get` write to the same queue), and the host fulfills them through its **providers** (`asterune_game_core::providers::Providers`, re-exported as `asterune::providers` for Rust games).

Each service is defined as a trait with a production implementation and a test double, allowing the same gameplay code to run locally, against a self-hosted backend, or under deterministic headless tests.

## Service catalog

| Service | Trait | Production implementation | Test double |
| --- | --- | --- | --- |
| Data stores | `StorageProvider` | `LocalStorage` (files), `MemoryStorage` (dedicated server session) | `MemoryStorage` |
| HTTP | `HttpProvider` (`submit` `HttpOp`, `poll` `HttpEvent`, `forget`): requests, streams, WebSockets ([`http.md`](../guides/http.md)) | `asterune_http::Transport` (unrestricted on clients; governed by `EgressPolicy` on servers) | `ScriptedHttp` (matches by URL, streams, echoing WebSockets; records incoming requests) |
| Content | `ContentProvider` | `ProjectContent` (project `asset://`), server `DevelopmentContent` | `MemoryContent` |
| Clock | `Clock` (`os.time()`, `DateTime.now()`, `scene.read().unix_time()`) | `SystemClock` | `FixedClock` (`set`, `advance`) |
| Randomness | `Entropy` (`Random.new()`, Astra scheduler, `scene.random()`) | `OsEntropy` | `FixedEntropy` (deterministic seeds per run) |
| Session discovery | `SessionDirectory` (used by `asterune config sessions` to discover active sessions) | `LocalSessions` (user runtime directory) | None (tests do not announce sessions) |
| Files | `FileProvider` (rooted paths: `Files.Saves`, `Cache`, `Game`, `Temp`, user directories, arbitrary paths; [`files.md`](../guides/files.md)) | `LocalFiles` (game directories, atomic writes) | `MemoryFiles` |
| OS integration | `SystemProvider` (clipboard, URLs, notifications, file pickers, processes, locale, hardware; [`system.md`](../guides/system.md)) | `HeadlessSystem` (no clipboard or dialogs; spawns processes); engine `DesktopSystem` | `ScriptedSystem` (records opened URLs, clipboard writes, notifications) |
| Sockets | `SocketProvider` (UDP, TCP; [`system.md`](../guides/system.md#sockets)) | `LocalSockets` | `LocalSockets` on loopback |
| Store platform | `PlatformProvider` (achievements, rich presence, overlay; [`system.md`](../guides/system.md#store-platforms)) | `NoPlatform`; engine `SteamPlatform` when shipping `steam_api` | `MemoryPlatform` |
| Native modules | `NativeModules` (libraries loaded via `require("@native/…")`; [`native-modules.md`](../guides/native-modules.md)) | Host loader using `modules.json` or the player manifest | `NativeModule::linked` (`#[astra_export]` functions linked into the test binary) |

Construct a provider set from `Providers::local(storage_root)`, `Providers::none()` (refuses every request as unavailable), `Providers::in_memory()`, or `Providers::doubles()`. Override individual services with `with_storage`, `with_http`, `with_content`, `with_clock`, `with_entropy`, `with_sessions`, `with_files` (or `with_local_files`), `with_system`, `with_sockets`, `with_platform`, and `with_native_modules`. When omitted, file, OS, and socket providers reject requests as unavailable, and the store platform reports no active platform.

## Host integration

- Client and offline player (`EngineConfig::providers`): the player builds `asterune_engine::local_providers` (game directories, file-backed data stores for local saves, desktop clipboard/dialogs/pickers, sockets, Steam when bundled, and engine HTTP). Networked clients cannot access data stores directly: `Side::Client` rejects data store operations because they belong to the server.
- Dedicated server (`ServerOptions::providers`): defaults to `asterune_server_core::default_providers()` (in-memory session data stores, development content, local session announcement, and sockets). A server `World` grants all capabilities because all server code is trusted game code. If no custom HTTP provider is supplied, `asterune_http::Transport` handles outbound traffic under `ServerOptions::http`.
- Headless runs: `asterune::run_headless_with(install, role, frames, dt, providers)` injects custom providers; `run_headless` uses `headless_providers()`.

Every host calls `providers.attach(&mut world)` before installing the game or starting a script host so both seed from `Entropy`, and calls `providers.settle(&mut world, side)` once per frame. The script host then resumes scripts whose pending requests completed via `ScriptHost::resume_answers`.

## Testing with doubles

```rust
use asterune::providers::{FixedClock, Providers, ScriptedHttp};

let http = ScriptedHttp::new().answer("https://example.test/motd", 200, "Welcome back");
let providers = Providers::doubles()
    .with_http(http.clone())
    .with_clock(FixedClock::at(1_800_000_000.0));
let world = asterune::run_headless_with(game::install, Role::Solo, 10, 1.0 / 60.0, providers)?;
assert_eq!(http.requests()[0].url, "https://example.test/motd");
```

See `crates/asterune/tests/providers.rs` for the full example, and `provider_doubles_match_across_runtimes` in `asterune-game-core` for Astra and Rust sharing one storage provider, clock, and scripted HTTP double.
