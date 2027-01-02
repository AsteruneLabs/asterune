import crypto from "node:crypto";
import { existsSync } from "node:fs";
import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { capture, run } from "./_run.mjs";
import { LICENSES_FILE, writeLicenses } from "./_licenses.mjs";
import { playerBinary, templateBinary, templatesDirectory } from "./_player-templates.mjs";
import { SHADER_COMPILER } from "./_shader-compiler.mjs";
import { splitSymbols } from "./_symbols.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const repo = path.resolve(root, "..");

const args = process.argv.slice(2);
const valueOf = (flag) => {
  const index = args.indexOf(flag);
  return index >= 0 ? args[index + 1] : null;
};
const fail = (message) => {
  console.error(`[package] ${message}`);
  process.exit(1);
};

const target = valueOf("--target") ?? fail("--target windows-x86_64|linux-x86_64|macos-aarch64|macos-x86_64");
const os_ = target.split("-")[0];
const studioDir = path.resolve(valueOf("--studio") ?? path.join(root, "dist", "studio"));
const cliBinary = valueOf("--cli");
const launcherBinary = valueOf("--launcher");
const releaseTool = valueOf("--release-tool");
const outDir = path.resolve(valueOf("--out") ?? path.join(root, "dist", "release"));
const work = path.join(outDir, `.work-${target}`);

async function workspaceVersion() {
  if (process.env.ASTERUNE_VERSION?.trim()) return process.env.ASTERUNE_VERSION.trim();
  const manifest = await fs.readFile(path.join(repo, "Cargo.toml"), "utf8");
  const section = manifest.split("[workspace.package]")[1] ?? "";
  const match = section.match(/^version = "([^"]+)"/m);
  if (!match) fail("the workspace has no version");
  return match[1];
}
const fullVersion = await workspaceVersion();
const version = fullVersion.split("+")[0];
const channel = /-beta\.\d+$/.test(version)
  ? "beta"
  : /-nightly\./.test(version)
    ? "nightly"
    : /-dev$/.test(version)
      ? "dev"
      : "stable";

const IDENTITY = {
  stable: { name: "Asterune Studio", slug: "asterune-studio", id: "com.asterune.Studio", icon: "stable", guid: "8E6A1C2D-3F4B-4E5A-9B7C-1D2E3F4A5B60" },
  dev: { name: "Asterune Studio", slug: "asterune-studio", id: "com.asterune.Studio", icon: "devel", guid: "8E6A1C2D-3F4B-4E5A-9B7C-1D2E3F4A5B60" },
  beta: { name: "Asterune Studio Beta", slug: "asterune-studio-beta", id: "com.asterune.Studio.Beta", icon: "devel", guid: "4C2B7E19-8A6D-4F3E-B1C2-7D8E9F0A1B21" },
  nightly: { name: "Asterune Studio Nightly", slug: "asterune-studio-nightly", id: "com.asterune.Studio.Nightly", icon: "devel", guid: "D3F5A8B1-2C4E-4A6B-8D9F-0E1A2B3C4D52" },
};
const app = IDENTITY[channel];
const iconDir = path.join(root, "platform", "icons", app.icon);
const installerArt = path.join(root, "platform", "installer");
const studioExe = os_ === "windows" ? "asterune-studio.exe" : "asterune-studio";
const stem = `Asterune-Studio-${version}-${target}`;

await fs.rm(work, { recursive: true, force: true });
await fs.mkdir(work, { recursive: true });
await fs.mkdir(outDir, { recursive: true });
const made = [];
const out = (name) => {
  made.push(name);
  return path.join(outDir, name);
};

async function exists(file) {
  return fs.stat(file).then(() => true, () => false);
}

async function which(tool) {
  const finder = process.platform === "win32" ? "where" : "which";
  try {
    return (await capture(finder, [tool])).split(/\r?\n/)[0].trim() || null;
  } catch {
    return null;
  }
}

