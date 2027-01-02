import crypto from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { run } from "./_run.mjs";
import { buildQuickPrograms } from "./_quick.mjs";
import { LICENSES_FILE, writeLicenses } from "./_licenses.mjs";
import { stageShaderCompiler } from "./_shader-compiler.mjs";
import {
  expectedCompatibility,
  playerBinary,
  playerTarget,
  templateBinary,
  templatesDirectory,
} from "./_player-templates.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const repo = path.resolve(root, "..");

const ALL_TARGETS = ["windows-x86_64", "linux-x86_64", "macos-aarch64", "macos-x86_64", "web"];
const DESCRIPTOR = "asterune.template.json";

const args = process.argv.slice(2);
const valueOf = (flag) => {
  const index = args.indexOf(flag);
  return index >= 0 ? args[index + 1] : null;
};
const profile = args.includes("--debug") ? "debug" : "release";
const quick = profile === "release" && args.includes("--quick");
const templatesRoot = path.resolve(valueOf("--templates") ?? path.join(root, "player-templates"));
const outRoot = path.resolve(valueOf("--out") ?? path.join(root, "dist", "studio"));
const packaged = valueOf("--studio");
const required = (valueOf("--require") ?? ALL_TARGETS.join(",")).split(",").map((key) => key.trim()).filter(Boolean);
for (const target of required) {
  if (!ALL_TARGETS.includes(target)) {
    console.error(`[build-studio] ${target} is not a target; use ${ALL_TARGETS.join(", ")}`);
    process.exit(1);
  }
}

async function problemWith(target, expected) {
  const directory = path.join(templatesRoot, target);
  const binary = playerBinary(target);
  const player = path.join(directory, binary);
  const descriptorPath = path.join(directory, DESCRIPTOR);
  try {
    await fs.access(player);
  } catch {
    return `no player at ${path.relative(root, player)}`;
  }
  let descriptor;
  try {
    descriptor = JSON.parse(await fs.readFile(descriptorPath, "utf8"));
  } catch (error) {
    return `${DESCRIPTOR} is missing or unreadable (${error.message})`;
  }
  if (descriptor.schemaVersion !== expected.schemaVersion) {
    return `its descriptor is schema ${descriptor.schemaVersion}, and Studio reads schema ${expected.schemaVersion}`;
  }
  if (descriptor.target !== target) return `its descriptor says ${descriptor.target}`;
  if (descriptor.profile !== profile) return `it is a ${descriptor.profile} player and this is a ${profile} build`;
  if (descriptor.engineAbi !== expected.engineAbi) {
    return `built for engine ABI ${descriptor.engineAbi}, this Studio is ABI ${expected.engineAbi}`;
  }
  for (const [field, wanted] of [
    ["playerManifestVersions", expected.playerManifestVersions],
    ["gameBundleVersions", expected.gameBundleVersions],
  ]) {
    const declared = descriptor[field];
    if (!Array.isArray(declared)) return `its descriptor has no ${field}`;
    const missing = wanted.filter((version) => !declared.includes(version));
    if (missing.length > 0) {
      return `its descriptor's ${field} is ${JSON.stringify(declared)} and this Studio needs ${JSON.stringify(missing)}`;
    }
  }
  if (typeof descriptor.preset !== "string" || !Array.isArray(descriptor.modules)) {
    return "its descriptor does not say which modules are built into it (preset, modules)";
  }
  if (typeof descriptor.sha256 !== "string" || !/^[0-9a-fA-F]{64}$/.test(descriptor.sha256)) {
    return `its descriptor records no SHA-256 of the player, so there is no saying the executable beside it is the one it describes`;
  }
  const digest = crypto.createHash("sha256").update(await fs.readFile(player)).digest("hex");
  if (digest !== descriptor.sha256.toLowerCase()) {
    return "the player does not match the digest in its descriptor";
  }
  return null;
}

const expected = await expectedCompatibility(root);
const problems = [];
for (const target of required) {
  const problem = await problemWith(target, expected);
  if (problem) problems.push(`  ${target}: ${problem}`);
}
if (problems.length > 0) {
  console.error(
    `[build-studio] this Studio promises ${required.join(", ")} and cannot ship ${problems.length} of them:\n${problems.join("\n")}\n` +
      `[build-studio] build each one on its own machine (node engine/scripts/build-player.mjs; --web anywhere) or\n` +
      `[build-studio] pass --templates <dir> with the set the Build Player Templates workflow produced.`,
  );
  process.exit(1);
}

