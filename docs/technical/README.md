# Engine and Studio development

Build, test, and release Asterune from source. To build games or plugins, see the [developer guides](../guides/README.md).

## Building and testing

| Topic | Description |
| --- | --- |
| [Development builds](development-builds.md) | Focused crate builds, Cargo profiles, mold linker, debug symbols, cache pruning, and benchmarks. |
| [Studio and player builds](deployment-builds.md) | CLI, Studio, player templates, dedicated servers, web builds, and Android Bridge. |
| [Test suites](development-tests.md) | Running engine, Studio, document, and GPU test suites with `test.mjs` and `cargo-nextest`. |
| [Feature tests](feature-tests.md) | Playback, rendering, scripting, networking, and MCP checks. |
| [Environment variables](environment.md) | Auto-generated reference of all `ASTERUNE_*` environment variables (`crates/env`). |
| [Releasing](releasing.md) | Versioning, release branches, CI workflows, signing keys, update channels, and crates.io publishing. |

## Studio

| Topic | Description |
| --- | --- |
| [Startup](studio-startup.md) | Startup pipeline, early graphics device initialization, splash screen timing, and benchmarks. |
| [Astra style](studio-astra-style.md) | Architecture, typing, error handling, lifetimes, and coding conventions for Studio's Astra codebase. |
| [Inspector](studio-inspector-architecture.md) | Subject URIs, `InspectorWiring`, page providers, and test element naming. |
| [Panel bars](studio-panel-bars.md) | The shared `UI.PanelBar` component, item kinds, and responsive overflow rules. |
| [Interface testing](interface-testing.md) | Game UI parity, design tokens, accessibility, and visual regression tests. |

## Engine

| Topic | Description |
| --- | --- |
| [Source map](engine-reference.md) | Implementation files and tests by feature. |
| [Providers](providers.md) | Host-boundary service traits (`StorageProvider`, `HttpProvider`, `FileProvider`, etc.) and test doubles. |
| [Logging](logging.md) | Session logs, line format, filtering, repeat suppression, and `tracing` conventions. |
| [Telemetry](telemetry.md) | Opt-in weekly counts, crash/hang/performance reports, symbolication, and privacy scrubbing. |
| [Collaborate design](collaborate-design.md) | Shared record model, sequencer, offline merging, Studio bridge, and protocol. |

## Related repository documentation

- [Engine resources](../../engine/README.md)
- [Development scenes](../../engine/dev/README.md)
- [Contributing guide](../../CONTRIBUTING.md)
