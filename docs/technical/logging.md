# Logging

All Asterune executables (Studio, the player, playtest processes, the dedicated server, and Android builds) log through `crates/log`. Engine code uses `tracing` macros; dependencies using the `log` crate (`wgpu`, `winit`, `naga`) are bridged into the same pipeline.

## Outputs

| Destination | When active |
| --- | --- |
| Session log file | Every Studio, player, and playtest session; dedicated server when `--log-dir` is passed. |
| Terminal (`stderr`) | Always, unless Studio captures the child process over its log pipe. |
| Studio Output panel | Playtest processes stream structured records over `ASTERUNE_LOG_PIPE`; Studio warnings appear under **Studio**. |
| Developer console (F9) | Engine warnings and errors alongside script output. |
| Android `logcat` | Android builds, mapped to matching log priorities. |
| Crash reports | The last 300 log lines are appended to each crash report. |

Session logs and crash reports share a per-application directory:

| Platform | Directory |
| --- | --- |
| Windows | `%LOCALAPPDATA%\<vendor>\<application id>\Logs` |
| macOS | `~/Library/Logs/<application id>` |
| Linux | `$XDG_STATE_HOME/<application id>/logs` (`~/.local/state/…`) |

Studio and playtests write to the `asterune` directory (`Asterune` on Windows and macOS). Exported games use their own application ID so logs remain isolated per game. Open the directory from Studio via **Settings → Advanced > Logs > Logs folder**.

Log files are named `<program>-<UTC start>-<pid>.log` (`studio`, `player`, `playtest`, `server`, `client`). The 10 most recent session files per program are retained. A log file stops recording `info` and `debug` entries at 16 MiB, and stops recording all entries at 24 MiB.

Each log file begins with a session header containing product and version, application ID, engine version and commit, OS, CPU, RAM, start timestamp with UTC offset, command line, and active filter. User home directory paths are redacted to `~` on every line.

## Line format

```text
2026-11-03 14:02:11.482  INFO engine.render.gfx: GPU adapter: AMD Radeon RX 9070 XT (Vulkan, DiscreteGpu, driver radv Mesa 26.2.5)
2026-11-03 14:02:12.930  INFO engine.app.state: Place 'obby' loaded in 1.43 s (18234 instances, 2210 KiB)
2026-11-03 14:02:15.004  WARN engine.render.gui_images: Interface image asset://ui/a.png failed to load: not found (attempt 1)
```

Each line contains local timestamp, level, area, message, and optional `key=value` fields. Terminal output displays time of day without the date. Setting `ASTERUNE_LOG_FORMAT=json` (or passing `--log-json` to the server) emits one JSON object per line instead.

The area is the crate name without the `asterune_` prefix, followed by up to two module segments. Script output uses the area `script`.

## Levels

| Level | Usage |
| --- | --- |
| `error` | User-visible failures or conditions risking data loss. |
| `warn` | Recoverable degradation: fallbacks, skipped assets, rejected requests. |
| `info` | Session milestones and one-time facts: startup, place load, connection, save. |
| `debug` | Per-asset, per-request, and per-shader-variant diagnostics. Disabled by default. |
| `trace` | High-frequency hot paths. Compiled out of release builds. |

A normal session emits a few dozen `info` lines during startup and remains nearly silent while idle.

## Filtering

`ASTERUNE_LOG` accepts comma-separated `area=level` directives matching the area names printed in log lines:

```sh
ASTERUNE_LOG=debug                                # all logs, including dependencies
ASTERUNE_LOG=asterune=debug                       # all Asterune areas
ASTERUNE_LOG=engine.render=trace,net-udp=debug
ASTERUNE_LOG=script=off                           # silence script output
```

Directives layer on top of the default filter (`warn,asterune=info`, with `wgpu` and `naga` set to `error`), so overriding one area leaves other areas unchanged. `ASTERUNE_LOG` overrides all program-level log settings below:

- Studio: **Settings → Advanced > Logs > Log detail** (**Normal** / **Verbose**). Applies immediately and propagates to playtest processes.
- Player: `--verbose` or `--log <filter>`.
- Exported games: **Settings → App > Verbose log** writes `"log": "asterune=debug"` into the player manifest for test builds whose players submit logs.
- Dedicated server: `ASTERUNE_LOG`, falling back to `RUST_LOG` if `ASTERUNE_LOG` is unset.

Additional environment variables: `ASTERUNE_LOG_DIR` (log directory) and `ASTERUNE_LOG_FILE` (explicit file path, or `off`). See [Environment variables](environment.md#logging).

## Repeat suppression

Identical messages from the same call site are logged at most 5 times per 10-second window. For engine logs, digits are ignored during comparison so incrementing counters do not defeat deduplication; script output requires an exact character-for-character match. Suppressed entries are counted and summarized when the window closes:

```text
WARN engine.render.gui_images: Interface image … failed to load (repeated 312 more times in 10 s)
```

A global rate limit of 2,000 lines per window for engine logs and 2,000 lines per window for script output protects against floods of distinct messages. The final line of every session reports uptime, error and warning totals, suppressed line count, and peak memory usage.

Studio's **Output** panel still displays every line printed by scripts; its **Collapse** toggle handles deduplication in the UI.

## Studio Output settings

**Settings → Advanced > Output > Engine messages** selects which engine logs appear in Studio during playtests: **Off**, **Warnings** (default: warnings and errors), or **All**. Engine records arrive with their structured level and area (`engine.render: …`) rather than being parsed from plain text.

## Exported games on Windows

The Windows player is built as a GUI subsystem binary with no console window. When launched from a terminal, it attaches to the parent console so `--help`, `--version`, and log output remain visible. When launched from File Explorer, logs are recorded in the session log file.

## Guidelines for adding log calls

- Use `tracing::{error, warn, info, debug, trace}!`. The workspace test `crates/log/tests/stray_prints.rs` forbids `println!` and `eprintln!` in runtime code.
- Write concise technical messages: lead with the subject, include relevant values in the message or structured fields, and place the error after a colon (for example, `Failed to load texture 'a.png': not found` or `Saved project 'Obby' (12 files written)`).
- Omit the area prefix from the message text (`engine: …`); the formatter already prints the area.
- Never log secrets such as join tokens, pipe tokens, or MCP tokens.
- Use `if asterune_log::first_for!(url) { tracing::warn!(…) }` to log once per key instead of per attempt, or `asterune_log::once!(warn, …)` to log once per process.
- Initialize logging with `asterune_engine::diagnostics::start_logging` (engine binaries) or `asterune_log::init` (dedicated server), and flush on shutdown with `asterune_log::finish()`.
