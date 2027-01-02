import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { run } from "./_run.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));

const APPS = [
  {
    id: "com.asterune.Studio",
    entry: path.join(root, "platform", "linux", "com.asterune.Studio.desktop"),
    icon: path.join(root, "platform", "icons", "devel", "icon.svg"),
  },
];

const dataHome =
  process.env.XDG_DATA_HOME && process.env.XDG_DATA_HOME.startsWith("/")
    ? process.env.XDG_DATA_HOME
    : path.join(os.homedir(), ".local", "share");
const applicationsDir = path.join(dataHome, "applications");
const iconsDir = path.join(dataHome, "icons", "hicolor", "scalable", "apps");

async function install() {
  await fs.mkdir(applicationsDir, { recursive: true });
  await fs.mkdir(iconsDir, { recursive: true });
  for (const app of APPS) {
    const entry = `${app.id}.desktop`;
    const icon = `${app.id}.svg`;
    await fs.copyFile(app.entry, path.join(applicationsDir, entry));
    await fs.copyFile(app.icon, path.join(iconsDir, icon));
    console.log(`[install-desktop-entries] installed ${app.id}`);
  }
}

async function uninstall() {
  for (const app of APPS) {
    await fs.rm(path.join(applicationsDir, `${app.id}.desktop`), {
      force: true,
    });
    await fs.rm(path.join(iconsDir, `${app.id}.svg`), { force: true });
    console.log(`[install-desktop-entries] removed ${app.id}`);
  }
}

async function refreshCaches() {
  const iconRoot = path.join(dataHome, "icons", "hicolor");
  const now = new Date();
  for (const dir of [
    path.join(iconRoot, "scalable", "apps"),
    path.join(iconRoot, "scalable"),
    iconRoot,
    path.join(dataHome, "icons"),
  ]) {
    await fs.utimes(dir, now, now).catch(() => {});
  }
  const caches = [
    ["update-desktop-database", [applicationsDir]],
    ["gtk-update-icon-cache", ["-qtf", iconRoot]],
  ];
  for (const [command, args] of caches) {
    try {
      await run(command, args);
    } catch {
    }
  }
  await notifyKdeIconChange();
}

async function notifyKdeIconChange() {
  for (let group = 0; group <= 6; group += 1) {
    try {
      await run("dbus-send", [
        "--session",
        "--type=signal",
        "/KIconLoader",
        "org.kde.KIconThemes.iconChanged",
        `int32:${group}`,
      ]);
    } catch {
    }
  }
}

async function main() {
  if (process.platform !== "linux") {
    console.log(
      `[install-desktop-entries] nothing to do on ${process.platform}: desktop entries are a freedesktop thing`,
    );
    return;
  }
  const removing = process.argv.includes("--uninstall");
  if (removing) {
    await uninstall();
  } else {
    await install();
  }
  await refreshCaches();
  if (!removing) {
    console.log(
      "[install-desktop-entries] reopen any window that was already running to pick the icon up",
    );
  }
}

await main();
