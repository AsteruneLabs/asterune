import crypto from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { run } from "./_run.mjs";
import { buildQuickPrograms } from "./_quick.mjs";
import { writeLicenses } from "./_licenses.mjs";
import { playerTarget, templateBinary, templatesDirectory, writeTemplateDescriptor } from "./_player-templates.mjs";

const PRODUCT = "dedicated-server";
const root = fileURLToPath(new URL("..", import.meta.url));
const repo = path.resolve(root, "..");

const target = playerTarget(process.platform, process.arch);
if (!target) {
  console.error(`[build-server] no server target for ${process.platform}/${process.arch}`);
  process.exit(1);
}

const args = process.argv.slice(2);
const profile = args.includes("--debug") ? "debug" : "release";
const outIndex = args.indexOf("--out");
const outRoot =
  outIndex >= 0 && args[outIndex + 1]
    ? path.resolve(args[outIndex + 1])
    : path.join(root, templatesDirectory(PRODUCT));

const quick = profile === "release" && args.includes("--quick");
const cargoProfile = quick ? "release" : profile === "release" ? "dist" : "dev";
if (quick) await buildQuickPrograms(repo);
else await run("cargo", ["build", "-p", "asterune-server", "--profile", cargoProfile], { cwd: repo });

const binary = templateBinary(target, PRODUCT);
const built = path.join(repo, "target", cargoProfile === "dev" ? "debug" : cargoProfile, binary);
const stagedDir = path.join(outRoot, target);
const staged = path.join(stagedDir, binary);
await fs.mkdir(stagedDir, { recursive: true });
await fs.copyFile(built, staged);
if (!binary.endsWith(".exe")) {
  await fs.chmod(staged, 0o755);
}

await writeLicenses({ repo, program: "server", target, directory: stagedDir, quick });

const bytes = await fs.readFile(staged);
const descriptor = await writeTemplateDescriptor(stagedDir, {
  target,
  profile,
  product: PRODUCT,
  sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
  root,
});

console.log(
  `[build-server] ${target} server (${profile}, engine ${descriptor.engineVersion} / ABI ${descriptor.engineAbi})` +
    ` staged at ${staged} (${(bytes.length / 1048576).toFixed(1)} MiB)`,
);
if (profile === "debug") {
  console.warn("[build-server] this is a debug server; a normal export will not use it");
}
console.log(
  `[build-server] Studio finds it through ASTERUNE_SERVER_TEMPLATES=${outRoot}, or beside its executable as ${templatesDirectory(PRODUCT)}/`,
);
