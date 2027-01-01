import fs from "node:fs/promises";
import path from "node:path";
import { capture, run } from "./_run.mjs";

async function exists(file) {
  return fs.stat(file).then(() => true, () => false);
}

export async function elfBuildId(binary) {
  const notes = await capture("readelf", ["-n", binary]);
  return notes.match(/Build ID:\s*([0-9a-f]+)/)?.[1] ?? null;
}

async function hasDebugInfo(binary) {
  const sections = await capture("readelf", ["-S", "-W", binary]);
  return /\s\.(z?)debug_info\s/.test(sections);
}

export async function peBuildId(binary) {
  const bytes = await fs.readFile(binary);
  const pe = bytes.readUInt32LE(0x3c);
  if (bytes.toString("latin1", pe, pe + 4) !== "PE\0\0") return null;
  const optional = pe + 24;
  const magic = bytes.readUInt16LE(optional);
  const directories = optional + (magic === 0x20b ? 112 : 96);
  const debugRva = bytes.readUInt32LE(directories + 6 * 8);
  const debugSize = bytes.readUInt32LE(directories + 6 * 8 + 4);
  const sectionCount = bytes.readUInt16LE(pe + 6);
  const sections = optional + bytes.readUInt16LE(pe + 20);
  const toOffset = (rva) => {
    for (let index = 0; index < sectionCount; index++) {
      const header = sections + index * 40;
      const virtualAddress = bytes.readUInt32LE(header + 12);
      const size = Math.max(bytes.readUInt32LE(header + 8), bytes.readUInt32LE(header + 16));
      if (rva >= virtualAddress && rva < virtualAddress + size) {
        return rva - virtualAddress + bytes.readUInt32LE(header + 20);
      }
    }
    return null;
  };
  const start = toOffset(debugRva);
  if (start === null) return null;
  for (let entry = start; entry < start + debugSize; entry += 28) {
    if (bytes.readUInt32LE(entry + 12) !== 2) continue;
    const record = bytes.readUInt32LE(entry + 24);
    if (bytes.toString("latin1", record, record + 4) !== "RSDS") continue;
    const guid = bytes.subarray(record + 4, record + 20);
    const age = bytes.readUInt32LE(record + 20);
    const hex = (buffer) => Buffer.from(buffer).toString("hex").toUpperCase();
    const data1 = hex(Buffer.from(guid.subarray(0, 4)).reverse());
    const data2 = hex(Buffer.from(guid.subarray(4, 6)).reverse());
    const data3 = hex(Buffer.from(guid.subarray(6, 8)).reverse());
    return `${data1}${data2}${data3}${hex(guid.subarray(8, 16))}${age.toString(16).toUpperCase()}`;
  }
  return null;
}

async function machoUuid(binary) {
  const text = await capture("dwarfdump", ["--uuid", binary]);
  return text.match(/UUID:\s*([0-9A-F-]+)/i)?.[1]?.replaceAll("-", "").toLowerCase() ?? null;
}

export async function splitSymbols({ binary, name, os, studioDir, symbolsDir }) {
  if (os === "linux") {
    if (!(await hasDebugInfo(binary))) return null;
    const id = await elfBuildId(binary);
    if (!id) throw new Error(`${binary} has no build id (link with -Wl,--build-id)`);
    const dir = path.join(symbolsDir, id);
    await fs.mkdir(dir, { recursive: true });
    const debug = path.join(dir, `${name}.debug`);
    await run("objcopy", ["--only-keep-debug", "--compress-debug-sections=zlib", binary, debug]);
    await run("objcopy", ["--strip-debug", `--add-gnu-debuglink=${debug}`, binary]);
    return { name, os, buildId: id, file: `${id}/${name}.debug` };
  }
  if (os === "macos") {
    const dsym = path.join(studioDir, `${path.basename(binary)}.dSYM`);
    if (!(await exists(dsym)) || name !== "asterune-studio") return null;
    const id = await machoUuid(binary);
    if (!id) return null;
    const dir = path.join(symbolsDir, id);
    await fs.mkdir(dir, { recursive: true });
    await fs.cp(dsym, path.join(dir, `${name}.dSYM`), { recursive: true });
    return { name, os, buildId: id, file: `${id}/${name}.dSYM` };
  }
  if (os === "windows") {
    const pdb = path.join(studioDir, `${name.replaceAll("-", "_")}.pdb`);
    if (!(await exists(pdb))) return null;
    const id = await peBuildId(binary);
    if (!id) return null;
    const dir = path.join(symbolsDir, id);
    await fs.mkdir(dir, { recursive: true });
    await fs.copyFile(pdb, path.join(dir, `${name}.pdb`));
    return { name, os, buildId: id, file: `${id}/${name}.pdb` };
  }
  return null;
}