async function appFolder(into) {
  await fs.mkdir(into, { recursive: true });
  await fs.copyFile(path.join(studioDir, studioExe), path.join(into, studioExe));
  if (os_ === "windows") {
    const compiler = path.join(studioDir, SHADER_COMPILER);
    if (!(await exists(compiler))) fail(`${studioDir} holds no ${SHADER_COMPILER}; build-studio.mjs stages it`);
    await fs.copyFile(compiler, path.join(into, SHADER_COMPILER));
  } else {
    await fs.chmod(path.join(into, studioExe), 0o755);
  }
  const licenses = path.join(studioDir, LICENSES_FILE);
  if (!(await exists(licenses))) fail(`${studioDir} holds no ${LICENSES_FILE}; build-studio.mjs writes it`);
  await fs.copyFile(licenses, path.join(into, LICENSES_FILE));
  for (const folder of ["packages", "materials"]) {
    if (!(await exists(path.join(studioDir, folder)))) {
      fail(`${studioDir} holds no ${folder}/; build-studio.mjs stages it`);
    }
    await fs.cp(path.join(studioDir, folder), path.join(into, folder), { recursive: true });
  }
  for (const player of [target, "web"]) {
    const from = path.join(studioDir, templatesDirectory("client"), player);
    if (!(await exists(path.join(from, playerBinary(player))))) {
      fail(`${from} holds no player; build-studio.mjs --require ${target},web stages it`);
    }
    await fs.cp(from, path.join(into, templatesDirectory("client"), player), { recursive: true });
  }
  const servers = ["linux-x86_64", ...(os_ === "windows" ? ["windows-x86_64"] : [])];
  for (const server of servers) {
    const from = path.join(studioDir, templatesDirectory("dedicated-server"), server);
    if (!(await exists(path.join(from, templateBinary(server, "dedicated-server"))))) {
      fail(`${from} holds no ${server} server template; stage it (build-server.mjs, or the workflow's artifact)`);
    }
    await fs.cp(from, path.join(into, templatesDirectory("dedicated-server"), server), { recursive: true });
  }
}

const symbolsDir = path.join(work, "symbols");
await fs.mkdir(symbolsDir, { recursive: true });
const symbolModules = [];

async function split(binary, name) {
  const module = await splitSymbols({ binary, name, os: os_, studioDir, symbolsDir });
  if (module) symbolModules.push(module);
}

async function tarZst(parent, entries, file) {
  await run("tar", ["-C", parent, "--zstd", "-cf", file, ...[entries].flat()], {
    env: { ...process.env, ZSTD_CLEVEL: "19", ZSTD_NBTHREADS: "0" },
  });
}

async function tarGz(parent, entry, file) {
  await run("tar", ["-C", parent, "-czf", file, entry]);
}

async function zip(parent, entries, file) {
  await fs.rm(file, { force: true });
  if (await which("7z")) {
    await run("7z", ["a", "-tzip", "-mx=9", "-bd", file, ...[entries].flat()], { cwd: parent });
  } else {
    const tar =
      process.platform === "win32" ? path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
    await run(tar, ["-a", "-cf", file, ...[entries].flat()], { cwd: parent });
  }
}

async function archive(parent, entries, base) {
  if (os_ === "windows") {
    await zip(parent, entries, out(`${base}.zip`));
  } else {
    await tarZst(parent, entries, out(`${base}.tar.zst`));
  }
}

async function writeState(folder) {
  await fs.writeFile(
    path.join(folder, "state.json"),
    `${JSON.stringify({ current: version, healthy: true, attempts: 0 }, null, 2)}\n`,
  );
}

async function packageWindows() {
  const folder = path.join(work, app.name);
  const appDir = path.join(folder, `app-${version}`);
  await appFolder(appDir);
  await split(path.join(appDir, studioExe), "asterune-studio");
  const launcher = launcherBinary ?? fail("--launcher <asterune-launcher.exe>");
  await fs.copyFile(launcher, path.join(folder, `${app.name}.exe`));
  await fs.copyFile(launcher, path.join(appDir, "launcher.exe"));
  await writeState(folder);
  await zip(work, app.name, out(`${stem}.zip`));
  const iscc =
    (await which("iscc")) ??
    ["C:\\Program Files (x86)\\Inno Setup 6\\ISCC.exe", "C:\\Program Files\\Inno Setup 6\\ISCC.exe"].find(existsSync);
  if (!iscc) {
    console.warn("[package] Inno Setup (iscc) is not installed: no installer");
    return;
  }
  await run(iscc, [
    `/DAppName=${app.name}`,
    `/DAppId=${app.guid}`,
    `/DAppVersion=${version}`,
    `/DSource=${folder}`,
    `/DLauncher=${app.name}.exe`,
    `/DIcon=${path.join(iconDir, "icon.ico")}`,
    `/DIconPng=${path.join(iconDir, "icon-1024.png")}`,
    `/DLook=${app.icon}`,
    `/DArt=${installerArt}`,
    `/DPlexFonts=${path.join(repo, "crates", "text", "assets", "fonts")}`,
    `/DOutDir=${outDir}`,
    `/DOutName=${stem}-setup`,
    "/Q",
    path.join(root, "platform", "windows", "studio.iss"),
  ]);
  made.push(`${stem}-setup.exe`);
}

