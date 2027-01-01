# Astra

Astra extends Luau with pipelines (`|>`), `try`, and opaque types. Every valid Luau program runs as Astra on a Luau-compatible VM and bytecode format. Games, plugins, core scripts, and Studio all support these extensions. Asterune provides compiler and type checker support, code completion, and syntax highlighting in Studio. Standard Luau tools such as `luau-lsp` and StyLua do not recognize Astra syntax.

Astra source files use the `.astra` extension and type definition files use `.d.astra`. The Astra extension for VS Code (`asterune.astra`) provides the same type checking and completion as Studio.

## Project layout

Astra games and packages follow directory conventions and require no separate build configuration:

- Games (`asterune.json`): `Shared/`, `Server/`, and `Client/` map to those services; scene-scoped scripts live under `World`.
- Packages (`package.json` with an `"asterune"` version field): use the same service roots, mounted under `Packages/@scope/name` in games that depend on them. Packages with the `editor` role are Studio plugins with their code in `editor/` (see [Editor packages: Studio plugins](packages.md#editor-packages-studio-plugins)).
- Files: `X.server.astra`, `X.client.astra`, and `X.script.astra` are `Script` instances running in their target context; `init.astra` defines its folder's module; all other `.astra` files are `ModuleScript` instances; `*.spec.astra` files are tests.
- Requires: Relative paths (`require("./Sibling")`, `require("../Up")`, `require("@self/Inside")`) resolve by filesystem path. Package paths (`require("@scope/name")`) resolve dependencies or built-in engine packages such as `@asterune/runtime`.

Built-in engine packages (`@asterune/runtime`, `@asterune/ui`, `@asterune/core`, and others) are supplied by the engine itself and are never fetched or locked. Studio and project scaffolding copy the engine packages a project uses into `.asterune/astra/packages/@scope/name` so external editors can resolve their types and definitions. Use `require(module :: any)` when intentionally loading a module dynamically at runtime.

## Pipelines: `value |> f(a, b)`

`value |> f(a, b)` desugars to `f(value, a, b)`, passing the left-hand expression as the first argument. This lets data-first combinators read in execution order:

```luau
local rows = snapshot.live
	|> Array.filter(TaskRow.isVisible)
	|> Array.map(TaskRow.present)
```

- **Stage syntax**: Each stage must call an identifier or field path (`|> f(...)`, `|> Module.f(...)`, `|> A.b.c(...)`). Method calls (`|> obj:m(...)`) and computed callees (`|> make()(...)`) are syntax errors; bind the function to a local variable first.
- **Evaluation order**: The left-hand side evaluates first as a single value (multi-return calls pass their first return value), followed by the stage's remaining arguments left to right.
- **Precedence**: Lower than concatenation and arithmetic, higher than comparisons, and left-associative: `a .. b |> f()` parses as `f(a .. b)`, `x |> f() == y` parses as `f(x) == y`, and `x |> f() |> g()` parses as `g(f(x))`.
- **Return values**: The final stage returns all of its return values (`local a, b = x |> pair()`).
- **Statement form**: A pipeline is a call expression and can stand alone as a statement (`tasks.cancel(id) |> Result.match(onOk, onErr) |> say(notify)`). As with any call statement, it must begin with an identifier or parenthesized expression, not a literal.
- **Performance**: The compiler emits identical bytecode to the equivalent nested call, with the same fast-call optimizations, inlining, and per-stage debug line info.

## `try result`

`try` unwraps a `Result` (`{ ok: true, value: T } | { ok: false, error: E }`, defined in `@asterune/runtime`). If `ok` is `true`, the expression evaluates to `value`; otherwise it returns the failure `Result` immediately from the enclosing function.

```luau
local function load(raw: unknown): Result<Project, DecodeError>
	local project = try ProjectFile.decode(raw)
	local settings = try project.settings |> Settings.migrate(project.version)
	return Result.ok({ project = project, settings = settings })
end
```

- **Single evaluation**: The operand evaluates once. Only the `ok` field determines success or failure, so `value` may be `false` or `nil`.
- **Precedence**: `try` is a prefix operator spanning the full expression that follows it (`try a |> f()` parses as `try (a |> f())`).
- **Statement form**: Writing `try buffers.flush()` as a statement propagates errors and discards the unwrapped value, subject to the same type checks.
- **Contextual keyword**: `try` acts as a keyword only when followed by tokens that cannot follow a variable name (an identifier, number, `nil`, `true`, `false`, `...`, `function`, `not`, or `if`). Identifiers or fields named `try` (such as `Host.try(...)`) remain valid. Write `try x`, not `try (x)`.
- **Type checking**: The operand must be a `Result`, and the enclosing function must declare a single return type accepting the operand's error variants. Using `try` at module top level, in a multi-return function, or with an incompatible error type produces a type error. Functions containing `try` are not inlined.

`Result.try(callback)` remains an ordinary function for wrapping code that may throw runtime errors into a `Result`.

## Opaque types

```luau
-- Shared/Ids/TaskId.astra
export opaque type TaskId = number

function TaskId.decode(raw: number): TaskId return raw end
function TaskId.encode(id: TaskId): number return id end
```

An opaque type creates a nominal type identified by its declaration. Aliases, re-exports, and facade modules (`export type TaskId = Ids.TaskId`) preserve its identity. Inside the declaring module, the type is transparent and interchangeable with its underlying representation. Outside that module:

- Values of the underlying type are not assignable to the opaque type, and vice versa (`local id: TaskId = 4` and `local n: number = id` are type errors).
- Type assertions cannot bypass opacity (`4 :: TaskId` is a type error).
- Distinct opaque types are incompatible even with the same underlying type (`TaskId` is not assignable to `InstanceId`).
- Opaque values support equality comparison and table indexing; tables keyed by an opaque type reject other key types (`rows[4]` is a type error on `{ [TaskId]: Row }`).
- Underlying properties and methods are hidden.

Like all Astra type annotations, opaque types are erased at compile time with zero runtime overhead.
