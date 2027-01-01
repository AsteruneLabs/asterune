import crypto from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { hideLocalPaths, run } from "./_run.mjs";
import { buildQuickPrograms, quickCargoArgs, releaseTool } from "./_quick.mjs";
import { playerBinary, playerTarget, writeTemplateDescriptor } from "./_player-templates.mjs";
import { writeLicenses } from "./_licenses.mjs";
import { stageShaderCompiler } from "./_shader-compiler.mjs";
import { WEB_TRIPLE, stageWebProgram, webCargoArgs, webEnvironment, webFeatures } from "./_web.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const repo = path.resolve(root, "..");

const args = process.argv.slice(2);
const web = args.includes("--web");
const check = args.includes("--check");
const target = web ? "web" : playerTarget(process.platform, process.arch);
if (!target) {
  console.error(`[build-player] no player target for ${process.platform}/${process.arch}`);
  process.exit(1);
}

const profile = args.includes("--debug") ? "debug" : "release";
const presetIndex = args.indexOf("--preset");
const preset = presetIndex >= 0 ? args[presetIndex + 1] : "full";
const outIndex = args.indexOf("--out");
const outRoot =
  outIndex >= 0 && args[outIndex + 1]
    ? path.resolve(args[outIndex + 1])
    : path.join(root, "player-templates");

const quick = profile === "release" && args.includes("--quick");
const together = quick && !web;
if (together && (preset !== "full" || check)) {
  console.error("[build-player] --quick builds the full player; leave out --preset and --check");
  process.exit(1);
}
if (together) await buildQuickPrograms(repo);
const composition = JSON.parse(await releaseTool({ repo, quick: together, args: ["template", preset] }));
const cargoProfile = check || profile === "debug" ? "dev" : quick ? "release" : web ? "web" : "shipping";
const linkTimeOptimized = cargoProfile === "web" || cargoProfile === "shipping";
const features = web ? webFeatures(composition.features) : composition.features;
const cargoArgs = [
  check ? "check" : "build",
  "-p",
  "asterune-player",
  ...(quick && !check ? quickCargoArgs : ["--profile", cargoProfile]),
  "--no-default-features",
  "--features",
  features.join(","),
];
if (web) cargoArgs.push(...webCargoArgs);
const env = { ...process.env };
if (profile === "release" && !quick) {
  hideLocalPaths(env, repo);
  // RUSTFLAGS replaces the flags in .cargo/config.toml, including this one.
  if (!web && process.platform === "win32") env.RUSTFLAGS += " -Clink-arg=/STACK:8388608";
}
if (web) webEnvironment(env, { release: check || linkTimeOptimized });
if (check) env.RUSTFLAGS = [env.RUSTFLAGS, "-Dwarnings"].filter(Boolean).join(" ");
if (!together) await run("cargo", cargoArgs, { cwd: repo, env });
if (check) process.exit(0);

const binary = playerBinary(target);
const outputDir = path.join(repo, "target", ...(web ? [WEB_TRIPLE] : []), cargoProfile === "dev" ? "debug" : cargoProfile);
const built = path.join(outputDir, binary);
const stagedDir = preset === "full" ? path.join(outRoot, target) : path.join(outRoot, target, preset);
const staged = path.join(stagedDir, binary);
await fs.mkdir(stagedDir, { recursive: true });
if (web) {
  const program = await stageWebProgram({ repo, root, built, directory: stagedDir, start: "start.js", release: linkTimeOptimized });
  await fs.rename(program, staged);
  const fonts = path.join(repo, "crates", "text", "assets", "fonts", "fallback");
  await fs.cp(fonts, path.join(stagedDir, "fonts"), { recursive: true });
} else {
  await fs.copyFile(built, staged);
}
if (target.startsWith("windows-")) {
  await stageShaderCompiler({ repo, directory: stagedDir });
} else if (!web) {
  await fs.chmod(staged, 0o755);
}

await writeLicenses({ repo, program: "player", target, features, directory: stagedDir, quick: together });

const symbols = path.join(stagedDir, "symbols");
await fs.rm(symbols, { recursive: true, force: true });
const stem = binary.replace(/\.exe$/, "");
const candidates = [`${stem}.pdb`, `${stem}.dSYM`, `${stem}.dwp`, `${binary}.dwp`].map((name) =>
  path.join(outputDir, name.replaceAll("-", "_")),
);
candidates.push(...[`${stem}.pdb`, `${stem}.dSYM`, `${binary}.dwp`].map((name) => path.join(outputDir, name)));
for (const candidate of candidates) {
  try {
    await fs.cp(candidate, path.join(symbols, path.basename(candidate)), { recursive: true });
  } catch {
  }
}

const bytes = await fs.readFile(staged);
const descriptor = await writeTemplateDescriptor(stagedDir, {
  target,
  profile,
  sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
  root,
  preset: composition.preset,
  modules: web ? webFeatures(composition.modules) : composition.modules,
});

console.log(
  `[build-player] ${target} ${preset} player (${profile}, engine ${descriptor.engineVersion} / ABI ${descriptor.engineAbi})` +
    ` staged at ${staged} (${(bytes.length / 1048576).toFixed(1)} MiB)`,
);
if (profile === "debug") {
  console.warn("[build-player] this is a debug player; a normal export will not use it");
} else if (quick) {
  console.warn("[build-player] this player is for testing exports; build without --quick for one to ship");
}
console.log(`[build-player] Studio finds it through ASTERUNE_PLAYER_TEMPLATES=${outRoot}, or beside its executable as player-templates/`);
