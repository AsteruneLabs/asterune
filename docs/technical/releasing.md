# Releasing Asterune

The release workflows publish Asterune builds, release notes, and crates. Maintainers also manage nightlies, withdraw builds, and rotate the signing key. For client update behavior, see [Updates](../guides/updates.md).

## Versions and branches

- Release versions use `YY.R.P` (`26.1.0`), betas use `26.2.0-beta.N`, nightlies use `26.2.0-nightly.YYYYMMDD+<commit>`, and local development builds use `26.2.0-dev`.
- `YY` is the calendar year in which the release branch is cut. A `26.4` branch that ships in January remains `26.4`. Avoid cutting a release branch in late December.
- The canonical version is `[workspace.package] version` in the root `Cargo.toml`, inherited by every workspace crate. `asterune_version` reads it (or `ASTERUNE_VERSION`) to derive the SDK version, display labels, application IDs, and Android `versionCode`.
- `node engine/scripts/set-version.mjs <version>` updates the version across all tracked files: Cargo manifests, internal crate dependency versions, the built-in packages' versions, Rust test project (`tests/projects`) `asterune` dependencies and lockfiles, when the SDK version changes, each checked-in project's `runtime.sdk`, and, when the year changes, the engine ranges in checked-in packages. The smoke projects in `.github/workflows/player-templates.yml` name their SDK by hand. Run SDK migrations on checked-in content before bumping the SDK version.
- Release tags follow `v26.1.0` and `v26.2.0-beta.1` on the release branch. Nightlies are GitHub prereleases tagged `nightly-YYYYMMDD`, never `v…`.
- Historical `0.x.y` tags live under `legacy/` (`legacy/0.12.0`, `legacy/components-base`).

## Cutting a release

