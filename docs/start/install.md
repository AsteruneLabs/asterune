# Install Asterune

Asterune Studio runs on Windows, macOS, and Linux. Download an installer from [asterune.com/download](https://asterune.com/download/) or [GitHub Releases](https://github.com/AsteruneLabs/asterune/releases).

## Downloads

| Platform | Package |
| --- | --- |
| Windows (x86_64) | `setup.exe` installer |
| macOS (Apple Silicon) | `macos-aarch64.dmg` disk image |
| macOS (Intel) | `macos-x86_64.dmg` disk image |
| Linux (x86_64) | AppImage or Flatpak bundle |

Installers are not yet code-signed, so Windows and macOS display a security prompt on first launch:

- **Windows:** Select **More info**, then **Run anyway**.
- **macOS:** Open **System Settings → Privacy & Security** and select **Open Anyway**.

## Launch Studio

Studio opens to the Home window. Select **New Project** to create a project, or **Open** to load an existing one.

If you plan to write gameplay in Rust, install the [Rust toolchain](https://rustup.rs/) as well. The engine source that Rust games compile against is built into Studio and the CLI.

## Install the `asterune` CLI

The `asterune` command is a separate download: `asterune-cli-<version>-<platform>` on [GitHub Releases](https://github.com/AsteruneLabs/asterune/releases). Extract it, move `asterune` to a folder on your `PATH`, and verify it:

```sh
asterune version
asterune doctor    # checks the tools needed to build games
```

See [The `asterune` CLI](../guides/cli.md) for available commands and shell completions.

## Release channels

| Channel | Description |
| --- | --- |
| Stable | Tested releases recommended for production projects. |
| Beta | Pre-release builds of the upcoming release. |
| Nightly | Automated builds from `main` whenever new commits land. |

Each channel installs as a separate application, so multiple channels can coexist side by side. Studio checks for updates and installs them on request. See [Updates](../guides/updates.md).

## Build from source

To contribute to the engine or run on a platform without prebuilt binaries, [build from source](https://github.com/AsteruneLabs/asterune#build-from-source).
