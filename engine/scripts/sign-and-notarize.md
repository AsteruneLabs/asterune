# Signing an exported game

Asterune runs the signing tools configured for your game after assembling the artifact. It records their results in the build report. You supply and control the certificate, signing identity, and Apple ID. See [Exporting](../../docs/guides/export.md#reports-verification-and-signing) for the build sequence and `${…}` substitutions.

Define signing steps in `asterune.export.json` and reference them by name from an export profile. Run `asterune-studio export <project> --write-profile` to generate a file with all three platform configurations.

**Keep secrets out of the profile.** Reference environment variables with `${env:NAME}`. The build report preserves the placeholders so you can share the command structure without exposing the values. List each step’s requirements in `requires` so `asterune-studio doctor` can detect missing tools and variables before the build.

---

## Windows Authenticode

### Requirements

| Variable | Source | Notes |
|---|---|---|
| `WINDOWS_CERT_PFX` | a code-signing CA | path to the `.pfx`. An EV certificate gets SmartScreen reputation immediately; an OV one earns it over time. |
| `WINDOWS_CERT_PASSWORD` | set when the `.pfx` was exported | |

Azure Trusted Signing is the newer alternative with no on-disk certificate; it is
a different `signtool` invocation and the same shape of entry.

### Configuration

```json
"signing": {
  "windows": {
    "label": "Authenticode",
    "steps": [{
      "label": "signtool",
      "command": "signtool",
      "arguments": [
        "sign", "/fd", "sha256",
        "/f", "${env:WINDOWS_CERT_PFX}",
        "/p", "${env:WINDOWS_CERT_PASSWORD}",
        "/tr", "http://timestamp.digicert.com", "/td", "sha256",
        "${artifact}"
      ],
      "requires": ["WINDOWS_CERT_PFX", "WINDOWS_CERT_PASSWORD"]
    }]
  }
}
```

`${artifact}` refers to `<Name>.exe` in the staging directory. Use `/tr` to timestamp the signature so it remains verifiable after the certificate expires.

Authenticode covers only the player executable. Use the per-file digests in the build report to verify the game data, assets, and manifest.

---

## macOS Developer ID, notarization, and stapling

### Requirements

| Variable | Source | Notes |
|---|---|---|
| `APPLE_SIGNING_IDENTITY` | your keychain | the full string: `Developer ID Application: <Org> (<TeamID>)` |
| `APPLE_ID` | your Apple Developer account | the account that owns the team |
| `APPLE_TEAM_ID` | Apple Developer portal | ten characters |
| `APPLE_NOTARY_PASSWORD` | appleid.apple.com → Sign-In and Security → App-Specific Passwords | **not** your Apple ID password |

On CI the certificate has to be in a keychain before `codesign` can use it:

```bash
echo "$APPLE_CERT_P12" | base64 --decode > "$RUNNER_TEMP/signing.p12"
KEYCHAIN="$RUNNER_TEMP/build.keychain-db"
security create-keychain -p "$KEYCHAIN_PASSWORD" "$KEYCHAIN"
security set-keychain-settings -lut 3600 "$KEYCHAIN"
security unlock-keychain -p "$KEYCHAIN_PASSWORD" "$KEYCHAIN"
security import "$RUNNER_TEMP/signing.p12" -k "$KEYCHAIN" \
  -P "$APPLE_CERT_PASSWORD" -T /usr/bin/codesign
security list-keychains -d user -s "$KEYCHAIN" $(security list-keychains -d user | tr -d '"')
security set-key-partition-list -S apple-tool:,apple: -s -k "$KEYCHAIN_PASSWORD" "$KEYCHAIN"
```

That is a step in your workflow, not in the profile: it prepares the machine, and
Asterune's business starts at the artifact.

### Configuration

```json
"signing": {
  "macos": {
    "label": "Developer ID and notarization",
    "steps": [
      {
        "label": "codesign",
        "command": "codesign",
        "arguments": [
          "--force", "--options", "runtime", "--timestamp",
          "--sign", "${env:APPLE_SIGNING_IDENTITY}",
          "${artifact}"
        ],
        "requires": ["APPLE_SIGNING_IDENTITY"]
      },
      {
        "label": "notarize",
        "command": "xcrun",
        "arguments": [
          "notarytool", "submit", "${artifact}",
          "--apple-id", "${env:APPLE_ID}",
          "--team-id", "${env:APPLE_TEAM_ID}",
          "--password", "${env:APPLE_NOTARY_PASSWORD}",
          "--wait"
        ],
        "requires": ["APPLE_ID", "APPLE_TEAM_ID", "APPLE_NOTARY_PASSWORD"],
        "timeoutSeconds": 3600
      },
      {
        "label": "staple",
        "command": "xcrun",
        "arguments": ["stapler", "staple", "${artifact}"]
      }
    ]
  }
}
```

`${artifact}` refers to the entire `.app` bundle. Gatekeeper checks the bundle, so signing only the executable inside it is insufficient.

Notarization requires the hardened runtime (`--options runtime`). Use `--timestamp` so verification can continue after the certificate expires.

The notarization step sets `timeoutSeconds` to one hour to allow for Apple’s queue. The default timeout is five minutes, which is usually sufficient for `codesign`.

Stapling embeds the notarization ticket in the app for offline verification at first launch. The export order is `assemble → validate → sign → promote → package`, so the `.zip` includes the stapled bundle.

### Verification

```bash
codesign --verify --deep --strict "$APP"
spctl --assess --type execute --verbose "$APP"
xcrun stapler validate "$APP"
```

---

## Linux detached signatures

Linux desktops do not automatically verify a signature on the game binary. Publish a detached signature so users can verify the tarball they download from your site.

```json
"signing": {
  "linux": {
    "label": "Detached signature",
    "steps": [{
      "label": "gpg",
      "command": "gpg",
      "arguments": [
        "--batch", "--yes",
        "--local-user", "${env:LINUX_SIGNING_KEY}",
        "--detach-sign", "--armor", "${artifact}"
      ],
      "requires": ["LINUX_SIGNING_KEY"]
    }]
  }
}
```

The example signs the staged player executable and writes `<Name>.asc` alongside it. To sign the downloadable archive, use the path and digest from the build report after export. The archive does not exist during signing because packaging follows promotion.

Build and sign `.deb`, `.rpm`, and Flatpak packages from the exported folder with their respective packaging tools.

---

## Failure behavior

If a required step fails, the build stops, skips subsequent steps, and removes the staging directory. The previous product stays intact. For example, a failed signing step prevents notarization.

Set `"required": false` only for optional steps. The report marks a failed optional step as `skipped` instead of `signed`.

## Continuous integration

Run `asterune-studio doctor <project>` before building. It exits with a nonzero status if a signing tool is missing from `PATH` or a required secret is unset.