function infoPlist() {
  const base = version.split("-")[0];
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>${app.name}</string>
  <key>CFBundleExecutable</key><string>asterune-studio</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundleIdentifier</key><string>${app.id}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>${app.name}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${base}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>${app.id}.collaborate</string>
      <key>CFBundleURLSchemes</key><array><string>asterune</string></array>
    </dict>
  </array>
  <key>NSMicrophoneUsageDescription</key><string>Games you play in Studio can use the microphone for voice chat.</string>
  <key>NSCameraUsageDescription</key><string>Games you play in Studio can use the camera.</string>
</dict>
</plist>
`;
}

async function packageMac() {
  const bundleName = `${app.name}.app`;
  const bundle = path.join(work, bundleName);
  const macos = path.join(bundle, "Contents", "MacOS");
  await appFolder(macos);
  await split(path.join(macos, studioExe), "asterune-studio");
  const resources = path.join(bundle, "Contents", "Resources");
  await fs.mkdir(resources, { recursive: true });
  await fs.writeFile(path.join(bundle, "Contents", "Info.plist"), infoPlist());
  const iconset = path.join(work, "icon.iconset");
  await fs.mkdir(iconset, { recursive: true });
  const source = path.join(iconDir, "icon-1024.png");
  for (const size of [16, 32, 128, 256, 512]) {
    await run("sips", ["-z", `${size}`, `${size}`, source, "--out", path.join(iconset, `icon_${size}x${size}.png`)]);
    await run("sips", ["-z", `${size * 2}`, `${size * 2}`, source, "--out", path.join(iconset, `icon_${size}x${size}@2x.png`)]);
  }
  await run("iconutil", ["-c", "icns", iconset, "-o", path.join(resources, "icon.icns")]);
  await run("codesign", ["--force", "--deep", "--sign", "-", bundle]);
  await tarZst(work, bundleName, out(`${stem}.app.tar.zst`));
  const dmgbuild = await which("dmgbuild");
  if (!dmgbuild) {
    console.warn("[package] dmgbuild is not installed: no disk image");
    return;
  }
  const background = path.join(work, "disk.tiff");
  const disk = path.join(installerArt, `disk-${app.icon}`);
  await run("tiffutil", ["-cathidpicheck", `${disk}.png`, `${disk}@2x.png`, "-out", background]);
  const defines = { app: bundle, icon: path.join(resources, "icon.icns"), background };
  await run(dmgbuild, [
    "-s", path.join(root, "platform", "macos", "dmg.py"),
    ...Object.entries(defines).flatMap(([name, value]) => ["-D", `${name}=${value}`]),
    app.name,
    out(`${stem}.dmg`),
  ]);
}

function desktopEntry(exec) {
  return `[Desktop Entry]
Type=Application
Name=${app.name}
Comment=Build and edit Asterune games
Exec=${exec} open %f
Icon=${app.id}
Terminal=false
Categories=Development;IDE;
MimeType=inode/directory;
StartupWMClass=${app.id}
`;
}

async function packageLinux() {
  const folder = path.join(work, app.slug);
  const appDir = path.join(folder, `app-${version}`);
  await appFolder(appDir);
  await split(path.join(appDir, studioExe), "asterune-studio");
  const launcher = launcherBinary ?? fail("--launcher <asterune-launcher>");
  await fs.copyFile(launcher, path.join(folder, app.slug));
  await fs.chmod(path.join(folder, app.slug), 0o755);
  await fs.copyFile(launcher, path.join(appDir, "launcher"));
  await fs.chmod(path.join(appDir, "launcher"), 0o755);
  await writeState(folder);
  await fs.copyFile(path.join(iconDir, "icon.svg"), path.join(folder, `${app.id}.svg`));
  await fs.writeFile(path.join(folder, `${app.id}.desktop`), desktopEntry(app.slug));
  await fs.writeFile(
    path.join(folder, "install-desktop-entry.sh"),
    `#!/bin/sh
# Adds ${app.name} to the applications menu, pointing at this folder.
set -e
here="$(cd "$(dirname "$0")" && pwd)"
data="\${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$data/applications" "$data/icons/hicolor/scalable/apps"
sed "s|^Exec=${app.slug}|Exec=\\"$here/${app.slug}\\"|" "$here/${app.id}.desktop" > "$data/applications/${app.id}.desktop"
cp "$here/${app.id}.svg" "$data/icons/hicolor/scalable/apps/${app.id}.svg"
update-desktop-database "$data/applications" 2>/dev/null || true
echo "${app.name} is in your applications menu."
`,
  );
  await fs.chmod(path.join(folder, "install-desktop-entry.sh"), 0o755);
  await tarZst(work, app.slug, out(`${stem}.tar.zst`));
  await tarGz(work, app.slug, out(`${stem}.tar.gz`));

  const appimagetool = valueOf("--appimagetool") ?? (await which("appimagetool"));
  if (appimagetool) {
    const appDirImage = path.join(work, "AppDir");
    const bin = path.join(appDirImage, "usr", "bin");
    await fs.mkdir(path.dirname(bin), { recursive: true });
    await fs.cp(appDir, bin, { recursive: true });
    await fs.rm(path.join(bin, "launcher"), { force: true });
    await fs.writeFile(path.join(appDirImage, "AppRun"), `#!/bin/sh\nhere="$(dirname "$(readlink -f "$0")")"\nexec "$here/usr/bin/asterune-studio" "$@"\n`);
    await fs.chmod(path.join(appDirImage, "AppRun"), 0o755);
    await fs.writeFile(path.join(appDirImage, `${app.id}.desktop`), desktopEntry("asterune-studio"));
    await fs.copyFile(path.join(iconDir, "icon.svg"), path.join(appDirImage, `${app.id}.svg`));
    await fs.copyFile(path.join(iconDir, "icon-1024.png"), path.join(appDirImage, ".DirIcon"));
    await run(appimagetool, ["--no-appstream", appDirImage, out(`${stem}.AppImage`)], {
      env: { ...process.env, ARCH: "x86_64", APPIMAGE_EXTRACT_AND_RUN: "1" },
    });
  } else {
    console.warn("[package] appimagetool is not installed: no AppImage");
  }

  const system = path.join(work, "system");
  const opt = path.join(system, "opt", app.slug);
  await fs.mkdir(path.dirname(opt), { recursive: true });
  await fs.cp(appDir, opt, { recursive: true });
  await fs.rm(path.join(opt, "launcher"), { force: true });
  await fs.mkdir(path.join(system, "usr", "bin"), { recursive: true });
  await fs.symlink(`/opt/${app.slug}/asterune-studio`, path.join(system, "usr", "bin", app.slug));
  await fs.mkdir(path.join(system, "usr", "share", "applications"), { recursive: true });
  await fs.writeFile(path.join(system, "usr", "share", "applications", `${app.id}.desktop`), desktopEntry(app.slug));
  const icons = path.join(system, "usr", "share", "icons", "hicolor", "scalable", "apps");
  await fs.mkdir(icons, { recursive: true });
  await fs.copyFile(path.join(iconDir, "icon.svg"), path.join(icons, `${app.id}.svg`));
  const packageVersion = version.replace(/-/g, "~");
  if (await which("dpkg-deb")) {
    const deb = path.join(work, "deb");
    await fs.cp(system, deb, { recursive: true, verbatimSymlinks: true });
    await fs.mkdir(path.join(deb, "DEBIAN"), { recursive: true });
    await fs.writeFile(
      path.join(deb, "DEBIAN", "control"),
      `Package: ${app.slug}\nVersion: ${packageVersion}\nArchitecture: amd64\nMaintainer: Asterune Labs <hello@asterune.com>\nSection: devel\nPriority: optional\nHomepage: https://asterune.com\nDepends: libc6 (>= 2.35), libstdc++6, libudev1, libvulkan1, libasound2t64 | libasound2, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-6, libx11-xcb1, libxcursor1, libxi6\nDescription: ${app.name}\n The editor for making games with Asterune.\n`,
    );
    await run("dpkg-deb", ["--root-owner-group", "-Zzstd", "--build", deb, out(`${stem}.deb`)]);
  } else {
    console.warn("[package] dpkg-deb is not installed: no .deb");
  }
  if (await which("rpmbuild")) {
    const top = path.join(work, "rpm");
    const rpmRequires = [
      "libc.so.6(GLIBC_2.35)", "libstdc++.so.6()", "libudev.so.1()", "libvulkan.so.1()", "libasound.so.2()",
      "libxkbcommon.so.0()", "libxkbcommon-x11.so.0()", "libwayland-client.so.0()",
      "libX11.so.6()", "libX11-xcb.so.1()", "libXcursor.so.1()", "libXi.so.6()",
    ]
      .map((library) => `Requires: ${library}(64bit)\n`)
      .join("");
    for (const dir of ["BUILD", "RPMS", "SOURCES", "SPECS", "SRPMS"]) await fs.mkdir(path.join(top, dir), { recursive: true });
    const spec = path.join(top, "SPECS", `${app.slug}.spec`);
    await fs.writeFile(
      spec,
      `Name: ${app.slug}\nVersion: ${version.split("-")[0]}\nRelease: ${version.includes("-") ? `0.${version.split("-").slice(1).join("-").replace(/[^A-Za-z0-9.]/g, ".")}` : "1"}\nSummary: ${app.name}\nLicense: MIT\nURL: https://asterune.com\nAutoReqProv: no\n${rpmRequires}%define _build_id_links none\n%define __strip /bin/true\n%description\nThe editor for making games with Asterune.\n%install\ncp -a ${system}/. %{buildroot}/\n%files\n/opt/${app.slug}\n/usr/bin/${app.slug}\n/usr/share/applications/${app.id}.desktop\n/usr/share/icons/hicolor/scalable/apps/${app.id}.svg\n`,
    );
    await run("rpmbuild", ["-bb", "--define", `_topdir ${top}`, spec]);
    const built = path.join(top, "RPMS", "x86_64");
    const [rpm] = await fs.readdir(built);
    await fs.copyFile(path.join(built, rpm), out(`${stem}.rpm`));
  } else {
    console.warn("[package] rpmbuild is not installed: no .rpm");
  }
}

