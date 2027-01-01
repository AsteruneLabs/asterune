import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const json = process.argv.includes("--json");

const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps"], {
    cwd: repo,
    maxBuffer: 64 << 20,
  }).toString(),
);
const members = new Map(metadata.packages.map((pkg) => [pkg.name, pkg]));
const publishes = (pkg) => !(Array.isArray(pkg.publish) && pkg.publish.length === 0);

const EMBED = /include_(?:str|bytes|dir)!\s*\(\s*(?:concat!\s*\(\s*(?:env!\s*\(\s*"CARGO_MANIFEST_DIR"\s*\)\s*,\s*)?)?"([^"]+)"/g;
const READ = /"((?:\.\.\/){2,}[^"]*)"/g;

async function* sources(folder) {
  for (const entry of await fs.readdir(folder, { withFileTypes: true })) {
    const full = path.join(folder, entry.name);
    if (entry.isDirectory()) {
      if (entry.name !== "target" && entry.name !== "tests" && entry.name !== "benches") yield* sources(full);
    } else if (entry.name.endsWith(".rs")) {
      yield full;
    }
  }
}

async function outside(pkg) {
  const root = path.dirname(pkg.manifest_path);
  const found = new Set();
  for await (const file of sources(root)) {
    const text = await fs.readFile(file, "utf8");
    const build = path.basename(file) === "build.rs";
    for (const pattern of build ? [EMBED, READ] : [EMBED]) {
      for (const match of text.matchAll(pattern)) {
        let target = match[1];
        if (target.startsWith("/")) target = target.slice(1);
        const base = match[0].includes("CARGO_MANIFEST_DIR") || build ? root : path.dirname(file);
        const resolved = path.resolve(base, target);
        if (!resolved.startsWith(root + path.sep)) {
          found.add(path.relative(repo, resolved).split(path.sep).slice(0, 3).join("/") || "(the repository)");
        }
      }
    }
  }
  return [...found].sort();
}

const report = [];
for (const pkg of metadata.packages) {
  if (!publishes(pkg)) continue;
  const problems = {};
  const embedded = await outside(pkg);
  if (embedded.length) problems.outside = embedded;
  const unversioned = pkg.dependencies
    .filter((dep) => dep.path && dep.kind !== "dev" && (dep.req === "*" || dep.req === ""))
    .map((dep) => dep.name);
  if (unversioned.length) problems.version = unversioned;
  if (!pkg.license && !pkg.license_file) problems.license = true;
  const needed = pkg.dependencies
    .filter((dep) => dep.kind !== "dev" && members.has(dep.name) && !publishes(members.get(dep.name)))
    .map((dep) => dep.name);
  if (needed.length) problems.needed = needed;
  if (Object.keys(problems).length) report.push({ crate: pkg.name, ...problems });
}

const patched = Object.keys(
  (await fs.readFile(path.join(repo, "Cargo.toml"), "utf8")).match(/\[patch\.crates-io\]([\s\S]*?)(\n\[|$)/)?.[1]
    ?.split("\n")
    .filter((line) => /^[a-z]/.test(line))
    .reduce((all, line) => ({ ...all, [line.split(/\s*=/)[0]]: true }), {}) ?? {},
);

if (json) {
  console.log(JSON.stringify({ blocked: report, patched }, null, 2));
} else {
  const publishing = metadata.packages.filter(publishes).length;
  console.log(`${publishing} crates would publish; ${report.length} cannot yet.`);
  for (const entry of report) {
    console.log(`\n${entry.crate}`);
    if (entry.outside) console.log(`  embeds from outside its folder: ${entry.outside.join(", ")}`);
    if (entry.version) console.log(`  path dependencies with no version: ${entry.version.join(", ")}`);
    if (entry.license) console.log("  no license or license-file");
    if (entry.needed) console.log(`  needs crates that do not publish: ${entry.needed.join(", ")}`);
  }
  if (patched.length) {
    console.log(`\n[patch.crates-io] ${patched.join(", ")}: a published crate gets the crates.io version, not the patch.`);
  }
}
process.exit(report.length ? 1 : 0);
