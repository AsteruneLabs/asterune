# Exporting a game

Studio bundles a standalone player or dedicated server with your game and its assets. The exported directory runs without Studio.

In Studio, open **File → Export** to configure exports across six tabs:
- **Build**: Configuration, targets, and output path.
- **Platforms**: Player templates and archive formats.
- **Protection**: Encryption, script compilation, and multiplayer mode.
- **Content**: Asset cooking options.
- **Signing**: Code-signing configurations.
- **History**: Previous exports in the destination folder.

The Export footer runs preflight checks in the background as options change and indicates whether the build is ready.

## Quick start

With Studio on your `PATH`, check the installed templates and export a Linux client:

```sh
asterune-studio templates
asterune-studio export ./my-game ./out --profile linux-release
```

To build your own templates, see [Player templates](../technical/deployment-builds.md#player-templates).

Supported target keys:

| Target key | Output |
| --- | --- |
| `windows-x86_64` | Windows executable |
| `linux-x86_64` | Linux executable |
| `macos-aarch64` | macOS `.app` bundle for Apple Silicon |
| `macos-x86_64` | macOS `.app` bundle for Intel |
| `web` | Static web bundle for WebGPU browsers ([Web](#web)) |

`--target` accepts a comma-separated list or `all`. Requesting a target without a usable template fails unless `--allow-partial` is passed. With neither `--profile` nor `--target`, Studio exports every target that has a usable template.

A Linux shipping client export produces:

```text
out/
  MyGame-linux-x86_64/
    MyGame                         player binary, named after the game
    MyGame.astv                    sealed volume containing game data, assets, and icon
  MyGame-linux-x86_64.tar.zst      archive (when configured by the profile)
  BuildInfo/
    MyGame-linux-x86_64.build.json
    symbols/MyGame-linux-x86_64/   debug symbols for crash symbolication
```

- **Windows**: Produces `MyGame.exe`, `MyGame.astv`, and `dxcompiler.dll`, with the game icon and version metadata embedded in the executable for Explorer and Task Manager.
- **macOS**: Produces `MyGame.app` with the volume placed in `Contents/Resources/`.
- **Single executable (`--embed`)**: Appends the `.astv` volume directly to the Windows or Linux executable so the build ships as a single file. On Windows, keep `dxcompiler.dll` beside the executable: without it, the game cannot start on PCs that have no Vulkan driver.

Distribute the target folder (or `.app` bundle) intact. Keep `BuildInfo/` internal; do not ship it to players.

At runtime, the player discovers its volume embedded in the executable, adjacent to the executable under its own name, or in macOS `Contents/Resources/`, regardless of working directory. Development and debug players also accept `--game <file>` and `--assets <dir>` for loose layouts. All players accept `--place <key>` (start scene key) and `--connect <host:port>`.

## Web

Exporting with `--target web` (or the **Web Release** profile) outputs a static directory suitable for any web host:

```text
MyGame-web/
  index.html                       editable host page
  icon.png
  game.astv                        game volume (sealed in Shipping builds)
  player/                          start.js, gzipped WebAssembly binary, and JS glue
    fonts/                         fallback script fonts loaded on demand
```

No special HTTP response headers or server logic are required. Opening `index.html` directly over `file://` may block asset loading; click **Open in browser** on the export result in Studio, or run:

```sh
asterune-studio serve ./out/MyGame-web
```

The default page renders a loading progress bar while downloading the game and compiling shaders, then displays the first frame. To embed a game into your own page, keep `player/` and `game.astv` and include:

```html
<canvas id="asterune" data-game="game.astv"></canvas>
<script type="module" src="player/start.js"></script>
```

To connect a web client to a [dedicated server](multiplayer.md#players-in-a-browser), pass player CLI flags as a JSON array in `data-arguments` (required for `online-client` exports):

```html
<canvas id="asterune" data-game="game.astv"
  data-arguments='["--connect", "play.example.com:27016"]'></canvas>
```

The `<canvas>` dispatches bubbling DOM events:
- `asterune:progress`: `{ part, loaded, total }` where `part` is `"player"`, `"game"`, or `"graphics"`.
- `asterune:started`
- `asterune:failed`: `{ why }`
- `asterune:ended`: fired when the game exits.

Saves and settings persist in browser storage scoped to the page's origin. Audio initializes on the visitor's first click or key press per browser autoplay rules.

Current web limitations:
- Astra games only; Rust games and projects using native modules are rejected.
- Web clients can join dedicated servers but cannot host listen servers.
- Requires WebGPU (no WebGL fallback and no ray tracing). GPUs exposing fewer than 47 textures or 10 storage buffers per shader stage (above WebGPU's 16 / 8 minimums) cannot run the player and display an error message.
- Video playback and VR are unsupported.
- `Window:SetIcon` is a no-op; the browser tab uses the page's favicon.
- Execution is single-threaded, so heavy scenes run slower than on desktop.

See [Web export tests](../technical/feature-tests.md#web-exports) for automated playback checks and [Player templates](../technical/deployment-builds.md#player-templates) for web build prerequisites.

## Configurations

| Configuration | Player template | Scripts | Volume | Allowed inputs |
| --- | --- | --- | --- | --- |
| **Debug** | Debug template | Original source | Open | Any game or loose files |
| **Development** | Release template | Bytecode with debug names | Open | Any game or loose files |
| **Shipping** | Release template | Bytecode with line numbers only | Sealed | Own volume only |

All built-in release profiles default to **Shipping**, as do custom profile entries unless `"configuration"` is specified. Override per build with `--configuration` or the Build tab tiles. Shipping builds also restrict the developer console to log viewing only; interactive Astra prompts are enabled only in Debug and Development builds.

Running `asterune-studio export` without a profile produces a local **Development** build with `"layout": "loose"` (unpacked manifest, game file, and `assets/`). Pass `--layout loose` for loose output on any non-shipping build.

## Protection

Shipping builds apply three protections:
- **Bytecode compilation**: Compiles every `Script`, `ModuleScript`, and `System` to Astra bytecode using runtime compiler options, retaining only line numbers for stack traces. Compilation errors abort the export. `ComponentDefinition` assets are data and keep their source.
- **Volume encryption**: Encrypts the `.astv` volume per block with XChaCha20-Poly1305 using the project key. Filenames, the table of contents, and block payloads are encrypted and authenticated so tampering is detected before execution.
- **Player binding**: Embeds a masked copy of the project key into the player binary's key slot. The player opens only its matching volume and rejects `--game`, `--assets`, or swapped volumes.

Setting `"network": "online-client"` (`--network online-client`) builds a dedicated-server client with server-only content stripped (excluding the `Server` service and all server-side `Script` and `System` instances), because the server streams gameplay state. Standalone clients retain server code to support offline play.

The first sealed export generates a project key at `.asterune/export.key`. Back up this file safely outside version control (`.asterune/` is ignored by Git): reusing the same key keeps unchanged sealed blocks deterministic across releases, minimizing binary patch sizes on storefronts. CI machines can provide the 64-hex-character key via `ASTERUNE_EXPORT_KEY`. Build reports record only the key fingerprint, never the key itself.

Volume sealing blocks casual inspection and generic ripping tools, but because the client binary must hold the key to decrypt its data, client-side protection cannot be absolute. Keep secrets and authoritative logic on dedicated servers.

## Cooking

Exports cook assets into runtime-optimized formats:

- **Textures**: Textures used strictly on 3D meshes and surfaces (`Renderable` and `MaterialVariant` maps) with dimensions divisible by 4 on both axes compress to BC7 with full mip chains. Images used by UI, decals, skies, lookup tables, or scripts remain uncompressed.
- **Audio**: WAV and FLAC assets transcode to Ogg Vorbis (default quality `0.6`, configurable via `"audioQuality"` in export profiles). Long audio tracks stream directly from the volume.
- **Materials**: Compiled into binary material packs ahead of time so startup skips image decoding, omitting source images.
- **Built-in materials**: Built-in materials (`Brick`, `Grass`, and others) package into `materials/library.astmat` with base settings for all materials and textures for every material referenced by scenes, terrain, scripts, or Rust code. Scripts indexing or iterating `Enum.Material`, or Rust code calling `Material::named` with a dynamic string, include all built-in textures. Dynamically concatenated string names omit textures unless statically discoverable.

Cooked artifacts cache under `.asterune/cook/` keyed by input digest so incremental exports recook only modified assets. Pass `--textures off` or `--audio off` (or toggle them on the Content tab) to skip transcoding. Volume builds automatically omit Studio-only metadata such as the asset index and hidden files.

### Baked materials

Enabling `--materials baked` (**Use baked materials** in Studio, or `"materials": "baked"` in a profile) optimizes exports for lower-end GPUs. Every `Object` with a completed [material bake](editor-tools.md#bakes) ships with its baked texture set, dropping its `MaterialVariant`, custom shader, source textures, and texture graph maps. Project files remain unchanged; bakes apply only to the scene they were generated in, and unbaked or orphaned bakes are ignored. The build report records the baked object count under `materialsBaked`, and `--cooking used` automatically includes the baked textures.

## Volumes

An Asterune volume (`.astv`) indexes files by path. It compresses each 256 KiB block independently with zstd so the player can stream and seek through video and long audio. Identical file payloads deduplicate blocks automatically. Volumes exceeding the split size spill into numbered companion files (`MyGame.001.astv`, `MyGame.002.astv`, and so on). The table of contents and footer reside at the end of the primary volume, enabling embedded single-executable discovery.

## Projects and profiles

Exporting a game packages all scenes, locked packages (code, scenes, and settings), and `settings.json` resolved for the target platform. Use `--scene <key>` to override the starting scene. The CLI exports saved files from disk; Studio's **File → Export** also includes unsaved changes open in the editor. See [games and scenes](games-and-places.md) for project structure.

```sh
asterune-studio export ./my-game --list-profiles
asterune-studio export ./my-game --write-profile
asterune-studio export ./my-game ./out --profile desktop-release
```

`--write-profile` generates `asterune.export.json` containing built-in profiles and signing templates (review existing configs before overwriting). Minimal custom profile example:

```json
{
  "formatVersion": 1,
  "profiles": {
    "linux-release": {
      "targets": ["linux-x86_64"],
      "output": "export",
      "cooking": "used",
      "package": ["tar.zst"]
    }
  }
}
```

Custom entries merge field by field over built-in profiles, and CLI flags override profile fields. Supported profile keys: `label`, `product` (`client` or `dedicated-server`), `targets`, `configuration` (`debug`, `development`, or `shipping`), `output` (relative to project root), `package`, `application`, `icon`, `cooking`, `serverAssets`, `features`, `signing`, `layout`, `encrypt`, `embed`, `network`, `textures`, `materials`, `audio`, and `audioQuality`. Legacy `"player": "debug"` entries still map to a Debug configuration.

`--cooking all` packages the entire asset library. `--cooking used` traces discoverable references: the generated `Assets` module itself does not count as referencing assets, while direct accesses (`Assets.Images.Logo`) mark that asset used, and string prefix expressions (`"asset://Images/rank_" .. level`) include every asset matching that prefix. Review cooking warnings for dynamically constructed paths before releasing. `--package zip,tar.zst` generates archives alongside the target folder; `--package none` disables archiving.

## Application identity, composition, and saves

A project's `asterune.json` defines application identity (`app`) and engine runtime composition (`runtime`):

```json
{
  "format": 1,
  "projectId": "4a55fc4d-fdd4-4ce4-8e29-7a6b4ee56f65",
  "name": "My Game",
  "app": {
    "id": "com.example.mygame",
    "displayName": "My Game",
    "version": "1.0.0",
    "vendor": "Example Studio",
    "localProfile": false,
    "localStorage": false
  },
  "runtime": {
    "format": 1,
    "sdk": "26.1",
    "language": "astra",
    "preset": "full"
  }
}
```

The `runtime` block is required. Projects missing or containing invalid `runtime` fields cannot play or export, and `doctor` reports required fixes. Studio writes `runtime` automatically for new projects:
- `language`: `"astra"` or `"rust"` (Rust projects also specify their gameplay crate in `gameplay`).
- `preset`: `"headless"`, `"basic-3d"`, `"standard-3d"`, or `"full"`.
- `modules`: adds or removes engine modules (for example, `{ "add": ["net-udp"], "remove": ["render-shadows"] }`).
- `targets`: per-role or per-platform module overrides.
- `shaders`: maps built-in shader overrides to project files.

Unknown fields, presets, modules, or target names are validation errors in `asterune.json`. Run `asterune modules list` and `asterune modules template <preset>` to inspect all available modules and presets.

Before playtesting or exporting, Studio scans every scene against the project's active modules:
- Missing behavioral modules (such as scripts without `astra`, `Movement` without `characters`, or constraints) block export and report the missing module.
- Missing visual or audio modules (particles, post-processing effects, sounds) produce warnings.
- Studio lists affected instances in the Problems pane without modifying the scene. Static scanning inspects scene contents and cannot detect classes instantiated dynamically by scripts.

`app.id` defines the save/settings namespace and macOS bundle identifier; keep it stable across renames. If omitted, the first export generates and persists an ID in `asterune.json`. CLI overrides include `--app-id`, `--app-name`, `--app-version`, `--vendor`, and `--icon`.

Without `--local-profile`, standalone players default to username `Player` and user ID `0`; `--local-profile` enables a persistent local profile. `--local-storage` enables persistent save storage isolated by `app.id`; without a storage provider, storage requests return `CapabilityUnavailable`.

## Capabilities, shipped scripts, native modules, and redistributables

- **Capabilities**: `app.capabilities` (**Project Settings → Capabilities**) copies into the player manifest and is enforced at runtime ([Capabilities](capabilities.md)). `app.rememberWindow` (true by default) controls whether the game restores its previous window placement ([Window](window.md)).
- **Shipped scripts**: Export compiles all project scripts and records their bytecode hashes in `shippedScripts` in the manifest. Only shipped scripts can access shipped-tier capabilities (`RawFiles`, `ClipboardRead`, `Sockets`, `Process`, `NativeModules`, `GamePlatform`); server-streamed scripts are denied them.
- **Native modules**: For Astra projects with native modules under `native/<name>/`, export builds each module for every target and copies shared libraries into `natives/` alongside the game, recording name, platform, filename, and SHA-256 hash in the client manifest (`natives`) or dedicated server `natives.json`. Libraries failing hash verification are rejected at load time ([Native modules](native-modules.md)). Preflight warns if native modules exist while `NativeModules` capability is disabled.
- **Redistributables**: Place third-party libraries required next to the client executable (such as Steam's `steam_api`; see [Shipping on Steam](system.md#shipping-on-steam)) under `redist/<target>/` (for example, `redist/windows-x86_64/`, `redist/linux-x86_64/`, `redist/macos-aarch64/`). Export copies that directory tree beside the matching target executable.

## License notices

Every export contains `asterune-licenses.txt`, in `Contents/Resources` on macOS and next to the game everywhere else. It holds Asterune's MIT license and the licenses of the third-party software and content built into the game, so leave it in the package you distribute. In a Rust game it also covers the crates the game adds. Each native module has its own `<module>.licenses.txt` in `natives/`.

The file covers what Asterune compiles. Add the notices for your own assets and for files in `redist/` yourself, for example under `redist/<target>/licenses/`.

## Reports, verification and signing

```sh
asterune-studio doctor ./my-game --json
asterune-studio verify ./out/BuildInfo/MyGame-linux-x86_64.build.json
```

`doctor` validates template compatibility, export profiles, application identity, server profiles, and signing prerequisites, exiting non-zero on failure without modifying the project. `verify` checks every exported file's size and SHA-256 digest against the build report (pass a relocated product directory as a second argument if moved).

Build reports record the build ID, engine and template versions, inputs, cooking decisions, signing results, archives, outputs, and warnings. Signing hooks execute on staged artifacts before final promotion. Define signing commands and `requires` environment variables under the `signing` section of `asterune.export.json` and reference them by name from a profile. Supported template placeholders: `${artifact}`, `${product}`, `${name}`, `${target}`, `${version}`, `${appId}`, `${buildId}`, and `${env:NAME}`. See the [signing runbook](../../engine/scripts/sign-and-notarize.md) for platform examples.

Exports stage outputs atomically before replacing existing builds. Outputs inside the project's assets directory, symlinked assets, and unsafe export names are rejected during preflight.

## Dedicated servers

```sh
asterune-studio templates --server
asterune-studio export ./my-game ./out --profile dedicated-server-linux
```

See [Server templates](../technical/deployment-builds.md#server-templates) for source builds.

Built-in server profiles are `dedicated-server-linux` and `dedicated-server-windows`. Dedicated server exports require a game project and output a `-server` directory containing the renamed server binary, `game.server.astg`, and `asterune.server.json` (with no player manifest or app bundle). By default, `serverAssets: "simulation"` omits client-only assets; set `"all"` if server scripts read them. See [Multiplayer](multiplayer.md) for server configuration and operation.

Linux server exports also generate a `Dockerfile` and `.dockerignore` based on `debian:trixie-slim`, running as a non-root user with a `/ready` health check and exposing ports `27015/udp` and `8080`:

```sh
docker build -t my-game-server out/my-game-server
docker run -p 27015:27015/udp -p 8080:8080 my-game-server
```

Asterune does not publish prebuilt server container images, and exported servers do not self-update. Servers must match client builds, so ship updated servers by re-exporting your game.

## Template compatibility

Studio searches for player templates in order: `ASTERUNE_PLAYER_TEMPLATES`, `player-templates/` adjacent to the Studio binary, and the workspace `target/<profile>/` directory for the host platform. Dedicated server exports search `ASTERUNE_SERVER_TEMPLATES` and `server-templates/`.

Each staged template includes an `asterune.template.json` descriptor recording target, product, profile, engine ABI, supported formats, features, and executable digest. Corrupt or incompatible templates are flagged as unusable, and host Cargo fallbacks are marked as unverified developer builds.

Packaged Studio installations also bundle built-in packages (`packages/`, or `ASTERUNE_BUNDLED_PACKAGES`) and material packs (`materials/`).

### Template presets

Astra games use prebuilt player templates and require no native toolchain. The `basic-3d` and `standard-3d` presets use smaller templates than `full`.

Run `asterune modules template <preset>` to inspect a preset's module list. Each template descriptor records its `preset` and compiled `modules`. At export time, Studio resolves the project's client composition from `runtime` and selects an exact match or the smallest staged template containing all required modules. Preflight warns about unused modules included in a larger fallback template. If no staged template covers the requested modules, the Platforms tab lists the missing module. Removing modules below the smallest published template does not reduce binary size without building a custom native binary.

Release templates compile with whole-program optimization, stripped paths, and debug symbols extracted to an adjacent `symbols/` directory (copied into each export's `BuildInfo/`). Descriptor `features` list `volume` (volume playback) and `key-slot` (sealed builds); older templates lacking these features trigger a rebuild warning during preflight.

For Android packaging, see [Mobile](mobile.md). For default in-game UI scripts and export behavior, see [Core UI](core-ui.md).
