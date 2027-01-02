// Draws the development icon and the installer pictures from their sources. Needs Chromium and ImageMagick 7:
//   CHROMIUM=/path/to/chrome node engine/scripts/build-branding.mjs
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { capture, run } from "./_run.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const installer = path.join(root, "platform", "installer");
const chromium = process.env.CHROMIUM ?? "chromium";
const work = await fs.mkdtemp(path.join(os.tmpdir(), "asterune-branding-"));

async function draw(url, width, height, scale, out) {
  await capture(chromium, [
    "--headless",
    "--no-sandbox",
    "--hide-scrollbars",
    "--allow-file-access-from-files",
    "--default-background-color=00000000",
    `--force-device-scale-factor=${scale}`,
    `--window-size=${width},${height}`,
    `--screenshot=${out}`,
    url,
  ]);
  await run("magick", [out, "-depth", "8", "-strip", "-define", "png:compression-level=9", `PNG32:${out}`]);
}

async function icon() {
  const folder = path.join(root, "platform", "icons", "devel");
  const svg = await fs.readFile(path.join(folder, "icon.svg"), "utf8");
  const page = path.join(work, "icon.html");
  await fs.writeFile(page, `<style>body{margin:0}svg{display:block;width:100vw;height:100vh}</style>${svg}`);
  const at = async (size) => {
    const out = path.join(work, `icon-${size}.png`);
    await draw(pathToFileURL(page).href, size, size, 1, out);
    return out;
  };
  await fs.copyFile(await at(1024), path.join(folder, "icon-1024.png"));
  const sizes = [];
  for (const size of [256, 128, 64, 48, 32, 24, 16]) sizes.push(await at(size));
  await run("magick", [...sizes, path.join(folder, "icon.ico")]);
  await run("magick", [sizes[0], `RGBA:${path.join(root, "assets", "branding", "asterune-icon-256-devel.rgba")}`]);
}

async function picture(look, width, height, scale, name) {
  const url = `${pathToFileURL(path.join(installer, "art.html"))}#${look}`;
  await draw(url, width, height, scale, path.join(installer, name));
}

await icon();
for (const kind of ["stable", "devel"]) {
  for (const scale of [1, 1.5, 2]) await picture(`setup+${kind}`, 760, 475, scale, `setup-${kind}-${scale * 100}.png`);
  await picture(`disk+${kind}`, 720, 420, 1, `disk-${kind}.png`);
  await picture(`disk+${kind}`, 720, 420, 2, `disk-${kind}@2x.png`);
}
for (const look of ["white", "white-hover", "plate", "plate-hover"]) {
  await picture(`button+${look}`, 176, 46, 2, `button-${look}.png`);
}
for (const look of ["track", "fill"]) await picture(`button+${look}`, 480, 6, 2, `progress-${look}.png`);
await fs.rm(work, { recursive: true, force: true });
