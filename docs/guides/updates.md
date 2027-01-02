# Updates

Asterune publishes three release channels. You can install them side by side as separate applications.

| Channel | Application name | Version format | Description |
| --- | --- | --- | --- |
| Stable | Asterune Studio | `26.1.3` (displayed as `"26.1.3"`) | General releases from `main`, followed by patch updates. |
| Beta | Asterune Studio Beta | `26.2.0-beta.3` (displayed as `"26.2 Beta 3"`) | Pre-release builds cut from the upcoming release branch weeks before Stable. |
| Nightly | Asterune Studio Nightly | `26.2.0-nightly.20261206+a1b2c3d` (displayed as `"Nightly · 6 Dec · a1b2c3d"`) | Automated nightly builds of `main` whenever new commits pass checks. |

Version numbers follow `YY.R.P`: release branch year (`YY`), release number within that year (`R`), and patch number (`P`). Projects pin the `YY.R` SDK version (such as `"26.1"`), which patch releases never break. Local source builds report `26.2.0-dev` on the `dev` channel and do not check for updates.

Stable has a plain icon, and Beta and Nightly a striped one. Each channel has its own configuration directory (`Asterune Studio Beta` beside `Asterune Studio` in the OS config folder) and recent-projects list, while sharing the projects folder. Builds update only within their own channel; **Settings → Updates** links to download pages for other channels so switching between channels is always a separate install. A project can be open in only one Studio instance across all channels because project locks are stored in the Stable config directory.

## Studio update behavior

- Studio checks for updates 20 seconds after launch, every 2 hours while running, and on demand via **Check now** in **Settings → Updates**.
- When a newer release is available, the Inbox and Home show `"Asterune 26.1.3 is available"` with release notes and an **Update** button. Clicking **Update** downloads, verifies, and stages the new build beside the running installation, then prompts **Restart now** or **Later** (applying on next launch).
- Enabling **Download updates automatically** in **Settings → Updates** (off by default) stages updates automatically in the background so the Inbox prompts directly for restart.
- Studio never restarts automatically and never interrupts unsaved changes, playtests, or exports. **Restart now** prompts to save unsaved documents before quitting.
- Studio shows **What's new** once after an update.

### Rollback and crash recovery

**Settings → Updates → Roll back to 26.1.2** switches back to the previous installation kept on disk. Scheduled checks skip a rolled-back version until a newer release ships (**Check now** still offers it).

If a newly updated build crashes before a window stays open for 10 seconds across 3 consecutive user launches, the launcher automatically reverts to the previous build and displays a one-time notice. Switching between Home and a project counts as the same session, and CLI invocations (`asterune-studio mcp`, `export`, etc.) do not count. Running builds are never deleted to reclaim disk space.

### Withdrawn releases and staged rollouts

If the running version has been yanked, the Inbox explains why and offers either the fixed version or the latest non-withdrawn earlier release. If the target build cannot be applied in place (for example, when its minimum required version is newer than the current install), Studio links to its download page.

Releases may roll out incrementally to a percentage of installations. Each install generates a local number from `0` to `99` once and stores it locally without transmitting it. **Check now** bypasses staged rollout gating.

