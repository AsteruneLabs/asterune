# Studio Astra style guide

Studio uses the Tasks feature (`engine/assets/studio/features/tasks/`) as the reference for Astra modules. `crates/studio/src/astra_gate.rs` checks the rules it can enforce automatically. Reviewers check the remaining rules. Resolve any differences between this guide and the Tasks feature before using it as a template.

Studio scripts are written in [Astra](../guides/astra.md) in strict mode (`|>`, `try`, `opaque type`), using `@asterune/runtime` (`Result`, `Schema`, `Scope`, `Signal`, `Layer`, `absurd`).

## Directory structure

```text
features/<name>/        One feature: layer, state, commands, notices, views
  <Name>.astra           Single entry point: types, Requires, Service, layer
  <Name>State.astra      State slice: Reader and named setters
  <Name>Commands.astra   Commands registered into the shell registry
  <Name>Notice.astra     User-facing messages (toasts, Output), built at display time
  <Name>Text.astra       Value formatting (durations, stages, outcomes)
  <Name>*.astra          Views and helpers, named for what they display
shell/                  Cross-feature wiring: StudioRoot (composition),
                        RootPorts (feature ports), ShellViews (shell layout),
                        Commands, Invalidate, Counters, and shell state slices
                        (ShellState, DocumentState)
host/                   Transport, ids/, generated/ (never edited by hand)
ui/                     Design system: Component, StudioUI, primitives
```

External callers may import a feature only through its entry module (`features/tasks/Tasks`) and the views, flows, or helpers listed in the `PUBLIC` table in `crates/studio/src/astra_gate.rs`. All other files in a feature directory are private. Feature dependencies must remain acyclic: when two features need shared state or types, assign a single owner (a shell slot, a type in the feature it describes, or a shared component in `ui/`). All `require` calls must use literal paths at the top level of the module.

External capabilities a feature depends on are declared as its `Shell` port record containing only the functions it calls. `shell/RootPorts` wires each port from the window and other features' services. Because ports invoke target services when called rather than during layer construction, layer build order in `StudioRoot` does not affect port wiring.

## Module layout

Order every module top to bottom:

1. `--!strict`
2. Module header comment explaining what the module owns and why.
3. Imports: runtime and shell first, then host, then feature-local (`./`).
4. `export type` declarations. Write re-exports explicitly (`export type TaskId = TaskIds.TaskId`).
5. Constructors, predicates (`isX`), then operations.
6. `return table.freeze(M)`.

## Naming conventions

| Name | Convention |
| --- | --- |
| `make` | Constructs a plain value |
| `create` | Constructs a stateful resource owned by a `Scope` |
| `layer`, `build`, `start` | A feature's layer definition, construction step, and initial seed step |
| `decode` / `encode` | Serialization across a host or wire boundary |
| `find` / `get` | `find` may return `nil`; `get` requires the entry to exist |
| `close` | Ends a lifetime |
| `on<Event>(scope, handler)` | Subscription bound to `scope` |
| `Requires` | Single record listing a layer's dependencies |
| `Service` | Record returned by a layer |
| `Reader` | Read-only interface of a state slice |

## Types

- No `any`. Type untrusted or untyped data as `unknown` and decode it with a `Schema` or generated decoder, or narrow it (`type(x) == "table"`) before use. `astra_gate` tracks every `any` and type assertion as debt, and total debt may only decrease.
- Single owner per state value. Store state in the slice of the feature that owns it (tabs in `TabsState`, Live mode in Live, open dialog in Dialogs); other modules read from that feature's service. Do not mirror slice values into another record, as copies go stale.
- No cast workarounds. `x :: T` is type-checked and only widens. If a value has the wrong type, fix its origin.
- `read` fields on snapshots, rows, and service records. Mutate slices only through their named setters.
- Opaque IDs. Define domain IDs such as `TaskId` as an `opaque type` with `decode`, `encode`, and `show`. Never pass raw numbers as IDs outside the host boundary.
- Tagged unions instead of optional-field bags. Represent sum types with a `kind` discriminator (for example, `{ kind: "studio" } | { kind: "plugin", name: string } | …`, or five distinct `kind` variants for list entries). Branch on the tag and end exhaustive matches with `Runtime.absurd(x)` so new variants trigger type errors if unhandled.
- Narrow port records. A feature's `Shell` type lists only the specific functions it calls, typed identically to the providing service, rather than accepting an entire service or global table.

## Errors

