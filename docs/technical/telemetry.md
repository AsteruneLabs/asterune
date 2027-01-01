# Telemetry

The `telemetry.level` slider controls which data Studio collects. Set it during first-run setup or in **Settings → Privacy**. Each level includes the data from lower levels.

| Level | Data collected | Links reports per installation? |
| --- | --- | --- |
| **0 Off** (default) | Nothing is collected, stored, or transmitted. | — |
| **1 Count** | One anonymous weekly ping to count active installations. | No (carries no install ID). |
| **2 Crashes** | Crash and hang diagnostics: fault cause, engine stack trace, and recent built-in commands. | Yes, via a random install ID. |
| **3 Performance** | Per-session performance metrics: frame times, hitches and stage breakdowns, startup timing, and memory usage. | Yes. |

Telemetry serves two purposes: counting active installations, and diagnosing bugs, crashes, freezes, and performance regressions in the engine and Studio. Fields that do not support one of those goals are not collected. At **0 Off**, telemetry is completely inactive.

The client implementation lives in `crates/telemetry` (`asterune-telemetry`). Its `schema` module defines the wire format shared with the server (`asterune-telemetry-server`, a separate repository).

## Weekly count (level 1 and above)

Each installation sends one **ping** per week:

| Field | Description |
| --- | --- |
| `id` | Random ping ID used for server-side deduplication. |
| `version` | Studio version, used to track release adoption. |
| `os`, `arch` | `linux`, `windows`, or `macos` and CPU architecture. No OS versions or hardware details. |
| `week`, `month` | Week index (since 1970, Monday-aligned) and calendar month represented by the ping. |
| `firstOfMonth`, `firstOfYear` | Whether this is the installation's first ping of the current month and year. |

Pings carry **no install ID**. Because each installation sends one ping per week, weekly ping totals represent weekly active installations, and the `firstOfMonth` / `firstOfYear` flags allow exact monthly and yearly active counts. The server stores only aggregate counters and discards individual pings.

Locally, the client stores only what is required to populate those fields: `count.json` (last pinged month and year) and an empty `count/week-<n>` marker file for the current week. Marker files are created with exclusive creation flags so concurrent Studio processes never emit duplicate weekly pings.

## Reports (level 2 and above)

Every crash and session report includes an **origin** block:

| Field | Description |
| --- | --- |
| `id` | Random report ID used for deduplication. |
| `install` | Random 128-bit ID generated when the level first reaches **Crashes**. Lowering the level below **Crashes** deletes it; **Settings → Privacy > Reset** replaces it with a new ID. Used only to correlate reports from the same machine. |
| `session` | Random per-process ID shared between a session report and any crash report from that process. |
| `product` | `studio`, version, engine commit hash, `debug`/`release`, and prerelease channel. |
| `surface` | Studio process role: `home`, `editor`, or `playtest`. |
| `system` | OS and version, CPU architecture, CPU model and logical thread count, RAM (MB), GPU name, PCI vendor/device IDs, graphics backend, adapter type, driver version, and display resolution and scale factor. |
| `language` | Active project gameplay language (`astra` or `rust`), needed to interpret `script` frame stages and game-code crashes. |

A **crash** report (level 2) adds:

