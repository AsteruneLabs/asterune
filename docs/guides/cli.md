# The `asterune` command

`asterune` creates, builds, runs, tests, and validates games from the terminal without opening a window. It exposes the same **Play**, **Export**, and project workflows as Studio for use in shells, scripts, and CI. It is a separate download from Studio (see [Install](../start/install.md#install-the-asterune-cli)); see [Building the CLI](../technical/deployment-builds.md#command-line) for source builds.

```sh
asterune                    # inspect the current project and see suggested commands
asterune new                # interactively choose a name, language, and template
asterune run --watch        # run the game and rebuild/restart from a snapshot on save
asterune test               # run project tests across all roles
asterune check              # validate project files and check builds for all roles
asterune doctor             # inspect local toolchain and cross-build readiness
asterune help <command>     # show options and examples for a command
```

## Project discovery

Commands operate on the nearest ancestor directory containing an `asterune.json` file (similar to how Cargo locates `Cargo.toml`). To target a different project, pass its directory as an argument (`asterune build path/to/game`), pass `--dir`, or use `-C` to run as if started in that directory.

## Commands

| Category | Commands |
|---|---|
| **Create** | `new` (prompts interactively when no path is given in a terminal), `templates` |
| **Develop** | `run`, `build`, `check`, `test`, `fmt` |
| **Project** | `info`, `config`, `modules`, `package`, `shaders` |
| **Ship** | `export` (Studio's exporter; run `asterune export --help` for flags) |
| **Git** | `init-git`, `merge-driver` |
| **Tools** | `doctor`, `clean`, `update`, `completions`, `help` |

Running `config`, `modules`, `package`, or `shaders` without a subcommand defaults to `list` (for example, `asterune config` runs `asterune config list`). Common aliases are available: `b` (`build`), `t` (`test`), `play` (`run`), `status` (`info`), and `ls` / `rm` within subcommands.

Mistyped commands, subcommands, flags, or values suggest the closest match (for example, `asterune biuld` suggests `asterune build`), and usage errors exit with code `2`.

## Development workflow

`asterune run --watch` builds a single role (`offline` by default unless `--role` is passed), launches it, and rebuilds in the background whenever project files are saved. If a rebuild fails, the running game continues uninterrupted. If it succeeds, the CLI captures a runtime snapshot and restarts the game from that state. In an interactive terminal, press `r` to trigger a rebuild immediately, `q` to quit, or `Ctrl+C` to stop the game and watcher and print the total runtime.

`asterune check` validates project data before building.

- Missing materials produce a warning. When a scene refers to an undefined `MaterialVariant`, affected objects use their base material or their own `Surface`.
- Script compilation errors, invalid component definitions, and unreadable component values block startup. Diagnostics include paths, line numbers for compilation failures, and field names for unreadable values. Obsolete fields and undefined components produce warnings. In Rust projects, `check` validates Astra scripts and the Rust build validates Rust components.
- The command lists unreferenced blobs, including meshes and other binary data. `asterune check --prune` deletes them unless Studio has the project open, since unsaved edits may reference blobs. Save history and recovery copies also count as references.
- The command lists unused assets and their sizes. It checks scenes, scripts, texture graphs, the manifest, and blobs for URIs (`asset://Images/a.png`), paths, and `Assets` module identifiers. A prefix such as `"asset://Images/icons/" .. name` marks all matching paths as used. For unused assets, `--prune` deletes only content-addressed images under `Images/imported/` that model imports can recreate. Other files stay on disk because scripts can construct paths dynamically.

While Cargo compiles during `build`, `check`, and `test`, the CLI updates a single status line showing completed units out of total units, the crate currently compiling, and elapsed time. Compiler warnings and errors print in full above the status line. If Cargo itself fails (such as an unresolvable lockfile or unreachable registry), its final error lines are printed. Each role finishes with a summary line reporting whether it was built or up to date, elapsed time, binary path, and binary size.

`asterune test` prints each test as it finishes, followed by all failures (including panic location and message) and final pass/fail counts.

## Output

In an interactive terminal, output uses colored sections, aligned tables, and a live progress line. When piped or redirected to a log file, ANSI escape codes and line redraws are omitted and table widths are not truncated. Data (lists, tables, values, JSON) goes to `stdout` and status output (progress, summaries, hints) goes to `stderr`, so `asterune config get Physics.Gravity` writes only the value to `stdout`.

| Option | Description |
|---|---|
| `-C <dir>` | Run as if started in `<dir>` |
| `--color auto\|always\|never` | Control ANSI color output (`auto` enables color on terminals; respects `NO_COLOR` and `CLICOLOR_FORCE`) |
| `-q`, `--quiet` | Print only results and errors, suppressing progress, headers, and hints |
| `-v`, `--verbose` | Stream raw Cargo output without the compact progress line; `test` also prints test binary output |

Colors default to a dark terminal theme matching Studio. Light terminals that set `COLORFGBG` are detected automatically; otherwise set `ASTERUNE_THEME=light`. Truecolor terminals receive exact colors, with automatic fallback to 256- or 16-color palettes.

`--json` is supported on `build`, `check`, `test`, `info`, `doctor`, `templates`, `version`, `modules list`, `modules template`, and `shaders list`. It emits machine-readable JSON without progress output for scripts and CI. `build`, `check`, and `test` stream newline-delimited JSON objects (`{"kind":"diagnostic",...}`, `{"kind":"built",...}`, `{"kind":"test",...}`).

Exit codes:

- `0`: Success
- `1`: Command failed (build error, test failure, or project validation error)
- `2`: Invalid CLI usage
- `130`: Interactive prompt canceled

## Shell completions

`asterune completions <shell>` generates completion scripts for `bash`, `zsh`, `fish`, and `powershell`. Completions query `asterune` dynamically so commands, flags, templates, roles, targets, modules, settings, shaders, project packages, and active sessions stay in sync with the installed CLI.

```sh
echo 'eval "$(asterune completions bash)"' >> ~/.bashrc
asterune completions zsh > "${fpath[1]}/_asterune"
asterune completions fish > ~/.config/fish/completions/asterune.fish
asterune completions powershell >> $PROFILE
```

## `doctor`

`asterune doctor` checks the local environment and current project:

- Rust toolchain (`cargo`, `rustc`, `rustup`)
- Asterune SDK and shared build cache
- Studio exporter
- Cross-compilation targets (prerequisites for `--target windows-x86_64` and other platforms)
- Android NDK
- Git and the project merge driver
- Inside a project: composition, scenes, settings, and lockfile

Missing components include instructions for installing or fixing them. Cross-compilation toolchains, Android, and Studio are optional; `doctor` fails only if the Rust toolchain or SDK is missing, or if the current project cannot be read.

## `clean`

`asterune clean` deletes regenerable project artifacts: caches (`.asterune/cache`) and run directories (`.asterune/run`). Pass `--builds` to also remove generated build roots (`.asterune/build`), which are recreated on the next build. Version history, per-user state in `.asterune/`, and the shared SDK build cache are never touched. Use `--dry-run` to preview what would be deleted.

## GitHub Actions

The [`setup-asterune`](https://github.com/AsteruneLabs/setup-asterune) action installs the command and, when asked, the export templates:

```yaml
- uses: actions/checkout@v7
- uses: AsteruneLabs/setup-asterune@v1
  with:
    version: stable
    templates: linux-x86_64 windows-x86_64

- run: asterune export --target linux-x86_64 --out dist
```
