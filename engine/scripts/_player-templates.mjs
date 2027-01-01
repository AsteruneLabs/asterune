import fs from "node:fs/promises";
import path from "node:path";

export function playerTarget(platform, arch) {
  const targets = {
    "win32/x64": "windows-x86_64",
    "linux/x64": "linux-x86_64",
    "darwin/arm64": "macos-aarch64",
    "darwin/x64": "macos-x86_64",
  };
  return targets[`${platform}/${arch}`] ?? null;
}

export function playerBinary(target) {
  return templateBinary(target, "client");
}

export function templateBinary(target, product) {
  const stem = product === "dedicated-server" ? "asterune-server" : "asterune-player";
  if (target === "web") return `${stem}.wasm`;
  return target.startsWith("windows-") ? `${stem}.exe` : stem;
}

export function templatesDirectory(product) {
  return product === "dedicated-server" ? "server-templates" : "player-templates";
}

async function rustConstant(file, name) {
  const source = await fs.readFile(file, "utf8");
  const match = source.match(new RegExp(`(?:pub )?const ${name}: \\w+ = (\\d+)`));
  if (!match) {
    throw new Error(`[player-templates] ${name} is not in ${file}; the descriptor cannot be written`);
  }
  return Number(match[1]);
}

async function rustNumberSlice(file, name) {
  const source = await fs.readFile(file, "utf8");
  const match = source.match(new RegExp(`(?:pub )?const ${name}: &\\[\\w+\\] = &\\[([^\\]]*)\\]`));
  if (!match) {
    throw new Error(`[player-templates] ${name} is not in ${file}; the descriptor cannot be written`);
  }
  const values = match[1]
    .split(",")
    .map((part) => part.trim())
    .filter((part) => part.length > 0)
    .map(Number);
  if (values.length === 0 || values.some(Number.isNaN)) {
    throw new Error(`[player-templates] ${name} in ${file} is not a list of numbers`);
  }
  return values;
}

async function engineVersion(repo) {
  if (process.env.ASTERUNE_VERSION?.trim()) return process.env.ASTERUNE_VERSION.trim();
  const manifest = await fs.readFile(path.join(repo, "Cargo.toml"), "utf8");
  const match = manifest.match(/^version = "([^"]+)"/m);
  if (!match) {
    throw new Error("[player-templates] the workspace has no version");
  }
  return match[1];
}

export const TEMPLATE_SCHEMA_VERSION = 2;

export async function expectedCompatibility(root) {
  const repo = path.resolve(root, "..");
  const player = path.join(repo, "crates", "player-meta", "src");
  return {
    schemaVersion: TEMPLATE_SCHEMA_VERSION,
    engineVersion: await engineVersion(repo),
    engineAbi: await rustConstant(path.join(player, "lib.rs"), "ENGINE_ABI"),
    playerManifestVersions: await rustNumberSlice(path.join(player, "player.rs"), "FORMAT_VERSIONS_READ"),
    gameBundleVersions: await rustNumberSlice(
      path.join(repo, "crates", "runtime", "src", "game.rs"),
      "BUNDLE_VERSIONS_READ",
    ),
  };
}

export function templateFeatures(product) {
  return product === "dedicated-server" ? [] : ["volume", "key-slot"];
}

export async function writeTemplateDescriptor(
  directory,
  { target, profile, sha256, root, product = "client", preset = "full", modules = [] },
) {
  const expected = await expectedCompatibility(root);
  const descriptor = {
    schemaVersion: expected.schemaVersion,
    target,
    product,
    profile,
    engineVersion: expected.engineVersion,
    engineAbi: expected.engineAbi,
    playerManifestVersions: expected.playerManifestVersions,
    gameBundleVersions: expected.gameBundleVersions,
    features: templateFeatures(product),
    sha256,
    preset,
    modules,
  };
  await fs.writeFile(
    path.join(directory, "asterune.template.json"),
    `${JSON.stringify(descriptor, null, 2)}\n`,
  );
  return descriptor;
}