| Field | Description |
| --- | --- |
| `cause` | `panic` (Rust panic), `native` (OS signal such as SIGSEGV), `fatal` (unrecoverable window/runtime error), or `hang` (see [Hangs](#hangs)). |
| `occurredAt` | Timestamp rounded to the second. |
| `message`, `location`, `thread` | First line of the panic message, source location, and thread name. |
| `backtrace` | Up to 64 frames with function names and engine source lines, stripped of symbol hashes and panic runtime frames. Released Studio binaries ship stripped of debug info (retaining `.symtab` function names without file/line numbers), so the server re-symbolicates from `stack`. Frames outside the Studio binary record only the module filename and offset (`libnvidia-glcore.so.590.48 +0x1a2b3c`), never directory paths; non-Asterune, non-system/driver libraries (such as game libraries) are labeled `other`. |
| `stack` | Up to 64 module-relative addresses (`{"module": "asterune-studio", "offset": 1715004}`), with no directory paths. Third-party/game modules are labeled `other`, and frames outside any mapped module are sent empty. |
| `symbols` | Build ID of the Studio executable (`{"module": "asterune-studio", "id": "1f24f8…"}`): GNU build ID on Linux, Mach-O UUID on macOS, or PDB GUID and age on Windows. The server resolves `stack` using debug symbols uploaded by the release workflow (see [Symbols](#symbols)). |
| `log` | Last 60 log lines preceding the crash, excluding script output (see [Log lines](#log-lines)). |
| `context.activity` | Active high-level operation: `opening` (a project), `saving`, `playtesting` (editor while building or running a playtest), or `playing` (playtest game process). |
| `context.recent` | Last 10 built-in commands executed, oldest first, each paired with elapsed seconds before the crash (for example, `command:file.save`). Plugin commands are never recorded. |

If the panic location is outside the engine's crates and dependencies, the panic came from a Rust game's own code: `message` is replaced by a fixed phrase, `thread` is dropped, and frames with a source location outside the engine are sent as `(game code)`. In the remaining frames, type arguments from crates other than Rust's own, the engine's, and the backtrace's dependencies are sent as `(other crate)`. Without line information, a Rust game's function names remain in the backtrace.

### Log lines

Engine log messages can contain names chosen by the user, including inside nested errors, so a log line is sent as its level, area, and the source location of the log statement (`ERROR engine.app.state: crates/engine/src/app/state/place_change.rs:239`) instead of its text. Only the graphics device and headset areas listed in `SENT_IN_FULL` (`crates/telemetry/src/crash.rs`) send their sanitized text. Add an area to that list only if none of its messages can contain a user-chosen name.

### Hangs

A **hang** is recorded as a crash report with `cause = "hang"`. A watchdog thread triggers when the main thread does not return to its event loop for 5 seconds. Intervals waiting on user input (file dialogs, message boxes, or a paused script debugger) are excluded. On Windows, initial renderer construction is also excluded for up to two minutes while the main thread pumps window messages.

- On Linux and macOS, the watchdog signals the main thread; the signal handler walks the stack into a fixed buffer, and the watchdog resolves symbols afterward.
- On 64-bit x86 Windows, the watchdog suspends the main thread, copies its registers and live stack region, resumes the thread immediately, and unwinds the copy so no lock-taking code executes while the thread is suspended.
- On Windows on Arm, hangs are reported without a stack trace.

Each process sends at most 3 hang reports. At level 3, hang occurrences and total recovery duration are also recorded in `timings.hang`.

### Native crashes

Native crashes (segmentation faults, illegal instructions, aborts, and unhandled Windows exceptions) are caught by a low-level handler that cannot resolve symbols safely. It writes the faulting instruction address, return addresses (`frame 0x…`), and loaded module mappings (`/proc/self/maps` executable and base mappings on Linux; `image 0x… <path>` on macOS and Windows) to the local crash log. None of this raw memory map is transmitted.

Because unwinding a corrupted stack can fault again, Linux and macOS fork a child process to perform the stack walk, and Windows opens the crash dialog before walking so the dialog appears even if unwinding fails. On the next launch, Studio parses the crash log, converts raw addresses into module offsets, and resolves Studio executable frames using the current binary's symbols if the build matches (same version, commit, and profile, and not rebuilt since the crash); otherwise frames remain module offsets for server-side symbolication.

### Symbols

Release binaries ship stripped of debug info. `engine/scripts/package.mjs` splits debug symbols into `asterune-symbols-<version>-<target>` archives attached to the GitHub release: `.tar.zst` on Linux (`<build id>/asterune-studio.debug`) and macOS (`.dSYM`), and `.zip` on Windows (`.pdb`). The release workflow uploads the Linux and macOS archives to the telemetry server. The server indexes symbol packages by build ID and symbolicates incoming crash `stack` entries, including inlined frames, filenames, and line numbers. Server-side Windows PDB symbolication is not implemented yet; Windows crash reports retain the symbol names resolved locally by Studio.

## Session reports (level 3)

A **session** report adds:

| Field | Description |
| --- | --- |
| `day`, `seconds`, `end` | UTC start date (without time of day), session duration in seconds, and termination status (clean exit, crashed, or lost/killed). |
| `milestones` | Elapsed seconds from startup to `firstFrame` and `projectOpen`. |
| `timings` | Count, cumulative time, and worst-case duration for `projectOpen`, `save`, and `hang`. |
| `frames` | Total frames rendered plus fixed-bucket histograms (1 to 1,000 ms) of main-thread frame work and GPU time (where supported). |
| `frames.stages` | Per-stage breakdown sampled on 1 of every 60 frames (`script`, `layout`, `render`, `physics`, etc.), recording sample counts and total milliseconds for the 31 largest stages and aggregating the remainder under `other`. |
| `frames.hitches` | Counts of frames exceeding 50, 100, 250, and 1,000 ms, plus the 16 worst hitches (timestamp into session, duration, top 6 stages, and `context.activity`). |
| `scene` | Peak scene size observed (instances, parts, and entities), each rounded up to a power of two. |
| `peakMemoryMb` | Peak resident memory usage of the process. |
| `graphics` | `quality`, `antiAliasing`, `vsync`, and `renderScale`. |
| `counters` | `gpuErrors` (GPU validation errors) and `deviceLost` (GPU device-loss recoveries). |
| `log` | Up to 60 most frequent engine warnings and errors with occurrence counts, excluding script output (see [Log lines](#log-lines)). |

Command IDs and activity names must come from fixed allowlists and contain 1 to 64 characters from `A–Z a–z 0–9 . _ : -`. Any other value is dropped by the client and rejected by the server so user-entered strings cannot enter reports.

### Excluded metrics

The following fields are intentionally omitted because they do not aid bug or performance investigation: installation age, selected telemetry level, time of day Studio is used, per-command usage counts, project template, Studio UI language and theme, display refresh rate (frame timing excludes display wait), and playtest count per session.

### Never collected

- Project, place, script, asset, or file names and contents.
- Filesystem paths. All paths are scrubbed to `<path>` preserving only the file extension, except paths inside engine sources (`crates/…`, `.cargo/registry/…`, `/rustc/…`), which keep their relative suffix.
- URLs, email addresses, project file names, and quoted substrings in messages (replaced with `<url>`, `<email>`, `<file>`, and `"…"`).
- Account names, hostnames, and IP addresses (the server uses IPs transiently for rate limiting and never persists them).
- Script output, keystrokes, text entered into Studio, and screen contents.
- Plugin names and plugin command IDs.

Sanitization rules are implemented and unit-tested in `crates/telemetry/src/sanitize.rs`. They apply to crash messages too, which are sent as text: an engine panic or fatal error must quote any user-chosen name it includes.

## Local storage

Telemetry files are stored under Studio's state directory in `telemetry/`:

| Path | Purpose |
| --- | --- |
| `count.json`, `count/week-<n>` | Deduplication state for weekly pings. |
| `install` | Random install ID (level 2 and above). |
| `outbox/*.json` | Pretty-printed JSON reports and pings queued for upload. **Settings → Privacy > Show reports** opens this directory for inspection. Capped at 256 files, 32 MB, and 30 days retention. |
| `pending/<session>.json` | Running session snapshot updated once per minute. If the process terminates unexpectedly, the next launch submits it as `crashed` (if a matching crash report exists) or `lost`. |
| `context/<session>.json` | Current `activity`, recent commands, and project language (level 2 and above), updated on change. Used by the next launch to attach context to native crash logs written by signal handlers. Removed on clean exit, after crash submission, or after 7 days. |
| `sent-crashes.json` | Record of crash logs already queued into the outbox. |
| `forget` | Previous install IDs pending server deletion after **Reset**. |

Crash reports are built from Studio's crash logs (`crash-*.log` in the logs directory). A crash log is eligible for telemetry only if its header includes `telemetry <session> <surface> <profile>`. The crash timestamp comes from the file modification time (native crash logs are named at process startup). That header line is written only when `telemetry.level` is at least **Crashes**, so crashes recorded while crash reporting was disabled are never uploaded even if telemetry is enabled later.

## Lowering the level and resetting data

Lowering `telemetry.level` immediately deletes local state for higher levels:

- Below **Performance**: clears in-memory session metrics, `pending/<session>.json`, and queued session reports in `outbox/`.
- Below **Crashes**: deletes `install`, pending sessions, `context/` files, and all queued reports in `outbox/` except weekly pings; stops the hang watchdog.
- **Off**: also clears `outbox/` and weekly count state, and immediately disables counting in the running process.

Lowering the level affects only local files. Previously uploaded reports remain on the server until explicitly reset.

Clicking **Settings → Privacy > Reset** generates a new install ID, clears queued reports from `outbox/`, and queues `DELETE /v1/installs/<id>` for the previous ID (retried with the same backoff as report uploads until confirmed). On confirmation, the server deletes:

- all raw reports tied to that install ID;
- the per-install active-day records.

Anonymous daily and weekly aggregate totals are retained because they cannot be traced back to an installation.

## Upload behavior

A background worker thread in each process uploads outbox files oldest-first to `POST https://telemetry.asterune.com/v1/reports` and checks hourly whether a weekly ping is due. Each payload is a zstd-compressed JSON document (maximum 512 KB uncompressed). HTTP responses control retry behavior:

- **2xx or 409** (already stored): delete the local file.
- **408, 429, 5xx**, or network error: retain and retry with exponential backoff (30 seconds, doubling up to 30 minutes).
- **Other 4xx responses**: drop the file and log a warning.

## Update checks

Update checks are separate from telemetry and are not governed by `telemetry.level`. They are enabled by default, configurable in **Settings → Updates** and first-run setup, and can be disabled via `ASTERUNE_UPDATES=off` or a machine policy file (see [Updates](../guides/updates.md#privacy)). Update checks are documented here because the update server maintains aggregate check counts.

Each check fetches the channel manifest from `updates.asterune.com` and transmits only the running version, OS, and CPU architecture. Checks omit the install ID, install age, and first-run flag. The service does not store IP addresses. The first scheduled check of each UTC day includes `count=d`, the first of each week `count=dw`, and the first of each month `count=dwm`. The server counts only flagged checks so each installation is counted once per day, week, and month without unique identifiers. Manual **Check now** requests and CLI checks omit these flags. Last-counted periods are stored locally in `updates.json` alongside other update state and are never sent.

## Environment variables

| Variable | Effect |
| --- | --- |
| `ASTERUNE_TELEMETRY=off` | Disables all telemetry collection and uploads regardless of settings (also accepts `0`, `false`, `no`). Reflected in **Settings → Privacy**. |
| `ASTERUNE_TELEMETRY_URL` | Overrides the upload endpoint (for example, `http://127.0.0.1:8080` for local testing). |

Tests never transmit telemetry: when no state directory is configured, telemetry storage is unset and the client operates as a no-op.

## Adding new telemetry fields

1. Add the field in `crates/telemetry/src/schema.rs`. Adding an optional field keeps `SCHEMA` unchanged; breaking changes must increment `SCHEMA`, and the server must support both versions until older clients age out.
2. Record the metric via the client API at the relevant instrumentation point: `milestone`, `timing`, `count`, `tally`, `graphics`, `frame` (level 3); `command`, `set_activity`/`during`, `set_language` (level 2). Event loops call `busy` and `idle`, and user-blocked waits use `waiting`. Gate collection on the appropriate telemetry level.
3. Verify the field directly helps diagnose a bug, crash, freeze, or performance issue; omit it otherwise.
4. Document the field in this file. If it changes user-visible behavior for a level, also update the level description and **What this level sends** rows in **Settings → Privacy** and first-run setup.
