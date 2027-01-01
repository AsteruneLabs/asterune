# Capabilities

**Project Settings → Capabilities** controls which external resources client scripts can access. These include window controls, files, the clipboard, networking, subprocesses, native modules, and store platforms. Studio saves your choices in `app.capabilities` in `asterune.json` and copies them to the player manifest on export. The installed player enforces that manifest. Servers, packages, and server-sent scripts cannot grant additional access.

```json
"app": {
  "capabilities": {
    "allowed": ["window", "saves", "filePickers", "clipboardWrite", "openUrl", "rawFiles", "gamePlatform", "clientHttp"],
    "allowedHosts": ["api.example.com", "*.cdn.example.com"],
    "fileQuota": 1073741824
  }
}
```

## Project trust

Desktop Studio trusts projects it creates. For other projects, review the source before enabling **Project Settings → Capabilities → Trust this project**. Studio saves this choice on the current computer, outside the project.

[Sharing a project](collaborate.md) lets every member change code that runs on your computer, so Studio asks you to trust the project again once it is shared.

Until you trust a project, Studio blocks Rust builds, checks, and analysis because they can run build scripts and procedural macros. It also blocks native module loading. During an untrusted playtest, on the desktop or a paired device, project scripts cannot use shipped-tier capabilities or access private network addresses over HTTP. Trusting a project still leaves its capability settings in effect.

## Capability tiers

Because clients execute Astra scripts sent by a server alongside scripts bundled in the export, each capability belongs to one of two tiers:

- Game tier: Any client script may use the capability, including scripts sent by a server.
- Shipped tier: Only scripts bundled at export time may use the capability. Export compiles every script and records its bytecode hash in `shippedScripts` in the player manifest; any script whose hash is not present is rejected even when the capability is enabled.

| Capability | Key | Tier | Default | Access granted |
|---|---|---|---|---|
| `Window` | `window` | game | on | `Window` writes: title, mode, size, position, icon, cursor image ([Window](window.md)) |
| `Saves` | `saves` | game | on | `Files.Saves`, `Files.Cache`, `Files.Game`, `Files.Temp`, and `@asterune/saves` ([Files](files.md)) |
| `FilePickers` | `filePickers` | game | on | `Files:PickOpenAsync`, `PickSaveAsync`, `PickFolderAsync` (access limited to user-selected paths) |
| `ClipboardWrite` | `clipboardWrite` | game | on | `OS:SetClipboard` |
| `OpenUrl` | `openUrl` | game | on | `OS:OpenUrl` (`http`, `https`, `mailto`; user confirms each prompt) |
| `ClientHttp` | `clientHttp` | game to `allowedHosts`, shipped to any host | off | `Http` from a client ([HTTP and WebSockets](http.md)) |
| `RawFiles` | `rawFiles` | shipped | on | Arbitrary paths (`Files:Path("/home/...")`), `Files.Home`, `Documents`, `Desktop`, `Downloads`, dropped file paths |
| `ClipboardRead` | `clipboardRead` | shipped | off | `OS:GetClipboardAsync` |
| `Sockets` | `sockets` | shipped | off | `Sockets`: UDP and TCP ([System services](system.md#sockets)) |
| `Process` | `process` | shipped | off | `OS:RunAsync` |
| `NativeModules` | `nativeModules` | shipped | off | `require("@native/...")` ([Native modules](native-modules.md)) |
| `GamePlatform` | `gamePlatform` | shipped | on | `GamePlatform`: achievements, rich presence, store overlay ([System services](system.md#store-platforms)) |

`RawFiles` and `GamePlatform` default to enabled because they are shipped-tier: bundled game scripts can access files and store APIs like any desktop application, while server-sent scripts remain blocked.

`fileQuota` (default 1 GiB) sets the maximum size for each of `Files.Saves` and `Files.Cache`.

## Access denied

A rejected call names the missing capability and where to enable it, or explains why the calling script is ineligible:

```
Files.Saves: the game does not allow Saves (Project Settings → Capabilities)
Sockets:BindUdp: Client/Chat is not code the game shipped, and only shipped code may use Sockets
Http:Request: evil.example is not one of the game's allowed hosts, and Client/Net is not code the game shipped (Project Settings → Capabilities → Allowed hosts)
```

## Runtime capability sources

- The exported player reads `capabilities` and `shippedScripts` from its manifest.
- Trusted Studio playtests and development runs (`asterune run`, `asterune play`) use the project's capabilities. Development commands do not ask for project trust, so run them only on projects you trust. Both treat all scripts as shipped, including scripts sent dynamically by a server; exported players verify script hashes.
- Dedicated servers grant every capability because the operator owns and hosts the code.
- Engine code, built-in core scripts, Studio, and plugins are exempt from game capability checks. Project-authored scripts still require capabilities when they run under `EngineUI`.
- Native Rust code has full `std` access outside game capability checks. Rust APIs (`scene.files()`, `scene.sockets()`, and similar) still enforce quotas and per-request limits.
