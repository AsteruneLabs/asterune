import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { capture } from "./_run.mjs";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const version = process.argv[2];
if (!version || !/^\d{2}\.\d+\.\d+(-(beta\.\d+|dev))?$/.test(version)) {
  console.error("usage: set-version.mjs <YY.R.P | YY.R.P-beta.N | YY.R.P-dev>");
  process.exit(1);
}

const manifest = path.join(repo, "Cargo.toml");
const text = await fs.readFile(manifest, "utf8");
const [head, rest] = text.split("[workspace.package]");
if (rest === undefined) throw new Error("Cargo.toml has no [workspace.package]");
const old = rest.match(/^version = "([^"]+)"/m)?.[1];
if (!old) throw new Error("[workspace.package] has no version");
await fs.writeFile(manifest, `${head}[workspace.package]${rest.replace(/^version = "[^"]+"/m, `version = "${version}"`)}`);

const crates = path.join(repo, "crates");
for (const crate of await fs.readdir(crates)) {
  const file = path.join(crates, crate, "Cargo.toml");
  const body = await fs.readFile(file, "utf8").catch(() => null);
  if (body === null) continue;
  const moved = body.replace(
    /^([a-z0-9_-]+ = \{[^}\n]*path = "\.\.\/[^"]+", version = ")[^"]+(")/gm,
    (_, before, after) => `${before}${version}${after}`,
  );
  if (moved !== body) await fs.writeFile(file, moved);
}

const projects = path.join(repo, "tests", "projects");
const escaped = old.replace(/[.+]/g, "\\$&");
for (const project of await fs.readdir(projects)) {
  const game = path.join(projects, project, "game", "Cargo.toml");
  const body = await fs.readFile(game, "utf8").catch(() => null);
  if (body === null) continue;
  await fs.writeFile(game, body.replace(/^asterune = "[^"]+"/m, `asterune = "${version}"`));
  const lock = path.join(projects, project, "Cargo.lock");
  const locked = await fs.readFile(lock, "utf8").catch(() => null);
  if (locked !== null) {
    await fs.writeFile(lock, locked.replace(new RegExp(`^version = "${escaped}"$`, "gm"), `version = "${version}"`));
  }
}
const packages = await capture("git", ["ls-files", "*package.json"], { cwd: repo });
for (const file of packages.split("\n").filter(Boolean)) {
  const full = path.join(repo, file);
  const body = await fs.readFile(full, "utf8");
  if (!/^\s*"asterune": "/m.test(body)) continue;
  const [year, release] = version.split(".");
  const moved = body
    .replace(/^(\s*"version": ")\d{2}\.\d+\.\d+[^"]*(")/m, `$1${version}$2`)
    .replace(/("(?:asterune|@asterune\/[a-z-]+)": "\^)(\d{2})\.\d+(")/g, (range, before, from, after) =>
      from === year ? range : `${before}${year}.${release}${after}`,
    );
  if (moved !== body) await fs.writeFile(full, moved);
}
const sdkOf = (text) => text.match(/^(\d+\.\d+)\./)?.[1];
const [oldSdk, newSdk] = [sdkOf(old), sdkOf(version)];
if (oldSdk && newSdk && oldSdk !== newSdk) {
  const listed = await capture("git", ["ls-files", "*asterune.json", "*asterune.app.json"], { cwd: repo });
  for (const file of listed.split("\n").filter(Boolean)) {
    const full = path.join(repo, file);
    const body = await fs.readFile(full, "utf8");
    const moved = body.replace(new RegExp(`("sdk"\\s*:\\s*")${oldSdk.replace(".", "\\.")}(")`), `$1${newSdk}$2`);
    if (moved !== body) await fs.writeFile(full, moved);
  }
}
await capture("cargo", ["metadata", "--format-version", "1", "--offline"], { cwd: repo }).catch(() =>
  capture("cargo", ["metadata", "--format-version", "1"], { cwd: repo }),
);
console.log(`[set-version] ${old} -> ${version}`);
