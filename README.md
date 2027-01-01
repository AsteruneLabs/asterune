<div align="center">
  <img src="engine/assets/branding/asterune-256.png" width="84" height="84" alt="">
  <h1>Asterune</h1>
  <p>
    <a href="docs/README.md">Documentation</a> ·
    <a href="CONTRIBUTING.md">Contributing</a> ·
    <a href="LICENSE.md">MIT license</a>
  </p>
</div>

Asterune is an open-source 3D game engine written in Rust. It comes with
Asterune Studio, a visual editor for building and testing games for desktop
and the web.

You can write gameplay in [Rust](docs/guides/rust-games.md) or [Astra](docs/guides/astra.md),
a typed dialect of Luau. Studio and the command line work with the same
[project files](docs/guides/projects-in-git.md), so you can switch between them
as you work.

## Get Asterune Studio

Asterune Studio runs on **Windows, macOS and Linux**. Check
[asterune.com](https://asterune.com/download) for downloads or visit
[GitHub Releases](https://github.com/AsteruneLabs/asterune/releases).

On GitHub, open **Assets** under the latest release and look for a file
that starts with `Asterune-Studio`.

| Platform | Download |
| --- | --- |
| Windows (64-bit Intel or AMD) | The `setup.exe` installer |
| Mac with Apple silicon | The `macos-aarch64.dmg` disk image |
| Mac with an Intel processor | The `macos-x86_64.dmg` disk image |
| Linux (64-bit Intel or AMD) | The AppImage or Flatpak bundle |

Once you've installed Studio, open it and choose **New Project**.
The [developer guides](docs/guides/README.md) will help you get started with your first game.

## Build from source

Install [Rust](https://rustup.rs/) and the [build dependencies for your platform](CONTRIBUTING.md#build-setup).
Then run this command from the repository root to build and launch Studio.

```sh
cargo run --locked -p asterune-studio --bin asterune-studio
```

## Contributing

See the [contributing guide](CONTRIBUTING.md) for how to report a bug,
propose a change or submit a pull request.

Please [report security vulnerabilities privately](SECURITY.md).
