# Linux desktop entries

Freedesktop metadata that is not tied to one package format.

Studio's entry here is the one a build run out of the repository installs.
Packaged builds write their own, one per channel (`com.asterune.Studio`,
`….Studio.Beta`, `….Studio.Nightly`): `engine/scripts/package.mjs` puts it in
the tarball (with `install-desktop-entry.sh`), the AppImage, the deb and the
rpm, and `../flatpak/studio.yml.in` in the Flatpak. Stable releases use the
plain icon from `../icons/`, and everything else the striped `devel` one.

## Why the entry exists at all

A Wayland toplevel carries no icon. A taskbar resolves one by taking the
surface's `app_id`, looking it up as a desktop entry of that name, and reading
its `Icon=` key, so a window whose id matches no installed entry gets the
compositor's fallback, which on Plasma is the Wayland logo. The two halves have
to agree:

- the id, set on the window in
  `crates/engine/src/app/window_chrome.rs`
  (`APP_ID` for the client, `STUDIO_APP_ID` for the editor), and
- an entry installed under exactly that name, with the icon beside it in
  `hicolor`.

X11 and Windows work the other way around: they read pixels from the window
(via `with_window_icon`), so both are set in either case.

## A build run out of the repo

Nothing installs these for a `cargo run` or a `target/debug` binary, so such a
window has no icon until the entries are on the system:

```bash
node engine/scripts/install-desktop-entries.mjs
```

It writes Studio's entry and icon under `$XDG_DATA_HOME` (usually
`~/.local/share`) and refreshes the desktop and icon caches. `--uninstall`
takes them back off. Windows that are already open keep the icon they started
with; reopen them.
