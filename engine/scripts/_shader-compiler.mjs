import crypto from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";
import zlib from "node:zlib";

export const SHADER_COMPILER = "dxcompiler.dll";

const RELEASE = "https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.9.2609/dxc_2026_09_29.zip";
const RELEASE_SHA256 = "ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1";
const ENTRY = `bin/x64/${SHADER_COMPILER}`;

export async function stageShaderCompiler({ repo, directory }) {
  const kept = path.join(repo, "target", "dxc", RELEASE_SHA256, SHADER_COMPILER);
  if (!(await fs.stat(kept).catch(() => null))) {
    const response = await fetch(RELEASE);
    if (!response.ok) throw new Error(`[shader-compiler] ${RELEASE} answered ${response.status}`);
    const archive = Buffer.from(await response.arrayBuffer());
    const sha256 = crypto.createHash("sha256").update(archive).digest("hex");
    if (sha256 !== RELEASE_SHA256) throw new Error(`[shader-compiler] ${RELEASE} has changed: its SHA-256 is ${sha256}`);
    await fs.mkdir(path.dirname(kept), { recursive: true });
    await fs.writeFile(`${kept}.part`, unzip(archive, ENTRY));
    await fs.rename(`${kept}.part`, kept);
  }
  await fs.copyFile(kept, path.join(directory, SHADER_COMPILER));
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