async function packageCli() {
  const binary = cliBinary ?? fail("--cli <asterune binary>");
  const name = os_ === "windows" ? "asterune.exe" : "asterune";
  const folder = path.join(work, "cli");
  await fs.mkdir(folder, { recursive: true });
  await fs.copyFile(binary, path.join(folder, name));
  if (os_ !== "windows") await fs.chmod(path.join(folder, name), 0o755);
  await split(path.join(folder, name), "asterune");
  await writeLicenses({ repo, program: "cli", target, directory: folder });
  await archive(folder, [name, LICENSES_FILE], `asterune-cli-${version}-${target}`);
}

async function packageTemplates() {
  for (const [product, label] of [
    ["client", "player"],
    ["dedicated-server", "server"],
  ]) {
    const from = path.join(studioDir, templatesDirectory(product), target);
    if (!(await exists(path.join(from, templateBinary(target, product))))) continue;
    const folder = path.join(work, `templates-${label}`);
    await fs.cp(from, path.join(folder, templatesDirectory(product), target), { recursive: true });
    await archive(folder, templatesDirectory(product), `asterune-${label}-template-${version}-${target}`);
  }
}

async function packageSymbols() {
  if (symbolModules.length === 0) return;
  await fs.writeFile(
    path.join(symbolsDir, "symbols.json"),
    `${JSON.stringify({ version: fullVersion, target, modules: symbolModules }, null, 2)}\n`,
  );
  if (os_ === "windows") {
    await zip(work, "symbols", out(`asterune-symbols-${version}-${target}.zip`));
  } else {
    await tarZst(work, "symbols", out(`asterune-symbols-${version}-${target}.tar.zst`));
  }
}

async function fileList() {
  if (!releaseTool) return;
  const folder =
    os_ === "macos" ? path.join(work, `${app.name}.app`) : path.join(work, os_ === "windows" ? app.name : app.slug, `app-${version}`);
  await run(releaseTool, ["files", folder, "--version", version, "--target", target, "--out", out(`files-${version}-${target}.json`)]);
}

console.log(`[package] ${app.name} ${version} (${channel}) for ${target}`);
await packageTemplates();
if (os_ === "windows") await packageWindows();
else if (os_ === "macos") await packageMac();
else await packageLinux();
await packageCli();
await packageSymbols();
await fileList();
await fs.rm(work, { recursive: true, force: true });

const sums = [];
for (const name of made) {
  const bytes = await fs.readFile(path.join(outDir, name));
  sums.push(`${crypto.createHash("sha256").update(bytes).digest("hex")}  ${name}`);
}
console.log(`[package] ${outDir}:\n  ${sums.join("\n  ")}`);