const cargoProfile = quick ? "release" : profile === "release" ? "studio" : "dev";
const cargoArgs = ["build", "-p", "asterune-studio", "--bin", "asterune-studio", "--profile", cargoProfile];
const debugInfo = [];
if (cargoProfile === "studio" && process.platform === "linux") {
  debugInfo.push("--config", `target.x86_64-unknown-linux-gnu.rustflags=["-C", "link-arg=-Wl,--compress-debug-sections=zlib", "-C", "link-arg=-Wl,--build-id"]`);
} else if (cargoProfile === "studio" && process.platform === "darwin") {
  debugInfo.push("--config", `profile.studio.split-debuginfo="packed"`);
}
if (quick && !packaged) await buildQuickPrograms(repo);
else if (!packaged) await run("cargo", [...cargoArgs, ...debugInfo], { cwd: repo });

const executable = process.platform === "win32" ? "asterune-studio.exe" : "asterune-studio";
const built = packaged
  ? path.resolve(packaged)
  : path.join(repo, "target", cargoProfile === "dev" ? "debug" : cargoProfile);
await fs.rm(outRoot, { recursive: true, force: true });
await fs.mkdir(outRoot, { recursive: true });
await fs.copyFile(path.join(built, executable), path.join(outRoot, executable));
if (cargoProfile === "studio" && process.platform === "win32") {
  await fs.copyFile(path.join(built, "asterune_studio.pdb"), path.join(outRoot, "asterune_studio.pdb"));
} else if (cargoProfile === "studio" && process.platform === "darwin") {
  await fs.cp(path.join(built, `${executable}.dSYM`), path.join(outRoot, `${executable}.dSYM`), { recursive: true });
}
if (process.platform === "win32") {
  await stageShaderCompiler({ repo, directory: outRoot });
} else {
  await fs.chmod(path.join(outRoot, executable), 0o755);
}

if (packaged) {
  await fs.copyFile(path.join(built, LICENSES_FILE), path.join(outRoot, LICENSES_FILE));
} else {
  await writeLicenses({
    repo,
    program: "studio",
    target: playerTarget(process.platform, process.arch),
    directory: outRoot,
    quick,
  });
}

await fs.cp(path.join(root, "packages"), path.join(outRoot, "packages"), { recursive: true });
await fs.cp(path.join(root, "content", "materials"), path.join(outRoot, "materials"), { recursive: true });

for (const target of required) {
  const from = path.join(templatesRoot, target);
  const to = path.join(outRoot, "player-templates", target);
  await fs.cp(from, to, { recursive: true });
  if (!target.startsWith("windows-")) {
    await fs.chmod(path.join(to, playerBinary(target)), 0o755);
  }
}

const serverTemplatesRoot = path.resolve(valueOf("--server-templates") ?? path.join(root, "server-templates"));
const staged = [];
for (const target of ALL_TARGETS.filter((target) => target !== "web")) {
  const from = path.join(serverTemplatesRoot, target);
  const binary = templateBinary(target, "dedicated-server");
  if (!(await fs.stat(path.join(from, binary)).then(() => true).catch(() => false))) continue;
  const to = path.join(outRoot, templatesDirectory("dedicated-server"), target);
  await fs.cp(from, to, { recursive: true });
  if (!target.startsWith("windows-")) {
    await fs.chmod(path.join(to, binary), 0o755);
  }
  staged.push(target);
}

await run(path.join(outRoot, executable), ["templates", "--player-profile", profile], { cwd: outRoot });
if (staged.length > 0) {
  await run(path.join(outRoot, executable), ["templates", "--player-profile", profile, "--server"], {
    cwd: outRoot,
  });
}
console.log(
  `[build-studio] Studio (${profile}), ${required.length} player templates and ${staged.length} server templates at ${outRoot}`,
);
const missingServers = required.filter((target) => target !== "web" && !staged.includes(target));
if (missingServers.length > 0) {
  console.log(
    `[build-studio] no dedicated-server template for ${missingServers.join(", ")};` +
      ` stage one with node engine/scripts/build-server.mjs. Client exports are unaffected.`,
  );
}