1. Trigger **Release branch** (`release-branch.yml`) with the target release (for example, `26.2`). It branches `release/26.2` from `main` at `26.2.0-beta.1` and opens a pull request advancing `main` to `26.3.0-dev`. Merge that pull request. Release numbering matches the year the branch is cut: `main` at `26.4.0-dev` cut in January 2027 must be cut as `27.1` (the workflow rejects mismatches).
2. Land fixes on `main` first, then cherry-pick them onto `release/26.2`.
3. Before each tag, start **Build Player Templates** (`player-templates.yml`) by hand on the release branch and wait for it to pass. Only runs started by hand test exported games on the fully optimized player; the release build compiles that player without running it.
4. For each beta, add `releases/notes/26.2.0-beta.1.md` on the release branch (see [Release notes](#release-notes)) and push the tag:

   ```sh
   git tag v26.2.0-beta.1 && git push origin v26.2.0-beta.1
   ```

   **Release** (`release.yml`) verifies that the tag matches the branch version and that the release notes file exists (`asterune-release check-tag`), builds every target, publishes a GitHub prerelease, and updates the Beta channel manifest. For subsequent betas, bump the branch version with `node engine/scripts/set-version.mjs 26.2.0-beta.2` and commit.
5. For the stable release, set the version to `26.2.0`, add `releases/notes/26.2.0.md`, commit, and push tag `v26.2.0`. The workflow creates a **draft** GitHub release. Inspect it on GitHub and publish it; publishing triggers **Manifest** (`manifest.yml`), which updates the Stable channel.
6. Patch releases (`26.2.1`) follow steps 3 and 5 on the same release branch.

### Release notes

Each stable or beta release requires a Markdown file at `releases/notes/<version>.md`. Missing notes fail the release workflow. This file populates:

- the GitHub release body;
- the channel manifest `notes` field (alongside the release URL);
- the website Releases page;
- Studio's **What's New** dialog, displayed once after updating.

Write release notes for Studio users: summarize user-facing changes, then bug fixes, then required migration steps (project upgrades or API changes). To draft notes from merged pull requests:

```sh
gh api repos/AsteruneLabs/asterune/releases/generate-notes \
  -f tag_name=v26.2.0-beta.1 -f target_commitish=release/26.2 \
  -f previous_tag_name=v26.1.0 --jq .body
```

Nightly notes are generated automatically by the workflow from commits since the previous nightly.

## Workflows

| Workflow | Trigger | Behavior |
| --- | --- | --- |
| `build.yml` | Called by `release.yml` and `nightly.yml` | Builds the players, the servers, the web player, and the programs (Studio, the CLI, and the launcher) in parallel jobs on each native OS with `ASTERUNE_OFFICIAL=1`, then splits debug info and packages artifacts via `engine/scripts/package.mjs`. Linux builds also produce a Flatpak bundle. |
| `publish.yml` | Called by `release.yml` and `nightly.yml` | Generates binary deltas from the last 3 channel builds, creates `SHA256SUMS` and `.minisig`, attaches build-provenance attestations, uploads debug symbols to the telemetry server, creates the GitHub release (prerelease for beta/nightly, draft for stable), and updates the manifest for beta/nightly. |
| `manifest.yml` | Release published, or manual dispatch | Adds the release to `channels/<channel>.json` in `AsteruneLabs/asterune-updates`, signs and pushes it, and requests a reload from `updates.asterune.com`. Manual dispatch accepts a starting `rollout` percentage. |
| `channels.yml` | Weekly (Monday), or manual dispatch | Runs `yank`, `rollout`, or `refresh` against a channel. Every Monday it re-signs all manifests so none expire. |
| `nightly.yml` | Daily at 03:00 UTC, or manual dispatch | Builds `main` when new commits have landed since the last nightly and Engine Checks passed, publishes the prerelease, and retains the 14 newest nightlies. |
| `release-branch.yml` | Manual dispatch | Cuts `release/YY.R` and opens the version-bump PR on `main`. |

All jobs run on GitHub-hosted runners. Each release ships the following assets per target:

- Studio: installer and `.zip` on Windows; `.dmg` and `.app.tar.zst` on macOS; AppImage, `.tar.zst`, `.tar.gz`, and Flatpak on Linux
- `asterune` CLI
- Player template
- Dedicated server template (Linux and Windows)
- Debug symbols
- `files-<version>-<target>.json` and binary deltas

`build-player.mjs`, `build-server.mjs`, `build-studio.mjs`, `build-studio-web.mjs`, and `build-android.mjs` write `asterune-licenses.txt` beside each program they build, and `package.mjs` adds one to the CLI archive. `asterune-release licenses` generates it from the crates linked into that program for that target, and fails if a crate has no license text. Third-party code or content that is not a crate (fonts, icons, adapted shaders) must be added to `BUNDLED` in `crates/build/src/licenses.rs`.

Studio and the CLI carry the engine source that Rust games compile against. `pack-sdk.mjs` packs it from the current commit, and `ASTERUNE_SDK_ARCHIVE` compiles the archive into both programs; builds without that variable use their source tree. The archive is unpacked to `<cache>/asterune/sdk/<id>` the first time a Rust game needs it, and that folder also holds the game build cache. Unused copies are removed automatically: besides the one in use, only the most recently used other copy is kept, for up to a week after its last use.

To package a single target locally after running `build-studio.mjs` and building the CLI and launcher (version and channel are taken from `ASTERUNE_VERSION` or the workspace version):

```sh
node engine/scripts/package.mjs --target linux-x86_64 --studio <studio folder> \
  --cli target/release/asterune --launcher target/release/asterune-launcher
```

## Withdrawing, rollout, and minimum version

Dispatch **Channels** (`channels.yml`) manually for channel maintenance:

- yank (`version`, `reason`, optional `offer`): withdraws a release. Installations running it see the reason and are offered `offer`, or the newest non-withdrawn release on that channel (rolling back if older). New installations are not offered the yanked build. Also mark the GitHub release body as withdrawn.
- rollout (`version`, `percent`): sets the percentage of installations offered the channel's latest build. Stable releases can start at 25% (via `manifest.yml`'s `rollout` input) and move to 100% once crash rates remain normal.
- refresh: re-signs the manifest with a new 14-day expiration.

The same operations can run locally with `asterune-release` and `ASTERUNE_UPDATE_SECRET_KEY`:

```sh
cargo run -p asterune-release -- manifest yank --manifest channels/stable.json \
  --version 26.1.2 --reason "corrupts terrain on save" --offer 26.1.3
cargo run -p asterune-release -- manifest verify --manifest channels/stable.json \
  --key crates/version/updates.pub
```

`manifest add --minimum-direct <version>` sets the oldest version permitted to update in place to the target release. Older installations are notified of the release and prompted to download and install it manually. Use this when the installation layout or launcher changes incompatibly.

## The signing key

Channel manifests and `SHA256SUMS` are signed with a single Ed25519 key in minisign format. Its public key is compiled into official builds.

### Generating a key pair

Run once initially, and again when rotating keys:

```sh
cargo run -p asterune-release -- keygen keys/
```

1. Store the contents of `keys/updates.key` in the `UPDATE_SECRET_KEY` secret of the repository's protected `release` environment. Keep an offline backup and delete the local file.
2. Commit `keys/updates.pub` as `crates/version/updates.pub`. Official builds fail to compile without it.
3. Copy the same public key to `setup-asterune` (`updates.pub`) and to the website (`scripts/updates.pub`).

### Rotating the key

Because every installed binary trusts only the public key compiled into it, key rotation requires a bridge release:

1. Generate the new key pair.
2. Ship a bridge release containing the new public key while manifests are still signed with the old key.
3. Once most active installations run the bridge release (check the update service's Installs counts), update `UPDATE_SECRET_KEY` to the new secret key and run **Channels** > `refresh` on every channel.

Installations older than the bridge release stop receiving automatic updates and require a manual download. If the secret key is compromised, rotate immediately: the key signs manifests and checksums, and clients verify downloads against the SHA-256 hashes listed in the signed manifest, so a leaked key allows an attacker to serve tampered binaries until a bridge release replaces it.

## Secrets and settings

Configure these in the repository's protected `release` environment. Restrict deployment to `v*` tags and `main` (for nightlies and weekly refreshes), and require a reviewer if multiple maintainers can push tags.

| Secret | Purpose |
| --- | --- |
| `UPDATE_SECRET_KEY` | Signing channel manifests and `SHA256SUMS`. |
| `BOT_PRIVATE_KEY` | Signing in as AsteruneBot, the GitHub App that pushes manifests to `AsteruneLabs/asterune-updates`, cuts release branches, and opens version pull requests. |
| `UPDATES_REFRESH_TOKEN` | Triggering an immediate manifest reload on `updates.asterune.com` (optional; the service polls every minute). |
| `TELEMETRY_SYMBOLS_TOKEN` | Uploading debug symbols to the telemetry server (optional; skipped if unset). |
| `CARGO_REGISTRY_TOKEN` | Authenticating `cargo publish`. |

Set the environment variable `BOT_CLIENT_ID` to the app's client ID. Install the app on this repository and `asterune-updates` only, with read and write access to contents and pull requests.

Set repository variable `PUBLISH_CRATES=true` to enable the crates.io publishing job.

## Update service

`updates.asterune.com` is served by `AsteruneLabs/asterune-updates`, an Axum service that serves `channels/<channel>.json` and `.minisig` files from that repository and tallies flagged update checks without storing client IDs or IP addresses. The repository's Git history serves as a public audit log of every manifest ever published. GitHub Pages mirrors the same files as a client fallback. See that repository's README for deployment and install-count details.

## Symbols

Release binaries ship stripped of debug info. `engine/scripts/package.mjs` splits debug symbols into `asterune-symbols-<version>-<target>` (attached as a GitHub release asset), and `publish.yml` uploads the Linux and macOS archives to the telemetry server for crash stack symbolication (see [Telemetry symbols](telemetry.md#symbols)).

A failed upload does not stop the release. The job logs a warning naming the archive, which can be uploaded later from the release assets. Archives over 100 MB fail this way because Cloudflare limits request bodies to that size; upload them directly to the server:

```sh
curl -fS -X PUT -H "Authorization: Bearer $TELEMETRY_SYMBOLS_TOKEN" \
  -H "Content-Type: application/zstd" --upload-file <archive> \
  <telemetry server>/v1/symbols
```

## crates.io

The Rust SDK (`asterune` and its transitive workspace dependencies) is published on stable and beta releases by the `crates` job in `release.yml` when `PUBLISH_CRATES=true`. Crates that games do not link (Studio, the CLI, build tools, and the updater) set `publish = false`.

Validate publishable crates with:

```sh
node engine/scripts/crates-check.mjs
```

The script checks that every publishable crate specifies versioned path dependencies, declares a license, does not depend on any `publish = false` crate, and embeds no files from outside its own crate directory (since crates.io packages each crate independently). It exits with status 1 if any check fails. Before the initial publish:

- move or generate at build time any files embedded from `engine/` or sibling crates;
- account for `[patch.crates-io]` entries, which do not apply to published crates;
- reserve the `asterune-*` crate names.
