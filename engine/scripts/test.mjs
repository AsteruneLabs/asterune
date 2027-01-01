import { fileURLToPath } from "node:url";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { run } from "./_run.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const config = path.join(root, ".config", "nextest.toml");
const packages = (...names) => names.flatMap((name) => ["-p", name]);
const engine = ["asterune-core-scripts", "asterune-engine", "asterune-render", "asterune-project-assets"];
const studio = ["asterune-message", "asterune-studio-document", "asterune-studio-services", "asterune-studio"];
const scopes = {
  engine: packages(...engine).concat("--tests"),
  studio: packages(...studio).concat("--tests"),
  default: packages(...engine, ...studio).concat("--tests"),
  document: packages("asterune-studio-document", "asterune-core-scripts", "asterune-message").concat("--lib"),
  shared: packages(
    "asterune-env", "asterune-fs", "asterune-platform", "asterune-core-scripts", "asterune-message",
    "asterune-game-core", "asterune-runtime", "asterune-scripting", "asterune-game-protocol",
    "asterune-core-types", "asterune-foliage", "asterune-physics", "asterune-navigation", "asterune-models",
    "asterune-terrain", "asterune-text", "asterune-geometry", "asterune-mesh-import", "asterune-texture",
    "asterune-http", "asterune-player-meta",
    "asterune-media", "asterune-luau-lang", "asterune-net", "asterune-net-loopback", "asterune-net-udp",
  ),
  server: packages("asterune-server-core", "asterune-server"),
  player: packages("asterune-player"),
  audio: packages("asterune-audio"),
  bridge: packages("asterune-bridge"),
  all: ["--workspace"],
  rest: ["--workspace", ...[...engine, ...studio].flatMap((name) => ["--exclude", name]), "--tests"],
};

const args = process.argv.slice(2);
if (args.includes("--help") || args.includes("-h")) {
  console.log(`Usage: node engine/scripts/test.mjs [engine|studio|rest|document|shared|server|player|audio|bridge|all] [options] [-- nextest arguments]

No scope runs engine and Studio. "all" runs every crate in the workspace in one pass,
and "rest" every crate that the engine and Studio scopes leave out.
"document" builds and tests the editor model without the renderer or windowing.
  --cpu       Run CPU tests only (same binaries as a full run)
  --list      List the selected tests
  --no-run    Build without executing tests

Examples:
  node engine/scripts/test.mjs studio --cpu
  node engine/scripts/test.mjs engine -- editor_view::camera
  node engine/scripts/test.mjs studio --cpu -- -E 'test(animation)'
  node engine/scripts/test.mjs all

Install the runner once: cargo install cargo-nextest --locked
Pre-built installers: https://nexte.st/docs/installation/pre-built-binaries/`);
  process.exit(0);
}

const separator = args.indexOf("--");
const options = separator < 0 ? args : args.slice(0, separator);
const forwarded = separator < 0 ? [] : args.slice(separator + 1);
const selected = options.filter((arg) => !arg.startsWith("-"));
const known = new Set(["--cpu", "--list", "--no-run"]);
for (const option of options.filter((arg) => arg.startsWith("-"))) {
  if (!known.has(option)) throw new Error(`Unknown option ${option}; use --help or put nextest arguments after --`);
}
if (selected.length > 1 || (selected.length && !Object.hasOwn(scopes, selected[0]))) {
  throw new Error("Choose one test scope; use --help for available scopes");
}
if (options.includes("--list") && options.includes("--no-run")) {
  throw new Error("Choose --list or --no-run");
}

const installed = spawnSync("cargo", ["nextest", "--version"], { cwd: root, encoding: "utf8" });
if (installed.status !== 0) {
  throw new Error("Install cargo-nextest first: cargo install cargo-nextest --locked (or use the pre-built installer linked by --help)");
}

const targets = selected.length ? selected : ["default"];
for (const target of targets) {
  const scopeArgs = scopes[target];
  const cargoArgs = ["nextest", options.includes("--list") ? "list" : "run",
    "--config-file", config, ...scopeArgs];
  if (options.includes("--cpu")) {
    const expressions = [];
    for (let index = 0; index < forwarded.length; index += 1) {
      if (["-E", "--filterset", "--filter-expr"].includes(forwarded[index])) {
        const expression = forwarded[++index];
        if (!expression) throw new Error("Missing nextest filter expression");
        expressions.push(expression);
      } else if (forwarded[index].startsWith("--filterset=") || forwarded[index].startsWith("--filter-expr=")) {
        expressions.push(forwarded[index].slice(forwarded[index].indexOf("=") + 1));
      } else if (forwarded[index].startsWith("-E") && forwarded[index].length > 2) {
        expressions.push(forwarded[index].slice(2));
      } else {
        cargoArgs.push(forwarded[index]);
      }
    }
    cargoArgs.push("-E", `not group(gpu)${expressions.length ? ` & (${expressions.map((value) => `(${value})`).join(" | ")})` : ""}`);
  } else {
    cargoArgs.push(...forwarded);
  }
  if (options.includes("--no-run")) cargoArgs.push("--no-run");
  console.log(`[test] ${target} (${options.includes("--cpu") ? "cpu" : "full"})`);
  const started = performance.now();
  await run("cargo", cargoArgs, { cwd: root });
  console.log(`[test] ${target} finished in ${((performance.now() - started) / 1000).toFixed(2)}s`);
}