Studio offers to upgrade projects that use an older SDK (see [Projects and SDKs](#projects-and-sdks)). Projects from a newer SDK cannot open, and Home displays the required Asterune version.

### Installation formats

| Installation format | Update mechanism |
| --- | --- |
| Windows installer/zip, Linux `.tar.zst` / `.tar.gz` | Uses a launcher (`Asterune Studio.exe` / `asterune-studio`) alongside versioned build directories (`app-26.1.3/`, `app-26.1.2/`). Updates unpack into `app-<version>` and activate on next launch, keeping the previous directory for rollback. |
| macOS `.dmg` | After all Studio windows quit, a helper swaps in the new `.app` via atomic rename (restoring the old bundle on failure). The previous bundle is retained under `~/Library/Application Support/Asterune/previous/` (or `Asterune Beta/` / `Asterune Nightly/`). |
| Linux AppImage | Writes the new AppImage beside the running file and renames it into place, preserving the previous file as `….AppImage.previous`. |
| Flatpak, deb, rpm, AUR, winget, Scoop, Homebrew | Notifies that an update is available and names the package manager (for example, `"Update with Flatpak"`). Studio never modifies package-manager-owned files. |

Updates use **delta patches** when available: directory installs download only modified files (as `zstd` patches against existing files, or full files where needed), and AppImage updates download a single binary patch. If a delta is unavailable or fails to apply, Studio falls back to the full download.

Downloading and staging never modify running binaries, and interrupted downloads resume automatically. Multiple open Studio windows share update state so only one window downloads while the others see the staged result.

### Verification and trust

- Each channel manifest (listing available versions, artifact URLs, and SHA-256 hashes) is signed with Asterune's release key. Studio rejects manifests with invalid signatures, manifests older than 14 days, manifests older than one already accepted, or manifests from a different channel.
- Every downloaded file is verified against the manifest's SHA-256 hash before staging.
- Official releases use `updates.asterune.com` and an embedded public key. Local builds and forks disable updates by default. See [Update feeds](../technical/deployment-builds.md#update-feeds) to configure a custom feed.
- Installers are not yet code-signed, so Windows SmartScreen (**More info → Run anyway**) and macOS Gatekeeper (**System Settings → Privacy & Security → Open Anyway**) prompt once on initial download. Updater-downloaded binaries do not carry quarantine or Mark-of-the-Web flags and do not re-trigger SmartScreen or Gatekeeper. Until an Apple Developer ID signature is in place, macOS treats updated `.app` bundles as new binaries and re-prompts for permissions such as microphone access.

## Privacy

Scheduled update checks request the channel manifest:

```text
GET https://updates.asterune.com/channels/stable.json?version=26.1.2&os=linux&arch=x86_64[&count=d|dw|dwm]
```

Requests include only the running version, OS, and CPU architecture: no device ID, installation age, or first-run flag. The update service does not store IP addresses.

To measure active versions without telemetry identifiers, the first scheduled check per UTC day appends `count=d`, the first per week appends `count=dw`, and the first per month appends `count=dwm`. The server aggregates only flagged requests to count daily, weekly, and monthly active installs by version, OS, and architecture. Manual **Check now** requests, fallback requests to the GitHub Pages mirror, and CLI update checks are never flagged or counted. See [Update checks](../technical/telemetry.md#update-checks) for full counting details.

Local updater state is stored in `updates.json` inside the channel config directory (rollout bucket, last manifest timestamp, last counted day/week/month, and staged update metadata) and is never transmitted.

Disabling **Check for updates automatically** (via **Settings → Updates**, first-run setup, or `ASTERUNE_UPDATES=off`) prevents all update network requests.

## Policy

Update behavior is controlled by three sources, evaluated from highest to lowest precedence:

1. **Machine policy file** (for organization-managed machines):

   | OS | Path |
   | --- | --- |
   | Windows | `%ProgramData%\Asterune\policy.json` |
   | macOS | `/Library/Application Support/Asterune/policy.json` |
   | Linux | `/etc/asterune/policy.json` |

   ```json
   { "updates": "off" }
   ```

   When set by policy, **Settings → Updates** displays a managed-by-organization notice and locks the toggles. Setting `"updates": "off"` in the policy file also blocks manual **Check now** and `asterune update` so the machine makes no update requests.
2. **Environment variable**: `ASTERUNE_UPDATES`.
3. **User settings**: **Check for updates automatically** and **Download updates automatically** in **Settings → Updates**.

Each layer accepts `off` (never check), `notify` (check and notify; default), or `auto` (check, download, and stage).

## CLI updates

```sh
asterune --version            # asterune 26.1.3 (stable, SDK 26.1, a1b2c3d, 2026-12-06)
asterune --version --json     # version, label, channel, sdk, commit, date, official, updates, androidVersionCode
asterune update --check       # check whether a newer build exists on this channel
asterune update               # download, verify, and replace the asterune binary
asterune update 26.1.2        # install a specific listed non-withdrawn version
```

`asterune update` updates only within the CLI's channel and refuses to overwrite binaries managed by a package manager (printing the manager's name instead).

In an interactive terminal, the CLI checks for updates at most once per day and prints a single-line notice after a command completes if a newer version is available. This check is suppressed when `CI` is set, when stdout is not a TTY, when `--json` is passed, or when updates are disabled, and it is never counted toward active-install metrics.

## Dedicated servers

Exported dedicated servers never check for updates. Because servers must match their game's exported clients, update a server by re-exporting your project. Linux server exports include a generated `Dockerfile` for building custom server images (see [Dedicated servers](export.md#dedicated-servers)).

## Projects and SDKs

Projects pin their target SDK version in `asterune.json` (`"runtime": {"sdk": "26.1"}`):

- **Older SDK**: Studio displays `"This project uses Asterune 26.1"`, summarizes migration changes, and creates a backup folder beside the project named `<project> (SDK 26.1 backup)` before upgrading. Clean Git working trees skip the backup copy (noted in the dialog). Migrations then run sequentially, updating `runtime.sdk` and (for Rust projects) the `asterune = "26.1"` dependency.
- **Newer SDK**: Studio refuses to open the project and Home displays the Asterune version required.
- **Unsupported legacy SDK**: Automated migrations are retained for at least two SDK releases; open older projects in an intermediate Asterune version first.
