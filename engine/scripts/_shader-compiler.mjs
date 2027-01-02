import crypto from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";
import zlib from "node:zlib";
import { run } from "./_run.mjs";

export const SHADER_COMPILER = "dxcompiler.dll";

const RELEASE = "https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.9.2609";
const WINDOWS = {
  archive: "dxc_2026_09_29.zip",
  sha256: "ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1",
};
const LINUX = {
  archive: "linux_dxc_2026_09_28.x86_x64.tar.gz",
  sha256: "96faadc7f5c282d2ffda49804beb4c3ee38127bc252b723234e3c5cdf7aa39a1",
};
const ENTRY = `bin/x64/${SHADER_COMPILER}`;

export async function stageShaderCompiler({ repo, directory }) {
  const kept = path.join(repo, "target", "dxc", WINDOWS.sha256, SHADER_COMPILER);
  if (!(await exists(kept))) {
    const archive = await download(WINDOWS);
    await fs.mkdir(path.dirname(kept), { recursive: true });
    await fs.writeFile(`${kept}.part`, unzip(archive, ENTRY));
    await fs.rename(`${kept}.part`, kept);
  }
  await fs.copyFile(kept, path.join(directory, SHADER_COMPILER));
}

export async function linuxShaderCompiler({ repo }) {
  const kept = path.join(repo, "target", "dxc", LINUX.sha256);
  if (!(await exists(kept))) {
    const archive = await download(LINUX);
    await fs.rm(`${kept}.part`, { recursive: true, force: true });
    await fs.mkdir(`${kept}.part`, { recursive: true });
    const file = path.join(`${kept}.part`, LINUX.archive);
    await fs.writeFile(file, archive);
    await run("tar", ["-xzf", file, "-C", `${kept}.part`]);
    await fs.rm(file);
    await fs.rename(`${kept}.part`, kept);
  }
  return path.join(kept, "bin", "dxc");
}

function exists(file) {
  return fs.stat(file).then(() => true, () => false);
}

async function download({ archive, sha256 }) {
  const url = `${RELEASE}/${archive}`;
  const response = await fetch(url);
  if (!response.ok) throw new Error(`[shader-compiler] ${url} answered ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  const actual = crypto.createHash("sha256").update(bytes).digest("hex");
  if (actual !== sha256) throw new Error(`[shader-compiler] ${url} has changed: its SHA-256 is ${actual}`);
  return bytes;
}

function unzip(archive, wanted) {
  const end = archive.lastIndexOf(Buffer.from("PK\x05\x06", "latin1"));
  let at = archive.readUInt32LE(end + 16);
  for (let left = archive.readUInt16LE(end + 10); left > 0; left -= 1) {
    const [nameLength, extraLength, commentLength] = [28, 30, 32].map((offset) => archive.readUInt16LE(at + offset));
    const name = archive.toString("utf8", at + 46, at + 46 + nameLength).replaceAll("\\", "/");
    if (name === wanted) {
      const method = archive.readUInt16LE(at + 10);
      const local = archive.readUInt32LE(at + 42);
      const start = local + 30 + archive.readUInt16LE(local + 26) + archive.readUInt16LE(local + 28);
      const stored = archive.subarray(start, start + archive.readUInt32LE(at + 20));
      return method === 0 ? stored : zlib.inflateRawSync(stored);
    }
    at += 46 + nameLength + extraLength + commentLength;
  }
  throw new Error(`[shader-compiler] the archive has no ${wanted}`);
}
