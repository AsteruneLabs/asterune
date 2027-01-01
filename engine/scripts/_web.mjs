import fs from "node:fs/promises";
import path from "node:path";
import { run } from "./_run.mjs";

export const WEB_TRIPLE = "wasm32-unknown-unknown";

// The prebuilt Wasm standard library cannot unwind script errors.
export const webCargoArgs = ["--target", WEB_TRIPLE, "-Zbuild-std=std,panic_unwind"];

const NOT_IN_A_PAGE = new Set(["video", "xr"]);

export const webFeatures = (features) => features.filter((feature) => !NOT_IN_A_PAGE.has(feature));

export function webEnvironment(env, { release }) {
  // LLVM 23 emits incompatible Wasm for the newer exception model (llvm/llvm-project#217723).
  const flags = ["-Cpanic=unwind", "-Cllvm-args=-wasm-use-legacy-eh=true", "-Ctarget-feature=+simd128"];
  if (!release) flags.push("-Zpre-link-args=--whole-archive");
  env.RUSTFLAGS = [env.RUSTFLAGS, ...flags].filter(Boolean).join(" ");
  env.RUSTC_BOOTSTRAP = "1";
  env.CC_wasm32_unknown_unknown ??= "clang";
  env.AR_wasm32_unknown_unknown ??= "llvm-ar";
}

async function bindgen(repo) {
  const manifest = await fs.readFile(path.join(repo, "vendor", "wasm-bindgen", "Cargo.toml"), "utf8");
  const version = manifest.match(/^version = "([^"]+)"/m)[1];
  const tools = path.join(repo, "target", "tools", `wasm-bindgen-${version}`);
  const program = path.join(tools, "bin", process.platform === "win32" ? "wasm-bindgen.exe" : "wasm-bindgen");
  const there = await fs.access(program).then(() => true, () => false);
  if (!there) {
    await run("cargo", ["install", "wasm-bindgen-cli", "--version", version, "--locked", "--root", tools], { cwd: repo });
  }
  return program;
}

export async function stageWebProgram({ repo, root, built, directory, start, release }) {
  await fs.rm(path.join(directory, "snippets"), { recursive: true, force: true });
  if (!release) {
    await run("llvm-objcopy", ["--remove-section=.rmeta", built], { cwd: repo });
  }
  const names = release ? ["--remove-name-section", "--remove-producers-section"] : ["--keep-debug"];
  await run(
    await bindgen(repo),
    ["--target", "web", "--no-typescript", ...names, "--out-dir", directory, built],
    { cwd: repo },
  );
  await fs.copyFile(path.join(root, "web", start), path.join(directory, "start.js"));
  await fs.copyFile(path.join(root, "web", "program.js"), path.join(directory, "program.js"));
  return path.join(directory, `${path.basename(built, ".wasm")}_bg.wasm`);
}

export async function filesIn(directory) {
  const entries = await fs.readdir(directory, { recursive: true, withFileTypes: true });
  return entries
    .filter((entry) => entry.isFile())
    .map((entry) => path.relative(directory, path.join(entry.parentPath, entry.name)).replaceAll("\\", "/"))
    .sort();
}