- Use `Result<T, E>` for recoverable failures; reserve `error()` for violated invariants. Host operations return `Result<T, Failure>`, where `Failure` is `Unavailable`, `Rejected` (carrying the operation's typed `code`), or `InvalidReply` (carrying the field path that failed to decode).
- Services return results; commands and the root handle notifications. `TasksCommands` converts failures into user notices; services never display toasts or logs directly.
- Use `try` for the happy path and `|>` with `Result.match` or `mapError` to transform errors:

  ```luau
  local first = try deps.host.list() |> Result.mapError(startFailed)
  ```

  ```luau
  tasks.cancel(ctx.target) |> Result.match(TasksNotice.cancelled, TasksNotice.failure) |> say(notify)
  ```

- Format display text at render time with `I18n.tr`, and never branch on localized strings. Mark translation keys stored as data (command titles, blocked reasons) with `I18n.mark` so string extraction detects them.
- Degraded startup (D15). If a layer's `start` fails, it enters a degraded empty state until the host responds, and the root shows a notice. Malformed host events are reported once; subsequent valid events still apply, and subscribers retain the last valid snapshot.

## Lifetimes

- Bind every acquired resource to a `Scope`: connections (`scope:connect`), subscriptions (`on<Event>(scope, …)`), and registrations (`commands.register(scope, …)`). Functions that attach to a lifetime take `scope` as their first parameter and never return a manual teardown callback. Closing the scope executes cleanups in reverse order.
- Registries are injected services. The root builds registries (such as `Commands`) and passes them to layers as normal dependencies. Plugins register through the same registry using a child of their generation scope rather than a separate plugin API.
- Layer build scopes. `Layer.make` closes a layer's scope automatically if construction fails partway, preventing leaked registrations or subscriptions.
- Component subscriptions live in setup. Subscribe on the mount scope (`view.listen(self.scope, redraw)`) or inside a `self.watch` child scope when the subscription depends on props. The scope closes on unmount.

## Layers and composition

Define each feature with `Layer.make(name, function(deps: Requires, scope): Built<Service>)`. The build function wires state, subscriptions, and commands without performing host I/O. The `start` function performs the initial seed read. `shell/StudioRoot.astra` builds all layers, calls `start` on each once, then pumps events and draws the first frame.

## State and redraws

- Slices own their state. `TasksState.create(region)` returns a `Reader` (`snapshot`, `find`, `chip`, …) and named setters (`seed`, `replace`, `tick`). Unchanged rows preserve reference identity so equality checks and redraws stay localized.
- Batched invalidation. State writes mark an `Invalidate` region; the frame loop flushes dirty regions once before drawing so a host event affecting multiple fields triggers one redraw.

## Commands

Every user-triggered action is registered in the shell command registry as `{ id, title, icon?, available?(ctx), run(ctx) }` with an `Accepts<T>` target decoder. Buttons, menus, the command palette, and keyboard shortcuts all invoke `run(id, source, target)`; views never call service mutations directly. `available` returns `Commands.ready` or `Commands.blocked(reason)` so disabled controls can explain why they are unavailable.

## Views

- Setup components ([`ASTRUX.md`](../../engine/assets/scripts/astrux/ASTRUX.md)): use `Astrux.component<<RowProps>>("Row", function(self) … return function(props) … end end)` when a component holds state, refs, or subscriptions, and `Astrux.view<<P>>(name, render)` for pure renders. Setup allocates cells (`self.state`), refs (`Astrux.ref<<TextLabel>>()`), callbacks, and subscriptions; the returned render function reads `props`. Do not use positional hooks (`UI.hinting`, `UI.tooltipTracking`, and `ui/setup/Measure` are setup helpers).
- Call components directly: `Row({ key = …, label = …, children = { … } })`. Reserve `h` for `Instance` classes, engine component specs, and `Astrux.Fragment`. Pass all props at creation time; never mutate a constructed element.
- Typed props records. Never accept untyped property bags. Pass engine properties through an explicit `hostProps` field or named props.
- Read-and-dispatch views. Views receive a feature's `View` record and trigger actions via `view.run("tasks.cancel", row.id)`.
- Stable element names. Keep element names such as `InboxCancel_{key}` stable; tests and plugins locate UI nodes by name.
- Design tokens. Read colors and spacing from `StudioTokens` directly rather than computing keys dynamically.
- Verify render counts. Measure `Astrux.renders()` before and after interactions in tests to confirm unchanged subtrees do not re-render.

## Hot paths

Per-frame and per-row code should use plain functions and avoid allocating `Result` values inside inner loops. If an idiomatic pattern benchmarks poorly, fix the VM before introducing a style exception.

## Tests

- Feature logic tests run in a standalone VM with Studio's module tree loaded over a scripted host, exercising the real `Transport` and generated client with a recording wrapper (`crates/studio/src/host/tests/tasks_feature.astra`). Each case builds the layer inside a `Scope` and closes it at teardown.
- Wire decoding tests verify that malformed payloads produce `InvalidReply` with the failing path and follow D15 recovery behavior.
- UI integration tests render offscreen via `ShellProbe` against a real `StudioHost`; these tests require a GPU runner for meaningful rendering coverage.
- Propagate Astra failures to Rust. Assert that logs contain no errors (or use `run_checked`), and verify that a deliberately broken case fails the Rust test.
