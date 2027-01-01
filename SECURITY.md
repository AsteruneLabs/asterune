# Security policy

## Supported versions

| Version | Supported |
| --- | --- |
| Latest stable (`YY.R.P`) | Yes |
| Active beta and `main` (nightly / `-dev`) | Yes |
| Older release branches | No |

## Reporting a vulnerability

Use [GitHub Security Advisories](https://github.com/AsteruneLabs/asterune/security/advisories/new) to report vulnerabilities privately. If the form is unavailable, email [security@asterune.com](mailto:security@asterune.com).

Do not open public issues, discussions, or pull requests for unpatched security bugs.

Include the following details so maintainers can reproduce the issue and assess its impact.

- The affected component and Asterune version or commit SHA (plus OS/platform when relevant).
- What an attacker can do and what access or setup is needed.
- Reproduction steps, ideally with a minimal project or sanitized log (strip secrets and personal data).
- What you observed on the latest release or `main`, if you have checked.

## Scope

This policy covers code and tooling maintained in this repository: Asterune Studio (desktop and web), the `asterune` CLI, the engine and standalone player, `asterune-server`, the Astra runtime and [capability enforcement](docs/guides/capabilities.md), and release/[update signing](docs/guides/updates.md).

Issues specific to a third-party game, package, or Studio plugin built with Asterune belong with that project's developer. If the underlying bug reproduces in Asterune itself, send us the steps privately.

## Disclosure

Follow up in the original advisory thread or email chain so we can coordinate a fix and disclosure date. Published advisories are listed on [GitHub](https://github.com/AsteruneLabs/asterune/security/advisories).
