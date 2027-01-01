import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const out = path.resolve(process.argv[2] ?? path.join(repo, "target", "asterune-sdk.tar.zst"));

const included = [".cargo", "Cargo.lock", "Cargo.toml", "LICENSE.md", "crates", "engine/assets", "engine/packages", "engine/templates", "vendor"];
const excluded = [
  "crates/*/benches",
  "crates/*/examples",
  "crates/*/tests",
  "crates/cli",
  "crates/engine/gallery",
  "crates/launcher",
  "crates/release",
  "crates/studio",
  "crates/studio-services",
  "engine/assets/studio/features",
  "engine/assets/studio/host",
  "engine/assets/studio/locales",
];
const packed = spawnSync(
  "git",
  ["-c", "core.autocrlf=false", "archive", "--format=tar", "HEAD", "--", ...included, ...excluded.map((path) => `:(exclude,glob)${path}/**`)],
  { cwd: repo, maxBuffer: 1 << 30, stdio: ["ignore", "pipe", "inherit"] },
);
if (packed.status !== 0) {
  console.error(`[pack-sdk] git archive failed: ${packed.error ?? `exit code ${packed.status}`}`);
  process.exit(1);
}
const archive = zlib.zstdCompressSync(packed.stdout, {
  params: { [zlib.constants.ZSTD_c_compressionLevel]: 19 },
});
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, archive);
console.log(`[pack-sdk] ${out} (${(archive.length / 1048576).toFixed(1)} MiB)`);
