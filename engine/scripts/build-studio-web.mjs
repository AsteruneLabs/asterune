import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import zlib from "node:zlib";
import { hideLocalPaths, run } from "./_run.mjs";
import { writeLicenses } from "./_licenses.mjs";
import { WEB_TRIPLE, filesIn, stageWebProgram, webCargoArgs, webEnvironment } from "./_web.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const repo = path.resolve(root, "..");
const gzip = promisify(zlib.gzip);

const args = process.argv.slice(2);
const valueOf = (flag) => {
  const index = args.indexOf(flag);
  return index >= 0 ? args[index + 1] : null;
};
const check = args.includes("--check");
const release = !args.includes("--debug");
const outRoot = path.resolve(valueOf("--out") ?? path.join(root, "dist", "studio-web"));
const templatesRoot = path.resolve(valueOf("--templates") ?? path.join(root, "player-templates"));

const template = path.join(templatesRoot, "web");
const PROGRAM = "asterune-player.wasm";
if (!check && !(await fs.access(path.join(template, PROGRAM)).then(() => true, () => false))) {
  console.error(
    `[build-studio-web] no player for browsers in ${template}: build it with node engine/scripts/build-player.mjs --web,\n` +
      `[build-studio-web] or pass --templates <dir> with the set the Build Player Templates workflow produced.`,
  );
  process.exit(1);
}

const cargoProfile = !check && release ? "web" : "dev";
const cargoArgs = [check ? "check" : "build", "-p", "asterune-studio", "--bin", "asterune-studio"];
cargoArgs.push("--profile", cargoProfile, ...webCargoArgs);
const env = { ...process.env };
if (release) hideLocalPaths(env, repo);
webEnvironment(env, { release });
if (check) env.RUSTFLAGS += " -Dwarnings";
await run("cargo", cargoArgs, { cwd: repo, env });
if (check) process.exit(0);

await fs.rm(outRoot, { recursive: true, force: true });
await fs.mkdir(path.join(outRoot, "materials"), { recursive: true });
const built = path.join(repo, "target", WEB_TRIPLE, cargoProfile === "dev" ? "debug" : cargoProfile, "asterune-studio.wasm");
const program = await stageWebProgram({ repo, root, built, directory: outRoot, start: "studio/start.js", release });

await writeLicenses({ repo, program: "studio", target: "web", directory: outRoot });

async function pack(from, to) {
  const packed = await gzip(await fs.readFile(from), { level: 9 });
  await fs.mkdir(path.dirname(to), { recursive: true });
  await fs.writeFile(to, packed);
  return packed.length;
}

const bytes = await pack(program, path.join(outRoot, "asterune-studio.wasm.gz"));
await fs.rm(program);
const page = await fs.readFile(path.join(root, "web", "studio", "index.html"), "utf8");
await fs.writeFile(path.join(outRoot, "index.html"), page.replace("{{bytes}}", String(bytes)));
await fs.copyFile(path.join(root, "assets", "branding", "asterune-icon-256.png"), path.join(outRoot, "icon.png"));

const PACK_START = 16;
const aligned = (length) => Math.ceil(length / 16) * 16;

function readPack(bytes) {
  const end = PACK_START + bytes.readUInt32LE(12);
  return { head: bytes.subarray(0, 12), manifest: JSON.parse(bytes.subarray(PACK_START, end)), pictures: bytes.subarray(aligned(end)) };
}

function writePack(head, manifest, pictures) {
  const json = Buffer.from(JSON.stringify(manifest));
  const start = Buffer.alloc(aligned(PACK_START + json.length));
  head.copy(start);
  start.writeUInt32LE(json.length, 12);
  json.copy(start, PACK_START);
  return Buffer.concat([start, ...pictures]);
}

const materials = path.join(root, "content", "materials");
const pictured = [];
let plain;
for (const name of await filesIn(materials)) {
  const to = path.join(outRoot, "materials", name);
  if (!name.endsWith(".astmat")) {
    await fs.copyFile(path.join(materials, name), to);
    continue;
  }
  const { head, manifest, pictures } = readPack(await fs.readFile(path.join(materials, name)));
  plain ??= { head, manifest: { ...manifest, materials: [] } };
  for (const material of manifest.materials) {
    plain.manifest.materials.push({ ...material, maps: [], chunks: [] });
    if (material.maps.length === 0) continue;
    pictured.push(material.material);
    let offset = 0;
    const chunks = material.chunks.map((chunk) => ({ ...chunk, offset: (offset += chunk.length) - chunk.length }));
    const own = material.chunks.map((chunk) => pictures.subarray(chunk.offset, chunk.offset + chunk.length));
    const file = writePack(head, { ...manifest, materials: [{ ...material, chunks }] }, own);
    await fs.writeFile(path.join(outRoot, "materials", `${material.material}.astmat.gz`), await gzip(file, { level: 9 }));
  }
}
await fs.writeFile(path.join(outRoot, "materials", "~library.astmat.gz"), await gzip(writePack(plain.head, plain.manifest, [])));
await fs.writeFile(path.join(outRoot, "materials", "files.json"), JSON.stringify(pictured));

const files = (await filesIn(template)).filter((name) => !name.startsWith("symbols/"));
for (const name of files) {
  const to = path.join(outRoot, "player", name);
  if (name === PROGRAM) await pack(path.join(template, name), `${to}.gz`);
  else {
    await fs.mkdir(path.dirname(to), { recursive: true });
    await fs.copyFile(path.join(template, name), to);
  }
}
const names = files.map((name) => (name === PROGRAM ? `${name}.gz` : name));
await fs.writeFile(path.join(outRoot, "player", "files.json"), JSON.stringify(names));

console.log(`[build-studio-web] Studio (${release ? "release" : "debug"}, ${(bytes / 1048576).toFixed(1)} MiB) at ${outRoot}`);
